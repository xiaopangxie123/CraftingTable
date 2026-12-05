//! 自定义功能按键：执行命令 / 打开网页 / 打开文件或软件。
//! 仅在用户点击对应按钮时执行。

use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{params, OptionalExtension};
use serde::Serialize;
use tauri::{AppHandle, Emitter, State};

use crate::commands::habit::record_habit_event;
use crate::state::AppState;

const QUICK_ACTION_COLUMNS: &str = "id, label, action_type, target, created_at";

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QuickAction {
    pub id: i64,
    pub label: String,
    pub action_type: String,
    pub target: String,
    pub created_at: i64,
}

fn now_millis() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as i64)
        .unwrap_or_default()
}

fn row_to_action(row: &rusqlite::Row<'_>) -> rusqlite::Result<QuickAction> {
    Ok(QuickAction {
        id: row.get(0)?,
        label: row.get(1)?,
        action_type: row.get(2)?,
        target: row.get(3)?,
        created_at: row.get(4)?,
    })
}

fn fetch_action(state: &State<AppState>, id: i64) -> Result<QuickAction, String> {
    let conn = state
        .db
        .lock()
        .map_err(|_| "数据库连接锁不可用".to_string())?;
    conn.query_row(
        &format!("SELECT {QUICK_ACTION_COLUMNS} FROM quick_actions WHERE id = ?1"),
        [id],
        row_to_action,
    )
    .optional()
    .map_err(|err| format!("读取自定义功能失败：{err}"))?
    .ok_or_else(|| format!("自定义功能不存在（id: {id}）"))
}

fn normalize(
    label: String,
    action_type: String,
    target: String,
) -> Result<(String, String, String), String> {
    let label = label.trim().to_string();
    let action_type = action_type.trim().to_string();
    let target = target.trim().to_string();

    if label.is_empty() || label.chars().count() > 32 {
        return Err("名称需为 1 到 32 个字符".to_string());
    }
    if target.is_empty() {
        return Err("执行内容不能为空".to_string());
    }

    match action_type.as_str() {
        "run_command" | "open_path" => {}
        "open_url" => {
            if !(target.starts_with("http://") || target.starts_with("https://")) {
                return Err("网页地址需以 http:// 或 https:// 开头".to_string());
            }
        }
        _ => return Err(format!("不支持的操作类型：{action_type}")),
    }

    Ok((label, action_type, target))
}

#[tauri::command]
pub fn list_quick_actions(state: State<AppState>) -> Result<Vec<QuickAction>, String> {
    let conn = state
        .db
        .lock()
        .map_err(|_| "数据库连接锁不可用".to_string())?;
    let mut stmt = conn
        .prepare(&format!(
            "SELECT {QUICK_ACTION_COLUMNS} FROM quick_actions ORDER BY created_at ASC, id ASC"
        ))
        .map_err(|err| format!("读取自定义功能失败：{err}"))?;
    let rows = stmt
        .query_map([], row_to_action)
        .map_err(|err| format!("读取自定义功能失败：{err}"))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|err| format!("读取自定义功能失败：{err}"))?;
    Ok(rows)
}

#[tauri::command]
pub fn create_quick_action(
    label: String,
    action_type: String,
    target: String,
    state: State<AppState>,
) -> Result<QuickAction, String> {
    let (label, action_type, target) = normalize(label, action_type, target)?;
    let id = {
        let conn = state
            .db
            .lock()
            .map_err(|_| "数据库连接锁不可用".to_string())?;
        conn.execute(
            "INSERT INTO quick_actions (label, action_type, target, created_at) \
             VALUES (?1, ?2, ?3, ?4)",
            params![label, action_type, target, now_millis()],
        )
        .map_err(|err| format!("新建自定义功能失败：{err}"))?;
        conn.last_insert_rowid()
    };
    log::info!("自定义功能已创建：{id}");
    fetch_action(&state, id)
}

#[tauri::command]
pub fn update_quick_action(
    id: i64,
    label: String,
    action_type: String,
    target: String,
    state: State<AppState>,
) -> Result<QuickAction, String> {
    let (label, action_type, target) = normalize(label, action_type, target)?;
    {
        let conn = state
            .db
            .lock()
            .map_err(|_| "数据库连接锁不可用".to_string())?;
        let affected = conn
            .execute(
                "UPDATE quick_actions SET label = ?1, action_type = ?2, target = ?3 WHERE id = ?4",
                params![label, action_type, target, id],
            )
            .map_err(|err| format!("更新自定义功能失败：{err}"))?;
        if affected == 0 {
            return Err(format!("自定义功能不存在（id: {id}）"));
        }
    }
    fetch_action(&state, id)
}

#[tauri::command]
pub fn delete_quick_action(id: i64, state: State<AppState>) -> Result<(), String> {
    let conn = state
        .db
        .lock()
        .map_err(|_| "数据库连接锁不可用".to_string())?;
    conn.execute("DELETE FROM quick_actions WHERE id = ?1", [id])
        .map_err(|err| format!("删除自定义功能失败：{err}"))?;
    log::info!("自定义功能已删除：{id}");
    Ok(())
}

/// 启动 cmd /C；隐藏控制台窗口，避免执行时闪出黑框
#[cfg(windows)]
fn spawn_command(target: &str) -> std::io::Result<()> {
    use std::os::windows::process::CommandExt;

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    std::process::Command::new("cmd")
        .args(["/C", target])
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map(|_| ())
}

#[cfg(not(windows))]
fn spawn_command(target: &str) -> std::io::Result<()> {
    std::process::Command::new("sh")
        .args(["-c", target])
        .spawn()
        .map(|_| ())
}

/// 执行自定义功能；命令通过 cmd /C 运行，网页与文件交给系统默认程序
#[tauri::command]
pub fn run_quick_action(id: i64, app: AppHandle, state: State<AppState>) -> Result<(), String> {
    let action = fetch_action(&state, id)?;

    let result = match action.action_type.as_str() {
        "run_command" => {
            spawn_command(&action.target).map_err(|err| format!("执行命令失败：{err}"))
        }
        "open_url" => tauri_plugin_opener::open_url(&action.target, None::<&str>)
            .map_err(|err| format!("打开网页失败：{err}")),
        "open_path" => tauri_plugin_opener::open_path(&action.target, None::<&str>)
            .map_err(|err| format!("打开文件或软件失败：{err}")),
        other => Err(format!("不支持的操作类型：{other}")),
    };

    match result {
        Ok(()) => {
            // 只记录动作类型，不记录命令正文或 URL
            record_habit_event(state.inner(), "actions", "run", &action.action_type);
            Ok(())
        }
        Err(err) => {
            log::error!("自定义功能「{}」执行失败：{err}", action.label);
            let _ = app.emit("quick-action-failed", action.label.clone());
            Err(err)
        }
    }
}
