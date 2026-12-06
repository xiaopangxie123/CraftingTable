use tauri::AppHandle;

/// 安装关机/注销保护：Windows 上子类化主窗口，拦截 WM_QUERYENDSESSION
#[cfg(windows)]
pub fn install_shutdown_guard(app: &AppHandle) {
    use tauri::Manager;
    use windows::Win32::UI::Shell::SetWindowSubclass;

    let Some(window) = app.get_webview_window(crate::commands::window::MAIN_LABEL) else {
        log::warn!("未找到主窗口，跳过关机保护安装");
        return;
    };
    let Ok(hwnd) = window.hwnd() else {
        log::warn!("无法获取主窗口句柄，跳过关机保护安装");
        return;
    };

    if APP_HANDLE.set(app.clone()).is_err() {
        log::warn!("关机保护已安装，跳过重复注册");
        return;
    }

    // SAFETY: hwnd 由 Tauri 主窗口提供且窗口存活期间保持不变；
    // 回调只读取全局 AppHandle，不转移任何所有权。
    let installed = unsafe { SetWindowSubclass(hwnd, Some(shutdown_proc), SUBCLASS_ID, 0) };
    if installed.as_bool() {
        log::info!("已安装关机/注销保护");
    } else {
        log::warn!("安装 WM_QUERYENDSESSION 钩子失败");
    }
}

#[cfg(not(windows))]
pub fn install_shutdown_guard(_app: &AppHandle) {
    log::info!("当前平台不支持关机/注销保护，已跳过");
}

#[cfg(windows)]
static APP_HANDLE: std::sync::OnceLock<AppHandle> = std::sync::OnceLock::new();

#[cfg(windows)]
const SUBCLASS_ID: usize = 0x4354; // "CT"，仅为区分本应用子类

/// 避免关机取消恢复被重复调度
#[cfg(windows)]
static RECOVERY_PENDING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

#[cfg(windows)]
unsafe extern "system" fn shutdown_proc(
    hwnd: windows::Win32::Foundation::HWND,
    umsg: u32,
    wparam: windows::Win32::Foundation::WPARAM,
    lparam: windows::Win32::Foundation::LPARAM,
    _uidsubclass: usize,
    _dwrefdata: usize,
) -> windows::Win32::Foundation::LRESULT {
    use windows::Win32::UI::Shell::DefSubclassProc;
    use windows::Win32::UI::WindowsAndMessaging::{WM_ENDSESSION, WM_QUERYENDSESSION};

    if umsg == WM_QUERYENDSESSION {
        return handle_query_end_session(hwnd);
    }
    // wParam 为 FALSE 表示本次关机/注销已被取消，此时恢复被系统破坏的窗口状态
    if umsg == WM_ENDSESSION && wparam.0 == 0 {
        if let Some(app) = APP_HANDLE.get() {
            schedule_post_shutdown_recovery(app);
        }
    }
    DefSubclassProc(hwnd, umsg, wparam, lparam)
}

/// 返回 TRUE(1) 放行关机，FALSE(0) 阻止关机
#[cfg(windows)]
fn handle_query_end_session(hwnd: windows::Win32::Foundation::HWND) -> windows::Win32::Foundation::LRESULT {
    use tauri::Manager;
    use windows::core::PCWSTR;
    use windows::Win32::UI::WindowsAndMessaging::{
        MessageBoxW, MB_ICONERROR, MB_ICONWARNING, MB_OK, MB_SETFOREGROUND, MB_TOPMOST,
        MB_YESNOCANCEL, IDNO, IDYES,
    };

    use crate::state::AppState;

    let allow = windows::Win32::Foundation::LRESULT(1);

    let Some(app) = APP_HANDLE.get() else {
        log::warn!("关机保护尚未就绪，放行本次关机");
        return allow;
    };
    let state = app.state::<AppState>();

    // 先单独取出数量，确保临时便签锁在弹窗前释放
    let count = match state.temp_notes.lock() {
        Ok(temps) => temps.len(),
        Err(_) => {
            log::error!("关机保护读取临时便签失败，取消关机");
            return deny_shutdown(app);
        }
    };
    if count == 0 {
        return allow;
    }

    log::info!("检测到 {count} 条未升华临时便签，弹出关机确认");
    let title = to_wide("CraftingTable 关机保护");
    let text = to_wide(&format!(
        "有 {count} 条临时便签尚未升华。\n\n\
         「是」：全部升华后关机\n\
         「否」：丢弃临时便签后关机\n\
         「取消」：返回 CraftingTable"
    ));

    // SAFETY: 两个宽字符串在本次调用期间保持有效；hwnd 为当前主窗口。
    let choice = unsafe {
        MessageBoxW(
            Some(hwnd),
            PCWSTR(text.as_ptr()),
            PCWSTR(title.as_ptr()),
            MB_YESNOCANCEL | MB_ICONWARNING | MB_SETFOREGROUND | MB_TOPMOST,
        )
    };

    if choice == IDYES {
        match crate::commands::notes::promote_all_temp_notes(app) {
            Ok(promoted) => {
                log::info!("关机前已升华 {promoted} 条临时便签");
                allow
            }
            Err(err) => {
                log::error!("关机前升华失败，已取消关机：{err}");
                notify_shutdown_failed(app, &err);
                let message = to_wide(&format!(
                    "升华失败，已取消关机。\n临时便签仍保留。\n\n{err}"
                ));
                // SAFETY: message/title 在调用期间有效。
                unsafe {
                    MessageBoxW(
                        Some(hwnd),
                        PCWSTR(message.as_ptr()),
                        PCWSTR(title.as_ptr()),
                        MB_OK | MB_ICONERROR | MB_SETFOREGROUND | MB_TOPMOST,
                    );
                }
                deny_shutdown(app)
            }
        }
    } else if choice == IDNO {
        match state.temp_notes.lock() {
            Ok(mut temps) => {
                temps.clear();
                log::info!("关机前已丢弃 {count} 条临时便签");
                allow
            }
            Err(_) => {
                log::error!("关机保护清空临时便签失败，取消关机");
                deny_shutdown(app)
            }
        }
    } else {
        log::info!("用户取消关机");
        deny_shutdown(app)
    }
}

/// 拒绝关机，并在系统结束本次会话流程后恢复窗口
#[cfg(windows)]
fn deny_shutdown(app: &AppHandle) -> windows::Win32::Foundation::LRESULT {
    schedule_post_shutdown_recovery(app);
    windows::Win32::Foundation::LRESULT(0)
}

/// 系统在关机尝试期间可能移除 DWM 亚克力并中断 WebView2 表面，
/// 取消关机后延迟恢复主窗口背景，并重建托盘菜单窗口。
#[cfg(windows)]
fn schedule_post_shutdown_recovery(app: &AppHandle) {
    if RECOVERY_PENDING.swap(true, std::sync::atomic::Ordering::SeqCst) {
        return;
    }

    let app = app.clone();
    std::thread::spawn(move || {
        // 等系统结束本次 WM_ENDSESSION 流程，避免在会话结束过程中操作窗口
        std::thread::sleep(std::time::Duration::from_millis(800));

        let main_handle = app.clone();
        if let Err(err) = app.run_on_main_thread(move || restore_main_window(&main_handle)) {
            log::warn!("安排主窗口恢复失败：{err}");
        }

        // 给销毁托盘菜单窗口留出时间，再创建新的 WebView2 实例
        std::thread::sleep(std::time::Duration::from_millis(300));
        let menu_handle = app.clone();
        if let Err(err) = app.run_on_main_thread(move || {
            if let Err(err) = crate::commands::window::create_tray_menu_window(&menu_handle) {
                log::warn!("重建托盘菜单窗口失败：{err}");
            }
        }) {
            log::warn!("安排托盘菜单重建失败：{err}");
        }

        RECOVERY_PENDING.store(false, std::sync::atomic::Ordering::SeqCst);
    });
}

#[cfg(windows)]
fn restore_main_window(app: &AppHandle) {
    use tauri::Manager;
    use windows::Win32::UI::WindowsAndMessaging::{
        SetWindowPos, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER,
    };

    // 重新应用亚克力；DWM 在会话结束时可能已移除窗口背景
    if let Some(main) = app.get_webview_window(crate::commands::window::MAIN_LABEL) {
        // 可见窗口做一次隐藏/显示，促使 WebView2 重建合成表面
        if main.is_visible().unwrap_or(false) {
            let _ = main.hide();
            if let Err(err) = crate::commands::window::show_no_activate(&main) {
                log::warn!("恢复主窗口显示失败：{err}");
            }
        }
        if let Err(err) = window_vibrancy::apply_acrylic(&main, None) {
            log::warn!("恢复主窗口亚克力背景失败：{err}");
        }
        crate::commands::window::round_window_corners(&main);
        if let Ok(hwnd) = main.hwnd() {
            // SAFETY: hwnd 来自存活的主窗口，仅通知 DWM 重新计算窗口背景。
            unsafe {
                let _ = SetWindowPos(
                    hwnd,
                    None,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
                );
            }
        }
    }

    // 旧的菜单 WebView2 在会话结束后可能无法再渲染，销毁后重建
    if let Some(menu) = app.get_webview_window(crate::commands::window::TRAY_MENU_LABEL) {
        if let Err(err) = menu.destroy() {
            log::warn!("销毁托盘菜单窗口失败：{err}");
        }
    }
}

#[cfg(windows)]
fn to_wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

#[cfg(windows)]
fn notify_shutdown_failed(app: &AppHandle, detail: &str) {
    use tauri_plugin_notification::NotificationExt;

    let result = app
        .notification()
        .builder()
        .title(crate::i18n::tr(
            "关机保护：升华失败",
            "Shutdown guard: promote failed",
        ))
        .body(if crate::i18n::is_english() {
            format!("Shutdown was cancelled and temporary notes are kept. {detail}")
        } else {
            format!("已取消关机，临时便签仍保留。{detail}")
        })
        .show();
    if let Err(err) = result {
        log::warn!("发送关机保护失败通知失败：{err}");
    }
}
