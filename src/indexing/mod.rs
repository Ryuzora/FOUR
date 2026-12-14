//! App index cache (`%LOCALAPPDATA%\FOUR\cache\apps.postcard`) & background indexing.

pub mod watcher;

use std::fs;
use std::path::{Path, PathBuf};

use crate::core::ranker::AppEntry;
use crate::logger;

const CACHE_MAGIC: &[u8; 4] = b"FR01";

/// Returns `%LOCALAPPDATA%\FOUR\cache\apps.postcard`.
pub fn cache_file_path() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("FOUR").join("cache").join("apps.postcard")
}

/// Loads the cached app index from disk (< 1 ms for ~500 apps).
/// Returns `None` if missing, corrupted, or from an incompatible schema version.
pub fn load_cache(path: &Path) -> Option<Vec<AppEntry>> {
    let bytes = fs::read(path).ok()?;
    if bytes.len() < CACHE_MAGIC.len() || &bytes[..CACHE_MAGIC.len()] != CACHE_MAGIC {
        return None;
    }
    postcard::from_bytes(&bytes[CACHE_MAGIC.len()..]).ok()
}

/// Atomically writes the app index cache (`postcard` format with `FR01` version header).
pub fn save_cache(path: &Path, apps: &[AppEntry]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("Create cache dir failed: {e}"))?;
    }
    let payload = postcard::to_allocvec(apps).map_err(|e| format!("Postcard serialize failed: {e}"))?;
    let mut out = Vec::with_capacity(CACHE_MAGIC.len() + payload.len());
    out.extend_from_slice(CACHE_MAGIC);
    out.extend_from_slice(&payload);

    let tmp = path.with_extension("postcard.tmp");
    fs::write(&tmp, &out).map_err(|e| format!("Write cache tmp failed: {e}"))?;
    if let Err(err) = fs::rename(&tmp, path) {
        let _ = fs::remove_file(path);
        fs::rename(&tmp, path).map_err(|e| format!("Replace cache failed ({err}; {e})"))?;
    }
    logger::info(&format!(
        "Saved {} apps to cache ({} bytes)",
        apps.len(),
        out.len()
    ));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn postcard_cache_roundtrip_and_version_check() {
        let dir = std::env::temp_dir().join("four_cache_test");
        let _ = fs::remove_dir_all(&dir);
        let path = dir.join("apps.postcard");

        let apps = vec![AppEntry {
            id: "app:notepad".to_string(),
            name: "Notepad".to_string(),
            launch_target: r"C:\Windows\notepad.exe".to_string(),
            file_path: Some(r"C:\Windows\notepad.exe".to_string()),
            apps_folder_id: None,
            is_uwp: false,
        }];

        save_cache(&path, &apps).unwrap();
        let loaded = load_cache(&path).unwrap();
        assert_eq!(loaded, apps);

        // Corrupt magic header -> returns None cleanly instead of panicking.
        fs::write(&path, b"BAD0payload").unwrap();
        assert!(load_cache(&path).is_none());

        let _ = fs::remove_dir_all(&dir);
    }
}
