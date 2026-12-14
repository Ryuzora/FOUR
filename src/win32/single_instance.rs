//! Single-instance guard using a named Win32 mutex.
//!
//! If FOUR is already running, launching `four.exe` a second time posts a
//! `WM_APP_SHOW` message to the existing hidden window and exits immediately.

use windows::Win32::Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, LPARAM, WPARAM};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::WindowsAndMessaging::{FindWindowW, PostMessageW};
use windows::core::PCWSTR;

use super::{WM_APP_SHOW, to_wide_null};

const MUTEX_NAME: &str = "Local\\FOUR_Launcher_SingleInstance";

/// Keeps the single-instance mutex alive for the lifetime of the process.
pub struct InstanceGuard {
    handle: HANDLE,
}

impl Drop for InstanceGuard {
    fn drop(&mut self) {
        if !self.handle.is_invalid() {
            // SAFETY: `self.handle` was created by `CreateMutexW` and is owned by this guard.
            unsafe {
                let _ = CloseHandle(self.handle);
            }
        }
    }
}

/// Attempts to acquire the single-instance mutex.
///
/// Returns `Some(InstanceGuard)` if this is the primary instance.
/// Returns `None` if another instance is already running (after waking it up).
pub fn acquire_or_wake_existing(window_class: &str) -> Option<InstanceGuard> {
    let mutex_wide = to_wide_null(MUTEX_NAME);

    // SAFETY: `mutex_wide` is a valid NUL-terminated UTF-16 string.
    let handle = unsafe { CreateMutexW(None, false, PCWSTR(mutex_wide.as_ptr())) }.ok()?;

    // SAFETY: `GetLastError` is called immediately after `CreateMutexW`.
    let already_exists = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;

    if already_exists {
        let class_wide = to_wide_null(window_class);
        // SAFETY: `class_wide` is a valid NUL-terminated UTF-16 string.
        if let Ok(hwnd) = unsafe { FindWindowW(PCWSTR(class_wide.as_ptr()), PCWSTR::null()) } {
            if !hwnd.is_invalid() {
                // SAFETY: Posting a custom `WM_APP_*` message to our own existing window is safe.
                unsafe {
                    let _ = PostMessageW(Some(hwnd), WM_APP_SHOW, WPARAM(0), LPARAM(0));
                }
            }
        }
        // SAFETY: Close the duplicate handle before exiting.
        unsafe {
            let _ = CloseHandle(handle);
        }
        return None;
    }

    Some(InstanceGuard { handle })
}
