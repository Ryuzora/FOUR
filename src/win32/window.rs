//! Hidden Win32 launcher window, event-driven `GetMessageW` loop, multi-monitor
//! cursor placement, Windows 11 Mica backdrop, Direct2D rendering, and keyboard input.

use std::cell::RefCell;
use std::ffi::c_void;
use std::mem::size_of;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DWM_SYSTEMBACKDROP_TYPE, DWM_WINDOW_CORNER_PREFERENCE, DWMWA_SYSTEMBACKDROP_TYPE,
    DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE, DWMSBT_MAINWINDOW, DWMSBT_NONE,
    DWMSBT_TRANSIENTWINDOW, DWMWCP_ROUND, DwmExtendFrameIntoClientArea, DwmSetWindowAttribute,
};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint, ValidateRect,
};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::MARGINS;
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForMonitor, MDT_EFFECTIVE_DPI,
    SetProcessDpiAwarenessContext,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, VK_BACK, VK_CONTROL, VK_DELETE, VK_DOWN, VK_END, VK_ESCAPE, VK_HOME, VK_LEFT,
    VK_NEXT, VK_PRIOR, VK_RETURN, VK_RIGHT, VK_SHIFT, VK_TAB, VK_UP,
};
use windows::Win32::UI::WindowsAndMessaging::{
    BringWindowToTop, CreateWindowExW, DefWindowProcW, DispatchMessageW, GetCursorPos,
    GetMessageW, HWND_TOPMOST, IDC_ARROW, KillTimer, LoadCursorW, MSG, PostQuitMessage,
    RegisterClassExW, SW_HIDE, SW_SHOW, SWP_NOACTIVATE, SWP_NOMOVE, SetForegroundWindow, SetTimer,
    SetWindowPos, ShowWindow, TranslateMessage, WA_INACTIVE, WM_ACTIVATE, WM_CHAR, WM_COMMAND,
    WM_DESTROY, WM_HOTKEY, WM_KEYDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_PAINT,
    WM_RBUTTONUP, WM_TIMER, WNDCLASSEXW, WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_POPUP,
};
use windows::core::PCWSTR;

use crate::app::{AppState, KillCandidate, MediaCardSession, OutputPanel};
use crate::config::{self, FourConfig};
use crate::core::command_args::CommandArgs;
use crate::core::{Action, MediaAction};
use crate::indexing;
use crate::indexing::watcher::SharedAppIndex;
use crate::logger;
use crate::plugins::{self, PluginActionOutcome, SharedPluginAction, SharedPluginResults};
use crate::providers::commands;
use crate::providers::files::{FileSearchWorker, SharedFileResults};
use crate::providers::image_ops::{
    self, AttachedImage, ImageOpResult, SharedImageOpResult,
};
use crate::updater::{self, SharedUpdateOutcome, UpdateOutcome};

use super::media_winrt::{self, MediaCommand, SharedMediaSessions};
use super::process_exec::SharedInlineOutput;
use super::renderer::{self, Renderer};
use super::system_ctrl::{self, LevelChange, SharedSysStatus, ToggleTarget};
use super::wifi::{self, WifiCredentials};
use super::{
    WM_APP_CONFIG_CHANGED, WM_APP_FILES_READY, WM_APP_IMAGE_OP_READY, WM_APP_INDEX_UPDATED,
    WM_APP_MEDIA_READY, WM_APP_OUTPUT_READY, WM_APP_PLUGIN_ACTION_READY, WM_APP_PLUGIN_READY,
    WM_APP_SHOW, WM_APP_SYS_STATUS, WM_APP_TRAY, WM_APP_UPDATE_READY, autostart, clipboard,
    eco_qos, hotkey, process_exec, single_instance, to_wide_null, tray,
};

pub const WINDOW_CLASS_NAME: &str = "FOUR_Launcher_Window";
const TIMER_CARET_BLINK: usize = 1;
const TIMER_FADE_IN: usize = 2;
const CARET_BLINK_MS: u32 = 530;
const FADE_TICK_MS: u32 = 16;

struct UiRuntime {
    state: AppState,
    renderer: Option<Renderer>,
    shared_index: SharedAppIndex,
    shared_output: SharedInlineOutput,
    shared_files: SharedFileResults,
    shared_media: SharedMediaSessions,
    shared_image_op: SharedImageOpResult,
    shared_update: SharedUpdateOutcome,
    shared_sys: SharedSysStatus,
    shared_plugin_results: SharedPluginResults,
    shared_plugin_action: SharedPluginAction,
    file_worker: FileSearchWorker,
    current_dpi: f32,
    anchor_x: i32,
    anchor_y: i32,
    last_mouse_phys: (i16, i16),
    applied_mode: String,
    applied_dwm_dark: Option<bool>,
}

thread_local! {
    static UI: RefCell<Option<UiRuntime>> = const { RefCell::new(None) };
}

/// Runs the FOUR launcher message loop until the user quits via the tray menu.
pub fn run(initial_config: FourConfig, initial_error: Option<String>) -> Result<(), String> {
    // 1. Single-instance check: wake existing window and exit if already running.
    let Some(_instance_guard) = single_instance::acquire_or_wake_existing(WINDOW_CLASS_NAME) else {
        logger::info("Existing FOUR instance detected; woke it and exiting.");
        return Ok(());
    };

    // 2. Initialize COM (STA) for UI thread and enable Per-Monitor DPI Awareness V2.
    // SAFETY: Standard Win32 UI thread initialization.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }

    let hotkey_str = initial_config.general.hotkey.clone();
    let parsed_hotkey = hotkey::HotkeySpec::parse(&hotkey_str)?;

    // 3. Create hidden borderless window with WS_EX_NOREDIRECTIONBITMAP for DirectComposition.
    let hwnd = create_hidden_window(initial_config.window.width as i32)?;
    apply_win11_styling(hwnd, &initial_config.theme, &initial_config.custom_themes);

    // 4. Load cached app index (< 1 ms) and initialize Direct2D + DirectComposition renderer.
    let mut state = AppState::default();
    state.apply_config(initial_config.clone());
    state.config_error = initial_error;
    if let Some(cached_apps) = indexing::load_cache(&indexing::cache_file_path()) {
        logger::info(&format!("Loaded {} apps from postcard cache.", cached_apps.len()));
        state.set_apps(cached_apps);
    }

    let shared_index: SharedAppIndex = Arc::new(Mutex::new(None));
    let shared_output: SharedInlineOutput = Arc::new(Mutex::new(None));
    let shared_files: SharedFileResults = Arc::new(Mutex::new(None));
    let shared_media: SharedMediaSessions = Arc::new(Mutex::new(None));
    let shared_image_op: SharedImageOpResult = Arc::new(Mutex::new(None));
    let shared_update: SharedUpdateOutcome = Arc::new(Mutex::new(None));
    let shared_sys: SharedSysStatus = Arc::new(Mutex::new(None));
    let shared_plugin_results: SharedPluginResults = Arc::new(Mutex::new(None));
    let shared_plugin_action: SharedPluginAction = Arc::new(Mutex::new(None));
    let file_worker = FileSearchWorker::spawn(hwnd.0 as isize, Arc::clone(&shared_files));
    let init_w = state.config.window.width.round() as u32;
    let init_h = renderer::desired_logical_height(&state).round() as u32;
    let mut d2d = Renderer::new(hwnd, init_w, init_h, 96.0)?;
    d2d.apply_theme(&state.config.theme, &state.config.custom_themes);

    UI.with(|slot| {
        *slot.borrow_mut() = Some(UiRuntime {
            state,
            renderer: Some(d2d),
            shared_index: Arc::clone(&shared_index),
            shared_output: Arc::clone(&shared_output),
            shared_files: Arc::clone(&shared_files),
            shared_media: Arc::clone(&shared_media),
            shared_image_op: Arc::clone(&shared_image_op),
            shared_update: Arc::clone(&shared_update),
            shared_sys: Arc::clone(&shared_sys),
            shared_plugin_results: Arc::clone(&shared_plugin_results),
            shared_plugin_action: Arc::clone(&shared_plugin_action),
            file_worker,
            current_dpi: 96.0,
            anchor_x: 300,
            anchor_y: 200,
            last_mouse_phys: (-1, -1),
            applied_mode: String::new(),
            applied_dwm_dark: None,
        });
    });

    // 4b. Start kernel ReadDirectoryChangesW watchers (apps + config.toml, 0 idle CPU).
    let _app_watcher = indexing::watcher::start_app_watcher(hwnd.0 as isize, shared_index);
    let _config_watcher = config::start_config_watcher(hwnd.0 as isize);

    // 5. Register global hotkey (`RegisterHotKey` — zero polling, no keyboard hook).
    if let Err(err) = hotkey::register(hwnd, hotkey::HOTKEY_ID_TOGGLE, parsed_hotkey) {
        logger::error(&err);
        return Err(err);
    }

    // 6. Add system tray icon.
    let tooltip = format!("FOUR Launcher ({hotkey_str})");
    if let Err(err) = tray::add_icon(hwnd, &tooltip) {
        hotkey::unregister(hwnd, hotkey::HOTKEY_ID_TOGGLE);
        logger::error(&err);
        return Err(err);
    }

    // 7. Start hidden with EcoQoS ON and zero timers -> 0 idle CPU.
    eco_qos::set_efficiency_mode(true);
    logger::info(&format!(
        "FOUR hidden and ready (Direct2D + Mica, hotkey: {hotkey_str}, EcoQoS ON)."
    ));

    // 8. Pure event-driven blocking message loop (sleeps in kernel when idle).
    let mut msg = MSG::default();
    loop {
        // SAFETY: `GetMessageW` blocks until a message arrives; returns 0 on WM_QUIT, -1 on error.
        let status = unsafe { GetMessageW(&mut msg, None, 0, 0) };
        if status.0 <= 0 {
            break;
        }
        // SAFETY: Standard Win32 message dispatch.
        unsafe {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }

    // 9. Clean shutdown.
    hotkey::unregister(hwnd, hotkey::HOTKEY_ID_TOGGLE);
    tray::remove_icon(hwnd);
    UI.with(|slot| {
        *slot.borrow_mut() = None;
    });
    // SAFETY: Matches CoInitializeEx above.
    unsafe {
        CoUninitialize();
    }
    logger::info("FOUR exited cleanly.");
    Ok(())
}

fn create_hidden_window(width: i32) -> Result<HWND, String> {
    let class_wide = to_wide_null(WINDOW_CLASS_NAME);
    let title_wide = to_wide_null("FOUR");

    // SAFETY: Standard Win32 class registration and hidden window creation.
    unsafe {
        let hinstance = GetModuleHandleW(None).map_err(|e| format!("GetModuleHandleW: {e}"))?;
        let cursor = LoadCursorW(None, IDC_ARROW).ok().unwrap_or_default();

        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(wnd_proc),
            hInstance: hinstance.into(),
            hCursor: cursor,
            lpszClassName: PCWSTR(class_wide.as_ptr()),
            ..Default::default()
        };

        if RegisterClassExW(&wc) == 0 {
            return Err("RegisterClassExW failed".to_string());
        }

        CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOREDIRECTIONBITMAP,
            PCWSTR(class_wide.as_ptr()),
            PCWSTR(title_wide.as_ptr()),
            WS_POPUP,
            0,
            0,
            width,
            100,
            None,
            None,
            Some(hinstance.into()),
            None,
        )
        .map_err(|e| format!("CreateWindowExW failed: {e}"))
    }
}

/// Applies Windows 11 rounded corners, immersive dark/light mode, and Mica/Acrylic/Solid backdrop.
fn apply_win11_styling(
    hwnd: HWND,
    theme: &config::schema::ThemeConfig,
    custom_themes: &std::collections::HashMap<String, config::schema::CustomThemeFile>,
) {
    let is_dark = config::schema::resolve_is_dark(
        &theme.mode,
        custom_themes,
        autostart::is_system_dark_mode(),
    );
    let backdrop: DWM_SYSTEMBACKDROP_TYPE = match theme.backdrop.to_ascii_lowercase().as_str() {
        "acrylic" => DWMSBT_TRANSIENTWINDOW,
        "solid" | "none" => DWMSBT_NONE,
        _ => DWMSBT_MAINWINDOW, // Mica
    };

    // SAFETY: Standard DWM attribute configuration for Windows 11 borderless windows.
    unsafe {
        let margins = MARGINS {
            cxLeftWidth: -1,
            cxRightWidth: -1,
            cyTopHeight: -1,
            cyBottomHeight: -1,
        };
        let _ = DwmExtendFrameIntoClientArea(hwnd, &margins);

        let corner: DWM_WINDOW_CORNER_PREFERENCE = DWMWCP_ROUND;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            (&corner as *const DWM_WINDOW_CORNER_PREFERENCE).cast::<c_void>(),
            size_of::<DWM_WINDOW_CORNER_PREFERENCE>() as u32,
        );

        let dark_mode: i32 = if is_dark { 1 } else { 0 };
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            (&dark_mode as *const i32).cast::<c_void>(),
            size_of::<i32>() as u32,
        );

        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_SYSTEMBACKDROP_TYPE,
            (&backdrop as *const DWM_SYSTEMBACKDROP_TYPE).cast::<c_void>(),
            size_of::<DWM_SYSTEMBACKDROP_TYPE>() as u32,
        );
    }
}

fn set_dwm_dark_mode(hwnd: HWND, is_dark: bool) {
    let dark_mode: i32 = if is_dark { 1 } else { 0 };
    // SAFETY: Updates DWM immersive dark/light attribute when live-previewing across dark/light themes.
    unsafe {
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            (&dark_mode as *const i32).cast::<c_void>(),
            size_of::<i32>() as u32,
        );
    }
}

fn show_window(hwnd: HWND) {
    let t0 = Instant::now();
    eco_qos::set_efficiency_mode(false);

    UI.with(|slot| {
        let mut borrow = slot.borrow_mut();
        let Some(rt) = borrow.as_mut() else { return };

        rt.state.on_show();
        rt.last_mouse_phys = (-1, -1);

        // Compute monitor & DPI where the mouse cursor currently is.
        let logical_w = rt.state.config.window.width;
        let (x, y, dpi) = compute_cursor_monitor_origin(
            logical_w,
            &rt.state.config.window.position,
            rt.state.config.layout.top_offset_percent,
        );
        rt.anchor_x = x;
        rt.anchor_y = y;
        rt.current_dpi = dpi;

        let scale = dpi / 96.0;
        let phys_w = (logical_w * scale).round() as i32;
        let phys_h = (renderer::desired_logical_height(&rt.state) * scale).round() as i32;

        // SAFETY: Position and show window, then start caret timer (and optional 80 ms fade-in timer).
        unsafe {
            let _ = SetWindowPos(hwnd, Some(HWND_TOPMOST), x, y, phys_w, phys_h, SWP_NOACTIVATE);
            let _ = ShowWindow(hwnd, SW_SHOW);
            let _ = BringWindowToTop(hwnd);
            let _ = SetForegroundWindow(hwnd);
            let _ = SetTimer(Some(hwnd), TIMER_CARET_BLINK, CARET_BLINK_MS, None);
            if rt.state.fade_alpha < 0.999 {
                let _ = SetTimer(Some(hwnd), TIMER_FADE_IN, FADE_TICK_MS, None);
            }
        }

        render_now(rt, phys_w as u32, phys_h as u32);
    });

    logger::info(&format!(
        "Window shown & rendered in {:.2} ms",
        t0.elapsed().as_micros() as f64 / 1000.0
    ));
}

fn hide_window(hwnd: HWND) {
    let mut should_hide = false;
    UI.with(|slot| {
        if let Ok(mut borrow) = slot.try_borrow_mut() {
            if let Some(rt) = borrow.as_mut() {
                if rt.state.visible {
                    rt.file_worker.cancel();
                    rt.state.on_hide();
                    sync_effective_theme(hwnd, rt);
                    should_hide = true;
                }
            }
        }
    });

    if !should_hide {
        return;
    }

    // SAFETY: Destroy ALL timers BEFORE hiding so zero timers exist while hidden (0% idle CPU)!
    unsafe {
        let _ = KillTimer(Some(hwnd), TIMER_CARET_BLINK);
        let _ = KillTimer(Some(hwnd), TIMER_FADE_IN);
        let _ = ShowWindow(hwnd, SW_HIDE);
    }
    eco_qos::set_efficiency_mode(true);
}

fn toggle_window(hwnd: HWND) {
    let visible = UI.with(|slot| {
        slot.borrow()
            .as_ref()
            .map(|rt| rt.state.visible)
            .unwrap_or(false)
    });
    if visible {
        hide_window(hwnd);
    } else {
        show_window(hwnd);
    }
}

fn resize_and_redraw(hwnd: HWND, rt: &mut UiRuntime) {
    let scale = rt.current_dpi / 96.0;
    let phys_w = (rt.state.config.window.width * scale).round() as i32;
    let phys_h = (renderer::desired_logical_height(&rt.state) * scale).round() as i32;

    // SAFETY: Resizes the visible launcher height to match result count without stealing focus.
    unsafe {
        let _ = SetWindowPos(
            hwnd,
            Some(HWND_TOPMOST),
            0,
            0,
            phys_w,
            phys_h,
            SWP_NOMOVE | SWP_NOACTIVATE,
        );
    }

    render_now(rt, phys_w as u32, phys_h as u32);
}

fn sync_effective_theme(hwnd: HWND, rt: &mut UiRuntime) {
    let eff_mode = rt.state.effective_theme_mode().trim().to_ascii_lowercase();
    if rt.applied_mode != eff_mode {
        let is_dark = config::schema::resolve_is_dark(
            &eff_mode,
            &rt.state.config.custom_themes,
            autostart::is_system_dark_mode(),
        );
        if rt.applied_dwm_dark != Some(is_dark) {
            set_dwm_dark_mode(hwnd, is_dark);
            rt.applied_dwm_dark = Some(is_dark);
        }
        if let Some(ref mut r) = rt.renderer {
            r.set_palette_mode(
                &rt.state.config.theme,
                &eff_mode,
                &rt.state.config.custom_themes,
            );
        }
        rt.applied_mode = eff_mode;
    }
}

fn render_now(rt: &mut UiRuntime, phys_w: u32, phys_h: u32) {
    if let Some(hwnd) = rt.renderer.as_ref().map(Renderer::hwnd) {
        sync_effective_theme(hwnd, rt);
    }
    let Some(ref mut r) = rt.renderer else { return };
    if let Err(err) = r.resize(phys_w, phys_h, rt.current_dpi) {
        logger::error(&err);
        return;
    }
    match r.render(&rt.state) {
        Ok(false) => {}
        Ok(true) => {
            // Device lost (D2DERR_RECREATE_TARGET) — recreate cleanly.
            let hwnd = r.hwnd();
            rt.applied_mode.clear();
            rt.renderer = Renderer::new(hwnd, phys_w, phys_h, rt.current_dpi).ok();
            if let Some(ref mut rebuilt) = rt.renderer {
                rebuilt.apply_theme(&rt.state.config.theme, &rt.state.config.custom_themes);
                let eff_mode = rt.state.effective_theme_mode().trim().to_ascii_lowercase();
                rebuilt.set_palette_mode(
                    &rt.state.config.theme,
                    &eff_mode,
                    &rt.state.config.custom_themes,
                );
                rt.applied_mode = eff_mode;
                let _ = rebuilt.render(&rt.state);
            }
        }
        Err(err) => logger::error(&err),
    }
}

fn compute_cursor_monitor_origin(
    logical_w: f32,
    position: &str,
    top_offset_percent: u32,
) -> (i32, i32, f32) {
    // SAFETY: Queries cursor position, monitor work area, and monitor effective DPI.
    unsafe {
        let mut cursor = POINT::default();
        if position == "cursor_top_third" {
            let _ = GetCursorPos(&mut cursor);
        }

        let monitor = MonitorFromPoint(cursor, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };

        if GetMonitorInfoW(monitor, &mut mi).as_bool() {
            let mut dpi_x: u32 = 96;
            let mut dpi_y: u32 = 96;
            let _ = GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y);

            let dpi = dpi_x as f32;
            let scale = dpi / 96.0;
            let w = (logical_w * scale).round() as i32;

            let work = mi.rcWork;
            let work_w = work.right - work.left;
            let work_h = work.bottom - work.top;

            let x = work.left + (work_w - w) / 2;
            let y = if position == "primary_center" {
                work.top + (work_h / 3)
            } else {
                let pct = i64::from(top_offset_percent.clamp(5, 65));
                work.top + ((i64::from(work_h) * pct) / 100) as i32
            };
            (x, y, dpi)
        } else {
            (300, 200, 96.0)
        }
    }
}

fn key_down(vk: u16) -> bool {
    // SAFETY: High bit of GetKeyState indicates the key is currently pressed.
    unsafe { (GetKeyState(i32::from(vk)) as u16 & 0x8000) != 0 }
}

fn reset_caret_timer(hwnd: HWND) {
    // SAFETY: Resets blink phase so caret stays solid immediately after typing or moving.
    unsafe {
        let _ = SetTimer(Some(hwnd), TIMER_CARET_BLINK, CARET_BLINK_MS, None);
    }
}

fn handle_keydown(hwnd: HWND, vk: u16) {
    let ctrl = key_down(VK_CONTROL.0);
    let shift = key_down(VK_SHIFT.0);

    if vk == VK_ESCAPE.0 {
        let handled_without_hide = UI.with(|slot| {
            let mut b = slot.borrow_mut();
            let Some(rt) = b.as_mut() else { return false };
            if rt.state.output_panel.is_some() {
                rt.state.output_panel = None;
                rt.state.status_message = None;
                resize_and_redraw(hwnd, rt);
                reset_caret_timer(hwnd);
                true
            } else if !rt.state.input.text().is_empty() {
                rt.state.input.clear();
                rt.state.on_input_changed();
                resize_and_redraw(hwnd, rt);
                reset_caret_timer(hwnd);
                true
            } else if rt.state.attached_image.is_some() {
                rt.state.set_attached_image(None);
                resize_and_redraw(hwnd, rt);
                reset_caret_timer(hwnd);
                true
            } else {
                false
            }
        });
        if !handled_without_hide {
            hide_window(hwnd);
        }
        return;
    }

    if vk == VK_RETURN.0 {
        // Extract the chosen action first and DROP the RefCell borrow before calling
        // ShellExecuteW / UAC / OS APIs (which can pump nested Win32 messages like WM_TIMER/WM_ACTIVATE).
        let panel_copy = UI.with(|slot| {
            let mut b = slot.borrow_mut();
            let rt = b.as_mut()?;
            let panel = rt.state.output_panel.clone()?;
            rt.state.status_message = Some("Copied output to clipboard.".to_string());
            resize_and_redraw(hwnd, rt);
            reset_caret_timer(hwnd);
            Some(panel.body)
        });
        if let Some(body) = panel_copy {
            clipboard::set_text(hwnd, &body);
            return;
        }

        // Ctrl+Enter (without Shift): always show Description / Help for the selected item!
        if ctrl && !shift {
            UI.with(|slot| {
                if let Ok(mut b) = slot.try_borrow_mut() {
                    if let Some(rt) = b.as_mut() {
                        if let Some(item) = rt.state.selected_result().cloned() {
                            let keys = renderer::build_item_key_hints(&item);
                            let body = match item.help_text.as_deref() {
                                Some(h) if !h.trim().is_empty() => {
                                    format!("{}\n\nKeys: {keys}", h.trim())
                                }
                                _ => format!("{}\n\nKeys: {keys}", item.subtitle),
                            };
                            rt.state.output_panel = Some(OutputPanel::new(
                                format!("Help — {}", item.title),
                                body,
                            ));
                            resize_and_redraw(hwnd, rt);
                            reset_caret_timer(hwnd);
                        }
                    }
                }
            });
            return;
        }

        let chosen = UI.with(|slot| {
            let b = slot.borrow();
            let rt = b.as_ref()?;
            select_item_action(rt.state.selected_result()?, ctrl, shift)
        });

        if let Some((item_id, action)) = chosen {
            finish_detached_action(hwnd, &item_id, &action);
        }
        return;
    }

    UI.with(|slot| {
        let mut borrow = slot.borrow_mut();
        let Some(rt) = borrow.as_mut() else { return };

        let mut dirty = false;

        match vk {
            v if v == VK_BACK.0 => {
                if rt.state.input.text().is_empty() && rt.state.attached_image.is_some() {
                    rt.state.set_attached_image(None);
                    dirty = true;
                } else {
                    dirty = if ctrl {
                        rt.state.input.delete_word_backward()
                    } else {
                        rt.state.input.backspace()
                    };
                    if dirty {
                        rt.state.on_input_changed();
                    }
                }
            }
            v if v == VK_DELETE.0 => {
                dirty = rt.state.input.delete();
                if dirty {
                    rt.state.on_input_changed();
                }
            }
            v if v == VK_LEFT.0 => {
                if ctrl {
                    rt.state.input.move_word_left(shift);
                } else {
                    rt.state.input.move_left(shift);
                }
                rt.state.caret_visible = true;
                dirty = true;
            }
            v if v == VK_RIGHT.0 => {
                if ctrl {
                    rt.state.input.move_word_right(shift);
                } else {
                    rt.state.input.move_right(shift);
                }
                rt.state.caret_visible = true;
                dirty = true;
            }
            v if v == VK_HOME.0 => {
                rt.state.input.move_home(shift);
                rt.state.caret_visible = true;
                dirty = true;
            }
            v if v == VK_END.0 => {
                rt.state.input.move_end(shift);
                rt.state.caret_visible = true;
                dirty = true;
            }
            v if v == VK_UP.0 => {
                rt.state.move_selection_up();
                dirty = true;
            }
            v if v == VK_DOWN.0 => {
                rt.state.move_selection_down();
                dirty = true;
            }
            v if v == VK_PRIOR.0 => {
                dirty = rt.state.scroll_by(-8);
            }
            v if v == VK_NEXT.0 => {
                dirty = rt.state.scroll_by(8);
            }
            v if v == VK_TAB.0 => {
                if rt.state.try_tab_autocomplete() {
                    ensure_process_snapshot_if_needed(rt);
                    dirty = true;
                }
            }
            // Ctrl+A / Ctrl+C / Ctrl+V / Ctrl+X / Ctrl+P / Ctrl+N
            0x41 if ctrl => {
                rt.state.input.select_all();
                rt.state.caret_visible = true;
                dirty = true;
            }
            0x43 if ctrl => {
                if let Some(sel) = rt.state.input.selected_text() {
                    clipboard::set_text(hwnd, sel);
                }
            }
            0x58 if ctrl => {
                if let Some(cut) = rt.state.input.cut() {
                    clipboard::set_text(hwnd, &cut);
                    rt.state.on_input_changed();
                    dirty = true;
                }
            }
            0x56 if ctrl => {
                // Smart image paste: check clipboard for image / image file first!
                if let Some(img) = clipboard::get_image(hwnd) {
                    let attached = AttachedImage::from_dynamic(img);
                    let label = attached.chip_label();
                    rt.state.set_attached_image(Some(attached));
                    rt.state.status_message = Some(format!(
                        "Attached image ({label}) — choose /qr, /lens, /ocr, /copy, or /save"
                    ));
                    dirty = true;
                } else if let Some(pasted) = clipboard::get_text(hwnd) {
                    rt.state.input.insert_str(&pasted);
                    rt.state.on_input_changed();
                    dirty = true;
                }
            }
            0x50 if ctrl => {
                rt.state.move_selection_up();
                dirty = true;
            }
            0x4E if ctrl => {
                rt.state.move_selection_down();
                dirty = true;
            }
            _ => {}
        }

        if dirty {
            dispatch_async_providers_if_needed(hwnd, rt);
            resize_and_redraw(hwnd, rt);
            reset_caret_timer(hwnd);
        }
    });
}

fn handle_char(hwnd: HWND, ch: char) {
    // Ignore control characters (handled by WM_KEYDOWN: Backspace, Enter, Esc, Ctrl+key).
    if ch.is_control() {
        return;
    }

    UI.with(|slot| {
        let mut borrow = slot.borrow_mut();
        let Some(rt) = borrow.as_mut() else { return };
        rt.state.input.insert_char(ch);
        rt.state.on_input_changed();
        dispatch_async_providers_if_needed(hwnd, rt);
        resize_and_redraw(hwnd, rt);
        reset_caret_timer(hwnd);
    });
}

fn select_item_action(
    item: &crate::core::ResultItem,
    ctrl: bool,
    shift: bool,
) -> Option<(String, Action)> {
    let act = if ctrl && shift {
        item.elevated.clone().or_else(|| Some(item.primary.clone()))
    } else if shift {
        item.secondary.clone().or_else(|| Some(item.primary.clone()))
    } else {
        Some(item.primary.clone())
    };
    act.map(|a| (item.id.clone(), a))
}

fn finish_detached_action(hwnd: HWND, item_id: &str, action: &Action) {
    // Execute with ZERO RefCell borrows held so nested UAC/modal message loops are 100% safe.
    match execute_action_detached(hwnd, action) {
        ActionOutcome::Hide => {
            UI.with(|slot| {
                if let Ok(mut b) = slot.try_borrow_mut() {
                    if let Some(rt) = b.as_mut() {
                        rt.state.record_selected_launch(item_id);
                        rt.state.clear_after_launch();
                    }
                }
            });
            hide_window(hwnd);
        }
        ActionOutcome::Redraw => {
            UI.with(|slot| {
                if let Ok(mut b) = slot.try_borrow_mut() {
                    if let Some(rt) = b.as_mut() {
                        resize_and_redraw(hwnd, rt);
                        reset_caret_timer(hwnd);
                    }
                }
            });
        }
        ActionOutcome::Quit => {
            // SAFETY: Request clean exit of our own message loop.
            unsafe { PostQuitMessage(0) };
        }
    }
}

fn handle_mousemove(_hwnd: HWND, lparam: LPARAM) {
    let px = (lparam.0 & 0xFFFF) as i16;
    let py = ((lparam.0 >> 16) & 0xFFFF) as i16;

    UI.with(|slot| {
        let Ok(mut borrow) = slot.try_borrow_mut() else {
            return;
        };
        let Some(rt) = borrow.as_mut() else { return };
        if !rt.state.visible || rt.last_mouse_phys == (px, py) {
            return;
        }
        // Ignore the initial synthetic WM_MOUSEMOVE right after ShowWindow so a stationary
        // cursor never overrides keyboard row 0 until the user actually moves the mouse.
        if rt.last_mouse_phys == (-1, -1) {
            rt.last_mouse_phys = (px, py);
            return;
        }
        rt.last_mouse_phys = (px, py);

        let scale = rt.current_dpi / 96.0;
        let logical_y = (f32::from(py)) / scale;
        if let Some(vis_row) = renderer::hit_test_row(&rt.state, logical_y) {
            if rt.state.select_visible_row(vis_row) {
                let w = (rt.state.config.window.width * scale).round() as u32;
                let h = (renderer::desired_logical_height(&rt.state) * scale).round() as u32;
                render_now(rt, w, h);
            }
        }
    });
}

fn handle_lbuttonup(hwnd: HWND, lparam: LPARAM) {
    let px = (lparam.0 & 0xFFFF) as i16;
    let py = ((lparam.0 >> 16) & 0xFFFF) as i16;
    let ctrl = key_down(VK_CONTROL.0);
    let shift = key_down(VK_SHIFT.0);

    enum ClickDecision {
        None,
        CopyText(String),
        Execute(String, Action),
    }

    let decision = UI.with(|slot| {
        let Ok(mut borrow) = slot.try_borrow_mut() else {
            return ClickDecision::None;
        };
        let Some(rt) = borrow.as_mut() else {
            return ClickDecision::None;
        };
        if !rt.state.visible {
            return ClickDecision::None;
        }

        let scale = rt.current_dpi / 96.0;
        let logical_x = f32::from(px) / scale;
        let logical_y = f32::from(py) / scale;
        let logical_w = rt.state.config.window.width;
        let sb_h = rt.state.config.layout.search_bar_height;

        // 1. Click inside search bar -> move text caret to clicked character
        if logical_y >= 0.0 && logical_y <= sb_h {
            if let Some(ref r) = rt.renderer {
                let utf16_idx = r.hit_test_input_caret(&rt.state, logical_x, logical_w);
                rt.state.input.set_caret_utf16(utf16_idx);
                rt.state.caret_visible = true;
                let w = (logical_w * scale).round() as u32;
                let h = (renderer::desired_logical_height(&rt.state) * scale).round() as u32;
                render_now(rt, w, h);
                reset_caret_timer(hwnd);
            }
            return ClickDecision::None;
        }

        // 2. Click on OutputPanel header keycaps (`↵ Copy` or `Esc`)
        if let Some(panel) = rt.state.output_panel.clone() {
            let header_top = sb_h + 11.0;
            let header_bot = sb_h + 43.0;
            let card_right = logical_w - (rt.state.config.layout.padding_x - 2.0);
            if logical_y >= header_top && logical_y <= header_bot {
                if logical_x >= card_right - 50.0 && logical_x <= card_right - 8.0 {
                    rt.state.output_panel = None;
                    rt.state.status_message = None;
                    resize_and_redraw(hwnd, rt);
                    reset_caret_timer(hwnd);
                } else if logical_x >= card_right - 118.0 && logical_x < card_right - 50.0 {
                    rt.state.status_message = Some("Copied output to clipboard.".to_string());
                    resize_and_redraw(hwnd, rt);
                    reset_caret_timer(hwnd);
                    return ClickDecision::CopyText(panel.body);
                }
            }
            return ClickDecision::None;
        }

        // 3. Click on a visible result row -> select & execute action
        if let Some(vis_row) = renderer::hit_test_row(&rt.state, logical_y) {
            let _ = rt.state.select_visible_row(vis_row);
            if let Some((id, act)) = rt
                .state
                .selected_result()
                .and_then(|item| select_item_action(item, ctrl, shift))
            {
                return ClickDecision::Execute(id, act);
            }
        }

        ClickDecision::None
    });

    match decision {
        ClickDecision::None => {}
        ClickDecision::CopyText(body) => {
            clipboard::set_text(hwnd, &body);
        }
        ClickDecision::Execute(item_id, action) => {
            finish_detached_action(hwnd, &item_id, &action);
        }
    }
}

fn handle_mousewheel(_hwnd: HWND, wparam: WPARAM) {
    let delta = ((wparam.0 >> 16) & 0xFFFF) as i16;
    if delta == 0 {
        return;
    }
    let notches = (i32::from(delta.unsigned_abs()) / 120).max(1);
    let lines = if delta > 0 {
        -(notches * 3)
    } else {
        notches * 3
    };

    UI.with(|slot| {
        let Ok(mut borrow) = slot.try_borrow_mut() else {
            return;
        };
        let Some(rt) = borrow.as_mut() else { return };
        if rt.state.visible && rt.state.scroll_by(lines) {
            let scale = rt.current_dpi / 96.0;
            let w = (rt.state.config.window.width * scale).round() as u32;
            let h = (renderer::desired_logical_height(&rt.state) * scale).round() as u32;
            render_now(rt, w, h);
        }
    });
}

fn dispatch_async_providers_if_needed(hwnd: HWND, rt: &mut UiRuntime) {
    ensure_process_snapshot_if_needed(rt);
    if let Some(file_q) = rt.state.active_file_query() {
        rt.file_worker.request(file_q);
    } else {
        rt.file_worker.cancel();
    }
    if rt.state.needs_media_query() {
        media_winrt::query_sessions_async(hwnd.0 as isize, Arc::clone(&rt.shared_media));
    }
    if let Some((pid, cmd, query)) = rt.state.take_pending_external_plugin() {
        let timeout = rt.state.config.plugins.default_timeout_ms;
        rt.state.plugins.dispatch_external_query(
            hwnd.0 as isize,
            &pid,
            &cmd,
            query,
            timeout,
            Arc::clone(&rt.shared_plugin_results),
        );
    } else {
        rt.state.plugins.cancel_pending_async();
    }
}

fn ensure_process_snapshot_if_needed(rt: &mut UiRuntime) {
    if rt.state.needs_process_snapshot() {
        let procs = process_exec::list_processes()
            .into_iter()
            .map(|p| KillCandidate {
                pid: p.pid,
                name: p.name,
            })
            .collect();
        rt.state.set_processes(procs);
        rt.state.refresh_results();
    }
}

enum ActionOutcome {
    Hide,
    Redraw,
    Quit,
}

fn map_media_action(action: MediaAction) -> MediaCommand {
    match action {
        MediaAction::TogglePlayPause => MediaCommand::TogglePlayPause,
        MediaAction::Play => MediaCommand::Play,
        MediaAction::Pause => MediaCommand::Pause,
        MediaAction::Next => MediaCommand::Next,
        MediaAction::Prev => MediaCommand::Prev,
    }
}

fn execute_action_detached(hwnd: HWND, action: &Action) -> ActionOutcome {
    let set_status = |msg: String| {
        UI.with(|slot| {
            if let Ok(mut b) = slot.try_borrow_mut() {
                if let Some(rt) = b.as_mut() {
                    rt.state.status_message = Some(msg);
                }
            }
        });
    };

    match action {
        Action::NoOp => ActionOutcome::Redraw,
        Action::CopyText(text) => {
            clipboard::set_text(hwnd, text);
            ActionOutcome::Hide
        }
        Action::PasteText(text) => {
            clipboard::set_text(hwnd, text);
            clipboard::paste_ctrl_v_delayed();
            ActionOutcome::Hide
        }
        Action::ShowPanel { title, body } => {
            UI.with(|slot| {
                if let Ok(mut b) = slot.try_borrow_mut() {
                    if let Some(rt) = b.as_mut() {
                        rt.state.output_panel = Some(OutputPanel::new(title.clone(), body.clone()));
                    }
                }
            });
            ActionOutcome::Redraw
        }
        Action::ShowToast(msg) => {
            set_status(msg.clone());
            ActionOutcome::Redraw
        }
        Action::RunPluginExec {
            program,
            args,
            cwd,
            timeout_ms,
            ..
        } => {
            let shared = UI.with(|slot| {
                slot.try_borrow()
                    .ok()
                    .and_then(|b| b.as_ref().map(|rt| Arc::clone(&rt.shared_plugin_action)))
            });
            if let Some(shared) = shared {
                set_status("Running plugin action...".to_string());
                plugins::run_plugin_exec_async(
                    hwnd.0 as isize,
                    program.clone(),
                    args.clone(),
                    cwd.clone(),
                    *timeout_ms,
                    shared,
                );
            }
            ActionOutcome::Redraw
        }
        Action::OpenUrl(url) => match process_exec::launch_target(hwnd, url, false) {
            Ok(()) => ActionOutcome::Hide,
            Err(err) => {
                set_status(err);
                ActionOutcome::Redraw
            }
        },
        Action::LaunchTarget { target, elevated } => {
            match process_exec::launch_target(hwnd, target, *elevated) {
                Ok(()) => ActionOutcome::Hide,
                Err(err) => {
                    set_status(err);
                    ActionOutcome::Redraw
                }
            }
        }
        Action::OpenContainingFolder(path) => {
            match process_exec::open_containing_folder(hwnd, path) {
                Ok(()) => ActionOutcome::Hide,
                Err(err) => {
                    set_status(err);
                    ActionOutcome::Redraw
                }
            }
        }
        Action::RunShell {
            shell,
            command,
            elevated,
            inline,
        } => {
            if *inline {
                let shared_output = UI.with(|slot| {
                    let mut b = slot.borrow_mut();
                    let rt = b.as_mut()?;
                    rt.state.output_panel = Some(OutputPanel::new(
                        format!("Running: {command}"),
                        "Executing in background...".to_string(),
                    ));
                    Some(Arc::clone(&rt.shared_output))
                });
                if let Some(shared) = shared_output {
                    process_exec::run_shell_inline_async(
                        hwnd.0 as isize,
                        *shell,
                        command.clone(),
                        shared,
                    );
                }
                ActionOutcome::Redraw
            } else {
                match process_exec::run_shell_visible(hwnd, *shell, command, *elevated) {
                    Ok(()) => ActionOutcome::Hide,
                    Err(err) => {
                        set_status(err);
                        ActionOutcome::Redraw
                    }
                }
            }
        }
        Action::KillProcess { pid, name } => match process_exec::terminate_process(*pid) {
            Ok(()) => {
                UI.with(|slot| {
                    if let Ok(mut b) = slot.try_borrow_mut() {
                        if let Some(rt) = b.as_mut() {
                            rt.state.status_message =
                                Some(format!("Terminated {name} (PID {pid})."));
                            rt.state.set_processes(Vec::new());
                            ensure_process_snapshot_if_needed(rt);
                        }
                    }
                });
                ActionOutcome::Redraw
            }
            Err(err) => {
                set_status(err);
                ActionOutcome::Redraw
            }
        },
        Action::MediaControl {
            session_index,
            command,
        } => {
            let cmd = map_media_action(*command);
            let shared = UI.with(|slot| {
                slot.try_borrow()
                    .ok()
                    .and_then(|b| b.as_ref().map(|rt| Arc::clone(&rt.shared_media)))
            });
            if let Some(shared) = shared {
                media_winrt::send_command_async(hwnd.0 as isize, *session_index, cmd, shared);
            }
            set_status(format!("Media: {command:?}"));
            ActionOutcome::Redraw
        }
        Action::ConnectWifi {
            ssid,
            password,
            auth_type,
        } => {
            let creds = WifiCredentials {
                ssid: ssid.clone(),
                password: password.clone(),
                auth_type: auth_type.clone(),
            };
            match wifi::connect_wifi(&creds) {
                Ok(msg) => {
                    set_status(msg);
                }
                Err(err) => {
                    if !password.is_empty() {
                        clipboard::set_text(hwnd, password);
                    }
                    set_status(err);
                }
            }
            ActionOutcome::Redraw
        }
        Action::Custom {
            provider: "fill_input",
            payload,
        } => {
            UI.with(|slot| {
                if let Ok(mut b) = slot.try_borrow_mut() {
                    if let Some(rt) = b.as_mut() {
                        rt.state.input.clear();
                        rt.state.input.insert_str(payload);
                        rt.state.on_input_changed();
                        dispatch_async_providers_if_needed(hwnd, rt);
                    }
                }
            });
            ActionOutcome::Redraw
        }
        Action::Custom {
            provider: "commands",
            payload,
        } => execute_command_detached(hwnd, payload),
        Action::Custom { .. } => ActionOutcome::Redraw,
    }
}

fn execute_command_detached(hwnd: HWND, raw: &str) -> ActionOutcome {
    let args = CommandArgs::parse(raw);
    match args.name.as_str() {
        "file" | "f" | "files" | "kill" | "media" | "m" => {
            let prefix = format!("/{} ", args.name);
            UI.with(|slot| {
                if let Ok(mut b) = slot.try_borrow_mut() {
                    if let Some(rt) = b.as_mut() {
                        rt.state.input.clear();
                        rt.state.input.insert_str(&prefix);
                        rt.state.on_input_changed();
                        dispatch_async_providers_if_needed(hwnd, rt);
                    }
                }
            });
            ActionOutcome::Redraw
        }
        "help" | "?" => {
            let (title, body) = commands::build_help_text(&args);
            UI.with(|slot| {
                if let Ok(mut b) = slot.try_borrow_mut() {
                    if let Some(rt) = b.as_mut() {
                        rt.state.output_panel = Some(OutputPanel::new(title, body));
                    }
                }
            });
            ActionOutcome::Redraw
        }
        "quit" | "exit" | "q" => ActionOutcome::Quit,
        "config" | "cfg" => {
            let sub = args
                .positional
                .first()
                .map(|s| s.to_ascii_lowercase())
                .unwrap_or_default();
            let target = match sub.as_str() {
                "folder" | "dir" => config::config_dir(),
                "themes" | "theme" => {
                    let dir = config::themes_dir();
                    let _ = std::fs::create_dir_all(&dir);
                    dir
                }
                _ => {
                    let _ = config::load_or_create();
                    config::config_file_path()
                }
            };
            let target_str = target.to_string_lossy().to_string();
            match process_exec::launch_target(hwnd, &target_str, false) {
                Ok(()) => ActionOutcome::Hide,
                Err(err) => {
                    UI.with(|slot| {
                        if let Ok(mut b) = slot.try_borrow_mut() {
                            if let Some(rt) = b.as_mut() {
                                rt.state.status_message = Some(err);
                            }
                        }
                    });
                    ActionOutcome::Redraw
                }
            }
        }
        "reload" | "r" => {
            reload_config_live(hwnd);
            let shared = UI.with(|slot| {
                let mut b = slot.borrow_mut();
                let rt = b.as_mut()?;
                if rt.state.config_error.is_none() {
                    rt.state.status_message =
                        Some("Reloaded config.toml & refreshing apps...".to_string());
                }
                Some(Arc::clone(&rt.shared_index))
            });
            if let Some(shared) = shared {
                let hwnd_raw = hwnd.0 as isize;
                let _ = std::thread::Builder::new()
                    .name("four-manual-reload".to_string())
                    .spawn(move || {
                        let apps = super::shell_apps::scan_installed_apps();
                        let _ = indexing::save_cache(&indexing::cache_file_path(), &apps);
                        if let Ok(mut g) = shared.lock() {
                            *g = Some(apps);
                        }
                        // SAFETY: Thread-safe custom message back to our UI HWND.
                        unsafe {
                            let _ = windows::Win32::UI::WindowsAndMessaging::PostMessageW(
                                Some(HWND(hwnd_raw as *mut c_void)),
                                WM_APP_INDEX_UPDATED,
                                WPARAM(0),
                                LPARAM(0),
                            );
                        }
                    });
            }
            ActionOutcome::Redraw
        }
        "theme" => {
            let Some(mode) = args.positional.first().map(|s| s.to_ascii_lowercase()) else {
                // Running `/theme` without an argument opens the interactive theme picker!
                UI.with(|slot| {
                    if let Ok(mut b) = slot.try_borrow_mut() {
                        if let Some(rt) = b.as_mut() {
                            rt.state.config.custom_themes =
                                config::load_custom_themes(&config::themes_dir());
                            rt.state.input.clear();
                            rt.state.input.insert_str("/theme ");
                            rt.state.on_input_changed();
                        }
                    }
                });
                return ActionOutcome::Redraw;
            };

            if matches!(mode.as_str(), "folder" | "dir" | "themes") {
                let dir = config::themes_dir();
                let _ = std::fs::create_dir_all(&dir);
                let dir_str = dir.to_string_lossy().to_string();
                return match process_exec::launch_target(hwnd, &dir_str, false) {
                    Ok(()) => ActionOutcome::Hide,
                    Err(err) => {
                        set_ui_status(err);
                        ActionOutcome::Redraw
                    }
                };
            }

            // Refresh custom themes folder on demand in case a .toml file was just dropped in.
            let fresh_custom = config::load_custom_themes(&config::themes_dir());
            let valid = config::schema::BUILTIN_THEMES.contains(&mode.as_str())
                || fresh_custom.contains_key(&mode);

            if !valid {
                UI.with(|slot| {
                    if let Ok(mut b) = slot.try_borrow_mut() {
                        if let Some(rt) = b.as_mut() {
                            rt.state.config.custom_themes = fresh_custom;
                            let list = rt.state.config.available_theme_names().join(" | ");
                            rt.state.status_message = Some(format!(
                                "Theme '{mode}' not found. Available: {list} (or `/theme folder`)"
                            ));
                        }
                    }
                });
                return ActionOutcome::Redraw;
            }

            let persist_note = match config::persist_theme_mode(&mode) {
                Ok(()) => format!("Switched & saved theme to '{mode}'."),
                Err(err) => format!("Switched theme to '{mode}' (save warning: {err})"),
            };
            UI.with(|slot| {
                if let Ok(mut b) = slot.try_borrow_mut() {
                    if let Some(rt) = b.as_mut() {
                        let prev_sel = rt.state.selected_index;
                        let prev_scroll = rt.state.scroll_offset;
                        rt.state.config.custom_themes = fresh_custom;
                        rt.state.config.theme.mode = mode.clone();
                        rt.applied_mode.clear();
                        rt.applied_dwm_dark = None;
                        apply_win11_styling(
                            hwnd,
                            &rt.state.config.theme,
                            &rt.state.config.custom_themes,
                        );
                        if let Some(ref mut r) = rt.renderer {
                            r.apply_theme(
                                &rt.state.config.theme,
                                &rt.state.config.custom_themes,
                            );
                        }
                        rt.state.refresh_results();
                        if !rt.state.results.is_empty() {
                            rt.state.selected_index = prev_sel.min(rt.state.results.len() - 1);
                            rt.state.scroll_offset = prev_scroll;
                            rt.state.keep_selection_in_viewport();
                        }
                        rt.state.status_message = Some(persist_note);
                    }
                }
            });
            ActionOutcome::Redraw
        }
        "plugins" | "plugin" | "pl" => {
            let sub = args
                .positional
                .first()
                .map(|s| s.to_ascii_lowercase())
                .unwrap_or_default();
            match sub.as_str() {
                "folder" | "dir" => {
                    let dir = config::plugins_dir();
                    let _ = std::fs::create_dir_all(&dir);
                    let dir_str = dir.to_string_lossy().to_string();
                    match process_exec::launch_target(hwnd, &dir_str, false) {
                        Ok(()) => ActionOutcome::Hide,
                        Err(err) => {
                            set_ui_status(err);
                            ActionOutcome::Redraw
                        }
                    }
                }
                "reload" => {
                    let count = UI.with(|slot| {
                        let Ok(mut b) = slot.try_borrow_mut() else {
                            return 0;
                        };
                        let Some(rt) = b.as_mut() else { return 0 };
                        rt.state
                            .plugins
                            .reload(&config::plugins_dir(), &rt.state.config.plugins.disabled);
                        rt.state.refresh_results();
                        rt.state.plugins.plugins.len()
                    });
                    set_ui_status(format!("Reloaded {count} plugin(s)."));
                    ActionOutcome::Redraw
                }
                "toggle" => {
                    let Some(target_id) = args.positional.get(1).map(|s| s.to_ascii_lowercase()) else {
                        return ActionOutcome::Redraw;
                    };
                    let msg = UI.with(|slot| {
                        let Ok(mut b) = slot.try_borrow_mut() else {
                            return None;
                        };
                        let rt = b.as_mut()?;
                        let prev_sel = rt.state.selected_index;
                        let prev_scroll = rt.state.scroll_offset;
                        let disabled = &mut rt.state.config.plugins.disabled;
                        let now_enabled = if let Some(pos) = disabled
                            .iter()
                            .position(|d| d.eq_ignore_ascii_case(&target_id))
                        {
                            disabled.remove(pos);
                            true
                        } else {
                            disabled.push(target_id.clone());
                            false
                        };
                        let save_res = config::persist_disabled_plugins(disabled);
                        rt.state
                            .plugins
                            .reload(&config::plugins_dir(), &rt.state.config.plugins.disabled);
                        rt.state.refresh_results();
                        if !rt.state.results.is_empty() {
                            rt.state.selected_index = prev_sel.min(rt.state.results.len() - 1);
                            rt.state.scroll_offset = prev_scroll;
                            rt.state.keep_selection_in_viewport();
                        }
                        let state_str = if now_enabled { "Enabled" } else { "Disabled" };
                        Some(match save_res {
                            Ok(()) => format!("{state_str} plugin '{target_id}'."),
                            Err(err) => format!("{state_str} plugin '{target_id}' (save warning: {err})"),
                        })
                    });
                    if let Some(m) = msg {
                        set_ui_status(m);
                    }
                    ActionOutcome::Redraw
                }
                _ => {
                    UI.with(|slot| {
                        if let Ok(mut b) = slot.try_borrow_mut() {
                            if let Some(rt) = b.as_mut() {
                                rt.state.input.clear();
                                rt.state.input.insert_str("/plugins ");
                                rt.state.on_input_changed();
                            }
                        }
                    });
                    ActionOutcome::Redraw
                }
            }
        }
        "autostart" => {
            let msg = match ToggleTarget::parse(args.positional.first().map(String::as_str)) {
                Ok(ToggleTarget::Toggle) => match autostart::toggle_autostart() {
                    Ok(enabled) => format!(
                        "Start on Windows login: {}",
                        if enabled { "ON" } else { "OFF" }
                    ),
                    Err(err) => err,
                },
                Ok(ToggleTarget::On) => match autostart::set_autostart(true) {
                    Ok(()) => "Start on Windows login: ON".to_string(),
                    Err(err) => err,
                },
                Ok(ToggleTarget::Off) => match autostart::set_autostart(false) {
                    Ok(()) => "Start on Windows login: OFF".to_string(),
                    Err(err) => err,
                },
                Err(err) => err,
            };
            set_ui_status(msg);
            ActionOutcome::Redraw
        }
        "vol" | "volume" => {
            let msg = match LevelChange::parse(args.positional.first().map(String::as_str)) {
                Ok(change) => system_ctrl::adjust_speaker_volume(change).unwrap_or_else(|e| e),
                Err(err) => err,
            };
            set_ui_status(msg);
            ActionOutcome::Redraw
        }
        "mute" => {
            let msg = match ToggleTarget::parse(args.positional.first().map(String::as_str)) {
                Ok(target) => system_ctrl::set_speaker_mute(target).unwrap_or_else(|e| e),
                Err(err) => err,
            };
            set_ui_status(msg);
            ActionOutcome::Redraw
        }
        "mic" | "microphone" => {
            let msg = match ToggleTarget::parse(args.positional.first().map(String::as_str)) {
                Ok(target) => system_ctrl::set_mic_state(target).unwrap_or_else(|e| e),
                Err(err) => err,
            };
            set_ui_status(msg);
            ActionOutcome::Redraw
        }
        "bright" | "brightness" => {
            match LevelChange::parse(args.positional.first().map(String::as_str)) {
                Ok(change) => {
                    if let Some(shared) = clone_shared_sys() {
                        set_ui_status("Adjusting brightness...".to_string());
                        system_ctrl::adjust_brightness_async(hwnd.0 as isize, change, shared);
                    }
                }
                Err(err) => set_ui_status(err),
            }
            ActionOutcome::Redraw
        }
        "wifi" | "bt" | "bluetooth" => {
            let is_wifi = args.name == "wifi";
            let label = if is_wifi { "Wi-Fi" } else { "Bluetooth" };
            match ToggleTarget::parse(args.positional.first().map(String::as_str)) {
                Ok(target) => {
                    if let Some(shared) = clone_shared_sys() {
                        set_ui_status(format!("Updating {label}..."));
                        system_ctrl::set_radio_async(hwnd.0 as isize, is_wifi, target, shared);
                    }
                }
                Err(err) => set_ui_status(err),
            }
            ActionOutcome::Redraw
        }
        "power" => {
            let plan = args
                .positional
                .first()
                .cloned()
                .unwrap_or_else(|| "balanced".to_string());
            if let Some(shared) = clone_shared_sys() {
                set_ui_status(format!("Switching power plan to '{plan}'..."));
                system_ctrl::set_power_plan_async(hwnd.0 as isize, plan, shared);
            }
            ActionOutcome::Redraw
        }
        "lock" => match system_ctrl::lock_workstation() {
            Ok(()) => ActionOutcome::Hide,
            Err(err) => {
                set_ui_status(err);
                ActionOutcome::Redraw
            }
        },
        "sleep" => match system_ctrl::sleep_pc() {
            Ok(()) => ActionOutcome::Hide,
            Err(err) => {
                set_ui_status(err);
                ActionOutcome::Redraw
            }
        },
        "signout" | "logout" => match system_ctrl::sign_out() {
            Ok(()) => ActionOutcome::Hide,
            Err(err) => {
                set_ui_status(err);
                ActionOutcome::Redraw
            }
        },
        "restart" | "reboot" => {
            if args.has_flag("now") {
                match system_ctrl::restart_pc() {
                    Ok(()) => ActionOutcome::Hide,
                    Err(err) => {
                        set_ui_status(err);
                        ActionOutcome::Redraw
                    }
                }
            } else {
                UI.with(|slot| {
                    if let Ok(mut b) = slot.try_borrow_mut() {
                        if let Some(rt) = b.as_mut() {
                            rt.state.input.clear();
                            rt.state.input.insert_str("/restart --now");
                            rt.state.on_input_changed();
                            rt.state.status_message = Some(
                                "Safety check: press Enter again to restart Windows now, or Esc to cancel."
                                    .to_string(),
                            );
                        }
                    }
                });
                ActionOutcome::Redraw
            }
        }
        "shutdown" | "poweroff" => {
            if args.has_flag("now") {
                match system_ctrl::shutdown_pc() {
                    Ok(()) => ActionOutcome::Hide,
                    Err(err) => {
                        set_ui_status(err);
                        ActionOutcome::Redraw
                    }
                }
            } else {
                UI.with(|slot| {
                    if let Ok(mut b) = slot.try_borrow_mut() {
                        if let Some(rt) = b.as_mut() {
                            rt.state.input.clear();
                            rt.state.input.insert_str("/shutdown --now");
                            rt.state.on_input_changed();
                            rt.state.status_message = Some(
                                "Safety check: press Enter again to shut down Windows now, or Esc to cancel."
                                    .to_string(),
                            );
                        }
                    }
                });
                ActionOutcome::Redraw
            }
        }
        "emptybin" | "trash" => {
            let msg = system_ctrl::empty_recycle_bin(hwnd).unwrap_or_else(|e| e);
            set_ui_status(msg);
            ActionOutcome::Redraw
        }
        "settings" | "set" => {
            let uri = system_ctrl::settings_uri(args.positional.first().map(String::as_str));
            match process_exec::launch_target(hwnd, uri, false) {
                Ok(()) => ActionOutcome::Hide,
                Err(err) => {
                    set_ui_status(err);
                    ActionOutcome::Redraw
                }
            }
        }
        "pp" | "play" | "pause" | "next" | "skip" | "prev" | "previous" => {
            let cmd = match args.name.as_str() {
                "play" => MediaCommand::Play,
                "pause" => MediaCommand::Pause,
                "next" | "skip" => MediaCommand::Next,
                "prev" | "previous" => MediaCommand::Prev,
                _ => MediaCommand::TogglePlayPause,
            };
            let shared = UI.with(|slot| {
                slot.try_borrow()
                    .ok()
                    .and_then(|b| b.as_ref().map(|rt| Arc::clone(&rt.shared_media)))
            });
            if let Some(shared) = shared {
                media_winrt::send_command_async(hwnd.0 as isize, None, cmd, shared);
            }
            UI.with(|slot| {
                if let Ok(mut b) = slot.try_borrow_mut() {
                    if let Some(rt) = b.as_mut() {
                        rt.state.status_message = Some(format!("Media command sent: /{}", args.name));
                    }
                }
            });
            ActionOutcome::Redraw
        }
        "qr" => {
            let info = UI.with(|slot| {
                let mut b = slot.borrow_mut();
                let rt = b.as_mut()?;
                let Some(ref attached) = rt.state.attached_image else {
                    rt.state.status_message =
                        Some("Paste an image with Ctrl+V first, then run /qr.".to_string());
                    return None;
                };
                rt.state.status_message = Some("Decoding QR code...".to_string());
                Some((
                    Arc::clone(&attached.image),
                    rt.state.config.image.ocr_max_dimension,
                    Arc::clone(&rt.shared_image_op),
                ))
            });
            if let Some((img, max_dim, shared)) = info {
                image_ops::run_qr_async(
                    hwnd.0 as isize,
                    img,
                    max_dim,
                    args.has_flag("copy"),
                    shared,
                );
            }
            ActionOutcome::Redraw
        }
        "lens" => {
            let info = UI.with(|slot| {
                let mut b = slot.borrow_mut();
                let rt = b.as_mut()?;
                let Some(ref attached) = rt.state.attached_image else {
                    rt.state.status_message =
                        Some("Paste an image with Ctrl+V first, then run /lens.".to_string());
                    return None;
                };
                let url = match args.positional.first().map(|s| s.to_ascii_lowercase()).as_deref() {
                    Some("yandex") => "https://yandex.com/images/".to_string(),
                    Some("tineye") => "https://tineye.com/".to_string(),
                    _ => rt.state.config.image.lens_url.clone(),
                };
                Some((Arc::clone(&attached.image), url))
            });
            if let Some((img, url)) = info {
                clipboard::set_image(hwnd, &img);
                let _ = process_exec::launch_target(hwnd, &url, false);
                return ActionOutcome::Hide;
            }
            ActionOutcome::Redraw
        }
        "ocr" => {
            let info = UI.with(|slot| {
                let mut b = slot.borrow_mut();
                let rt = b.as_mut()?;
                let Some(ref attached) = rt.state.attached_image else {
                    rt.state.status_message =
                        Some("Paste an image with Ctrl+V first, then run /ocr.".to_string());
                    return None;
                };
                rt.state.output_panel = Some(OutputPanel::new(
                    "Running Offline OCR (English + Indonesian)...".to_string(),
                    "Processing on worker thread (first run downloads ~8 MB ocrs models once into %LOCALAPPDATA%\\FOUR\\models\\).".to_string(),
                ));
                Some((
                    Arc::clone(&attached.image),
                    rt.state.config.image.ocr_max_dimension,
                    Arc::clone(&rt.shared_image_op),
                ))
            });
            if let Some((img, max_dim, shared)) = info {
                image_ops::run_ocr_async(hwnd.0 as isize, img, max_dim, shared);
            }
            ActionOutcome::Redraw
        }
        "copy" => {
            let img = UI.with(|slot| {
                let mut b = slot.borrow_mut();
                let rt = b.as_mut()?;
                let Some(ref attached) = rt.state.attached_image else {
                    rt.state.status_message =
                        Some("No image attached to copy.".to_string());
                    return None;
                };
                Some(Arc::clone(&attached.image))
            });
            if let Some(img) = img {
                let ok = clipboard::set_image(hwnd, &img);
                UI.with(|slot| {
                    if let Ok(mut b) = slot.try_borrow_mut() {
                        if let Some(rt) = b.as_mut() {
                            rt.state.status_message = Some(if ok {
                                "Copied image back to clipboard.".to_string()
                            } else {
                                "Failed to write image to clipboard.".to_string()
                            });
                        }
                    }
                });
            }
            ActionOutcome::Redraw
        }
        "save" | "s" => {
            let info = UI.with(|slot| {
                let mut b = slot.borrow_mut();
                let rt = b.as_mut()?;
                let Some(ref attached) = rt.state.attached_image else {
                    rt.state.status_message =
                        Some("Paste an image with Ctrl+V first, then run /save.".to_string());
                    return None;
                };
                Some((
                    Arc::clone(&attached.image),
                    rt.state.config.image.save_dir.clone(),
                ))
            });
            if let Some((img, default_dir)) = info {
                let custom_dir = args.flag_value("dir");
                let custom_name = args.positional.first().map(String::as_str);
                let msg = match image_ops::save_image_png(&img, &default_dir, custom_dir, custom_name) {
                    Ok(path) => format!("Saved image to {}", path.display()),
                    Err(err) => err,
                };
                UI.with(|slot| {
                    if let Ok(mut b) = slot.try_borrow_mut() {
                        if let Some(rt) = b.as_mut() {
                            rt.state.status_message = Some(msg);
                        }
                    }
                });
            }
            ActionOutcome::Redraw
        }
        "update" => {
            trigger_update(hwnd, args.has_flag("check"));
            ActionOutcome::Redraw
        }
        "debug" => {
            if args
                .positional
                .first()
                .map(|s| s.eq_ignore_ascii_case("logs"))
                .unwrap_or(false)
            {
                let dir = logger::log_dir().to_string_lossy().to_string();
                let _ = process_exec::launch_target(hwnd, &dir, false);
                ActionOutcome::Hide
            } else {
                UI.with(|slot| {
                    if let Ok(mut b) = slot.try_borrow_mut() {
                        if let Some(rt) = b.as_mut() {
                            rt.state.output_panel = Some(OutputPanel::new(
                                format!("FOUR v{} — Diagnostics", env!("CARGO_PKG_VERSION")),
                                format!(
                                    "Log folder: {}\nCache file: {}\nTip: run `/debug logs` to open the log folder in Explorer.",
                                    logger::log_dir().display(),
                                    indexing::cache_file_path().display(),
                                ),
                            ));
                        }
                    }
                });
                ActionOutcome::Redraw
            }
        }
        other => {
            UI.with(|slot| {
                if let Ok(mut b) = slot.try_borrow_mut() {
                    if let Some(rt) = b.as_mut() {
                        rt.state.status_message = Some(format!(
                            "/{other} is scheduled for an upcoming milestone (run /help {other} for details)."
                        ));
                    }
                }
            });
            ActionOutcome::Redraw
        }
    }
}

fn set_ui_status(msg: String) {
    UI.with(|slot| {
        if let Ok(mut b) = slot.try_borrow_mut() {
            if let Some(rt) = b.as_mut() {
                rt.state.status_message = Some(msg);
            }
        }
    });
}

fn clone_shared_sys() -> Option<SharedSysStatus> {
    UI.with(|slot| {
        slot.try_borrow()
            .ok()
            .and_then(|b| b.as_ref().map(|rt| Arc::clone(&rt.shared_sys)))
    })
}

fn trigger_update(hwnd: HWND, check_only: bool) {
    let info = UI.with(|slot| {
        let mut b = slot.borrow_mut();
        let rt = b.as_mut()?;
        rt.state.output_panel = Some(OutputPanel::new(
            if check_only {
                "Checking GitHub Releases...".to_string()
            } else {
                "Checking & Installing FOUR Update...".to_string()
            },
            "Contacting GitHub Releases on demand (never runs in background).".to_string(),
        ));
        Some((
            rt.state.config.general.update_repo.clone(),
            Arc::clone(&rt.shared_update),
        ))
    });
    if let Some((repo, shared)) = info {
        updater::run_update_async(hwnd.0 as isize, repo, check_only, shared);
    }
}

fn reload_config_live(hwnd: HWND) {
    let path = config::config_file_path();
    match config::load_from_path(&path) {
        Ok(new_cfg) => {
            UI.with(|slot| {
                if let Ok(mut b) = slot.try_borrow_mut() {
                    let Some(rt) = b.as_mut() else { return };

                    if new_cfg.general.hotkey != rt.state.config.general.hotkey {
                        match hotkey::HotkeySpec::parse(&new_cfg.general.hotkey) {
                            Ok(spec) => {
                                hotkey::unregister(hwnd, hotkey::HOTKEY_ID_TOGGLE);
                                if let Err(err) =
                                    hotkey::register(hwnd, hotkey::HOTKEY_ID_TOGGLE, spec)
                                {
                                    logger::error(&err);
                                    rt.state.config_error = Some(err);
                                    if let Ok(old) =
                                        hotkey::HotkeySpec::parse(&rt.state.config.general.hotkey)
                                    {
                                        let _ =
                                            hotkey::register(hwnd, hotkey::HOTKEY_ID_TOGGLE, old);
                                    }
                                    return;
                                }
                            }
                            Err(err) => {
                                rt.state.config_error = Some(err);
                                return;
                            }
                        }
                    }

                    if new_cfg.general.start_on_login != rt.state.config.general.start_on_login {
                        let _ = autostart::set_autostart(new_cfg.general.start_on_login);
                    }

                    rt.applied_mode.clear();
                    rt.applied_dwm_dark = None;
                    apply_win11_styling(hwnd, &new_cfg.theme, &new_cfg.custom_themes);
                    if let Some(ref mut r) = rt.renderer {
                        r.apply_theme(&new_cfg.theme, &new_cfg.custom_themes);
                    }
                    rt.state.apply_config(new_cfg);
                    logger::info("Live-reloaded config.toml successfully.");
                    if rt.state.visible {
                        resize_and_redraw(hwnd, rt);
                    }
                }
            });
        }
        Err(err) => {
            logger::error(&format!("Live reload failed (keeping previous config): {err}"));
            UI.with(|slot| {
                if let Ok(mut b) = slot.try_borrow_mut() {
                    if let Some(rt) = b.as_mut() {
                        rt.state.config_error = Some(err);
                        if rt.state.visible {
                            resize_and_redraw(hwnd, rt);
                        }
                    }
                }
            });
        }
    }
}

extern "system" fn wnd_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_HOTKEY => {
            if wparam.0 as i32 == hotkey::HOTKEY_ID_TOGGLE {
                toggle_window(hwnd);
            }
            LRESULT(0)
        }
        WM_APP_SHOW => {
            show_window(hwnd);
            LRESULT(0)
        }
        WM_APP_INDEX_UPDATED => {
            UI.with(|slot| {
                let mut borrow = slot.borrow_mut();
                if let Some(rt) = borrow.as_mut() {
                    let latest = rt
                        .shared_index
                        .lock()
                        .ok()
                        .and_then(|mut g| g.take());
                    if let Some(apps) = latest {
                        rt.state.set_apps(apps);
                        if rt.state.visible {
                            resize_and_redraw(hwnd, rt);
                        }
                    }
                }
            });
            LRESULT(0)
        }
        WM_APP_OUTPUT_READY => {
            UI.with(|slot| {
                let mut borrow = slot.borrow_mut();
                if let Some(rt) = borrow.as_mut() {
                    let ready = rt
                        .shared_output
                        .lock()
                        .ok()
                        .and_then(|mut g| g.take());
                    if let Some((title, body)) = ready {
                        rt.state.output_panel = Some(OutputPanel::new(title, body));
                        if rt.state.visible {
                            resize_and_redraw(hwnd, rt);
                        }
                    }
                }
            });
            LRESULT(0)
        }
        WM_APP_FILES_READY => {
            UI.with(|slot| {
                if let Ok(mut borrow) = slot.try_borrow_mut() {
                    if let Some(rt) = borrow.as_mut() {
                        let ready = rt.shared_files.lock().ok().and_then(|mut g| g.take());
                        if let Some((job_gen, file_state)) = ready {
                            // Only apply if this response still matches the latest keystroke!
                            if job_gen == rt.file_worker.current_generation() {
                                rt.state.set_file_state(file_state);
                                if rt.state.visible {
                                    resize_and_redraw(hwnd, rt);
                                }
                            }
                        }
                    }
                }
            });
            LRESULT(0)
        }
        WM_APP_MEDIA_READY => {
            UI.with(|slot| {
                if let Ok(mut borrow) = slot.try_borrow_mut() {
                    if let Some(rt) = borrow.as_mut() {
                        let ready = rt.shared_media.lock().ok().and_then(|mut g| g.take());
                        if let Some(sessions) = ready {
                            let cards = sessions
                                .into_iter()
                                .map(|s| MediaCardSession {
                                    index: s.index,
                                    title: s.title,
                                    artist: s.artist,
                                    album: s.album,
                                    source_app: s.source_app,
                                    is_playing: s.is_playing,
                                })
                                .collect();
                            rt.state.set_media_sessions(cards);
                            if rt.state.visible {
                                resize_and_redraw(hwnd, rt);
                            }
                        }
                    }
                }
            });
            LRESULT(0)
        }
        WM_APP_IMAGE_OP_READY => {
            let mut copy_text: Option<String> = None;
            UI.with(|slot| {
                if let Ok(mut borrow) = slot.try_borrow_mut() {
                    if let Some(rt) = borrow.as_mut() {
                        let ready = rt.shared_image_op.lock().ok().and_then(|mut g| g.take());
                        if let Some(op_res) = ready {
                            match op_res {
                                ImageOpResult::Panel {
                                    title,
                                    body,
                                    copy_to_clipboard,
                                } => {
                                    copy_text = copy_to_clipboard;
                                    rt.state.output_panel = Some(OutputPanel::new(title, body));
                                }
                                ImageOpResult::QrResults { items, status } => {
                                    rt.state.output_panel = None;
                                    rt.state.results = items;
                                    rt.state.selected_index = 0;
                                    rt.state.status_message = Some(status);
                                }
                                ImageOpResult::Status(msg) => {
                                    rt.state.output_panel = None;
                                    rt.state.status_message = Some(msg);
                                }
                            }
                            if rt.state.visible {
                                resize_and_redraw(hwnd, rt);
                            }
                        }
                    }
                }
            });
            if let Some(text) = copy_text {
                clipboard::set_text(hwnd, &text);
            }
            LRESULT(0)
        }
        WM_APP_UPDATE_READY => {
            let mut should_quit = false;
            UI.with(|slot| {
                if let Ok(mut borrow) = slot.try_borrow_mut() {
                    if let Some(rt) = borrow.as_mut() {
                        let ready = rt.shared_update.lock().ok().and_then(|mut g| g.take());
                        if let Some(outcome) = ready {
                            match outcome {
                                UpdateOutcome::Panel { title, body } => {
                                    rt.state.output_panel = Some(OutputPanel::new(title, body));
                                    if rt.state.visible {
                                        resize_and_redraw(hwnd, rt);
                                    }
                                }
                                UpdateOutcome::RestartingForUpdate => {
                                    should_quit = true;
                                }
                            }
                        }
                    }
                }
            });
            if should_quit {
                // SAFETY: New updated four.exe was spawned; exit current instance cleanly.
                unsafe { PostQuitMessage(0) };
            }
            LRESULT(0)
        }
        WM_APP_SYS_STATUS => {
            UI.with(|slot| {
                if let Ok(mut borrow) = slot.try_borrow_mut() {
                    if let Some(rt) = borrow.as_mut() {
                        let ready = rt.shared_sys.lock().ok().and_then(|mut g| g.take());
                        if let Some(msg) = ready {
                            rt.state.status_message = Some(msg);
                            if rt.state.visible {
                                resize_and_redraw(hwnd, rt);
                            }
                        }
                    }
                }
            });
            LRESULT(0)
        }
        WM_APP_PLUGIN_READY => {
            UI.with(|slot| {
                if let Ok(mut borrow) = slot.try_borrow_mut() {
                    if let Some(rt) = borrow.as_mut() {
                        let ready = rt
                            .shared_plugin_results
                            .lock()
                            .ok()
                            .and_then(|mut g| g.take());
                        if let Some((job_gen, items)) = ready {
                            if job_gen == rt.state.plugins.current_generation() {
                                rt.state.set_plugin_async_results(items);
                                if rt.state.visible {
                                    resize_and_redraw(hwnd, rt);
                                }
                            }
                        }
                    }
                }
            });
            LRESULT(0)
        }
        WM_APP_PLUGIN_ACTION_READY => {
            let outcome = UI.with(|slot| {
                slot.try_borrow()
                    .ok()
                    .and_then(|b| b.as_ref().and_then(|rt| rt.shared_plugin_action.lock().ok().and_then(|mut g| g.take())))
            });
            if let Some(outcome) = outcome {
                match outcome {
                    PluginActionOutcome::Copy { text, toast, hide } => {
                        clipboard::set_text(hwnd, &text);
                        if hide {
                            hide_window(hwnd);
                        } else {
                            set_ui_status(toast.unwrap_or_else(|| format!("Copied: {text}")));
                            UI.with(|slot| {
                                if let Ok(mut b) = slot.try_borrow_mut() {
                                    if let Some(rt) = b.as_mut() {
                                        if rt.state.visible {
                                            resize_and_redraw(hwnd, rt);
                                        }
                                    }
                                }
                            });
                        }
                    }
                    PluginActionOutcome::Paste { text } => {
                        clipboard::set_text(hwnd, &text);
                        hide_window(hwnd);
                        clipboard::paste_ctrl_v_delayed();
                    }
                    PluginActionOutcome::Panel { title, body } => {
                        UI.with(|slot| {
                            if let Ok(mut b) = slot.try_borrow_mut() {
                                if let Some(rt) = b.as_mut() {
                                    rt.state.output_panel = Some(OutputPanel::new(title, body));
                                    if rt.state.visible {
                                        resize_and_redraw(hwnd, rt);
                                    }
                                }
                            }
                        });
                    }
                    PluginActionOutcome::OpenUrl(url) => {
                        let _ = process_exec::launch_target(hwnd, &url, false);
                        hide_window(hwnd);
                    }
                    PluginActionOutcome::Toast(msg) => {
                        set_ui_status(msg);
                        UI.with(|slot| {
                            if let Ok(mut b) = slot.try_borrow_mut() {
                                if let Some(rt) = b.as_mut() {
                                    if rt.state.visible {
                                        resize_and_redraw(hwnd, rt);
                                    }
                                }
                            }
                        });
                    }
                }
            }
            LRESULT(0)
        }
        WM_APP_CONFIG_CHANGED => {
            reload_config_live(hwnd);
            LRESULT(0)
        }
        WM_APP_TRAY => {
            let event = (lparam.0 & 0xFFFF) as u32;
            match event {
                WM_LBUTTONUP => toggle_window(hwnd),
                WM_RBUTTONUP => tray::show_context_menu(hwnd),
                _ => {}
            }
            LRESULT(0)
        }
        WM_COMMAND => {
            let cmd_id = wparam.0 & 0xFFFF;
            match cmd_id {
                tray::MENU_ID_SHOW => show_window(hwnd),
                tray::MENU_ID_RELOAD => {
                    reload_config_live(hwnd);
                }
                tray::MENU_ID_OPEN_CONFIG => tray::open_config_folder(hwnd),
                tray::MENU_ID_CHECK_UPDATE => {
                    show_window(hwnd);
                    trigger_update(hwnd, true);
                    UI.with(|slot| {
                        if let Ok(mut b) = slot.try_borrow_mut() {
                            if let Some(rt) = b.as_mut() {
                                resize_and_redraw(hwnd, rt);
                            }
                        }
                    });
                }
                tray::MENU_ID_QUIT => {
                    // SAFETY: Requesting clean exit of our own message loop.
                    unsafe { PostQuitMessage(0) };
                }
                _ => {}
            }
            LRESULT(0)
        }
        WM_KEYDOWN => {
            handle_keydown(hwnd, wparam.0 as u16);
            LRESULT(0)
        }
        WM_CHAR => {
            if let Some(ch) = char::from_u32(wparam.0 as u32) {
                handle_char(hwnd, ch);
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            handle_mousemove(hwnd, lparam);
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            handle_lbuttonup(hwnd, lparam);
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            handle_mousewheel(hwnd, wparam);
            LRESULT(0)
        }
        WM_TIMER => {
            if wparam.0 == TIMER_CARET_BLINK {
                UI.with(|slot| {
                    if let Ok(mut borrow) = slot.try_borrow_mut() {
                        if let Some(rt) = borrow.as_mut() {
                            if rt.state.visible {
                                rt.state.caret_visible = !rt.state.caret_visible;
                                let scale = rt.current_dpi / 96.0;
                                let w = (rt.state.config.window.width * scale).round() as u32;
                                let h = (renderer::desired_logical_height(&rt.state) * scale)
                                    .round() as u32;
                                render_now(rt, w, h);
                            }
                        }
                    }
                });
            } else if wparam.0 == TIMER_FADE_IN {
                let mut done = false;
                UI.with(|slot| {
                    if let Ok(mut borrow) = slot.try_borrow_mut() {
                        if let Some(rt) = borrow.as_mut() {
                            if rt.state.visible {
                                rt.state.fade_alpha = (rt.state.fade_alpha + 0.26).min(1.0);
                                if rt.state.fade_alpha >= 0.999 {
                                    rt.state.fade_alpha = 1.0;
                                    done = true;
                                }
                                let scale = rt.current_dpi / 96.0;
                                let w = (rt.state.config.window.width * scale).round() as u32;
                                let h = (renderer::desired_logical_height(&rt.state) * scale)
                                    .round() as u32;
                                render_now(rt, w, h);
                            } else {
                                done = true;
                            }
                        }
                    }
                });
                if done {
                    // SAFETY: Kill the ~80 ms fade timer immediately once complete so idle CPU stays 0%!
                    unsafe {
                        let _ = KillTimer(Some(hwnd), TIMER_FADE_IN);
                    }
                }
            }
            LRESULT(0)
        }
        WM_ACTIVATE => {
            if (wparam.0 & 0xFFFF) as u32 == WA_INACTIVE {
                let should_hide = UI.with(|slot| {
                    slot.try_borrow()
                        .ok()
                        .and_then(|b| {
                            b.as_ref()
                                .map(|rt| rt.state.config.general.hide_on_focus_loss)
                        })
                        .unwrap_or(true)
                });
                if should_hide {
                    hide_window(hwnd);
                }
            }
            LRESULT(0)
        }
        WM_PAINT => {
            // DirectComposition handles presentation; validate the Win32 update region.
            // SAFETY: Validating the client rect prevents repeated WM_PAINT spinning.
            unsafe {
                let _ = ValidateRect(Some(hwnd), None);
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            // SAFETY: Exit message loop when window is destroyed.
            unsafe { PostQuitMessage(0) };
            LRESULT(0)
        }
        // SAFETY: Standard fallback for unhandled Win32 messages.
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}
