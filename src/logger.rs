//! Zero-idle-CPU rotating file logger for FOUR.
//!
//! Writes log lines to `%LOCALAPPDATA%\FOUR\logs\four.log` only when events occur.
//! Uses no background thread and rotates to `four.log.1` when the file exceeds 1 MiB.

use std::fs::{self, File, OpenOptions};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

const MAX_LOG_BYTES: u64 = 1024 * 1024; // 1 MiB

static LOGGER: OnceLock<Mutex<FileLogger>> = OnceLock::new();

struct FileLogger {
    path: PathBuf,
    writer: Option<BufWriter<File>>,
}

impl FileLogger {
    fn open(path: PathBuf) -> Self {
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        rotate_if_needed(&path, MAX_LOG_BYTES);
        let file = OpenOptions::new().create(true).append(true).open(&path).ok();
        Self {
            path,
            writer: file.map(BufWriter::new),
        }
    }

    fn write_line(&mut self, level: &str, message: &str) {
        rotate_if_needed(&self.path, MAX_LOG_BYTES);
        if self.writer.is_none() {
            self.writer = OpenOptions::new()
                .create(true)
                .append(true)
                .open(&self.path)
                .ok()
                .map(BufWriter::new);
        }
        if let Some(writer) = self.writer.as_mut() {
            let secs = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0);
            let _ = writeln!(writer, "[{secs}] [{level}] {message}");
            let _ = writer.flush();
        }
    }
}

fn rotate_if_needed(path: &Path, max_bytes: u64) {
    if let Ok(meta) = fs::metadata(path) {
        if meta.len() >= max_bytes {
            let backup = path.with_extension("log.1");
            let _ = fs::remove_file(&backup);
            let _ = fs::rename(path, &backup);
        }
    }
}

/// Returns `%LOCALAPPDATA%\FOUR\logs`, falling back to the current directory if unset.
pub fn log_dir() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("FOUR").join("logs")
}

/// Initializes the global file logger once at startup.
pub fn init() -> PathBuf {
    let path = log_dir().join("four.log");
    let _ = LOGGER.set(Mutex::new(FileLogger::open(path.clone())));
    path
}

pub fn info(message: &str) {
    if let Some(lock) = LOGGER.get() {
        if let Ok(mut guard) = lock.lock() {
            guard.write_line("INFO", message);
        }
    }
}

pub fn error(message: &str) {
    if let Some(lock) = LOGGER.get() {
        if let Ok(mut guard) = lock.lock() {
            guard.write_line("ERROR", message);
        }
    }
}

/// Installs a panic hook that writes diagnostics to `crash.log` before `panic = "abort"`.
pub fn install_panic_hook() {
    std::panic::set_hook(Box::new(|panic_info| {
        let dir = log_dir();
        let _ = fs::create_dir_all(&dir);
        let crash_path = dir.join("crash.log");
        if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(&crash_path) {
            let secs = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0);
            let _ = writeln!(file, "[{secs}] PANIC: {panic_info}");
        }
        error(&format!("PANIC: {panic_info}"));
    }));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rotation_moves_oversized_log_to_backup() {
        let dir = std::env::temp_dir().join("four_logger_test");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let log_path = dir.join("four.log");
        fs::write(&log_path, vec![b'a'; 64]).unwrap();

        rotate_if_needed(&log_path, 32);

        assert!(!log_path.exists());
        assert!(dir.join("four.log.1").exists());

        let _ = fs::remove_dir_all(&dir);
    }
}
