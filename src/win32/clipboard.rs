//! Native Win32 clipboard helpers for UTF-16 text, bitmaps/PNGs, and copied image files (`CF_HDROP`).

use std::io::Cursor;
use std::path::Path;
use std::ptr::copy_nonoverlapping;

use image::{DynamicImage, ImageFormat};
use windows::Win32::Foundation::{HANDLE, HGLOBAL, HWND};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard, RegisterClipboardFormatW,
    SetClipboardData,
};
use windows::Win32::System::Memory::{
    GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, SendInput, VIRTUAL_KEY,
    VK_CONTROL,
};
use windows::Win32::UI::Shell::{DragQueryFileW, HDROP};
use windows::core::PCWSTR;

use super::to_wide_null;

const CF_DIB: u32 = 8;
const CF_UNICODETEXT: u32 = 13;
const CF_HDROP: u32 = 15;

/// Reads plain Unicode text from the Windows clipboard, if present.
pub fn get_text(hwnd: HWND) -> Option<String> {
    // SAFETY: Standard Win32 clipboard open -> lock -> copy -> unlock -> close sequence.
    unsafe {
        if OpenClipboard(Some(hwnd)).is_err() {
            return None;
        }

        let result = (|| {
            let handle = GetClipboardData(CF_UNICODETEXT).ok()?;
            let hglobal = HGLOBAL(handle.0);
            let ptr = GlobalLock(hglobal) as *const u16;
            if ptr.is_null() {
                return None;
            }

            let mut len = 0usize;
            while *ptr.add(len) != 0 {
                len += 1;
            }
            let slice = std::slice::from_raw_parts(ptr, len);
            let text = String::from_utf16_lossy(slice);
            let _ = GlobalUnlock(hglobal);
            Some(text)
        })();

        let _ = CloseClipboard();
        result
    }
}

/// Writes plain Unicode text to the Windows clipboard.
pub fn set_text(hwnd: HWND, text: &str) -> bool {
    let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    let byte_len = wide.len() * std::mem::size_of::<u16>();

    // SAFETY: Standard Win32 clipboard allocation and ownership transfer to the OS.
    unsafe {
        if OpenClipboard(Some(hwnd)).is_err() {
            return false;
        }

        let ok = (|| {
            if EmptyClipboard().is_err() {
                return false;
            }
            let Ok(hglobal) = GlobalAlloc(GMEM_MOVEABLE, byte_len) else {
                return false;
            };
            let ptr = GlobalLock(hglobal) as *mut u16;
            if ptr.is_null() {
                return false;
            }
            copy_nonoverlapping(wide.as_ptr(), ptr, wide.len());
            let _ = GlobalUnlock(hglobal);

            SetClipboardData(CF_UNICODETEXT, Some(HANDLE(hglobal.0))).is_ok()
        })();

        let _ = CloseClipboard();
        ok
    }
}

/// Spawns a one-shot background thread that waits briefly for Windows focus to return to the
/// previously active window after FOUR hides, then synthesizes `Ctrl+V` via `SendInput`.
pub fn paste_ctrl_v_delayed() {
    let _ = std::thread::Builder::new()
        .name("four-autopaste".to_string())
        .spawn(|| {
            std::thread::sleep(std::time::Duration::from_millis(55));
            let key = |vk: VIRTUAL_KEY, key_up: bool| INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: vk,
                        wScan: 0,
                        dwFlags: if key_up {
                            KEYEVENTF_KEYUP
                        } else {
                            Default::default()
                        },
                        time: 0,
                        dwExtraInfo: 0,
                    },
                },
            };
            let inputs = [
                key(VK_CONTROL, false),
                key(VIRTUAL_KEY(0x56), false), // 'V'
                key(VIRTUAL_KEY(0x56), true),
                key(VK_CONTROL, true),
            ];
            // SAFETY: Standard Win32 SendInput for 4 keyboard events.
            unsafe {
                let _ = SendInput(&inputs, std::mem::size_of::<INPUT>() as i32);
            }
        });
}

/// Reads an image from the clipboard: tries `"PNG"`, then `CF_DIB` (screenshots),
/// then `CF_HDROP` (copied image file from Explorer).
pub fn get_image(hwnd: HWND) -> Option<DynamicImage> {
    // SAFETY: Standard Win32 clipboard read sequence.
    unsafe {
        if OpenClipboard(Some(hwnd)).is_err() {
            return None;
        }

        let png_fmt = register_png_format();
        let img = (|| {
            // 1. Try native PNG clipboard format first.
            if png_fmt != 0 {
                if let Some(bytes) = read_clipboard_bytes(png_fmt) {
                    if let Ok(decoded) = image::load_from_memory_with_format(&bytes, ImageFormat::Png)
                    {
                        return Some(decoded);
                    }
                }
            }

            // 2. Try CF_DIB (Windows Snipping Tool / PrintScreen / browser Copy Image).
            if let Some(dib_bytes) = read_clipboard_bytes(CF_DIB) {
                if let Some(bmp_bytes) = wrap_dib_as_bmp(&dib_bytes) {
                    if let Ok(decoded) =
                        image::load_from_memory_with_format(&bmp_bytes, ImageFormat::Bmp)
                    {
                        return Some(decoded);
                    }
                }
            }

            // 3. Try CF_HDROP (user copied an image file in Windows Explorer).
            if let Some(path) = read_first_dropped_image_file() {
                if let Ok(decoded) = image::open(&path) {
                    return Some(decoded);
                }
            }

            None
        })();

        let _ = CloseClipboard();
        img
    }
}

/// Writes an image to the Windows clipboard in both `"PNG"` and `CF_DIB` formats
/// so pasting into browsers (Google Lens), Discord, Paint, and Office works everywhere.
pub fn set_image(hwnd: HWND, img: &DynamicImage) -> bool {
    let mut png_bytes = Vec::new();
    let png_ok = img
        .write_to(&mut Cursor::new(&mut png_bytes), ImageFormat::Png)
        .is_ok();

    let mut bmp_bytes = Vec::new();
    let bmp_ok = img
        .to_rgb8()
        .write_to(&mut Cursor::new(&mut bmp_bytes), ImageFormat::Bmp)
        .is_ok();

    if !png_ok && !bmp_ok {
        return false;
    }

    // SAFETY: Standard Win32 clipboard multi-format write sequence.
    unsafe {
        if OpenClipboard(Some(hwnd)).is_err() {
            return false;
        }

        let ok = (|| {
            if EmptyClipboard().is_err() {
                return false;
            }
            let mut wrote_any = false;

            if png_ok {
                let png_fmt = register_png_format();
                if png_fmt != 0 && write_clipboard_bytes(png_fmt, &png_bytes) {
                    wrote_any = true;
                }
            }

            // CF_DIB is a standard BMP file without the 14-byte BITMAPFILEHEADER.
            if bmp_ok && bmp_bytes.len() > 14 && write_clipboard_bytes(CF_DIB, &bmp_bytes[14..]) {
                wrote_any = true;
            }

            wrote_any
        })();

        let _ = CloseClipboard();
        ok
    }
}

unsafe fn register_png_format() -> u32 {
    let name = to_wide_null("PNG");
    unsafe { RegisterClipboardFormatW(PCWSTR(name.as_ptr())) }
}

unsafe fn read_clipboard_bytes(format: u32) -> Option<Vec<u8>> {
    unsafe {
        let handle = GetClipboardData(format).ok()?;
        let hglobal = HGLOBAL(handle.0);
        let size = GlobalSize(hglobal);
        if size == 0 {
            return None;
        }
        let ptr = GlobalLock(hglobal) as *const u8;
        if ptr.is_null() {
            return None;
        }
        let bytes = std::slice::from_raw_parts(ptr, size).to_vec();
        let _ = GlobalUnlock(hglobal);
        Some(bytes)
    }
}

unsafe fn write_clipboard_bytes(format: u32, bytes: &[u8]) -> bool {
    unsafe {
        let Ok(hglobal) = GlobalAlloc(GMEM_MOVEABLE, bytes.len()) else {
            return false;
        };
        let ptr = GlobalLock(hglobal) as *mut u8;
        if ptr.is_null() {
            return false;
        }
        copy_nonoverlapping(bytes.as_ptr(), ptr, bytes.len());
        let _ = GlobalUnlock(hglobal);
        SetClipboardData(format, Some(HANDLE(hglobal.0))).is_ok()
    }
}

/// Wraps a Windows `CF_DIB` buffer in a 14-byte `BITMAPFILEHEADER` so `image` can decode it.
fn wrap_dib_as_bmp(dib: &[u8]) -> Option<Vec<u8>> {
    if dib.len() < 40 {
        return None;
    }
    let header_size = u32::from_le_bytes([dib[0], dib[1], dib[2], dib[3]]);
    let bit_count = u16::from_le_bytes([dib[14], dib[15]]);
    let compression = u32::from_le_bytes([dib[16], dib[17], dib[18], dib[19]]);
    let clr_used = u32::from_le_bytes([dib[32], dib[33], dib[34], dib[35]]);

    let color_table_bytes = if clr_used > 0 {
        clr_used * 4
    } else if bit_count <= 8 {
        (1u32 << bit_count) * 4
    } else if compression == 3 && header_size == 40 {
        // BI_BITFIELDS with BITMAPINFOHEADER appends 3 DWORD color masks.
        12
    } else {
        0
    };

    let pixel_offset = 14u32.checked_add(header_size)?.checked_add(color_table_bytes)?;
    let total_size = 14u32.checked_add(dib.len() as u32)?;

    let mut bmp = Vec::with_capacity(total_size as usize);
    bmp.extend_from_slice(b"BM");
    bmp.extend_from_slice(&total_size.to_le_bytes());
    bmp.extend_from_slice(&0u32.to_le_bytes());
    bmp.extend_from_slice(&pixel_offset.to_le_bytes());
    bmp.extend_from_slice(dib);
    Some(bmp)
}

unsafe fn read_first_dropped_image_file() -> Option<String> {
    unsafe {
        let handle = GetClipboardData(CF_HDROP).ok()?;
        let hdrop = HDROP(handle.0);
        let count = DragQueryFileW(hdrop, 0xFFFF_FFFF, None);
        if count == 0 {
            return None;
        }
        let len = DragQueryFileW(hdrop, 0, None) as usize;
        if len == 0 {
            return None;
        }
        let mut buf = vec![0u16; len + 1];
        DragQueryFileW(hdrop, 0, Some(&mut buf));
        let path = String::from_utf16_lossy(&buf[..len]);
        let ext = Path::new(&path)
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_lowercase())?;
        if matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "bmp" | "webp") {
            Some(path)
        } else {
            None
        }
    }
}
