//! Config file loading, first-run creation, theme persistence, live-reload watching, and error recovery.

pub mod schema;

use std::collections::HashMap;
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

/// Returns `%APPDATA%\FOUR\themes` (where users drop custom `<name>.toml` theme files).
pub fn themes_dir() -> PathBuf {
    config_dir().join("themes")
}

/// Returns `%APPDATA%\FOUR\plugins` (where users drop custom plugin folders).
pub fn plugins_dir() -> PathBuf {
    config_dir().join("plugins")
}

/// Scans `dir` (`%APPDATA%\FOUR\themes\`) for `*.toml` custom theme files.
/// Keyed by lowercase filename stem (e.g. `catppuccin.toml` -> `"catppuccin"`).
pub fn load_custom_themes(dir: &Path) -> HashMap<String, schema::CustomThemeFile> {
    let _ = fs::create_dir_all(dir);
    let mut map = HashMap::new();
    let Ok(entries) = fs::read_dir(dir) else {
        return map;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let is_toml = path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.eq_ignore_ascii_case("toml"))
            .unwrap_or(false);
        if !is_toml {
            continue;
        }
        let Some(stem) = path
            .file_stem()
            .and_then(|s| s.to_str())
            .map(|s| s.trim().to_ascii_lowercase())
        else {
            continue;
        };
        if stem.is_empty() {
            continue;
        }
        match fs::read_to_string(&path) {
            Ok(raw) => match parse_theme_toml(&raw, &stem) {
                Ok(theme_file) => {
                    map.insert(stem, theme_file);
                }
                Err(err) => {
                    logger::error(&format!("Skipping invalid theme {}: {err}", path.display()));
                }
            },
            Err(err) => {
                logger::error(&format!("Could not read theme {}: {err}", path.display()));
            }
        }
    }
    map
}

pub fn parse_theme_toml(text: &str, fallback_name: &str) -> Result<schema::CustomThemeFile, String> {
    let mut parsed: schema::CustomThemeFile =
        toml::from_str(text).map_err(|e| format!("{e}"))?;
    if parsed.name.trim().is_empty() {
        parsed.name = fallback_name.to_string();
    }
    Ok(parsed)
}

/// Ensures `%APPDATA%\FOUR\config.toml` exists (writing the commented default on first run)
/// and parses it. On syntax error, returns `(default, Some(err))` so the caller can show the banner.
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

    let _ = fs::create_dir_all(themes_dir());
    let _ = fs::create_dir_all(plugins_dir());

    match load_from_path(&path) {
        Ok(cfg) => (cfg, None),
        Err(err) => {
            logger::error(&format!("Config parse error (using defaults): {err}"));
            let mut fallback = FourConfig::default();
            fallback.custom_themes = load_custom_themes(&themes_dir());
            (fallback, Some(err))
        }
    }
}

pub fn load_from_path(path: &Path) -> Result<FourConfig, String> {
    let text = fs::read_to_string(path).map_err(|e| format!("Failed to read config.toml: {e}"))?;
    let mut cfg = parse_toml(&text)?;
    let t_dir = path
        .parent()
        .map(|p| p.join("themes"))
        .unwrap_or_else(themes_dir);
    cfg.custom_themes = load_custom_themes(&t_dir);
    Ok(cfg)
}

pub fn parse_toml(text: &str) -> Result<FourConfig, String> {
    let mut cfg: FourConfig = toml::from_str(text).map_err(|e| format!("config.toml: {e}"))?;
    // Clamp critical UI/layout values to safe ranges.
    cfg.general.max_results = cfg.general.max_results.clamp(1, 16);
    cfg.window.width = cfg.window.width.clamp(420.0, 1400.0);
    cfg.layout.top_offset_percent = cfg.layout.top_offset_percent.clamp(5, 55);
    cfg.layout.search_bar_height = cfg.layout.search_bar_height.clamp(44.0, 90.0);
    cfg.layout.row_height = cfg.layout.row_height.clamp(38.0, 80.0);
    cfg.layout.padding_x = cfg.layout.padding_x.clamp(8.0, 36.0);
    cfg.layout.icon_size = cfg.layout.icon_size.clamp(18.0, 44.0);
    cfg.theme.opacity = cfg.theme.opacity.clamp(0.35, 1.0);
    cfg.theme.font_size = cfg.theme.font_size.clamp(11.0, 28.0);
    Ok(cfg)
}

/// Updates `mode = "..."` inside `[theme]` in `config.toml` while preserving all comments and user edits!
pub fn persist_theme_mode(new_mode: &str) -> Result<(), String> {
    let path = config_file_path();
    if !path.exists() {
        let _ = load_or_create();
    }
    let existing = fs::read_to_string(&path).unwrap_or_else(|_| DEFAULT_CONFIG_TOML.to_string());
    let updated = update_theme_mode_in_toml(&existing, new_mode);
    fs::write(&path, updated).map_err(|e| format!("Failed saving theme to config.toml: {e}"))
}

fn update_theme_mode_in_toml(toml_text: &str, new_mode: &str) -> String {
    let mut in_theme_section = false;
    let mut replaced = false;
    let mut out_lines: Vec<String> = Vec::new();

    for line in toml_text.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            if in_theme_section && !replaced {
                out_lines.push(format!("mode = \"{new_mode}\""));
                replaced = true;
            }
            in_theme_section = trimmed.eq_ignore_ascii_case("[theme]");
            out_lines.push(line.to_string());
            continue;
        }

        if in_theme_section && !replaced && !trimmed.starts_with('#') {
            if let Some((key, rest)) = line.split_once('=') {
                if key.trim() == "mode" {
                    // Preserve any trailing inline comment if present.
                    let comment_suffix = rest
                        .find('#')
                        .map(|idx| format!("  {}", &rest[idx..]))
                        .unwrap_or_default();
                    out_lines.push(format!("mode = \"{new_mode}\"{comment_suffix}"));
                    replaced = true;
                    continue;
                }
            }
        }

        out_lines.push(line.to_string());
    }

    if in_theme_section && !replaced {
        out_lines.push(format!("mode = \"{new_mode}\""));
    } else if !replaced {
        out_lines.push(String::new());
        out_lines.push("[theme]".to_string());
        out_lines.push(format!("mode = \"{new_mode}\""));
    }

    let mut joined = out_lines.join("\n");
    joined.push('\n');
    joined
}

/// Persists `disabled = [...]` inside `[plugins]` in `config.toml`, preserving comments.
pub fn persist_disabled_plugins(disabled: &[String]) -> Result<(), String> {
    let path = config_file_path();
    if !path.exists() {
        let _ = load_or_create();
    }
    let existing = fs::read_to_string(&path).unwrap_or_else(|_| DEFAULT_CONFIG_TOML.to_string());
    let updated = update_disabled_plugins_in_toml(&existing, disabled);
    fs::write(&path, updated).map_err(|e| format!("Failed saving plugins state: {e}"))
}

fn update_disabled_plugins_in_toml(toml_text: &str, disabled: &[String]) -> String {
    let formatted_list: Vec<String> = disabled
        .iter()
        .map(|s| format!("\"{}\"", s.replace('"', "\\\"")))
        .collect();
    let replacement_line = format!("disabled = [{}]", formatted_list.join(", "));

    let mut in_plugins_section = false;
    let mut replaced = false;
    let mut out_lines: Vec<String> = Vec::new();

    for line in toml_text.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            if in_plugins_section && !replaced {
                out_lines.push(replacement_line.clone());
                replaced = true;
            }
            in_plugins_section = trimmed.eq_ignore_ascii_case("[plugins]");
            out_lines.push(line.to_string());
            continue;
        }

        if in_plugins_section && !replaced && !trimmed.starts_with('#') {
            if let Some((key, _)) = line.split_once('=') {
                if key.trim() == "disabled" {
                    out_lines.push(replacement_line.clone());
                    replaced = true;
                    continue;
                }
            }
        }

        out_lines.push(line.to_string());
    }

    if in_plugins_section && !replaced {
        out_lines.push(replacement_line);
    } else if !replaced {
        out_lines.push(String::new());
        out_lines.push("[plugins]".to_string());
        out_lines.push(replacement_line);
    }

    let mut joined = out_lines.join("\n");
    joined.push('\n');
    joined
}

/// Starts a kernel `ReadDirectoryChangesW` watcher on `%APPDATA%\FOUR\` (including `themes\` and `plugins\`)
/// that posts `WM_APP_CONFIG_CHANGED` whenever `config.toml`, themes, or plugin files change. Zero idle CPU.
pub fn start_config_watcher(hwnd_raw: isize) -> Option<RecommendedWatcher> {
    let dir = config_dir();
    let _ = fs::create_dir_all(&dir);
    let _ = fs::create_dir_all(themes_dir());
    let _ = fs::create_dir_all(plugins_dir());

    let mut watcher = notify::recommended_watcher(move |res: notify::Result<Event>| {
        if let Ok(event) = res {
            let touches_watched = event.paths.iter().any(|p| {
                p.extension()
                    .and_then(|e| e.to_str())
                    .map(|e| {
                        e.eq_ignore_ascii_case("toml")
                            || e.eq_ignore_ascii_case("rhai")
                            || e.eq_ignore_ascii_case("ps1")
                            || e.eq_ignore_ascii_case("py")
                    })
                    .unwrap_or(false)
            });
            if touches_watched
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

    if let Err(err) = watcher.watch(&dir, RecursiveMode::Recursive) {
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
        assert_eq!(cfg.theme.mode, "emerald");
        assert_eq!(cfg.theme.backdrop, "mica");
        assert!(!cfg.layout.show_results_when_empty);
        assert_eq!(cfg.layout.badge_style, "icons");
        assert_eq!(
            cfg.aliases.get("vsc").map(String::as_str),
            Some("Visual Studio Code")
        );
    }

    #[test]
    fn broken_toml_returns_helpful_error() {
        let err = parse_toml("[theme\nmode = 123").unwrap_err();
        assert!(err.contains("config.toml"));
    }

    #[test]
    fn hex_rgb_and_rgba_parser_works() {
        assert_eq!(schema::parse_hex_rgb("#38BDF8"), Some((0x38, 0xBD, 0xF8)));
        let c = schema::parse_hex_rgba("#10B98180").unwrap();
        assert_eq!((c.r, c.g, c.b), (0x10, 0xB9, 0x81));
        assert!((c.a - (128.0 / 255.0)).abs() < 0.01);
        assert!(schema::parse_hex_rgb("invalid").is_none());
    }

    #[test]
    fn theme_mode_updater_preserves_comments_and_sections() {
        let updated = update_theme_mode_in_toml(DEFAULT_CONFIG_TOML, "catppuccin");
        let parsed = parse_toml(&updated).unwrap();
        assert_eq!(parsed.theme.mode, "catppuccin");
        assert!(updated.contains("# FOUR Launcher Configuration"));
    }

    #[test]
    fn custom_theme_file_parses_flat_and_sectioned_colors() {
        let flat = r##"
            name = "Catppuccin Mocha"
            is_dark = true
            bg_gradient = ["#1E1E2E", "#181825"]
            accent = "#CBA6F7"
        "##;
        let t1 = parse_theme_toml(flat, "catppuccin").unwrap();
        assert_eq!(t1.name, "Catppuccin Mocha");
        assert!(t1.is_dark);
        let m1 = t1.merged_colors();
        assert_eq!(m1.accent.as_deref(), Some("#CBA6F7"));
        assert!(m1.bg_gradient.is_some());

        let sectioned = r##"
            name = "Latte"
            is_dark = false
            [colors]
            bg = "#EFF1F5"
            accent = "#8839EF"
        "##;
        let t2 = parse_theme_toml(sectioned, "latte").unwrap();
        assert!(!t2.is_dark);
        assert_eq!(t2.merged_colors().bg.as_deref(), Some("#EFF1F5"));
    }
}
