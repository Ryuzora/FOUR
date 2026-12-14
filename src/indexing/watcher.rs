//! Event-driven Start Menu filesystem watcher using `notify` (`ReadDirectoryChangesW`).
//!
//! Sleeps inside the Windows kernel when no shortcuts are changing -> 0 idle CPU.

use std::sync::{Arc, Mutex};
use std::thread;

use notify::{Event, RecommendedWatcher, RecursiveMode, Watcher};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

use crate::core::ranker::AppEntry;
use crate::logger;
use crate::win32::{WM_APP_INDEX_UPDATED, shell_apps};

use super::{cache_file_path, save_cache};

/// Shared slot holding the latest freshly scanned app list for the UI thread to pick up.
pub type SharedAppIndex = Arc<Mutex<Option<Vec<AppEntry>>>>;

/// Starts a background refresh + kernel `ReadDirectoryChangesW` watcher on Start Menu folders.
///
/// Keeps the `RecommendedWatcher` alive until the returned handle is dropped.
pub fn start_app_watcher(
    hwnd_raw: isize,
    shared_index: SharedAppIndex,
) -> Option<RecommendedWatcher> {
    // 1. Trigger one background scan immediately so fresh apps update the cached list
    //    without ever blocking startup.
    let shared_clone = Arc::clone(&shared_index);
    thread::Builder::new()
        .name("four-init-scan".to_string())
        .spawn(move || {
            refresh_and_notify(hwnd_raw, &shared_clone);
        })
        .ok();

    // 2. Watch Start Menu folders via `notify` (`ReadDirectoryChangesW` on Windows).
    let shared_for_cb = Arc::clone(&shared_index);
    let mut watcher = notify::recommended_watcher(move |res: notify::Result<Event>| {
        if let Ok(event) = res {
            // Only re-scan on create/remove/modify events.
            if event.kind.is_create() || event.kind.is_remove() || event.kind.is_modify() {
                logger::info("Start Menu change detected; refreshing app index.");
                refresh_and_notify(hwnd_raw, &shared_for_cb);
            }
        }
    })
    .ok()?;

    for dir in shell_apps::start_menu_dirs() {
        if let Err(err) = watcher.watch(&dir, RecursiveMode::Recursive) {
            logger::error(&format!("Failed to watch Start Menu dir {}: {err}", dir.display()));
        }
    }

    Some(watcher)
}

fn refresh_and_notify(hwnd_raw: isize, shared_index: &SharedAppIndex) {
    let apps = shell_apps::scan_installed_apps();
    let count = apps.len();
    let cache_path = cache_file_path();
    if let Err(err) = save_cache(&cache_path, &apps) {
        logger::error(&err);
    }
    if let Ok(mut guard) = shared_index.lock() {
        *guard = Some(apps);
    }
    logger::info(&format!("App index refreshed: {count} apps indexed."));

    // SAFETY: Posting a custom WM_APP message to our main window HWND is thread-safe.
    unsafe {
        let _ = PostMessageW(
            Some(HWND(hwnd_raw as *mut std::ffi::c_void)),
            WM_APP_INDEX_UPDATED,
            WPARAM(0),
            LPARAM(0),
        );
    }
}
