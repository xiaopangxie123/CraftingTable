//! 自定义宏：快捷键 → 有序动作序列。
//! 快捷键通过全局快捷键插件注册；`run_command` 每次执行前必须确认。

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut, ShortcutState};

use crate::commands::notes::derive_title;
use crate::commands::window::parse_shortcut;
use crate::models::TempNote;
use crate::state::AppState;

const MACRO_COLUMNS: &str = "id, name, shortcut, actions_json, enabled, created_at";

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Macro {
    pub id: i64,
    pub name: String,
    pub shortcut: String,
    /// 有序动作数组；未知类型在保存时已跳过
    pub actions: Vec<serde_json::Value>,
    pub enabled: bool,
    pub created_at: i64,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "type")]
enum MacroAction {
    #[serde(rename = "write_note")]
    WriteNote { content: String },
    #[serde(rename = "move_file")]
    MoveFile {
        #[serde(rename = "sourcePath")]
        source_path: String,
        #[serde(rename = "targetDir")]
        target_dir: String,
    },
    #[serde(rename = "set_clipboard")]
    SetClipboard { text: String },
    #[serde(rename = "open_url")]
    OpenUrl { url: String },
    #[serde(rename = "run_command")]
    RunCommand {
        command: String,
        #[serde(default)]
        args: Vec<String>,
    },
}

fn now_millis() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as i64)
        .unwrap_or_default()
}

fn notify(app: &AppHandle, title: &str, body: &str) {
    use tauri_plugin_notification::NotificationExt;

    if let Err(err) = app.notification().builder().title(title).body(body).show() {
        log::warn!("发送宏通知失败：{err}");
    }
}

fn row_to_macro(row: &rusqlite::Row<'_>) -> rusqlite::Result<Macro> {
    let actions_json: String = row.get(3)?;
    let actions = serde_json::from_str::<Vec<serde_json::Value>>(&actions_json).unwrap_or_else(
        |err| {
            log::warn!("宏动作 JSON 无效，按空数组处理：{err}");
            Vec::new()
        },
    );
    Ok(Macro {
        id: row.get(0)?,
        name: row.get(1)?,
        shortcut: row.get(2)?,
        actions,
        enabled: row.get(4)?,
        created_at: row.get(5)?,
    })
}

fn fetch_macro(state: &State<AppState>, id: i64) -> Result<Option<Macro>, String> {
    let conn = state
        .db
        .lock()
        .map_err(|_| "数据库连接锁不可用".to_string())?;
    conn.query_row(
        &format!("SELECT {MACRO_COLUMNS} FROM macros WHERE id = ?1"),
        [id],
        row_to_macro,
    )
    .optional()
    .map_err(|err| format!("读取宏失败：{err}"))
}

fn validate_action(action: &MacroAction) -> Result<(), String> {
    match action {
        MacroAction::WriteNote { content } if content.trim().is_empty() => {
            Err("写便签内容不能为空".to_string())
        }
        MacroAction::MoveFile {
            source_path,
            target_dir,
        } if source_path.trim().is_empty() || target_dir.trim().is_empty() => {
            Err("移动文件的源路径与目标目录不能为空".to_string())
        }
        MacroAction::OpenUrl { url }
            if !(url.starts_with("http://") || url.starts_with("https://")) =>
        {
            Err("只支持 http/https 链接".to_string())
        }
        MacroAction::RunCommand { command, .. } if command.trim().is_empty() => {
            Err("命令不能为空".to_string())
        }
        _ => Ok(()),
    }
}

/// 保留可解析且字段合法的动作；未知类型记录日志后跳过
fn normalize_actions(actions: Vec<serde_json::Value>) -> Result<Vec<serde_json::Value>, String> {
    let mut kept = Vec::new();
    for (index, value) in actions.into_iter().enumerate() {
        match serde_json::from_value::<MacroAction>(value.clone()) {
            Ok(action) => {
                validate_action(&action).map_err(|err| format!("第 {} 个动作无效：{err}", index + 1))?;
                kept.push(value);
            }
            Err(err) => log::warn!("跳过未知宏动作：{err}"),
        }
    }
    Ok(kept)
}

/// 与主快捷键及其他宏比较解析后的组合，避免大小写差异绕过冲突检查
fn ensure_shortcut_available(
    state: &State<AppState>,
    shortcut: &Shortcut,
    exclude_id: Option<i64>,
) -> Result<(), String> {
    let main_value = {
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
        .map_err(|err| format!("读取主快捷键失败：{err}"))?
    };

    if let Some(value) = main_value {
        if let Ok(main) = parse_shortcut(&value) {
            if main == *shortcut {
                return Err("该快捷键与主快捷键冲突".to_string());
            }
        }
    }

    let rows: Vec<(i64, String, String)> = {
        let conn = state
            .db
            .lock()
            .map_err(|_| "数据库连接锁不可用".to_string())?;
        let mut stmt = conn
            .prepare("SELECT id, name, shortcut FROM macros")
            .map_err(|err| format!("读取宏快捷键失败：{err}"))?;
        let rows = stmt
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
            .map_err(|err| format!("读取宏快捷键失败：{err}"))?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|err| format!("读取宏快捷键失败：{err}"))?;
        rows
    };

    for (id, name, value) in rows {
        if Some(id) == exclude_id {
            continue;
        }
        if let Ok(existing) = parse_shortcut(&value) {
            if existing == *shortcut {
                return Err(format!("该快捷键与宏「{name}」冲突"));
            }
        }
    }

    Ok(())
}

fn read_enabled_macros(app: &AppHandle) -> Vec<Macro> {
    let state = app.state::<AppState>();
    let Ok(conn) = state.db.lock() else {
        log::error!("读取宏列表失败：数据库连接锁不可用");
        return Vec::new();
    };
    let mut stmt = match conn.prepare(&format!(
        "SELECT {MACRO_COLUMNS} FROM macros WHERE enabled = 1 ORDER BY created_at ASC, id ASC"
    )) {
        Ok(stmt) => stmt,
        Err(err) => {
            log::error!("准备宏列表查询失败：{err}");
            return Vec::new();
        }
    };
    let collected = stmt
        .query_map([], row_to_macro)
        .and_then(|rows| rows.collect::<Result<Vec<_>, _>>());
    match collected {
        Ok(macros) => macros,
        Err(err) => {
            log::error!("读取启用的宏失败：{err}");
            Vec::new()
        }
    }
}

/// 注册全部启用的宏快捷键；被占用或与主快捷键冲突时通知并跳过
pub fn register_enabled_macros(app: &AppHandle) {
    let macros = read_enabled_macros(app);
    if macros.is_empty() {
        return;
    }

    let main_shortcut = {
        let state = app.state::<AppState>();
        let value = state
            .db
            .lock()
            .ok()
            .and_then(|conn| {
                conn.query_row(
                    "SELECT value FROM settings WHERE key = 'global_shortcut'",
                    [],
                    |row| row.get::<_, String>(0),
                )
                .optional()
                .ok()
                .flatten()
            });
        value.and_then(|value| parse_shortcut(&value).ok())
    };

    let mut registered: HashSet<Shortcut> = HashSet::new();
    for entry in macros {
        let shortcut = match parse_shortcut(&entry.shortcut) {
            Ok(shortcut) => shortcut,
            Err(err) => {
                log::warn!("宏「{}」快捷键无效（{}）：{err}", entry.name, entry.shortcut);
                continue;
            }
        };
        if Some(shortcut) == main_shortcut {
            log::warn!("宏「{}」与主快捷键冲突，跳过注册", entry.name);
            continue;
        }
        if !registered.insert(shortcut) {
            log::warn!("宏「{}」快捷键与其他宏重复，跳过注册", entry.name);
            continue;
        }

        let macro_id = entry.id;
        let result = app.global_shortcut().on_shortcut(
            shortcut,
            move |app, _shortcut, event| {
                if event.state == ShortcutState::Pressed {
                    if let Err(err) = run_macro_by_id(app, macro_id) {
                        log::warn!("宏 {macro_id} 执行失败：{err}");
                    }
                }
            },
        );

        match result {
            Ok(()) => log::info!("宏快捷键已注册：{}（{}）", entry.name, entry.shortcut),
            Err(err) => {
                log::warn!("宏「{}」快捷键注册失败：{err}", entry.name);
                notify(
                    app,
                    &crate::i18n::tr("宏快捷键注册失败", "Macro shortcut registration failed"),
                    &if crate::i18n::is_english() {
                        format!(
                            "The shortcut {} for macro \"{}\" may be in use.",
                            entry.shortcut, entry.name
                        )
                    } else {
                        format!(
                            "宏「{}」的快捷键 {} 可能被占用。",
                            entry.name, entry.shortcut
                        )
                    },
                );
            }
        }
    }
}

/// 重新注册主快捷键与全部宏；设置变更后调用
fn refresh_shortcuts(app: &AppHandle) -> Result<(), String> {
    app.global_shortcut()
        .unregister_all()
        .map_err(|err| format!("刷新快捷键失败：{err}"))?;
    crate::commands::window::register_shortcut_from_settings(app);
    register_enabled_macros(app);
    Ok(())
}

fn write_temp_note(app: &AppHandle, content: String) -> Result<(), String> {
    let state = app.state::<AppState>();
    let id = state.next_temp_note_id.fetch_sub(1, Ordering::SeqCst);
    let now = now_millis();
    let note = TempNote {
        id,
        title: derive_title(&content),
        content,
        tags: Vec::new(),
        category: String::new(),
        ttl_seconds: None,
        expires_at: None,
        pinned: false,
        created_at: now,
        updated_at: now,
    };
    state
        .temp_notes
        .lock()
        .map_err(|_| "临时便签锁不可用".to_string())?
        .push(note);
    if let Err(err) = app.emit("temp-notes-updated", ()) {
        log::warn!("发送 temp-notes-updated 事件失败：{err}");
    }
    Ok(())
}

fn unique_target(target_dir: &Path, name: &std::ffi::OsStr) -> PathBuf {
    let target = target_dir.join(name);
    if !target.exists() {
        return target;
    }
    target_dir.join(format!("{}-{}", now_millis(), name.to_string_lossy()))
}

fn move_file(source_path: &str, target_dir: &str) -> Result<(), String> {
    let source = PathBuf::from(source_path.trim());
    if source_path.trim().is_empty() {
        return Err("源路径为空".to_string());
    }
    if !source.exists() {
        return Err(format!("源文件不存在：{}", source.display()));
    }
    let target_dir = PathBuf::from(target_dir.trim());
    if target_dir.as_os_str().is_empty() {
        return Err("目标目录为空".to_string());
    }
    std::fs::create_dir_all(&target_dir)
        .map_err(|err| format!("创建目标目录失败：{err}"))?;

    let name = source
        .file_name()
        .ok_or_else(|| "无法读取源文件名".to_string())?;
    let target = unique_target(&target_dir, name);

    if std::fs::rename(&source, &target).is_ok() {
        return Ok(());
    }
    if source.is_dir() {
        return Err("跨卷移动文件夹失败".to_string());
    }
    std::fs::copy(&source, &target).map_err(|err| format!("复制文件失败：{err}"))?;
    std::fs::remove_file(&source).map_err(|err| format!("删除原文件失败：{err}"))?;
    Ok(())
}

fn set_clipboard(text: &str) -> Result<(), String> {
    let mut clipboard = arboard::Clipboard::new()
        .map_err(|err| format!("打开剪贴板失败：{err}"))?;
    clipboard
        .set_text(text.to_string())
        .map_err(|err| format!("写入剪贴板失败：{err}"))
}

#[cfg(windows)]
fn confirm_run_command(command: &str, args: &[String]) -> bool {
    use windows::core::PCWSTR;
    use windows::Win32::UI::WindowsAndMessaging::{
        MessageBoxW, MB_ICONWARNING, MB_TOPMOST, MB_YESNO, IDYES,
    };

    let text = format!(
        "宏请求执行命令：\n{command}\n\n参数：{}\n\n是否继续？",
        if args.is_empty() {
            "（无）".to_string()
        } else {
            args.join(" ")
        }
    );
    let title: Vec<u16> = "确认执行命令"
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let message: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();

    // SAFETY: 两个宽字符串在调用期间保持有效；弹窗不转移任何所有权。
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
fn confirm_run_command(_command: &str, _args: &[String]) -> bool {
    log::warn!("当前平台不支持命令确认，已取消 run_command");
    false
}

fn run_command(command: &str, args: &[String]) -> Result<(), String> {
    if !confirm_run_command(command, args) {
        log::info!("用户取消执行命令：{command}");
        return Ok(());
    }
    std::process::Command::new(command)
        .args(args)
        .spawn()
        .map(|_| ())
        .map_err(|err| format!("启动命令失败：{err}"))
}

fn execute_action(app: &AppHandle, action: MacroAction) -> Result<(), String> {
    match action {
        MacroAction::WriteNote { content } => write_temp_note(app, content),
        MacroAction::MoveFile {
            source_path,
            target_dir,
        } => move_file(&source_path, &target_dir),
        MacroAction::SetClipboard { text } => set_clipboard(&text),
        MacroAction::OpenUrl { url } => {
            if !(url.starts_with("http://") || url.starts_with("https://")) {
                return Err("只支持 http/https 链接".to_string());
            }
            tauri_plugin_opener::open_url(&url, None::<&str>)
                .map_err(|err| format!("打开链接失败：{err}"))
        }
        MacroAction::RunCommand { command, args } => run_command(&command, &args),
    }
}

fn run_macro_by_id(app: &AppHandle, id: i64) -> Result<(), String> {
    let entry = {
        let state = app.state::<AppState>();
        let conn = state
            .db
            .lock()
            .map_err(|_| "数据库连接锁不可用".to_string())?;
        conn.query_row(
            &format!(
                "SELECT {MACRO_COLUMNS} FROM macros WHERE id = ?1 AND enabled = 1"
            ),
            [id],
            row_to_macro,
        )
        .optional()
        .map_err(|err| format!("读取宏失败：{err}"))?
        .ok_or_else(|| format!("宏不存在或已停用（id: {id}）"))?
    };

    for (index, value) in entry.actions.iter().enumerate() {
        let action = match serde_json::from_value::<MacroAction>(value.clone()) {
            Ok(action) => action,
            Err(err) => {
                log::warn!("跳过无法解析的宏动作：{err}");
                continue;
            }
        };
        if let Err(err) = execute_action(app, action) {
            let message = format!("第 {} 个动作失败：{err}", index + 1);
            log::error!("宏「{}」执行失败：{message}", entry.name);
            notify(
                app,
                &crate::i18n::tr("宏执行失败", "Macro failed"),
                &format!("{}: {message}", entry.name),
            );
            return Err(message);
        }
    }

    log::info!("宏「{}」执行完成", entry.name);
    Ok(())
}

#[tauri::command]
pub fn list_macros(state: State<AppState>) -> Result<Vec<Macro>, String> {
    let conn = state
        .db
        .lock()
        .map_err(|_| "数据库连接锁不可用".to_string())?;
    let mut stmt = conn
        .prepare(&format!(
            "SELECT {MACRO_COLUMNS} FROM macros ORDER BY created_at ASC, id ASC"
        ))
        .map_err(|err| format!("读取宏列表失败：{err}"))?;
    let rows = stmt
        .query_map([], row_to_macro)
        .map_err(|err| format!("读取宏列表失败：{err}"))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|err| format!("读取宏列表失败：{err}"))?;
    Ok(rows)
}

#[tauri::command]
pub fn create_macro(
    name: String,
    shortcut: String,
    actions: Vec<serde_json::Value>,
    app: AppHandle,
    state: State<AppState>,
) -> Result<Macro, String> {
    let name = name.trim().to_string();
    if name.is_empty() || name.chars().count() > 64 {
        return Err("宏名称需为 1 到 64 个字符".to_string());
    }
    let shortcut_value = shortcut.trim().to_string();
    let parsed = parse_shortcut(&shortcut_value)?;
    let actions = normalize_actions(actions)?;
    if actions.is_empty() {
        return Err("宏至少需要一个有效动作".to_string());
    }
    ensure_shortcut_available(&state, &parsed, None)?;

    let actions_json =
        serde_json::to_string(&actions).map_err(|err| format!("序列化宏动作失败：{err}"))?;
    let id = {
        let conn = state
            .db
            .lock()
            .map_err(|_| "数据库连接锁不可用".to_string())?;
        conn.execute(
            "INSERT INTO macros (name, shortcut, actions_json, enabled, created_at) \
             VALUES (?1, ?2, ?3, 1, ?4)",
            params![name, shortcut_value, actions_json, now_millis()],
        )
        .map_err(|err| {
            log::error!("新建宏失败：{err}");
            if err.to_string().contains("UNIQUE") {
                "该快捷键已被其他宏使用".to_string()
            } else {
                format!("新建宏失败：{err}")
            }
        })?;
        conn.last_insert_rowid()
    };

    refresh_shortcuts(&app)?;
    fetch_macro(&state, id)?.ok_or_else(|| "新建宏后读取失败".to_string())
}

#[tauri::command]
pub fn update_macro(
    id: i64,
    name: String,
    shortcut: String,
    actions: Vec<serde_json::Value>,
    enabled: bool,
    app: AppHandle,
    state: State<AppState>,
) -> Result<Macro, String> {
    let name = name.trim().to_string();
    if name.is_empty() || name.chars().count() > 64 {
        return Err("宏名称需为 1 到 64 个字符".to_string());
    }
    let shortcut_value = shortcut.trim().to_string();
    let parsed = parse_shortcut(&shortcut_value)?;
    let actions = normalize_actions(actions)?;
    if actions.is_empty() {
        return Err("宏至少需要一个有效动作".to_string());
    }
    ensure_shortcut_available(&state, &parsed, Some(id))?;

    let actions_json =
        serde_json::to_string(&actions).map_err(|err| format!("序列化宏动作失败：{err}"))?;
    {
        let conn = state
            .db
            .lock()
            .map_err(|_| "数据库连接锁不可用".to_string())?;
        let affected = conn
            .execute(
                "UPDATE macros SET name = ?1, shortcut = ?2, actions_json = ?3, enabled = ?4 \
                 WHERE id = ?5",
                params![name, shortcut_value, actions_json, enabled, id],
            )
            .map_err(|err| {
                log::error!("更新宏 {id} 失败：{err}");
                if err.to_string().contains("UNIQUE") {
                    "该快捷键已被其他宏使用".to_string()
                } else {
                    format!("更新宏失败：{err}")
                }
            })?;
        if affected == 0 {
            return Err(format!("宏不存在（id: {id}）"));
        }
    }

    refresh_shortcuts(&app)?;
    fetch_macro(&state, id)?.ok_or_else(|| format!("宏不存在（id: {id}）"))
}

#[tauri::command]
pub fn delete_macro(id: i64, app: AppHandle, state: State<AppState>) -> Result<(), String> {
    {
        let conn = state
            .db
            .lock()
            .map_err(|_| "数据库连接锁不可用".to_string())?;
        conn.execute("DELETE FROM macros WHERE id = ?1", [id])
            .map_err(|err| format!("删除宏失败：{err}"))?;
    }
    refresh_shortcuts(&app)?;
    log::info!("宏已删除：{id}");
    Ok(())
}

#[tauri::command]
pub fn set_macro_enabled(
    id: i64,
    enabled: bool,
    app: AppHandle,
    state: State<AppState>,
) -> Result<(), String> {
    {
        let conn = state
            .db
            .lock()
            .map_err(|_| "数据库连接锁不可用".to_string())?;
        let affected = conn
            .execute(
                "UPDATE macros SET enabled = ?1 WHERE id = ?2",
                params![enabled, id],
            )
            .map_err(|err| format!("更新宏状态失败：{err}"))?;
        if affected == 0 {
            return Err(format!("宏不存在（id: {id}）"));
        }
    }
    refresh_shortcuts(&app)?;
    Ok(())
}

#[tauri::command]
pub fn run_macro(id: i64, app: AppHandle) -> Result<(), String> {
    run_macro_by_id(&app, id)
}
