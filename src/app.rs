//! Central application state machine (UI-independent, pure safe Rust).

#![forbid(unsafe_code)]

use crate::config::FourConfig;
use crate::core::frecency::FrecencyStore;
use crate::core::ranker::{AppEntry, AppRanker, RankSignals, substring_utf16_indices};
use crate::core::router::{
    Route, SearchEngine, ShellKind, detect_url, detect_windows_path, route_input,
};
use crate::core::{Action, IconRef, MediaAction, ResultItem};
use crate::input::TextInput;
use crate::plugins::PluginRegistry;
use crate::providers::files::FileSearchState;
use crate::providers::image_ops::AttachedImage;
use crate::providers::{calc, commands};

const MAX_STORED_RESULTS: usize = 64;

/// Multi-line scrollable inline card used for `/help [topic]`, `> cmd` output, and `/ocr`.
#[derive(Clone, Debug)]
pub struct OutputPanel {
    pub title: String,
    pub body: String,
    pub scroll_line: usize,
}

impl OutputPanel {
    pub fn new(title: String, body: String) -> Self {
        Self {
            title,
            body,
            scroll_line: 0,
        }
    }

    pub fn line_count(&self) -> usize {
        self.body.lines().count().max(1)
    }
}

/// Lightweight process summary supplied by Win32 only while `/kill` mode is active.
#[derive(Clone, Debug)]
pub struct KillCandidate {
    pub pid: u32,
    pub name: String,
}

/// Pure-Rust view of an active Windows media session for the `/m` Now Playing card.
#[derive(Clone, Debug)]
pub struct MediaCardSession {
    pub index: usize,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub source_app: String,
    pub is_playing: bool,
}

pub struct AppState {
    pub input: TextInput,
    pub selected_index: usize,
    pub scroll_offset: usize,
    pub results: Vec<ResultItem>,
    pub output_panel: Option<OutputPanel>,
    pub visible: bool,
    pub caret_visible: bool,
    pub fade_alpha: f32,
    pub browsing_empty: bool,
    pub preview_theme: Option<String>,
    was_in_theme_picker: bool,
    pub status_message: Option<String>,
    pub config_error: Option<String>,
    pub config: FourConfig,
    pub attached_image: Option<AttachedImage>,
    pub plugins: PluginRegistry,
    plugin_async_results: Option<Vec<ResultItem>>,
    pending_external_plugin: Option<(String, String, String)>,
    apps: Vec<AppEntry>,
    ranker: AppRanker,
    signals: RankSignals,
    frecency_store: FrecencyStore,
    engines: Vec<SearchEngine>,
    processes: Vec<KillCandidate>,
    file_state: FileSearchState,
    media_sessions: Option<Vec<MediaCardSession>>,
}

impl Default for AppState {
    fn default() -> Self {
        let mut signals = RankSignals::default();
        signals
            .aliases
            .insert("vsc".to_string(), "Visual Studio Code".to_string());
        signals
            .aliases
            .insert("wt".to_string(), "Windows Terminal".to_string());
        signals
            .aliases
            .insert("np".to_string(), "Notepad".to_string());

        let frecency_store = FrecencyStore::load(&FrecencyStore::file_path());
        frecency_store.sync_to_signals(&mut signals);

        Self {
            input: TextInput::default(),
            selected_index: 0,
            scroll_offset: 0,
            results: Vec::new(),
            output_panel: None,
            visible: false,
            caret_visible: true,
            fade_alpha: 1.0,
            browsing_empty: false,
            preview_theme: None,
            was_in_theme_picker: false,
            status_message: None,
            config_error: None,
            config: FourConfig::default(),
            attached_image: None,
            plugins: PluginRegistry::default(),
            plugin_async_results: None,
            pending_external_plugin: None,
            apps: Vec::new(),
            ranker: AppRanker::default(),
            signals,
            frecency_store,
            engines: SearchEngine::defaults(),
            processes: Vec::new(),
            file_state: FileSearchState::Idle,
            media_sessions: None,
        }
    }
}

impl AppState {
    pub fn apply_config(&mut self, cfg: FourConfig) {
        self.signals.aliases = cfg.aliases.clone();
        self.engines = cfg.to_search_engines();
        self.plugins
            .reload(&crate::config::plugins_dir(), &cfg.plugins.disabled);
        self.config = cfg;
        self.config_error = None;
        if self.visible {
            self.refresh_results();
        }
    }

    pub fn take_pending_external_plugin(&mut self) -> Option<(String, String, String)> {
        self.pending_external_plugin.take()
    }

    pub fn set_plugin_async_results(&mut self, items: Vec<ResultItem>) {
        self.plugin_async_results = Some(items);
        if self.visible {
            self.refresh_results();
        }
    }

    pub fn max_results(&self) -> usize {
        self.config.general.max_results.clamp(1, 16)
    }

    /// Returns the theme mode that should currently be rendered (live preview if browsing `/theme`,
    /// otherwise the committed `config.theme.mode`).
    pub fn effective_theme_mode(&self) -> &str {
        self.preview_theme
            .as_deref()
            .unwrap_or(&self.config.theme.mode)
    }

    /// Returns the currently visible slice of results in the scroll viewport.
    pub fn visible_results(&self) -> &[ResultItem] {
        if self.results.is_empty() {
            return &[];
        }
        let start = self.scroll_offset.min(self.results.len() - 1);
        let end = (start + self.max_results()).min(self.results.len());
        &self.results[start..end]
    }

    pub fn record_selected_launch(&mut self, item_id: &str) {
        if !item_id.starts_with("app:") {
            return;
        }
        let q = self.input.text().to_string();
        self.frecency_store.record_launch(&q, item_id);
        self.frecency_store.sync_to_signals(&mut self.signals);
        let _ = self.frecency_store.save(&FrecencyStore::file_path());
    }

    pub fn set_apps(&mut self, apps: Vec<AppEntry>) {
        self.apps = apps;
        if self.visible {
            self.refresh_results();
        }
    }

    pub fn set_processes(&mut self, processes: Vec<KillCandidate>) {
        self.processes = processes;
    }

    pub fn set_file_state(&mut self, state: FileSearchState) {
        self.file_state = state;
        if self.visible {
            self.refresh_results();
        }
    }

    pub fn set_media_sessions(&mut self, sessions: Vec<MediaCardSession>) {
        self.media_sessions = Some(sessions);
        if self.visible {
            self.refresh_results();
        }
    }

    pub fn active_file_query(&self) -> Option<String> {
        match route_input(self.input.text(), &self.engines) {
            Route::Files { query } if !query.is_empty() => Some(query),
            _ => None,
        }
    }

    pub fn needs_media_query(&self) -> bool {
        matches!(
            route_input(self.input.text(), &self.engines),
            Route::Media { .. }
        ) && self.media_sessions.is_none()
    }

    pub fn needs_process_snapshot(&self) -> bool {
        matches!(
            route_input(self.input.text(), &self.engines),
            Route::Kill { .. }
        ) && self.processes.is_empty()
    }

    pub fn set_attached_image(&mut self, img: Option<AttachedImage>) {
        self.attached_image = img;
        self.selected_index = 0;
        self.scroll_offset = 0;
        self.output_panel = None;
        self.refresh_results();
    }

    pub fn on_show(&mut self) {
        self.visible = true;
        self.caret_visible = true;
        self.fade_alpha = if self.config.layout.animate_show {
            0.22
        } else {
            1.0
        };
        if self.input.text().is_empty() {
            self.browsing_empty = false;
        }
        self.status_message = None;
        self.processes.clear();
        self.media_sessions = None;
        self.refresh_results();
    }

    pub fn on_hide(&mut self) {
        self.visible = false;
        self.fade_alpha = 1.0;
        self.browsing_empty = false;
        self.preview_theme = None;
        self.was_in_theme_picker = false;
        self.status_message = None;
        self.processes.clear();
        self.file_state = FileSearchState::Idle;
        self.media_sessions = None;
        self.plugin_async_results = None;
        self.pending_external_plugin = None;
    }

    /// Clears transient query/image state after a completed launch action.
    pub fn clear_after_launch(&mut self) {
        self.input.clear();
        self.attached_image = None;
        self.output_panel = None;
        self.selected_index = 0;
        self.scroll_offset = 0;
        self.browsing_empty = false;
        self.preview_theme = None;
        self.was_in_theme_picker = false;
        self.status_message = None;
    }

    pub fn on_input_changed(&mut self) {
        self.caret_visible = true;
        self.selected_index = 0;
        self.scroll_offset = 0;
        self.browsing_empty = false;
        self.status_message = None;
        self.output_panel = None;
        self.plugin_async_results = None;
        self.pending_external_plugin = None;
        let route = route_input(self.input.text(), &self.engines);
        if !matches!(route, Route::Kill { .. }) {
            self.processes.clear();
        }
        if !matches!(route, Route::Media { .. }) {
            self.media_sessions = None;
        }
        match route {
            Route::Files { ref query } if !query.is_empty() => {
                self.file_state = FileSearchState::Searching;
            }
            _ => {
                self.file_state = FileSearchState::Idle;
            }
        }
        self.refresh_results();
    }

    pub fn try_tab_autocomplete(&mut self) -> bool {
        let all_themes = self.config.available_theme_names();

        // Smart autofill & cycling inside the `/theme` picker:
        if parse_theme_picker_query(self.input.text()).is_some() {
            let selected_slug = self
                .selected_result()
                .and_then(|item| extract_theme_slug(&item.id))
                .map(str::to_string);

            if let Some(slug) = selected_slug {
                let target = format!("/theme {slug}");
                if !self.input.text().trim().eq_ignore_ascii_case(&target) {
                    self.input.clear();
                    self.input.insert_str(&target);
                    self.on_input_changed();
                    return true;
                }
                // Already filled `/theme <slug>` -> Tab cycles to the next available theme!
                if !all_themes.is_empty() {
                    let cur_pos = all_themes
                        .iter()
                        .position(|t| t.eq_ignore_ascii_case(&slug))
                        .unwrap_or(0);
                    let next_slug = &all_themes[(cur_pos + 1) % all_themes.len()];
                    let next_target = format!("/theme {next_slug}");
                    self.input.clear();
                    self.input.insert_str(&next_target);
                    self.on_input_changed();
                    return true;
                }
            }
        }

        if let Some(completed) =
            commands::autocomplete(self.input.text(), &self.engines, &all_themes)
        {
            self.input.clear();
            self.input.insert_str(&completed);
            self.on_input_changed();
            return true;
        }
        if let Some(body) = self.input.text().trim_start().strip_prefix('/') {
            if !body.contains(' ') {
                let q = body.to_ascii_lowercase();
                if let Some(completed) = self.plugins.autocomplete_command(&q) {
                    self.input.clear();
                    self.input.insert_str(&completed);
                    self.on_input_changed();
                    return true;
                }
            }
        }
        false
    }

    pub fn move_selection_up(&mut self) {
        if let Some(ref mut panel) = self.output_panel {
            panel.scroll_line = panel.scroll_line.saturating_sub(1);
            return;
        }
        if self.results.is_empty() {
            return;
        }
        if self.selected_index == 0 {
            self.selected_index = self.results.len() - 1;
        } else {
            self.selected_index -= 1;
        }
        self.keep_selection_in_viewport();
        self.sync_theme_preview();
    }

    pub fn move_selection_down(&mut self) {
        if let Some(ref mut panel) = self.output_panel {
            let max_scroll = panel.line_count().saturating_sub(4);
            panel.scroll_line = (panel.scroll_line + 1).min(max_scroll);
            return;
        }
        // Pressing Down on a compact empty search bar expands your top frecency apps!
        if self.results.is_empty()
            && self.input.text().trim().is_empty()
            && self.attached_image.is_none()
            && !self.browsing_empty
        {
            self.browsing_empty = true;
            self.refresh_results();
            return;
        }
        if self.results.is_empty() {
            return;
        }
        self.selected_index = (self.selected_index + 1) % self.results.len();
        self.keep_selection_in_viewport();
        self.sync_theme_preview();
    }

    /// Mouse-wheel scrolling for either the open OutputPanel or the result list viewport.
    pub fn scroll_by(&mut self, lines_down: i32) -> bool {
        if let Some(ref mut panel) = self.output_panel {
            let max_scroll = panel.line_count().saturating_sub(4);
            let next = if lines_down > 0 {
                (panel.scroll_line + lines_down as usize).min(max_scroll)
            } else {
                panel.scroll_line.saturating_sub((-lines_down) as usize)
            };
            if next != panel.scroll_line {
                panel.scroll_line = next;
                return true;
            }
            return false;
        }

        let vis = self.max_results();
        if self.results.len() <= vis {
            return false;
        }
        let max_offset = self.results.len() - vis;
        let next = if lines_down > 0 {
            (self.scroll_offset + lines_down as usize).min(max_offset)
        } else {
            self.scroll_offset.saturating_sub((-lines_down) as usize)
        };
        if next != self.scroll_offset {
            self.scroll_offset = next;
            if self.selected_index < self.scroll_offset {
                self.selected_index = self.scroll_offset;
            } else if self.selected_index >= self.scroll_offset + vis {
                self.selected_index = self.scroll_offset + vis - 1;
            }
            self.sync_theme_preview();
            return true;
        }
        false
    }

    /// Selects a visible row index (`0..visible_results().len()`). Returns `true` if changed.
    pub fn select_visible_row(&mut self, visible_row: usize) -> bool {
        let abs = self.scroll_offset + visible_row;
        if abs < self.results.len() && abs != self.selected_index {
            self.selected_index = abs;
            self.sync_theme_preview();
            true
        } else {
            false
        }
    }

    pub fn keep_selection_in_viewport(&mut self) {
        let vis = self.max_results();
        if self.results.is_empty() {
            self.scroll_offset = 0;
            return;
        }
        if self.selected_index < self.scroll_offset {
            self.scroll_offset = self.selected_index;
        } else if self.selected_index >= self.scroll_offset + vis {
            self.scroll_offset = self.selected_index + 1 - vis;
        }
        let max_offset = self.results.len().saturating_sub(vis);
        if self.scroll_offset > max_offset {
            self.scroll_offset = max_offset;
        }
    }

    pub fn selected_result(&self) -> Option<&ResultItem> {
        self.results.get(self.selected_index)
    }

    pub fn refresh_results(&mut self) {
        // When an image is attached via Ctrl+V and user hasn't typed a non-command prefix,
        // show ONLY the image commands (/qr, /lens, /ocr, /copy, /save).
        if self.attached_image.is_some() {
            let trimmed = self.input.text().trim();
            if trimmed.is_empty() || trimmed.starts_with('/') {
                self.preview_theme = None;
                self.was_in_theme_picker = false;
                let mut cmds: Vec<ResultItem> = commands::query_commands(trimmed, &[])
                    .into_iter()
                    .filter(|item| {
                        let name = item.title.trim_start_matches('/');
                        commands::find_spec(name)
                            .map(|s| s.requires_image)
                            .unwrap_or(false)
                    })
                    .collect();
                cmds.truncate(MAX_STORED_RESULTS);
                self.results = cmds;
                self.clamp_selection();
                return;
            }
        }

        // Compact floating search bar when summoned empty (unless user configured show_results_when_empty or pressed Down).
        if self.input.text().trim().is_empty()
            && !self.config.layout.show_results_when_empty
            && !self.browsing_empty
        {
            self.preview_theme = None;
            self.was_in_theme_picker = false;
            self.results.clear();
            self.selected_index = 0;
            self.scroll_offset = 0;
            return;
        }

        let input_snapshot = self.input.text().to_string();
        let entering_unfiltered_theme_picker = !self.was_in_theme_picker
            && matches!(parse_theme_picker_query(&input_snapshot), Some(""));

        let route = route_input(&input_snapshot, &self.engines);
        self.results = match route {
            Route::Shell {
                shell,
                elevated,
                command,
            } => self.build_shell_results(shell, elevated, &command),
            Route::AdminApps { query } => self.build_app_results(&query, true),
            Route::Command { raw } => {
                if let Some(filter) = parse_theme_picker_query(&raw) {
                    self.build_theme_picker_results(filter)
                } else if let Some(filter) = parse_plugins_manager_query(&raw) {
                    self.build_plugins_manager_results(filter)
                } else if let Some(plugin_items) = self.try_build_plugin_command_results(&raw) {
                    plugin_items
                } else {
                    let mut cmds = commands::query_commands(&raw, &self.engines);
                    let q_lower = crate::core::command_args::CommandArgs::parse(&raw).name;
                    cmds.extend(self.plugins.enabled_command_items(&q_lower));
                    cmds.sort_by(|a, b| b.score.cmp(&a.score).then_with(|| a.title.cmp(&b.title)));
                    cmds.truncate(MAX_STORED_RESULTS);
                    cmds
                }
            }
            Route::Calc { expr } => self.build_calc_results(&expr),
            Route::WebSearch { engine, query } => self.build_web_results(&engine, &query),
            Route::Files { query } => self.build_file_results(&query),
            Route::Media { query } => self.build_media_results(&query),
            Route::Kill { query } => self.build_kill_results(&query),
            Route::Default { query } => self.build_default_results(&query),
        };

        if entering_unfiltered_theme_picker {
            let active = self.config.theme.mode.trim().to_ascii_lowercase();
            if let Some(pos) = self
                .results
                .iter()
                .position(|it| extract_theme_slug(&it.id) == Some(active.as_str()))
            {
                self.selected_index = pos;
            }
        }

        self.clamp_selection();
        self.sync_theme_preview();
    }

    fn sync_theme_preview(&mut self) {
        if !self.visible || parse_theme_picker_query(self.input.text()).is_none() {
            self.preview_theme = None;
            self.was_in_theme_picker = false;
            return;
        }
        self.was_in_theme_picker = true;
        self.preview_theme = self
            .selected_result()
            .and_then(|it| extract_theme_slug(&it.id))
            .map(str::to_string);
    }

    fn clamp_selection(&mut self) {
        if self.selected_index >= self.results.len() {
            self.selected_index = 0;
        }
        self.keep_selection_in_viewport();
    }

    fn build_theme_picker_results(&self, filter: &str) -> Vec<ResultItem> {
        let q = filter.trim().to_ascii_lowercase();
        let active = self.config.theme.mode.trim().to_ascii_lowercase();
        let mut items = Vec::new();

        let builtins = [
            ("emerald", "FOUR Signature Clover — dark emerald glass preset"),
            ("dark", "Minimal Slate — neutral dark glass preset"),
            ("light", "Clean Daylight — crisp light glass preset"),
            ("system", "Auto Windows 11 — follows OS dark/light mode"),
        ];

        for (id, desc) in builtins {
            if !q.is_empty() && !id.contains(&q) && !desc.to_ascii_lowercase().contains(&q) {
                continue;
            }
            let is_active = active == id;
            let title = if is_active {
                format!("{id}  (Active)")
            } else {
                id.to_string()
            };
            let match_indices = substring_utf16_indices(&title, &q);
            items.push(ResultItem {
                id: format!("theme:builtin:{id}"),
                provider_id: "commands",
                title,
                subtitle: format!("Built-in preset · {desc}"),
                icon: IconRef::Builtin("PALETTE"),
                score: if id == q { 6000 } else { 5000 },
                match_indices,
                primary: Action::Custom {
                    provider: "commands",
                    payload: format!("/theme {id}"),
                },
                secondary: Some(Action::Custom {
                    provider: "commands",
                    payload: "/theme folder".to_string(),
                }),
                elevated: None,
                primary_hint: Some("Apply & Save".to_string()),
                secondary_hint: Some("Themes Folder".to_string()),
                help_text: Some(format!(
                    "Theme: {id}\n{desc}\n\n• Enter: Apply & save to config.toml\n• Shift+Enter: Open %APPDATA%\\FOUR\\themes\\\n• Esc: Revert live preview"
                )),
            });
        }

        let mut custom_keys: Vec<&String> = self
            .config
            .custom_themes
            .keys()
            .filter(|k| !crate::config::schema::BUILTIN_THEMES.contains(&k.as_str()))
            .collect();
        custom_keys.sort();

        for key in custom_keys {
            let Some(ct) = self.config.custom_themes.get(key) else {
                continue;
            };
            if !q.is_empty()
                && !key.contains(&q)
                && !ct.name.to_ascii_lowercase().contains(&q)
            {
                continue;
            }
            let is_active = active == *key;
            let title = if is_active {
                format!("{key}  (Active)")
            } else {
                key.clone()
            };
            let mode_tag = if ct.is_dark { "dark" } else { "light" };
            let match_indices = substring_utf16_indices(&title, &q);
            items.push(ResultItem {
                id: format!("theme:custom:{key}"),
                provider_id: "commands",
                title,
                subtitle: format!(
                    "{} ({mode_tag}) · themes\\{key}.toml · Shift+Enter open themes folder",
                    ct.name
                ),
                icon: IconRef::Builtin("PALETTE"),
                score: if key == &q { 5900 } else { 4800 },
                match_indices,
                primary: Action::Custom {
                    provider: "commands",
                    payload: format!("/theme {key}"),
                },
                secondary: Some(Action::Custom {
                    provider: "commands",
                    payload: "/theme folder".to_string(),
                }),
                elevated: None,
                primary_hint: Some("Apply & Save".to_string()),
                secondary_hint: Some("Themes Folder".to_string()),
                help_text: Some(format!(
                    "Custom Theme: {} ({mode_tag})\nFile: %APPDATA%\\FOUR\\themes\\{key}.toml\n\n• Enter: Apply & save to config.toml\n• Shift+Enter: Open themes folder\n• Esc: Revert live preview",
                    ct.name
                )),
            });
        }

        if q.is_empty() || "folder".contains(&q) || "themes".contains(&q) {
            items.push(ResultItem {
                id: "theme:open_folder".to_string(),
                provider_id: "commands",
                title: "Open Custom Themes Folder".to_string(),
                subtitle:
                    "Opens %APPDATA%\\FOUR\\themes\\ — drop any .toml theme file here to install it live"
                        .to_string(),
                icon: IconRef::Builtin("DIR"),
                score: 4000,
                match_indices: Vec::new(),
                primary: Action::Custom {
                    provider: "commands",
                    payload: "/theme folder".to_string(),
                },
                secondary: None,
                elevated: None,
                primary_hint: None,
                secondary_hint: None,
                help_text: None,
            });
        }

        items.truncate(MAX_STORED_RESULTS);
        items
    }

    fn build_plugins_manager_results(&self, filter: &str) -> Vec<ResultItem> {
        let q = filter.trim().to_ascii_lowercase();
        let mut items = Vec::new();

        for plugin in &self.plugins.plugins {
            let cmds_list: Vec<String> = plugin
                .manifest
                .commands
                .iter()
                .map(|c| format!("/{}", c.normalized_command()))
                .collect();
            let cmds_str = if cmds_list.is_empty() {
                "no commands".to_string()
            } else {
                cmds_list.join(", ")
            };

            if !q.is_empty()
                && !plugin.id.contains(&q)
                && !plugin.manifest.plugin.name.to_ascii_lowercase().contains(&q)
                && !cmds_str.to_ascii_lowercase().contains(&q)
            {
                continue;
            }

            let status = if let Some(ref err) = plugin.load_error {
                format!("Error: {err}")
            } else if plugin.enabled {
                "Enabled".to_string()
            } else {
                "Disabled".to_string()
            };
            let ver = if plugin.manifest.plugin.version.is_empty() {
                String::new()
            } else {
                format!(" v{}", plugin.manifest.plugin.version)
            };
            let title = format!("{}{ver}  [{status}]", plugin.manifest.plugin.name);
            let match_indices = substring_utf16_indices(&title, &q);
            items.push(ResultItem {
                id: format!("plugin_mgr:{}", plugin.id),
                provider_id: "plugins",
                title,
                subtitle: format!(
                    "{} · {} · {} · Enter toggle · Shift+Enter open folder",
                    plugin.kind.label(),
                    cmds_str,
                    plugin.manifest.plugin.description
                ),
                icon: IconRef::Builtin(if plugin.enabled { "ZAP" } else { "INFO" }),
                score: if plugin.enabled { 5000 } else { 4500 },
                match_indices,
                primary: Action::Custom {
                    provider: "commands",
                    payload: format!("/plugins toggle {}", plugin.id),
                },
                secondary: Some(Action::LaunchTarget {
                    target: plugin.dir.to_string_lossy().to_string(),
                    elevated: false,
                }),
                elevated: None,
                primary_hint: Some(if plugin.enabled {
                    "Disable".to_string()
                } else {
                    "Enable".to_string()
                }),
                secondary_hint: Some("Open Folder".to_string()),
                help_text: Some(format!(
                    "Plugin: {}{ver}\nType: {}\nStatus: {status}\nCommands: {cmds_str}\n\n{}\n\nFolder: {}",
                    plugin.manifest.plugin.name,
                    plugin.kind.label(),
                    plugin.manifest.plugin.description,
                    plugin.dir.display()
                )),
            });
        }

        if items.is_empty() && q.is_empty() {
            items.push(ResultItem {
                id: "plugin_mgr:empty".to_string(),
                provider_id: "plugins",
                title: "No plugins installed yet".to_string(),
                subtitle: "Drop plugin folders into %APPDATA%\\FOUR\\plugins\\ (see plugins/ on GitHub)".to_string(),
                icon: IconRef::Builtin("INFO"),
                score: 4200,
                match_indices: Vec::new(),
                primary: Action::Custom {
                    provider: "commands",
                    payload: "/plugins folder".to_string(),
                },
                secondary: None,
                elevated: None,
                primary_hint: None,
                secondary_hint: None,
                help_text: None,
            });
        }

        if q.is_empty() || "folder".contains(&q) {
            items.push(ResultItem {
                id: "plugin_mgr:folder".to_string(),
                provider_id: "plugins",
                title: "Open Plugins Folder".to_string(),
                subtitle: "Opens %APPDATA%\\FOUR\\plugins\\ — drop any plugin folder here to load live".to_string(),
                icon: IconRef::Builtin("DIR"),
                score: 3900,
                match_indices: Vec::new(),
                primary: Action::Custom {
                    provider: "commands",
                    payload: "/plugins folder".to_string(),
                },
                secondary: None,
                elevated: None,
                primary_hint: None,
                secondary_hint: None,
                help_text: None,
            });
        }

        if q.is_empty() || "reload".contains(&q) {
            items.push(ResultItem {
                id: "plugin_mgr:reload".to_string(),
                provider_id: "plugins",
                title: "Reload All Plugins".to_string(),
                subtitle: "Re-scan %APPDATA%\\FOUR\\plugins\\ and recompile Rhai scripts".to_string(),
                icon: IconRef::Builtin("REFRESH"),
                score: 3800,
                match_indices: Vec::new(),
                primary: Action::Custom {
                    provider: "commands",
                    payload: "/plugins reload".to_string(),
                },
                secondary: None,
                elevated: None,
                primary_hint: None,
                secondary_hint: None,
                help_text: None,
            });
        }

        items.truncate(MAX_STORED_RESULTS);
        items
    }

    fn try_build_plugin_command_results(&mut self, raw: &str) -> Option<Vec<ResultItem>> {
        let body = raw.trim_start().strip_prefix('/')?;
        let (cmd_raw, query) = if let Some(idx) = body.find(char::is_whitespace) {
            (&body[..idx], body[idx + 1..].trim())
        } else {
            (body.trim(), "")
        };
        if cmd_raw.is_empty() {
            return None;
        }
        let cmd_lower = cmd_raw.to_ascii_lowercase();
        let (plugin_id, plugin_name, icon_tag) = {
            let (plugin, spec) = self.plugins.find_command(&cmd_lower)?;
            (
                plugin.id.clone(),
                plugin.manifest.plugin.name.clone(),
                crate::plugins::resolve_icon_tag(&spec.icon),
            )
        };

        let timeout = self.config.plugins.default_timeout_ms;
        if let Some(mut items) = self
            .plugins
            .evaluate_sync(&plugin_id, &cmd_lower, query, timeout)
        {
            items.truncate(MAX_STORED_RESULTS);
            return Some(items);
        }

        // Tier C External query plugin: return async results if already arrived, else queue worker.
        if let Some(ref ready) = self.plugin_async_results {
            let mut items = ready.clone();
            items.truncate(MAX_STORED_RESULTS);
            return Some(items);
        }

        self.pending_external_plugin = Some((plugin_id, cmd_lower, query.to_string()));
        Some(vec![ResultItem {
            id: "plugin:loading".to_string(),
            provider_id: "plugins",
            title: format!("Running {plugin_name}..."),
            subtitle: "Executing plugin on background worker thread".to_string(),
            icon: IconRef::Builtin(icon_tag),
            score: 1000,
            match_indices: Vec::new(),
            primary: Action::NoOp,
            secondary: None,
            elevated: None,
                primary_hint: None,
                secondary_hint: None,
                help_text: None,
        }])
    }

    fn build_shell_results(
        &self,
        shell: ShellKind,
        elevated: bool,
        command: &str,
    ) -> Vec<ResultItem> {
        let (label, badge) = match (shell, elevated) {
            (ShellKind::Cmd, false) => ("Run in cmd", "CMD"),
            (ShellKind::PowerShell, false) => ("Run in PowerShell", "PS"),
            (ShellKind::Cmd, true) => ("Run in Admin cmd (UAC)", "ADMIN"),
            (ShellKind::PowerShell, true) => ("Run in Admin PowerShell (UAC)", "ADMIN"),
        };

        if command.is_empty() {
            return vec![ResultItem {
                id: "shell:empty".to_string(),
                provider_id: "shell",
                title: format!("{label}..."),
                subtitle: if elevated {
                    "Type a command and press Enter (triggers Windows UAC)".to_string()
                } else {
                    "Enter = run inline (hidden) · Shift+Enter = open in Windows Terminal"
                        .to_string()
                },
                icon: IconRef::Builtin(badge),
                score: 1000,
                match_indices: Vec::new(),
                primary: Action::NoOp,
                secondary: None,
                elevated: None,
                primary_hint: None,
                secondary_hint: None,
                help_text: None,
            }];
        }

        let mut items = vec![ResultItem {
            id: format!("shell:primary:{command}"),
            provider_id: "shell",
            title: format!("{label}: {command}"),
            subtitle: if elevated {
                "Enter = open elevated terminal (UAC)".to_string()
            } else {
                "Enter = run inline · Shift+Enter = open Windows Terminal · Ctrl+Shift+Enter = Admin"
                    .to_string()
            },
            icon: IconRef::Builtin(badge),
            score: 5000,
            match_indices: Vec::new(),
            primary: Action::RunShell {
                shell,
                command: command.to_string(),
                elevated,
                inline: !elevated,
            },
            secondary: if elevated {
                None
            } else {
                Some(Action::RunShell {
                    shell,
                    command: command.to_string(),
                    elevated: false,
                    inline: false,
                })
            },
            elevated: Some(Action::RunShell {
                shell,
                command: command.to_string(),
                elevated: true,
                inline: false,
            }),
                primary_hint: None,
                secondary_hint: None,
                help_text: None,
        }];

        if !elevated {
            items.push(ResultItem {
                id: format!("shell:terminal:{command}"),
                provider_id: "shell",
                title: format!("Open in Windows Terminal: {command}"),
                subtitle: "Runs in a visible terminal window and keeps it open".to_string(),
                icon: IconRef::Builtin("TERM"),
                score: 4500,
                match_indices: Vec::new(),
                primary: Action::RunShell {
                    shell,
                    command: command.to_string(),
                    elevated: false,
                    inline: false,
                },
                secondary: None,
                elevated: Some(Action::RunShell {
                    shell,
                    command: command.to_string(),
                    elevated: true,
                    inline: false,
                }),
                primary_hint: None,
                secondary_hint: None,
                help_text: None,
            });
        }

        items
    }

    fn build_calc_results(&self, expr: &str) -> Vec<ResultItem> {
        match calc::evaluate_explicit(expr) {
            Ok(answer) => vec![ResultItem {
                id: "calc:result".to_string(),
                provider_id: "calc",
                title: format!("= {answer}"),
                subtitle: format!("{expr}  ·  Enter = copy result · Shift+Enter = copy full equation"),
                icon: IconRef::Builtin("CALC"),
                score: 6000,
                match_indices: Vec::new(),
                primary: Action::CopyText(answer.clone()),
                secondary: Some(Action::CopyText(format!("{expr} = {answer}"))),
                elevated: None,
                primary_hint: None,
                secondary_hint: None,
                help_text: None,
            }],
            Err(hint) => vec![ResultItem {
                id: "calc:hint".to_string(),
                provider_id: "calc",
                title: if expr.is_empty() {
                    "Calculator (fend-core)".to_string()
                } else {
                    format!("= {expr}")
                },
                subtitle: hint,
                icon: IconRef::Builtin("CALC"),
                score: 1000,
                match_indices: Vec::new(),
                primary: Action::NoOp,
                secondary: None,
                elevated: None,
                primary_hint: None,
                secondary_hint: None,
                help_text: None,
            }],
        }
    }

    fn build_web_results(&self, engine: &SearchEngine, query: &str) -> Vec<ResultItem> {
        if query.is_empty() {
            return vec![ResultItem {
                id: format!("web:empty:{}", engine.name),
                provider_id: "web",
                title: format!("Search {}...", engine.name),
                subtitle: format!("Type your search query and press Enter (/{})", engine.command),
                icon: IconRef::Builtin("WEB"),
                score: 1000,
                match_indices: Vec::new(),
                primary: Action::NoOp,
                secondary: None,
                elevated: None,
                primary_hint: None,
                secondary_hint: None,
                help_text: None,
            }];
        }

        let url = engine.build_url(query);
        vec![ResultItem {
            id: format!("web:{}:{query}", engine.name),
            provider_id: "web",
            title: format!("Search {} for \"{query}\"", engine.name),
            subtitle: format!("Enter = open in browser · Shift+Enter = copy URL ({url})"),
            icon: IconRef::Builtin("WEB"),
            score: 5000,
            match_indices: Vec::new(),
            primary: Action::OpenUrl(url.clone()),
            secondary: Some(Action::CopyText(url)),
            elevated: None,
                primary_hint: None,
                secondary_hint: None,
                help_text: None,
        }]
    }

    fn build_file_results(&self, query: &str) -> Vec<ResultItem> {
        if query.is_empty() {
            return vec![ResultItem {
                id: "files:empty".to_string(),
                provider_id: "files",
                title: "Search files with Everything...".to_string(),
                subtitle:
                    "Type a filename (e.g. `/f laporan.docx`) — Enter open · Shift+Enter reveal folder"
                        .to_string(),
                icon: IconRef::Builtin("DIR"),
                score: 1000,
                match_indices: Vec::new(),
                primary: Action::NoOp,
                secondary: None,
                elevated: None,
                primary_hint: None,
                secondary_hint: None,
                help_text: None,
            }];
        }

        match &self.file_state {
            FileSearchState::Idle | FileSearchState::Searching => vec![ResultItem {
                id: "files:searching".to_string(),
                provider_id: "files",
                title: format!("Searching Everything for \"{query}\"..."),
                subtitle: "Querying Everything IPC on background worker thread".to_string(),
                icon: IconRef::Builtin("FILE"),
                score: 1000,
                match_indices: Vec::new(),
                primary: Action::NoOp,
                secondary: None,
                elevated: None,
                primary_hint: None,
                secondary_hint: None,
                help_text: None,
            }],
            FileSearchState::NotRunning => vec![
                ResultItem {
                    id: "files:everything_missing".to_string(),
                    provider_id: "files",
                    title: "Everything is not running".to_string(),
                    subtitle: "Start voidtools Everything (v1.4 or v1.5a), or press Enter to download from voidtools.com".to_string(),
                    icon: IconRef::Builtin("INFO"),
                    score: 5000,
                    match_indices: Vec::new(),
                    primary: Action::OpenUrl("https://www.voidtools.com/downloads/".to_string()),
                    secondary: Some(Action::CopyText("https://www.voidtools.com/downloads/".to_string())),
                    elevated: None,
                primary_hint: None,
                secondary_hint: None,
                help_text: None,
                },
                ResultItem {
                    id: "files:everything_winget".to_string(),
                    provider_id: "files",
                    title: "Install Everything via winget".to_string(),
                    subtitle: "Press Enter to run `winget install voidtools.Everything` in Windows Terminal".to_string(),
                    icon: IconRef::Builtin("CMD"),
                    score: 4500,
                    match_indices: Vec::new(),
                    primary: Action::RunShell {
                        shell: ShellKind::PowerShell,
                        command: "winget install voidtools.Everything".to_string(),
                        elevated: false,
                        inline: false,
                    },
                    secondary: None,
                    elevated: None,
                primary_hint: None,
                secondary_hint: None,
                help_text: None,
                },
            ],
            FileSearchState::Results(hits) => {
                if hits.is_empty() {
                    return vec![ResultItem {
                        id: "files:none".to_string(),
                        provider_id: "files",
                        title: format!("No files matched \"{query}\""),
                        subtitle: "Powered by voidtools Everything".to_string(),
                        icon: IconRef::Builtin("FILE"),
                        score: 0,
                        match_indices: Vec::new(),
                        primary: Action::NoOp,
                        secondary: None,
                        elevated: None,
                primary_hint: None,
                secondary_hint: None,
                help_text: None,
                    }];
                }

                hits.iter()
                    .take(MAX_STORED_RESULTS)
                    .map(|hit| {
                        let match_indices = substring_utf16_indices(&hit.name, query);
                        ResultItem {
                            id: format!("file:{}", hit.full_path),
                            provider_id: "files",
                            title: hit.name.clone(),
                            subtitle: hit.dir.clone(),
                            icon: IconRef::Builtin(if hit.is_folder { "DIR" } else { "FILE" }),
                            score: 3000,
                            match_indices,
                            primary: Action::LaunchTarget {
                                target: hit.full_path.clone(),
                                elevated: false,
                            },
                            secondary: Some(Action::OpenContainingFolder(hit.full_path.clone())),
                            elevated: Some(Action::LaunchTarget {
                                target: hit.full_path.clone(),
                                elevated: true,
                            }),
                primary_hint: None,
                secondary_hint: None,
                help_text: None,
                        }
                    })
                    .collect()
            }
        }
    }

    fn build_media_results(&self, query: &str) -> Vec<ResultItem> {
        let Some(ref sessions) = self.media_sessions else {
            return vec![ResultItem {
                id: "media:loading".to_string(),
                provider_id: "media",
                title: "Loading Windows Media Sessions...".to_string(),
                subtitle: "Querying active playback sessions (Spotify, Browser, VLC)".to_string(),
                icon: IconRef::Builtin("MEDIA"),
                score: 1000,
                match_indices: Vec::new(),
                primary: Action::NoOp,
                secondary: None,
                elevated: None,
                primary_hint: None,
                secondary_hint: None,
                help_text: None,
            }];
        };

        let q = query.trim().to_ascii_lowercase();
        let mut items = Vec::new();

        for s in sessions {
            if !q.is_empty()
                && !s.title.to_ascii_lowercase().contains(&q)
                && !s.artist.to_ascii_lowercase().contains(&q)
                && !s.source_app.to_ascii_lowercase().contains(&q)
            {
                continue;
            }
            let status = if s.is_playing { "Playing" } else { "Paused" };
            let title = if s.artist.is_empty() {
                s.title.clone()
            } else {
                format!("{} — {}", s.title, s.artist)
            };
            let album_part = if s.album.is_empty() {
                String::new()
            } else {
                format!(" · {}", s.album)
            };
            let subtitle = format!(
                "{status} · {}{album_part} · Enter Play/Pause · Shift+Enter Next",
                s.source_app
            );

            items.push(ResultItem {
                id: format!("media:session:{}", s.index),
                provider_id: "media",
                title,
                subtitle,
                icon: IconRef::Builtin(if s.is_playing { "PLAY" } else { "PAUSE" }),
                score: 5000,
                match_indices: Vec::new(),
                primary: Action::MediaControl {
                    session_index: Some(s.index),
                    command: MediaAction::TogglePlayPause,
                },
                secondary: Some(Action::MediaControl {
                    session_index: Some(s.index),
                    command: MediaAction::Next,
                }),
                elevated: Some(Action::MediaControl {
                    session_index: Some(s.index),
                    command: MediaAction::Prev,
                }),
                primary_hint: None,
                secondary_hint: None,
                help_text: None,
            });
        }

        if items.is_empty() {
            items.push(ResultItem {
                id: "media:none".to_string(),
                provider_id: "media",
                title: "No active media session".to_string(),
                subtitle: "Press Enter to send system Play/Pause media key fallback".to_string(),
                icon: IconRef::Builtin("MEDIA"),
                score: 3000,
                match_indices: Vec::new(),
                primary: Action::MediaControl {
                    session_index: None,
                    command: MediaAction::TogglePlayPause,
                },
                secondary: None,
                elevated: None,
                primary_hint: None,
                secondary_hint: None,
                help_text: None,
            });
        } else {
            items.push(ResultItem {
                id: "media:next".to_string(),
                provider_id: "media",
                title: "Next Track (/next)".to_string(),
                subtitle: "Skip forward on current media session".to_string(),
                icon: IconRef::Builtin("NEXT"),
                score: 2000,
                match_indices: Vec::new(),
                primary: Action::MediaControl {
                    session_index: None,
                    command: MediaAction::Next,
                },
                secondary: None,
                elevated: None,
                primary_hint: None,
                secondary_hint: None,
                help_text: None,
            });
            items.push(ResultItem {
                id: "media:prev".to_string(),
                provider_id: "media",
                title: "Previous Track (/prev)".to_string(),
                subtitle: "Go back on current media session".to_string(),
                icon: IconRef::Builtin("PREV"),
                score: 1900,
                match_indices: Vec::new(),
                primary: Action::MediaControl {
                    session_index: None,
                    command: MediaAction::Prev,
                },
                secondary: None,
                elevated: None,
                primary_hint: None,
                secondary_hint: None,
                help_text: None,
            });
        }

        items.truncate(MAX_STORED_RESULTS);
        items
    }

    fn build_kill_results(&self, query: &str) -> Vec<ResultItem> {
        let q = query.trim().to_ascii_lowercase();
        let mut items: Vec<ResultItem> = self
            .processes
            .iter()
            .filter(|p| q.is_empty() || p.name.to_ascii_lowercase().contains(&q))
            .take(MAX_STORED_RESULTS)
            .map(|p| {
                let title = format!("{} (PID {})", p.name, p.pid);
                let match_indices = substring_utf16_indices(&title, query);
                ResultItem {
                    id: format!("kill:{}", p.pid),
                    provider_id: "process",
                    title,
                    subtitle: "Press Enter to terminate this process".to_string(),
                    icon: IconRef::Builtin("KILL"),
                    score: 3000,
                    match_indices,
                    primary: Action::KillProcess {
                        pid: p.pid,
                        name: p.name.clone(),
                    },
                    secondary: None,
                    elevated: None,
                primary_hint: None,
                secondary_hint: None,
                help_text: None,
                }
            })
            .collect();

        if items.is_empty() {
            items.push(ResultItem {
                id: "kill:none".to_string(),
                provider_id: "process",
                title: format!("No running process matches '{query}'"),
                subtitle: "Type part of a process name (e.g. /kill notepad)".to_string(),
                icon: IconRef::Builtin("KILL"),
                score: 0,
                match_indices: Vec::new(),
                primary: Action::NoOp,
                secondary: None,
                elevated: None,
                primary_hint: None,
                secondary_hint: None,
                help_text: None,
            });
        }
        items
    }

    fn build_app_results(&mut self, query: &str, force_admin: bool) -> Vec<ResultItem> {
        if self.apps.is_empty() {
            return vec![ResultItem {
                id: "status:indexing".to_string(),
                provider_id: "apps",
                title: "Indexing installed applications...".to_string(),
                subtitle: "Scanning Start Menu and Microsoft Store apps".to_string(),
                icon: IconRef::Builtin("REFRESH"),
                score: 0,
                match_indices: Vec::new(),
                primary: Action::NoOp,
                secondary: None,
                elevated: None,
                primary_hint: None,
                secondary_hint: None,
                help_text: None,
            }];
        }

        let matches = self
            .ranker
            .search(query, &self.apps, &self.signals, MAX_STORED_RESULTS);

        matches
            .into_iter()
            .map(|scored| {
                let app = scored.app;
                let base_sub = if app.is_uwp {
                    "Microsoft Store App".to_string()
                } else if let Some(ref p) = app.file_path {
                    p.clone()
                } else {
                    "Application".to_string()
                };
                let subtitle = if force_admin {
                    format!("Run as Administrator (UAC) · {base_sub}")
                } else {
                    base_sub
                };

                let target_for_admin = app
                    .file_path
                    .clone()
                    .unwrap_or_else(|| app.launch_target.clone());

                let (title, match_indices) = if force_admin {
                    let prefix_len = "[Admin] ".encode_utf16().count() as u32;
                    let shifted = scored
                        .match_indices
                        .into_iter()
                        .map(|i| i + prefix_len)
                        .collect();
                    (format!("[Admin] {}", app.name), shifted)
                } else {
                    (app.name.clone(), scored.match_indices)
                };

                ResultItem {
                    id: app.id.clone(),
                    provider_id: "apps",
                    title,
                    subtitle,
                    icon: IconRef::App {
                        cache_key: app.id.clone(),
                        apps_folder_id: app.apps_folder_id.clone(),
                        file_path: app.file_path.clone(),
                    },
                    score: scored.score,
                    match_indices,
                    primary: Action::LaunchTarget {
                        target: if force_admin {
                            target_for_admin.clone()
                        } else {
                            app.launch_target.clone()
                        },
                        elevated: force_admin,
                    },
                    secondary: app.file_path.clone().map(Action::OpenContainingFolder),
                    elevated: Some(Action::LaunchTarget {
                        target: target_for_admin,
                        elevated: true,
                    }),
                primary_hint: None,
                secondary_hint: None,
                help_text: None,
                }
            })
            .collect()
    }

    fn build_default_results(&mut self, query: &str) -> Vec<ResultItem> {
        let mut items = Vec::new();

        if let Some(answer) = calc::evaluate_auto(query) {
            items.push(ResultItem {
                id: "auto:calc".to_string(),
                provider_id: "calc",
                title: format!("= {answer}"),
                subtitle: format!("Calculator · {query}  (Enter to copy)"),
                icon: IconRef::Builtin("CALC"),
                score: 9000,
                match_indices: Vec::new(),
                primary: Action::CopyText(answer.clone()),
                secondary: Some(Action::CopyText(format!("{query} = {answer}"))),
                elevated: None,
                primary_hint: None,
                secondary_hint: None,
                help_text: None,
            });
        }

        if let Some(url) = detect_url(query) {
            items.push(ResultItem {
                id: "auto:url".to_string(),
                provider_id: "web",
                title: format!("Open {url}"),
                subtitle: "Open URL in default browser · Shift+Enter copy".to_string(),
                icon: IconRef::Builtin("URL"),
                score: 8500,
                match_indices: Vec::new(),
                primary: Action::OpenUrl(url.clone()),
                secondary: Some(Action::CopyText(url)),
                elevated: None,
                primary_hint: None,
                secondary_hint: None,
                help_text: None,
            });
        }

        if let Some(path) = detect_windows_path(query) {
            items.push(ResultItem {
                id: "auto:path".to_string(),
                provider_id: "files",
                title: format!("Open {path}"),
                subtitle: "Open path in Windows Explorer".to_string(),
                icon: IconRef::Builtin("DIR"),
                score: 8500,
                match_indices: Vec::new(),
                primary: Action::LaunchTarget {
                    target: path,
                    elevated: false,
                },
                secondary: None,
                elevated: None,
                primary_hint: None,
                secondary_hint: None,
                help_text: None,
            });
        }

        let mut app_items = self.build_app_results(query, false);
        items.append(&mut app_items);

        if !query.is_empty() && items.len() < self.max_results() {
            if let Some(google) = self.engines.first() {
                let url = google.build_url(query);
                items.push(ResultItem {
                    id: "auto:web_fallback".to_string(),
                    provider_id: "web",
                    title: format!("Search {} for \"{query}\"", google.name),
                    subtitle: "Fallback web search · Enter to open in browser".to_string(),
                    icon: IconRef::Builtin("WEB"),
                    score: -1,
                    match_indices: Vec::new(),
                    primary: Action::OpenUrl(url.clone()),
                    secondary: Some(Action::CopyText(url)),
                    elevated: None,
                primary_hint: None,
                secondary_hint: None,
                help_text: None,
                });
            }
        }

        items.truncate(MAX_STORED_RESULTS);
        items
    }
}

/// Returns `Some(filter)` as soon as the user finishes typing `/theme` (even without a space!)
/// or `/theme <filter>` so the available themes list + live preview appear immediately.
pub fn parse_theme_picker_query(raw: &str) -> Option<&str> {
    let trimmed = raw.trim_start();
    let after_slash = trimmed.strip_prefix('/')?;
    if after_slash.eq_ignore_ascii_case("theme") {
        Some("")
    } else if after_slash.len() >= 6
        && after_slash[..5].eq_ignore_ascii_case("theme")
        && after_slash[5..].starts_with(' ')
    {
        Some(after_slash[6..].trim())
    } else {
        None
    }
}

pub fn extract_theme_slug(item_id: &str) -> Option<&str> {
    item_id
        .strip_prefix("theme:builtin:")
        .or_else(|| item_id.strip_prefix("theme:custom:"))
}

/// Returns `Some(filter)` when the user types `/plugins`, `/plugin`, or `/pl` (with optional filter).
pub fn parse_plugins_manager_query(raw: &str) -> Option<&str> {
    let after_slash = raw.trim_start().strip_prefix('/')?;
    for prefix in ["plugins", "plugin", "pl"] {
        if after_slash.eq_ignore_ascii_case(prefix) {
            return Some("");
        }
        let plen = prefix.len();
        if after_slash.len() > plen
            && after_slash[..plen].eq_ignore_ascii_case(prefix)
            && after_slash[plen..].starts_with(' ')
        {
            return Some(after_slash[plen + 1..].trim());
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::schema::CustomThemeFile;

    #[test]
    fn theme_command_immediately_lists_themes_previews_and_autofills() {
        let mut state = AppState::default();
        state.config.custom_themes.insert(
            "babypink".to_string(),
            CustomThemeFile {
                name: "Baby Pink".to_string(),
                is_dark: false,
                ..Default::default()
            },
        );
        state.on_show();

        // Typing `/theme` WITHOUT a trailing space immediately opens all themes!
        state.input.insert_str("/theme");
        state.on_input_changed();
        assert!(state.results.len() >= 5);
        assert_eq!(state.effective_theme_mode(), "emerald");

        // Moving selection live-previews without mutating saved config.theme.mode:
        state.move_selection_down();
        assert_eq!(state.config.theme.mode, "emerald");
        assert_eq!(state.effective_theme_mode(), "dark");

        // Typing `/theme ba` filters to babypink, live-previews it, and Tab autofills `/theme babypink`:
        state.input.clear();
        state.input.insert_str("/theme ba");
        state.on_input_changed();
        assert_eq!(state.effective_theme_mode(), "babypink");
        assert!(state.try_tab_autocomplete());
        assert_eq!(state.input.text(), "/theme babypink");

        // Clearing / escaping restores saved theme (`emerald`):
        state.input.clear();
        state.on_input_changed();
        assert_eq!(state.effective_theme_mode(), "emerald");
    }
}
