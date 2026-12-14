//! Instant file search via voidtools Everything IPC (supports v1.4 and v1.5 / 1.5a).
//!
//! Runs on a dedicated worker thread blocked on `mpsc::recv()` (0 idle CPU) and uses
//! a generation counter to cancel stale keystrokes immediately.

use std::ffi::c_void;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;

use everything_ipc::wm::{EverythingClient, RequestFlags};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

use crate::logger;
use crate::win32::WM_APP_FILES_READY;

/// A single file or folder returned by Everything.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileHit {
    pub name: String,
    pub dir: String,
    pub full_path: String,
    pub is_folder: bool,
}

/// Current state of the asynchronous file search.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum FileSearchState {
    #[default]
    Idle,
    Searching,
    Results(Vec<FileHit>),
    NotRunning,
}

/// Shared slot for delivering file search results back to the UI thread.
pub type SharedFileResults = Arc<Mutex<Option<(u64, FileSearchState)>>>;

/// Handle held by the UI thread to dispatch cancellable Everything queries.
pub struct FileSearchWorker {
    tx: mpsc::Sender<(u64, String)>,
    generation: Arc<AtomicU64>,
}

impl FileSearchWorker {
    pub fn spawn(hwnd_raw: isize, shared: SharedFileResults) -> Self {
        let (tx, rx) = mpsc::channel::<(u64, String)>();
        let generation = Arc::new(AtomicU64::new(0));
        let gen_worker = Arc::clone(&generation);

        let _ = thread::Builder::new()
            .name("four-file-worker".to_string())
            .spawn(move || {
                // Blocks in OS kernel when idle -> 0 CPU cycles.
                while let Ok(mut job) = rx.recv() {
                    // Drain any newer queued keystrokes so we only run the latest query.
                    while let Ok(newer) = rx.try_recv() {
                        job = newer;
                    }

                    let (job_gen, query) = job;
                    if gen_worker.load(Ordering::Acquire) != job_gen {
                        continue;
                    }

                    let state = query_everything(&query, 15, None);

                    // Drop stale results if user typed again while Everything was answering.
                    if gen_worker.load(Ordering::Acquire) != job_gen {
                        continue;
                    }

                    if let Ok(mut guard) = shared.lock() {
                        *guard = Some((job_gen, state));
                    }

                    // SAFETY: Posting custom WM_APP message to our main window is thread-safe.
                    unsafe {
                        let _ = PostMessageW(
                            Some(HWND(hwnd_raw as *mut c_void)),
                            WM_APP_FILES_READY,
                            WPARAM(0),
                            LPARAM(0),
                        );
                    }
                }
            });

        Self { tx, generation }
    }

    /// Cancels any in-flight search (e.g. when user leaves `f ` mode or hides FOUR).
    pub fn cancel(&self) {
        self.generation.fetch_add(1, Ordering::Release);
    }

    /// Dispatches a new file search query, cancelling any previous in-flight query.
    pub fn request(&self, query: String) -> u64 {
        let job_gen = self.generation.fetch_add(1, Ordering::AcqRel) + 1;
        let _ = self.tx.send((job_gen, query));
        job_gen
    }

    pub fn current_generation(&self) -> u64 {
        self.generation.load(Ordering::Acquire)
    }
}

/// Queries voidtools Everything (tries default 1.4/1.5 instance, then `"1.5a"` alpha instance).
pub fn query_everything(
    query: &str,
    max_results: u32,
    preferred_instance: Option<&str>,
) -> FileSearchState {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return FileSearchState::Idle;
    }

    let client = connect_everything(preferred_instance);
    let Some(client) = client else {
        return FileSearchState::NotRunning;
    };

    let list = match client
        .query_wait(trimmed)
        .request_flags(RequestFlags::FileName | RequestFlags::Path)
        .max_results(max_results)
        .call()
    {
        Ok(list) => list,
        Err(err) => {
            logger::error(&format!("Everything IPC query failed: {err}"));
            return FileSearchState::NotRunning;
        }
    };

    let mut hits = Vec::with_capacity(list.len());
    for item in list.iter() {
        let Some(name) = item.get_string(RequestFlags::FileName) else {
            continue;
        };
        let dir = item.get_string(RequestFlags::Path).unwrap_or_default();
        let full_path = join_windows_path(&dir, &name);
        let is_folder = Path::new(&full_path).is_dir();
        hits.push(FileHit {
            name,
            dir,
            full_path,
            is_folder,
        });
    }

    FileSearchState::Results(hits)
}

fn connect_everything(preferred_instance: Option<&str>) -> Option<EverythingClient> {
    if let Some(inst) = preferred_instance.filter(|s| !s.is_empty()) {
        if let Ok(c) = EverythingClient::with_instance(Some(inst)) {
            return Some(c);
        }
    }
    if let Ok(c) = EverythingClient::new() {
        return Some(c);
    }
    EverythingClient::with_instance(Some("1.5a")).ok()
}

fn join_windows_path(dir: &str, name: &str) -> String {
    if dir.is_empty() {
        name.to_string()
    } else if dir.ends_with('\\') || dir.ends_with('/') {
        format!("{dir}{name}")
    } else {
        format!("{dir}\\{name}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn joins_windows_paths_cleanly() {
        assert_eq!(
            join_windows_path(r"C:\Users\ASUS\Documents", "laporan.docx"),
            r"C:\Users\ASUS\Documents\laporan.docx"
        );
        assert_eq!(
            join_windows_path(r"C:\", "Windows"),
            r"C:\Windows"
        );
    }
}
