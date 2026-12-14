//! Config file loading, first-run creation, live-reload watching, and error recovery.

pub mod schema;

use std::ffi::c_void;
use std::fs;
use std::path::{Path, PathBuf};

use notify::{Event, RecommendedWatcher, RecursiveMode, Watcher};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

use crate::logger;
use crate::win32::WM_APP_CONFIG_CHANGED;

pub use schema::FourConfig;

pub const DEFAULT_CONFIG_TOML: &str = include_str!("default_config.toml");

/// Returns `%APPDATA%\FOUR`.
pub fn config_dir() -> PathBuf {
    let base = std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("FOUR")
}

/// Returns `%APPDATA%\FOUR\config.toml`.
pub fn config_file_path() -> PathBuf {
    config_dir().join("config.toml")
}

/// Ensures `%APPDATA%\FOUR\config.toml` exists (writing the commented default on first run)
/// and parses it. On syntax error, returns `Err(message)` so the caller can keep the last good config.
pub fn load_or_create() -> (FourConfig, Option<String>) {
    let path = config_file_path();
    if !path.exists() {
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if let Err(err) = fs::write(&path, DEFAULT_CONFIG_TOML) {
            logger::error(&format!("Failed to write default config.toml: {err}"));
        } else {
            logger::info(&format!("Created default config at {}", path.display()));
        }
    }

    match load_from_path(&path) {
        Ok(cfg) => (cfg, None),
        Err(err) => {
            logger::error(&format!("Config parse error (using defaults): {err}"));
            (FourConfig::default(), Some(err))
        }
    }
}

pub fn load_from_path(path: &Path) -> Result<FourConfig, String> {
    let text = fs::read_to_string(path).map_err(|e| format!("Failed to read config.toml: {e}"))?;
    parse_toml(&text)
}

pub fn parse_toml(text: &str) -> Result<FourConfig, String> {
    let mut cfg: FourConfig = toml::from_str(text).map_err(|e| format!("config.toml: {e}"))?;
    // Clamp critical UI values to safe ranges.
    cfg.general.max_results = cfg.general.max_results.clamp(1, 16);
    cfg.window.width = cfg.window.width.clamp(420.0, 1400.0);
    cfg.theme.opacity = cfg.theme.opacity.clamp(0.4, 1.0);
    cfg.theme.font_size = cfg.theme.font_size.clamp(11.0, 28.0);
    Ok(cfg)
}

/// Starts a kernel `ReadDirectoryChangesW` watcher on `%APPDATA%\FOUR\` that posts
/// `WM_APP_CONFIG_CHANGED` whenever `config.toml` is modified. Zero idle CPU.
pub fn start_config_watcher(hwnd_raw: isize) -> Option<RecommendedWatcher> {
    let dir = config_dir();
    let _ = fs::create_dir_all(&dir);

    let mut watcher = notify::recommended_watcher(move |res: notify::Result<Event>| {
        if let Ok(event) = res {
            let touches_config = event.paths.iter().any(|p| {
                p.file_name()
                    .and_then(|n| n.to_str())
                    .map(|n| n.eq_ignore_ascii_case("config.toml"))
                    .unwrap_or(false)
            });
            if touches_config
                && (event.kind.is_modify() || event.kind.is_create() || event.kind.is_remove())
            {
                // SAFETY: Posting custom WM_APP message to our main window is thread-safe.
                unsafe {
                    let _ = PostMessageW(
                        Some(HWND(hwnd_raw as *mut c_void)),
                        WM_APP_CONFIG_CHANGED,
                        WPARAM(0),
                        LPARAM(0),
                    );
                }
            }
        }
    })
    .ok()?;

    if let Err(err) = watcher.watch(&dir, RecursiveMode::NonRecursive) {
        logger::error(&format!("Failed to watch config dir: {err}"));
        return None;
    }

    Some(watcher)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_embedded_config_parses_cleanly() {
        let cfg = parse_toml(DEFAULT_CONFIG_TOML).expect("default_config.toml must be valid TOML");
        assert_eq!(cfg.general.hotkey, "Alt+Space");
        assert_eq!(cfg.theme.mode, "system");
        assert_eq!(cfg.theme.backdrop, "mica");
        assert_eq!(cfg.aliases.get("vsc").map(String::as_str), Some("Visual Studio Code"));
    }

    #[test]
    fn broken_toml_returns_helpful_error() {
        let err = parse_toml("[theme\nmode = 123").unwrap_err();
        assert!(err.contains("config.toml"));
    }

    #[test]
    fn hex_rgb_parser_works() {
        assert_eq!(schema::parse_hex_rgb("#38BDF8"), Some((0x38, 0xBD, 0xF8)));
        assert_eq!(schema::parse_hex_rgb("invalid"), None);
    }
}
