use std::sync::atomic::Ordering;
use std::time::Duration;

use rusqlite::OptionalExtension;
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{
    AppHandle, DragDropEvent, Emitter, LogicalPosition, LogicalSize, Manager, PhysicalPosition,
    State, WebviewUrl, WebviewWindow, WebviewWindowBuilder, WindowEvent,
};
use tauri_plugin_global_shortcut::{Code, GlobalShortcutExt, Modifiers, Shortcut, ShortcutState};

use crate::state::AppState;

pub const MAIN_LABEL: &str = "main";
pub const SENTINEL_LABEL: &str = "edge-sentinel";
pub const EDGE_HINT_LABEL: &str = "edge-hint";
pub const TRAY_MENU_LABEL: &str = "tray-menu";
pub const DOCK_MARGIN: f64 = 16.0;

/// 自定义托盘菜单窗口的逻辑尺寸，与 tray-menu.html 内容保持一致
const TRAY_MENU_WIDTH: f64 = 268.0;
const TRAY_MENU_HEIGHT: f64 = 312.0;
/// 菜单底边与光标之间留出的间距
const TRAY_MENU_GAP: f64 = 8.0;

/// 边缘感应参数缺省值，读取设置失败时回退
const DEFAULT_EDGE_WIDTH: i64 = 8;
const DEFAULT_EDGE_DELAY_MS: i64 = 150;
const DEFAULT_EDGE_ZONE_OFFSET_PERCENT: i64 = 0;
const DEFAULT_UI_SCALE_PERCENT: i64 = 100;

/// 右侧触发区位于屏幕垂直中间，高度取工作区的一半并限制在合理范围
const EDGE_ZONE_MIN_HEIGHT: f64 = 280.0;
const EDGE_ZONE_MAX_HEIGHT: f64 = 640.0;

/// 计算右侧触发区的逻辑高度；ui_scale 会同步放大或缩小触发区
pub fn edge_zone_height(work_height: f64, ui_scale: f64) -> f64 {
    let base = (work_height * 0.5).clamp(EDGE_ZONE_MIN_HEIGHT, EDGE_ZONE_MAX_HEIGHT);
    (base * ui_scale).clamp(120.0, work_height * 0.9)
}

/// 触发区在屏幕上的物理上下边界（top 含、bottom 不含）
pub fn edge_zone_vertical(
    area_y: i32,
    area_height: u32,
    scale: f64,
    offset_percent: i64,
    ui_scale: f64,
) -> (i32, i32) {
    let work_height = area_height as f64 / scale;
    let zone_height = (edge_zone_height(work_height, ui_scale) * scale).min(area_height as f64);
    let center = area_y as f64
        + area_height as f64 / 2.0
        + area_height as f64 * (offset_percent as f64 / 100.0);
    let min_top = area_y as f64;
    let max_top = (area_y as f64 + area_height as f64 - zone_height).max(min_top);
    let top = (center - zone_height / 2.0)
        .round()
        .clamp(min_top, max_top);
    (top as i32, top as i32 + zone_height.round() as i32)
}

/// 当前设置下触发区的逻辑顶部与逻辑高度
fn edge_zone_logical_bounds(
    app: &AppHandle,
    area_y: i32,
    area_height: u32,
    scale: f64,
) -> (f64, f64) {
    let state = app.state::<AppState>();
    let ui_scale = state.ui_scale_percent.load(Ordering::SeqCst) as f64 / 100.0;
    let offset = state.edge_zone_offset_percent.load(Ordering::SeqCst);
    let work_height = area_height as f64 / scale;
    let area_top = area_y as f64 / scale;
    let height = edge_zone_height(work_height, ui_scale);
    let y = area_top
        + (work_height - height) / 2.0
        + work_height * (offset as f64 / 100.0);
    let max_y = (area_top + work_height - height).max(area_top);
    (y.clamp(area_top, max_y), height)
}

const MAIN_WIDTH: f64 = 440.0;
const MAIN_HEIGHT: f64 = 720.0;
const DEFAULT_SHORTCUT: &str = "Alt+Space";
const DOCK_DELAY_MS: u64 = 500;

/// 取窗口所在显示器的工作区（物理像素）与缩放系数；失败时回退主显示器
fn work_area(
    window: &WebviewWindow,
) -> Option<(PhysicalPosition<i32>, tauri::PhysicalSize<u32>, f64)> {
    let monitor = window
        .current_monitor()
        .ok()
        .flatten()
        .or_else(|| window.primary_monitor().ok().flatten())?;
    let area = monitor.work_area();
    Some((area.position, area.size, monitor.scale_factor()))
}

/// 窗口物理尺寸，读取失败时按逻辑尺寸换算
fn physical_window_size(window: &WebviewWindow, scale: f64) -> (u32, u32) {
    match window.inner_size() {
        Ok(size) => (size.width, size.height),
        Err(_) => (
            (MAIN_WIDTH * scale).round() as u32,
            (MAIN_HEIGHT * scale).round() as u32,
        ),
    }
}

/// 停靠到工作区右侧，垂直居中，右边距 16 逻辑像素
pub fn dock_main(window: &WebviewWindow) -> tauri::Result<()> {
    let Some((origin, area, scale)) = work_area(window) else {
        return Ok(());
    };

    let (width, height) = physical_window_size(window, scale);
    let margin = (DOCK_MARGIN * scale).round() as i64;
    let origin_x = origin.x as i64;
    let origin_y = origin.y as i64;

    let desired_x = origin_x + area.width as i64 - width as i64 - margin;
    let desired_y = origin_y + (area.height as i64 - height as i64) / 2;
    let max_x = origin_x + area.width as i64 - width as i64;
    let max_y = origin_y + area.height as i64 - height as i64;

    let x = desired_x.clamp(origin_x, max_x.max(origin_x));
    let y = desired_y.clamp(origin_y, max_y.max(origin_y));

    window.set_position(PhysicalPosition::new(x as i32, y as i32))
}

/// 读取当前主题色，用于初始化触发区提示窗口
fn current_accent_color(app: &AppHandle) -> String {
    let fallback = "#6c5ce7".to_string();
    let state = app.state::<AppState>();
    let Ok(conn) = state.db.lock() else {
        return fallback;
    };
    conn.query_row(
        "SELECT value FROM settings WHERE key = 'accent_color'",
        [],
        |row| row.get::<_, String>(0),
    )
    .ok()
    .filter(|value| {
        value.len() == 7
            && value.starts_with('#')
            && value[1..].chars().all(|ch| ch.is_ascii_hexdigit())
    })
    .unwrap_or(fallback)
}

/// 读取当前界面语言，用于让托盘菜单跟随语言设置
fn current_language(app: &AppHandle) -> String {
    let state = app.state::<AppState>();
    let Ok(conn) = state.db.lock() else {
        return "zh-CN".to_string();
    };
    conn.query_row("SELECT value FROM settings WHERE key = 'language'", [], |row| {
        row.get::<_, String>(0)
    })
    .ok()
    .filter(|value| matches!(value.as_str(), "zh-CN" | "en-US"))
    .unwrap_or_else(|| "zh-CN".to_string())
}

/// 读取当前主题设置，用于让托盘菜单跟随应用主题
fn current_theme(app: &AppHandle) -> String {
    let state = app.state::<AppState>();
    let Ok(conn) = state.db.lock() else {
        return "system".to_string();
    };
    conn.query_row("SELECT value FROM settings WHERE key = 'theme'", [], |row| {
        row.get::<_, String>(0)
    })
    .ok()
    .filter(|value| matches!(value.as_str(), "light" | "dark" | "system"))
    .unwrap_or_else(|| "system".to_string())
}

/// 更新触发区提示窗口的虚线颜色
pub fn set_edge_hint_accent(app: &AppHandle, color: &str) {
    let Some(hint) = app.get_webview_window(EDGE_HINT_LABEL) else {
        return;
    };
    let script = format!(
        "document.documentElement.style.setProperty('--hint-accent', '{}')",
        color
    );
    if let Err(err) = hint.eval(&script) {
        log::warn!("更新触发区提示颜色失败：{err}");
    }
}

/// 按界面缩放设置调整主窗口尺寸，并保持右侧停靠
pub fn update_main_window_layout(app: &AppHandle) -> Result<(), String> {
    let Some(window) = app.get_webview_window(MAIN_LABEL) else {
        return Ok(());
    };
    let Some((origin, area, scale)) = work_area(&window) else {
        return Ok(());
    };

    let ui_scale = app.state::<AppState>().ui_scale_percent.load(Ordering::SeqCst) as f64 / 100.0;
    let margin = DOCK_MARGIN;
    let max_width = (area.width as f64 / scale - margin * 2.0).max(320.0);
    let max_height = (area.height as f64 / scale - 8.0).max(400.0);
    let width = (MAIN_WIDTH * ui_scale).min(max_width);
    let height = (MAIN_HEIGHT * ui_scale).min(max_height);

    window
        .set_size(LogicalSize::new(width, height))
        .map_err(|err| format!("设置主窗口尺寸失败：{err}"))?;
    // 同步缩放 WebView 内容，避免只放大窗口而界面元素不变
    window
        .set_zoom(ui_scale)
        .map_err(|err| format!("设置主窗口缩放失败：{err}"))?;

    let physical_width = (width * scale).round() as i64;
    let physical_height = (height * scale).round() as i64;
    let margin_px = (margin * scale).round() as i64;
    let origin_x = origin.x as i64;
    let origin_y = origin.y as i64;
    let desired_x = origin_x + area.width as i64 - physical_width - margin_px;
    let desired_y = origin_y + (area.height as i64 - physical_height) / 2;
    let max_x = origin_x + area.width as i64 - physical_width;
    let max_y = origin_y + area.height as i64 - physical_height;
    let x = desired_x.clamp(origin_x, max_x.max(origin_x));
    let y = desired_y.clamp(origin_y, max_y.max(origin_y));

    window
        .set_position(PhysicalPosition::new(x as i32, y as i32))
        .map_err(|err| format!("设置主窗口位置失败：{err}"))
}

/// 无焦点显示窗口，避免抢占当前前台窗口的焦点
#[cfg(windows)]
pub fn show_no_activate(window: &WebviewWindow) -> tauri::Result<()> {
    use windows::Win32::UI::WindowsAndMessaging::{
        SetWindowPos, ShowWindow, HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
        SWP_SHOWWINDOW, SW_SHOWNOACTIVATE,
    };

    let hwnd = window.hwnd()?;
    // SAFETY: hwnd 由 Tauri 窗口提供，调用期间窗口保持存活；
    // ShowWindow/SetWindowPos 仅改变窗口可见性与 Z 序，不涉及内存所有权转移。
    unsafe {
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        let _ = SetWindowPos(
            hwnd,
            Some(HWND_TOPMOST),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
    }
    Ok(())
}

#[cfg(not(windows))]
pub fn show_no_activate(window: &WebviewWindow) -> tauri::Result<()> {
    window.show()
}

/// 让 Windows 11 对顶层窗口做圆角裁剪，避免亚克力背景在 CSS 圆角外露出直角。
/// Windows 10 不支持该属性，调用失败时静默忽略。
#[cfg(windows)]
pub fn round_window_corners(window: &WebviewWindow) {
    use windows::Win32::Graphics::Dwm::{
        DwmSetWindowAttribute, DWM_WINDOW_CORNER_PREFERENCE, DWMWA_WINDOW_CORNER_PREFERENCE,
        DWMWCP_ROUND,
    };

    let Ok(hwnd) = window.hwnd() else {
        return;
    };
    let preference = DWMWCP_ROUND;
    // SAFETY: hwnd 由 Tauri 窗口提供，属性值指针指向栈上有效数据。
    let result = unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            &preference as *const DWM_WINDOW_CORNER_PREFERENCE as *const _,
            std::mem::size_of::<DWM_WINDOW_CORNER_PREFERENCE>() as u32,
        )
    };
    if let Err(err) = result {
        log::warn!("设置窗口圆角失败（Windows 10 可忽略）：{err}");
    }
}

#[cfg(not(windows))]
pub fn round_window_corners(_window: &WebviewWindow) {}

/// 运行时强制关闭 WebView2 通用自动填充，作为配置项之外的兜底。
#[cfg(windows)]
pub fn disable_webview_autofill(window: &WebviewWindow) {
    use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2Settings4;
    use windows_core::Interface;

    let result = window.with_webview(|webview| {
        let controller = webview.controller();
        // SAFETY: 仅在 WebView2 完成初始化后调用，接口指针有效。
        unsafe {
            let Ok(core) = controller.CoreWebView2() else {
                log::warn!("读取 WebView2 实例失败，跳过自动填充设置");
                return;
            };
            let Ok(settings) = core.Settings() else {
                log::warn!("读取 WebView2 设置失败，跳过自动填充设置");
                return;
            };
            let Ok(settings4) = settings.cast::<ICoreWebView2Settings4>() else {
                log::warn!("当前 WebView2 运行时不支持自动填充设置");
                return;
            };
            let mut enabled = windows_core::BOOL::from(true);
            if settings4.IsGeneralAutofillEnabled(&mut enabled).is_ok() {
                log::info!("WebView2 通用自动填充：{}", enabled.as_bool());
            }
            if let Err(err) = settings4.SetIsGeneralAutofillEnabled(false) {
                log::warn!("关闭 WebView2 通用自动填充失败：{err}");
            }
        }
    });
    if let Err(err) = result {
        log::warn!("访问 WebView2 平台句柄失败：{err}");
    }
}

/// 隐藏主窗口并广播可见性变化
pub fn hide_main_window_impl(app: &AppHandle) -> Result<(), String> {
    app.state::<AppState>()
        .preview_open
        .store(false, Ordering::SeqCst);

    let window = app
        .get_webview_window(MAIN_LABEL)
        .ok_or_else(|| "主窗口不存在".to_string())?;

    log::info!(
        "隐藏主窗口：visible_before={:?}",
        window.is_visible().unwrap_or(false)
    );

    if let Err(err) = window.hide() {
        log::error!("Tauri 隐藏窗口失败：{err}");
    }

    // 窗口使用 Win32 显示（SW_SHOWNOACTIVATE），Tauri 内部可见状态可能未同步；
    // 这里再用 Win32 隐藏一次，确保按钮/Esc 始终生效。
    #[cfg(windows)]
    {
        use windows::Win32::UI::WindowsAndMessaging::{ShowWindow, SW_HIDE};
        if let Ok(hwnd) = window.hwnd() {
            // SAFETY: hwnd 由 Tauri 窗口提供；ShowWindow(SW_HIDE) 只改变可见性。
            unsafe {
                let _ = ShowWindow(hwnd, SW_HIDE);
            }
        }
    }

    log::info!(
        "隐藏主窗口完成：visible_after={:?}",
        window.is_visible().unwrap_or(false)
    );

    if let Err(err) = app.emit("main-visible", false) {
        log::warn!("发送 main-visible 事件失败：{err}");
    }
    Ok(())
}

/// 读取主窗口真实可见性；Win32 显示后 Tauri 内部状态可能未同步
pub fn main_window_is_visible(app: &AppHandle) -> bool {
    let Some(window) = app.get_webview_window(MAIN_LABEL) else {
        return false;
    };

    #[cfg(windows)]
    {
        if let Ok(hwnd) = window.hwnd() {
            use windows::Win32::UI::WindowsAndMessaging::IsWindowVisible;
            // SAFETY: 只读取系统窗口的可见状态，不涉及所有权。
            return unsafe { IsWindowVisible(hwnd).as_bool() };
        }
    }

    window.is_visible().unwrap_or(false)
}

/// 可见且未最小化时隐藏，否则停靠后无焦点显示
pub fn toggle_main_window_impl(app: &AppHandle) -> Result<(), String> {
    let window = app
        .get_webview_window(MAIN_LABEL)
        .ok_or_else(|| "主窗口不存在".to_string())?;

    let visible = main_window_is_visible(app);
    let minimized = window.is_minimized().unwrap_or(false);

    if visible && !minimized {
        return hide_main_window_impl(app);
    }

    dock_main(&window).map_err(|err| format!("停靠主窗口失败：{err}"))?;
    show_no_activate(&window).map_err(|err| format!("显示主窗口失败：{err}"))?;
    // 快捷键/托盘呼出视为完全打开，不随鼠标离开自动隐藏
    app.state::<AppState>()
        .preview_open
        .store(false, Ordering::SeqCst);

    if let Err(err) = app.emit("main-visible", true) {
        log::warn!("发送 main-visible 事件失败：{err}");
    }
    Ok(())
}

fn set_drag_active(app: &AppHandle, active: bool) {
    app.state::<AppState>()
        .drag_active
        .store(active, Ordering::SeqCst);
}

fn emit_drag_active(app: &AppHandle, active: bool) {
    if let Err(err) = app.emit("drag-active", active) {
        log::warn!("发送 drag-active 事件失败：{err}");
    }
}

fn emit_files_dropped(app: &AppHandle, paths: &[std::path::PathBuf]) {
    let files: Vec<String> = paths
        .iter()
        .map(|path| path.to_string_lossy().into_owned())
        .collect();
    if let Err(err) = app.emit("files-dropped", files) {
        log::warn!("发送 files-dropped 事件失败：{err}");
    }
}

/// 拖入窗口：进入拖拽态（显示描边，并暂停边缘悬停预览）
pub(crate) fn handle_drag_enter(app: &AppHandle) {
    set_drag_active(app, true);
    emit_drag_active(app, true);
}

/// 拖拽离开窗口：退出拖拽态并复位停靠位
pub(crate) fn handle_drag_leave(app: &AppHandle) {
    set_drag_active(app, false);
    emit_drag_active(app, false);
    schedule_dock_reset(app.clone(), DOCK_DELAY_MS);
}

/// 放下文件：退出拖拽态、导入文件并复位停靠位
pub(crate) fn handle_drag_drop(app: &AppHandle, paths: &[std::path::PathBuf]) {
    set_drag_active(app, false);
    emit_drag_active(app, false);
    if !paths.is_empty() {
        emit_files_dropped(app, paths);
    }
    // 拖放属于明确交互，固定窗口，避免鼠标移开后被预览逻辑隐藏
    app.state::<AppState>()
        .preview_open
        .store(false, Ordering::SeqCst);
    schedule_dock_reset(app.clone(), DOCK_DELAY_MS);
}

/// 延迟复位停靠位；期间若再次进入拖拽则跳过
fn schedule_dock_reset(app: AppHandle, delay_ms: u64) {
    let spawned = std::thread::Builder::new()
        .name("dock-reset".to_string())
        .spawn(move || {
            std::thread::sleep(Duration::from_millis(delay_ms));
            if app.state::<AppState>().drag_active.load(Ordering::SeqCst) {
                return;
            }
            if let Some(window) = app.get_webview_window(MAIN_LABEL) {
                if let Err(err) = dock_main(&window) {
                    log::warn!("拖拽结束后停靠主窗口失败：{err}");
                }
            }
        });

    if let Err(err) = spawned {
        log::warn!("启动停靠复位线程失败：{err}");
    }
}

/// 主窗口拖拽事件：进入时吸顶居中，离开/放下后复位停靠
pub fn register_main_window_events(app: &AppHandle, window: &WebviewWindow) {
    let app_handle = app.clone();
    window.on_window_event(move |event| match event {
        WindowEvent::DragDrop(drag_event) => match drag_event {
            DragDropEvent::Enter { .. } => {
                // 主窗口已经可见时不要移动窗口：移动会让光标脱离窗口，
                // OLE 拖拽随即触发 Leave，导致文件永远放不下来。
                // 吸顶居中只用于从边缘感应区呼出窗口的场景。
                log::info!("主窗口拖入");
                handle_drag_enter(&app_handle);
            }
            DragDropEvent::Leave => {
                handle_drag_leave(&app_handle);
            }
            DragDropEvent::Drop { paths, .. } => {
                log::info!("主窗口放下文件：{:?}", paths);
                handle_drag_drop(&app_handle, paths);
            }
            _ => {}
        },
        // 点击窗口内部会获得焦点，此时视为完全打开
        WindowEvent::Focused(true) => {
            app_handle
                .state::<AppState>()
                .preview_open
                .store(false, Ordering::SeqCst);
        }
        WindowEvent::CloseRequested { api, .. } => {
            api.prevent_close();
            request_quit(&app_handle);
        }
        _ => {}
    });
}

/// 感应窗口拖拽事件：呼出主窗口并把文件列表交给前端
pub fn register_sentinel_events(app: &AppHandle, sentinel: &WebviewWindow) {
    let app_handle = app.clone();
    sentinel.on_window_event(move |event| {
        let WindowEvent::DragDrop(drag_event) = event else {
            return;
        };

        match drag_event {
            DragDropEvent::Enter { .. } => {
                reveal_main(&app_handle);
                handle_drag_enter(&app_handle);
            }
            DragDropEvent::Drop { paths, .. } => {
                reveal_main(&app_handle);
                handle_drag_drop(&app_handle, paths);
            }
            _ => {}
        }
    });
}

fn reveal_main_with_mode(app: &AppHandle, preview: bool) {
    let Some(window) = app.get_webview_window(MAIN_LABEL) else {
        return;
    };
    if let Err(err) = dock_main(&window) {
        log::warn!("停靠主窗口失败：{err}");
    }
    if let Err(err) = show_no_activate(&window) {
        log::warn!("显示主窗口失败：{err}");
        return;
    }
    app.state::<AppState>()
        .preview_open
        .store(preview, Ordering::SeqCst);
    // 窗口显示后 WebView2 的子窗口才稳定存在，此时重新注册文件投放目标
    crate::commands::dragdrop::install(app.clone());
    if let Err(err) = app.emit("main-visible", true) {
        log::warn!("发送 main-visible 事件失败：{err}");
    }
}

/// 完全打开：快捷键、托盘或拖入文件时使用
pub fn reveal_main(app: &AppHandle) {
    reveal_main_with_mode(app, false);
}

/// 边缘悬停临时呼出：鼠标离开窗口后自动隐藏
pub fn reveal_main_peek(app: &AppHandle) {
    reveal_main_with_mode(app, true);
}

/// 点击窗口或托盘打开后固定窗口，不再随鼠标离开隐藏
#[tauri::command]
pub fn pin_main_window(app: AppHandle) {
    app.state::<AppState>()
        .preview_open
        .store(false, Ordering::SeqCst);
}

fn open_view(app: &AppHandle, view: &str) {
    reveal_main(app);
    if let Err(err) = app.emit("open-view", view) {
        log::warn!("发送 open-view 事件失败：{err}");
    }
}

#[cfg(windows)]
fn confirm_quit_with_temp_notes(count: usize) -> bool {
    use windows::core::PCWSTR;
    use windows::Win32::UI::WindowsAndMessaging::{
        MessageBoxW, MB_ICONWARNING, MB_TOPMOST, MB_YESNO, IDYES,
    };

    let text = format!(
        "还有 {count} 条临时便签未升华，关闭后将会丢失。\n\n仍要关闭 CraftingTable 吗？"
    );
    let title: Vec<u16> = "关闭 CraftingTable"
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let message: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();

    // SAFETY: 两个宽字符串在调用期间有效；MessageBoxW 不转移所有权。
    let choice = unsafe {
        MessageBoxW(
            None,
            PCWSTR(message.as_ptr()),
            PCWSTR(title.as_ptr()),
            MB_YESNO | MB_ICONWARNING | MB_TOPMOST,
        )
    };
    choice == IDYES
}

#[cfg(not(windows))]
fn confirm_quit_with_temp_notes(_count: usize) -> bool {
    true
}

/// 退出应用；有未升华临时便签时先弹窗确认
pub fn request_quit(app: &AppHandle) {
    let count = app
        .state::<AppState>()
        .temp_notes
        .lock()
        .map(|notes| notes.len())
        .unwrap_or(0);

    if count > 0 && !confirm_quit_with_temp_notes(count) {
        log::info!("用户取消退出（仍有 {count} 条临时便签）");
        return;
    }

    log::info!("CraftingTable 退出");
    app.exit(0);
}

/// 创建系统托盘图标；右键由自定义菜单窗口处理，左键呼出主窗口
pub fn create_tray(app: &AppHandle) -> tauri::Result<()> {
    let mut builder = TrayIconBuilder::with_id("main-tray")
        .tooltip("CraftingTable")
        .show_menu_on_left_click(false)
        .on_tray_icon_event(|tray, event| match event {
            TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } => reveal_main(tray.app_handle()),
            TrayIconEvent::Click {
                button: MouseButton::Right,
                button_state: MouseButtonState::Up,
                position,
                ..
            } => show_tray_menu(tray.app_handle(), position),
            _ => {}
        });

    let icon = {
        #[cfg(windows)]
        {
            tauri::image::Image::from_app_icon_resource(32)
                .ok()
                .or_else(|| app.default_window_icon().cloned())
        }
        #[cfg(not(windows))]
        {
            app.default_window_icon().cloned()
        }
    };
    if let Some(icon) = icon {
        builder = builder.icon(icon);
    }

    builder.build(app)?;
    log::info!("系统托盘图标已创建");
    Ok(())
}

/// 关机/注销被取消后重建主窗口。
///
/// 系统结束会话时会中断 WebView2 的渲染表面，仅重新应用亚克力无法恢复界面；
/// 与托盘菜单一致，丢弃旧的 WebView2 实例并重新创建窗口。
///
/// 销毁与重建分两步执行：`destroy` 只是向事件循环投递消息，需要留出处理时间。
pub fn destroy_main_and_tray_menu(app: &AppHandle) {
    if let Some(main) = app.get_webview_window(MAIN_LABEL) {
        if let Err(err) = main.destroy() {
            log::warn!("销毁主窗口失败：{err}");
        }
    }
    if let Some(menu) = app.get_webview_window(TRAY_MENU_LABEL) {
        if let Err(err) = menu.destroy() {
            log::warn!("销毁托盘菜单窗口失败：{err}");
        }
    }
}

/// 重建被会话结束破坏的主窗口 WebView2，并按原可见状态恢复显示。
pub fn rebuild_main_window(app: &AppHandle, was_visible: bool) -> Result<(), String> {
    let main = WebviewWindowBuilder::new(app, MAIN_LABEL, WebviewUrl::App("index.html".into()))
        .title("CraftingTable")
        .inner_size(MAIN_WIDTH, MAIN_HEIGHT)
        .resizable(false)
        .decorations(false)
        .transparent(true)
        .always_on_top(true)
        .skip_taskbar(true)
        .focused(false)
        .visible(false)
        .shadow(false)
        .general_autofill_enabled(false)
        .build()
        .map_err(|err| format!("重建主窗口失败：{err}"))?;

    if let Err(err) = window_vibrancy::apply_acrylic(&main, None) {
        log::warn!("重建主窗口后应用亚克力失败：{err}");
    }
    round_window_corners(&main);
    if let Err(err) = update_main_window_layout(app) {
        log::warn!("重建主窗口后布局失败：{err}");
    }
    register_main_window_events(app, &main);
    // 新窗口拥有新的 HWND，需要重新挂上关机保护
    crate::commands::shutdown::install_shutdown_guard(app);

    if was_visible {
        if let Err(err) = dock_main(&main) {
            log::warn!("重建主窗口后停靠失败：{err}");
        }
        if let Err(err) = show_no_activate(&main) {
            log::warn!("重建主窗口后显示失败：{err}");
        }
        if let Err(err) = app.emit("main-visible", true) {
            log::warn!("重建主窗口后发送 main-visible 失败：{err}");
        }
    }

    // WebView2 子窗口可能晚于窗口创建，延迟补注册拖放目标与自动填充设置
    let handle = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(800));
        super::dragdrop::install(handle.clone());
        let main_handle = handle.clone();
        if let Err(err) = handle.run_on_main_thread(move || {
            if let Some(main) = main_handle.get_webview_window(MAIN_LABEL) {
                disable_webview_autofill(&main);
            }
        }) {
            log::warn!("重建主窗口后安排自动填充设置失败：{err}");
        }
    });

    Ok(())
}

/// 创建托盘右键菜单窗口：无边框、置顶、实底，启动时隐藏
pub fn create_tray_menu_window(app: &AppHandle) -> Result<(), String> {
    if app.get_webview_window(TRAY_MENU_LABEL).is_some() {
        return Ok(());
    }

    // 版本号由 Rust 注入，避免菜单中的版本号与安装包版本脱节
    let version = app.package_info().version.to_string();
    let version_script = format!("window.__CRAFTINGTABLE_VERSION__ = {version:?};");

    let menu = WebviewWindowBuilder::new(
        app,
        TRAY_MENU_LABEL,
        WebviewUrl::App("tray-menu.html".into()),
    )
    .initialization_script(&version_script)
    .inner_size(TRAY_MENU_WIDTH, TRAY_MENU_HEIGHT)
    .decorations(false)
    // 不做透明窗口：实底绘制可避免 WebView2 灰色底透出
    .transparent(false)
    .always_on_top(true)
    .skip_taskbar(true)
    .focused(false)
    .visible(false)
    .shadow(false)
    .resizable(false)
    .build()
    .map_err(|err| format!("创建托盘菜单窗口失败：{err}"))?;

    // Windows 11 下由 DWM 裁出圆角，Windows 10 保持直角
    round_window_corners(&menu);

    let handle = app.clone();
    menu.on_window_event(move |event| match event {
        // 点击菜单外任意位置会失去焦点，此时收起菜单
        WindowEvent::Focused(false) => hide_tray_menu(&handle),
        WindowEvent::CloseRequested { api, .. } => {
            api.prevent_close();
            hide_tray_menu(&handle);
        }
        _ => {}
    });

    Ok(())
}

/// 隐藏托盘菜单
fn hide_tray_menu(app: &AppHandle) {
    let Some(menu) = app.get_webview_window(TRAY_MENU_LABEL) else {
        return;
    };
    if let Err(err) = menu.hide() {
        log::warn!("隐藏托盘菜单失败：{err}");
    }
}

/// 在托盘图标上方显示右键菜单，按光标位置对齐并限制在工作区内
fn show_tray_menu(app: &AppHandle, cursor: PhysicalPosition<f64>) {
    let Some(menu) = app.get_webview_window(TRAY_MENU_LABEL) else {
        log::warn!("托盘菜单窗口尚未创建，忽略右键事件");
        return;
    };

    let monitor = app
        .monitor_from_point(cursor.x, cursor.y)
        .ok()
        .flatten()
        .or_else(|| app.primary_monitor().ok().flatten());
    let scale = monitor.as_ref().map(|m| m.scale_factor()).unwrap_or(1.0);

    let width = (TRAY_MENU_WIDTH * scale).round() as i64;
    let height = (TRAY_MENU_HEIGHT * scale).round() as i64;
    let gap = (TRAY_MENU_GAP * scale).round() as i64;

    // 默认在光标左上方展开，避免遮挡任务栏
    let mut x = cursor.x.round() as i64 - width;
    let mut y = cursor.y.round() as i64 - height - gap;

    if let Some(monitor) = monitor.as_ref() {
        let area = monitor.work_area();
        let min_x = area.position.x as i64;
        let min_y = area.position.y as i64;
        let max_x = (min_x + area.size.width as i64 - width).max(min_x);
        let max_y = (min_y + area.size.height as i64 - height).max(min_y);
        x = x.clamp(min_x, max_x);
        y = y.clamp(min_y, max_y);
    }

    if let Err(err) = menu.set_position(PhysicalPosition::new(x as i32, y as i32)) {
        log::warn!("设置托盘菜单位置失败：{err}");
    }

    // 每次显示前同步主题色、主题与语言
    let accent = current_accent_color(app);
    let theme = current_theme(app);
    let language = current_language(app);
    let script = format!(
        "document.documentElement.style.setProperty('--menu-accent', '{accent}');\
         document.documentElement.dataset.theme = '{theme}';\
         if (window.applyLanguage) window.applyLanguage('{language}');"
    );
    if let Err(err) = menu.eval(&script) {
        log::warn!("更新托盘菜单样式失败：{err}");
    }

    if let Err(err) = menu.show() {
        log::warn!("显示托盘菜单失败：{err}");
        return;
    }
    if let Err(err) = menu.set_focus() {
        log::warn!("聚焦托盘菜单失败：{err}");
    }
}

/// 托盘菜单项点击：先关闭菜单，再执行对应动作
#[tauri::command]
pub fn tray_menu_action(app: AppHandle, action: String) {
    hide_tray_menu(&app);
    match action.as_str() {
        "view-notes" => open_view(&app, "notes"),
        "view-files" => open_view(&app, "files"),
        "view-clipboard" => open_view(&app, "clipboard"),
        "view-actions" => open_view(&app, "actions"),
        "open-settings" => {
            reveal_main(&app);
            if let Err(err) = app.emit("open-settings", ()) {
                log::warn!("发送 open-settings 事件失败：{err}");
            }
        }
        "quit" => request_quit(&app),
        "close" => {}
        _ => log::warn!("未知的托盘菜单动作：{action}"),
    }
}

/// 读取一个整数设置项，缺失或越界时回退默认值并记录告警
fn read_edge_int_setting(
    conn: &rusqlite::Connection,
    key: &str,
    default: i64,
    min: i64,
    max: i64,
) -> i64 {
    let stored = conn
        .query_row("SELECT value FROM settings WHERE key = ?1", [key], |row| {
            row.get::<_, String>(0)
        })
        .optional();

    match stored {
        Ok(Some(value)) => match value.parse::<i64>() {
            Ok(number) if (min..=max).contains(&number) => number,
            _ => {
                log::warn!("设置项 {key} 的值无效（{value}），使用默认值 {default}");
                default
            }
        },
        Ok(None) => {
            log::warn!("缺少设置项 {key}，使用默认值 {default}");
            default
        }
        Err(err) => {
            log::warn!("读取设置项 {key} 失败（{err}），使用默认值 {default}");
            default
        }
    }
}

/// 从 settings 表载入边缘感应宽度、触发延迟与布局参数到 AppState
pub fn load_edge_settings(app: &AppHandle) {
    let (width, delay, offset, ui_scale) = {
        let app_state = app.state::<AppState>();
        let loaded = match app_state.db.lock() {
            Ok(conn) => (
                read_edge_int_setting(&conn, "edge_sense_width", DEFAULT_EDGE_WIDTH, 1, 64),
                read_edge_int_setting(
                    &conn,
                    "edge_trigger_delay_ms",
                    DEFAULT_EDGE_DELAY_MS,
                    0,
                    2000,
                ),
                read_edge_int_setting(
                    &conn,
                    "edge_zone_offset_percent",
                    DEFAULT_EDGE_ZONE_OFFSET_PERCENT,
                    -40,
                    40,
                ),
                read_edge_int_setting(
                    &conn,
                    "ui_scale_percent",
                    DEFAULT_UI_SCALE_PERCENT,
                    80,
                    140,
                ),
            ),
            Err(_) => {
                log::warn!("读取边缘感应设置失败：数据库连接锁不可用，使用默认值");
                (
                    DEFAULT_EDGE_WIDTH,
                    DEFAULT_EDGE_DELAY_MS,
                    DEFAULT_EDGE_ZONE_OFFSET_PERCENT,
                    DEFAULT_UI_SCALE_PERCENT,
                )
            }
        };
        loaded
    };

    let app_state = app.state::<AppState>();
    app_state.edge_sense_width.store(width, Ordering::SeqCst);
    app_state
        .edge_trigger_delay_ms
        .store(delay, Ordering::SeqCst);
    app_state
        .edge_zone_offset_percent
        .store(offset, Ordering::SeqCst);
    app_state
        .ui_scale_percent
        .store(ui_scale, Ordering::SeqCst);
    log::info!(
        "边缘感应设置：宽度 {width}px，触发延迟 {delay}ms，垂直偏移 {offset}%，界面缩放 {ui_scale}%"
    );
}

/// 按当前感应宽度与主显示器工作区重设感应窗口的位置和尺寸
pub fn update_sentinel_geometry(app: &AppHandle) -> Result<(), String> {
    let Some(sentinel) = app.get_webview_window(SENTINEL_LABEL) else {
        return Ok(());
    };

    let monitor = sentinel
        .current_monitor()
        .ok()
        .flatten()
        .or_else(|| app.primary_monitor().ok().flatten())
        .ok_or_else(|| "无法获取显示器信息".to_string())?;

    let scale = monitor.scale_factor();
    let area = monitor.work_area();
    let width = app.state::<AppState>().edge_sense_width.load(Ordering::SeqCst) as f64;
    let (y, height) = edge_zone_logical_bounds(app, area.position.y, area.size.height, scale);
    let x = area.position.x as f64 / scale + area.size.width as f64 / scale - width;

    sentinel
        .set_position(LogicalPosition::new(x, y))
        .map_err(|err| format!("设置感应窗口位置失败：{err}"))?;
    sentinel
        .set_size(LogicalSize::new(width, height))
        .map_err(|err| format!("设置感应窗口尺寸失败：{err}"))?;

    if let Some(hint) = app.get_webview_window(EDGE_HINT_LABEL) {
        let _ = hint.set_position(LogicalPosition::new(x, y));
        let _ = hint.set_size(LogicalSize::new(width, height));
    }
    Ok(())
}

/// 当前触发区在屏幕上的物理像素矩形：x, y, width, height
fn edge_hint_physical_rect(app: &AppHandle) -> Option<(i32, i32, i32, i32)> {
    let monitor = app
        .primary_monitor()
        .ok()
        .flatten()
        .or_else(|| {
            app.get_webview_window(MAIN_LABEL)
                .and_then(|window| window.current_monitor().ok().flatten())
        })?;
    let scale = monitor.scale_factor();
    let area = monitor.work_area();
    let state = app.state::<AppState>();
    let sense_width = state.edge_sense_width.load(Ordering::SeqCst);
    let offset = state.edge_zone_offset_percent.load(Ordering::SeqCst);
    let ui_scale = state.ui_scale_percent.load(Ordering::SeqCst) as f64 / 100.0;
    let (top, bottom) =
        edge_zone_vertical(area.position.y, area.size.height, scale, offset, ui_scale);
    let width = (sense_width as f64 * scale).round().max(1.0) as i32;
    let right = area.position.x + area.size.width as i32;
    let height = (bottom - top).max(1);
    Some((right - width, top, width, height))
}

/// 拖拽时显示/隐藏右侧触发区的虚线提示窗口
pub fn set_edge_hint_visible(app: &AppHandle, visible: bool) {
    let Some(hint) = app.get_webview_window(EDGE_HINT_LABEL) else {
        return;
    };
    let result = if visible {
        // 显示前同步一次主题色，避免提示窗口沿用启动时的旧颜色
        set_edge_hint_accent(app, &current_accent_color(app));
        let rect = edge_hint_physical_rect(app);
        show_edge_hint_at(&hint, rect)
    } else {
        hide_window_now(&hint)
    };
    if let Err(err) = result {
        log::warn!("切换边缘触发提示显示状态失败：{err}");
    }
}

/// 显示提示窗口时用 Win32 同步设置精确矩形，避免窗口被系统或缩放恢复成过大的尺寸
#[cfg(windows)]
fn show_edge_hint_at(
    hint: &WebviewWindow,
    rect: Option<(i32, i32, i32, i32)>,
) -> tauri::Result<()> {
    use windows::Win32::UI::WindowsAndMessaging::{
        SetWindowPos, HWND_TOPMOST, SWP_NOACTIVATE, SWP_SHOWWINDOW,
    };

    let hwnd = hint.hwnd()?;
    let (x, y, width, height) = match rect {
        Some(rect) => rect,
        None => {
            return show_no_activate(hint);
        }
    };
    // SAFETY: hwnd 由 Tauri 窗口提供，调用期间窗口保持存活；
    // SetWindowPos 一次性设置位置、尺寸与显示状态，不转移所有权。
    unsafe {
        let _ = SetWindowPos(
            hwnd,
            Some(HWND_TOPMOST),
            x,
            y,
            width,
            height,
            SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
    }
    Ok(())
}

#[cfg(not(windows))]
fn show_edge_hint_at(
    hint: &WebviewWindow,
    _rect: Option<(i32, i32, i32, i32)>,
) -> tauri::Result<()> {
    hint.show()
}

/// 提示窗口通过 Win32 显示，隐藏也走 Win32，避免 Tauri 内部可见状态不同步
#[cfg(windows)]
fn hide_window_now(window: &WebviewWindow) -> tauri::Result<()> {
    use windows::Win32::UI::WindowsAndMessaging::{ShowWindow, SW_HIDE};

    let hwnd = window.hwnd()?;
    // SAFETY: hwnd 由 Tauri 窗口提供，调用期间窗口保持存活。
    unsafe {
        let _ = ShowWindow(hwnd, SW_HIDE);
    }
    Ok(())
}

#[cfg(not(windows))]
fn hide_window_now(window: &WebviewWindow) -> tauri::Result<()> {
    window.hide()
}

/// 创建位于主显示器右侧垂直中间的透明感应窗口，宽度取自设置
pub fn create_sentinel(app: &AppHandle) -> Result<(), String> {
    if app.get_webview_window(SENTINEL_LABEL).is_some() {
        return Ok(());
    }

    let monitor = app
        .primary_monitor()
        .ok()
        .flatten()
        .or_else(|| {
            app.get_webview_window(MAIN_LABEL)
                .and_then(|window| window.current_monitor().ok().flatten())
        })
        .ok_or_else(|| "无法获取显示器信息".to_string())?;

    let scale = monitor.scale_factor();
    let area = monitor.work_area();
    let width = app.state::<AppState>().edge_sense_width.load(Ordering::SeqCst) as f64;
    let (y, height) = edge_zone_logical_bounds(app, area.position.y, area.size.height, scale);
    let x = area.position.x as f64 / scale + area.size.width as f64 / scale - width;

    let sentinel =
        WebviewWindowBuilder::new(app, SENTINEL_LABEL, WebviewUrl::App("sentinel.html".into()))
            .position(x, y)
            .inner_size(width, height)
            .decorations(false)
            .transparent(true)
            .always_on_top(true)
            .skip_taskbar(true)
            .focused(false)
            .visible(true)
            .shadow(false)
            .resizable(false)
            .build()
            .map_err(|err| format!("创建边缘感应窗口失败：{err}"))?;

    sentinel
        .set_ignore_cursor_events(true)
        .map_err(|err| format!("设置感应窗口鼠标穿透失败：{err}"))?;

    register_sentinel_events(app, &sentinel);

    // 独立虚线提示窗口：拖拽时由 Rust 直接显示，不依赖前端事件
    if app.get_webview_window(EDGE_HINT_LABEL).is_none() {
        let hint = WebviewWindowBuilder::new(
            app,
            EDGE_HINT_LABEL,
            WebviewUrl::App("edge-hint.html".into()),
        )
        .position(x, y)
        .inner_size(width, height)
        .decorations(false)
        .transparent(true)
        .always_on_top(true)
        .skip_taskbar(true)
        .focused(false)
        .visible(false)
        .shadow(false)
        .resizable(false)
        .build()
        .map_err(|err| format!("创建边缘提示窗口失败：{err}"))?;
        hint.set_ignore_cursor_events(true)
            .map_err(|err| format!("设置边缘提示窗口鼠标穿透失败：{err}"))?;
    }

    Ok(())
}

/// 只支持 Ctrl/Alt/Shift/Super 修饰键，主键支持 A-Z、0-9、Space、F1-F12
pub fn parse_shortcut(input: &str) -> Result<Shortcut, String> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err("快捷键不能为空".to_string());
    }

    let mut modifiers = Modifiers::empty();
    let mut main_key: Option<Code> = None;

    for part in trimmed.split('+') {
        let token = part.trim();
        if token.is_empty() {
            return Err(format!("快捷键格式无效：{input}"));
        }

        match token.to_ascii_lowercase().as_str() {
            "ctrl" | "control" => modifiers |= Modifiers::CONTROL,
            "alt" => modifiers |= Modifiers::ALT,
            "shift" => modifiers |= Modifiers::SHIFT,
            "super" | "win" | "meta" | "cmd" | "command" => modifiers |= Modifiers::META,
            _ => {
                if main_key.is_some() {
                    return Err("快捷键只能包含一个主键".to_string());
                }
                main_key = Some(parse_main_key(token)?);
            }
        }
    }

    let main_key = main_key.ok_or_else(|| "快捷键缺少主键".to_string())?;
    Ok(Shortcut::new(Some(modifiers), main_key))
}

fn parse_main_key(token: &str) -> Result<Code, String> {
    let upper = token.to_ascii_uppercase();

    if upper.len() == 1 {
        let ch = upper.chars().next().unwrap_or_default();
        if ch.is_ascii_alphabetic() {
            return format!("Key{ch}")
                .parse::<Code>()
                .map_err(|_| format!("不支持的快捷键主键：{token}"));
        }
        if ch.is_ascii_digit() {
            return format!("Digit{ch}")
                .parse::<Code>()
                .map_err(|_| format!("不支持的快捷键主键：{token}"));
        }
        return Err(format!("不支持的快捷键主键：{token}"));
    }

    if upper == "SPACE" {
        return Ok(Code::Space);
    }

    if let Some(number) = upper.strip_prefix('F').and_then(|n| n.parse::<u8>().ok()) {
        if (1..=12).contains(&number) {
            return upper
                .parse::<Code>()
                .map_err(|_| format!("不支持的快捷键主键：{token}"));
        }
    }

    Err(format!("不支持的快捷键主键：{token}"))
}

fn register_shortcut(app: &AppHandle, shortcut: Shortcut) -> Result<(), String> {
    app.global_shortcut()
        .on_shortcut(shortcut, |app, _shortcut, event| {
            if event.state == ShortcutState::Pressed {
                if let Err(err) = toggle_main_window_impl(app) {
                    log::warn!("全局快捷键切换主窗口失败：{err}");
                }
            }
        })
        .map_err(|err| format!("注册快捷键失败：{err}"))
}

fn notify(app: &AppHandle, title: &str, body: &str) {
    use tauri_plugin_notification::NotificationExt;

    if let Err(err) = app.notification().builder().title(title).body(body).show() {
        log::warn!("发送系统通知失败：{err}");
    }
}

/// 启动时从 settings 读取快捷键并注册；失败仅通知 + 日志，不 panic
pub fn register_shortcut_from_settings(app: &AppHandle) {
    let stored = {
        let app_state = app.state::<AppState>();
        let value = match app_state.db.lock() {
            Ok(conn) => conn
                .query_row(
                    "SELECT value FROM settings WHERE key = 'global_shortcut'",
                    [],
                    |row| row.get::<_, String>(0),
                )
                .optional()
                .ok()
                .flatten(),
            Err(_) => None,
        };
        value
    };

    let stored = stored.unwrap_or_else(|| DEFAULT_SHORTCUT.to_string());
    let (registered, shortcut) = match parse_shortcut(&stored) {
        Ok(shortcut) => (stored, shortcut),
        Err(err) => {
            log::warn!("全局快捷键配置无效（{stored}）：{err}，回退默认值");
            match parse_shortcut(DEFAULT_SHORTCUT) {
                Ok(shortcut) => (DEFAULT_SHORTCUT.to_string(), shortcut),
                Err(err) => {
                    log::error!("默认快捷键无法解析：{err}");
                    return;
                }
            }
        }
    };

    if let Err(err) = register_shortcut(app, shortcut) {
        log::warn!("全局快捷键注册失败：{err}");
        notify(
            app,
            &crate::i18n::tr("快捷键注册失败", "Shortcut registration failed"),
            &crate::i18n::tr(
                "全局快捷键可能被其他程序占用，请在设置中更换快捷键。",
                "The global shortcut may be used by another app. Please choose another one in Settings.",
            ),
        );
    } else {
        log::info!("全局快捷键已注册：{registered}");
    }
}

#[tauri::command]
pub fn toggle_main_window(app: AppHandle) -> Result<(), String> {
    toggle_main_window_impl(&app)
}

/// 主动显示主窗口并停靠右侧（不抢占焦点）；首次启动欢迎提示时调用
#[tauri::command]
pub fn show_main_window(app: AppHandle) {
    reveal_main(&app);
}

#[tauri::command]
pub fn hide_main_window(app: AppHandle) -> Result<(), String> {
    hide_main_window_impl(&app)
}

/// 查找与给定组合冲突的宏名称，避免主快捷键抢占宏快捷键
fn macro_shortcut_conflict(state: &State<AppState>, shortcut: &Shortcut) -> Option<String> {
    let conn = state.db.lock().ok()?;
    let mut stmt = conn.prepare("SELECT name, shortcut FROM macros").ok()?;
    let rows = stmt
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })
        .ok()?;
    for (name, value) in rows.flatten() {
        if let Ok(existing) = parse_shortcut(&value) {
            if existing == *shortcut {
                return Some(name);
            }
        }
    }
    None
}

/// 校验并切换全局快捷键；新快捷键注册失败时恢复旧快捷键
#[tauri::command]
pub fn update_shortcut(
    new_shortcut: String,
    app: AppHandle,
    state: State<AppState>,
) -> Result<(), String> {
    let new_value = new_shortcut.trim().to_string();
    let new_shortcut = parse_shortcut(&new_value)?;

    if let Some(name) = macro_shortcut_conflict(&state, &new_shortcut) {
        notify(
            &app,
            &crate::i18n::tr("快捷键冲突", "Shortcut conflict"),
            &if crate::i18n::is_english() {
                format!("This shortcut is already used by macro \"{name}\". Choose another combination.")
            } else {
                format!("该快捷键已被宏「{name}」使用，请更换组合。")
            },
        );
        return Err(format!("该快捷键与宏「{name}」冲突"));
    }

    let old_value = {
        let conn = state
            .db
            .lock()
            .map_err(|_| "数据库连接锁不可用".to_string())?;
        conn.query_row(
            "SELECT value FROM settings WHERE key = 'global_shortcut'",
            [],
            |row| row.get::<_, String>(0),
        )
        .optional()
        .map_err(|err| format!("读取当前快捷键失败：{err}"))?
        .unwrap_or_else(|| DEFAULT_SHORTCUT.to_string())
    };

    let fallback = parse_shortcut(&old_value)
        .or_else(|_| parse_shortcut(DEFAULT_SHORTCUT))
        .map_err(|err| format!("当前快捷键无效且无法回退：{err}"))?;

    app.global_shortcut()
        .unregister_all()
        .map_err(|err| format!("注销旧快捷键失败：{err}"))?;

    if let Err(err) = register_shortcut(&app, new_shortcut) {
        match register_shortcut(&app, fallback) {
            Ok(()) => {
                log::warn!("新快捷键 {new_value} 注册失败，已恢复旧快捷键 {old_value}：{err}")
            }
            Err(restore_err) => {
                log::error!("新快捷键注册失败（{err}），且旧快捷键恢复失败：{restore_err}");
            }
        }
        // 旧主快捷键已恢复，重新注册宏快捷键
        crate::commands::macros::register_enabled_macros(&app);
        notify(
            &app,
            &crate::i18n::tr("快捷键被占用", "Shortcut in use"),
            &crate::i18n::tr(
                "已保留原快捷键，请在设置中更换其他组合。",
                "The previous shortcut was kept. Please choose another combination in Settings.",
            ),
        );
        log::warn!("更新快捷键失败：{err}");
        return Err(format!("新快捷键注册失败：{err}"));
    }

    {
        let conn = state
            .db
            .lock()
            .map_err(|_| "数据库连接锁不可用".to_string())?;
        conn.execute(
            "INSERT OR REPLACE INTO settings (key, value) VALUES ('global_shortcut', ?1)",
            rusqlite::params![new_value],
        )
        .map_err(|err| format!("保存快捷键失败：{err}"))?;
    }

    // unregister_all 同时移除了宏快捷键，这里重新注册
    crate::commands::macros::register_enabled_macros(&app);
    log::info!("全局快捷键已更新：{new_value}");
    Ok(())
}
