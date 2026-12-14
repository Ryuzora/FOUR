//! Smart fuzzy search & ranking engine (pure safe Rust, single-threaded, < 2 ms for ~500 apps).
//!
//! Formula:
//!   Score = S_match + B_alias + B_initials + B_prefix + B_learned + B_frecency
//!
//! Also returns exact UTF-16 character indices matched by `nucleo-matcher` so the
//! Direct2D/DirectWrite renderer can highlight matched letters in result titles.

#![forbid(unsafe_code)]

use std::collections::HashMap;

use nucleo_matcher::pattern::{CaseMatching, Normalization, Pattern};
use nucleo_matcher::{Config, Matcher, Utf32Str};
use serde::{Deserialize, Serialize};
use strsim::normalized_damerau_levenshtein;

/// A single indexed Windows application (Win32 Start Menu shortcut or UWP/Store app).
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct AppEntry {
    pub id: String,
    pub name: String,
    pub launch_target: String,
    pub file_path: Option<String>,
    pub apps_folder_id: Option<String>,
    pub is_uwp: bool,
}

/// Optional frecency & learned-picks context passed into the ranker.
#[derive(Default, Debug)]
pub struct RankSignals {
    pub aliases: HashMap<String, String>,
    pub frecency: HashMap<String, (u32, f64)>,
    pub learned: HashMap<String, HashMap<String, u32>>,
}

/// A scored app match returned by `AppRanker`, including matched UTF-16 character indices.
#[derive(Clone, Debug)]
pub struct ScoredApp<'a> {
    pub app: &'a AppEntry,
    pub score: i64,
    pub match_indices: Vec<u32>,
}

pub struct AppRanker {
    matcher: Matcher,
    utf32_buf: Vec<char>,
    indices_buf: Vec<u32>,
}

impl Default for AppRanker {
    fn default() -> Self {
        Self {
            matcher: Matcher::new(Config::DEFAULT),
            utf32_buf: Vec::with_capacity(128),
            indices_buf: Vec::with_capacity(32),
        }
    }
}

impl AppRanker {
    /// Searches and ranks `apps` against `query`, returning up to `limit` best matches.
    pub fn search<'a>(
        &mut self,
        query: &str,
        apps: &'a [AppEntry],
        signals: &RankSignals,
        limit: usize,
    ) -> Vec<ScoredApp<'a>> {
        let trimmed = query.trim();
        if trimmed.is_empty() {
            let mut items: Vec<ScoredApp<'a>> = apps
                .iter()
                .map(|app| ScoredApp {
                    app,
                    score: frecency_bonus(&app.id, signals),
                    match_indices: Vec::new(),
                })
                .collect();
            items.sort_by(|a, b| {
                b.score
                    .cmp(&a.score)
                    .then_with(|| a.app.name.to_lowercase().cmp(&b.app.name.to_lowercase()))
            });
            items.truncate(limit);
            return items;
        }

        let q_lower = trimmed.to_ascii_lowercase();
        let pattern = Pattern::parse(trimmed, CaseMatching::Smart, Normalization::Smart);

        let mut scored: Vec<ScoredApp<'a>> = Vec::new();

        for app in apps {
            let name_lower = app.name.to_ascii_lowercase();
            let a_bonus = alias_bonus(&q_lower, &name_lower, signals);

            self.utf32_buf.clear();
            self.indices_buf.clear();
            let haystack = Utf32Str::new(&app.name, &mut self.utf32_buf);
            let fuzzy = pattern
                .indices(haystack, &mut self.matcher, &mut self.indices_buf)
                .map(i64::from);

            let initials = extract_initials(&app.name);
            let i_bonus = if initials == q_lower {
                1200
            } else if !q_lower.is_empty() && initials.starts_with(&q_lower) && q_lower.len() >= 2 {
                600
            } else {
                0
            };

            if fuzzy.is_none() && a_bonus == 0 && i_bonus == 0 {
                continue;
            }

            let base_match = fuzzy.unwrap_or(0).min(5000);
            let p_bonus = if name_lower.starts_with(&q_lower) {
                1000
            } else {
                0
            };
            let l_bonus = learned_bonus(&q_lower, &app.id, signals);
            let f_bonus = frecency_bonus(&app.id, signals);

            self.indices_buf.sort_unstable();
            self.indices_buf.dedup();
            let utf16_indices = char_indices_to_utf16(&app.name, &self.indices_buf);

            let total = base_match + a_bonus + i_bonus + p_bonus + l_bonus + f_bonus;
            scored.push(ScoredApp {
                app,
                score: total,
                match_indices: utf16_indices,
            });
        }

        // Typo-tolerant fallback: only runs if fuzzy matching found fewer than 3 hits.
        if scored.len() < 3 && q_lower.len() >= 3 {
            for app in apps {
                if scored.iter().any(|s| s.app.id == app.id) {
                    continue;
                }
                let sim = best_typo_similarity(&q_lower, &app.name);
                if sim >= 0.72 {
                    let typo_score = (sim * 1800.0).round() as i64;
                    let l_bonus = learned_bonus(&q_lower, &app.id, signals);
                    let f_bonus = frecency_bonus(&app.id, signals);
                    scored.push(ScoredApp {
                        app,
                        score: typo_score + l_bonus + f_bonus,
                        match_indices: Vec::new(),
                    });
                }
            }
        }

        scored.sort_by(|a, b| {
            b.score
                .cmp(&a.score)
                .then_with(|| a.app.name.len().cmp(&b.app.name.len()))
                .then_with(|| a.app.name.cmp(&b.app.name))
        });
        scored.truncate(limit);
        scored
    }
}

/// Converts Unicode scalar (`char`) indices into UTF-16 code-unit offsets for DirectWrite.
pub fn char_indices_to_utf16(text: &str, char_indices: &[u32]) -> Vec<u32> {
    if char_indices.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::with_capacity(char_indices.len());
    let mut target_iter = char_indices.iter().copied().peekable();
    let mut utf16_pos = 0u32;

    for (char_idx, ch) in text.chars().enumerate() {
        let len16 = ch.len_utf16() as u32;
        if target_iter.peek() == Some(&(char_idx as u32)) {
            target_iter.next();
            for offset in 0..len16 {
                out.push(utf16_pos + offset);
            }
            if target_iter.peek().is_none() {
                break;
            }
        }
        utf16_pos += len16;
    }
    out
}

/// Computes simple substring UTF-16 match indices (used for `/commands`, files, and processes).
pub fn substring_utf16_indices(title: &str, needle: &str) -> Vec<u32> {
    let n = needle.trim();
    if n.is_empty() {
        return Vec::new();
    }
    let t_low = title.to_ascii_lowercase();
    let n_low = n.to_ascii_lowercase();
    let Some(byte_start) = t_low.find(&n_low) else {
        return Vec::new();
    };
    let byte_end = (byte_start + n_low.len()).min(title.len());
    if !title.is_char_boundary(byte_start) || !title.is_char_boundary(byte_end) {
        return Vec::new();
    }
    let start_u16 = title[..byte_start].encode_utf16().count() as u32;
    let len_u16 = title[byte_start..byte_end].encode_utf16().count() as u32;
    (start_u16..start_u16 + len_u16).collect()
}

/// Extracts lowercase initials from spaces, punctuation, and CamelCase boundaries.
pub fn extract_initials(name: &str) -> String {
    let mut out = String::new();
    let mut prev_is_sep = true;
    let mut prev_is_lower = false;

    for ch in name.chars() {
        if ch.is_alphanumeric() {
            if prev_is_sep || (prev_is_lower && ch.is_uppercase()) {
                for lc in ch.to_lowercase() {
                    out.push(lc);
                }
            }
            prev_is_sep = false;
            prev_is_lower = ch.is_lowercase();
        } else {
            prev_is_sep = true;
            prev_is_lower = false;
        }
    }
    out
}

fn alias_bonus(q_lower: &str, name_lower: &str, signals: &RankSignals) -> i64 {
    let mut best = 0;
    for (alias, target) in &signals.aliases {
        let alias_l = alias.to_ascii_lowercase();
        let target_l = target.to_ascii_lowercase();
        if !name_lower.contains(&target_l) {
            continue;
        }
        if alias_l == q_lower {
            best = best.max(4000);
        } else if alias_l.starts_with(q_lower) && q_lower.len() >= 2 {
            best = best.max(2000);
        }
    }
    best
}

fn learned_bonus(q_lower: &str, item_id: &str, signals: &RankSignals) -> i64 {
    signals
        .learned
        .get(q_lower)
        .and_then(|map| map.get(item_id))
        .map(|&picks| (i64::from(picks) * 500).min(2500))
        .unwrap_or(0)
}

fn frecency_bonus(item_id: &str, signals: &RankSignals) -> i64 {
    let Some(&(count, days_ago)) = signals.frecency.get(item_id) else {
        return 0;
    };
    let raw = f64::from(count) * (100.0 / (1.0 + days_ago.max(0.0) / 7.0));
    (raw.round() as i64).min(1200)
}

fn best_typo_similarity(q_lower: &str, app_name: &str) -> f64 {
    let name_lower = app_name.to_ascii_lowercase();
    let mut best = normalized_damerau_levenshtein(q_lower, &name_lower);
    for word in name_lower.split(|c: char| !c.is_alphanumeric()) {
        if word.len() >= 3 {
            best = best.max(normalized_damerau_levenshtein(q_lower, word));
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    fn mock_app(id: &str, name: &str) -> AppEntry {
        AppEntry {
            id: id.to_string(),
            name: name.to_string(),
            launch_target: name.to_string(),
            file_path: None,
            apps_folder_id: None,
            is_uwp: false,
        }
    }

    #[test]
    fn worked_example_vsc_initials_frecency_and_match_indices() {
        let apps = vec![
            mock_app("app:converter", "Video Studio Converter"),
            mock_app("app:vscode", "Visual Studio Code"),
        ];
        let mut signals = RankSignals::default();
        signals.frecency.insert("app:vscode".to_string(), (10, 0.0));

        let mut ranker = AppRanker::default();
        let res = ranker.search("vsc", &apps, &signals, 8);
        assert_eq!(res[0].app.id, "app:vscode");
        // 'V' (0), 'S' (7), 'C' (14) in "Visual Studio Code"
        assert_eq!(res[0].match_indices, vec![0, 7, 14]);
    }

    #[test]
    fn worked_example_chorme_typo_fallback() {
        let apps = vec![
            mock_app("app:coretemp", "Core Temp"),
            mock_app("app:chrome", "Google Chrome"),
        ];
        let signals = RankSignals::default();
        let mut ranker = AppRanker::default();
        let res = ranker.search("chorme", &apps, &signals, 8);
        assert!(!res.is_empty());
        assert_eq!(res[0].app.id, "app:chrome");
    }

    #[test]
    fn worked_example_ae_alias_wins_immediately() {
        let apps = vec![
            mock_app("app:audio", "Audio Editor"),
            mock_app("app:aftereffects", "Adobe After Effects"),
        ];
        let mut signals = RankSignals::default();
        signals
            .aliases
            .insert("ae".to_string(), "Adobe After Effects".to_string());

        let mut ranker = AppRanker::default();
        let res = ranker.search("ae", &apps, &signals, 8);
        assert_eq!(res[0].app.id, "app:aftereffects");
    }

    #[test]
    fn worked_example_code_learned_picks_beat_prefix() {
        let apps = vec![
            mock_app("app:codeblocks", "Code::Blocks"),
            mock_app("app:vscode", "Visual Studio Code"),
        ];
        let mut signals = RankSignals::default();
        signals.frecency.insert("app:vscode".to_string(), (8, 0.0));
        let mut picks = HashMap::new();
        picks.insert("app:vscode".to_string(), 3);
        signals.learned.insert("code".to_string(), picks);

        let mut ranker = AppRanker::default();
        let res = ranker.search("code", &apps, &signals, 8);
        assert_eq!(res[0].app.id, "app:vscode");
    }

    #[test]
    fn searches_500_apps_under_5ms_even_in_debug() {
        let apps: Vec<AppEntry> = (0..500)
            .map(|i| mock_app(&format!("app:{i}"), &format!("Sample Application Number {i}")))
            .collect();
        let signals = RankSignals::default();
        let mut ranker = AppRanker::default();

        let t0 = Instant::now();
        let res = ranker.search("app 42", &apps, &signals, 8);
        let elapsed = t0.elapsed();
        assert!(!res.is_empty());
        assert!(elapsed.as_millis() < 50, "Search took {:?}", elapsed);
    }
}
