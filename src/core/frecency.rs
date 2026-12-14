//! Persistent frecency (frequency + recency) and learned query->item picks.
//!
//! Stored as human-readable JSON at `%LOCALAPPDATA%\FOUR\frecency.json` and
//! written atomically only when the user launches an item (0 idle CPU).

#![forbid(unsafe_code)]

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::core::ranker::RankSignals;
use crate::logger;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct UsageStat {
    pub count: u32,
    pub last_used_epoch: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FrecencyStore {
    pub version: u32,
    pub items: HashMap<String, UsageStat>,
    /// lowercase query -> (item_id -> pick_count)
    pub learned: HashMap<String, HashMap<String, u32>>,
}

impl Default for FrecencyStore {
    fn default() -> Self {
        Self {
            version: 1,
            items: HashMap::new(),
            learned: HashMap::new(),
        }
    }
}

impl FrecencyStore {
    pub fn file_path() -> PathBuf {
        let base = std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."));
        base.join("FOUR").join("frecency.json")
    }

    pub fn load(path: &Path) -> Self {
        let Ok(text) = fs::read_to_string(path) else {
            return Self::default();
        };
        serde_json::from_str(&text).unwrap_or_else(|err| {
            logger::error(&format!("Failed to parse frecency.json (starting fresh): {err}"));
            Self::default()
        })
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("Create frecency dir failed: {e}"))?;
        }
        let json = serde_json::to_string_pretty(self)
            .map_err(|e| format!("Serialize frecency.json failed: {e}"))?;
        let tmp = path.with_extension("json.tmp");
        fs::write(&tmp, json).map_err(|e| format!("Write frecency.json.tmp failed: {e}"))?;
        if let Err(err) = fs::rename(&tmp, path) {
            let _ = fs::remove_file(path);
            fs::rename(&tmp, path).map_err(|e| format!("Replace frecency.json failed ({err}; {e})"))?;
        }
        Ok(())
    }

    /// Records a launch for `item_id` (and learns `query -> item_id` if query has >= 2 chars).
    pub fn record_launch(&mut self, query: &str, item_id: &str) {
        let now = now_epoch_secs();
        let entry = self.items.entry(item_id.to_string()).or_default();
        entry.count = entry.count.saturating_add(1);
        entry.last_used_epoch = now;

        let q = query.trim().to_ascii_lowercase();
        if q.len() >= 2 && !q.starts_with('/') && !q.starts_with('>') && !q.starts_with('!') {
            let picks = self.learned.entry(q).or_default();
            let c = picks.entry(item_id.to_string()).or_insert(0);
            *c = c.saturating_add(1);
        }
    }

    /// Projects stored timestamps & learned picks into `RankSignals` for `AppRanker`.
    pub fn sync_to_signals(&self, signals: &mut RankSignals) {
        let now = now_epoch_secs();
        signals.frecency.clear();
        for (id, stat) in &self.items {
            let days = now.saturating_sub(stat.last_used_epoch) as f64 / 86_400.0;
            signals.frecency.insert(id.clone(), (stat.count, days));
        }
        signals.learned = self.learned.clone();
    }
}

fn now_epoch_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frecency_records_persists_and_populates_signals() {
        let dir = std::env::temp_dir().join("four_frecency_test");
        let _ = fs::remove_dir_all(&dir);
        let path = dir.join("frecency.json");

        let mut store = FrecencyStore::default();
        store.record_launch("code", "app:vscode");
        store.record_launch("code", "app:vscode");
        store.save(&path).unwrap();

        let reloaded = FrecencyStore::load(&path);
        let mut signals = RankSignals::default();
        reloaded.sync_to_signals(&mut signals);

        assert_eq!(signals.frecency.get("app:vscode").map(|v| v.0), Some(2));
        assert_eq!(
            signals
                .learned
                .get("code")
                .and_then(|m| m.get("app:vscode"))
                .copied(),
            Some(2)
        );

        let _ = fs::remove_dir_all(&dir);
    }
}
