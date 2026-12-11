use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{params, OptionalExtension};
use tauri::{AppHandle, Emitter, State};

use crate::commands::habit::record_habit_event;
use crate::models::ClipItem;
use crate::state::AppState;

const SELECT_COLUMNS: &str = "id, content, created_at";

fn now_millis() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as i64)
        .unwrap_or_default()
}

fn emit_clipboard_updated(app: &AppHandle) {
    if let Err(err) = app.emit("clipboard-updated", ()) {
        log::warn!("发送 clipboard-updated 事件失败：{err}");
    }
}

#[tauri::command]
pub fn list_clipboard(state: State<AppState>) -> Result<Vec<ClipItem>, String> {
    let conn = state
        .db
        .lock()
        .map_err(|_| "数据库连接锁不可用".to_string())?;

    let mut stmt = conn
        .prepare(&format!(
            "SELECT {SELECT_COLUMNS} FROM clipboard ORDER BY created_at DESC, id DESC"
        ))
        .map_err(|err| {
            log::error!("准备剪贴板列表查询失败：{err}");
            format!("读取剪贴板历史失败：{err}")
        })?;

    let items = stmt
        .query_map([], |row| {
            Ok(ClipItem {
                id: row.get(0)?,
                content: row.get(1)?,
                created_at: row.get(2)?,
            })
        })
        .map_err(|err| format!("读取剪贴板历史失败：{err}"))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|err| format!("读取剪贴板历史失败：{err}"))?;

    Ok(items)
}

/// 写回系统剪贴板并置顶；开启自动粘贴时尝试向原前台窗口发送 Ctrl+V
#[tauri::command]
pub fn copy_clipboard(
    id: i64,
    auto_paste: bool,
    app: AppHandle,
    state: State<AppState>,
) -> Result<(), String> {
    let content = {
        let conn = state
            .db
            .lock()
            .map_err(|_| "数据库连接锁不可用".to_string())?;
        conn.query_row("SELECT content FROM clipboard WHERE id = ?1", [id], |row| {
            row.get::<_, String>(0)
        })
        .optional()
        .map_err(|err| format!("读取剪贴板内容失败：{err}"))?
        .ok_or_else(|| format!("剪贴板条目不存在（id: {id}）"))?
    };

    {
        let mut clipboard = arboard::Clipboard::new().map_err(|err| {
            log::error!("打开系统剪贴板失败：{err}");
            format!("打开系统剪贴板失败：{err}")
        })?;
        clipboard.set_text(content).map_err(|err| {
            log::error!("写入系统剪贴板失败：{err}");
            format!("写入系统剪贴板失败：{err}")
        })?;
    }

    {
        let conn = state
            .db
            .lock()
            .map_err(|_| "数据库连接锁不可用".to_string())?;
        conn.execute(
            "UPDATE clipboard SET created_at = ?1 WHERE id = ?2",
            params![now_millis(), id],
        )
        .map_err(|err| {
            log::error!("更新剪贴板条目 {id} 的时间失败：{err}");
            format!("更新剪贴板条目失败：{err}")
        })?;
    }

    emit_clipboard_updated(&app);
    // 只记录动作，不记录剪贴板内容
    record_habit_event(state.inner(), "clipboard", "copy", "");

    if auto_paste {
        if let Err(err) = paste_to_foreground(&app) {
            // 写回已经成功，自动粘贴失败只降级为日志
            log::warn!("自动粘贴失败：{err}");
        }
    }

    Ok(())
}

/// 读取系统剪贴板文本，供应用内自定义右键菜单粘贴
#[tauri::command]
pub fn read_clipboard_text() -> Result<String, String> {
    let mut clipboard =
        arboard::Clipboard::new().map_err(|err| format!("读取剪贴板失败：{err}"))?;
    clipboard
        .get_text()
        .map_err(|err| format!("读取剪贴板失败：{err}"))
}

/// 写入系统剪贴板文本，供应用内自定义右键菜单复制与剪切
#[tauri::command]
pub fn write_clipboard_text(text: String) -> Result<(), String> {
    let mut clipboard =
        arboard::Clipboard::new().map_err(|err| format!("写入剪贴板失败：{err}"))?;
    clipboard
        .set_text(text)
        .map_err(|err| format!("写入剪贴板失败：{err}"))
}

/// 便签推入剪贴板：同时写入系统剪贴板与历史
#[tauri::command]
pub fn push_clipboard_text(
    text: String,
    app: AppHandle,
    state: State<AppState>,
) -> Result<(), String> {
    if text.trim().is_empty() {
        return Err("内容为空，无法加入剪贴板历史".to_string());
    }

    {
        let mut clipboard = arboard::Clipboard::new().map_err(|err| {
            log::error!("打开系统剪贴板失败：{err}");
            format!("打开系统剪贴板失败：{err}")
        })?;
        clipboard.set_text(text.clone()).map_err(|err| {
            log::error!("写入系统剪贴板失败：{err}");
            format!("写入系统剪贴板失败：{err}")
        })?;
    }

    crate::services::clipboard_watcher::push_text(&app, &text)?;
    // 只记录动作，不记录剪贴板内容
    record_habit_event(state.inner(), "clipboard", "push", "");
    Ok(())
}

#[tauri::command]
pub fn clear_clipboard(app: AppHandle, state: State<AppState>) -> Result<usize, String> {
    let deleted = {
        let conn = state
            .db
            .lock()
            .map_err(|_| "数据库连接锁不可用".to_string())?;
        conn.execute("DELETE FROM clipboard", [])
            .map_err(|err| format!("清空剪贴板历史失败：{err}"))?
    };

    emit_clipboard_updated(&app);
    Ok(deleted)
}

#[cfg(windows)]
fn paste_to_foreground(app: &AppHandle) -> Result<(), String> {
    use std::mem::size_of;
    use std::sync::atomic::Ordering;
    use std::time::Duration;

    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYBD_EVENT_FLAGS, KEYEVENTF_KEYUP,
        VIRTUAL_KEY, VK_CONTROL, VK_V,
    };
    use windows::Win32::UI::WindowsAndMessaging::SetForegroundWindow;

    use tauri::Manager;

    fn key_input(key: VIRTUAL_KEY, flags: KEYBD_EVENT_FLAGS) -> INPUT {
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: key,
                    wScan: 0,
                    dwFlags: flags,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        }
    }

    let target = app
        .state::<AppState>()
        .last_foreground
        .load(Ordering::SeqCst);
    if target <= 0 {
        return Err("没有可粘贴的目标窗口".to_string());
    }

    // SAFETY: 句柄来自 GetForegroundWindow；可能已经失效，
    // SetForegroundWindow 失败时返回 FALSE 而不会访问非法内存。
    unsafe {
        let _ = SetForegroundWindow(HWND(target as *mut core::ffi::c_void));
    }
    std::thread::sleep(Duration::from_millis(80));

    let inputs = [
        key_input(VK_CONTROL, KEYBD_EVENT_FLAGS(0)),
        key_input(VK_V, KEYBD_EVENT_FLAGS(0)),
        key_input(VK_V, KEYEVENTF_KEYUP),
        key_input(VK_CONTROL, KEYEVENTF_KEYUP),
    ];
    // SAFETY: inputs 是连续存放、按 C 布局构造的 INPUT 数组，长度与 cbsize 一致。
    let sent = unsafe { SendInput(&inputs, size_of::<INPUT>() as i32) };
    if sent as usize != inputs.len() {
        return Err(format!("发送粘贴快捷键失败（{sent}/4）"));
    }

    Ok(())
}

#[cfg(not(windows))]
fn paste_to_foreground(_app: &AppHandle) -> Result<(), String> {
    Ok(())
}
