//! Windows 11 application scanner (Start Menu `.lnk` + UWP `FOLDERID_AppsFolder`)
//! and lazy on-demand BGRA icon extractor (`IShellItemImageFactory`).
//!
//! Works completely unpackaged — no MSIX or package identity required.

use std::collections::HashMap;
use std::ffi::c_void;
use std::mem::size_of;
use std::path::{Path, PathBuf};

use windows::Win32::Foundation::SIZE;
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAP, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, DIB_RGB_COLORS, DeleteDC,
    DeleteObject, GetDIBits, GetObjectW, HBITMAP,
};
use windows::Win32::System::Com::{
    COINIT_APARTMENTTHREADED, CoInitializeEx, CoTaskMemFree, CoUninitialize,
};
use windows::Win32::UI::Shell::{
    BHID_EnumItems, FOLDERID_AppsFolder, IEnumShellItems, IShellItem, IShellItemImageFactory,
    KF_FLAG_DEFAULT, SHCreateItemFromParsingName, SHCreateItemInKnownFolder, SHGetKnownFolderItem,
    SIGDN_DESKTOPABSOLUTEPARSING, SIGDN_NORMALDISPLAY, SIIGBF_BIGGERSIZEOK, SIIGBF_RESIZETOFIT,
};
use windows::core::{Interface, PCWSTR, PWSTR};

use crate::core::ranker::AppEntry;
use crate::logger;

use super::to_wide_null;

/// Raw 32-bit premultiplied BGRA icon pixels ready for Direct2D `CreateBitmap`.
pub struct IconBitmapData {
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
}

/// Returns the two standard Windows Start Menu `Programs` folders (per-user + all-users).
pub fn start_menu_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(appdata) = std::env::var_os("APPDATA") {
        let p = PathBuf::from(appdata).join(r"Microsoft\Windows\Start Menu\Programs");
        if p.exists() {
            dirs.push(p);
        }
    }
    if let Some(progdata) = std::env::var_os("PROGRAMDATA") {
        let p = PathBuf::from(progdata).join(r"Microsoft\Windows\Start Menu\Programs");
        if p.exists() {
            dirs.push(p);
        }
    }
    dirs
}

/// Scans both Start Menu `.lnk` shortcuts and `FOLDERID_AppsFolder` (UWP/Store + Win32),
/// deduplicating by lowercase display name. Safe to call on a background worker thread.
pub fn scan_installed_apps() -> Vec<AppEntry> {
    // 1. Collect Start Menu `.lnk` shortcuts first so we have real filesystem paths
    //    for Shift+Enter ("Open containing folder") and Ctrl+Shift+Enter ("Run as Admin").
    let mut by_name: HashMap<String, AppEntry> = HashMap::new();

    for root in start_menu_dirs() {
        walk_shortcuts(&root, &mut by_name);
    }

    // 2. Enumerate Windows' virtual `FOLDERID_AppsFolder` (`shell:AppsFolder`), which lists
    //    both Microsoft Store / UWP apps (Calculator, Settings, Terminal, etc.) and Win32 apps.
    // SAFETY: Initialize STA COM on this thread (balanced by CoUninitialize below).
    unsafe {
        let hr = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let should_uninit = hr.is_ok();

        if let Err(err) = enumerate_apps_folder(&mut by_name) {
            logger::error(&format!("FOLDERID_AppsFolder scan warning: {err}"));
        }

        if should_uninit {
            CoUninitialize();
        }
    }

    let mut list: Vec<AppEntry> = by_name.into_values().collect();
    list.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    list
}

fn walk_shortcuts(dir: &Path, out: &mut HashMap<String, AppEntry>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            walk_shortcuts(&path, out);
            continue;
        }
        let is_lnk = path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.eq_ignore_ascii_case("lnk"))
            .unwrap_or(false);
        if !is_lnk {
            continue;
        }
        let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        let name = stem.trim();
        if name.is_empty() || is_noise_shortcut(name) {
            continue;
        }

        let key = name.to_ascii_lowercase();
        let path_str = path.to_string_lossy().to_string();
        out.entry(key.clone()).or_insert_with(|| AppEntry {
            id: format!("app:{key}"),
            name: name.to_string(),
            launch_target: path_str.clone(),
            file_path: Some(path_str),
            apps_folder_id: None,
            is_uwp: false,
        });
    }
}

/// Filters out obvious uninstallers and readme shortcuts from Start Menu clutter.
fn is_noise_shortcut(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.starts_with("uninstall ")
        || lower.ends_with(" uninstall")
        || lower == "uninstall"
        || lower == "readme"
        || lower.starts_with("readme ")
}

unsafe fn enumerate_apps_folder(out: &mut HashMap<String, AppEntry>) -> Result<(), String> {
    unsafe {
        let folder: IShellItem =
            SHGetKnownFolderItem(&FOLDERID_AppsFolder, KF_FLAG_DEFAULT, None)
                .map_err(|e| format!("SHGetKnownFolderItem(AppsFolder): {e}"))?;

        let enum_items: IEnumShellItems = folder
            .BindToHandler(None, &BHID_EnumItems)
            .map_err(|e| format!("BindToHandler(BHID_EnumItems): {e}"))?;

        loop {
            let mut batch: [Option<IShellItem>; 1] = [None];
            let mut fetched: u32 = 0;
            let hr = enum_items.Next(&mut batch, Some(&mut fetched));
            if hr.is_err() || fetched == 0 {
                break;
            }
            let Some(item) = batch[0].take() else {
                break;
            };

            let Some(display_name) = shell_item_name(&item, SIGDN_NORMALDISPLAY) else {
                continue;
            };
            let Some(parsing_id) = shell_item_name(&item, SIGDN_DESKTOPABSOLUTEPARSING) else {
                continue;
            };

            let name = display_name.trim();
            if name.is_empty() || is_noise_shortcut(name) {
                continue;
            }

            let key = name.to_ascii_lowercase();
            if let Some(existing) = out.get_mut(&key) {
                // Keep the `.lnk` file_path for folder-open/admin, but record the AppsFolder ID for crisp icon extraction.
                existing.apps_folder_id = Some(parsing_id);
            } else {
                let is_uwp = parsing_id.contains('!');
                out.insert(
                    key.clone(),
                    AppEntry {
                        id: format!("app:{key}"),
                        name: name.to_string(),
                        launch_target: format!("shell:AppsFolder\\{parsing_id}"),
                        file_path: None,
                        apps_folder_id: Some(parsing_id),
                        is_uwp,
                    },
                );
            }
        }
    }
    Ok(())
}

unsafe fn shell_item_name(
    item: &IShellItem,
    sigdn: windows::Win32::UI::Shell::SIGDN,
) -> Option<String> {
    unsafe {
        let pwstr: PWSTR = item.GetDisplayName(sigdn).ok()?;
        let text = pwstr.to_string().ok();
        CoTaskMemFree(Some(pwstr.0.cast::<c_void>()));
        text
    }
}

/// Lazily extracts a crisp 64×64 premultiplied BGRA icon for an app (UWP or Win32 `.lnk`/`.exe`).
pub fn extract_app_icon(
    apps_folder_id: Option<&str>,
    file_path: Option<&str>,
    size_px: i32,
) -> Option<IconBitmapData> {
    // SAFETY: Shell item creation, IShellItemImageFactory::GetImage, and GDI GetDIBits cleanup.
    unsafe {
        let item: IShellItem = if let Some(aumid) = apps_folder_id {
            let wide = to_wide_null(aumid);
            SHCreateItemInKnownFolder(&FOLDERID_AppsFolder, KF_FLAG_DEFAULT, PCWSTR(wide.as_ptr()))
                .ok()
        } else {
            None
        }
        .or_else(|| {
            let path = file_path?;
            let wide = to_wide_null(path);
            SHCreateItemFromParsingName(PCWSTR(wide.as_ptr()), None).ok()
        })?;

        let factory: IShellItemImageFactory = item.cast().ok()?;
        let hbitmap: HBITMAP = factory
            .GetImage(
                SIZE {
                    cx: size_px,
                    cy: size_px,
                },
                SIIGBF_BIGGERSIZEOK | SIIGBF_RESIZETOFIT,
            )
            .ok()?;

        let pixels = hbitmap_to_bgra(hbitmap);
        let _ = DeleteObject(hbitmap.into());
        pixels
    }
}

unsafe fn hbitmap_to_bgra(hbitmap: HBITMAP) -> Option<IconBitmapData> {
    unsafe {
        let mut bm = BITMAP::default();
        if GetObjectW(
            hbitmap.into(),
            size_of::<BITMAP>() as i32,
            Some((&mut bm as *mut BITMAP).cast::<c_void>()),
        ) == 0
        {
            return None;
        }

        let width = bm.bmWidth.max(0) as u32;
        let height = bm.bmHeight.max(0) as u32;
        if width == 0 || height == 0 {
            return None;
        }

        let mut bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width as i32,
                biHeight: -(height as i32), // Top-down DIB
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };

        let mut bgra = vec![0u8; (width * height * 4) as usize];
        let hdc = CreateCompatibleDC(None);
        if hdc.is_invalid() {
            return None;
        }

        let lines = GetDIBits(
            hdc,
            hbitmap,
            0,
            height,
            Some(bgra.as_mut_ptr().cast::<c_void>()),
            &mut bmi,
            DIB_RGB_COLORS,
        );
        let _ = DeleteDC(hdc);

        if lines == 0 {
            return None;
        }

        // Legacy 24-bit icons sometimes come back with all alpha bytes == 0; make them opaque.
        let any_alpha = bgra.chunks_exact(4).any(|px| px[3] != 0);
        if !any_alpha {
            for px in bgra.chunks_exact_mut(4) {
                px[3] = 255;
            }
        }

        Some(IconBitmapData {
            width,
            height,
            bgra,
        })
    }
}
