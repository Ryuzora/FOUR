//! Hardware-accelerated Direct2D + DirectWrite + DirectComposition renderer (v1.1).
//!
//! Performance highlights:
//! - Prefers the low-power integrated GPU (`DXGI_GPU_PREFERENCE_MINIMUM_POWER`)
//!   so FOUR never wakes a discrete laptop GPU (e.g. RTX 2050).
//! - Renders strictly on demand (no background render loop; 0% idle CPU).
//! - Supports 2-stop diagonal translucent gradients over Windows 11 Mica/Acrylic,
//!   1px specular glass border, DirectWrite matched-letter highlighting, native
//!   Lucide vector icons, styled keycap pills, and smooth viewport scrollbars.
//! - Automatically recovers if Direct2D reports `D2DERR_RECREATE_TARGET`.

use std::collections::HashMap;

use windows::Win32::Foundation::{D2DERR_RECREATE_TARGET, HWND};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D_RECT_F, D2D_SIZE_U, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_GRADIENT_STOP,
    D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_BITMAP_OPTIONS_CANNOT_DRAW, D2D1_BITMAP_OPTIONS_NONE, D2D1_BITMAP_OPTIONS_TARGET,
    D2D1_BITMAP_PROPERTIES1, D2D1_DEVICE_CONTEXT_OPTIONS_NONE, D2D1_DRAW_TEXT_OPTIONS_CLIP,
    D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT, D2D1_DRAW_TEXT_OPTIONS_NONE, D2D1_ELLIPSE,
    D2D1_EXTEND_MODE_CLAMP, D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_GAMMA_2_2,
    D2D1_INTERPOLATION_MODE_LINEAR, D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES, D2D1_ROUNDED_RECT,
    D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE, D2D1CreateFactory, ID2D1Bitmap1, ID2D1Device,
    ID2D1DeviceContext, ID2D1Factory1, ID2D1RenderTarget, ID2D1SolidColorBrush, ID2D1StrokeStyle,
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
    DWRITE_FONT_WEIGHT_BOLD, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_WEIGHT_SEMI_BOLD,
    DWRITE_HIT_TEST_METRICS, DWRITE_MEASURING_MODE_NATURAL, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    DWRITE_PARAGRAPH_ALIGNMENT_NEAR, DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING,
    DWRITE_TEXT_RANGE, DWRITE_WORD_WRAPPING_NO_WRAP, DWRITE_WORD_WRAPPING_WRAP,
    DWriteCreateFactory, IDWriteFactory, IDWriteTextFormat, IDWriteTextLayout,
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
use windows::core::{BOOL, Interface, PCWSTR};
use windows_numerics::Vector2;

use crate::app::AppState;
use crate::config::schema::{
    CustomThemeFile, RgbaColor, ThemeColorOverrides, ThemeConfig, parse_hex_rgb, parse_hex_rgba,
    resolve_preset,
};
use crate::core::IconRef;
use crate::logger;

use super::{autostart, icons, shell_apps, to_wide_null};

pub const FOOTER_HEIGHT: f32 = 28.0;
pub const LIST_PADDING_Y: f32 = 6.0;
pub const OUTPUT_PANEL_HEIGHT: f32 = 304.0;
const PANEL_VISIBLE_LINES: usize = 13;

/// Returns whether the bottom status/hint bar should currently be visible.
pub fn footer_is_visible(state: &AppState) -> bool {
    match state
        .config
        .layout
        .show_footer
        .trim()
        .to_ascii_lowercase()
        .as_str()
    {
        "always" => true,
        "never" => false,
        _ => {
            state.config_error.is_some()
                || state.status_message.is_some()
                || state.output_panel.is_some()
        }
    }
}

/// Computes the desired logical window height (in DIPs) for the current state & layout config.
pub fn desired_logical_height(state: &AppState) -> f32 {
    let sb_h = state.config.layout.search_bar_height;
    let row_h = state.config.layout.row_height;
    let footer_h = if footer_is_visible(state) {
        FOOTER_HEIGHT
    } else {
        0.0
    };
    let vis_count = state.visible_results().len();

    if state.output_panel.is_some() {
        sb_h + 1.0 + OUTPUT_PANEL_HEIGHT + footer_h
    } else if vis_count == 0 {
        sb_h + footer_h
    } else {
        sb_h + 1.0 + LIST_PADDING_Y * 2.0 + (vis_count as f32) * row_h + footer_h
    }
}

/// Hit-tests a logical Y coordinate against currently visible result rows.
/// Returns a visible-slice index (`0..state.visible_results().len()`).
pub fn hit_test_row(state: &AppState, logical_y: f32) -> Option<usize> {
    if state.output_panel.is_some() {
        return None;
    }
    let vis_len = state.visible_results().len();
    if vis_len == 0 {
        return None;
    }
    let top = state.config.layout.search_bar_height + 1.0 + LIST_PADDING_Y;
    let row_h = state.config.layout.row_height;
    if logical_y < top {
        return None;
    }
    let idx = ((logical_y - top) / row_h).floor() as usize;
    if idx < vis_len { Some(idx) } else { None }
}

/// Computes `(text_left, text_right)` in DIPs for the search bar input box.
fn search_bar_text_bounds(width: f32, state: &AppState) -> (f32, f32) {
    let pad_x = state.config.layout.padding_x;
    let mut text_left = if state.config.layout.show_logo {
        pad_x + 42.0
    } else {
        pad_x + 4.0
    };
    if let Some(ref img) = state.attached_image {
        let chip_label = img.chip_label();
        let chip_w = 34.0 + (chip_label.len() as f32 * 7.2) + 12.0;
        text_left += chip_w + 10.0;
    }
    let text_right = (width - pad_x - 2.0).max(text_left + 40.0);
    (text_left, text_right)
}

struct Palette {
    is_dark: bool,
    bg_start: D2D1_COLOR_F,
    bg_end: Option<D2D1_COLOR_F>,
    border: D2D1_COLOR_F,
    divider: D2D1_COLOR_F,
    text_primary: D2D1_COLOR_F,
    text_secondary: D2D1_COLOR_F,
    text_placeholder: D2D1_COLOR_F,
    accent: D2D1_COLOR_F,
    selection_bg: D2D1_COLOR_F,
    row_hover_bg: D2D1_COLOR_F,
    badge_bg: D2D1_COLOR_F,
    badge_text: D2D1_COLOR_F,
    keycap_bg: D2D1_COLOR_F,
    keycap_border: D2D1_COLOR_F,
    panel_bg: D2D1_COLOR_F,
}

impl Palette {
    fn from_theme(
        theme: &ThemeConfig,
        custom_themes: &HashMap<String, CustomThemeFile>,
    ) -> Self {
        Self::from_theme_with_mode(theme, &theme.mode, custom_themes)
    }

    fn from_theme_with_mode(
        theme: &ThemeConfig,
        mode_override: &str,
        custom_themes: &HashMap<String, CustomThemeFile>,
    ) -> Self {
        let sys_dark = autostart::is_system_dark_mode();
        let mode_key = mode_override.trim().to_ascii_lowercase();

        let (preset, colors) = if let Some(custom) = custom_themes.get(&mode_key) {
            let base = resolve_preset(if custom.is_dark { "dark" } else { "light" }, sys_dark);
            let file_c = custom.merged_colors();
            let u = &theme.colors;
            // Layer: user's config.toml [theme.colors] > custom theme .toml > dark/light base
            let layered = ThemeColorOverrides {
                bg: u.bg.clone().or(file_c.bg),
                bg_gradient: u.bg_gradient.clone().or(file_c.bg_gradient),
                border: u.border.clone().or(file_c.border),
                text: u.text.clone().or(file_c.text),
                subtext: u.subtext.clone().or(file_c.subtext),
                placeholder: u.placeholder.clone().or(file_c.placeholder),
                accent: u.accent.clone().or(file_c.accent),
                selection_bg: u.selection_bg.clone().or(file_c.selection_bg),
            };
            (base, layered)
        } else {
            (resolve_preset(&mode_key, sys_dark), theme.colors.clone())
        };

        let base_alpha = if theme.backdrop.eq_ignore_ascii_case("solid") {
            theme.opacity.max(0.95)
        } else {
            theme.opacity
        };

        // Resolve accent RGB: effective colors.accent > [theme].accent > preset.accent
        let (ar, ag, ab) = if let Some(c) = colors.accent.as_deref().and_then(parse_hex_rgba) {
            (c.r, c.g, c.b)
        } else if theme.accent.eq_ignore_ascii_case("system") {
            autostart::system_accent_rgb().unwrap_or(preset.accent)
        } else if theme.accent.eq_ignore_ascii_case("preset") || theme.accent.trim().is_empty() {
            preset.accent
        } else {
            parse_hex_rgb(&theme.accent).unwrap_or(preset.accent)
        };

        // Resolve background solid or 2-stop diagonal gradient
        let (bg_start, bg_end) = if let Some(ref grad) = colors.bg_gradient {
            let s = parse_bg_hex(&grad[0], base_alpha).unwrap_or_else(|| {
                rgba(
                    preset.bg_start.0,
                    preset.bg_start.1,
                    preset.bg_start.2,
                    base_alpha,
                )
            });
            let e = parse_bg_hex(&grad[1], base_alpha);
            (s, e)
        } else if let Some(ref bg_hex) = colors.bg {
            let s = parse_bg_hex(bg_hex, base_alpha).unwrap_or_else(|| {
                rgba(
                    preset.bg_start.0,
                    preset.bg_start.1,
                    preset.bg_start.2,
                    base_alpha,
                )
            });
            (s, None)
        } else {
            let s = rgba(
                preset.bg_start.0,
                preset.bg_start.1,
                preset.bg_start.2,
                base_alpha,
            );
            let e = preset.bg_end.map(|(r, g, b)| rgba(r, g, b, base_alpha));
            (s, e)
        };

        let border = to_d2d(
            colors
                .border
                .as_deref()
                .and_then(parse_hex_rgba)
                .unwrap_or(preset.border),
        );
        let text_primary = to_d2d(
            colors
                .text
                .as_deref()
                .and_then(parse_hex_rgba)
                .unwrap_or(preset.text),
        );
        let text_secondary = to_d2d(
            colors
                .subtext
                .as_deref()
                .and_then(parse_hex_rgba)
                .unwrap_or(preset.subtext),
        );
        let text_placeholder = to_d2d(
            colors
                .placeholder
                .as_deref()
                .and_then(parse_hex_rgba)
                .unwrap_or(preset.placeholder),
        );

        let custom_sel = colors
            .selection_bg
            .as_deref()
            .and_then(parse_hex_rgba)
            .map(to_d2d);

        let row_hover_bg =
            custom_sel.unwrap_or_else(|| rgba(ar, ag, ab, preset.row_selected_alpha));
        let selection_bg = custom_sel
            .unwrap_or_else(|| rgba(ar, ag, ab, (preset.row_selected_alpha + 0.14).min(0.36)));

        let (divider, badge_bg, keycap_bg, keycap_border, panel_bg) = if preset.is_dark {
            (
                rgba(255, 255, 255, 0.07),
                rgba(255, 255, 255, 0.06),
                rgba(255, 255, 255, 0.075),
                rgba(255, 255, 255, 0.15),
                rgba(10, 12, 16, 0.58),
            )
        } else {
            (
                rgba(15, 23, 42, 0.08),
                rgba(15, 23, 42, 0.055),
                rgba(15, 23, 42, 0.065),
                rgba(15, 23, 42, 0.14),
                rgba(255, 255, 255, 0.68),
            )
        };

        Self {
            is_dark: preset.is_dark,
            bg_start,
            bg_end,
            border,
            divider,
            text_primary,
            text_secondary,
            text_placeholder,
            accent: rgba(ar, ag, ab, 1.0),
            selection_bg,
            row_hover_bg,
            badge_bg,
            badge_text: rgba(ar, ag, ab, 1.0),
            keycap_bg,
            keycap_border,
            panel_bg,
        }
    }
}

fn parse_bg_hex(hex: &str, default_alpha: f32) -> Option<D2D1_COLOR_F> {
    let parsed = parse_hex_rgba(hex)?;
    let has_explicit_alpha = hex.trim().strip_prefix('#').map(|s| s.len() == 8).unwrap_or(false);
    let alpha = if has_explicit_alpha {
        parsed.a
    } else {
        default_alpha
    };
    Some(rgba(parsed.r, parsed.g, parsed.b, alpha))
}

fn to_d2d(c: RgbaColor) -> D2D1_COLOR_F {
    rgba(c.r, c.g, c.b, c.a)
}

fn rgba(r: u8, g: u8, b: u8, a: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: f32::from(r) / 255.0,
        g: f32::from(g) / 255.0,
        b: f32::from(b) / 255.0,
        a,
    }
}

fn scale_alpha(mut c: D2D1_COLOR_F, fade: f32) -> D2D1_COLOR_F {
    c.a = (c.a * fade).clamp(0.0, 1.0);
    c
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
    stroke_style: Option<ID2D1StrokeStyle>,
    fmt_input: IDWriteTextFormat,
    fmt_title: IDWriteTextFormat,
    fmt_subtitle: IDWriteTextFormat,
    fmt_badge: IDWriteTextFormat,
    fmt_keycap: IDWriteTextFormat,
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

            let stroke_style = icons::create_lucide_stroke_style(&d2d_factory);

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
            let fmt_keycap = create_text_format(
                &dwrite_factory,
                "Segoe UI Variable",
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                11.0,
                DWRITE_TEXT_ALIGNMENT_CENTER,
            )?;
            let fmt_footer = create_text_format(
                &dwrite_factory,
                "Segoe UI Variable",
                DWRITE_FONT_WEIGHT_NORMAL,
                11.5,
                DWRITE_TEXT_ALIGNMENT_LEADING,
            )?;
            let fmt_mono = create_mono_panel_format(&dwrite_factory, "Cascadia Mono", 12.0)?;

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
                stroke_style,
                fmt_input,
                fmt_title,
                fmt_subtitle,
                fmt_badge,
                fmt_keycap,
                fmt_footer,
                fmt_mono,
                phys_width,
                phys_height,
                dpi,
                palette: Palette::from_theme(&ThemeConfig::default(), &HashMap::new()),
                icon_cache: HashMap::new(),
                logo_bitmap: None,
            };
            renderer.bind_swap_chain_bitmap()?;
            renderer.logo_bitmap = renderer.load_embedded_logo();
            Ok(renderer)
        }
    }

    pub fn apply_theme(
        &mut self,
        theme: &ThemeConfig,
        custom_themes: &HashMap<String, CustomThemeFile>,
    ) {
        self.palette = Palette::from_theme(theme, custom_themes);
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
            if let Ok(f) = create_text_format(
                &self.dwrite_factory,
                &theme.font_ui,
                DWRITE_FONT_WEIGHT_NORMAL,
                (theme.font_size - 4.0).clamp(10.0, 20.0),
                DWRITE_TEXT_ALIGNMENT_LEADING,
            ) {
                self.fmt_subtitle = f;
            }
            if let Ok(f) = create_text_format(
                &self.dwrite_factory,
                &theme.font_ui,
                DWRITE_FONT_WEIGHT_NORMAL,
                (theme.font_size - 4.5).clamp(10.0, 18.0),
                DWRITE_TEXT_ALIGNMENT_LEADING,
            ) {
                self.fmt_footer = f;
            }
            if let Ok(f) = create_text_format(
                &self.dwrite_factory,
                &theme.font_mono,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                10.5,
                DWRITE_TEXT_ALIGNMENT_CENTER,
            ) {
                self.fmt_badge = f;
            }
            if let Ok(f) = create_mono_panel_format(
                &self.dwrite_factory,
                &theme.font_mono,
                (theme.font_size - 4.0).clamp(10.5, 20.0),
            ) {
                self.fmt_mono = f;
            }
        }
    }

    /// Lightweight instant palette switch used for live `/theme` preview (zero font allocations).
    pub fn set_palette_mode(
        &mut self,
        theme: &ThemeConfig,
        mode_override: &str,
        custom_themes: &HashMap<String, CustomThemeFile>,
    ) {
        self.palette = Palette::from_theme_with_mode(theme, mode_override, custom_themes);
    }

    /// Converts a mouse click X coordinate (in logical DIPs) inside the search bar
    /// into a UTF-16 caret index using DirectWrite `HitTestPoint`.
    pub fn hit_test_input_caret(&self, state: &AppState, logical_x: f32, logical_w: f32) -> u32 {
        let input_str = state.input.text();
        if input_str.is_empty() {
            return 0;
        }
        let (text_left, text_right) = search_bar_text_bounds(logical_w, state);
        let text_w = (text_right - text_left).max(40.0);
        let sb_h = state.config.layout.search_bar_height;
        let rel_x = (logical_x - text_left).max(0.0);

        let wide: Vec<u16> = input_str.encode_utf16().collect();
        // SAFETY: DirectWrite CreateTextLayout + HitTestPoint on valid local buffers.
        unsafe {
            let Ok(layout) = self
                .dwrite_factory
                .CreateTextLayout(&wide, &self.fmt_input, text_w, sb_h)
            else {
                return wide.len() as u32;
            };
            let mut trailing = BOOL::default();
            let mut inside = BOOL::default();
            let mut metrics = DWRITE_HIT_TEST_METRICS::default();
            let _ = layout.HitTestPoint(
                rel_x,
                sb_h * 0.5,
                &mut trailing,
                &mut inside,
                &mut metrics,
            );
            metrics.textPosition + if trailing.as_bool() { metrics.length } else { 0 }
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
        let fade = state.fade_alpha.clamp(0.0, 1.0);

        // SAFETY: Direct2D BeginDraw..EndDraw and DXGI Present + DirectComposition Commit.
        unsafe {
            // Pre-load icons lazily ONLY for currently visible rows before BeginDraw.
            for item in state.visible_results() {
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
            ctx.Clear(Some(&D2D1_COLOR_F {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: 0.0,
            }));

            self.draw_background_and_border(logical_w, logical_h, fade)?;
            self.draw_search_bar(logical_w, state, fade)?;
            if let Some(ref panel) = state.output_panel {
                self.draw_output_panel(logical_w, state, panel, fade)?;
            } else {
                self.draw_results(logical_w, state, fade)?;
            }
            if footer_is_visible(state) {
                self.draw_footer(logical_w, logical_h, state, fade)?;
            }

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

    unsafe fn make_brush(
        &self,
        color: D2D1_COLOR_F,
        fade: f32,
    ) -> Result<ID2D1SolidColorBrush, String> {
        let faded = scale_alpha(color, fade);
        unsafe {
            self.d2d_context
                .CreateSolidColorBrush(&faded, None)
                .map_err(|e| format!("CreateSolidColorBrush failed: {e}"))
        }
    }

    unsafe fn draw_background_and_border(
        &self,
        width: f32,
        height: f32,
        fade: f32,
    ) -> Result<(), String> {
        unsafe {
            let ctx = &self.d2d_context;
            let full_rect = D2D_RECT_F {
                left: 0.0,
                top: 0.0,
                right: width,
                bottom: height,
            };

            if let Some(end_color) = self.palette.bg_end {
                let rt: ID2D1RenderTarget = ctx
                    .cast()
                    .map_err(|e| format!("Cast ID2D1RenderTarget failed: {e}"))?;
                let stops = [
                    D2D1_GRADIENT_STOP {
                        position: 0.0,
                        color: scale_alpha(self.palette.bg_start, fade),
                    },
                    D2D1_GRADIENT_STOP {
                        position: 1.0,
                        color: scale_alpha(end_color, fade),
                    },
                ];
                let stop_col = rt
                    .CreateGradientStopCollection(
                        &stops,
                        D2D1_GAMMA_2_2,
                        D2D1_EXTEND_MODE_CLAMP,
                    )
                    .map_err(|e| format!("CreateGradientStopCollection failed: {e}"))?;
                let props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                    startPoint: Vector2 { x: 0.0, y: 0.0 },
                    endPoint: Vector2 {
                        x: width,
                        y: height,
                    },
                };
                let grad_brush = ctx
                    .CreateLinearGradientBrush(&props, None, &stop_col)
                    .map_err(|e| format!("CreateLinearGradientBrush failed: {e}"))?;
                ctx.FillRectangle(&full_rect, &grad_brush);
            } else {
                let bg_brush = self.make_brush(self.palette.bg_start, fade)?;
                ctx.FillRectangle(&full_rect, &bg_brush);
            }

            // Crisp 1px specular glass border around the Windows 11 rounded window frame
            let border_brush = self.make_brush(self.palette.border, fade)?;
            let inner_border = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: 0.5,
                    top: 0.5,
                    right: (width - 0.5).max(1.0),
                    bottom: (height - 0.5).max(1.0),
                },
                radiusX: 8.0,
                radiusY: 8.0,
            };
            ctx.DrawRoundedRectangle(&inner_border, &border_brush, 1.0, None);
        }
        Ok(())
    }

    unsafe fn draw_search_bar(
        &self,
        width: f32,
        state: &AppState,
        fade: f32,
    ) -> Result<(), String> {
        unsafe {
            let ctx = &self.d2d_context;
            let sb_h = state.config.layout.search_bar_height;
            let pad_x = state.config.layout.padding_x;
            let accent_brush = self.make_brush(self.palette.accent, fade)?;

            // Optional Left FOUR brand logo (embedded 64x64 PNG)
            if state.config.layout.show_logo {
                let logo_size = 32.0;
                let logo_top = (sb_h - logo_size) * 0.5;
                let logo_rect = D2D_RECT_F {
                    left: pad_x,
                    top: logo_top,
                    right: pad_x + logo_size,
                    bottom: logo_top + logo_size,
                };
                if let Some(ref logo) = self.logo_bitmap {
                    ctx.DrawBitmap(
                        logo,
                        Some(&logo_rect),
                        fade,
                        D2D1_INTERPOLATION_MODE_LINEAR,
                        None,
                        None,
                    );
                } else {
                    let badge_rect = D2D1_ROUNDED_RECT {
                        rect: logo_rect,
                        radiusX: 8.0,
                        radiusY: 8.0,
                    };
                    let badge_bg = self.make_brush(self.palette.badge_bg, fade)?;
                    ctx.FillRoundedRectangle(&badge_rect, &badge_bg);
                    let glyph = to_wide_null("4");
                    ctx.DrawText(
                        &glyph[..glyph.len() - 1],
                        &self.fmt_badge,
                        &badge_rect.rect,
                        &accent_brush,
                        D2D1_DRAW_TEXT_OPTIONS_NONE,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );
                }
            }

            let mut chip_left = if state.config.layout.show_logo {
                pad_x + 42.0
            } else {
                pad_x + 4.0
            };

            if let Some(ref img) = state.attached_image {
                let chip_label = img.chip_label();
                let chip_w = 34.0 + (chip_label.len() as f32 * 7.2) + 12.0;
                let chip_h = 32.0;
                let chip_top = (sb_h - chip_h) * 0.5;
                let chip_rect = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: chip_left,
                        top: chip_top,
                        right: chip_left + chip_w,
                        bottom: chip_top + chip_h,
                    },
                    radiusX: 7.0,
                    radiusY: 7.0,
                };
                let chip_bg = self.make_brush(self.palette.selection_bg, fade)?;
                ctx.FillRoundedRectangle(&chip_rect, &chip_bg);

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
                        left: chip_left + 4.0,
                        top: chip_top + 4.0,
                        right: chip_left + 28.0,
                        bottom: chip_top + 28.0,
                    };
                    ctx.DrawBitmap(
                        &thumb_bmp,
                        Some(&thumb_rect),
                        fade,
                        D2D1_INTERPOLATION_MODE_LINEAR,
                        None,
                        None,
                    );
                }

                let label_w = to_wide_null(&chip_label);
                let label_brush = self.make_brush(self.palette.text_primary, fade)?;
                ctx.DrawText(
                    &label_w[..label_w.len() - 1],
                    &self.fmt_badge,
                    &D2D_RECT_F {
                        left: chip_left + 30.0,
                        top: chip_top,
                        right: chip_left + chip_w - 4.0,
                        bottom: chip_top + chip_h,
                    },
                    &label_brush,
                    D2D1_DRAW_TEXT_OPTIONS_NONE,
                    DWRITE_MEASURING_MODE_NATURAL,
                );

                chip_left += chip_w + 10.0;
            }

            let text_left = chip_left;
            let text_right = (width - pad_x - 2.0).max(text_left + 40.0);
            let text_w = (text_right - text_left).max(40.0);
            let caret_pad = ((sb_h - 26.0) * 0.5).max(10.0);

            let input_str = state.input.text();
            if input_str.is_empty() {
                let ph_str = if state.attached_image.is_some() {
                    "Image attached — /qr, /lens, /ocr, /save, /copy..."
                } else {
                    "Search apps, > cmd, = math, /help..."
                };
                let placeholder = to_wide_null(ph_str);
                let ph_brush = self.make_brush(self.palette.text_placeholder, fade)?;
                let rect = D2D_RECT_F {
                    left: text_left,
                    top: 0.0,
                    right: text_right,
                    bottom: sb_h,
                };
                ctx.DrawText(
                    &placeholder[..placeholder.len() - 1],
                    &self.fmt_input,
                    &rect,
                    &ph_brush,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    DWRITE_MEASURING_MODE_NATURAL,
                );

                if state.caret_visible {
                    let caret_rect = D2D1_ROUNDED_RECT {
                        rect: D2D_RECT_F {
                            left: text_left,
                            top: caret_pad,
                            right: text_left + 2.0,
                            bottom: sb_h - caret_pad,
                        },
                        radiusX: 1.0,
                        radiusY: 1.0,
                    };
                    ctx.FillRoundedRectangle(&caret_rect, &accent_brush);
                }
            } else {
                let wide: Vec<u16> = input_str.encode_utf16().collect();
                let layout: IDWriteTextLayout = self
                    .dwrite_factory
                    .CreateTextLayout(&wide, &self.fmt_input, text_w, sb_h)
                    .map_err(|e| format!("CreateTextLayout failed: {e}"))?;

                if let Some(sel) = state.input.selection_utf16() {
                    let x1 = hit_test_x(&layout, sel.start);
                    let x2 = hit_test_x(&layout, sel.end);
                    let sel_pad = ((sb_h - 32.0) * 0.5).max(8.0);
                    let sel_rect = D2D1_ROUNDED_RECT {
                        rect: D2D_RECT_F {
                            left: text_left + x1.min(x2),
                            top: sel_pad,
                            right: text_left + x1.max(x2),
                            bottom: sb_h - sel_pad,
                        },
                        radiusX: 5.0,
                        radiusY: 5.0,
                    };
                    let sel_brush = self.make_brush(self.palette.selection_bg, fade)?;
                    ctx.FillRoundedRectangle(&sel_rect, &sel_brush);
                }

                let text_brush = self.make_brush(self.palette.text_primary, fade)?;
                ctx.DrawTextLayout(
                    Vector2 {
                        x: text_left,
                        y: 0.0,
                    },
                    &layout,
                    &text_brush,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                );

                if state.caret_visible {
                    let caret_x = text_left + hit_test_x(&layout, state.input.caret_utf16_index());
                    let clamped_x = caret_x.min(text_right - 2.0);
                    let caret_rect = D2D1_ROUNDED_RECT {
                        rect: D2D_RECT_F {
                            left: clamped_x,
                            top: caret_pad,
                            right: clamped_x + 2.0,
                            bottom: sb_h - caret_pad,
                        },
                        radiusX: 1.0,
                        radiusY: 1.0,
                    };
                    ctx.FillRoundedRectangle(&caret_rect, &accent_brush);
                }
            }

            // Hairline divider ONLY when expanded below the search bar
            let has_below = state.output_panel.is_some() || !state.visible_results().is_empty();
            if has_below {
                let divider_brush = self.make_brush(self.palette.divider, fade)?;
                ctx.FillRectangle(
                    &D2D_RECT_F {
                        left: pad_x,
                        top: sb_h,
                        right: width - pad_x,
                        bottom: sb_h + 1.0,
                    },
                    &divider_brush,
                );
            }
        }
        Ok(())
    }

    /// Draws a modern rounded keycap pill right-aligned at `right_x` and returns the pill's left X.
    unsafe fn draw_keycap(
        &self,
        right_x: f32,
        center_y: f32,
        label: &str,
        fade: f32,
    ) -> Result<f32, String> {
        unsafe {
            let char_count = label.chars().count() as f32;
            let pill_w = (char_count * 7.0 + 13.0).max(24.0);
            let pill_h = 21.0;
            let left = right_x - pill_w;
            let top = center_y - pill_h * 0.5;
            let rr = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left,
                    top,
                    right: right_x,
                    bottom: top + pill_h,
                },
                radiusX: 5.5,
                radiusY: 5.5,
            };
            let bg = self.make_brush(self.palette.keycap_bg, fade)?;
            let border = self.make_brush(self.palette.keycap_border, fade)?;
            let text_brush = self.make_brush(self.palette.text_secondary, fade)?;

            self.d2d_context.FillRoundedRectangle(&rr, &bg);
            self.d2d_context
                .DrawRoundedRectangle(&rr, &border, 1.0, None);

            let wide = to_wide_null(label);
            self.d2d_context.DrawText(
                &wide[..wide.len() - 1],
                &self.fmt_keycap,
                &rr.rect,
                &text_brush,
                D2D1_DRAW_TEXT_OPTIONS_NONE,
                DWRITE_MEASURING_MODE_NATURAL,
            );
            Ok(left)
        }
    }

    /// Draws a live mini color-swatch preview tile (diagonal bg gradient + border + accent dot)
    /// for each theme row in the `/theme` picker.
    #[allow(clippy::too_many_arguments)]
    unsafe fn draw_theme_swatch(
        &self,
        theme_slug: &str,
        icon_left: f32,
        row_y: f32,
        row_h: f32,
        icon_sz: f32,
        state: &AppState,
        fade: f32,
    ) -> Result<(), String> {
        unsafe {
            let ctx = &self.d2d_context;
            let sw = Palette::from_theme_with_mode(
                &state.config.theme,
                theme_slug,
                &state.config.custom_themes,
            );
            let box_sz = (icon_sz + 4.0).min(row_h - 8.0);
            let bt = row_y + (row_h - box_sz) * 0.5;
            let bl = icon_left + (icon_sz - box_sz) * 0.5;
            let tile = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: bl,
                    top: bt,
                    right: bl + box_sz,
                    bottom: bt + box_sz,
                },
                radiusX: 8.0,
                radiusY: 8.0,
            };

            let mut c0 = sw.bg_start;
            c0.a = 0.96;
            if let Some(mut c1) = sw.bg_end {
                c1.a = 0.96;
                let rt: ID2D1RenderTarget = ctx
                    .cast()
                    .map_err(|e| format!("Cast ID2D1RenderTarget failed: {e}"))?;
                let stops = [
                    D2D1_GRADIENT_STOP {
                        position: 0.0,
                        color: scale_alpha(c0, fade),
                    },
                    D2D1_GRADIENT_STOP {
                        position: 1.0,
                        color: scale_alpha(c1, fade),
                    },
                ];
                let stop_col = rt
                    .CreateGradientStopCollection(&stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)
                    .map_err(|e| format!("Swatch stop collection failed: {e}"))?;
                let props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                    startPoint: Vector2 { x: bl, y: bt },
                    endPoint: Vector2 {
                        x: bl + box_sz,
                        y: bt + box_sz,
                    },
                };
                let grad = ctx
                    .CreateLinearGradientBrush(&props, None, &stop_col)
                    .map_err(|e| format!("Swatch gradient brush failed: {e}"))?;
                ctx.FillRoundedRectangle(&tile, &grad);
            } else {
                let bg_b = self.make_brush(c0, fade)?;
                ctx.FillRoundedRectangle(&tile, &bg_b);
            }

            let mut rim_col = sw.accent;
            rim_col.a = 0.52;
            let rim_brush = self.make_brush(rim_col, fade)?;
            ctx.DrawRoundedRectangle(&tile, &rim_brush, 1.2, None);

            // Accent color dot in center + subtle text-color ring
            let cx = bl + box_sz * 0.5;
            let cy = bt + box_sz * 0.5;
            let dot_r = (box_sz * 0.21).clamp(4.5, 7.5);
            let dot = D2D1_ELLIPSE {
                point: Vector2 { x: cx, y: cy },
                radiusX: dot_r,
                radiusY: dot_r,
            };
            let acc_brush = self.make_brush(sw.accent, fade)?;
            ctx.FillEllipse(&dot, &acc_brush);

            let mut ring_col = sw.text_primary;
            ring_col.a = 0.45;
            let ring_brush = self.make_brush(ring_col, fade)?;
            ctx.DrawEllipse(&dot, &ring_brush, 1.0, None);
        }
        Ok(())
    }

    unsafe fn draw_results(
        &self,
        width: f32,
        state: &AppState,
        fade: f32,
    ) -> Result<(), String> {
        let vis = state.visible_results();
        if vis.is_empty() {
            return Ok(());
        }
        unsafe {
            let ctx = &self.d2d_context;
            let sb_h = state.config.layout.search_bar_height;
            let row_h = state.config.layout.row_height;
            let pad_x = state.config.layout.padding_x;
            let icon_sz = state.config.layout.icon_size;
            let badge_mode = state.config.layout.badge_style.to_ascii_lowercase();

            let title_brush = self.make_brush(self.palette.text_primary, fade)?;
            let sub_brush = self.make_brush(self.palette.text_secondary, fade)?;
            let hover_brush = self.make_brush(self.palette.row_hover_bg, fade)?;
            let sel_border_brush = self.make_brush(
                rgba(
                    (self.palette.accent.r * 255.0) as u8,
                    (self.palette.accent.g * 255.0) as u8,
                    (self.palette.accent.b * 255.0) as u8,
                    if self.palette.is_dark { 0.28 } else { 0.22 },
                ),
                fade,
            )?;
            let accent_brush = self.make_brush(self.palette.accent, fade)?;
            let badge_bg = self.make_brush(self.palette.badge_bg, fade)?;
            let badge_text = self.make_brush(self.palette.badge_text, fade)?;

            let any_app_icon = vis
                .iter()
                .any(|it| matches!(it.icon, IconRef::App { .. }));

            let mut y = sb_h + 1.0 + LIST_PADDING_Y;

            for (vis_idx, item) in vis.iter().enumerate() {
                let abs_idx = state.scroll_offset + vis_idx;
                let is_selected = abs_idx == state.selected_index;
                let pill_margin = (pad_x - 6.0).max(6.0);

                if is_selected {
                    let row_pill = D2D1_ROUNDED_RECT {
                        rect: D2D_RECT_F {
                            left: pill_margin,
                            top: y + 1.5,
                            right: width - pill_margin,
                            bottom: y + row_h - 1.5,
                        },
                        radiusX: 9.0,
                        radiusY: 9.0,
                    };
                    ctx.FillRoundedRectangle(&row_pill, &hover_brush);
                    ctx.DrawRoundedRectangle(&row_pill, &sel_border_brush, 1.0, None);

                    // Sleek vertical accent bar on the left of the floating selection pill
                    let bar_pad = (row_h * 0.28).clamp(10.0, 16.0);
                    let indicator = D2D1_ROUNDED_RECT {
                        rect: D2D_RECT_F {
                            left: pill_margin + 4.0,
                            top: y + bar_pad,
                            right: pill_margin + 7.2,
                            bottom: y + row_h - bar_pad,
                        },
                        radiusX: 1.6,
                        radiusY: 1.6,
                    };
                    ctx.FillRoundedRectangle(&indicator, &accent_brush);
                }

                // Icon / Badge slot
                let icon_left = pill_margin + 14.0;
                let icon_top = y + (row_h - icon_sz) * 0.5;
                let icon_rect = D2D_RECT_F {
                    left: icon_left,
                    top: icon_top,
                    right: icon_left + icon_sz,
                    bottom: icon_top + icon_sz,
                };

                let mut drew_bitmap = false;
                if let IconRef::App { cache_key, .. } = &item.icon {
                    if let Some(Some(bitmap)) = self.icon_cache.get(cache_key) {
                        ctx.DrawBitmap(
                            bitmap,
                            Some(&icon_rect),
                            fade,
                            D2D1_INTERPOLATION_MODE_LINEAR,
                            None,
                            None,
                        );
                        drew_bitmap = true;
                    }
                }

                let text_x = if badge_mode == "none" && !any_app_icon {
                    pill_margin + 16.0
                } else {
                    if !drew_bitmap && badge_mode != "none" {
                        if let Some(theme_slug) = crate::app::extract_theme_slug(&item.id) {
                            self.draw_theme_swatch(
                                theme_slug,
                                icon_left,
                                y,
                                row_h,
                                icon_sz,
                                state,
                                fade,
                            )?;
                        } else {
                            let tag = match &item.icon {
                                IconRef::Builtin(label) => *label,
                                IconRef::App { .. } => "APP",
                                IconRef::None => "SPARK",
                            };

                            if badge_mode == "text" {
                                let pill_w = (icon_sz + 8.0).max(34.0);
                                let pill_h = (icon_sz + 2.0).min(row_h - 10.0);
                                let pt = y + (row_h - pill_h) * 0.5;
                                let icon_pill = D2D1_ROUNDED_RECT {
                                    rect: D2D_RECT_F {
                                        left: icon_left - 2.0,
                                        top: pt,
                                        right: icon_left - 2.0 + pill_w,
                                        bottom: pt + pill_h,
                                    },
                                    radiusX: 7.0,
                                    radiusY: 7.0,
                                };
                                ctx.FillRoundedRectangle(&icon_pill, &badge_bg);
                                let badge_w = to_wide_null(tag);
                                ctx.DrawText(
                                    &badge_w[..badge_w.len() - 1],
                                    &self.fmt_badge,
                                    &icon_pill.rect,
                                    &badge_text,
                                    D2D1_DRAW_TEXT_OPTIONS_NONE,
                                    DWRITE_MEASURING_MODE_NATURAL,
                                );
                            } else {
                                // Crisp native Direct2D Lucide vector icon inside a soft squircle container
                                let box_sz = (icon_sz + 4.0).min(row_h - 8.0);
                                let bt = y + (row_h - box_sz) * 0.5;
                                let bl = icon_left + (icon_sz - box_sz) * 0.5;
                                let container = D2D1_ROUNDED_RECT {
                                    rect: D2D_RECT_F {
                                        left: bl,
                                        top: bt,
                                        right: bl + box_sz,
                                        bottom: bt + box_sz,
                                    },
                                    radiusX: 8.0,
                                    radiusY: 8.0,
                                };
                                ctx.FillRoundedRectangle(&container, &badge_bg);

                                let inset = (box_sz * 0.19).clamp(4.5, 7.0);
                                let vec_bounds = D2D_RECT_F {
                                    left: bl + inset,
                                    top: bt + inset,
                                    right: bl + box_sz - inset,
                                    bottom: bt + box_sz - inset,
                                };
                                let icon_brush = if is_selected {
                                    &accent_brush
                                } else {
                                    &sub_brush
                                };
                                icons::draw_lucide_icon(
                                    ctx,
                                    tag,
                                    vec_bounds,
                                    icon_brush,
                                    self.stroke_style.as_ref(),
                                );
                            }
                        }
                    }
                    icon_left + icon_sz + 14.0
                };

                // Keycap pills on the right edge of the selected row
                let mut text_right = width - pill_margin - 14.0;
                if is_selected {
                    let cy = y + row_h * 0.5;
                    let left_enter = self.draw_keycap(text_right, cy, "↵", fade)?;
                    text_right = left_enter - 8.0;
                    if item.secondary.is_some() && width >= 540.0 {
                        let left_sec = self.draw_keycap(text_right + 2.0, cy, "⇧↵", fade)?;
                        text_right = left_sec - 8.0;
                    }
                }

                let text_box_w = (text_right - text_x).max(40.0);
                let content_h = 38.0_f32.min(row_h - 6.0);
                let content_top = y + (row_h - content_h) * 0.5;

                // Title with DirectWrite fuzzy-matched character highlighting (Bold + Accent color)
                let title_wide: Vec<u16> = item.title.encode_utf16().collect();
                let title_len = title_wide.len() as u32;
                if title_len > 0 {
                    let title_layout = self
                        .dwrite_factory
                        .CreateTextLayout(&title_wide, &self.fmt_title, text_box_w, 20.0)
                        .map_err(|e| format!("CreateTextLayout(title) failed: {e}"))?;

                    apply_match_highlights(&title_layout, &item.match_indices, title_len, &accent_brush);

                    ctx.DrawTextLayout(
                        Vector2 {
                            x: text_x,
                            y: content_top,
                        },
                        &title_layout,
                        &title_brush,
                        D2D1_DRAW_TEXT_OPTIONS_CLIP | D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
                    );
                }

                // Subtitle
                if !item.subtitle.is_empty() {
                    let sub_w = to_wide_null(&item.subtitle);
                    let sub_rect = D2D_RECT_F {
                        left: text_x,
                        top: content_top + 19.0,
                        right: text_right,
                        bottom: content_top + content_h + 2.0,
                    };
                    ctx.DrawText(
                        &sub_w[..sub_w.len() - 1],
                        &self.fmt_subtitle,
                        &sub_rect,
                        &sub_brush,
                        D2D1_DRAW_TEXT_OPTIONS_CLIP,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );
                }

                y += row_h;
            }

            // Minimal 3px rounded scrollbar thumb when total matches exceed viewport
            let total = state.results.len();
            if total > vis.len() {
                let track_top = sb_h + 1.0 + LIST_PADDING_Y + 4.0;
                let track_h = ((vis.len() as f32) * row_h - 8.0).max(24.0);
                let thumb_h = ((vis.len() as f32 / total as f32) * track_h).max(20.0);
                let max_off = (total - vis.len()).max(1) as f32;
                let ratio = (state.scroll_offset as f32 / max_off).clamp(0.0, 1.0);
                let thumb_top = track_top + ratio * (track_h - thumb_h);

                let mut sb_col = self.palette.text_secondary;
                sb_col.a *= 0.36;
                let thumb_brush = self.make_brush(sb_col, fade)?;
                let thumb = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: width - 6.5,
                        top: thumb_top,
                        right: width - 3.5,
                        bottom: thumb_top + thumb_h,
                    },
                    radiusX: 1.5,
                    radiusY: 1.5,
                };
                ctx.FillRoundedRectangle(&thumb, &thumb_brush);
            }
        }
        Ok(())
    }

    unsafe fn draw_output_panel(
        &self,
        width: f32,
        state: &AppState,
        panel: &crate::app::OutputPanel,
        fade: f32,
    ) -> Result<(), String> {
        unsafe {
            let ctx = &self.d2d_context;
            let sb_h = state.config.layout.search_bar_height;
            let pad_x = state.config.layout.padding_x;
            let top = sb_h + 1.0;

            let card = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: pad_x - 2.0,
                    top: top + 10.0,
                    right: width - (pad_x - 2.0),
                    bottom: top + OUTPUT_PANEL_HEIGHT - 10.0,
                },
                radiusX: 9.0,
                radiusY: 9.0,
            };
            let bg_brush = self.make_brush(self.palette.panel_bg, fade)?;
            let border_brush = self.make_brush(self.palette.divider, fade)?;
            let accent_brush = self.make_brush(self.palette.accent, fade)?;
            let text_brush = self.make_brush(self.palette.text_primary, fade)?;
            ctx.FillRoundedRectangle(&card, &bg_brush);
            ctx.DrawRoundedRectangle(&card, &border_brush, 1.0, None);

            // Keycap hints in top-right of panel header
            let header_cy = top + 27.0;
            let esc_left = self.draw_keycap(card.rect.right - 12.0, header_cy, "Esc", fade)?;
            let copy_left = self.draw_keycap(esc_left - 6.0, header_cy, "↵ Copy", fade)?;

            let title_w = to_wide_null(&panel.title);
            let title_rect = D2D_RECT_F {
                left: card.rect.left + 14.0,
                top: top + 15.0,
                right: (copy_left - 10.0).max(card.rect.left + 60.0),
                bottom: top + 39.0,
            };
            ctx.DrawText(
                &title_w[..title_w.len() - 1],
                &self.fmt_title,
                &title_rect,
                &accent_brush,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                DWRITE_MEASURING_MODE_NATURAL,
            );

            let visible_body: String = panel
                .body
                .lines()
                .skip(panel.scroll_line)
                .collect::<Vec<_>>()
                .join("\n");
            let body_w = to_wide_null(&visible_body);
            let body_rect = D2D_RECT_F {
                left: card.rect.left + 14.0,
                top: top + 44.0,
                right: card.rect.right - 16.0,
                bottom: top + OUTPUT_PANEL_HEIGHT - 18.0,
            };
            ctx.DrawText(
                &body_w[..body_w.len() - 1],
                &self.fmt_mono,
                &body_rect,
                &text_brush,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                DWRITE_MEASURING_MODE_NATURAL,
            );

            // Minimal 3px scrollbar thumb inside the output panel when scrollable
            let total_lines = panel.line_count();
            if total_lines > PANEL_VISIBLE_LINES {
                let track_top = top + 44.0;
                let track_h = (OUTPUT_PANEL_HEIGHT - 64.0).max(30.0);
                let ratio_h = (PANEL_VISIBLE_LINES as f32 / total_lines as f32).clamp(0.08, 0.9);
                let thumb_h = (track_h * ratio_h).max(18.0);
                let max_scroll = total_lines.saturating_sub(4).max(1) as f32;
                let scroll_ratio = (panel.scroll_line as f32 / max_scroll).clamp(0.0, 1.0);
                let thumb_top = track_top + scroll_ratio * (track_h - thumb_h);

                let mut sb_col = self.palette.text_secondary;
                sb_col.a *= 0.38;
                let thumb_brush = self.make_brush(sb_col, fade)?;
                let thumb = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: card.rect.right - 7.0,
                        top: thumb_top,
                        right: card.rect.right - 4.0,
                        bottom: thumb_top + thumb_h,
                    },
                    radiusX: 1.5,
                    radiusY: 1.5,
                };
                ctx.FillRoundedRectangle(&thumb, &thumb_brush);
            }
        }
        Ok(())
    }

    unsafe fn draw_footer(
        &self,
        width: f32,
        height: f32,
        state: &AppState,
        fade: f32,
    ) -> Result<(), String> {
        unsafe {
            let ctx = &self.d2d_context;
            let pad_x = state.config.layout.padding_x;
            let top = height - FOOTER_HEIGHT;

            let divider_brush = self.make_brush(self.palette.divider, fade)?;
            ctx.FillRectangle(
                &D2D_RECT_F {
                    left: pad_x,
                    top,
                    right: width - pad_x,
                    bottom: top + 1.0,
                },
                &divider_brush,
            );

            let (footer_text, is_error) = if let Some(err) = state.config_error.as_deref() {
                (err.to_string(), true)
            } else if let Some(msg) = state.status_message.as_deref() {
                (msg.to_string(), false)
            } else if state.output_panel.is_some() {
                (
                    "↑↓ / Wheel Scroll · Enter Copy Output · Esc Close".to_string(),
                    false,
                )
            } else if let Some(item) = state.selected_result() {
                (build_item_key_hints(item), false)
            } else {
                (
                    "↓ Browse Apps · / Commands · > Shell · = Math · /plugins · /help".to_string(),
                    false,
                )
            };
            let wide = to_wide_null(&footer_text);
            let brush = if is_error {
                self.make_brush(rgba(255, 110, 110, 1.0), fade)?
            } else {
                self.make_brush(self.palette.text_secondary, fade)?
            };
            ctx.DrawText(
                &wide[..wide.len() - 1],
                &self.fmt_footer,
                &D2D_RECT_F {
                    left: pad_x,
                    top: top + 1.0,
                    right: width - pad_x,
                    bottom: height,
                },
                &brush,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                DWRITE_MEASURING_MODE_NATURAL,
            );
        }
        Ok(())
    }
}

/// Formats a concise footer key-hints string for the currently selected `ResultItem`.
pub fn build_item_key_hints(item: &crate::core::ResultItem) -> String {
    let mut parts: Vec<String> = Vec::new();

    if let Some(p_label) = item
        .primary_hint
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .or_else(|| default_action_label(&item.primary))
    {
        parts.push(format!("Enter {p_label}"));
    }

    if let Some(ref sec) = item.secondary {
        if let Some(s_label) = item
            .secondary_hint
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .or_else(|| default_action_label(sec))
        {
            parts.push(format!("Shift+Enter {s_label}"));
        }
    }

    if item.elevated.is_some() {
        parts.push("Ctrl+Shift+Enter Admin".to_string());
    }

    parts.push("Ctrl+Enter Help".to_string());
    parts.join("  ·  ")
}

fn default_action_label(action: &crate::core::Action) -> Option<&'static str> {
    use crate::core::{Action, MediaAction};
    match action {
        Action::NoOp => None,
        Action::CopyText(_) => Some("Copy"),
        Action::PasteText(_) => Some("Auto-Paste"),
        Action::ShowPanel { .. } => Some("View"),
        Action::ShowToast(_) => Some("Run"),
        Action::RunPluginExec { .. } => Some("Run"),
        Action::OpenUrl(_) => Some("Open URL"),
        Action::LaunchTarget { elevated: true, .. } => Some("Run Admin"),
        Action::LaunchTarget {
            elevated: false, ..
        } => Some("Open"),
        Action::OpenContainingFolder(_) => Some("Open Folder"),
        Action::RunShell {
            inline: true, ..
        } => Some("Run Inline"),
        Action::RunShell {
            elevated: true, ..
        } => Some("Admin Terminal"),
        Action::RunShell { .. } => Some("Terminal"),
        Action::KillProcess { .. } => Some("Terminate"),
        Action::MediaControl { command, .. } => Some(match command {
            MediaAction::TogglePlayPause => "Play/Pause",
            MediaAction::Play => "Play",
            MediaAction::Pause => "Pause",
            MediaAction::Next => "Next Track",
            MediaAction::Prev => "Prev Track",
        }),
        Action::ConnectWifi { .. } => Some("Connect Wi-Fi"),
        Action::Custom {
            provider: "fill_input",
            ..
        } => Some("Select"),
        Action::Custom { .. } => Some("Run"),
    }
}

/// Coalesces contiguous UTF-16 match indices into runs and applies Bold + Accent brush on `layout`.
unsafe fn apply_match_highlights(
    layout: &IDWriteTextLayout,
    indices: &[u32],
    max_utf16_len: u32,
    accent_brush: &ID2D1SolidColorBrush,
) {
    if indices.is_empty() || max_utf16_len == 0 {
        return;
    }
    let mut i = 0;
    while i < indices.len() {
        let start = indices[i];
        if start >= max_utf16_len {
            break;
        }
        let mut end = start + 1;
        while i + 1 < indices.len() && indices[i + 1] == end && end < max_utf16_len {
            i += 1;
            end += 1;
        }
        let range = DWRITE_TEXT_RANGE {
            startPosition: start,
            length: end - start,
        };
        unsafe {
            let _ = layout.SetFontWeight(DWRITE_FONT_WEIGHT_BOLD, range);
            let _ = layout.SetDrawingEffect(accent_brush, range);
        }
        i += 1;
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
            if let Ok(adapter) = factory6
                .EnumAdapterByGpuPreference::<IDXGIAdapter1>(0, DXGI_GPU_PREFERENCE_MINIMUM_POWER)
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

unsafe fn create_mono_panel_format(
    factory: &IDWriteFactory,
    font_name: &str,
    size: f32,
) -> Result<IDWriteTextFormat, String> {
    let font_w = to_wide_null(font_name);
    let locale_w = to_wide_null("en-us");
    unsafe {
        let fmt = factory
            .CreateTextFormat(
                PCWSTR(font_w.as_ptr()),
                None,
                DWRITE_FONT_WEIGHT_NORMAL,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                size,
                PCWSTR(locale_w.as_ptr()),
            )
            .map_err(|e| format!("CreateTextFormat({font_name}) failed: {e}"))?;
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
