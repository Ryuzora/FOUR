//! Typed TOML configuration schema with sensible defaults for every field.

#![forbid(unsafe_code)]

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::core::router::SearchEngine;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct FourConfig {
    pub general: GeneralConfig,
    pub window: WindowConfig,
    pub theme: ThemeConfig,
    pub files: FilesConfig,
    pub image: ImageConfig,
    pub search_engines: HashMap<String, SearchEngineEntry>,
    pub aliases: HashMap<String, String>,
}

impl Default for FourConfig {
    fn default() -> Self {
        let mut search_engines = HashMap::new();
        for eng in SearchEngine::defaults() {
            search_engines.insert(
                eng.command,
                SearchEngineEntry {
                    aliases: eng.aliases,
                    name: eng.name,
                    url: eng.url_template,
                },
            );
        }

        let mut aliases = HashMap::new();
        aliases.insert("vsc".to_string(), "Visual Studio Code".to_string());
        aliases.insert("wt".to_string(), "Windows Terminal".to_string());
        aliases.insert("np".to_string(), "Notepad".to_string());

        Self {
            general: GeneralConfig::default(),
            window: WindowConfig::default(),
            theme: ThemeConfig::default(),
            files: FilesConfig::default(),
            image: ImageConfig::default(),
            search_engines,
            aliases,
        }
    }
}

impl FourConfig {
    pub fn to_search_engines(&self) -> Vec<SearchEngine> {
        let mut out: Vec<SearchEngine> = self
            .search_engines
            .iter()
            .map(|(cmd, entry)| SearchEngine {
                command: cmd.trim().trim_start_matches('/').to_ascii_lowercase(),
                aliases: entry
                    .aliases
                    .iter()
                    .map(|a| a.trim().trim_start_matches('/').to_ascii_lowercase())
                    .filter(|a| !a.is_empty())
                    .collect(),
                name: entry.name.clone(),
                url_template: entry.url.clone(),
            })
            .collect();
        // Keep Google first so fallback web search uses Google when configured.
        out.sort_by(|a, b| {
            let a_google = a.name.eq_ignore_ascii_case("Google");
            let b_google = b.name.eq_ignore_ascii_case("Google");
            b_google.cmp(&a_google).then_with(|| a.command.cmp(&b.command))
        });
        out
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct GeneralConfig {
    pub hotkey: String,
    pub start_on_login: bool,
    pub max_results: usize,
    pub hide_on_focus_loss: bool,
    pub update_repo: String,
}

impl Default for GeneralConfig {
    fn default() -> Self {
        Self {
            hotkey: "Alt+Space".to_string(),
            start_on_login: false,
            max_results: 8,
            hide_on_focus_loss: true,
            update_repo: "Ryuzora/FOUR".to_string(),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct WindowConfig {
    pub width: f32,
    pub position: String,
}

impl Default for WindowConfig {
    fn default() -> Self {
        Self {
            width: 680.0,
            position: "cursor_top_third".to_string(),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct ThemeConfig {
    pub mode: String,     // "system" | "dark" | "light"
    pub backdrop: String, // "mica" | "acrylic" | "solid"
    pub font_ui: String,
    pub font_mono: String,
    pub font_size: f32,
    pub accent: String,   // "system" or "#RRGGBB"
    pub opacity: f32,
}

impl Default for ThemeConfig {
    fn default() -> Self {
        Self {
            mode: "system".to_string(),
            backdrop: "mica".to_string(),
            font_ui: "Segoe UI Variable".to_string(),
            font_mono: "Cascadia Mono".to_string(),
            font_size: 16.0,
            accent: "system".to_string(),
            opacity: 0.86,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct FilesConfig {
    pub everything_instance: String,
    pub max_file_results: u32,
}

impl Default for FilesConfig {
    fn default() -> Self {
        Self {
            everything_instance: String::new(),
            max_file_results: 15,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct ImageConfig {
    pub save_dir: String,
    pub lens_url: String,
    pub ocr_max_dimension: u32,
}

impl Default for ImageConfig {
    fn default() -> Self {
        Self {
            save_dir: r"%USERPROFILE%\Pictures\FOUR".to_string(),
            lens_url: "https://lens.google.com/".to_string(),
            ocr_max_dimension: 2048,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SearchEngineEntry {
    #[serde(default)]
    pub aliases: Vec<String>,
    pub name: String,
    pub url: String,
}

/// Parses a `#RRGGBB` hex color string into `(r, g, b)`.
pub fn parse_hex_rgb(hex: &str) -> Option<(u8, u8, u8)> {
    let clean = hex.trim().strip_prefix('#')?;
    if clean.len() != 6 {
        return None;
    }
    let r = u8::from_str_radix(&clean[0..2], 16).ok()?;
    let g = u8::from_str_radix(&clean[2..4], 16).ok()?;
    let b = u8::from_str_radix(&clean[4..6], 16).ok()?;
    Some((r, g, b))
}
