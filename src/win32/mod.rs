//! Quarantined Win32 / COM / Direct2D / WinRT bindings.
//!
//! All `unsafe` OS calls in FOUR live inside this module behind small,
//! safe, well-commented Rust wrappers.

pub mod autostart;
pub mod clipboard;
pub mod eco_qos;
pub mod hotkey;
pub mod icons;
pub mod media_winrt;
pub mod process_exec;
pub mod renderer;
pub mod shell_apps;
pub mod single_instance;
pub mod system_ctrl;
pub mod tray;
pub mod wifi;
pub mod window;

use windows::Win32::UI::WindowsAndMessaging::WM_APP;

/// Custom Win32 message posted by a second instance to wake the existing window.
pub const WM_APP_SHOW: u32 = WM_APP + 1;

/// Custom Win32 callback message for system tray icon mouse events.
pub const WM_APP_TRAY: u32 = WM_APP + 2;

/// Custom Win32 message posted by the background watcher when the app index refreshes.
pub const WM_APP_INDEX_UPDATED: u32 = WM_APP + 3;

/// Custom Win32 message posted when an async inline shell command completes.
pub const WM_APP_OUTPUT_READY: u32 = WM_APP + 4;

/// Custom Win32 message posted when an async Everything file search completes.
pub const WM_APP_FILES_READY: u32 = WM_APP + 5;

/// Custom Win32 message posted when `%APPDATA%\FOUR\config.toml` changes on disk.
pub const WM_APP_CONFIG_CHANGED: u32 = WM_APP + 6;

/// Custom Win32 message posted when an async WinRT Media session query completes.
pub const WM_APP_MEDIA_READY: u32 = WM_APP + 7;

/// Custom Win32 message posted when an async `/qr` or `/ocr` worker finishes.
pub const WM_APP_IMAGE_OP_READY: u32 = WM_APP + 8;

/// Custom Win32 message posted when an async `/update` check/download completes.
pub const WM_APP_UPDATE_READY: u32 = WM_APP + 9;

/// Custom Win32 message posted when an async system-control command completes.
pub const WM_APP_SYS_STATUS: u32 = WM_APP + 10;

/// Custom Win32 message posted when an async external plugin query finishes.
pub const WM_APP_PLUGIN_READY: u32 = WM_APP + 11;

/// Custom Win32 message posted when an async plugin action (`exec`, e.g. color picker) finishes.
pub const WM_APP_PLUGIN_ACTION_READY: u32 = WM_APP + 12;

/// Converts a Rust `&str` into a NUL-terminated UTF-16 `Vec<u16>` for Win32 `*W` APIs.
pub fn to_wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}
