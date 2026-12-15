//! Core safe-Rust data structures shared by all providers, the router, and the UI.

#![forbid(unsafe_code)]
#![allow(dead_code)] // Remaining variants are wired up in Milestones 6–9.

pub mod command_args;
pub mod frecency;
pub mod provider;
pub mod ranker;
pub mod router;

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use router::ShellKind;

/// Lightweight generation-based cancellation token.
#[derive(Clone, Debug)]
pub struct CancelToken {
    generation: u64,
    current: Arc<AtomicU64>,
}

impl CancelToken {
    pub fn new(current: Arc<AtomicU64>) -> Self {
        let generation = current.load(Ordering::Acquire);
        Self {
            generation,
            current,
        }
    }

    pub fn is_cancelled(&self) -> bool {
        self.current.load(Ordering::Acquire) != self.generation
    }
}

/// Context passed to every provider during a search query.
pub struct SearchContext<'a> {
    pub raw_input: &'a str,
    pub query: &'a str,
    pub run_as_admin: bool,
    pub attached_image: bool,
    pub cancel: CancelToken,
}

/// Lazy icon reference — actual icon pixels are loaded only for visible rows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum IconRef {
    None,
    App {
        cache_key: String,
        apps_folder_id: Option<String>,
        file_path: Option<String>,
    },
    Builtin(&'static str),
}

/// Media playback control command (pure safe enum mapped to WinRT GSMTC).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaAction {
    TogglePlayPause,
    Play,
    Pause,
    Next,
    Prev,
}

/// Action triggered when the user activates a result item.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    NoOp,
    CopyText(String),
    PasteText(String),
    ShowPanel {
        title: String,
        body: String,
    },
    ShowToast(String),
    RunPluginExec {
        plugin_id: String,
        program: String,
        args: Vec<String>,
        cwd: Option<String>,
        timeout_ms: u64,
    },
    OpenUrl(String),
    LaunchTarget {
        target: String,
        elevated: bool,
    },
    OpenContainingFolder(String),
    RunShell {
        shell: ShellKind,
        command: String,
        elevated: bool,
        inline: bool,
    },
    KillProcess {
        pid: u32,
        name: String,
    },
    MediaControl {
        session_index: Option<usize>,
        command: MediaAction,
    },
    ConnectWifi {
        ssid: String,
        password: String,
        auth_type: String,
    },
    Custom {
        provider: &'static str,
        payload: String,
    },
}

/// A single row displayed in the launcher result list.
#[derive(Clone, Debug)]
pub struct ResultItem {
    pub id: String,
    pub provider_id: &'static str,
    pub title: String,
    pub subtitle: String,
    pub icon: IconRef,
    pub score: i64,
    /// UTF-16 code-unit indices in `title` that matched the query (for accent highlighting).
    pub match_indices: Vec<u32>,
    pub primary: Action,
    pub secondary: Option<Action>,
    pub elevated: Option<Action>,
    /// Optional short footer label for `Enter` (e.g. `"Auto-Paste"`, `"Pick Pixel"`).
    pub primary_hint: Option<String>,
    /// Optional short footer label for `Shift+Enter` (e.g. `"Copy"`, `"Open Folder"`).
    pub secondary_hint: Option<String>,
    /// Optional detailed help/description shown in an Output Panel on `Ctrl+Enter`.
    pub help_text: Option<String>,
}

/// What the launcher window should do after an action executes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ExecuteOutcome {
    HideWindow,
    KeepOpenAndClearInput,
    ShowMessage(String),
    QuitApp,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cancel_token_triggers_on_next_generation() {
        let counter = Arc::new(AtomicU64::new(1));
        let token = CancelToken::new(Arc::clone(&counter));
        assert!(!token.is_cancelled());

        counter.fetch_add(1, Ordering::Release);
        assert!(token.is_cancelled());
    }
}
