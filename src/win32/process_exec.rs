//! Launching apps, visible/hidden shell execution, explorer folder select, and process killer.

use std::ffi::c_void;
use std::mem::size_of;
use std::os::windows::process::CommandExt;
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::thread;

use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, WPARAM};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::Threading::{OpenProcess, PROCESS_TERMINATE, TerminateProcess};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, SW_SHOWNORMAL};
use windows::core::PCWSTR;

use crate::core::router::ShellKind;
use crate::logger;

use super::{WM_APP_OUTPUT_READY, to_wide_null};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Snapshot of a running Windows process (collected only when `kill ` prefix is active).
#[derive(Clone, Debug)]
pub struct ProcessEntry {
    pub pid: u32,
    pub name: String,
}

/// Shared slot for delivering async inline shell output back to the UI thread.
pub type SharedInlineOutput = Arc<Mutex<Option<(String, String)>>>;

/// Launches an application target (`.lnk`, `.exe`, URL, or `shell:AppsFolder\<AUMID>`).
pub fn launch_target(hwnd: HWND, target: &str, elevated: bool) -> Result<(), String> {
    let verb_str = if elevated { "runas" } else { "open" };

    let (file_str, params_str) = if target.starts_with("shell:AppsFolder\\") && !elevated {
        ("explorer.exe", Some(target))
    } else {
        (target, None)
    };

    shell_execute(hwnd, verb_str, file_str, params_str)
}

/// Opens Windows Explorer with the given file selected (`explorer.exe /select,"<path>"`).
pub fn open_containing_folder(hwnd: HWND, path: &str) -> Result<(), String> {
    let args = format!("/select,\"{path}\"");
    shell_execute(hwnd, "open", "explorer.exe", Some(&args))
}

/// Launches a command in a visible terminal window (prefers Windows Terminal `wt.exe`
/// for non-elevated runs, falling back cleanly to `cmd.exe` / `powershell.exe`).
pub fn run_shell_visible(
    hwnd: HWND,
    shell: ShellKind,
    command: &str,
    elevated: bool,
) -> Result<(), String> {
    let verb = if elevated { "runas" } else { "open" };

    if !elevated && has_windows_terminal() {
        let wt_args = match shell {
            ShellKind::Cmd => format!("cmd /k {command}"),
            ShellKind::PowerShell => format!("powershell -NoExit -Command {command}"),
        };
        if shell_execute(hwnd, "open", "wt.exe", Some(&wt_args)).is_ok() {
            return Ok(());
        }
    }

    match shell {
        ShellKind::Cmd => {
            let args = format!("/k {command}");
            shell_execute(hwnd, verb, "cmd.exe", Some(&args))
        }
        ShellKind::PowerShell => {
            let args = format!("-NoExit -Command {command}");
            shell_execute(hwnd, verb, "powershell.exe", Some(&args))
        }
    }
}

/// Runs a shell command hidden (no flashing window) on a background thread and posts
/// `WM_APP_OUTPUT_READY` back to the UI thread so typing/rendering never blocks.
pub fn run_shell_inline_async(
    hwnd_raw: isize,
    shell: ShellKind,
    command: String,
    shared_output: SharedInlineOutput,
) {
    let title = match shell {
        ShellKind::Cmd => format!("cmd > {command}"),
        ShellKind::PowerShell => format!("PowerShell >> {command}"),
    };

    let _ = thread::Builder::new()
        .name("four-shell-inline".to_string())
        .spawn(move || {
            let output_text = run_hidden_captured(shell, &command);
            if let Ok(mut guard) = shared_output.lock() {
                *guard = Some((title, output_text));
            }
            // SAFETY: Posting custom WM_APP message to our main window is thread-safe.
            unsafe {
                let _ = PostMessageW(
                    Some(HWND(hwnd_raw as *mut c_void)),
                    WM_APP_OUTPUT_READY,
                    WPARAM(0),
                    LPARAM(0),
                );
            }
        });
}

fn run_hidden_captured(shell: ShellKind, command: &str) -> String {
    let mut proc = match shell {
        ShellKind::Cmd => {
            let mut c = Command::new("cmd.exe");
            c.args(["/C", command]);
            c
        }
        ShellKind::PowerShell => {
            let mut c = Command::new("powershell.exe");
            c.args(["-NoProfile", "-NonInteractive", "-Command", command]);
            c
        }
    };
    proc.creation_flags(CREATE_NO_WINDOW);

    match proc.output() {
        Ok(out) => {
            let stdout = String::from_utf8_lossy(&out.stdout);
            let stderr = String::from_utf8_lossy(&out.stderr);
            let mut combined = String::new();
            if !stdout.trim().is_empty() {
                combined.push_str(stdout.trim_end());
            }
            if !stderr.trim().is_empty() {
                if !combined.is_empty() {
                    combined.push_str("\n--- stderr ---\n");
                }
                combined.push_str(stderr.trim_end());
            }
            if combined.is_empty() {
                format!("(Finished with exit code {:?}, no output)", out.status.code())
            } else {
                combined
            }
        }
        Err(err) => format!("Failed to execute command: {err}"),
    }
}

/// Lists running Windows processes using `CreateToolhelp32Snapshot` (on-demand only).
pub fn list_processes() -> Vec<ProcessEntry> {
    let mut out = Vec::new();
    // SAFETY: Standard Win32 ToolHelp process snapshot enumeration.
    unsafe {
        let Ok(snapshot) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
            return out;
        };

        let mut entry = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };

        if Process32FirstW(snapshot, &mut entry).is_ok() {
            loop {
                let nul_pos = entry
                    .szExeFile
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(entry.szExeFile.len());
                let name = String::from_utf16_lossy(&entry.szExeFile[..nul_pos]);
                if entry.th32ProcessID != 0 && !name.is_empty() {
                    out.push(ProcessEntry {
                        pid: entry.th32ProcessID,
                        name,
                    });
                }
                if Process32NextW(snapshot, &mut entry).is_err() {
                    break;
                }
            }
        }
        let _ = CloseHandle(snapshot);
    }

    out.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    out
}

/// Terminates a Windows process by PID.
pub fn terminate_process(pid: u32) -> Result<(), String> {
    // SAFETY: OpenProcess with PROCESS_TERMINATE followed by TerminateProcess and CloseHandle.
    unsafe {
        let handle = OpenProcess(PROCESS_TERMINATE, false, pid)
            .map_err(|e| format!("Cannot open PID {pid} (may require Admin): {e}"))?;
        let res = TerminateProcess(handle, 1);
        let _ = CloseHandle(handle);
        res.map_err(|e| format!("Failed to terminate PID {pid}: {e}"))?;
    }
    logger::info(&format!("Terminated process PID {pid}"));
    Ok(())
}

fn has_windows_terminal() -> bool {
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        let wt = std::path::PathBuf::from(local).join(r"Microsoft\WindowsApps\wt.exe");
        if wt.exists() {
            return true;
        }
    }
    false
}

fn shell_execute(
    hwnd: HWND,
    verb_str: &str,
    file_str: &str,
    params_str: Option<&str>,
) -> Result<(), String> {
    let verb = to_wide_null(verb_str);
    let file = to_wide_null(file_str);
    let params = params_str.map(to_wide_null);

    // SAFETY: All wide strings live for the duration of `ShellExecuteW`.
    let res = unsafe {
        ShellExecuteW(
            Some(hwnd),
            PCWSTR(verb.as_ptr()),
            PCWSTR(file.as_ptr()),
            params
                .as_ref()
                .map(|p| PCWSTR(p.as_ptr()))
                .unwrap_or(PCWSTR::null()),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };

    if (res.0 as isize) <= 32 {
        let msg = format!(
            "ShellExecuteW({verb_str}, {file_str}) failed (code {})",
            res.0 as isize
        );
        logger::error(&msg);
        return Err(msg);
    }

    logger::info(&format!("ShellExecute ({verb_str}): {file_str}"));
    Ok(())
}
