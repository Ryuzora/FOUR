//! Unpackaged Windows 11 Media Control via WinRT
//! `GlobalSystemMediaTransportControlsSessionManager` + `SendInput` fallback.
//!
//! Performance & architecture rules:
//! - Uses `windows-future::join()` on a worker thread (NO `tokio` async runtime).
//! - Never holds background subscriptions while FOUR is hidden -> 0 idle CPU.

use std::ffi::c_void;
use std::mem::size_of;
use std::sync::{Arc, Mutex};
use std::thread;

use windows::Media::Control::{
    GlobalSystemMediaTransportControlsSession as MediaSession,
    GlobalSystemMediaTransportControlsSessionManager as MediaSessionManager,
    GlobalSystemMediaTransportControlsSessionPlaybackStatus as PlaybackStatus,
};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_KEYBOARD, KEYBD_EVENT_FLAGS, KEYBDINPUT, KEYEVENTF_KEYUP, SendInput,
    VIRTUAL_KEY, VK_MEDIA_NEXT_TRACK, VK_MEDIA_PLAY_PAUSE, VK_MEDIA_PREV_TRACK,
};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

use crate::logger;

use super::WM_APP_MEDIA_READY;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaCommand {
    TogglePlayPause,
    Play,
    Pause,
    Next,
    Prev,
}

/// Snapshot of a single Windows media session (Spotify, YouTube in browser, VLC, etc.).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MediaSessionInfo {
    pub index: usize,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub source_app: String,
    pub is_playing: bool,
}

/// Shared slot for delivering queried media sessions back to the UI thread.
pub type SharedMediaSessions = Arc<Mutex<Option<Vec<MediaSessionInfo>>>>;

/// Spawns a one-shot background query for all active media sessions and posts `WM_APP_MEDIA_READY`.
pub fn query_sessions_async(hwnd_raw: isize, shared: SharedMediaSessions) {
    let _ = thread::Builder::new()
        .name("four-media-query".to_string())
        .spawn(move || {
            let sessions = query_sessions_blocking();
            if let Ok(mut guard) = shared.lock() {
                *guard = Some(sessions);
            }
            // SAFETY: Posting custom WM_APP message to our main window is thread-safe.
            unsafe {
                let _ = PostMessageW(
                    Some(HWND(hwnd_raw as *mut c_void)),
                    WM_APP_MEDIA_READY,
                    WPARAM(0),
                    LPARAM(0),
                );
            }
        });
}

/// Executes a media control command on a background thread (with `SendInput` fallback)
/// and refreshes the session snapshot once the media app updates its GSMTC metadata.
pub fn send_command_async(
    hwnd_raw: isize,
    session_index: Option<usize>,
    cmd: MediaCommand,
    shared: SharedMediaSessions,
) {
    let _ = thread::Builder::new()
        .name("four-media-cmd".to_string())
        .spawn(move || {
            let before_titles: Vec<String> = query_sessions_blocking()
                .into_iter()
                .map(|s| s.title)
                .collect();

            let _ = control_session_blocking(session_index, cmd);

            let post_sessions = |sessions: Vec<MediaSessionInfo>| {
                if let Ok(mut guard) = shared.lock() {
                    *guard = Some(sessions);
                }
                // SAFETY: Thread-safe custom message to main window.
                unsafe {
                    let _ = PostMessageW(
                        Some(HWND(hwnd_raw as *mut c_void)),
                        WM_APP_MEDIA_READY,
                        WPARAM(0),
                        LPARAM(0),
                    );
                }
            };

            match cmd {
                MediaCommand::Next | MediaCommand::Prev => {
                    // Spotify/browsers acknowledge skip immediately, then update track metadata ~150-600 ms later.
                    for delay_ms in [220u64, 450u64] {
                        thread::sleep(std::time::Duration::from_millis(delay_ms));
                        let latest = query_sessions_blocking();
                        let latest_titles: Vec<String> =
                            latest.iter().map(|s| s.title.clone()).collect();
                        post_sessions(latest);
                        if latest_titles != before_titles {
                            break;
                        }
                    }
                }
                _ => {
                    thread::sleep(std::time::Duration::from_millis(80));
                    post_sessions(query_sessions_blocking());
                }
            }
        });
}

/// Queries all active Windows media sessions synchronously (must be called off the UI thread).
fn query_sessions_blocking() -> Vec<MediaSessionInfo> {
    let mut results = Vec::new();

    // SAFETY: MTA COM init/uninit scoped to this worker thread.
    unsafe {
        let hr = CoInitializeEx(None, COINIT_MULTITHREADED);
        let should_uninit = hr.is_ok();

        if let Ok(op) = MediaSessionManager::RequestAsync() {
            if let Ok(manager) = op.join() {
                if let Ok(list) = manager.GetSessions() {
                    let count = list.Size().unwrap_or(0);
                    for i in 0..count {
                        if let Ok(session) = list.GetAt(i) {
                            if let Some(info) = read_session_info(i as usize, &session) {
                                results.push(info);
                            }
                        }
                    }
                }
            }
        }

        if should_uninit {
            CoUninitialize();
        }
    }

    results
}

fn read_session_info(index: usize, session: &MediaSession) -> Option<MediaSessionInfo> {
    let raw_app = session
        .SourceAppUserModelId()
        .map(|s| s.to_string_lossy())
        .unwrap_or_default();
    let source_app = prettify_app_id(&raw_app);

    let is_playing = session
        .GetPlaybackInfo()
        .and_then(|info| info.PlaybackStatus())
        .map(|status| status == PlaybackStatus::Playing)
        .unwrap_or(false);

    let (title, artist, album) = session
        .TryGetMediaPropertiesAsync()
        .ok()
        .and_then(|op| op.join().ok())
        .map(|props| {
            let t = props.Title().map(|s| s.to_string_lossy()).unwrap_or_default();
            let a = props.Artist().map(|s| s.to_string_lossy()).unwrap_or_default();
            let al = props.AlbumTitle().map(|s| s.to_string_lossy()).unwrap_or_default();
            (t, a, al)
        })
        .unwrap_or_default();

    let display_title = if title.trim().is_empty() {
        format!("{source_app} Media")
    } else {
        title
    };

    Some(MediaSessionInfo {
        index,
        title: display_title,
        artist,
        album,
        source_app,
        is_playing,
    })
}

fn control_session_blocking(
    session_index: Option<usize>,
    cmd: MediaCommand,
) -> Result<(), String> {
    let mut handled = false;

    // SAFETY: MTA COM init/uninit scoped to this worker thread.
    unsafe {
        let hr = CoInitializeEx(None, COINIT_MULTITHREADED);
        let should_uninit = hr.is_ok();

        if let Ok(op) = MediaSessionManager::RequestAsync() {
            if let Ok(manager) = op.join() {
                let target = if let Some(idx) = session_index {
                    manager
                        .GetSessions()
                        .ok()
                        .and_then(|list| list.GetAt(idx as u32).ok())
                } else {
                    manager.GetCurrentSession().ok()
                };

                if let Some(session) = target {
                    let res = match cmd {
                        MediaCommand::TogglePlayPause => {
                            session.TryTogglePlayPauseAsync().and_then(|op| op.join())
                        }
                        MediaCommand::Play => session.TryPlayAsync().and_then(|op| op.join()),
                        MediaCommand::Pause => session.TryPauseAsync().and_then(|op| op.join()),
                        MediaCommand::Next => session.TrySkipNextAsync().and_then(|op| op.join()),
                        MediaCommand::Prev => {
                            session.TrySkipPreviousAsync().and_then(|op| op.join())
                        }
                    };
                    if let Ok(true) = res {
                        handled = true;
                        logger::info(&format!("Media control ({cmd:?}) sent via GSMTC."));
                    }
                }
            }
        }

        if should_uninit {
            CoUninitialize();
        }
    }

    if !handled {
        send_media_vk_fallback(cmd);
    }

    Ok(())
}

/// Fallback when no WinRT media session responds: sends standard Windows media virtual keys.
fn send_media_vk_fallback(cmd: MediaCommand) {
    let vk: VIRTUAL_KEY = match cmd {
        MediaCommand::TogglePlayPause | MediaCommand::Play | MediaCommand::Pause => {
            VK_MEDIA_PLAY_PAUSE
        }
        MediaCommand::Next => VK_MEDIA_NEXT_TRACK,
        MediaCommand::Prev => VK_MEDIA_PREV_TRACK,
    };

    let inputs = [
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: vk,
                    dwFlags: KEYBD_EVENT_FLAGS(0),
                    ..Default::default()
                },
            },
        },
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: vk,
                    dwFlags: KEYEVENTF_KEYUP,
                    ..Default::default()
                },
            },
        },
    ];

    // SAFETY: Standard Win32 SendInput with 2 properly sized INPUT structs.
    unsafe {
        let _ = SendInput(&inputs, size_of::<INPUT>() as i32);
    }
    logger::info(&format!("Media control ({cmd:?}) sent via SendInput fallback."));
}

fn prettify_app_id(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return "Media".to_string();
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.contains("spotify") {
        return "Spotify".to_string();
    }
    if lower.contains("chrome") {
        return "Chrome".to_string();
    }
    if lower.contains("msedge") || lower.contains("edge") {
        return "Edge".to_string();
    }
    if lower.contains("firefox") {
        return "Firefox".to_string();
    }
    if lower.contains("brave") {
        return "Brave".to_string();
    }
    if lower.contains("vlc") {
        return "VLC".to_string();
    }
    // Strip `.exe` or UWP package suffix if present.
    let base = trimmed
        .rsplit('\\')
        .next()
        .unwrap_or(trimmed)
        .split('!')
        .next()
        .unwrap_or(trimmed)
        .strip_suffix(".exe")
        .or_else(|| trimmed.strip_suffix(".EXE"))
        .unwrap_or(trimmed);
    base.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prettifies_common_media_source_ids() {
        assert_eq!(prettify_app_id("Spotify.exe"), "Spotify");
        assert_eq!(prettify_app_id("msedge.exe"), "Edge");
        assert_eq!(prettify_app_id("Chrome"), "Chrome");
    }
}
