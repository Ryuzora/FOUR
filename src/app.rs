//! Central application state machine (UI-independent, pure safe Rust).

#![forbid(unsafe_code)]

use crate::config::FourConfig;
use crate::core::frecency::FrecencyStore;
use crate::core::ranker::{AppEntry, AppRanker, RankSignals};
use crate::core::router::{Route, SearchEngine, ShellKind, detect_url, detect_windows_path, route_input};
use crate::core::{Action, IconRef, MediaAction, ResultItem};
use crate::input::TextInput;
use crate::providers::files::FileSearchState;
use crate::providers::image_ops::AttachedImage;
use crate::providers::{calc, commands};

/// Multi-line inline card used for `/help [topic]` and `Shift+Enter` shell output.
#[derive(Clone, Debug)]
pub struct OutputPanel {
    pub title: String,
    pub body: String,
}

/// Lightweight process summary supplied by Win32 only while `kill ` mode is active.
#[derive(Clone, Debug)]
pub struct KillCandidate {
    pub pid: u32,
    pub name: String,
}

/// Pure-Rust view of an active Windows media session for the `m ` Now Playing card.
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
    pub results: Vec<ResultItem>,
    pub output_panel: Option<OutputPanel>,
    pub visible: bool,
    pub caret_visible: bool,
    pub status_message: Option<String>,
    pub config_error: Option<String>,
    pub config: FourConfig,
    pub attached_image: Option<AttachedImage>,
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
            results: Vec::new(),
            output_panel: None,
            visible: false,
            caret_visible: true,
            status_message: None,
            config_error: None,
            config: FourConfig::default(),
            attached_image: None,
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
        self.config = cfg;
        self.config_error = None;
        if self.visible {
            self.refresh_results();
        }
    }

    pub fn max_results(&self) -> usize {
        self.config.general.max_results.clamp(1, 16)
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

    pub fn active_file_query(&self) -> Option<String> {
        match route_input(self.input.text(), &self.engines) {
            Route::Files { query } if !query.is_empty() => Some(query),
            _ => None,
        }
    }

    pub fn set_media_sessions(&mut self, sessions: Vec<MediaCardSession>) {
        self.media_sessions = Some(sessions);
        if self.visible {
            self.refresh_results();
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
        self.output_panel = None;
        self.refresh_results();
    }

    pub fn on_show(&mut self) {
        self.visible = true;
        self.caret_visible = true;
        self.status_message = None;
        self.processes.clear();
        self.media_sessions = None;
        self.refresh_results();
    }

    pub fn on_hide(&mut self) {
        // Preserve input text, attached image, and output panel across hide/show
        // (only release transient OS snapshots like processes/media).
        self.visible = false;
        self.status_message = None;
        self.processes.clear();
        self.file_state = FileSearchState::Idle;
        self.media_sessions = None;
    }

    /// Clears transient query/image state after a completed launch action.
    pub fn clear_after_launch(&mut self) {
        self.input.clear();
        self.attached_image = None;
        self.output_panel = None;
        self.selected_index = 0;
        self.status_message = None;
    }

    pub fn on_input_changed(&mut self) {
        self.caret_visible = true;
        self.selected_index = 0;
        self.status_message = None;
        self.output_panel = None;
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
        if let Some(completed) = commands::autocomplete(self.input.text(), &self.engines) {
            self.input.clear();
            self.input.insert_str(&completed);
            self.on_input_changed();
            return true;
        }
        false
    }

    pub fn move_selection_up(&mut self) {
        if self.results.is_empty() {
            return;
        }
        if self.selected_index == 0 {
            self.selected_index = self.results.len() - 1;
        } else {
            self.selected_index -= 1;
        }
    }

    pub fn move_selection_down(&mut self) {
        if self.results.is_empty() {
            return;
        }
        self.selected_index = (self.selected_index + 1) % self.results.len();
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
                let mut cmds: Vec<ResultItem> = commands::query_commands(trimmed, &[])
                    .into_iter()
                    .filter(|item| {
                        let name = item.title.trim_start_matches('/');
                        commands::find_spec(name)
                            .map(|s| s.requires_image)
                            .unwrap_or(false)
                    })
                    .collect();
                cmds.truncate(self.max_results());
                self.results = cmds;
                if self.selected_index >= self.results.len() {
                    self.selected_index = 0;
                }
                return;
            }
        }

        let route = route_input(self.input.text(), &self.engines);
        self.results = match route {
            Route::Shell {
                shell,
                elevated,
                command,
            } => self.build_shell_results(shell, elevated, &command),
            Route::AdminApps { query } => self.build_app_results(&query, true),
            Route::Command { raw } => {
                let mut cmds = commands::query_commands(&raw, &self.engines);
                cmds.truncate(self.max_results());
                cmds
            }
            Route::Calc { expr } => self.build_calc_results(&expr),
            Route::WebSearch { engine, query } => self.build_web_results(&engine, &query),
            Route::Files { query } => self.build_file_results(&query),
            Route::Media { query } => self.build_media_results(&query),
            Route::Kill { query } => self.build_kill_results(&query),
            Route::Default { query } => self.build_default_results(&query),
        };

        if self.selected_index >= self.results.len() {
            self.selected_index = 0;
        }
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
                    "Enter = run inline (hidden) · Shift+Enter = open in Windows Terminal".to_string()
                },
                icon: IconRef::Builtin(badge),
                score: 1000,
                primary: Action::NoOp,
                secondary: None,
                elevated: None,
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
        }];

        if !elevated {
            items.push(ResultItem {
                id: format!("shell:terminal:{command}"),
                provider_id: "shell",
                title: format!("Open in Windows Terminal: {command}"),
                subtitle: "Runs in a visible terminal window and keeps it open".to_string(),
                icon: IconRef::Builtin("TERM"),
                score: 4500,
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
                primary: Action::CopyText(answer.clone()),
                secondary: Some(Action::CopyText(format!("{expr} = {answer}"))),
                elevated: None,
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
                primary: Action::NoOp,
                secondary: None,
                elevated: None,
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
                primary: Action::NoOp,
                secondary: None,
                elevated: None,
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
            primary: Action::OpenUrl(url.clone()),
            secondary: Some(Action::CopyText(url)),
            elevated: None,
        }]
    }

    fn build_file_results(&self, query: &str) -> Vec<ResultItem> {
        if query.is_empty() {
            return vec![ResultItem {
                id: "files:empty".to_string(),
                provider_id: "files",
                title: "Search files with Everything...".to_string(),
                subtitle: "Type a filename (e.g. `/f laporan.docx`) — Enter open · Shift+Enter reveal folder".to_string(),
                icon: IconRef::Builtin("FILE"),
                score: 1000,
                primary: Action::NoOp,
                secondary: None,
                elevated: None,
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
                primary: Action::NoOp,
                secondary: None,
                elevated: None,
            }],
            FileSearchState::NotRunning => vec![
                ResultItem {
                    id: "files:everything_missing".to_string(),
                    provider_id: "files",
                    title: "Everything is not running".to_string(),
                    subtitle: "Start voidtools Everything (v1.4 or v1.5a), or press Enter to download from voidtools.com".to_string(),
                    icon: IconRef::Builtin("INFO"),
                    score: 5000,
                    primary: Action::OpenUrl("https://www.voidtools.com/downloads/".to_string()),
                    secondary: Some(Action::CopyText("https://www.voidtools.com/downloads/".to_string())),
                    elevated: None,
                },
                ResultItem {
                    id: "files:everything_winget".to_string(),
                    provider_id: "files",
                    title: "Install Everything via winget".to_string(),
                    subtitle: "Press Enter to run `winget install voidtools.Everything` in Windows Terminal".to_string(),
                    icon: IconRef::Builtin("CMD"),
                    score: 4500,
                    primary: Action::RunShell {
                        shell: ShellKind::PowerShell,
                        command: "winget install voidtools.Everything".to_string(),
                        elevated: false,
                        inline: false,
                    },
                    secondary: None,
                    elevated: None,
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
                        primary: Action::NoOp,
                        secondary: None,
                        elevated: None,
                    }];
                }

                hits.iter()
                    .take(self.max_results())
                    .map(|hit| ResultItem {
                        id: format!("file:{}", hit.full_path),
                        provider_id: "files",
                        title: hit.name.clone(),
                        subtitle: hit.dir.clone(),
                        icon: IconRef::Builtin(if hit.is_folder { "DIR" } else { "FILE" }),
                        score: 3000,
                        primary: Action::LaunchTarget {
                            target: hit.full_path.clone(),
                            elevated: false,
                        },
                        secondary: Some(Action::OpenContainingFolder(hit.full_path.clone())),
                        elevated: Some(Action::LaunchTarget {
                            target: hit.full_path.clone(),
                            elevated: true,
                        }),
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
                primary: Action::NoOp,
                secondary: None,
                elevated: None,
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
            let icon_sym = if s.is_playing { "▶" } else { "⏸" };
            let status = if s.is_playing { "Playing" } else { "Paused" };
            let title = if s.artist.is_empty() {
                format!("{icon_sym} {}", s.title)
            } else {
                format!("{icon_sym} {} — {}", s.title, s.artist)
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
                primary: Action::MediaControl {
                    session_index: None,
                    command: MediaAction::TogglePlayPause,
                },
                secondary: None,
                elevated: None,
            });
        } else {
            items.push(ResultItem {
                id: "media:next".to_string(),
                provider_id: "media",
                title: "Next Track (/next)".to_string(),
                subtitle: "Skip forward on current media session".to_string(),
                icon: IconRef::Builtin("NEXT"),
                score: 2000,
                primary: Action::MediaControl {
                    session_index: None,
                    command: MediaAction::Next,
                },
                secondary: None,
                elevated: None,
            });
            items.push(ResultItem {
                id: "media:prev".to_string(),
                provider_id: "media",
                title: "Previous Track (/prev)".to_string(),
                subtitle: "Go back on current media session".to_string(),
                icon: IconRef::Builtin("PREV"),
                score: 1900,
                primary: Action::MediaControl {
                    session_index: None,
                    command: MediaAction::Prev,
                },
                secondary: None,
                elevated: None,
            });
        }

        items.truncate(self.max_results());
        items
    }

    fn build_kill_results(&self, query: &str) -> Vec<ResultItem> {
        let q = query.to_ascii_lowercase();
        let mut items: Vec<ResultItem> = self
            .processes
            .iter()
            .filter(|p| q.is_empty() || p.name.to_ascii_lowercase().contains(&q))
            .take(self.max_results())
            .map(|p| ResultItem {
                id: format!("kill:{}", p.pid),
                provider_id: "process",
                title: format!("Kill {} (PID {})", p.name, p.pid),
                subtitle: "Press Enter to terminate this process".to_string(),
                icon: IconRef::Builtin("KILL"),
                score: 3000,
                primary: Action::KillProcess {
                    pid: p.pid,
                    name: p.name.clone(),
                },
                secondary: None,
                elevated: None,
            })
            .collect();

        if items.is_empty() {
            items.push(ResultItem {
                id: "kill:none".to_string(),
                provider_id: "process",
                title: format!("No running process matches '{query}'"),
                subtitle: "Type part of a process name (e.g. kill notepad)".to_string(),
                icon: IconRef::Builtin("KILL"),
                score: 0,
                primary: Action::NoOp,
                secondary: None,
                elevated: None,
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
                icon: IconRef::Builtin("..."),
                score: 0,
                primary: Action::NoOp,
                secondary: None,
                elevated: None,
            }];
        }

        let matches = self
            .ranker
            .search(query, &self.apps, &self.signals, self.max_results());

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

                ResultItem {
                    id: app.id.clone(),
                    provider_id: "apps",
                    title: if force_admin {
                        format!("[Admin] {}", app.name)
                    } else {
                        app.name.clone()
                    },
                    subtitle,
                    icon: IconRef::App {
                        cache_key: app.id.clone(),
                        apps_folder_id: app.apps_folder_id.clone(),
                        file_path: app.file_path.clone(),
                    },
                    score: scored.score,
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
                }
            })
            .collect()
    }

    fn build_default_results(&mut self, query: &str) -> Vec<ResultItem> {
        let mut items = Vec::new();

        // 1. Auto-detect math/units (without `=`)
        if let Some(answer) = calc::evaluate_auto(query) {
            items.push(ResultItem {
                id: "auto:calc".to_string(),
                provider_id: "calc",
                title: format!("= {answer}"),
                subtitle: format!("Calculator · {query}  (Enter to copy)"),
                icon: IconRef::Builtin("CALC"),
                score: 9000,
                primary: Action::CopyText(answer.clone()),
                secondary: Some(Action::CopyText(format!("{query} = {answer}"))),
                elevated: None,
            });
        }

        // 2. Auto-detect URL
        if let Some(url) = detect_url(query) {
            items.push(ResultItem {
                id: "auto:url".to_string(),
                provider_id: "web",
                title: format!("Open {url}"),
                subtitle: "Open URL in default browser · Shift+Enter copy".to_string(),
                icon: IconRef::Builtin("URL"),
                score: 8500,
                primary: Action::OpenUrl(url.clone()),
                secondary: Some(Action::CopyText(url)),
                elevated: None,
            });
        }

        // 3. Auto-detect existing Windows path
        if let Some(path) = detect_windows_path(query) {
            items.push(ResultItem {
                id: "auto:path".to_string(),
                provider_id: "files",
                title: format!("Open {path}"),
                subtitle: "Open path in Windows Explorer".to_string(),
                icon: IconRef::Builtin("DIR"),
                score: 8500,
                primary: Action::LaunchTarget {
                    target: path,
                    elevated: false,
                },
                secondary: None,
                elevated: None,
            });
        }

        // 4. Fuzzy-matched apps
        let mut app_items = self.build_app_results(query, false);
        items.append(&mut app_items);

        // 5. Fallback web search at the bottom when query is non-empty and hits are sparse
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
                    primary: Action::OpenUrl(url.clone()),
                    secondary: Some(Action::CopyText(url)),
                    elevated: None,
                });
            }
        }

        items.truncate(self.max_results());
        items
    }
}
