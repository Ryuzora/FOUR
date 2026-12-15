//! Typed TOML configuration schema, built-in modern theme presets, and color parsers.

#![forbid(unsafe_code)]

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::core::router::SearchEngine;

pub const BUILTIN_THEMES: &[&str] = &["emerald", "dark", "light", "system"];

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct FourConfig {
    pub general: GeneralConfig,
    pub window: WindowConfig,
    pub layout: LayoutConfig,
    pub theme: ThemeConfig,
    pub files: FilesConfig,
    pub image: ImageConfig,
    pub plugins: PluginsConfig,
    pub search_engines: HashMap<String, SearchEngineEntry>,
    pub aliases: HashMap<String, String>,
    /// Loaded from `%APPDATA%\FOUR\themes\*.toml` (keyed by lowercase filename stem).
    #[serde(skip)]
    pub custom_themes: HashMap<String, CustomThemeFile>,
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
            layout: LayoutConfig::default(),
            theme: ThemeConfig::default(),
            files: FilesConfig::default(),
            image: ImageConfig::default(),
            plugins: PluginsConfig::default(),
            search_engines,
            aliases,
            custom_themes: HashMap::new(),
        }
    }
}

impl FourConfig {
    /// Returns all available theme names in display order:
    /// the 4 built-in presets followed by sorted custom `.toml` theme names.
    pub fn available_theme_names(&self) -> Vec<String> {
        let mut names: Vec<String> = BUILTIN_THEMES.iter().map(|s| (*s).to_string()).collect();
        let mut custom: Vec<String> = self
            .custom_themes
            .keys()
            .filter(|k| !BUILTIN_THEMES.contains(&k.as_str()))
            .cloned()
            .collect();
        custom.sort();
        names.extend(custom);
        names
    }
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
pub struct LayoutConfig {
    pub top_offset_percent: u32,
    pub search_bar_height: f32,
    pub row_height: f32,
    pub padding_x: f32,
    pub icon_size: f32,
    pub show_logo: bool,
    pub show_results_when_empty: bool,
    pub show_footer: String, // "auto" | "always" | "never"
    pub badge_style: String, // "icons" | "text" | "none"
    pub animate_show: bool,
}

impl Default for LayoutConfig {
    fn default() -> Self {
        Self {
            top_offset_percent: 17,
            search_bar_height: 60.0,
            row_height: 50.0,
            padding_x: 16.0,
            icon_size: 28.0,
            show_logo: true,
            show_results_when_empty: false,
            show_footer: "always".to_string(),
            badge_style: "icons".to_string(),
            animate_show: true,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct ThemeConfig {
    /// Built-in preset ("emerald" | "dark" | "light" | "system") OR custom filename stem from `%APPDATA%\FOUR\themes\<name>.toml`.
    pub mode: String,
    pub backdrop: String, // "mica" | "acrylic" | "solid"
    pub font_ui: String,
    pub font_mono: String,
    pub font_size: f32,
    /// "preset" | "system" | "#RRGGBB"
    pub accent: String,
    pub opacity: f32,
    #[serde(default)]
    pub colors: ThemeColorOverrides,
}

impl Default for ThemeConfig {
    fn default() -> Self {
        Self {
            mode: "emerald".to_string(),
            backdrop: "mica".to_string(),
            font_ui: "Segoe UI Variable".to_string(),
            font_mono: "Cascadia Mono".to_string(),
            font_size: 16.0,
            accent: "preset".to_string(),
            opacity: 0.88,
            colors: ThemeColorOverrides::default(),
        }
    }
}

/// Optional per-color hex overrides (`#RRGGBB` or `#RRGGBBAA`) applied on top of any preset.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ThemeColorOverrides {
    pub bg: Option<String>,
    pub bg_gradient: Option<[String; 2]>,
    pub border: Option<String>,
    pub text: Option<String>,
    pub subtext: Option<String>,
    pub placeholder: Option<String>,
    pub accent: Option<String>,
    pub selection_bg: Option<String>,
}

/// Standalone `.toml` theme file loaded from `%APPDATA%\FOUR\themes\<id>.toml`.
/// Supports either top-level color keys (`bg_gradient = [...]`, `accent = "#..."`)
/// or a nested `[colors]` section.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct CustomThemeFile {
    pub name: String,
    pub is_dark: bool,
    #[serde(flatten)]
    pub flat_colors: ThemeColorOverrides,
    #[serde(default)]
    pub colors: ThemeColorOverrides,
}

impl Default for CustomThemeFile {
    fn default() -> Self {
        Self {
            name: String::new(),
            is_dark: true,
            flat_colors: ThemeColorOverrides::default(),
            colors: ThemeColorOverrides::default(),
        }
    }
}

impl CustomThemeFile {
    /// Merges `[colors]` and top-level color fields (`[colors]` wins if both are specified).
    pub fn merged_colors(&self) -> ThemeColorOverrides {
        let a = &self.colors;
        let b = &self.flat_colors;
        ThemeColorOverrides {
            bg: a.bg.clone().or_else(|| b.bg.clone()),
            bg_gradient: a.bg_gradient.clone().or_else(|| b.bg_gradient.clone()),
            border: a.border.clone().or_else(|| b.border.clone()),
            text: a.text.clone().or_else(|| b.text.clone()),
            subtext: a.subtext.clone().or_else(|| b.subtext.clone()),
            placeholder: a.placeholder.clone().or_else(|| b.placeholder.clone()),
            accent: a.accent.clone().or_else(|| b.accent.clone()),
            selection_bg: a.selection_bg.clone().or_else(|| b.selection_bg.clone()),
        }
    }
}

/// Concrete RGBA colors resolved from a preset + user overrides (0..=255 RGB, 0.0..=1.0 alpha).
#[derive(Clone, Copy, Debug)]
pub struct RgbaColor {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: f32,
}

impl RgbaColor {
    pub const fn new(r: u8, g: u8, b: u8, a: f32) -> Self {
        Self { r, g, b, a }
    }
}

/// Base palette specification for each built-in named theme preset.
#[derive(Clone, Copy, Debug)]
pub struct PresetSpec {
    pub is_dark: bool,
    pub bg_start: (u8, u8, u8),
    pub bg_end: Option<(u8, u8, u8)>,
    pub border: RgbaColor,
    pub text: RgbaColor,
    pub subtext: RgbaColor,
    pub placeholder: RgbaColor,
    pub accent: (u8, u8, u8),
    pub row_selected_alpha: f32,
}

pub fn resolve_preset(name: &str, system_is_dark: bool) -> PresetSpec {
    match name.trim().to_ascii_lowercase().as_str() {
        "light" => PresetSpec {
            is_dark: false,
            bg_start: (248, 250, 253),
            bg_end: Some((239, 243, 250)),
            border: RgbaColor::new(15, 23, 42, 0.12),
            text: RgbaColor::new(18, 22, 31, 1.0),
            subtext: RgbaColor::new(92, 102, 122, 1.0),
            placeholder: RgbaColor::new(138, 147, 166, 1.0),
            accent: (16, 163, 127),
            row_selected_alpha: 0.12,
        },
        "dark" => PresetSpec {
            is_dark: true,
            bg_start: (22, 23, 29),
            bg_end: Some((16, 17, 22)),
            border: RgbaColor::new(255, 255, 255, 0.11),
            text: RgbaColor::new(244, 245, 249, 1.0),
            subtext: RgbaColor::new(156, 163, 180, 1.0),
            placeholder: RgbaColor::new(118, 125, 142, 1.0),
            accent: (88, 178, 255),
            row_selected_alpha: 0.13,
        },
        "system" => {
            if system_is_dark {
                resolve_preset("emerald", true)
            } else {
                resolve_preset("light", false)
            }
        }
        // Default: "emerald" — FOUR Signature Clover theme
        _ => PresetSpec {
            is_dark: true,
            bg_start: (19, 26, 24),
            bg_end: Some((16, 19, 26)),
            border: RgbaColor::new(52, 211, 153, 0.20),
            text: RgbaColor::new(242, 246, 245, 1.0),
            subtext: RgbaColor::new(155, 169, 166, 1.0),
            placeholder: RgbaColor::new(114, 128, 126, 1.0),
            accent: (42, 208, 148),
            row_selected_alpha: 0.15,
        },
    }
}

/// Returns whether the active theme (`mode`) is dark, checking custom `.toml` themes first.
pub fn resolve_is_dark(
    mode: &str,
    custom_themes: &HashMap<String, CustomThemeFile>,
    system_is_dark: bool,
) -> bool {
    let key = mode.trim().to_ascii_lowercase();
    if let Some(custom) = custom_themes.get(&key) {
        return custom.is_dark;
    }
    resolve_preset(&key, system_is_dark).is_dark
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
            max_file_results: 25,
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
#[serde(default)]
pub struct PluginsConfig {
    /// Plugin folder IDs disabled by the user via `/plugins`.
    pub disabled: Vec<String>,
    /// Default timeout in milliseconds for external process plugins.
    pub default_timeout_ms: u64,
}

impl Default for PluginsConfig {
    fn default() -> Self {
        Self {
            disabled: Vec::new(),
            default_timeout_ms: 3000,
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

/// Parses `#RRGGBB` into `(r, g, b)`.
pub fn parse_hex_rgb(hex: &str) -> Option<(u8, u8, u8)> {
    let rgba = parse_hex_rgba(hex)?;
    Some((rgba.r, rgba.g, rgba.b))
}

/// Parses `#RRGGBB` or `#RRGGBBAA` into `RgbaColor`.
pub fn parse_hex_rgba(hex: &str) -> Option<RgbaColor> {
    let clean = hex.trim().strip_prefix('#')?;
    match clean.len() {
        6 => {
            let r = u8::from_str_radix(&clean[0..2], 16).ok()?;
            let g = u8::from_str_radix(&clean[2..4], 16).ok()?;
            let b = u8::from_str_radix(&clean[4..6], 16).ok()?;
            Some(RgbaColor::new(r, g, b, 1.0))
        }
        8 => {
            let r = u8::from_str_radix(&clean[0..2], 16).ok()?;
            let g = u8::from_str_radix(&clean[2..4], 16).ok()?;
            let b = u8::from_str_radix(&clean[4..6], 16).ok()?;
            let a = u8::from_str_radix(&clean[6..8], 16).ok()?;
            Some(RgbaColor::new(r, g, b, f32::from(a) / 255.0))
        }
        _ => None,
    }
}
