//! Smart image paste operations: thumbnail chip, `/qr`, `/ocr` (`ocrs`), and `/save`.
//!
//! All heavy image processing (downscaling, QR decoding, OCR inference) runs on
//! a background thread so the UI thread never blocks and idle CPU stays at 0.

use std::ffi::c_void;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{SystemTime, UNIX_EPOCH};

use image::imageops::FilterType;
use image::{DynamicImage, GenericImageView};
use ocrs::{ImageSource, OcrEngine, OcrEngineParams};
use rten::Model;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

use crate::core::{Action, IconRef, ResultItem};
use crate::logger;
use crate::win32::WM_APP_IMAGE_OP_READY;
use crate::win32::wifi::{WifiCredentials, parse_wifi_qr};

const DET_MODEL_URL: &str = "https://ocrs-models.s3-accelerate.amazonaws.com/text-detection.onnx";
const REC_MODEL_URL: &str = "https://ocrs-models.s3-accelerate.amazonaws.com/text-recognition.onnx";

/// An image currently held in the launcher search bar after `Ctrl+V`.
#[derive(Clone)]
pub struct AttachedImage {
    pub image: Arc<DynamicImage>,
    pub width: u32,
    pub height: u32,
    pub thumb_w: u32,
    pub thumb_h: u32,
    /// 32-bit premultiplied BGRA thumbnail for crisp Direct2D chip rendering.
    pub thumb_bgra: Vec<u8>,
}

impl AttachedImage {
    pub fn from_dynamic(img: DynamicImage) -> Self {
        let (width, height) = img.dimensions();
        let thumb = img.thumbnail(48, 48).to_rgba8();
        let (thumb_w, thumb_h) = thumb.dimensions();

        // Convert RGBA -> premultiplied BGRA for Direct2D.
        let mut thumb_bgra = Vec::with_capacity((thumb_w * thumb_h * 4) as usize);
        for px in thumb.pixels() {
            let a = u16::from(px[3]);
            let r = ((u16::from(px[0]) * a) / 255) as u8;
            let g = ((u16::from(px[1]) * a) / 255) as u8;
            let b = ((u16::from(px[2]) * a) / 255) as u8;
            thumb_bgra.extend_from_slice(&[b, g, r, px[3]]);
        }

        Self {
            image: Arc::new(img),
            width,
            height,
            thumb_w,
            thumb_h,
            thumb_bgra,
        }
    }

    pub fn chip_label(&self) -> String {
        format!("{}×{}", self.width, self.height)
    }
}

/// Result delivered from the background image worker back to the UI thread.
#[derive(Clone, Debug)]
pub enum ImageOpResult {
    Panel {
        title: String,
        body: String,
        copy_to_clipboard: Option<String>,
    },
    QrResults {
        items: Vec<ResultItem>,
        status: String,
    },
    Status(String),
}

pub type SharedImageOpResult = Arc<Mutex<Option<ImageOpResult>>>;

/// Spawns `/qr` decoding on a background thread.
pub fn run_qr_async(
    hwnd_raw: isize,
    img: Arc<DynamicImage>,
    max_dim: u32,
    auto_copy: bool,
    shared: SharedImageOpResult,
) {
    let _ = thread::Builder::new()
        .name("four-qr-worker".to_string())
        .spawn(move || {
            let scaled = downscale_if_needed(&img, max_dim);
            let luma = scaled.to_luma8();
            let mut prepared = rqrr::PreparedImage::prepare(luma);
            let grids = prepared.detect_grids();

            let mut decoded_strings = Vec::new();
            for grid in grids {
                if let Ok((_meta, content)) = grid.decode() {
                    if !content.trim().is_empty() {
                        decoded_strings.push(content);
                    }
                }
            }

            let res = if decoded_strings.is_empty() {
                ImageOpResult::Status("No QR code found in the pasted image.".to_string())
            } else {
                build_qr_result(&decoded_strings[0], auto_copy)
            };

            deliver_result(hwnd_raw, shared, res);
        });
}

/// Spawns `/ocr` text extraction (`ocrs`, English + Indonesian) on a background thread.
pub fn run_ocr_async(
    hwnd_raw: isize,
    img: Arc<DynamicImage>,
    max_dim: u32,
    shared: SharedImageOpResult,
) {
    let _ = thread::Builder::new()
        .name("four-ocr-worker".to_string())
        .spawn(move || {
            let res = match run_ocr_blocking(&img, max_dim) {
                Ok(text) if text.trim().is_empty() => {
                    ImageOpResult::Status("OCR completed — no readable text detected.".to_string())
                }
                Ok(text) => ImageOpResult::Panel {
                    title: "OCR Extracted Text (copied to clipboard)".to_string(),
                    body: text.clone(),
                    copy_to_clipboard: Some(text),
                },
                Err(err) => ImageOpResult::Panel {
                    title: "OCR Error".to_string(),
                    body: err,
                    copy_to_clipboard: None,
                },
            };
            deliver_result(hwnd_raw, shared, res);
        });
}

/// Saves the held image as a PNG file into `save_dir` (expanding `%USERPROFILE%`).
pub fn save_image_png(
    img: &DynamicImage,
    default_dir: &str,
    custom_dir: Option<&str>,
    custom_name: Option<&str>,
) -> Result<PathBuf, String> {
    let dir = resolve_save_dir(default_dir, custom_dir);
    fs::create_dir_all(&dir).map_err(|e| format!("Failed to create folder {}: {e}", dir.display()))?;

    let filename = match custom_name.map(str::trim).filter(|s| !s.is_empty()) {
        Some(name) => {
            if name.to_ascii_lowercase().ends_with(".png") {
                name.to_string()
            } else {
                format!("{name}.png")
            }
        }
        None => {
            let secs = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0);
            format!("four_{secs}.png")
        }
    };

    let full_path = dir.join(filename);
    img.save_with_format(&full_path, image::ImageFormat::Png)
        .map_err(|e| format!("Failed to save PNG: {e}"))?;
    logger::info(&format!("Saved pasted image to {}", full_path.display()));
    Ok(full_path)
}

fn build_qr_result(content: &str, auto_copy: bool) -> ImageOpResult {
    let trimmed = content.trim();

    if let Some(wifi) = parse_wifi_qr(trimmed) {
        return build_wifi_qr_items(wifi);
    }

    if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        let items = vec![
            ResultItem {
                id: "qr:url:open".to_string(),
                provider_id: "image",
                title: format!("Open QR URL: {trimmed}"),
                subtitle: "Enter = open in default browser · Shift+Enter = copy URL".to_string(),
                icon: IconRef::Builtin("QR"),
                score: 6000,
                match_indices: Vec::new(),
                primary: Action::OpenUrl(trimmed.to_string()),
                secondary: Some(Action::CopyText(trimmed.to_string())),
                elevated: None,
            primary_hint: None,
            secondary_hint: None,
            help_text: None,
            },
            ResultItem {
                id: "qr:url:copy".to_string(),
                provider_id: "image",
                title: "Copy decoded QR URL".to_string(),
                subtitle: trimmed.to_string(),
                icon: IconRef::Builtin("COPY"),
                score: 5000,
                match_indices: Vec::new(),
                primary: Action::CopyText(trimmed.to_string()),
                secondary: None,
                elevated: None,
            primary_hint: None,
            secondary_hint: None,
            help_text: None,
            },
        ];
        return ImageOpResult::QrResults {
            items,
            status: "QR decoded (URL).".to_string(),
        };
    }

    ImageOpResult::Panel {
        title: if auto_copy {
            "QR Decoded (copied to clipboard)".to_string()
        } else {
            "QR Decoded — Press Enter to Copy".to_string()
        },
        body: trimmed.to_string(),
        copy_to_clipboard: if auto_copy {
            Some(trimmed.to_string())
        } else {
            None
        },
    }
}

fn build_wifi_qr_items(wifi: WifiCredentials) -> ImageOpResult {
    let pass_display = if wifi.password.is_empty() {
        "(Open network — no password)".to_string()
    } else {
        wifi.password.clone()
    };
    let copy_payload = if wifi.password.is_empty() {
        wifi.ssid.clone()
    } else {
        wifi.password.clone()
    };

    let items = vec![
        ResultItem {
            id: "qr:wifi:copy".to_string(),
            provider_id: "image",
            title: format!("Wi-Fi: {}  (Password: {pass_display})", wifi.ssid),
            subtitle: "Enter = copy password · Shift+Enter = connect to Wi-Fi via Windows WLAN"
                .to_string(),
            icon: IconRef::Builtin("WIFI"),
            score: 6000,
            match_indices: Vec::new(),
            primary: Action::CopyText(copy_payload),
            secondary: Some(Action::ConnectWifi {
                ssid: wifi.ssid.clone(),
                password: wifi.password.clone(),
                auth_type: wifi.auth_type.clone(),
            }),
            elevated: None,
            primary_hint: None,
            secondary_hint: None,
            help_text: None,
        },
        ResultItem {
            id: "qr:wifi:connect".to_string(),
            provider_id: "image",
            title: format!("Connect to Wi-Fi \"{}\"", wifi.ssid),
            subtitle: format!("Security: {} · Uses Windows native WLAN API", wifi.auth_type),
            icon: IconRef::Builtin("WIFI"),
            score: 5500,
            match_indices: Vec::new(),
            primary: Action::ConnectWifi {
                ssid: wifi.ssid,
                password: wifi.password,
                auth_type: wifi.auth_type,
            },
            secondary: None,
            elevated: None,
            primary_hint: None,
            secondary_hint: None,
            help_text: None,
        },
    ];

    ImageOpResult::QrResults {
        items,
        status: "QR decoded (Wi-Fi network).".to_string(),
    }
}

fn run_ocr_blocking(img: &DynamicImage, max_dim: u32) -> Result<String, String> {
    let (det_path, rec_path) = ensure_ocr_models()?;

    let det_model =
        Model::load_file(&det_path).map_err(|e| format!("Load OCR detection model failed: {e}"))?;
    let rec_model = Model::load_file(&rec_path)
        .map_err(|e| format!("Load OCR recognition model failed: {e}"))?;

    let engine = OcrEngine::new(OcrEngineParams {
        detection_model: Some(det_model),
        recognition_model: Some(rec_model),
        ..Default::default()
    })
    .map_err(|e| format!("Init OcrEngine failed: {e}"))?;

    let scaled = downscale_if_needed(img, max_dim);
    let rgb = scaled.to_rgb8();
    let img_source = ImageSource::from_bytes(rgb.as_raw(), rgb.dimensions())
        .map_err(|e| format!("OCR image prep failed: {e}"))?;
    let ocr_input = engine
        .prepare_input(img_source)
        .map_err(|e| format!("OCR prepare_input failed: {e}"))?;

    engine
        .get_text(&ocr_input)
        .map_err(|e| format!("OCR recognition failed: {e}"))
}

fn ensure_ocr_models() -> Result<(PathBuf, PathBuf), String> {
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    let dir = base.join("FOUR").join("models");
    fs::create_dir_all(&dir).map_err(|e| format!("Failed to create models dir: {e}"))?;

    let det = dir.join("text-detection.onnx");
    let rec = dir.join("text-recognition.onnx");

    if !det.exists() {
        logger::info("Downloading ocrs text-detection.onnx (one-time)...");
        download_file(DET_MODEL_URL, &det)?;
    }
    if !rec.exists() {
        logger::info("Downloading ocrs text-recognition.onnx (one-time)...");
        download_file(REC_MODEL_URL, &rec)?;
    }

    Ok((det, rec))
}

fn download_file(url: &str, dest: &Path) -> Result<(), String> {
    let mut response = ureq::get(url)
        .header("User-Agent", concat!("FOUR-Launcher/", env!("CARGO_PKG_VERSION")))
        .call()
        .map_err(|e| {
            let msg = format!("Failed to download OCR model from {url}: {e}");
            logger::error(&msg);
            msg
        })?;

    let mut bytes = Vec::new();
    response
        .body_mut()
        .with_config()
        .limit(50 * 1024 * 1024)
        .reader()
        .read_to_end(&mut bytes)
        .map_err(|e| {
            let msg = format!("Failed reading OCR model download: {e}");
            logger::error(&msg);
            msg
        })?;

    let tmp = dest.with_extension("onnx.tmp");
    fs::write(&tmp, &bytes).map_err(|e| format!("Failed writing model file: {e}"))?;
    fs::rename(&tmp, dest).map_err(|e| format!("Failed finalizing model file: {e}"))?;
    logger::info(&format!(
        "Downloaded {} ({} bytes)",
        dest.display(),
        bytes.len()
    ));
    Ok(())
}

fn downscale_if_needed(img: &DynamicImage, max_dim: u32) -> DynamicImage {
    let (w, h) = img.dimensions();
    let cap = max_dim.max(512);
    if w <= cap && h <= cap {
        img.clone()
    } else {
        img.resize(cap, cap, FilterType::Triangle)
    }
}

fn resolve_save_dir(default_dir: &str, custom_dir: Option<&str>) -> PathBuf {
    let userprofile = std::env::var("USERPROFILE").unwrap_or_else(|_| ".".to_string());
    if let Some(custom) = custom_dir {
        let lower = custom.to_ascii_lowercase();
        if lower == "desktop" {
            return PathBuf::from(&userprofile).join("Desktop");
        }
        if lower == "downloads" {
            return PathBuf::from(&userprofile).join("Downloads");
        }
        if lower == "pictures" {
            return PathBuf::from(&userprofile).join("Pictures");
        }
        return PathBuf::from(custom.replace("%USERPROFILE%", &userprofile));
    }
    PathBuf::from(default_dir.replace("%USERPROFILE%", &userprofile))
}

fn deliver_result(hwnd_raw: isize, shared: SharedImageOpResult, res: ImageOpResult) {
    if let Ok(mut guard) = shared.lock() {
        *guard = Some(res);
    }
    // SAFETY: Posting custom WM_APP message to our main window is thread-safe.
    unsafe {
        let _ = PostMessageW(
            Some(HWND(hwnd_raw as *mut c_void)),
            WM_APP_IMAGE_OP_READY,
            WPARAM(0),
            LPARAM(0),
        );
    }
}
