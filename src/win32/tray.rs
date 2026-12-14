//! Native Win32 system tray icon and context menu (`Shell_NotifyIconW`).
//!
//! Implemented directly with `windows` so FOUR avoids pulling in `tray-icon`,
//! `muda`, and duplicate `windows-sys` crate versions.

use std::mem::size_of;
use std::path::PathBuf;

use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Shell::{
    NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW, Shell_NotifyIconW,
    ShellExecuteW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, DestroyMenu, GetCursorPos, IDI_APPLICATION, LoadIconW,
    MF_SEPARATOR, MF_STRING, SW_SHOWNORMAL, SetForegroundWindow, TPM_BOTTOMALIGN, TPM_LEFTALIGN,
    TPM_RIGHTBUTTON, TrackPopupMenu,
};
use windows::core::PCWSTR;

use super::{WM_APP_TRAY, to_wide_null};

const TRAY_ICON_UID: u32 = 1;

pub const MENU_ID_SHOW: usize = 1001;
pub const MENU_ID_RELOAD: usize = 1002;
pub const MENU_ID_OPEN_CONFIG: usize = 1003;
pub const MENU_ID_CHECK_UPDATE: usize = 1004;
pub const MENU_ID_QUIT: usize = 1005;

/// Adds the FOUR icon to the Windows notification area (system tray).
pub fn add_icon(hwnd: HWND, tooltip: &str) -> Result<(), String> {
    // Load our embedded FOUR icon (resource ID 1 from assets/four.rc), falling back to default.
    // SAFETY: Loading an embedded icon resource from our own module handle.
    let hicon = unsafe {
        GetModuleHandleW(None)
            .ok()
            .and_then(|hinst| LoadIconW(Some(hinst.into()), PCWSTR(1usize as *const u16)).ok())
            .or_else(|| LoadIconW(None, IDI_APPLICATION).ok())
    }
    .ok_or_else(|| "LoadIconW failed".to_string())?;

    let mut nid = NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: TRAY_ICON_UID,
        uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
        uCallbackMessage: WM_APP_TRAY,
        hIcon: hicon,
        ..Default::default()
    };

    let tip_utf16: Vec<u16> = tooltip.encode_utf16().take(nid.szTip.len() - 1).collect();
    nid.szTip[..tip_utf16.len()].copy_from_slice(&tip_utf16);

    // SAFETY: `nid` is fully initialized with `cbSize` set and belongs to `hwnd`.
    let ok = unsafe { Shell_NotifyIconW(NIM_ADD, &nid) };
    if !ok.as_bool() {
        return Err("Shell_NotifyIconW(NIM_ADD) failed".to_string());
    }
    Ok(())
}

/// Removes the FOUR icon from the system tray so no ghost icon lingers on exit.
pub fn remove_icon(hwnd: HWND) {
    let nid = NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: TRAY_ICON_UID,
        ..Default::default()
    };
    // SAFETY: `nid` identifies the icon registered by `add_icon`.
    unsafe {
        let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
    }
}

/// Displays the native Win32 popup menu at the current cursor position.
pub fn show_context_menu(hwnd: HWND) {
    // SAFETY: Standard Win32 popup menu lifecycle on the UI thread.
    unsafe {
        let Ok(menu) = CreatePopupMenu() else {
            return;
        };

        let show_lbl = to_wide_null("Show FOUR (Alt+Space)");
        let reload_lbl = to_wide_null("Reload Config");
        let open_cfg_lbl = to_wide_null("Open Config Folder");
        let update_lbl = to_wide_null("Check for Updates");
        let quit_lbl = to_wide_null("Quit");

        let _ = AppendMenuW(menu, MF_STRING, MENU_ID_SHOW, PCWSTR(show_lbl.as_ptr()));
        let _ = AppendMenuW(menu, MF_STRING, MENU_ID_RELOAD, PCWSTR(reload_lbl.as_ptr()));
        let _ = AppendMenuW(
            menu,
            MF_STRING,
            MENU_ID_OPEN_CONFIG,
            PCWSTR(open_cfg_lbl.as_ptr()),
        );
        let _ = AppendMenuW(
            menu,
            MF_STRING,
            MENU_ID_CHECK_UPDATE,
            PCWSTR(update_lbl.as_ptr()),
        );
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        let _ = AppendMenuW(menu, MF_STRING, MENU_ID_QUIT, PCWSTR(quit_lbl.as_ptr()));

        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);

        // Required by Microsoft docs so clicking outside dismisses the tray popup menu.
        let _ = SetForegroundWindow(hwnd);
        let _ = TrackPopupMenu(
            menu,
            TPM_LEFTALIGN | TPM_BOTTOMALIGN | TPM_RIGHTBUTTON,
            pt.x,
            pt.y,
            None,
            hwnd,
            None,
        );
        let _ = DestroyMenu(menu);
    }
}

/// Opens `%APPDATA%\FOUR` in Windows Explorer, creating the directory if it doesn't exist yet.
pub fn open_config_folder(hwnd: HWND) {
    let base = std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    let dir = base.join("FOUR");
    let _ = std::fs::create_dir_all(&dir);

    let verb = to_wide_null("open");
    let path = to_wide_null(&dir.to_string_lossy());

    // SAFETY: `verb` and `path` are valid NUL-terminated UTF-16 strings.
    unsafe {
        ShellExecuteW(
            Some(hwnd),
            PCWSTR(verb.as_ptr()),
            PCWSTR(path.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        );
    }
}
