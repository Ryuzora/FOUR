//! Extensible Provider trait implemented by apps, shell, calc, files, media, commands, and future plugins.

#![forbid(unsafe_code)]
#![allow(dead_code)] // Implemented by providers starting in Milestones 4–5.

use super::{Action, ExecuteOutcome, ResultItem, SearchContext};

/// Every search source in FOUR implements this trait.
pub trait Provider: Send + Sync {
    /// Stable unique identifier (e.g. "apps", "calc", "files", "media").
    fn id(&self) -> &'static str;

    /// Fast synchronous search (< 2 ms).
    fn query_sync(&self, _ctx: &SearchContext<'_>) -> Vec<ResultItem> {
        Vec::new()
    }

    /// Background search run on the worker thread; should check `ctx.cancel.is_cancelled()`.
    fn query_async(&self, _ctx: &SearchContext<'_>) -> Vec<ResultItem> {
        Vec::new()
    }

    /// Runs when the user presses Enter / Shift+Enter / Ctrl+Shift+Enter on an item.
    fn execute(&self, _action: &Action) -> ExecuteOutcome {
        ExecuteOutcome::HideWindow
    }
}
