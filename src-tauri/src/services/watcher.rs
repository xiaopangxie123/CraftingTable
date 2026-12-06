use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use tauri::{AppHandle, Manager};

use crate::commands::window::{
    edge_zone_vertical, hide_main_window_impl, main_window_is_visible, reveal_main_peek,
    set_edge_hint_visible, MAIN_LABEL, SENTINEL_LABEL,
};
use crate::state::AppState;

const POLL_INTERVAL: Duration = Duration::from_millis(50);
const LONG_PRESS: Duration = Duration::from_millis(300);
const MOVE_THRESHOLD: i32 = 5;
/// 按下后至少移动这么多像素才视为拖拽，避免普通点击误触发虚线框
const HINT_DRAG_THRESHOLD: i32 = 12;

/// 启动后台感应线程；线程失败只记录日志，不影响应用运行
pub fn start(app: AppHandle) {
    let spawned = std::thread::Builder::new()
        .name("edge-watcher".to_string())
        .spawn(move || run(app));

    if let Err(err) = spawned {
        log::warn!("启动边缘感应线程失败：{err}");
    }
}

fn run(app: AppHandle) {
    // sentinel 初始为鼠标穿透状态
    let mut sentinel_ignores = true;
    let mut press: Option<(Instant, i32, i32)> = None;
    let mut long_press_fired = false;

    // 鼠标离开右边缘后才重新允许悬停呼出，避免手动隐藏后立即被再次打开
    let mut hover_armed = true;
    // 光标首次进入边缘条的时间，用于计算触发延迟
    let mut hover_started: Option<Instant> = None;
    // 拖拽时是否已通知感应窗口显示虚线框
    let mut zone_hint_visible = false;
    let mut zone_hint_press: Option<(i32, i32)> = None;
    let mut zone_hint_armed = false;

    loop {
        let left_down = is_left_button_down();
        sync_sentinel(&app, left_down, &mut sentinel_ignores);
        check_zone_hint(
            &app,
            left_down,
            &mut zone_hint_visible,
            &mut zone_hint_press,
            &mut zone_hint_armed,
        );
        check_edge_hover(&app, left_down, &mut hover_armed, &mut hover_started);
        check_preview_away(&app, left_down);
        check_external_long_press(&app, left_down, &mut press, &mut long_press_fired);
        track_foreground(&app);
        std::thread::sleep(POLL_INTERVAL);
    }
}

/// 记录最近一个不属于本应用的前台窗口，供剪贴板自动粘贴恢复焦点
#[cfg(windows)]
fn track_foreground(app: &AppHandle) {
    use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;

    // SAFETY: GetForegroundWindow 只读取当前前台窗口句柄，不涉及内存所有权。
    let hwnd = unsafe { GetForegroundWindow() };
    if hwnd.0.is_null() {
        return;
    }

    let is_own = [MAIN_LABEL, SENTINEL_LABEL].iter().any(|label| {
        app.get_webview_window(label)
            .and_then(|window| window.hwnd().ok())
            .is_some_and(|own| own == hwnd)
    });
    if is_own {
        return;
    }

    app.state::<AppState>()
        .last_foreground
        .store(hwnd.0 as isize, Ordering::SeqCst);
}

#[cfg(not(windows))]
fn track_foreground(_app: &AppHandle) {}

/// 按住左键时临时关闭 sentinel 的鼠标穿透，使文件拖拽可以命中感应窗口
fn sync_sentinel(app: &AppHandle, left_down: bool, last_ignores: &mut bool) {
    let should_ignore = !left_down;
    if should_ignore == *last_ignores {
        return;
    }

    let Some(sentinel) = app.get_webview_window(SENTINEL_LABEL) else {
        *last_ignores = should_ignore;
        return;
    };

    // 窗口暂不可用时保持原状态，下个轮询周期再试；错误静默忽略
    if sentinel.set_ignore_cursor_events(should_ignore).is_ok() {
        *last_ignores = should_ignore;
    }
}

/// 主窗口可见期间，在窗口外按住左键超过 300ms 且位移小于 5px 时隐藏窗口
fn check_external_long_press(
    app: &AppHandle,
    left_down: bool,
    press: &mut Option<(Instant, i32, i32)>,
    long_press_fired: &mut bool,
) {
    if !left_down {
        *press = None;
        *long_press_fired = false;
        return;
    }

    if *long_press_fired {
        return;
    }

    let Some(window) = app.get_webview_window(MAIN_LABEL) else {
        *press = None;
        return;
    };
    if !main_window_is_visible(app) {
        *press = None;
        return;
    }

    let Some((cursor_x, cursor_y)) = cursor_position() else {
        return;
    };
    let (Ok(position), Ok(size)) = (window.outer_position(), window.outer_size()) else {
        *press = None;
        return;
    };

    let inside = cursor_x >= position.x
        && cursor_x < position.x + size.width as i32
        && cursor_y >= position.y
        && cursor_y < position.y + size.height as i32;
    if inside {
        *press = None;
        return;
    }

    match *press {
        None => *press = Some((Instant::now(), cursor_x, cursor_y)),
        Some((started, start_x, start_y)) => {
            let dx = cursor_x - start_x;
            let dy = cursor_y - start_y;
            if dx * dx + dy * dy >= MOVE_THRESHOLD * MOVE_THRESHOLD {
                // 发生明显位移，重新开始计时
                *press = None;
                return;
            }
            if started.elapsed() >= LONG_PRESS {
                if let Err(err) = hide_main_window_impl(app) {
                    log::warn!("外部长按隐藏主窗口失败：{err}");
                }
                *long_press_fired = true;
            }
        }
    }
}

/// 主显示器工作区：left, top, width, height, scale
fn main_monitor_area(app: &AppHandle) -> Option<(i32, i32, u32, u32, f64)> {
    let monitor = app
        .primary_monitor()
        .ok()
        .flatten()
        .or_else(|| {
            app.get_webview_window(MAIN_LABEL)
                .and_then(|window| window.current_monitor().ok().flatten())
        })?;
    let area = monitor.work_area();
    Some((
        area.position.x,
        area.position.y,
        area.size.width,
        area.size.height,
        monitor.scale_factor(),
    ))
}

/// 鼠标悬停到屏幕右边缘时临时呼出主窗口（无需键盘），停留达到设置延迟才触发
fn check_edge_hover(
    app: &AppHandle,
    left_down: bool,
    hover_armed: &mut bool,
    hover_started: &mut Option<Instant>,
) {
    if left_down {
        // 按住左键时由感应窗口处理拖拽，避免与悬停预览互相干扰
        *hover_started = None;
        return;
    }

    let Some((area_x, area_y, width, height, scale)) = main_monitor_area(app) else {
        return;
    };
    let Some((cursor_x, cursor_y)) = cursor_position() else {
        return;
    };

    let app_state = app.state::<AppState>();
    let sense_width = app_state.edge_sense_width.load(Ordering::SeqCst);
    let delay_ms = app_state.edge_trigger_delay_ms.load(Ordering::SeqCst);
    let offset = app_state.edge_zone_offset_percent.load(Ordering::SeqCst);
    let ui_scale = app_state.ui_scale_percent.load(Ordering::SeqCst) as f64 / 100.0;

    let edge = (sense_width as f64 * scale).round() as i32;
    let right = area_x + width as i32;
    if cursor_x < right - edge || cursor_x >= right {
        // 离开边缘条后重新武装，下一次进入才允许呼出
        *hover_armed = true;
        *hover_started = None;
        return;
    }

    // 触发区位于屏幕右侧的设定位置，避开滚动条等边缘操作
    let (zone_top, zone_bottom) =
        edge_zone_vertical(area_y, height, scale, offset, ui_scale);
    if cursor_y < zone_top || cursor_y >= zone_bottom {
        *hover_armed = true;
        *hover_started = None;
        return;
    }

    if main_window_is_visible(app) {
        // 窗口已可见时忽略边缘悬停；需先离开边缘才会再次触发
        *hover_armed = false;
        *hover_started = None;
        return;
    }

    if !*hover_armed {
        return;
    }

    if delay_ms <= 0 {
        log::info!("鼠标进入右边缘，预览呼出主窗口");
        reveal_main_peek(app);
        *hover_armed = false;
        return;
    }

    let started = *hover_started.get_or_insert_with(Instant::now);
    if started.elapsed() < Duration::from_millis(delay_ms as u64) {
        return;
    }

    log::info!("鼠标在右边缘停留 {delay_ms}ms，预览呼出主窗口");
    reveal_main_peek(app);
    *hover_armed = false;
    *hover_started = None;
}

/// 拖拽时在右侧触发区显示虚线框，提示可放置位置
fn check_zone_hint(
    app: &AppHandle,
    left_down: bool,
    hint_visible: &mut bool,
    press: &mut Option<(i32, i32)>,
    armed: &mut bool,
) {
    if !left_down {
        *press = None;
        *armed = false;
        if *hint_visible {
            *hint_visible = false;
            set_edge_hint_visible(app, false);
        }
        return;
    }

    let Some((cursor_x, cursor_y)) = cursor_position() else {
        return;
    };

    if press.is_none() {
        *press = Some((cursor_x, cursor_y));
        // 从主窗口内部开始的点击不算拖拽，避免点设置按钮时闪出虚线框
        *armed = !cursor_in_main_window(app, cursor_x, cursor_y);
    }

    let Some((start_x, start_y)) = *press else {
        return;
    };
    let dx = cursor_x - start_x;
    let dy = cursor_y - start_y;
    let moved = dx * dx + dy * dy >= HINT_DRAG_THRESHOLD * HINT_DRAG_THRESHOLD;

    let should_show = if *armed && moved {
        let app_state = app.state::<AppState>();
        let sense_width = app_state.edge_sense_width.load(Ordering::SeqCst);
        let offset = app_state.edge_zone_offset_percent.load(Ordering::SeqCst);
        let ui_scale = app_state.ui_scale_percent.load(Ordering::SeqCst) as f64 / 100.0;
        match main_monitor_area(app) {
            Some((area_x, area_y, width, height, scale)) => {
                let right = area_x + width as i32;
                let edge = (sense_width as f64 * scale).round() as i32;
                let (zone_top, zone_bottom) =
                    edge_zone_vertical(area_y, height, scale, offset, ui_scale);
                // 触发区附近（右侧 120px、上下各 80px）即显示提示，方便拖拽进入
                cursor_x >= right - edge - 120
                    && cursor_x <= right
                    && cursor_y >= zone_top - 80
                    && cursor_y < zone_bottom + 80
            }
            None => false,
        }
    } else {
        false
    };

    if should_show == *hint_visible {
        return;
    }
    *hint_visible = should_show;
    set_edge_hint_visible(app, should_show);
}

fn cursor_in_main_window(app: &AppHandle, cursor_x: i32, cursor_y: i32) -> bool {
    if !main_window_is_visible(app) {
        return false;
    }
    let Some(window) = app.get_webview_window(MAIN_LABEL) else {
        return false;
    };
    let (Ok(position), Ok(size)) = (window.outer_position(), window.outer_size()) else {
        return false;
    };
    cursor_x >= position.x
        && cursor_x < position.x + size.width as i32
        && cursor_y >= position.y
        && cursor_y < position.y + size.height as i32
}

/// 预览模式下鼠标离开窗口（含边缘与停靠间距）时自动隐藏
fn check_preview_away(app: &AppHandle, left_down: bool) {
    let app_state = app.state::<AppState>();
    if !app_state.preview_open.load(Ordering::SeqCst)
        || left_down
        || app_state.drag_active.load(Ordering::SeqCst)
    {
        return;
    }

    let Some(window) = app.get_webview_window(MAIN_LABEL) else {
        return;
    };
    if !main_window_is_visible(app) {
        app_state.preview_open.store(false, Ordering::SeqCst);
        return;
    }

    let Some((cursor_x, cursor_y)) = cursor_position() else {
        return;
    };
    let (Ok(position), Ok(size)) = (window.outer_position(), window.outer_size()) else {
        return;
    };

    let right = position.x + size.width as i32;
    let bottom = position.y + size.height as i32;
    let inside_window =
        cursor_x >= position.x && cursor_x < right && cursor_y >= position.y && cursor_y < bottom;

    let Some((area_x, area_y, area_width, area_height, scale)) = main_monitor_area(app) else {
        return;
    };
    let edge = (app_state.edge_sense_width.load(Ordering::SeqCst) as f64 * scale).round() as i32;
    let area_right = area_x + area_width as i32;
    let area_bottom = area_y + area_height as i32;
    let in_edge = cursor_x >= area_right - edge
        && cursor_x < area_right
        && cursor_y >= area_y
        && cursor_y < area_bottom;
    // 停靠间距（窗口右边与屏幕右边之间）也视为悬停区，避免从边缘移入窗口时闪烁
    let in_gap = cursor_x >= position.x && cursor_x <= area_right && cursor_y >= position.y
        && cursor_y < bottom;

    if inside_window || in_edge || in_gap {
        return;
    }

    log::info!("鼠标离开预览窗口，自动隐藏");
    if let Err(err) = hide_main_window_impl(app) {
        log::warn!("预览模式隐藏主窗口失败：{err}");
    }
}

#[cfg(windows)]
fn is_left_button_down() -> bool {
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON};

    // SAFETY: GetAsyncKeyState 是只读的系统按键状态查询，不涉及指针或内存所有权。
    let state = unsafe { GetAsyncKeyState(i32::from(VK_LBUTTON.0)) };
    (state as u16) & 0x8000 != 0
}

#[cfg(not(windows))]
fn is_left_button_down() -> bool {
    false
}

#[cfg(windows)]
fn cursor_position() -> Option<(i32, i32)> {
    use windows::Win32::Foundation::POINT;
    use windows::Win32::UI::WindowsAndMessaging::GetCursorPos;

    let mut point = POINT::default();
    // SAFETY: GetCursorPos 仅把当前光标坐标写入调用方提供的栈上 POINT。
    unsafe { GetCursorPos(&mut point) }.ok()?;
    Some((point.x, point.y))
}

#[cfg(not(windows))]
fn cursor_position() -> Option<(i32, i32)> {
    None
}
