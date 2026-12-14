//! Native Windows 11 System Controls (0 idle CPU, on-demand only):
//! - Power: Lock, Sleep, Restart, Shutdown, Sign Out, Empty Recycle Bin
//! - Audio: Speaker Volume (0–100 / +/-step), Speaker Mute toggle, Microphone Mute toggle
//! - Display: Laptop screen brightness (0–100 / +/-step)
//! - Radios: Wi-Fi & Bluetooth toggle/on/off via WinRT `Windows.Devices.Radios.Radio`
//! - Power Plan (`powercfg`) & Quick `ms-settings:` pages

use std::ffi::c_void;
use std::os::windows::process::CommandExt;
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::thread;

use windows::Devices::Radios::{Radio, RadioKind, RadioState};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
use windows::Win32::Media::Audio::{
    EDataFlow, IMMDeviceEnumerator, MMDeviceEnumerator, eCapture, eConsole, eRender,
};
use windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize,
};
use windows::Win32::System::Power::SetSuspendState;
use windows::Win32::System::Shutdown::{
    EWX_LOGOFF, EXIT_WINDOWS_FLAGS, LockWorkStation, SHTDN_REASON_FLAG_PLANNED,
};
use windows::Win32::UI::Shell::{
    SHERB_NOCONFIRMATION, SHERB_NOPROGRESSUI, SHERB_NOSOUND, SHEmptyRecycleBinW,
};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;
use windows::core::PCWSTR;

use crate::logger;

use super::WM_APP_SYS_STATUS;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Shared slot for delivering async system-control status messages back to the UI thread.
pub type SharedSysStatus = Arc<Mutex<Option<String>>>;

/// Unified toggle/on/off state parser used across all toggleable commands (`/mute`, `/mic`, `/wifi`, `/bt`, `/autostart`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToggleTarget {
    Toggle,
    On,
    Off,
}

impl ToggleTarget {
    pub fn parse(arg: Option<&str>) -> Result<Self, String> {
        let Some(raw) = arg.map(str::trim).filter(|s| !s.is_empty()) else {
            return Ok(Self::Toggle);
        };
        match raw.to_ascii_lowercase().as_str() {
            "toggle" | "t" => Ok(Self::Toggle),
            "on" | "true" | "enable" | "1" | "unmute" => Ok(Self::On),
            "off" | "false" | "disable" | "0" | "mute" => Ok(Self::Off),
            other => Err(format!(
                "Invalid option '{other}' — use nothing to toggle, or `on` / `off`."
            )),
        }
    }
}

/// Parses a percentage adjustment: `None` = query current, `Some("50")` = set 50%,
/// `Some("+10")` / `Some("-10")` = relative step.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LevelChange {
    Query,
    Set(i32),
    Delta(i32),
}

impl LevelChange {
    pub fn parse(arg: Option<&str>) -> Result<Self, String> {
        let Some(raw) = arg.map(str::trim).filter(|s| !s.is_empty()) else {
            return Ok(Self::Query);
        };
        let clean = raw.trim_end_matches('%');
        if let Some(rest) = clean.strip_prefix('+') {
            let v: i32 = rest
                .parse()
                .map_err(|_| format!("Invalid delta '{raw}' (example: +10)"))?;
            Ok(Self::Delta(v))
        } else if let Some(rest) = clean.strip_prefix('-') {
            let v: i32 = rest
                .parse()
                .map_err(|_| format!("Invalid delta '{raw}' (example: -10)"))?;
            Ok(Self::Delta(-v))
        } else {
            let v: i32 = clean
                .parse()
                .map_err(|_| format!("Invalid percentage '{raw}' (use 0–100, +10, or -10)"))?;
            Ok(Self::Set(v.clamp(0, 100)))
        }
    }
}

// ============================================================================
// Power & Shell Actions
// ============================================================================

pub fn lock_workstation() -> Result<(), String> {
    // SAFETY: Standard Win32 LockWorkStation call.
    unsafe { LockWorkStation() }.map_err(|e| format!("LockWorkStation failed: {e}"))
}

pub fn sleep_pc() -> Result<(), String> {
    // SAFETY: Suspends system (hibernate=0, force=0, wakeup_events_disabled=0).
    let ok = unsafe { SetSuspendState(0, 0, 0) };
    if ok != 0 {
        Ok(())
    } else {
        Err("SetSuspendState(sleep) failed".to_string())
    }
}

pub fn sign_out() -> Result<(), String> {
    // SAFETY: Standard Win32 user logoff.
    unsafe {
        windows::Win32::System::Shutdown::ExitWindowsEx(
            EXIT_WINDOWS_FLAGS(EWX_LOGOFF.0),
            SHTDN_REASON_FLAG_PLANNED,
        )
    }
    .map_err(|e| format!("Sign out failed: {e}"))
}

pub fn restart_pc() -> Result<(), String> {
    Command::new("shutdown.exe")
        .args(["/r", "/t", "0"])
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map_err(|e| format!("Restart failed: {e}"))?;
    Ok(())
}

pub fn shutdown_pc() -> Result<(), String> {
    Command::new("shutdown.exe")
        .args(["/s", "/t", "0"])
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map_err(|e| format!("Shutdown failed: {e}"))?;
    Ok(())
}

pub fn empty_recycle_bin(hwnd: HWND) -> Result<String, String> {
    // SAFETY: Standard Win32 SHEmptyRecycleBinW with no confirmation popup or sound.
    let res = unsafe {
        SHEmptyRecycleBinW(
            Some(hwnd),
            PCWSTR::null(),
            SHERB_NOCONFIRMATION | SHERB_NOPROGRESSUI | SHERB_NOSOUND,
        )
    };
    match res {
        Ok(()) => Ok("Recycle Bin emptied.".to_string()),
        Err(_) => Ok("Recycle Bin is already empty.".to_string()),
    }
}

// ============================================================================
// Core Audio: Speaker Volume, Speaker Mute & Microphone Mute
// ============================================================================

pub fn adjust_speaker_volume(change: LevelChange) -> Result<String, String> {
    with_audio_endpoint(eRender, |ep| unsafe {
        let cur = (ep.GetMasterVolumeLevelScalar().map_err(|e| e.to_string())? * 100.0).round() as i32;
        let muted = ep.GetMute().map(|b| b.as_bool()).unwrap_or(false);
        match change {
            LevelChange::Query => Ok(format!(
                "Volume: {cur}%{}",
                if muted { " (Muted)" } else { "" }
            )),
            LevelChange::Set(target) => {
                let clamped = target.clamp(0, 100);
                ep.SetMasterVolumeLevelScalar(clamped as f32 / 100.0, std::ptr::null())
                    .map_err(|e| e.to_string())?;
                if clamped > 0 && muted {
                    let _ = ep.SetMute(false, std::ptr::null());
                }
                Ok(format!("Volume set to {clamped}%"))
            }
            LevelChange::Delta(delta) => {
                let next = (cur + delta).clamp(0, 100);
                ep.SetMasterVolumeLevelScalar(next as f32 / 100.0, std::ptr::null())
                    .map_err(|e| e.to_string())?;
                if next > 0 && muted {
                    let _ = ep.SetMute(false, std::ptr::null());
                }
                Ok(format!("Volume: {next}%"))
            }
        }
    })
}

/// Toggles or sets speaker mute (`target = On` means muted ON, `Off` means unmuted).
pub fn set_speaker_mute(target: ToggleTarget) -> Result<String, String> {
    with_audio_endpoint(eRender, |ep| unsafe {
        let cur_muted = ep.GetMute().map_err(|e| e.to_string())?.as_bool();
        let next_muted = match target {
            ToggleTarget::Toggle => !cur_muted,
            ToggleTarget::On => true,
            ToggleTarget::Off => false,
        };
        ep.SetMute(next_muted, std::ptr::null())
            .map_err(|e| e.to_string())?;
        Ok(if next_muted {
            "Speakers: Muted".to_string()
        } else {
            "Speakers: Unmuted".to_string()
        })
    })
}

/// Toggles or sets default Microphone mute (`On` = mic ON/unmuted, `Off` = mic OFF/muted, `Toggle` = flip).
pub fn set_mic_state(target: ToggleTarget) -> Result<String, String> {
    with_audio_endpoint(eCapture, |ep| unsafe {
        let cur_muted = ep.GetMute().map_err(|e| e.to_string())?.as_bool();
        // Note: For `/mic`: `on` = mic active (unmuted), `off` = mic muted!
        let next_muted = match target {
            ToggleTarget::Toggle => !cur_muted,
            ToggleTarget::On => false,
            ToggleTarget::Off => true,
        };
        ep.SetMute(next_muted, std::ptr::null())
            .map_err(|e| e.to_string())?;
        Ok(if next_muted {
            "Microphone: Muted (OFF)".to_string()
        } else {
            "Microphone: Active (ON)".to_string()
        })
    })
}

fn with_audio_endpoint<F>(flow: EDataFlow, f: F) -> Result<String, String>
where
    F: FnOnce(&IAudioEndpointVolume) -> Result<String, String>,
{
    // SAFETY: Activates Windows Core Audio IAudioEndpointVolume for default render/capture device.
    unsafe {
        let enumerator: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
                .map_err(|e| format!("Audio enumerator init failed: {e}"))?;
        let device = enumerator
            .GetDefaultAudioEndpoint(flow, eConsole)
            .map_err(|_| {
                if flow == eCapture {
                    "No active microphone found.".to_string()
                } else {
                    "No active audio output device found.".to_string()
                }
            })?;
        let endpoint: IAudioEndpointVolume = device
            .Activate(CLSCTX_ALL, None)
            .map_err(|e| format!("Activate IAudioEndpointVolume failed: {e}"))?;
        f(&endpoint)
    }
}

// ============================================================================
// Async Controls: Brightness (WMI), Radios (Wi-Fi / Bluetooth), Power Plan
// ============================================================================

pub fn adjust_brightness_async(hwnd_raw: isize, change: LevelChange, shared: SharedSysStatus) {
    spawn_sys_job(hwnd_raw, shared, move || adjust_brightness_blocking(change));
}

fn adjust_brightness_blocking(change: LevelChange) -> String {
    let script = match change {
        LevelChange::Query => {
            "$b = (Get-CimInstance -Namespace root/WMI -ClassName WmiMonitorBrightness -ErrorAction Stop | Select-Object -First 1).CurrentBrightness; \"Brightness: $b%\""
                .to_string()
        }
        LevelChange::Set(v) => {
            format!(
                "Get-CimInstance -Namespace root/WMI -ClassName WmiMonitorBrightnessMethods -ErrorAction Stop | Invoke-CimMethod -MethodName WmiSetBrightness -Arguments @{{ Timeout = [uint32]1; Brightness = [byte]{v} }} | Out-Null; \"Brightness set to {v}%\""
            )
        }
        LevelChange::Delta(d) => {
            format!(
                "$cur = (Get-CimInstance -Namespace root/WMI -ClassName WmiMonitorBrightness -ErrorAction Stop | Select-Object -First 1).CurrentBrightness; \
                 $next = [byte][Math]::Max(0, [Math]::Min(100, [int]$cur + ({d}))); \
                 Get-CimInstance -Namespace root/WMI -ClassName WmiMonitorBrightnessMethods -ErrorAction Stop | Invoke-CimMethod -MethodName WmiSetBrightness -Arguments @{{ Timeout = [uint32]1; Brightness = $next }} | Out-Null; \
                 \"Brightness: $next%\""
            )
        }
    };

    match Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-Command", &script])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
    {
        Ok(out) if out.status.success() => {
            let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if s.is_empty() {
                "Brightness updated.".to_string()
            } else {
                s
            }
        }
        Ok(out) => {
            let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
            logger::error(&format!("Brightness command failed: {err}"));
            "Brightness control unavailable (requires built-in laptop panel).".to_string()
        }
        Err(err) => {
            logger::error(&format!("Failed to spawn brightness helper: {err}"));
            "Brightness control unavailable.".to_string()
        }
    }
}

/// Toggles or sets Wi-Fi or Bluetooth radio via WinRT `Windows.Devices.Radios.Radio`.
pub fn set_radio_async(
    hwnd_raw: isize,
    is_wifi: bool,
    target: ToggleTarget,
    shared: SharedSysStatus,
) {
    spawn_sys_job(hwnd_raw, shared, move || set_radio_blocking(is_wifi, target));
}

fn set_radio_blocking(is_wifi: bool, target: ToggleTarget) -> String {
    let label = if is_wifi { "Wi-Fi" } else { "Bluetooth" };
    let desired_kind = if is_wifi {
        RadioKind::WiFi
    } else {
        RadioKind::Bluetooth
    };

    // SAFETY: MTA COM init/uninit scoped to worker thread for WinRT Radio API.
    unsafe {
        let hr = CoInitializeEx(None, COINIT_MULTITHREADED);
        let should_uninit = hr.is_ok();

        let msg = (|| -> Result<String, String> {
            let radios = Radio::GetRadiosAsync()
                .map_err(|e| format!("GetRadiosAsync failed: {e}"))?
                .join()
                .map_err(|e| format!("Radio query failed: {e}"))?;

            let count = radios.Size().unwrap_or(0);
            for i in 0..count {
                let Ok(radio) = radios.GetAt(i) else { continue };
                if radio.Kind().ok() != Some(desired_kind) {
                    continue;
                }
                let cur_on = radio.State().ok() == Some(RadioState::On);
                let next_state = match target {
                    ToggleTarget::Toggle => {
                        if cur_on {
                            RadioState::Off
                        } else {
                            RadioState::On
                        }
                    }
                    ToggleTarget::On => RadioState::On,
                    ToggleTarget::Off => RadioState::Off,
                };
                radio
                    .SetStateAsync(next_state)
                    .map_err(|e| format!("{label} SetStateAsync failed: {e}"))?
                    .join()
                    .map_err(|e| format!("{label} toggle failed: {e}"))?;

                let state_str = if next_state == RadioState::On {
                    "ON"
                } else {
                    "OFF"
                };
                logger::info(&format!("{label} radio set to {state_str}"));
                return Ok(format!("{label}: {state_str}"));
            }

            Err(format!("No {label} radio adapter found on this device."))
        })();

        if should_uninit {
            CoUninitialize();
        }

        msg.unwrap_or_else(|e| e)
    }
}

/// Switches Windows power plan (`saver`, `balanced`, `high`) via `powercfg`.
pub fn set_power_plan_async(hwnd_raw: isize, plan: String, shared: SharedSysStatus) {
    spawn_sys_job(hwnd_raw, shared, move || {
        let (guid, label) = match plan.to_ascii_lowercase().as_str() {
            "saver" | "eco" | "low" => ("a1841308-3541-4fab-bc81-f71556f20b4a", "Power Saver"),
            "high" | "perf" | "performance" => {
                ("8c5e7fda-e8bf-4a96-9a85-a6e23a8c635c", "High Performance")
            }
            "balanced" | "normal" | "" => ("381b4222-f694-41f0-9685-ff5bb260df2e", "Balanced"),
            other => {
                return format!("Unknown power plan '{other}' — use `saver`, `balanced`, or `high`.");
            }
        };

        match Command::new("powercfg")
            .args(["/setactive", guid])
            .creation_flags(CREATE_NO_WINDOW)
            .output()
        {
            Ok(out) if out.status.success() => format!("Power plan switched to {label}."),
            _ => format!(
                "Could not activate '{label}' (this plan may not exist on Modern Standby laptops — try `balanced`)."
            ),
        }
    });
}

/// Maps `/settings [page]` to a Windows 11 `ms-settings:` URI.
pub fn settings_uri(page: Option<&str>) -> &'static str {
    match page.map(|s| s.to_ascii_lowercase()).as_deref() {
        Some("wifi") | Some("network") => "ms-settings:network-wifi",
        Some("bt") | Some("bluetooth") => "ms-settings:bluetooth",
        Some("sound") | Some("audio") | Some("mic") => "ms-settings:sound",
        Some("display") | Some("screen") | Some("bright") => "ms-settings:display",
        Some("battery") | Some("power") => "ms-settings:powersleep",
        Some("apps") => "ms-settings:appsfeatures",
        Some("update") | Some("updates") => "ms-settings:windowsupdate",
        Some("startup") => "ms-settings:startupapps",
        _ => "ms-settings:",
    }
}

fn spawn_sys_job<F>(hwnd_raw: isize, shared: SharedSysStatus, work: F)
where
    F: FnOnce() -> String + Send + 'static,
{
    let _ = thread::Builder::new()
        .name("four-sys-ctrl".to_string())
        .spawn(move || {
            let msg = work();
            if let Ok(mut g) = shared.lock() {
                *g = Some(msg);
            }
            // SAFETY: Thread-safe custom message to main window.
            unsafe {
                let _ = PostMessageW(
                    Some(HWND(hwnd_raw as *mut c_void)),
                    WM_APP_SYS_STATUS,
                    WPARAM(0),
                    LPARAM(0),
                );
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toggle_target_defaults_to_toggle_and_parses_on_off() {
        assert_eq!(ToggleTarget::parse(None).unwrap(), ToggleTarget::Toggle);
        assert_eq!(ToggleTarget::parse(Some("on")).unwrap(), ToggleTarget::On);
        assert_eq!(ToggleTarget::parse(Some("off")).unwrap(), ToggleTarget::Off);
        assert!(ToggleTarget::parse(Some("invalid")).is_err());
    }

    #[test]
    fn level_change_parses_query_absolute_and_deltas() {
        assert_eq!(LevelChange::parse(None).unwrap(), LevelChange::Query);
        assert_eq!(LevelChange::parse(Some("75")).unwrap(), LevelChange::Set(75));
        assert_eq!(LevelChange::parse(Some("75%")).unwrap(), LevelChange::Set(75));
        assert_eq!(LevelChange::parse(Some("+10")).unwrap(), LevelChange::Delta(10));
        assert_eq!(LevelChange::parse(Some("-15")).unwrap(), LevelChange::Delta(-15));
    }
}
