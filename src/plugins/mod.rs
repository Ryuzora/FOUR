//! FOUR Custom Plugin System — 3-tier Neovim-inspired extensibility with 0% idle CPU.
//!
//! Tier A: Declarative Custom Commands (`[[commands]]` in `plugin.toml`, zero code)
//! Tier B: Embedded Sandboxed Rhai Scripts (`entry = "main.rhai"`, pure Rust, < 1 ms)
//! Tier C: External Process Plugins (`exec = "..."` or `action = "exec"`, PowerShell/Python/Node/exe via JSON)

use std::ffi::c_void;
use std::fs;
use std::io::Write;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use rhai::{AST, Dynamic, Engine, Map, Scope};
use serde::{Deserialize, Serialize};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

use crate::core::ranker::substring_utf16_indices;
use crate::core::router::{ShellKind, percent_encode};
use crate::core::{Action, IconRef, ResultItem};
use crate::logger;
use crate::win32::{WM_APP_PLUGIN_ACTION_READY, WM_APP_PLUGIN_READY};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const RHAI_MAX_OPERATIONS: u64 = 250_000;

/// Root `plugin.toml` manifest schema.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct PluginManifest {
    pub plugin: PluginMeta,
    #[serde(default)]
    pub commands: Vec<PluginCommandSpec>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct PluginMeta {
    pub name: String,
    pub version: String,
    pub author: String,
    pub description: String,
    /// Tier B: Relative path to a Rhai script inside the plugin folder (e.g. `"main.rhai"`).
    pub entry: Option<String>,
    /// Tier C: External command template invoked on query (e.g. `"python main.py"` or `"powershell.exe -NoProfile -File main.ps1"`).
    pub exec: Option<String>,
    /// Timeout in milliseconds for external process execution (defaults to config `default_timeout_ms`).
    pub timeout_ms: Option<u64>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct PluginCommandSpec {
    /// Primary slash command name without leading `/` (e.g. `"gitpush"` -> `/gitpush`).
    pub command: String,
    /// Optional short aliases without leading `/` (e.g. `["gp"]`).
    #[serde(default)]
    pub aliases: Vec<String>,
    pub usage: String,
    pub description: String,
    /// Optional detailed multi-line help shown when the user presses `Ctrl+Enter`.
    pub help: Option<String>,
    /// Optional custom footer label for `Enter` (e.g. `"Commit & Push"`, `"Pick Pixel"`).
    pub primary_hint: Option<String>,
    /// Optional custom footer label for `Shift+Enter` (e.g. `"Open Plugin Folder"`).
    pub secondary_hint: Option<String>,
    pub icon: String,
    /// Optional Tier A declarative action type:
    /// `"shell" | "open_url" | "launch" | "copy" | "paste" | "panel" | "toast" | "exec"`
    pub action: Option<String>,
    /// `"powershell"` (default) or `"cmd"` for `action = "shell"`.
    pub shell: Option<String>,
    /// Template value/command/URL (supports `{query}`, `{arg1}`, `{arg2}`, `{plugin_dir}`).
    pub run: Option<String>,
    /// Optional working directory for `shell` or `exec`.
    pub cwd: Option<String>,
    /// For `action = "shell"`: `true` captures output into FOUR's Output Panel, `false` opens Windows Terminal.
    pub inline: Option<bool>,
    /// For `action = "shell"` or `"launch"`: run elevated via UAC.
    pub elevated: Option<bool>,
    /// Optional title for `action = "panel"`.
    pub panel_title: Option<String>,
    /// For `action = "exec"` (action-time script, e.g. Screen Color Picker): program to run on Enter.
    pub exec_program: Option<String>,
    /// Arguments for `action = "exec"` (each supports `{query}`, `{arg1}`, `{plugin_dir}`).
    #[serde(default)]
    pub exec_args: Vec<String>,
    /// Optional custom timeout in ms for `action = "exec"`.
    pub timeout_ms: Option<u64>,
    /// Optional Tier A `Shift+Enter` secondary action type (`shell | open_url | launch | copy | paste | panel | toast | exec`).
    /// Defaults to opening this plugin's folder when omitted.
    pub secondary_action: Option<String>,
    /// Template value/command/URL/path for `secondary_action` (supports `{query}`, `{arg1}`, `{plugin_dir}`, `%ENV%`).
    pub secondary_run: Option<String>,
    pub secondary_shell: Option<String>,
    pub secondary_cwd: Option<String>,
    pub secondary_inline: Option<bool>,
    pub secondary_elevated: Option<bool>,
}

impl PluginCommandSpec {
    pub fn normalized_command(&self) -> String {
        self.command
            .trim()
            .trim_start_matches('/')
            .to_ascii_lowercase()
    }

    pub fn matches_name(&self, cmd_lower: &str) -> bool {
        self.normalized_command() == cmd_lower
            || self
                .aliases
                .iter()
                .any(|a| a.trim().trim_start_matches('/').eq_ignore_ascii_case(cmd_lower))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PluginKind {
    Commands,
    Rhai,
    External,
}

impl PluginKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Commands => "Commands",
            Self::Rhai => "Rhai",
            Self::External => "External",
        }
    }
}

/// Loaded plugin entry kept in memory (AST pre-compiled once on load).
pub struct LoadedPlugin {
    pub id: String,
    pub dir: PathBuf,
    pub manifest: PluginManifest,
    pub kind: PluginKind,
    pub enabled: bool,
    pub rhai_ast: Option<AST>,
    pub load_error: Option<String>,
}

/// Result of an async Tier C external query posted back via `WM_APP_PLUGIN_READY`.
pub type SharedPluginResults = Arc<Mutex<Option<(u64, Vec<ResultItem>)>>>;

/// Outcome of an async `Action::RunPluginExec` posted back via `WM_APP_PLUGIN_ACTION_READY`.
#[derive(Clone, Debug)]
pub enum PluginActionOutcome {
    Copy {
        text: String,
        toast: Option<String>,
        hide: bool,
    },
    Paste {
        text: String,
    },
    Panel {
        title: String,
        body: String,
    },
    OpenUrl(String),
    Toast(String),
}

pub type SharedPluginAction = Arc<Mutex<Option<PluginActionOutcome>>>;

/// Central registry holding all discovered plugins and the shared Rhai engine.
pub struct PluginRegistry {
    pub plugins: Vec<LoadedPlugin>,
    engine: Engine,
    generation: Arc<AtomicU64>,
}

impl Default for PluginRegistry {
    fn default() -> Self {
        Self {
            plugins: Vec::new(),
            engine: create_sandboxed_rhai_engine(),
            generation: Arc::new(AtomicU64::new(0)),
        }
    }
}

impl PluginRegistry {
    pub fn current_generation(&self) -> u64 {
        self.generation.load(Ordering::Acquire)
    }

    pub fn cancel_pending_async(&self) -> u64 {
        self.generation.fetch_add(1, Ordering::AcqRel) + 1
    }

    /// Scans `dir` (`%APPDATA%\FOUR\plugins\`) for subdirectories containing `plugin.toml`.
    pub fn reload(&mut self, dir: &Path, disabled_ids: &[String]) {
        let _ = fs::create_dir_all(dir);
        self.plugins.clear();

        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };

        let mut dirs: Vec<(String, PathBuf)> = entries
            .flatten()
            .filter_map(|e| {
                let p = e.path();
                if p.is_dir() && p.join("plugin.toml").is_file() {
                    let id = p
                        .file_name()
                        .and_then(|n| n.to_str())
                        .map(|s| s.trim().to_ascii_lowercase())?;
                    if !id.is_empty() {
                        return Some((id, p));
                    }
                }
                None
            })
            .collect();
        dirs.sort_by(|a, b| a.0.cmp(&b.0));

        for (id, pdir) in dirs {
            let enabled = !disabled_ids
                .iter()
                .any(|d| d.trim().eq_ignore_ascii_case(&id));
            let manifest_path = pdir.join("plugin.toml");
            match fs::read_to_string(&manifest_path)
                .map_err(|e| format!("read error: {e}"))
                .and_then(|txt| toml::from_str::<PluginManifest>(&txt).map_err(|e| format!("{e}")))
            {
                Ok(mut manifest) => {
                    if manifest.plugin.name.trim().is_empty() {
                        manifest.plugin.name = id.clone();
                    }
                    let (kind, rhai_ast, load_error) = if let Some(ref entry) = manifest.plugin.entry
                    {
                        let script_path = pdir.join(entry);
                        match fs::read_to_string(&script_path) {
                            Ok(src) => match self.engine.compile(&src) {
                                Ok(ast) => (PluginKind::Rhai, Some(ast), None),
                                Err(err) => (
                                    PluginKind::Rhai,
                                    None,
                                    Some(format!("Rhai compile error in {entry}: {err}")),
                                ),
                            },
                            Err(err) => (
                                PluginKind::Rhai,
                                None,
                                Some(format!("Missing Rhai script {entry}: {err}")),
                            ),
                        }
                    } else if manifest.plugin.exec.is_some() {
                        (PluginKind::External, None, None)
                    } else {
                        (PluginKind::Commands, None, None)
                    };

                    if let Some(ref err) = load_error {
                        logger::error(&format!("Plugin '{id}': {err}"));
                    }

                    self.plugins.push(LoadedPlugin {
                        id,
                        dir: pdir,
                        manifest,
                        kind,
                        enabled,
                        rhai_ast,
                        load_error,
                    });
                }
                Err(err) => {
                    logger::error(&format!(
                        "Failed to load plugin {}: {err}",
                        manifest_path.display()
                    ));
                    self.plugins.push(LoadedPlugin {
                        id: id.clone(),
                        dir: pdir,
                        manifest: PluginManifest {
                            plugin: PluginMeta {
                                name: id,
                                description: "Invalid plugin.toml".to_string(),
                                ..Default::default()
                            },
                            commands: Vec::new(),
                        },
                        kind: PluginKind::Commands,
                        enabled: false,
                        rhai_ast: None,
                        load_error: Some(err),
                    });
                }
            }
        }
    }

    /// Finds an enabled plugin + command matching `cmd_lower` (exact command or alias).
    pub fn find_command(&self, cmd_lower: &str) -> Option<(&LoadedPlugin, &PluginCommandSpec)> {
        for plugin in &self.plugins {
            if !plugin.enabled || plugin.load_error.is_some() {
                continue;
            }
            if let Some(spec) = plugin
                .manifest
                .commands
                .iter()
                .find(|c| c.matches_name(cmd_lower))
            {
                return Some((plugin, spec));
            }
        }
        None
    }

    /// Lists all enabled plugin commands for `/` discovery and `Tab` autocomplete.
    pub fn enabled_command_items(&self, q_lower: &str) -> Vec<ResultItem> {
        let mut out = Vec::new();
        for plugin in &self.plugins {
            if !plugin.enabled || plugin.load_error.is_some() {
                continue;
            }
            for spec in &plugin.manifest.commands {
                let cmd_name = spec.normalized_command();
                if cmd_name.is_empty() {
                    continue;
                }
                let exact = spec.matches_name(q_lower);
                let starts = cmd_name.starts_with(q_lower)
                    || spec.aliases.iter().any(|a| {
                        a.trim()
                            .trim_start_matches('/')
                            .to_ascii_lowercase()
                            .starts_with(q_lower)
                    })
                    || spec.description.to_ascii_lowercase().contains(q_lower);
                if !q_lower.is_empty() && !exact && !starts {
                    continue;
                }
                let title = format!("/{cmd_name}");
                let usage = if spec.usage.trim().is_empty() {
                    format!("/{cmd_name} [query]")
                } else {
                    spec.usage.clone()
                };
                let match_indices = substring_utf16_indices(&title, q_lower);
                out.push(ResultItem {
                    id: format!("plugin_cmd:{}:{cmd_name}", plugin.id),
                    provider_id: "plugins",
                    title,
                    subtitle: format!(
                        "{usage}  —  {} ({})",
                        spec.description, plugin.manifest.plugin.name
                    ),
                    icon: IconRef::Builtin(resolve_icon_tag(&spec.icon)),
                    score: if exact { 4850 } else { 2750 },
                    match_indices,
                    primary: Action::Custom {
                        provider: "fill_input",
                        payload: format!("/{cmd_name} "),
                    },
                    secondary: Some(Action::LaunchTarget {
                        target: plugin.dir.to_string_lossy().to_string(),
                        elevated: false,
                    }),
                    elevated: None,
                    primary_hint: Some("Open Command".to_string()),
                    secondary_hint: Some("Plugin Folder".to_string()),
                    help_text: Some(build_plugin_command_help(plugin, spec)),
                });
            }
        }
        out
    }

    /// Autocompletes `/prefix` against enabled plugin command names and aliases.
    pub fn autocomplete_command(&self, q_lower: &str) -> Option<String> {
        for plugin in &self.plugins {
            if !plugin.enabled || plugin.load_error.is_some() {
                continue;
            }
            for spec in &plugin.manifest.commands {
                let name = spec.normalized_command();
                if name.starts_with(q_lower)
                    || spec
                        .aliases
                        .iter()
                        .any(|a| a.trim().trim_start_matches('/').eq_ignore_ascii_case(q_lower))
                {
                    return Some(format!("/{name} "));
                }
            }
        }
        None
    }

    /// Evaluates a synchronous plugin query (Tier A Declarative or Tier B Rhai).
    /// Returns `None` if this plugin is Tier C External (caller should dispatch async worker).
    pub fn evaluate_sync(
        &self,
        plugin_id: &str,
        cmd_lower: &str,
        query: &str,
        default_timeout_ms: u64,
    ) -> Option<Vec<ResultItem>> {
        let plugin = self.plugins.iter().find(|p| p.id == plugin_id)?;
        let spec = plugin
            .manifest
            .commands
            .iter()
            .find(|c| c.matches_name(cmd_lower))?;

        // Tier A: Command declares an explicit `action = "..."` in plugin.toml.
        if spec.action.is_some() {
            return Some(vec![build_declarative_item(
                plugin,
                spec,
                query,
                default_timeout_ms,
            )]);
        }

        // Tier B: Sandboxed Rhai script (`entry = "main.rhai"`).
        if let Some(ref ast) = plugin.rhai_ast {
            return Some(self.run_rhai_query(plugin, spec, ast, query, default_timeout_ms));
        }

        // Tier C: External query process (handled asynchronously).
        None
    }

    /// Spawns a background worker thread for a Tier C external plugin (`exec = "..."`).
    pub fn dispatch_external_query(
        &self,
        hwnd_raw: isize,
        plugin_id: &str,
        cmd_lower: &str,
        query: String,
        default_timeout_ms: u64,
        shared: SharedPluginResults,
    ) -> bool {
        let Some(plugin) = self.plugins.iter().find(|p| p.id == plugin_id) else {
            return false;
        };
        let Some(exec_line) = plugin.manifest.plugin.exec.clone() else {
            return false;
        };
        let dir = plugin.dir.clone();
        let pid = plugin.id.clone();
        let cmd_str = cmd_lower.to_string();
        let timeout_ms = plugin
            .manifest
            .plugin
            .timeout_ms
            .unwrap_or(default_timeout_ms)
            .clamp(300, 15_000);
        let job_gen = self.cancel_pending_async();
        let gen_counter = Arc::clone(&self.generation);

        let _ = thread::Builder::new()
            .name(format!("four-plugin-{pid}"))
            .spawn(move || {
                let items = run_external_query_blocking(
                    &pid,
                    &dir,
                    &exec_line,
                    &cmd_str,
                    &query,
                    timeout_ms,
                );
                if gen_counter.load(Ordering::Acquire) == job_gen {
                    if let Ok(mut g) = shared.lock() {
                        *g = Some((job_gen, items));
                    }
                    // SAFETY: Thread-safe custom message to main UI HWND.
                    unsafe {
                        let _ = PostMessageW(
                            Some(HWND(hwnd_raw as *mut c_void)),
                            WM_APP_PLUGIN_READY,
                            WPARAM(0),
                            LPARAM(0),
                        );
                    }
                }
            });
        true
    }

    fn run_rhai_query(
        &self,
        plugin: &LoadedPlugin,
        spec: &PluginCommandSpec,
        ast: &AST,
        query: &str,
        default_timeout_ms: u64,
    ) -> Vec<ResultItem> {
        let mut scope = Scope::new();
        let mut ctx = Map::new();
        ctx.insert("cmd".into(), Dynamic::from(spec.normalized_command()));
        ctx.insert("query".into(), Dynamic::from(query.to_string()));
        ctx.insert(
            "plugin_dir".into(),
            Dynamic::from(plugin.dir.to_string_lossy().to_string()),
        );
        let args_arr: rhai::Array = query
            .split_whitespace()
            .map(|s| Dynamic::from(s.to_string()))
            .collect();
        ctx.insert("args".into(), Dynamic::from(args_arr));

        let call_res: Result<Dynamic, _> =
            self.engine
                .call_fn(&mut scope, ast, "on_query", (ctx,));

        match call_res {
            Ok(val) => {
                // Deserialize Rhai Dynamic directly into Vec<PluginResultJson> via rhai's serde feature!
                match rhai::serde::from_dynamic::<Vec<PluginResultJson>>(&val) {
                    Ok(raw_items) if !raw_items.is_empty() => raw_items
                        .into_iter()
                        .enumerate()
                        .map(|(idx, r)| {
                            r.into_result_item(
                                &plugin.id,
                                &plugin.dir,
                                idx,
                                query,
                                default_timeout_ms,
                                Some(build_plugin_command_help(plugin, spec)),
                                spec.primary_hint.clone(),
                                spec.secondary_hint.clone(),
                            )
                        })
                        .collect(),
                    Ok(_) => vec![ResultItem {
                        id: format!("plugin:{}:empty", plugin.id),
                        provider_id: "plugins",
                        title: format!("No results from {}", plugin.manifest.plugin.name),
                        subtitle: spec.description.clone(),
                        icon: IconRef::Builtin(resolve_icon_tag(&spec.icon)),
                        score: 1000,
                        match_indices: Vec::new(),
                        primary: Action::NoOp,
                        secondary: None,
                        elevated: None,
                        primary_hint: None,
                        secondary_hint: None,
                        help_text: Some(build_plugin_command_help(plugin, spec)),
                    }],
                    Err(err) => vec![plugin_error_item(
                        &plugin.id,
                        &plugin.manifest.plugin.name,
                        &format!("Invalid return format from on_query: {err}"),
                    )],
                }
            }
            Err(err) => vec![plugin_error_item(
                &plugin.id,
                &plugin.manifest.plugin.name,
                &format!("Rhai runtime error: {err}"),
            )],
        }
    }
}

/// Runs a Tier C `Action::RunPluginExec` on a background thread and posts `WM_APP_PLUGIN_ACTION_READY`.
pub fn run_plugin_exec_async(
    hwnd_raw: isize,
    program: String,
    args: Vec<String>,
    cwd: Option<String>,
    timeout_ms: u64,
    shared: SharedPluginAction,
) {
    let _ = thread::Builder::new()
        .name("four-plugin-action".to_string())
        .spawn(move || {
            let outcome = run_plugin_exec_blocking(&program, &args, cwd.as_deref(), timeout_ms);
            if let Ok(mut g) = shared.lock() {
                *g = Some(outcome);
            }
            // SAFETY: Thread-safe custom message to main UI HWND.
            unsafe {
                let _ = PostMessageW(
                    Some(HWND(hwnd_raw as *mut c_void)),
                    WM_APP_PLUGIN_ACTION_READY,
                    WPARAM(0),
                    LPARAM(0),
                );
            }
        });
}

fn run_plugin_exec_blocking(
    program: &str,
    args: &[String],
    cwd: Option<&str>,
    timeout_ms: u64,
) -> PluginActionOutcome {
    let mut cmd = Command::new(program);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .creation_flags(CREATE_NO_WINDOW);
    if let Some(dir) = cwd.filter(|s| !s.trim().is_empty()) {
        cmd.current_dir(dir);
    }

    let output = match run_command_with_timeout(cmd, None, Duration::from_millis(timeout_ms.clamp(500, 60_000))) {
        Ok(out) => out,
        Err(err) => return PluginActionOutcome::Toast(err),
    };

    let trimmed = output.trim();
    if trimmed.is_empty() {
        return PluginActionOutcome::Toast("Plugin action cancelled or produced no output.".to_string());
    }

    // Try JSON action response first; fallback to showing raw output in a panel.
    if let Ok(parsed) = serde_json::from_str::<PluginExecResponseJson>(trimmed) {
        return match parsed.r#type.to_ascii_lowercase().as_str() {
            "copy" => PluginActionOutcome::Copy {
                text: parsed.value.unwrap_or_default(),
                toast: parsed.toast,
                hide: parsed.hide.unwrap_or(false),
            },
            "paste" => PluginActionOutcome::Paste {
                text: parsed.value.unwrap_or_default(),
            },
            "open_url" => PluginActionOutcome::OpenUrl(parsed.value.unwrap_or_default()),
            "panel" => PluginActionOutcome::Panel {
                title: parsed.title.unwrap_or_else(|| "Plugin Output".to_string()),
                body: parsed.body.or(parsed.value).unwrap_or_default(),
            },
            _ => PluginActionOutcome::Toast(
                parsed
                    .toast
                    .or(parsed.value)
                    .unwrap_or_else(|| "Done.".to_string()),
            ),
        };
    }

    PluginActionOutcome::Panel {
        title: "Plugin Output".to_string(),
        body: trimmed.to_string(),
    }
}

fn run_external_query_blocking(
    plugin_id: &str,
    plugin_dir: &Path,
    exec_line: &str,
    cmd_name: &str,
    query: &str,
    timeout_ms: u64,
) -> Vec<ResultItem> {
    let expanded = expand_template(exec_line, query, plugin_dir);
    let mut parts = split_command_line(&expanded);
    if parts.is_empty() {
        return vec![plugin_error_item(
            plugin_id,
            plugin_id,
            "Empty `exec` command in plugin.toml",
        )];
    }
    let program = parts.remove(0);
    let mut cmd = Command::new(&program);
    cmd.args(&parts)
        .current_dir(plugin_dir)
        .env("FOUR_PLUGIN_CMD", cmd_name)
        .env("FOUR_PLUGIN_QUERY", query)
        .env("FOUR_PLUGIN_DIR", plugin_dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .creation_flags(CREATE_NO_WINDOW);

    let stdin_json = serde_json::json!({
        "cmd": cmd_name,
        "query": query,
        "plugin_dir": plugin_dir.to_string_lossy(),
    })
    .to_string();

    match run_command_with_timeout(cmd, Some(&stdin_json), Duration::from_millis(timeout_ms)) {
        Ok(stdout) => match serde_json::from_str::<Vec<PluginResultJson>>(stdout.trim()) {
            Ok(raw) if !raw.is_empty() => raw
                .into_iter()
                .enumerate()
                .map(|(i, r)| {
                    r.into_result_item(plugin_id, plugin_dir, i, query, timeout_ms, None, None, None)
                })
                .collect(),
            Ok(_) => vec![ResultItem {
                id: format!("plugin:{plugin_id}:empty"),
                provider_id: "plugins",
                title: format!("No results from {plugin_id}"),
                subtitle: "Plugin returned an empty list".to_string(),
                icon: IconRef::Builtin("SPARK"),
                score: 1000,
                match_indices: Vec::new(),
                primary: Action::NoOp,
                secondary: None,
                elevated: None,
                primary_hint: None,
                secondary_hint: None,
                help_text: None,
            }],
            Err(err) => vec![plugin_error_item(
                plugin_id,
                plugin_id,
                &format!("Invalid JSON output: {err}"),
            )],
        },
        Err(err) => vec![plugin_error_item(plugin_id, plugin_id, &err)],
    }
}

fn run_command_with_timeout(
    mut cmd: Command,
    stdin_payload: Option<&str>,
    timeout: Duration,
) -> Result<String, String> {
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("Failed to start plugin process: {e}"))?;

    if let Some(payload) = stdin_payload {
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(payload.as_bytes());
        }
    }

    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(_status)) => {
                let out = child
                    .wait_with_output()
                    .map_err(|e| format!("Failed reading plugin output: {e}"))?;
                let stdout = String::from_utf8_lossy(&out.stdout).to_string();
                if stdout.trim().is_empty() && !out.stderr.is_empty() {
                    let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
                    return Err(format!("Plugin error: {stderr}"));
                }
                return Ok(stdout);
            }
            Ok(None) => {
                if start.elapsed() >= timeout {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(format!(
                        "Plugin timed out after {} ms",
                        timeout.as_millis()
                    ));
                }
                thread::sleep(Duration::from_millis(12));
            }
            Err(err) => return Err(format!("Wait error: {err}")),
        }
    }
}

fn build_declarative_item(
    plugin: &LoadedPlugin,
    spec: &PluginCommandSpec,
    query: &str,
    default_timeout_ms: u64,
) -> ResultItem {
    let cmd_name = spec.normalized_command();
    let act_type = spec
        .action
        .as_deref()
        .unwrap_or("shell")
        .trim()
        .to_ascii_lowercase();
    let raw_run = spec.run.as_deref().unwrap_or("");
    let expanded = expand_template(raw_run, query, &plugin.dir);
    let cwd = spec
        .cwd
        .as_deref()
        .map(|c| expand_template(c, query, &plugin.dir));

    let primary = match act_type.as_str() {
        "copy" => Action::CopyText(expanded.clone()),
        "paste" => Action::PasteText(expanded.clone()),
        "open_url" => Action::OpenUrl(expanded.clone()),
        "launch" => Action::LaunchTarget {
            target: expanded.clone(),
            elevated: spec.elevated.unwrap_or(false),
        },
        "panel" => Action::ShowPanel {
            title: spec
                .panel_title
                .as_deref()
                .map(|t| expand_template(t, query, &plugin.dir))
                .unwrap_or_else(|| plugin.manifest.plugin.name.clone()),
            body: expanded.clone(),
        },
        "toast" => Action::ShowToast(expanded.clone()),
        "exec" => {
            let prog = spec
                .exec_program
                .as_deref()
                .map(|p| expand_template(p, query, &plugin.dir))
                .unwrap_or_else(|| "powershell.exe".to_string());
            let args: Vec<String> = spec
                .exec_args
                .iter()
                .map(|a| expand_template(a, query, &plugin.dir))
                .collect();
            Action::RunPluginExec {
                plugin_id: plugin.id.clone(),
                program: prog,
                args,
                cwd: cwd.or_else(|| Some(plugin.dir.to_string_lossy().to_string())),
                timeout_ms: spec
                    .timeout_ms
                    .or(plugin.manifest.plugin.timeout_ms)
                    .unwrap_or(default_timeout_ms.max(30_000)),
            }
        }
        // Default: "shell"
        _ => {
            let shell = match spec
                .shell
                .as_deref()
                .unwrap_or("powershell")
                .to_ascii_lowercase()
                .as_str()
            {
                "cmd" => ShellKind::Cmd,
                _ => ShellKind::PowerShell,
            };
            let final_cmd = wrap_with_cwd(shell, &expanded, cwd.as_deref());
            Action::RunShell {
                shell,
                command: final_cmd,
                elevated: spec.elevated.unwrap_or(false),
                inline: spec.inline.unwrap_or(false),
            }
        }
    };

    let title = if query.is_empty() {
        format!("/{cmd_name} — {}", spec.description)
    } else {
        format!("/{cmd_name}: {query}")
    };
    let subtitle = if !spec.usage.trim().is_empty() {
        format!("{} · {} ({})", spec.usage, spec.description, plugin.manifest.plugin.name)
    } else {
        format!("{} · Enter to run", plugin.manifest.plugin.name)
    };

    let secondary = if let Some(ref sec_type) = spec.secondary_action {
        let sec_raw = spec.secondary_run.as_deref().unwrap_or("");
        let sec_expanded = expand_template(sec_raw, query, &plugin.dir);
        let sec_cwd = spec
            .secondary_cwd
            .as_deref()
            .map(|c| expand_template(c, query, &plugin.dir));
        Some(match sec_type.trim().to_ascii_lowercase().as_str() {
            "copy" => Action::CopyText(sec_expanded),
            "paste" => Action::PasteText(sec_expanded),
            "open_url" | "url" => Action::OpenUrl(sec_expanded),
            "launch" => Action::LaunchTarget {
                target: sec_expanded,
                elevated: spec.secondary_elevated.unwrap_or(false),
            },
            "panel" => Action::ShowPanel {
                title: plugin.manifest.plugin.name.clone(),
                body: sec_expanded,
            },
            "toast" => Action::ShowToast(sec_expanded),
            _ => {
                let shell = match spec
                    .secondary_shell
                    .as_deref()
                    .unwrap_or("powershell")
                    .to_ascii_lowercase()
                    .as_str()
                {
                    "cmd" => ShellKind::Cmd,
                    _ => ShellKind::PowerShell,
                };
                let final_cmd = wrap_with_cwd(shell, &sec_expanded, sec_cwd.as_deref());
                Action::RunShell {
                    shell,
                    command: final_cmd,
                    elevated: spec.secondary_elevated.unwrap_or(false),
                    inline: spec.secondary_inline.unwrap_or(false),
                }
            }
        })
    } else {
        Some(Action::LaunchTarget {
            target: plugin.dir.to_string_lossy().to_string(),
            elevated: false,
        })
    };

    ResultItem {
        id: format!("plugin:{}:{cmd_name}", plugin.id),
        provider_id: "plugins",
        title,
        subtitle,
        icon: IconRef::Builtin(resolve_icon_tag(&spec.icon)),
        score: 5200,
        match_indices: Vec::new(),
        primary,
        secondary,
        elevated: None,
        primary_hint: spec.primary_hint.clone(),
        secondary_hint: spec.secondary_hint.clone().or_else(|| {
            if spec.secondary_action.is_none() {
                Some("Plugin Folder".to_string())
            } else {
                None
            }
        }),
        help_text: Some(build_plugin_command_help(plugin, spec)),
    }
}

fn build_plugin_command_help(plugin: &LoadedPlugin, spec: &PluginCommandSpec) -> String {
    if let Some(ref custom_help) = spec.help {
        if !custom_help.trim().is_empty() {
            return custom_help.trim().to_string();
        }
    }
    let cmd = spec.normalized_command();
    let usage = if spec.usage.trim().is_empty() {
        format!("/{cmd} [query]")
    } else {
        spec.usage.clone()
    };
    let aliases = if spec.aliases.is_empty() {
        String::new()
    } else {
        let a: Vec<String> = spec.aliases.iter().map(|s| format!("/{s}")).collect();
        format!("\nAliases: {}", a.join(", "))
    };
    format!(
        "Plugin: {} ({})\nUsage: {usage}{aliases}\n\n{}\n\nFolder: {}",
        plugin.manifest.plugin.name,
        plugin.kind.label(),
        spec.description,
        plugin.dir.display()
    )
}

fn wrap_with_cwd(shell: ShellKind, command: &str, cwd: Option<&str>) -> String {
    let Some(dir) = cwd.map(str::trim).filter(|s| !s.is_empty()) else {
        return command.to_string();
    };
    match shell {
        ShellKind::PowerShell => {
            let safe = dir.replace('\'', "''");
            format!("Set-Location -LiteralPath '{safe}' ; {command}")
        }
        ShellKind::Cmd => format!("cd /d \"{dir}\" && {command}"),
    }
}

/// Expands `{query}`, `{query_url}`, `{arg1}`, `{arg2}`, `{plugin_dir}`, and `%ENV_VAR%` placeholders.
pub fn expand_template(template: &str, query: &str, plugin_dir: &Path) -> String {
    let args: Vec<&str> = query.split_whitespace().collect();
    let arg1 = args.first().copied().unwrap_or("");
    let arg2 = args.get(1).copied().unwrap_or("");
    let s = template
        .replace("{query}", query)
        .replace("{query_url}", &percent_encode(query))
        .replace("{arg1}", arg1)
        .replace("{arg2}", arg2)
        .replace("{plugin_dir}", &plugin_dir.to_string_lossy());
    expand_windows_env_vars(&s)
}

fn expand_windows_env_vars(input: &str) -> String {
    if !input.contains('%') {
        return input.to_string();
    }
    let mut out = String::with_capacity(input.len());
    let bytes = input.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            if let Some(end_rel) = input[i + 1..].find('%') {
                let var_name = &input[i + 1..i + 1 + end_rel];
                if !var_name.is_empty()
                    && var_name
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'_')
                {
                    if let Ok(val) = std::env::var(var_name) {
                        out.push_str(&val);
                        i = i + 1 + end_rel + 1;
                        continue;
                    }
                }
            }
        }
        let ch = input[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn split_command_line(line: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut current = String::new();
    let mut in_quotes = false;
    for ch in line.chars() {
        match ch {
            '"' => in_quotes = !in_quotes,
            c if c.is_whitespace() && !in_quotes => {
                if !current.is_empty() {
                    parts.push(std::mem::take(&mut current));
                }
            }
            c => current.push(c),
        }
    }
    if !current.is_empty() {
        parts.push(current);
    }
    parts
}

/// JSON / Rhai result item returned by Tier B & Tier C plugins.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct PluginResultJson {
    pub title: String,
    pub subtitle: String,
    pub icon: String,
    pub score: Option<i64>,
    pub primary: Option<PluginActionJson>,
    pub secondary: Option<PluginActionJson>,
    pub primary_hint: Option<String>,
    pub secondary_hint: Option<String>,
    pub help: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct PluginActionJson {
    #[serde(rename = "type")]
    pub kind: String,
    pub value: Option<String>,
    pub title: Option<String>,
    pub body: Option<String>,
    pub shell: Option<String>,
    pub cwd: Option<String>,
    pub inline: Option<bool>,
    pub elevated: Option<bool>,
    pub program: Option<String>,
    #[serde(default)]
    pub args: Vec<String>,
    pub timeout_ms: Option<u64>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
struct PluginExecResponseJson {
    #[serde(rename = "type")]
    r#type: String,
    value: Option<String>,
    title: Option<String>,
    body: Option<String>,
    toast: Option<String>,
    hide: Option<bool>,
}

impl PluginActionJson {
    fn into_action(self, plugin_id: &str, plugin_dir: &Path, default_timeout_ms: u64) -> Action {
        let val = self.value.unwrap_or_default();
        match self.kind.trim().to_ascii_lowercase().as_str() {
            "copy" => Action::CopyText(val),
            "paste" => Action::PasteText(val),
            "open_url" | "url" => Action::OpenUrl(val),
            "launch" => Action::LaunchTarget {
                target: val,
                elevated: self.elevated.unwrap_or(false),
            },
            "panel" => Action::ShowPanel {
                title: self.title.unwrap_or_else(|| "Plugin Output".to_string()),
                body: self.body.unwrap_or(val),
            },
            "fill" => Action::Custom {
                provider: "fill_input",
                payload: val,
            },
            "toast" => Action::ShowToast(val),
            "shell" => {
                let shell = match self
                    .shell
                    .as_deref()
                    .unwrap_or("powershell")
                    .to_ascii_lowercase()
                    .as_str()
                {
                    "cmd" => ShellKind::Cmd,
                    _ => ShellKind::PowerShell,
                };
                let cmd = wrap_with_cwd(shell, &val, self.cwd.as_deref());
                Action::RunShell {
                    shell,
                    command: cmd,
                    elevated: self.elevated.unwrap_or(false),
                    inline: self.inline.unwrap_or(true),
                }
            }
            "exec" => Action::RunPluginExec {
                plugin_id: plugin_id.to_string(),
                program: self.program.unwrap_or_else(|| "powershell.exe".to_string()),
                args: self.args,
                cwd: self
                    .cwd
                    .or_else(|| Some(plugin_dir.to_string_lossy().to_string())),
                timeout_ms: self.timeout_ms.unwrap_or(default_timeout_ms.max(30_000)),
            },
            _ => Action::NoOp,
        }
    }
}

impl PluginResultJson {
    #[allow(clippy::too_many_arguments)]
    fn into_result_item(
        self,
        plugin_id: &str,
        plugin_dir: &Path,
        idx: usize,
        query: &str,
        default_timeout_ms: u64,
        fallback_help: Option<String>,
        fallback_primary_hint: Option<String>,
        fallback_secondary_hint: Option<String>,
    ) -> ResultItem {
        let match_indices = substring_utf16_indices(&self.title, query);
        ResultItem {
            id: format!("plugin:{plugin_id}:item:{idx}"),
            provider_id: "plugins",
            title: self.title,
            subtitle: self.subtitle,
            icon: IconRef::Builtin(resolve_icon_tag(&self.icon)),
            score: self.score.unwrap_or(5000 - idx as i64),
            match_indices,
            primary: self
                .primary
                .map(|a| a.into_action(plugin_id, plugin_dir, default_timeout_ms))
                .unwrap_or(Action::NoOp),
            secondary: self
                .secondary
                .map(|a| a.into_action(plugin_id, plugin_dir, default_timeout_ms)),
            elevated: None,
            primary_hint: self.primary_hint.or(fallback_primary_hint),
            secondary_hint: self.secondary_hint.or(fallback_secondary_hint),
            help_text: self.help.or(fallback_help),
        }
    }
}

fn plugin_error_item(plugin_id: &str, name: &str, err: &str) -> ResultItem {
    ResultItem {
        id: format!("plugin:{plugin_id}:error"),
        provider_id: "plugins",
        title: format!("Plugin error ({name})"),
        subtitle: err.to_string(),
        icon: IconRef::Builtin("INFO"),
        score: 1000,
        match_indices: Vec::new(),
        primary: Action::ShowPanel {
            title: format!("Plugin Error — {name}"),
            body: err.to_string(),
        },
        secondary: None,
        elevated: None,
        primary_hint: Some("View Error".to_string()),
        secondary_hint: None,
        help_text: Some(err.to_string()),
    }
}

/// Maps any dynamic icon string from `plugin.toml` / Rhai / JSON to a static FOUR Lucide tag.
pub fn resolve_icon_tag(tag: &str) -> &'static str {
    match tag.trim().to_ascii_uppercase().as_str() {
        "CMD" | "PS" | "TERM" => "CMD",
        "ADMIN" | "SHIELD" => "ADMIN",
        "CALC" => "CALC",
        "WEB" | "GLOBE" => "WEB",
        "URL" | "LINK" => "URL",
        "DIR" | "FOLDER" => "DIR",
        "FILE" => "FILE",
        "MEDIA" | "MUSIC" => "MEDIA",
        "PLAY" => "PLAY",
        "PAUSE" => "PAUSE",
        "KILL" => "KILL",
        "HELP" => "HELP",
        "SETTINGS" | "GEAR" => "SETTINGS",
        "PALETTE" | "COLOR" => "PALETTE",
        "REFRESH" | "RELOAD" => "REFRESH",
        "ZAP" | "BOLT" => "ZAP",
        "QR" => "QR",
        "CAMERA" | "LENS" => "CAMERA",
        "SCAN" | "OCR" => "SCAN",
        "DOWNLOAD" | "SAVE" => "DOWNLOAD",
        "COPY" => "COPY",
        "VOL" => "VOL",
        "MUTE" => "MUTE",
        "MIC" => "MIC",
        "SUN" => "SUN",
        "MOON" => "MOON",
        "WIFI" => "WIFI",
        "BT" => "BT",
        "LOCK" => "LOCK",
        "POWER" => "POWER",
        "LOGOUT" => "LOGOUT",
        "TRASH" => "TRASH",
        "INFO" => "INFO",
        _ => "SPARK",
    }
}

/// Creates a sandboxed Rhai scripting engine with safe built-in helpers and an operation limit.
fn create_sandboxed_rhai_engine() -> Engine {
    let mut engine = Engine::new();
    engine.set_max_operations(RHAI_MAX_OPERATIONS);
    engine.set_max_expr_depths(32, 32);
    engine.set_max_string_size(524_288);
    engine.set_max_array_size(4096);

    engine.register_fn("b64_encode", |input: &str| base64_encode(input.as_bytes()));
    engine.register_fn("b64_decode", |input: &str| {
        base64_decode(input)
            .and_then(|bytes| String::from_utf8(bytes).ok())
            .unwrap_or_default()
    });
    engine.register_fn("url_encode", |input: &str| percent_encode(input));
    engine.register_fn("now_unix", || -> i64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0)
    });
    engine.register_fn("uuid_v4", generate_uuid_v4);
    engine.register_fn("read_plugin_file", |plugin_dir: &str, rel_path: &str| -> String {
        read_sandboxed_plugin_file(plugin_dir, rel_path).unwrap_or_default()
    });
    engine
}

/// Reads a UTF-8 file strictly inside `plugin_dir` (blocks `..` traversal and files > 512 KB).
fn read_sandboxed_plugin_file(plugin_dir: &str, rel_path: &str) -> Option<String> {
    let rel = Path::new(rel_path);
    if rel.is_absolute()
        || rel
            .components()
            .any(|c| matches!(c, std::path::Component::ParentDir | std::path::Component::RootDir | std::path::Component::Prefix(_)))
    {
        return None;
    }
    let full = Path::new(plugin_dir).join(rel);
    let meta = fs::metadata(&full).ok()?;
    if !meta.is_file() || meta.len() > 512 * 1024 {
        return None;
    }
    fs::read_to_string(&full).ok()
}

fn generate_uuid_v4() -> String {
    static COUNTER: AtomicU64 = AtomicU64::new(1);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0);
    let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
    let mut s1 = nanos ^ (seq.wrapping_mul(0x9E37_79B9_7F4A_7C15));
    let mut s2 = (nanos.rotate_left(23)) ^ (std::process::id() as u64).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    // SplitMix64 mixing
    let mix = |mut z: u64| -> u64 {
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    };
    s1 = mix(s1);
    s2 = mix(s2);
    let mut b = [0u8; 16];
    b[..8].copy_from_slice(&s1.to_le_bytes());
    b[8..].copy_from_slice(&s2.to_le_bytes());
    b[6] = (b[6] & 0x0F) | 0x40; // version 4
    b[8] = (b[8] & 0x3F) | 0x80; // variant 1
    format!(
        "{:02x}{:02x}{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7], b[8], b[9], b[10], b[11], b[12], b[13], b[14], b[15]
    )
}

fn base64_encode(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = if chunk.len() > 1 { chunk[1] as u32 } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] as u32 } else { 0 };
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((n >> 18) & 63) as usize] as char);
        out.push(TABLE[((n >> 12) & 63) as usize] as char);
        out.push(if chunk.len() > 1 {
            TABLE[((n >> 6) & 63) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[(n & 63) as usize] as char
        } else {
            '='
        });
    }
    out
}

fn base64_decode(input: &str) -> Option<Vec<u8>> {
    let clean: Vec<u8> = input
        .bytes()
        .filter(|b| !b.is_ascii_whitespace())
        .collect();
    if clean.len() % 4 != 0 {
        return None;
    }
    let val = |c: u8| -> Option<u32> {
        match c {
            b'A'..=b'Z' => Some((c - b'A') as u32),
            b'a'..=b'z' => Some((c - b'a' + 26) as u32),
            b'0'..=b'9' => Some((c - b'0' + 52) as u32),
            b'+' => Some(62),
            b'/' => Some(63),
            _ => None,
        }
    };
    let mut out = Vec::with_capacity((clean.len() / 4) * 3);
    for chunk in clean.chunks(4) {
        let a = val(chunk[0])?;
        let b = val(chunk[1])?;
        let pad1 = chunk[2] == b'=';
        let pad2 = chunk[3] == b'=';
        let c = if pad1 { 0 } else { val(chunk[2])? };
        let d = if pad2 { 0 } else { val(chunk[3])? };
        let n = (a << 18) | (b << 12) | (c << 6) | d;
        out.push(((n >> 16) & 0xFF) as u8);
        if !pad1 {
            out.push(((n >> 8) & 0xFF) as u8);
        }
        if !pad2 {
            out.push((n & 0xFF) as u8);
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn declarative_manifest_parses_and_expands_templates() {
        let toml_str = r#"
            [plugin]
            name = "Git Quick"
            version = "1.0.0"
            description = "Quick git push"

            [[commands]]
            command = "gitpush"
            aliases = ["gp"]
            usage = "/gitpush <msg>"
            description = "Commit and push"
            icon = "ZAP"
            action = "shell"
            shell = "powershell"
            cwd = "C:\\repo"
            run = "git commit -m \"{query}\" ; git push"
            inline = false
        "#;
        let manifest: PluginManifest = toml::from_str(toml_str).unwrap();
        assert_eq!(manifest.commands.len(), 1);
        assert!(manifest.commands[0].matches_name("gp"));
        let expanded = expand_template(
            manifest.commands[0].run.as_deref().unwrap(),
            "fix bug",
            Path::new("C:\\plugins\\gitpush"),
        );
        assert_eq!(expanded, "git commit -m \"fix bug\" ; git push");
    }

    #[test]
    fn rhai_sandbox_runs_valid_script_and_stops_infinite_loops() {
        let engine = create_sandboxed_rhai_engine();
        let good_ast = engine
            .compile(
                r#"
                fn on_query(ctx) {
                    let up = ctx.query.to_upper();
                    [#{
                        title: up,
                        subtitle: b64_encode(ctx.query),
                        icon: "COPY",
                        primary: #{ type: "copy", value: up }
                    }]
                }
            "#,
            )
            .unwrap();

        let plugin = LoadedPlugin {
            id: "test".to_string(),
            dir: PathBuf::from("."),
            manifest: PluginManifest {
                plugin: PluginMeta {
                    name: "Test".to_string(),
                    ..Default::default()
                },
                commands: vec![PluginCommandSpec {
                    command: "up".to_string(),
                    ..Default::default()
                }],
            },
            kind: PluginKind::Rhai,
            enabled: true,
            rhai_ast: Some(good_ast),
            load_error: None,
        };
        let reg = PluginRegistry::default();
        let items = reg.run_rhai_query(
            &plugin,
            &plugin.manifest.commands[0],
            plugin.rhai_ast.as_ref().unwrap(),
            "hello",
            3000,
        );
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].title, "HELLO");
        assert_eq!(items[0].subtitle, "aGVsbG8=");
        assert_eq!(items[0].primary, Action::CopyText("HELLO".to_string()));

        // Infinite loop must terminate cleanly via RHAI_MAX_OPERATIONS cap!
        let bad_ast = engine
            .compile("fn on_query(ctx) { loop {} }")
            .unwrap();
        let err_items = reg.run_rhai_query(
            &plugin,
            &plugin.manifest.commands[0],
            &bad_ast,
            "x",
            3000,
        );
        assert_eq!(err_items.len(), 1);
        assert!(err_items[0].title.contains("Plugin error"));
    }

    #[test]
    fn base64_and_uuid_helpers_work() {
        let enc = base64_encode(b"FOUR launcher");
        assert_eq!(base64_decode(&enc).unwrap(), b"FOUR launcher");
        let u1 = generate_uuid_v4();
        let u2 = generate_uuid_v4();
        assert_eq!(u1.len(), 36);
        assert_ne!(u1, u2);
    }

    #[test]
    fn bundled_starter_plugins_load_and_evaluate_cleanly() {
        let plugins_root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("plugins");
        let mut reg = PluginRegistry::default();
        reg.reload(&plugins_root, &[]);
        assert!(reg.plugins.len() >= 4);
        for p in &reg.plugins {
            assert!(
                p.load_error.is_none(),
                "Starter plugin '{}' had load error: {:?}",
                p.id,
                p.load_error
            );
        }

        let emoji_items = reg.evaluate_sync("emoji", "emoji", "fire", 3000).unwrap();
        assert!(!emoji_items.is_empty());
        assert_eq!(emoji_items[0].primary, Action::PasteText("🔥".to_string()));

        let b64_items = reg.evaluate_sync("devtools", "b64", "hello", 3000).unwrap();
        assert_eq!(b64_items[0].title, "aGVsbG8=");

        let color_items = reg.evaluate_sync("colorpicker", "color", "", 3000).unwrap();
        assert!(matches!(color_items[0].primary, Action::RunPluginExec { .. }));

        let git_items = reg.evaluate_sync("gitpush", "gitpush", "fix bug", 3000).unwrap();
        assert!(matches!(git_items[0].primary, Action::RunShell { .. }));
    }
}
