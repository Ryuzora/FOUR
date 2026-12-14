//! Windows Registry helpers for:
//! - Autostart on login (`HKCU\Software\Microsoft\Windows\CurrentVersion\Run\FOUR`)
//! - Detecting Windows system dark/light theme (`AppsUseLightTheme`)
//! - Reading Windows system accent color (`DWM\AccentColor`)

use std::mem::size_of;

use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_READ, KEY_SET_VALUE, REG_DWORD, REG_SZ, REG_VALUE_TYPE,
    RegCloseKey, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW,
};
use windows::core::PCWSTR;

use crate::logger;

use super::to_wide_null;

const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const PERSONALIZE_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize";
const DWM_KEY: &str = r"Software\Microsoft\Windows\DWM";
const VALUE_NAME_FOUR: &str = "FOUR";

/// Enables or disables starting FOUR when the current user logs into Windows (no Admin needed).
pub fn set_autostart(enabled: bool) -> Result<(), String> {
    let subkey = to_wide_null(RUN_KEY);
    let val_name = to_wide_null(VALUE_NAME_FOUR);

    // SAFETY: Standard HKCU Registry open/write/delete/close.
    unsafe {
        let mut hkey = HKEY::default();
        RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(subkey.as_ptr()),
            Some(0),
            KEY_SET_VALUE,
            &mut hkey,
        )
        .ok()
        .map_err(|e| format!("Failed to open HKCU Run key: {e}"))?;

        let result = if enabled {
            let exe = std::env::current_exe()
                .map_err(|e| format!("current_exe failed: {e}"))?
                .to_string_lossy()
                .to_string();
            let quoted = format!("\"{exe}\"");
            let data_u16 = to_wide_null(&quoted);
            let data_bytes = std::slice::from_raw_parts(
                data_u16.as_ptr().cast::<u8>(),
                data_u16.len() * size_of::<u16>(),
            );
            RegSetValueExW(
                hkey,
                PCWSTR(val_name.as_ptr()),
                Some(0),
                REG_SZ,
                Some(data_bytes),
            )
            .ok()
            .map_err(|e| format!("RegSetValueExW failed: {e}"))
        } else {
            // Deleting a missing value is fine.
            let _ = RegDeleteValueW(hkey, PCWSTR(val_name.as_ptr()));
            Ok(())
        };

        let _ = RegCloseKey(hkey);

        if result.is_ok() {
            logger::info(&format!("Autostart on login set to: {enabled}"));
        }
        result
    }
}

/// Returns `true` if FOUR is currently registered in `HKCU\...\Run`.
pub fn is_autostart_enabled() -> bool {
    let subkey = to_wide_null(RUN_KEY);
    let val_name = to_wide_null(VALUE_NAME_FOUR);
    // SAFETY: Read-only HKCU registry existence check.
    unsafe {
        let mut hkey = HKEY::default();
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(subkey.as_ptr()),
            Some(0),
            KEY_READ,
            &mut hkey,
        )
        .ok()
        .is_err()
        {
            return false;
        }
        let exists = RegQueryValueExW(
            hkey,
            PCWSTR(val_name.as_ptr()),
            None,
            None,
            None,
            None,
        )
        .ok()
        .is_ok();
        let _ = RegCloseKey(hkey);
        exists
    }
}

/// Toggles autostart on login and returns the new enabled state.
pub fn toggle_autostart() -> Result<bool, String> {
    let next = !is_autostart_enabled();
    set_autostart(next)?;
    Ok(next)
}

/// Returns `true` if Windows is currently set to Dark Mode for apps (`AppsUseLightTheme == 0`).
pub fn is_system_dark_mode() -> bool {
    read_hkcu_dword(PERSONALIZE_KEY, "AppsUseLightTheme")
        .map(|val| val == 0)
        .unwrap_or(true)
}

/// Reads Windows' current system accent color as `(r, g, b)` from `HKCU\...\DWM\AccentColor`.
pub fn system_accent_rgb() -> Option<(u8, u8, u8)> {
    // Stored as 0xAABBGGRR in Windows Registry.
    let abgr = read_hkcu_dword(DWM_KEY, "AccentColor")?;
    let r = (abgr & 0xFF) as u8;
    let g = ((abgr >> 8) & 0xFF) as u8;
    let b = ((abgr >> 16) & 0xFF) as u8;
    Some((r, g, b))
}

fn read_hkcu_dword(subkey: &str, value_name: &str) -> Option<u32> {
    let subkey_w = to_wide_null(subkey);
    let val_w = to_wide_null(value_name);

    // SAFETY: Standard read-only HKCU DWORD query.
    unsafe {
        let mut hkey = HKEY::default();
        RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(subkey_w.as_ptr()),
            Some(0),
            KEY_READ,
            &mut hkey,
        )
        .ok()
        .ok()?;

        let mut value: u32 = 0;
        let mut value_type = REG_VALUE_TYPE(0);
        let mut data_len = size_of::<u32>() as u32;

        let ok = RegQueryValueExW(
            hkey,
            PCWSTR(val_w.as_ptr()),
            None,
            Some(&mut value_type),
            Some((&mut value as *mut u32).cast::<u8>()),
            Some(&mut data_len),
        )
        .ok()
        .is_ok();

        let _ = RegCloseKey(hkey);

        if ok && value_type == REG_DWORD {
            Some(value)
        } else {
            None
        }
    }
}
