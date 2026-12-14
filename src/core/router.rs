//! Longest-prefix query router and auto-detection rules (pure safe Rust).
//!
//! Consistent design:
//! - Punctuation prefixes only: `>`, `>>`, `!>`, `!>>`, `! `, `=`
//! - All word-based tools and web searches live under `/`:
//!   `/f` (`/file`), `/kill`, `/m` (`/media`), `/g` (`/google`), `/yt` (`/youtube`),
//!   `/gh` (`/github`), `/w` (`/wiki`), `/tr` (`/translate`), plus all built-in `/commands`.
//! - `/` only triggers when it is the very first character, so `10 / 2` never conflicts.

#![forbid(unsafe_code)]

use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShellKind {
    Cmd,
    PowerShell,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SearchEngine {
    /// Primary slash command name without leading `/` (e.g. `"google"`, `"youtube"`).
    pub command: String,
    /// Short aliases without leading `/` (e.g. `["g"]`, `["yt"]`).
    pub aliases: Vec<String>,
    pub name: String,
    pub url_template: String,
}

impl SearchEngine {
    pub fn defaults() -> Vec<Self> {
        vec![
            Self {
                command: "google".to_string(),
                aliases: vec!["g".to_string()],
                name: "Google".to_string(),
                url_template: "https://www.google.com/search?q=%s".to_string(),
            },
            Self {
                command: "youtube".to_string(),
                aliases: vec!["yt".to_string()],
                name: "YouTube".to_string(),
                url_template: "https://www.youtube.com/results?search_query=%s".to_string(),
            },
            Self {
                command: "github".to_string(),
                aliases: vec!["gh".to_string()],
                name: "GitHub".to_string(),
                url_template: "https://github.com/search?q=%s".to_string(),
            },
            Self {
                command: "wikipedia".to_string(),
                aliases: vec!["w".to_string(), "wiki".to_string()],
                name: "Wikipedia".to_string(),
                url_template: "https://en.wikipedia.org/w/index.php?search=%s".to_string(),
            },
            Self {
                command: "translate".to_string(),
                aliases: vec!["tr".to_string()],
                name: "Google Translate".to_string(),
                url_template: "https://translate.google.com/?sl=auto&tl=id&text=%s".to_string(),
            },
        ]
    }

    pub fn matches_name(&self, name_lower: &str) -> bool {
        self.command == name_lower || self.aliases.iter().any(|a| a == name_lower)
    }

    pub fn build_url(&self, query: &str) -> String {
        self.url_template.replace("%s", &percent_encode(query))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Route {
    Shell {
        shell: ShellKind,
        elevated: bool,
        command: String,
    },
    AdminApps {
        query: String,
    },
    Command {
        raw: String,
    },
    Calc {
        expr: String,
    },
    WebSearch {
        engine: SearchEngine,
        query: String,
    },
    Files {
        query: String,
    },
    Kill {
        query: String,
    },
    Media {
        query: String,
    },
    Default {
        query: String,
    },
}

/// Routes raw user input to the appropriate mode using longest-prefix matching.
pub fn route_input(raw: &str, engines: &[SearchEngine]) -> Route {
    let trimmed_start = raw.trim_start();

    // 1. Punctuation prefixes for shell & elevated admin mode (longest match first).
    if let Some(rest) = trimmed_start.strip_prefix("!>>") {
        return Route::Shell {
            shell: ShellKind::PowerShell,
            elevated: true,
            command: rest.trim().to_string(),
        };
    }
    if let Some(rest) = trimmed_start.strip_prefix("!>") {
        return Route::Shell {
            shell: ShellKind::Cmd,
            elevated: true,
            command: rest.trim().to_string(),
        };
    }
    if let Some(rest) = trimmed_start.strip_prefix("! ") {
        return Route::AdminApps {
            query: rest.trim().to_string(),
        };
    }
    if let Some(rest) = trimmed_start.strip_prefix(">>") {
        return Route::Shell {
            shell: ShellKind::PowerShell,
            elevated: false,
            command: rest.trim().to_string(),
        };
    }
    if let Some(rest) = trimmed_start.strip_prefix('>') {
        return Route::Shell {
            shell: ShellKind::Cmd,
            elevated: false,
            command: rest.trim().to_string(),
        };
    }

    // 2. Explicit calculator (`=`).
    if let Some(rest) = trimmed_start.strip_prefix('=') {
        return Route::Calc {
            expr: rest.trim().to_string(),
        };
    }

    // 3. Unified `/` commands: tools (`/f`, `/kill`, `/m`), web searches (`/g`, `/yt`, ...),
    //    and built-in launcher commands (`/help`, `/qr`, `/theme`, etc.).
    if let Some(body) = trimmed_start.strip_prefix('/') {
        // Check if user typed `/cmd ...` (with a trailing space) or exact `/m` / `/media`.
        if let Some((cmd_raw, rest)) = split_cmd_and_rest(body) {
            let cmd = cmd_raw.to_ascii_lowercase();
            match cmd.as_str() {
                "f" | "file" | "files" => {
                    return Route::Files {
                        query: rest.trim().to_string(),
                    };
                }
                "kill" => {
                    return Route::Kill {
                        query: rest.trim().to_string(),
                    };
                }
                "m" | "media" => {
                    return Route::Media {
                        query: rest.trim().to_string(),
                    };
                }
                _ => {
                    if let Some(engine) = engines.iter().find(|e| e.matches_name(&cmd)) {
                        return Route::WebSearch {
                            engine: engine.clone(),
                            query: rest.trim().to_string(),
                        };
                    }
                }
            }
        } else {
            let exact = body.trim().to_ascii_lowercase();
            if exact == "m" || exact == "media" {
                return Route::Media {
                    query: String::new(),
                };
            }
        }

        return Route::Command {
            raw: trimmed_start.to_string(),
        };
    }

    Route::Default {
        query: trimmed_start.trim().to_string(),
    }
}

/// Splits `"g rust direct2d"` into `Some(("g", "rust direct2d"))` (only when a space follows the command).
fn split_cmd_and_rest(body: &str) -> Option<(&str, &str)> {
    let idx = body.find(char::is_whitespace)?;
    let cmd = &body[..idx];
    if cmd.is_empty() {
        return None;
    }
    Some((cmd, &body[idx + 1..]))
}

/// Detects whether a query looks like a URL (returns normalized `https://...` URL if so).
pub fn detect_url(query: &str) -> Option<String> {
    let q = query.trim();
    if q.is_empty() || q.contains(char::is_whitespace) {
        return None;
    }
    if q.starts_with("http://") || q.starts_with("https://") {
        return Some(q.to_string());
    }
    let host = q.split('/').next()?;
    let (left, tld) = host.rsplit_once('.')?;
    let common_tld = matches!(
        tld.to_ascii_lowercase().as_str(),
        "com" | "org" | "net" | "io" | "dev" | "rs" | "id" | "co" | "edu" | "gov" | "ai" | "gg"
    );
    if !left.is_empty() && common_tld && !q.contains('\\') {
        Some(format!("https://{q}"))
    } else {
        None
    }
}

/// Detects whether a query is an existing Windows filesystem path (e.g. `C:\Windows`).
pub fn detect_windows_path(query: &str) -> Option<String> {
    let q = query.trim().trim_matches('"');
    let looks_like_path = (q.len() >= 3
        && q.as_bytes()[0].is_ascii_alphabetic()
        && q.as_bytes()[1] == b':'
        && (q.as_bytes()[2] == b'\\' || q.as_bytes()[2] == b'/'))
        || q.starts_with(r"\\");
    if looks_like_path && Path::new(q).exists() {
        Some(q.to_string())
    } else {
        None
    }
}

/// RFC 3986 percent-encoding for URLs & URI schemes (encodes spaces as `%20`).
pub fn percent_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for byte in input.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{:02X}", byte));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn longest_shell_and_admin_prefixes_match_correctly() {
        let engines = SearchEngine::defaults();

        assert_eq!(
            route_input("!>> Get-Service", &engines),
            Route::Shell {
                shell: ShellKind::PowerShell,
                elevated: true,
                command: "Get-Service".to_string(),
            }
        );
        assert_eq!(
            route_input("!> sfc /scannow", &engines),
            Route::Shell {
                shell: ShellKind::Cmd,
                elevated: true,
                command: "sfc /scannow".to_string(),
            }
        );
        assert_eq!(
            route_input("! notepad", &engines),
            Route::AdminApps {
                query: "notepad".to_string()
            }
        );
        assert_eq!(
            route_input(">> Get-Date", &engines),
            Route::Shell {
                shell: ShellKind::PowerShell,
                elevated: false,
                command: "Get-Date".to_string(),
            }
        );
        assert_eq!(
            route_input("> ipconfig", &engines),
            Route::Shell {
                shell: ShellKind::Cmd,
                elevated: false,
                command: "ipconfig".to_string(),
            }
        );
    }

    #[test]
    fn slash_never_conflicts_with_mid_query_division() {
        let engines = SearchEngine::defaults();
        assert_eq!(
            route_input("10 / 2", &engines),
            Route::Default {
                query: "10 / 2".to_string()
            }
        );
        assert_eq!(
            route_input("/help shell", &engines),
            Route::Command {
                raw: "/help shell".to_string()
            }
        );
    }

    #[test]
    fn unified_slash_tools_and_web_searches_route_cleanly() {
        let engines = SearchEngine::defaults();

        // Bare words no longer hijack app search!
        assert_eq!(
            route_input("g rust", &engines),
            Route::Default {
                query: "g rust".to_string()
            }
        );
        assert_eq!(
            route_input("f laporan", &engines),
            Route::Default {
                query: "f laporan".to_string()
            }
        );

        // Slash tools & web search engines (both full names and aliases)
        assert_eq!(
            route_input("/f laporan.docx", &engines),
            Route::Files {
                query: "laporan.docx".to_string()
            }
        );
        assert_eq!(
            route_input("/kill chrome", &engines),
            Route::Kill {
                query: "chrome".to_string()
            }
        );
        assert_eq!(
            route_input("/m", &engines),
            Route::Media {
                query: String::new()
            }
        );
        assert_eq!(
            detect_url("github.com/rust-lang"),
            Some("https://github.com/rust-lang".to_string())
        );

        if let Route::WebSearch { engine, query } = route_input("/yt lofi beats", &engines) {
            assert_eq!(engine.name, "YouTube");
            assert_eq!(query, "lofi beats");
            assert_eq!(
                engine.build_url(&query),
                "https://www.youtube.com/results?search_query=lofi%20beats"
            );
        } else {
            panic!("Expected WebSearch route for /yt");
        }
    }
}
