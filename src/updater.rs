//! On-demand in-app self-updater (`/update` and `/update --check`).
//!
//! Strictly manual — NEVER contacts the internet in the background.
//! Verifies SHA-256 checksums against `SHA256SUMS.txt` before swapping `four.exe`.

use std::ffi::c_void;
use std::fs;
use std::io::Read;
use std::path::Path;
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::thread;

use serde::Deserialize;
use sha2::{Digest, Sha256};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

use crate::logger;
use crate::win32::WM_APP_UPDATE_READY;

#[derive(Clone, Debug)]
pub enum UpdateOutcome {
    Panel { title: String, body: String },
    RestartingForUpdate,
}

pub type SharedUpdateOutcome = Arc<Mutex<Option<UpdateOutcome>>>;

#[derive(Deserialize)]
struct GithubRelease {
    tag_name: String,
    html_url: String,
    #[serde(default)]
    body: String,
    #[serde(default)]
    assets: Vec<GithubAsset>,
}

#[derive(Deserialize)]
struct GithubAsset {
    name: String,
    browser_download_url: String,
}

/// Deletes `four.exe.old` left behind after an in-place self-update restart.
pub fn cleanup_old_exe() {
    if let Ok(exe) = std::env::current_exe() {
        let old = exe.with_extension("exe.old");
        if old.exists() {
            match fs::remove_file(&old) {
                Ok(()) => logger::info(&format!("Cleaned up previous binary {}", old.display())),
                Err(err) => logger::error(&format!("Could not remove {}: {err}", old.display())),
            }
        }
    }
}

/// Runs `/update` (or `/update --check`) on a background thread and posts `WM_APP_UPDATE_READY`.
pub fn run_update_async(
    hwnd_raw: isize,
    repo: String,
    check_only: bool,
    shared: SharedUpdateOutcome,
) {
    let _ = thread::Builder::new()
        .name("four-updater".to_string())
        .spawn(move || {
            let outcome = run_update_blocking(&repo, check_only);
            if let Ok(mut g) = shared.lock() {
                *g = Some(outcome);
            }
            // SAFETY: Thread-safe custom message to main window.
            unsafe {
                let _ = PostMessageW(
                    Some(HWND(hwnd_raw as *mut c_void)),
                    WM_APP_UPDATE_READY,
                    WPARAM(0),
                    LPARAM(0),
                );
            }
        });
}

fn run_update_blocking(repo: &str, check_only: bool) -> UpdateOutcome {
    let repo = repo.trim();
    if repo.is_empty() || repo.eq_ignore_ascii_case("OWNER/four") {
        return UpdateOutcome::Panel {
            title: "FOUR Updater — Repository Not Configured".to_string(),
            body: "Set `update_repo = \"your-github-username/four\"` under `[general]` in config.toml\n\
                   (run `/config`) once you publish FOUR on GitHub.\n\n\
                   Current version: v".to_string()
                + env!("CARGO_PKG_VERSION"),
        };
    }

    let current = env!("CARGO_PKG_VERSION");
    let api_url = format!("https://api.github.com/repos/{repo}/releases/latest");
    logger::info(&format!("Checking for FOUR updates at {api_url}..."));

    let mut resp = match ureq::get(&api_url)
        .header("User-Agent", concat!("FOUR-Launcher/", env!("CARGO_PKG_VERSION")))
        .header("Accept", "application/vnd.github+json")
        .call()
    {
        Ok(r) => r,
        Err(err) => {
            return UpdateOutcome::Panel {
                title: "Update Check Failed".to_string(),
                body: format!(
                    "Could not reach GitHub Releases ({api_url}):\n{err}\n\n\
                     Tip: Check your internet connection or GitHub API rate limit."
                ),
            };
        }
    };

    let json_text = match resp.body_mut().read_to_string() {
        Ok(s) => s,
        Err(err) => {
            return UpdateOutcome::Panel {
                title: "Update Check Failed".to_string(),
                body: format!("Failed to read GitHub API response: {err}"),
            };
        }
    };

    let release: GithubRelease = match serde_json::from_str(&json_text) {
        Ok(r) => r,
        Err(err) => {
            return UpdateOutcome::Panel {
                title: "Update Check Failed".to_string(),
                body: format!("Failed to parse GitHub release metadata: {err}"),
            };
        }
    };

    if !is_newer_version(current, &release.tag_name) {
        return UpdateOutcome::Panel {
            title: format!("FOUR v{current} is Up to Date"),
            body: format!(
                "Latest GitHub release: {}\nRelease page: {}",
                release.tag_name, release.html_url
            ),
        };
    }

    if check_only {
        let notes = release
            .body
            .lines()
            .take(6)
            .collect::<Vec<_>>()
            .join("\n");
        return UpdateOutcome::Panel {
            title: format!("Update Available: {} (current: v{current})", release.tag_name),
            body: format!(
                "Run `/update` to download, verify SHA-256, and install automatically.\n\n{notes}"
            ),
        };
    }

    // Install mode: locate binary + SHA256SUMS.txt assets.
    let Some(exe_asset) = release.assets.iter().find(|a| {
        let n = a.name.to_ascii_lowercase();
        n == "four-windows-x64.exe" || n == "four.exe"
    }) else {
        return UpdateOutcome::Panel {
            title: "Update Asset Missing".to_string(),
            body: format!(
                "Release {} does not contain `four-windows-x64.exe`.\nDownload manually: {}",
                release.tag_name, release.html_url
            ),
        };
    };

    let Some(sums_asset) = release
        .assets
        .iter()
        .find(|a| a.name.eq_ignore_ascii_case("SHA256SUMS.txt"))
    else {
        return UpdateOutcome::Panel {
            title: "Update Refused — Missing SHA256SUMS.txt".to_string(),
            body: format!(
                "For security, FOUR requires `SHA256SUMS.txt` on release {}.\nRelease page: {}",
                release.tag_name, release.html_url
            ),
        };
    };

    let sums_text = match download_to_string(&sums_asset.browser_download_url) {
        Ok(s) => s,
        Err(err) => {
            return UpdateOutcome::Panel {
                title: "Update Download Failed".to_string(),
                body: err,
            };
        }
    };

    let Some(expected_hash) = parse_sha256_for_file(&sums_text, &exe_asset.name) else {
        return UpdateOutcome::Panel {
            title: "Update Refused — Checksum Entry Missing".to_string(),
            body: format!(
                "Could not find SHA-256 hash for `{}` inside SHA256SUMS.txt.",
                exe_asset.name
            ),
        };
    };

    let binary_bytes = match download_to_bytes(&exe_asset.browser_download_url) {
        Ok(b) => b,
        Err(err) => {
            return UpdateOutcome::Panel {
                title: "Update Download Failed".to_string(),
                body: err,
            };
        }
    };

    let actual_hash = sha256_hex(&binary_bytes);
    if !actual_hash.eq_ignore_ascii_case(&expected_hash) {
        return UpdateOutcome::Panel {
            title: "Update Aborted — SHA-256 Mismatch!".to_string(),
            body: format!(
                "Security check failed! Expected:\n  {expected_hash}\nGot:\n  {actual_hash}\n\n\
                 No files were modified."
            ),
        };
    }

    match swap_and_restart(&binary_bytes) {
        Ok(()) => UpdateOutcome::RestartingForUpdate,
        Err(err) => UpdateOutcome::Panel {
            title: "Update Swap Failed".to_string(),
            body: err,
        },
    }
}

fn swap_and_restart(new_bytes: &[u8]) -> Result<(), String> {
    let current = std::env::current_exe().map_err(|e| format!("current_exe failed: {e}"))?;
    let new_path = current.with_extension("exe.new");
    let old_path = current.with_extension("exe.old");

    fs::write(&new_path, new_bytes).map_err(|e| format!("Failed writing {}: {e}", new_path.display()))?;
    let _ = fs::remove_file(&old_path);

    // Windows allows renaming a running executable even while it's locked!
    fs::rename(&current, &old_path)
        .map_err(|e| format!("Failed renaming running exe to .old: {e}"))?;

    if let Err(err) = fs::rename(&new_path, &current) {
        // Roll back if swap failed.
        let _ = fs::rename(&old_path, &current);
        return Err(format!("Failed moving new binary into place: {err}"));
    }

    logger::info("Binary swapped cleanly; spawning updated FOUR instance.");
    spawn_replacement(&current)?;
    Ok(())
}

fn spawn_replacement(exe: &Path) -> Result<(), String> {
    Command::new(exe)
        .arg("--cleanup-old")
        .spawn()
        .map_err(|e| format!("Failed to launch updated FOUR: {e}"))?;
    Ok(())
}

fn download_to_string(url: &str) -> Result<String, String> {
    let bytes = download_to_bytes(url)?;
    String::from_utf8(bytes).map_err(|e| format!("Invalid UTF-8 from {url}: {e}"))
}

fn download_to_bytes(url: &str) -> Result<Vec<u8>, String> {
    let mut resp = ureq::get(url)
        .header("User-Agent", concat!("FOUR-Launcher/", env!("CARGO_PKG_VERSION")))
        .call()
        .map_err(|e| format!("GET {url} failed: {e}"))?;

    let mut bytes = Vec::new();
    resp.body_mut()
        .with_config()
        .limit(50 * 1024 * 1024)
        .reader()
        .read_to_end(&mut bytes)
        .map_err(|e| format!("Reading body from {url} failed: {e}"))?;
    Ok(bytes)
}

/// Compares simple `MAJOR.MINOR.PATCH` semver strings (stripping optional leading `v`).
pub fn is_newer_version(current: &str, latest_tag: &str) -> bool {
    let parse = |s: &str| -> Option<(u32, u32, u32)> {
        let clean = s.trim().trim_start_matches('v').trim_start_matches('V');
        let main = clean.split('-').next()?;
        let mut parts = main.split('.');
        let major = parts.next()?.parse().ok()?;
        let minor = parts.next().unwrap_or("0").parse().ok()?;
        let patch = parts.next().unwrap_or("0").parse().ok()?;
        Some((major, minor, patch))
    };

    match (parse(current), parse(latest_tag)) {
        (Some(cur), Some(lat)) => lat > cur,
        _ => false,
    }
}

/// Extracts the hex SHA-256 digest for `filename` from standard `SHA256SUMS.txt` lines.
pub fn parse_sha256_for_file(sums_text: &str, filename: &str) -> Option<String> {
    for line in sums_text.lines() {
        let mut parts = line.split_whitespace();
        let hash = parts.next()?;
        let name = parts.next()?.trim_start_matches('*');
        if name.eq_ignore_ascii_case(filename) && hash.len() == 64 {
            return Some(hash.to_ascii_lowercase());
        }
    }
    None
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn semver_comparison_works() {
        assert!(is_newer_version("0.1.0", "v0.2.0"));
        assert!(is_newer_version("0.1.0", "v0.1.1"));
        assert!(!is_newer_version("0.2.0", "v0.2.0"));
        assert!(!is_newer_version("0.2.0", "v0.1.9"));
    }

    #[test]
    fn sha256_checksum_parser_and_hasher_work() {
        let hash = sha256_hex(b"four-launcher");
        assert_eq!(hash.len(), 64);
        let sums = format!("{hash}  four-windows-x64.exe\n");
        assert_eq!(
            parse_sha256_for_file(&sums, "four-windows-x64.exe").as_deref(),
            Some(hash.as_str())
        );
    }
}
