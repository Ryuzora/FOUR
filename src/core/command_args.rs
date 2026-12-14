//! Structured argument parser for parameterized `/commands`.
//!
//! Supports:
//! - Positional arguments (with `"quoted strings"`): `/save "my screenshot"`
//! - Named flags (`--flag value`, `--flag=value`, boolean `--check`): `/save --dir Desktop shot`
//! - Language/direction shorthand pairs (`id>en`, `--id-en`): `/tr id>en selamat pagi`

#![forbid(unsafe_code)]

use std::collections::HashMap;

/// Self-documenting metadata for every `/command` (keeps `/help` automatically in sync).
#[derive(Clone, Debug)]
pub struct CommandSpec {
    pub name: &'static str,
    pub aliases: &'static [&'static str],
    pub usage: &'static str,
    pub description: &'static str,
    pub help_detail: &'static str,
    pub requires_image: bool,
    pub completions: &'static [&'static str],
}

/// Parsed invocation of a `/command ...` string.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandArgs {
    /// Lowercase command name without leading `/` (e.g. `"help"`, `"save"`, `"tr"`).
    pub name: String,
    /// Non-flag positional arguments in order.
    pub positional: Vec<String>,
    /// Long flags without leading `--` (e.g. `"dir" => Some("Desktop")`, `"check" => None`).
    pub flags: HashMap<String, Option<String>>,
    /// Optional shorthand pair such as `("id", "en")` from `id>en` or `--id-en`.
    pub pair: Option<(String, String)>,
    /// All positional tokens joined with spaces (convenient for free-text payloads).
    pub rest: String,
}

impl CommandArgs {
    /// Parses input starting with `/` (or without `/`).
    pub fn parse(raw: &str) -> Self {
        let trimmed = raw.trim().strip_prefix('/').unwrap_or(raw.trim());
        let tokens = tokenize(trimmed);
        let mut iter = tokens.into_iter();

        let name = iter
            .next()
            .map(|s| s.to_ascii_lowercase())
            .unwrap_or_default();

        let mut positional = Vec::new();
        let mut flags: HashMap<String, Option<String>> = HashMap::new();
        let mut pair: Option<(String, String)> = None;

        let remaining: Vec<String> = iter.collect();
        let mut i = 0;
        while i < remaining.len() {
            let tok = &remaining[i];

            if let Some(flag_body) = tok.strip_prefix("--") {
                if let Some((k, v)) = flag_body.split_once('=') {
                    flags.insert(k.to_ascii_lowercase(), Some(v.to_string()));
                } else if let Some((a, b)) = parse_lang_dash_pair(flag_body) {
                    pair = Some((a, b));
                } else {
                    let key = flag_body.to_ascii_lowercase();
                    // Treat the next token as a value only if it doesn't start with `--`
                    // and this isn't a known boolean flag.
                    let is_bool_flag = matches!(key.as_str(), "check" | "copy" | "force" | "now");
                    if !is_bool_flag
                        && i + 1 < remaining.len()
                        && !remaining[i + 1].starts_with("--")
                    {
                        flags.insert(key, Some(remaining[i + 1].clone()));
                        i += 1;
                    } else {
                        flags.insert(key, None);
                    }
                }
            } else if pair.is_none() && parse_arrow_pair(tok).is_some() {
                pair = parse_arrow_pair(tok);
            } else {
                positional.push(tok.clone());
            }
            i += 1;
        }

        let rest = positional.join(" ");
        Self {
            name,
            positional,
            flags,
            pair,
            rest,
        }
    }

    pub fn has_flag(&self, key: &str) -> bool {
        self.flags.contains_key(key)
    }

    pub fn flag_value(&self, key: &str) -> Option<&str> {
        self.flags.get(key).and_then(|v| v.as_deref())
    }
}

/// Parses `id>en` or `en>id` (2–3 ASCII letters on each side of `>`).
fn parse_arrow_pair(tok: &str) -> Option<(String, String)> {
    let (a, b) = tok.split_once('>')?;
    if is_lang_code(a) && is_lang_code(b) {
        Some((a.to_ascii_lowercase(), b.to_ascii_lowercase()))
    } else {
        None
    }
}

/// Parses `--id-en` or `--en-id` (exact 2-letter ISO codes separated by `-`).
fn parse_lang_dash_pair(body: &str) -> Option<(String, String)> {
    let (a, b) = body.split_once('-')?;
    if a.len() == 2 && b.len() == 2 && is_lang_code(a) && is_lang_code(b) {
        Some((a.to_ascii_lowercase(), b.to_ascii_lowercase()))
    } else {
        None
    }
}

fn is_lang_code(s: &str) -> bool {
    (2..=3).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_alphabetic())
}

fn tokenize(input: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut current = String::new();
    let mut in_quotes = false;

    for ch in input.chars() {
        match ch {
            '"' => in_quotes = !in_quotes,
            c if c.is_whitespace() && !in_quotes => {
                if !current.is_empty() {
                    out.push(std::mem::take(&mut current));
                }
            }
            c => current.push(c),
        }
    }
    if !current.is_empty() {
        out.push(current);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_flags_and_quoted_positional_args() {
        let args = CommandArgs::parse(r#"/save --dir Desktop "my receipt""#);
        assert_eq!(args.name, "save");
        assert_eq!(args.flag_value("dir"), Some("Desktop"));
        assert_eq!(args.positional, vec!["my receipt"]);
        assert_eq!(args.rest, "my receipt");
    }

    #[test]
    fn parses_translation_arrow_and_dash_pairs() {
        let a = CommandArgs::parse("/tr id>en selamat pagi");
        assert_eq!(a.name, "tr");
        assert_eq!(a.pair, Some(("id".to_string(), "en".to_string())));
        assert_eq!(a.rest, "selamat pagi");

        let b = CommandArgs::parse("/tr --id-en selamat pagi");
        assert_eq!(b.pair, Some(("id".to_string(), "en".to_string())));
        assert_eq!(b.rest, "selamat pagi");
    }

    #[test]
    fn parses_boolean_and_equals_flags() {
        let args = CommandArgs::parse("/update --check --channel=beta");
        assert_eq!(args.name, "update");
        assert!(args.has_flag("check"));
        assert_eq!(args.flag_value("channel"), Some("beta"));
    }
}
