//! Hardware-accelerated Direct2D + DirectWrite + DirectComposition renderer.
//!
//! Performance highlights:
//! - Prefers the low-power integrated GPU (`DXGI_GPU_PREFERENCE_MINIMUM_POWER`)
//!   so FOUR never wakes a discrete laptop GPU (e.g. RTX 2050).
//! - Renders strictly on demand (no background render loop).
//! - Uses premultiplied alpha over Windows 11 Mica backdrop.
//! - Automatically recovers if Direct2D reports `D2DERR_RECREATE_TARGET`.

use std::collections::HashMap;

use windows::Win32::Foundation::{D2DERR_RECREATE_TARGET, HWND};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D_RECT_F, D2D_SIZE_U, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_BITMAP_OPTIONS_CANNOT_DRAW, D2D1_BITMAP_OPTIONS_NONE, D2D1_BITMAP_OPTIONS_TARGET,
    D2D1_BITMAP_PROPERTIES1, D2D1_DEVICE_CONTEXT_OPTIONS_NONE, D2D1_FACTORY_TYPE_SINGLE_THREADED,
    D2D1_INTERPOLATION_MODE_LINEAR, D2D1_ROUNDED_RECT, D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE,
    D2D1CreateFactory, ID2D1Bitmap1, ID2D1Device, ID2D1DeviceContext, ID2D1Factory1,
    ID2D1SolidColorBrush,
};
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_UNKNOWN, D3D_DRIVER_TYPE_WARP,
    D3D_FEATURE_LEVEL_10_0, D3D_FEATURE_LEVEL_10_1, D3D_FEATURE_LEVEL_11_0,
    D3D_FEATURE_LEVEL_11_1,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_SDK_VERSION, D3D11CreateDevice, ID3D11Device,
};
use windows::Win32::Graphics::DirectComposition::{
    DCompositionCreateDevice, IDCompositionDevice, IDCompositionTarget, IDCompositionVisual,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL,
    DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_HIT_TEST_METRICS,
    DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_PARAGRAPH_ALIGNMENT_NEAR,
    DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_ALIGNMENT_TRAILING,
    DWRITE_WORD_WRAPPING_NO_WRAP, DWRITE_WORD_WRAPPING_WRAP, DWriteCreateFactory, IDWriteFactory,
    IDWriteTextFormat, IDWriteTextLayout,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_ALPHA_MODE_PREMULTIPLIED, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, DXGI_GPU_PREFERENCE_MINIMUM_POWER, DXGI_PRESENT, DXGI_SCALING_STRETCH,
    DXGI_SWAP_CHAIN_DESC1, DXGI_SWAP_CHAIN_FLAG, DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
    DXGI_USAGE_RENDER_TARGET_OUTPUT, IDXGIAdapter1, IDXGIDevice, IDXGIFactory2, IDXGIFactory6,
    IDXGISurface, IDXGISwapChain1,
};
use windows::core::{Interface, PCWSTR};

use crate::app::AppState;
use crate::config::schema::{ThemeConfig, parse_hex_rgb};
use crate::core::IconRef;
use crate::logger;

use super::{autostart, shell_apps, to_wide_null};

pub const SEARCH_BAR_HEIGHT: f32 = 58.0;
pub const RESULT_ROW_HEIGHT: f32 = 52.0;
pub const FOOTER_HEIGHT: f32 = 28.0;
pub const LIST_PADDING_Y: f32 = 6.0;
pub const OUTPUT_PANEL_HEIGHT: f32 = 300.0;

/// Computes the desired logical window height for the current application state.
pub fn desired_logical_height(state: &AppState) -> f32 {
    if state.output_panel.is_some() {
        SEARCH_BAR_HEIGHT + 1.0 + OUTPUT_PANEL_HEIGHT + FOOTER_HEIGHT
    } else if state.results.is_empty() {
        SEARCH_BAR_HEIGHT + FOOTER_HEIGHT
    } else {
        SEARCH_BAR_HEIGHT
            + 1.0
            + LIST_PADDING_Y * 2.0
            + (state.results.len() as f32) * RESULT_ROW_HEIGHT
            + FOOTER_HEIGHT
    }
}

struct Palette {
    bg: D2D1_COLOR_F,
    divider: D2D1_COLOR_F,
    text_primary: D2D1_COLOR_F,
    text_secondary: D2D1_COLOR_F,
    text_placeholder: D2D1_COLOR_F,
    accent: D2D1_COLOR_F,
    selection_bg: D2D1_COLOR_F,
    row_hover_bg: D2D1_COLOR_F,
    badge_bg: D2D1_COLOR_F,
    badge_text: D2D1_COLOR_F,
}

impl Palette {
    fn from_theme(theme: &ThemeConfig) -> Self {
        let dark = match theme.mode.to_ascii_lowercase().as_str() {
            "dark" => true,
            "light" => false,
            _ => autostart::is_system_dark_mode(),
        };

        let (ar, ag, ab) = if theme.accent.eq_ignore_ascii_case("system") {
            autostart::system_accent_rgb().unwrap_or((96, 185, 255))
        } else {
            parse_hex_rgb(&theme.accent).unwrap_or((96, 185, 255))
        };

        let alpha = if theme.backdrop.eq_ignore_ascii_case("solid") {
            theme.opacity.max(0.94)
        } else {
            theme.opacity
        };

        if dark {
            Self {
                bg: rgba(24, 24, 28, alpha),
                divider: rgba(255, 255, 255, 0.08),
                text_primary: rgba(244, 244, 248, 1.0),
                text_secondary: rgba(168, 174, 188, 1.0),
                text_placeholder: rgba(128, 134, 148, 1.0),
                accent: rgba(ar, ag, ab, 1.0),
                selection_bg: rgba(ar, ag, ab, 0.30),
                row_hover_bg: rgba(255, 255, 255, 0.09),
                badge_bg: rgba(255, 255, 255, 0.08),
                badge_text: rgba(ar, ag, ab, 1.0),
            }
        } else {
            Self {
                bg: rgba(246, 247, 251, alpha),
                divider: rgba(0, 0, 0, 0.09),
                text_primary: rgba(24, 26, 32, 1.0),
                text_secondary: rgba(96, 102, 116, 1.0),
                text_placeholder: rgba(132, 138, 152, 1.0),
                accent: rgba(ar, ag, ab, 1.0),
                selection_bg: rgba(ar, ag, ab, 0.22),
                row_hover_bg: rgba(0, 0, 0, 0.06),
                badge_bg: rgba(0, 0, 0, 0.06),
                badge_text: rgba(ar, ag, ab, 1.0),
            }
        }
    }
}

fn rgba(r: u8, g: u8, b: u8, a: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: f32::from(r) / 255.0,
        g: f32::from(g) / 255.0,
        b: f32::from(b) / 255.0,
        a,
    }
}

pub struct Renderer {
    hwnd: HWND,
    _d3d_device: ID3D11Device,
    _d2d_factory: ID2D1Factory1,
    _d2d_device: ID2D1Device,
    d2d_context: ID2D1DeviceContext,
    dwrite_factory: IDWriteFactory,
    swap_chain: IDXGISwapChain1,
    dcomp_device: IDCompositionDevice,
    _dcomp_target: IDCompositionTarget,
    _dcomp_visual: IDCompositionVisual,
    target_bitmap: Option<ID2D1Bitmap1>,
    fmt_input: IDWriteTextFormat,
    fmt_title: IDWriteTextFormat,
    fmt_subtitle: IDWriteTextFormat,
    fmt_badge: IDWriteTextFormat,
    fmt_footer: IDWriteTextFormat,
    fmt_mono: IDWriteTextFormat,
    phys_width: u32,
    phys_height: u32,
    dpi: f32,
    palette: Palette,
    /// Lazy in-memory cache of Direct2D app icon bitmaps (extracted only for visible rows).
    icon_cache: HashMap<String, Option<ID2D1Bitmap1>>,
    /// Embedded FOUR brand logo bitmap displayed in the search bar.
    logo_bitmap: Option<ID2D1Bitmap1>,
}

impl Renderer {
    pub fn new(hwnd: HWND, phys_width: u32, phys_height: u32, dpi: f32) -> Result<Self, String> {
        let phys_width = phys_width.max(1);
        let phys_height = phys_height.max(1);

        // SAFETY: Direct3D11, Direct2D, DirectWrite, DXGI, and DirectComposition initialization.
        unsafe {
            let d3d_device = create_low_power_d3d11_device()?;
            let dxgi_device: IDXGIDevice = d3d_device
                .cast()
                .map_err(|e| format!("Cast IDXGIDevice failed: {e}"))?;

            let d2d_factory: ID2D1Factory1 =
                D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)
                    .map_err(|e| format!("D2D1CreateFactory failed: {e}"))?;

            let d2d_device = d2d_factory
                .CreateDevice(&dxgi_device)
                .map_err(|e| format!("ID2D1Factory1::CreateDevice failed: {e}"))?;

            let d2d_context = d2d_device
                .CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)
                .map_err(|e| format!("CreateDeviceContext failed: {e}"))?;

            // Grayscale AA is required for premultiplied transparent composition targets.
            d2d_context.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            d2d_context.SetDpi(dpi, dpi);

            let dxgi_factory: IDXGIFactory2 = CreateDXGIFactory1()
                .map_err(|e| format!("CreateDXGIFactory1 failed: {e}"))?;

            let swap_desc = DXGI_SWAP_CHAIN_DESC1 {
                Width: phys_width,
                Height: phys_height,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                BufferCount: 2,
                Scaling: DXGI_SCALING_STRETCH,
                SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
                AlphaMode: DXGI_ALPHA_MODE_PREMULTIPLIED,
                ..Default::default()
            };

            let swap_chain = dxgi_factory
                .CreateSwapChainForComposition(&d3d_device, &swap_desc, None)
                .map_err(|e| format!("CreateSwapChainForComposition failed: {e}"))?;

            let dcomp_device: IDCompositionDevice = DCompositionCreateDevice(&dxgi_device)
                .map_err(|e| format!("DCompositionCreateDevice failed: {e}"))?;
            let dcomp_target = dcomp_device
                .CreateTargetForHwnd(hwnd, true)
                .map_err(|e| format!("CreateTargetForHwnd failed: {e}"))?;
            let dcomp_visual = dcomp_device
                .CreateVisual()
                .map_err(|e| format!("CreateVisual failed: {e}"))?;
            dcomp_visual
                .SetContent(&swap_chain)
                .map_err(|e| format!("Visual::SetContent failed: {e}"))?;
            dcomp_target
                .SetRoot(&dcomp_visual)
                .map_err(|e| format!("Target::SetRoot failed: {e}"))?;
            dcomp_device
                .Commit()
                .map_err(|e| format!("DComposition::Commit failed: {e}"))?;

            let dwrite_factory: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)
                .map_err(|e| format!("DWriteCreateFactory failed: {e}"))?;

            let fmt_input = create_text_format(
                &dwrite_factory,
                "Segoe UI Variable",
                DWRITE_FONT_WEIGHT_NORMAL,
                20.0,
                DWRITE_TEXT_ALIGNMENT_LEADING,
            )?;
            let fmt_title = create_text_format(
                &dwrite_factory,
                "Segoe UI Variable",
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                14.5,
                DWRITE_TEXT_ALIGNMENT_LEADING,
            )?;
            let fmt_subtitle = create_text_format(
                &dwrite_factory,
                "Segoe UI Variable",
                DWRITE_FONT_WEIGHT_NORMAL,
                12.0,
                DWRITE_TEXT_ALIGNMENT_LEADING,
            )?;
            let fmt_badge = create_text_format(
                &dwrite_factory,
                "Cascadia Mono",
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                10.5,
                DWRITE_TEXT_ALIGNMENT_CENTER,
            )?;
            let fmt_footer = create_text_format(
                &dwrite_factory,
                "Segoe UI Variable",
                DWRITE_FONT_WEIGHT_NORMAL,
                11.5,
                DWRITE_TEXT_ALIGNMENT_LEADING,
            )?;
            let fmt_mono = create_mono_panel_format(&dwrite_factory)?;

            let mut renderer = Self {
                hwnd,
                _d3d_device: d3d_device,
                _d2d_factory: d2d_factory,
                _d2d_device: d2d_device,
                d2d_context,
                dwrite_factory,
                swap_chain,
                dcomp_device,
                _dcomp_target: dcomp_target,
                _dcomp_visual: dcomp_visual,
                target_bitmap: None,
                fmt_input,
                fmt_title,
                fmt_subtitle,
                fmt_badge,
                fmt_footer,
                fmt_mono,
                phys_width,
                phys_height,
                dpi,
                palette: Palette::from_theme(&ThemeConfig::default()),
                icon_cache: HashMap::new(),
                logo_bitmap: None,
            };
            renderer.bind_swap_chain_bitmap()?;
            renderer.logo_bitmap = renderer.load_embedded_logo();
            Ok(renderer)
        }
    }

    pub fn apply_theme(&mut self, theme: &ThemeConfig) {
        self.palette = Palette::from_theme(theme);
        // Rebuild text formats if font settings changed.
        // SAFETY: DirectWrite CreateTextFormat on our valid factory.
        unsafe {
            if let Ok(f) = create_text_format(
                &self.dwrite_factory,
                &theme.font_ui,
                DWRITE_FONT_WEIGHT_NORMAL,
                (theme.font_size + 4.0).clamp(15.0, 28.0),
                DWRITE_TEXT_ALIGNMENT_LEADING,
            ) {
                self.fmt_input = f;
            }
            if let Ok(f) = create_text_format(
                &self.dwrite_factory,
                &theme.font_ui,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                (theme.font_size - 1.5).clamp(11.0, 24.0),
                DWRITE_TEXT_ALIGNMENT_LEADING,
            ) {
                self.fmt_title = f;
            }
        }
    }

    pub fn resize(&mut self, phys_width: u32, phys_height: u32, dpi: f32) -> Result<(), String> {
        let phys_width = phys_width.max(1);
        let phys_height = phys_height.max(1);
        if self.phys_width == phys_width
            && self.phys_height == phys_height
            && (self.dpi - dpi).abs() < 0.01
        {
            return Ok(());
        }

        // SAFETY: Release old D2D bitmap target before resizing DXGI swap chain buffers.
        unsafe {
            self.d2d_context.SetTarget(None);
            self.target_bitmap = None;
            self.swap_chain
                .ResizeBuffers(
                    2,
                    phys_width,
                    phys_height,
                    DXGI_FORMAT_B8G8R8A8_UNORM,
                    DXGI_SWAP_CHAIN_FLAG(0),
                )
                .map_err(|e| format!("ResizeBuffers failed: {e}"))?;
            self.d2d_context.SetDpi(dpi, dpi);
        }

        self.phys_width = phys_width;
        self.phys_height = phys_height;
        self.dpi = dpi;
        self.bind_swap_chain_bitmap()
    }

    /// Renders a single frame and presents via DirectComposition.
    /// Returns `Ok(true)` if the caller should recreate the renderer (`D2DERR_RECREATE_TARGET`).
    pub fn render(&mut self, state: &AppState) -> Result<bool, String> {
        let logical_w = self.phys_width as f32 * 96.0 / self.dpi;
        let logical_h = self.phys_height as f32 * 96.0 / self.dpi;

        // SAFETY: Direct2D BeginDraw..EndDraw and DXGI Present + DirectComposition Commit.
        unsafe {
            // Pre-load icons lazily ONLY for currently visible rows before BeginDraw.
            for item in &state.results {
                if let IconRef::App {
                    cache_key,
                    apps_folder_id,
                    file_path,
                } = &item.icon
                {
                    if !self.icon_cache.contains_key(cache_key) {
                        let bmp = self.load_icon_bitmap(
                            apps_folder_id.as_deref(),
                            file_path.as_deref(),
                        );
                        self.icon_cache.insert(cache_key.clone(), bmp);
                    }
                }
            }

            let ctx = &self.d2d_context;
            ctx.BeginDraw();
            ctx.Clear(Some(&self.palette.bg));

            self.draw_search_bar(logical_w, state)?;
            if let Some(ref panel) = state.output_panel {
                self.draw_output_panel(logical_w, panel)?;
            } else {
                self.draw_results(logical_w, state)?;
            }
            self.draw_footer(logical_w, logical_h, state)?;

            let end_res = ctx.EndDraw(None, None);
            if let Err(err) = end_res {
                if err.code() == D2DERR_RECREATE_TARGET {
                    logger::info("Direct2D target lost (D2DERR_RECREATE_TARGET); recreating.");
                    return Ok(true);
                }
                return Err(format!("EndDraw failed: {err}"));
            }

            let present_hr = self.swap_chain.Present(1, DXGI_PRESENT(0));
            if present_hr.is_err() {
                logger::error(&format!("DXGI Present warning: {present_hr:?}"));
            }
            let _ = self.dcomp_device.Commit();
        }

        Ok(false)
    }

    pub fn hwnd(&self) -> HWND {
        self.hwnd
    }

    unsafe fn load_embedded_logo(&self) -> Option<ID2D1Bitmap1> {
        const LOGO_PNG: &[u8] = include_bytes!("../../assets/four_64.png");
        let rgba_img = image::load_from_memory_with_format(LOGO_PNG, image::ImageFormat::Png)
            .ok()?
            .to_rgba8();
        let (w, h) = rgba_img.dimensions();
        let mut bgra = Vec::with_capacity((w * h * 4) as usize);
        for px in rgba_img.pixels() {
            let a = u16::from(px[3]);
            let r = ((u16::from(px[0]) * a) / 255) as u8;
            let g = ((u16::from(px[1]) * a) / 255) as u8;
            let b = ((u16::from(px[2]) * a) / 255) as u8;
            bgra.extend_from_slice(&[b, g, r, px[3]]);
        }
        let props = D2D1_BITMAP_PROPERTIES1 {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: 96.0,
            dpiY: 96.0,
            bitmapOptions: D2D1_BITMAP_OPTIONS_NONE,
            ..Default::default()
        };
        unsafe {
            self.d2d_context
                .CreateBitmap(
                    D2D_SIZE_U { width: w, height: h },
                    Some(bgra.as_ptr().cast()),
                    w * 4,
                    &props,
                )
                .ok()
        }
    }

    unsafe fn load_icon_bitmap(
        &self,
        apps_folder_id: Option<&str>,
        file_path: Option<&str>,
    ) -> Option<ID2D1Bitmap1> {
        let data = shell_apps::extract_app_icon(apps_folder_id, file_path, 64)?;
        let props = D2D1_BITMAP_PROPERTIES1 {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: 96.0,
            dpiY: 96.0,
            bitmapOptions: D2D1_BITMAP_OPTIONS_NONE,
            ..Default::default()
        };
        unsafe {
            self.d2d_context
                .CreateBitmap(
                    D2D_SIZE_U {
                        width: data.width,
                        height: data.height,
                    },
                    Some(data.bgra.as_ptr().cast()),
                    data.width * 4,
                    &props,
                )
                .ok()
        }
    }

    fn bind_swap_chain_bitmap(&mut self) -> Result<(), String> {
        // SAFETY: Wraps swap-chain backbuffer 0 as a Direct2D bitmap target.
        unsafe {
            let surface: IDXGISurface = self
                .swap_chain
                .GetBuffer(0)
                .map_err(|e| format!("SwapChain::GetBuffer failed: {e}"))?;

            let props = D2D1_BITMAP_PROPERTIES1 {
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                dpiX: self.dpi,
                dpiY: self.dpi,
                bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
                ..Default::default()
            };

            let bitmap = self
                .d2d_context
                .CreateBitmapFromDxgiSurface(&surface, Some(&props))
                .map_err(|e| format!("CreateBitmapFromDxgiSurface failed: {e}"))?;

            self.d2d_context.SetTarget(&bitmap);
            self.target_bitmap = Some(bitmap);
        }
        Ok(())
    }

    unsafe fn make_brush(&self, color: D2D1_COLOR_F) -> Result<ID2D1SolidColorBrush, String> {
        unsafe {
            self.d2d_context
                .CreateSolidColorBrush(&color, None)
                .map_err(|e| format!("CreateSolidColorBrush failed: {e}"))
        }
    }

    unsafe fn draw_search_bar(&self, width: f32, state: &AppState) -> Result<(), String> {
        unsafe {
            let ctx = &self.d2d_context;

            // Left FOUR brand logo (embedded 64x64 PNG)
            let accent_brush = self.make_brush(self.palette.accent)?;
            let logo_rect = D2D_RECT_F {
                left: 15.0,
                top: 13.0,
                right: 47.0,
                bottom: 45.0,
            };
            if let Some(ref logo) = self.logo_bitmap {
                ctx.DrawBitmap(
                    logo,
                    Some(&logo_rect),
                    1.0,
                    D2D1_INTERPOLATION_MODE_LINEAR,
                    None,
                    None,
                );
            } else {
                let badge_rect = D2D1_ROUNDED_RECT {
                    rect: logo_rect,
                    radiusX: 7.0,
                    radiusY: 7.0,
                };
                let badge_bg = self.make_brush(self.palette.badge_bg)?;
                ctx.FillRoundedRectangle(&badge_rect, &badge_bg);
                let glyph = to_wide_null("4");
                ctx.DrawText(
                    &glyph[..glyph.len() - 1],
                    &self.fmt_badge,
                    &badge_rect.rect,
                    &accent_brush,
                    windows::Win32::Graphics::Direct2D::D2D1_DRAW_TEXT_OPTIONS_NONE,
                    windows::Win32::Graphics::DirectWrite::DWRITE_MEASURING_MODE_NATURAL,
                );
            }

            let mut text_left = 58.0;
            if let Some(ref img) = state.attached_image {
                let chip_label = img.chip_label();
                let chip_w = 34.0 + (chip_label.len() as f32 * 7.2) + 12.0;
                let chip_rect = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: text_left,
                        top: 13.0,
                        right: text_left + chip_w,
                        bottom: SEARCH_BAR_HEIGHT - 13.0,
                    },
                    radiusX: 7.0,
                    radiusY: 7.0,
                };
                let chip_bg = self.make_brush(self.palette.selection_bg)?;
                ctx.FillRoundedRectangle(&chip_rect, &chip_bg);

                // Draw crisp 24x24 thumbnail bitmap inside the chip.
                let props = D2D1_BITMAP_PROPERTIES1 {
                    pixelFormat: D2D1_PIXEL_FORMAT {
                        format: DXGI_FORMAT_B8G8R8A8_UNORM,
                        alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                    },
                    dpiX: 96.0,
                    dpiY: 96.0,
                    bitmapOptions: D2D1_BITMAP_OPTIONS_NONE,
                    ..Default::default()
                };
                if let Ok(thumb_bmp) = ctx.CreateBitmap(
                    D2D_SIZE_U {
                        width: img.thumb_w,
                        height: img.thumb_h,
                    },
                    Some(img.thumb_bgra.as_ptr().cast()),
                    img.thumb_w * 4,
                    &props,
                ) {
                    let thumb_rect = D2D_RECT_F {
                        left: text_left + 4.0,
                        top: 17.0,
                        right: text_left + 28.0,
                        bottom: 41.0,
                    };
                    ctx.DrawBitmap(
                        &thumb_bmp,
                        Some(&thumb_rect),
                        1.0,
                        D2D1_INTERPOLATION_MODE_LINEAR,
                        None,
                        None,
                    );
                }

                let label_w = to_wide_null(&chip_label);
                let label_brush = self.make_brush(self.palette.text_primary)?;
                ctx.DrawText(
                    &label_w[..label_w.len() - 1],
                    &self.fmt_badge,
                    &D2D_RECT_F {
                        left: text_left + 30.0,
                        top: 13.0,
                        right: text_left + chip_w - 4.0,
                        bottom: SEARCH_BAR_HEIGHT - 13.0,
                    },
                    &label_brush,
                    windows::Win32::Graphics::Direct2D::D2D1_DRAW_TEXT_OPTIONS_NONE,
                    windows::Win32::Graphics::DirectWrite::DWRITE_MEASURING_MODE_NATURAL,
                );

                text_left += chip_w + 10.0;
            }
            let text_right = width - 18.0;
            let text_w = (text_right - text_left).max(40.0);

            let input_str = state.input.text();
            if input_str.is_empty() {
                let ph_str = if state.attached_image.is_some() {
                    "Image attached — /qr, /lens, /ocr, /save, /copy..."
                } else {
                    "Type to search apps, > cmd, = math, /help..."
                };
                let placeholder = to_wide_null(ph_str);
                let ph_brush = self.make_brush(self.palette.text_placeholder)?;
                let rect = D2D_RECT_F {
                    left: text_left,
                    top: 0.0,
                    right: text_right,
                    bottom: SEARCH_BAR_HEIGHT,
                };
                ctx.DrawText(
                    &placeholder[..placeholder.len() - 1],
                    &self.fmt_input,
                    &rect,
                    &ph_brush,
                    windows::Win32::Graphics::Direct2D::D2D1_DRAW_TEXT_OPTIONS_NONE,
                    windows::Win32::Graphics::DirectWrite::DWRITE_MEASURING_MODE_NATURAL,
                );

                // Blinking caret at x = text_left
                if state.caret_visible {
                    let caret_rect = D2D_RECT_F {
                        left: text_left,
                        top: 15.0,
                        right: text_left + 2.0,
                        bottom: SEARCH_BAR_HEIGHT - 15.0,
                    };
                    ctx.FillRectangle(&caret_rect, &accent_brush);
                }
            } else {
                let wide: Vec<u16> = input_str.encode_utf16().collect();
                let layout: IDWriteTextLayout = self
                    .dwrite_factory
                    .CreateTextLayout(&wide, &self.fmt_input, text_w, SEARCH_BAR_HEIGHT)
                    .map_err(|e| format!("CreateTextLayout failed: {e}"))?;

                // Draw selection highlight behind text if active.
                if let Some(sel) = state.input.selection_utf16() {
                    let x1 = hit_test_x(&layout, sel.start);
                    let x2 = hit_test_x(&layout, sel.end);
                    let sel_rect = D2D1_ROUNDED_RECT {
                        rect: D2D_RECT_F {
                            left: text_left + x1.min(x2),
                            top: 13.0,
                            right: text_left + x1.max(x2),
                            bottom: SEARCH_BAR_HEIGHT - 13.0,
                        },
                        radiusX: 4.0,
                        radiusY: 4.0,
                    };
                    let sel_brush = self.make_brush(self.palette.selection_bg)?;
                    ctx.FillRoundedRectangle(&sel_rect, &sel_brush);
                }

                // Draw the input text.
                let text_brush = self.make_brush(self.palette.text_primary)?;
                ctx.DrawTextLayout(
                    windows_numerics::Vector2 {
                        x: text_left,
                        y: 0.0,
                    },
                    &layout,
                    &text_brush,
                    windows::Win32::Graphics::Direct2D::D2D1_DRAW_TEXT_OPTIONS_CLIP,
                );

                // Draw blinking caret at exact DirectWrite caret x-coordinate.
                if state.caret_visible {
                    let caret_x = text_left + hit_test_x(&layout, state.input.caret_utf16_index());
                    let clamped_x = caret_x.min(text_right - 2.0);
                    let caret_rect = D2D_RECT_F {
                        left: clamped_x,
                        top: 15.0,
                        right: clamped_x + 2.0,
                        bottom: SEARCH_BAR_HEIGHT - 15.0,
                    };
                    ctx.FillRectangle(&caret_rect, &accent_brush);
                }
            }

            // Divider line under search bar.
            let divider_brush = self.make_brush(self.palette.divider)?;
            ctx.FillRectangle(
                &D2D_RECT_F {
                    left: 12.0,
                    top: SEARCH_BAR_HEIGHT,
                    right: width - 12.0,
                    bottom: SEARCH_BAR_HEIGHT + 1.0,
                },
                &divider_brush,
            );
        }
        Ok(())
    }

    unsafe fn draw_results(&self, width: f32, state: &AppState) -> Result<(), String> {
        if state.results.is_empty() {
            return Ok(());
        }
        unsafe {
            let ctx = &self.d2d_context;
            let title_brush = self.make_brush(self.palette.text_primary)?;
            let sub_brush = self.make_brush(self.palette.text_secondary)?;
            let hover_brush = self.make_brush(self.palette.row_hover_bg)?;
            let accent_brush = self.make_brush(self.palette.accent)?;
            let badge_bg = self.make_brush(self.palette.badge_bg)?;
            let badge_text = self.make_brush(self.palette.badge_text)?;

            let mut y = SEARCH_BAR_HEIGHT + 1.0 + LIST_PADDING_Y;

            for (idx, item) in state.results.iter().enumerate() {
                let is_selected = idx == state.selected_index;
                if is_selected {
                    let row_pill = D2D1_ROUNDED_RECT {
                        rect: D2D_RECT_F {
                            left: 10.0,
                            top: y + 2.0,
                            right: width - 10.0,
                            bottom: y + RESULT_ROW_HEIGHT - 2.0,
                        },
                        radiusX: 8.0,
                        radiusY: 8.0,
                    };
                    ctx.FillRoundedRectangle(&row_pill, &hover_brush);

                    // Windows 11 style accent indicator bar on the left edge of selected row.
                    let indicator = D2D1_ROUNDED_RECT {
                        rect: D2D_RECT_F {
                            left: 14.0,
                            top: y + 14.0,
                            right: 17.5,
                            bottom: y + RESULT_ROW_HEIGHT - 14.0,
                        },
                        radiusX: 2.0,
                        radiusY: 2.0,
                    };
                    ctx.FillRoundedRectangle(&indicator, &accent_brush);
                }

                // Crisp lazy app icon if available, otherwise rounded badge fallback.
                let icon_rect = D2D_RECT_F {
                    left: 26.0,
                    top: y + 10.0,
                    right: 58.0,
                    bottom: y + RESULT_ROW_HEIGHT - 10.0,
                };

                let mut drew_bitmap = false;
                if let IconRef::App { cache_key, .. } = &item.icon {
                    if let Some(Some(bitmap)) = self.icon_cache.get(cache_key) {
                        ctx.DrawBitmap(
                            bitmap,
                            Some(&icon_rect),
                            1.0,
                            D2D1_INTERPOLATION_MODE_LINEAR,
                            None,
                            None,
                        );
                        drew_bitmap = true;
                    }
                }

                if !drew_bitmap {
                    let icon_pill = D2D1_ROUNDED_RECT {
                        rect: D2D_RECT_F {
                            left: 24.0,
                            top: y + 10.0,
                            right: 60.0,
                            bottom: y + RESULT_ROW_HEIGHT - 10.0,
                        },
                        radiusX: 7.0,
                        radiusY: 7.0,
                    };
                    ctx.FillRoundedRectangle(&icon_pill, &badge_bg);

                    let badge_label = match &item.icon {
                        IconRef::Builtin(label) => *label,
                        IconRef::App { .. } => "APP",
                        IconRef::None => "•",
                    };
                    let badge_w = to_wide_null(badge_label);
                    ctx.DrawText(
                        &badge_w[..badge_w.len() - 1],
                        &self.fmt_badge,
                        &icon_pill.rect,
                        &badge_text,
                        windows::Win32::Graphics::Direct2D::D2D1_DRAW_TEXT_OPTIONS_NONE,
                        windows::Win32::Graphics::DirectWrite::DWRITE_MEASURING_MODE_NATURAL,
                    );
                }

                // Title
                let title_w = to_wide_null(&item.title);
                let title_rect = D2D_RECT_F {
                    left: 72.0,
                    top: y + 6.0,
                    right: width - 92.0,
                    bottom: y + 27.0,
                };
                ctx.DrawText(
                    &title_w[..title_w.len() - 1],
                    &self.fmt_title,
                    &title_rect,
                    &title_brush,
                    windows::Win32::Graphics::Direct2D::D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    windows::Win32::Graphics::DirectWrite::DWRITE_MEASURING_MODE_NATURAL,
                );

                // Subtitle
                let sub_w = to_wide_null(&item.subtitle);
                let sub_rect = D2D_RECT_F {
                    left: 72.0,
                    top: y + 26.0,
                    right: width - 92.0,
                    bottom: y + RESULT_ROW_HEIGHT - 4.0,
                };
                ctx.DrawText(
                    &sub_w[..sub_w.len() - 1],
                    &self.fmt_subtitle,
                    &sub_rect,
                    &sub_brush,
                    windows::Win32::Graphics::Direct2D::D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    windows::Win32::Graphics::DirectWrite::DWRITE_MEASURING_MODE_NATURAL,
                );

                // Right-aligned Enter hint on selected row
                if is_selected {
                    let hint_w = to_wide_null("↵ Enter");
                    let hint_rect = D2D_RECT_F {
                        left: width - 86.0,
                        top: y,
                        right: width - 20.0,
                        bottom: y + RESULT_ROW_HEIGHT,
                    };
                    let fmt_right = create_text_format(
                        &self.dwrite_factory,
                        "Segoe UI Variable",
                        DWRITE_FONT_WEIGHT_NORMAL,
                        11.5,
                        DWRITE_TEXT_ALIGNMENT_TRAILING,
                    )?;
                    ctx.DrawText(
                        &hint_w[..hint_w.len() - 1],
                        &fmt_right,
                        &hint_rect,
                        &sub_brush,
                        windows::Win32::Graphics::Direct2D::D2D1_DRAW_TEXT_OPTIONS_NONE,
                        windows::Win32::Graphics::DirectWrite::DWRITE_MEASURING_MODE_NATURAL,
                    );
                }

                y += RESULT_ROW_HEIGHT;
            }
        }
        Ok(())
    }

    unsafe fn draw_output_panel(
        &self,
        width: f32,
        panel: &crate::app::OutputPanel,
    ) -> Result<(), String> {
        unsafe {
            let ctx = &self.d2d_context;
            let top = SEARCH_BAR_HEIGHT + 1.0;

            let card = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: 14.0,
                    top: top + 10.0,
                    right: width - 14.0,
                    bottom: top + OUTPUT_PANEL_HEIGHT - 10.0,
                },
                radiusX: 8.0,
                radiusY: 8.0,
            };
            let bg_brush = self.make_brush(rgba(14, 15, 19, 0.72))?;
            let accent_brush = self.make_brush(self.palette.accent)?;
            let text_brush = self.make_brush(self.palette.text_primary)?;
            ctx.FillRoundedRectangle(&card, &bg_brush);

            let title_w = to_wide_null(&panel.title);
            let title_rect = D2D_RECT_F {
                left: 26.0,
                top: top + 16.0,
                right: width - 26.0,
                bottom: top + 40.0,
            };
            ctx.DrawText(
                &title_w[..title_w.len() - 1],
                &self.fmt_title,
                &title_rect,
                &accent_brush,
                windows::Win32::Graphics::Direct2D::D2D1_DRAW_TEXT_OPTIONS_CLIP,
                windows::Win32::Graphics::DirectWrite::DWRITE_MEASURING_MODE_NATURAL,
            );

            let body_w = to_wide_null(&panel.body);
            let body_rect = D2D_RECT_F {
                left: 26.0,
                top: top + 44.0,
                right: width - 26.0,
                bottom: top + OUTPUT_PANEL_HEIGHT - 16.0,
            };
            ctx.DrawText(
                &body_w[..body_w.len() - 1],
                &self.fmt_mono,
                &body_rect,
                &text_brush,
                windows::Win32::Graphics::Direct2D::D2D1_DRAW_TEXT_OPTIONS_CLIP,
                windows::Win32::Graphics::DirectWrite::DWRITE_MEASURING_MODE_NATURAL,
            );
        }
        Ok(())
    }

    unsafe fn draw_footer(&self, width: f32, height: f32, state: &AppState) -> Result<(), String> {
        unsafe {
            let ctx = &self.d2d_context;
            let top = height - FOOTER_HEIGHT;

            let divider_brush = self.make_brush(self.palette.divider)?;
            ctx.FillRectangle(
                &D2D_RECT_F {
                    left: 12.0,
                    top,
                    right: width - 12.0,
                    bottom: top + 1.0,
                },
                &divider_brush,
            );

            let (footer_text, is_error) = if let Some(err) = state.config_error.as_deref() {
                (err, true)
            } else if let Some(msg) = state.status_message.as_deref() {
                (msg, false)
            } else if state.output_panel.is_some() {
                ("Enter Copy Output · Esc Close Panel", false)
            } else {
                (
                    "↑↓ Navigate · Enter Open · Shift+Enter Secondary · Tab Complete · /help",
                    false,
                )
            };
            let wide = to_wide_null(footer_text);
            let brush = if is_error {
                self.make_brush(rgba(255, 110, 110, 1.0))?
            } else {
                self.make_brush(self.palette.text_secondary)?
            };
            ctx.DrawText(
                &wide[..wide.len() - 1],
                &self.fmt_footer,
                &D2D_RECT_F {
                    left: 16.0,
                    top: top + 1.0,
                    right: width - 16.0,
                    bottom: height,
                },
                &brush,
                windows::Win32::Graphics::Direct2D::D2D1_DRAW_TEXT_OPTIONS_CLIP,
                windows::Win32::Graphics::DirectWrite::DWRITE_MEASURING_MODE_NATURAL,
            );
        }
        Ok(())
    }
}

/// Picks the minimum-power DXGI adapter (integrated GPU) to avoid waking a discrete laptop GPU.
unsafe fn create_low_power_d3d11_device() -> Result<ID3D11Device, String> {
    let feature_levels = [
        D3D_FEATURE_LEVEL_11_1,
        D3D_FEATURE_LEVEL_11_0,
        D3D_FEATURE_LEVEL_10_1,
        D3D_FEATURE_LEVEL_10_0,
    ];

    unsafe {
        // Prefer low-power integrated GPU via IDXGIFactory6 when available.
        if let Ok(factory6) = CreateDXGIFactory1::<IDXGIFactory6>() {
            if let Ok(adapter) =
                factory6.EnumAdapterByGpuPreference::<IDXGIAdapter1>(0, DXGI_GPU_PREFERENCE_MINIMUM_POWER)
            {
                let mut device: Option<ID3D11Device> = None;
                if D3D11CreateDevice(
                    &adapter,
                    D3D_DRIVER_TYPE_UNKNOWN,
                    windows::Win32::Foundation::HMODULE::default(),
                    D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                    Some(&feature_levels),
                    D3D11_SDK_VERSION,
                    Some(&mut device),
                    None,
                    None,
                )
                .is_ok()
                {
                    if let Some(dev) = device {
                        return Ok(dev);
                    }
                }
            }
        }

        // Fallback to default hardware adapter, then WARP software rasterizer.
        for driver_type in [D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP] {
            let mut device: Option<ID3D11Device> = None;
            if D3D11CreateDevice(
                None,
                driver_type,
                windows::Win32::Foundation::HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                Some(&feature_levels),
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                None,
            )
            .is_ok()
            {
                if let Some(dev) = device {
                    return Ok(dev);
                }
            }
        }
    }

    Err("Failed to create D3D11 device (hardware or WARP)".to_string())
}

unsafe fn create_text_format(
    factory: &IDWriteFactory,
    font_name: &str,
    weight: windows::Win32::Graphics::DirectWrite::DWRITE_FONT_WEIGHT,
    size: f32,
    alignment: windows::Win32::Graphics::DirectWrite::DWRITE_TEXT_ALIGNMENT,
) -> Result<IDWriteTextFormat, String> {
    let font_w = to_wide_null(font_name);
    let locale_w = to_wide_null("en-us");
    unsafe {
        let fmt = factory
            .CreateTextFormat(
                PCWSTR(font_w.as_ptr()),
                None,
                weight,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                size,
                PCWSTR(locale_w.as_ptr()),
            )
            .map_err(|e| format!("CreateTextFormat({font_name}) failed: {e}"))?;
        let _ = fmt.SetTextAlignment(alignment);
        let _ = fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
        let _ = fmt.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
        Ok(fmt)
    }
}

unsafe fn create_mono_panel_format(factory: &IDWriteFactory) -> Result<IDWriteTextFormat, String> {
    let font_w = to_wide_null("Cascadia Mono");
    let locale_w = to_wide_null("en-us");
    unsafe {
        let fmt = factory
            .CreateTextFormat(
                PCWSTR(font_w.as_ptr()),
                None,
                DWRITE_FONT_WEIGHT_NORMAL,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                12.0,
                PCWSTR(locale_w.as_ptr()),
            )
            .map_err(|e| format!("CreateTextFormat(Cascadia Mono) failed: {e}"))?;
        let _ = fmt.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING);
        let _ = fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR);
        let _ = fmt.SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP);
        Ok(fmt)
    }
}

unsafe fn hit_test_x(layout: &IDWriteTextLayout, utf16_index: u32) -> f32 {
    let mut x = 0.0f32;
    let mut y = 0.0f32;
    let mut metrics = DWRITE_HIT_TEST_METRICS::default();
    unsafe {
        let _ = layout.HitTestTextPosition(utf16_index, false, &mut x, &mut y, &mut metrics);
    }
    x
}
