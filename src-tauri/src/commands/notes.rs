use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{params, Connection, OptionalExtension};
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};

use crate::commands::habit::record_habit_event;
use crate::models::{Note, TempNote};
use crate::state::{AppState, NoteUndoAction};

pub(crate) const NOTE_COLUMNS: &str =
    "id, title, content, tags, category, created_at, updated_at, pinned";

/// 当前 Unix 毫秒时间戳；系统时钟异常时退回 0
fn now_millis() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as i64)
        .unwrap_or_default()
}

/// 标题取内容第一个非空行：去掉行首空白后截断 40 个字符，全空则为「未命名便签」
pub(crate) fn derive_title(content: &str) -> String {
    let title = content
        .lines()
        .map(str::trim_start)
        .find(|line| !line.trim().is_empty())
        .map(str::trim)
        .unwrap_or_default();

    if title.is_empty() {
        return "未命名便签".to_string();
    }

    title.chars().take(40).collect()
}

/// 自定义标题去空白并限制长度；为空时回退为按内容首行推导
pub(crate) fn normalize_title(title: Option<String>, content: &str) -> String {
    match title {
        Some(value) => {
            let trimmed = value.trim();
            if trimmed.is_empty() {
                derive_title(content)
            } else {
                trimmed.chars().take(80).collect()
            }
        }
        None => derive_title(content),
    }
}

/// 标签以 JSON 数组存储；兼容早期可能出现的逗号分隔文本
pub(crate) fn parse_tags(raw: &str) -> Vec<String> {
    if raw.trim().is_empty() {
        return Vec::new();
    }
    serde_json::from_str::<Vec<String>>(raw).unwrap_or_else(|_| {
        raw.split(',')
            .map(str::trim)
            .filter(|tag| !tag.is_empty())
            .map(ToOwned::to_owned)
            .collect()
    })
}

pub(crate) fn tags_json(tags: &[String]) -> String {
    serde_json::to_string(tags).unwrap_or_else(|_| "[]".to_string())
}

/// 去掉首尾空白、空标签与重复项，保留原顺序
/// 分类去空白并限制长度，空字符串表示未分类
pub(crate) fn normalize_category(value: &str) -> String {
    value.trim().chars().take(32).collect()
}

pub(crate) fn normalize_tags(tags: Vec<String>) -> Vec<String> {
    let mut normalized = Vec::new();
    for tag in tags {
        let tag = tag.trim().to_string();
        if !tag.is_empty() && !normalized.contains(&tag) {
            normalized.push(tag);
        }
    }
    normalized
}

pub(crate) fn row_to_note(row: &rusqlite::Row<'_>) -> rusqlite::Result<Note> {
    let tags: String = row.get(3)?;
    Ok(Note {
        id: row.get(0)?,
        title: row.get(1)?,
        content: row.get(2)?,
        tags: parse_tags(&tags),
        category: row.get(4)?,
        created_at: row.get(5)?,
        updated_at: row.get(6)?,
        pinned: row.get(7)?,
    })
}

fn fetch_note(conn: &Connection, id: i64) -> Result<Option<Note>, String> {
    conn.query_row(
        &format!("SELECT {NOTE_COLUMNS} FROM notes WHERE id = ?1"),
        [id],
        row_to_note,
    )
    .optional()
    .map_err(|err| {
        log::error!("读取便签 {id} 失败：{err}");
        format!("读取便签失败：{err}")
    })
}

fn emit_notes_updated(app: &AppHandle) {
    if let Err(err) = app.emit("notes-updated", ()) {
        log::warn!("发送 notes-updated 事件失败：{err}");
    }
}

fn emit_temp_notes_updated(app: &AppHandle) {
    if let Err(err) = app.emit("temp-notes-updated", ()) {
        log::warn!("发送 temp-notes-updated 事件失败：{err}");
    }
}

/// 按置顶优先、更新时间倒序列出全部永久便签
#[tauri::command]
pub fn list_notes(state: tauri::State<AppState>) -> Result<Vec<Note>, String> {
    let conn = state
        .db
        .lock()
        .map_err(|_| "数据库连接锁不可用".to_string())?;

    let mut stmt = conn
        .prepare(&format!(
            "SELECT {NOTE_COLUMNS} FROM notes ORDER BY pinned DESC, updated_at DESC, id DESC"
        ))
        .map_err(|err| {
            log::error!("准备便签列表查询失败：{err}");
            format!("读取便签列表失败：{err}")
        })?;

    let notes = stmt
        .query_map([], row_to_note)
        .map_err(|err| {
            log::error!("查询便签列表失败：{err}");
            format!("读取便签列表失败：{err}")
        })?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|err| {
            log::error!("读取便签列表失败：{err}");
            format!("读取便签列表失败：{err}")
        })?;

    Ok(notes)
}

/// 新建一条空内容永久便签，返回完整记录
#[tauri::command]
pub fn create_note(state: tauri::State<AppState>) -> Result<Note, String> {
    let conn = state
        .db
        .lock()
        .map_err(|_| "数据库连接锁不可用".to_string())?;

    let now = now_millis();
    conn.execute(
        "INSERT INTO notes (title, content, tags, category, created_at, updated_at) \
         VALUES (?1, ?2, '[]', '', ?3, ?4)",
        params!["", "", now, now],
    )
    .map_err(|err| {
        log::error!("新建便签失败：{err}");
        format!("新建便签失败：{err}")
    })?;

    let id = conn.last_insert_rowid();
    fetch_note(&conn, id)?.ok_or_else(|| {
        log::warn!("新建便签 {id} 后未能读回记录");
        "新建便签后读取失败".to_string()
    })
}

/// 保存永久便签内容与标题；未提供标题时根据首行推导，返回更新后的记录
#[tauri::command]
pub fn save_note(
    id: i64,
    content: String,
    category: Option<String>,
    title: Option<String>,
    state: tauri::State<AppState>,
) -> Result<Note, String> {
    let conn = state
        .db
        .lock()
        .map_err(|_| "数据库连接锁不可用".to_string())?;

    let title = normalize_title(title, &content);
    let category = category.map(|value| normalize_category(&value));
    let now = now_millis();
    let affected = conn
        .execute(
            "UPDATE notes SET title = ?1, content = ?2, updated_at = ?3, \
             category = COALESCE(?4, category) WHERE id = ?5",
            params![title, content, now, category, id],
        )
        .map_err(|err| {
            log::error!("保存便签 {id} 失败：{err}");
            format!("保存便签失败：{err}")
        })?;

    if affected == 0 {
        log::warn!("保存便签失败：便签 {id} 不存在");
        return Err(format!("便签不存在（id: {id}）"));
    }

    fetch_note(&conn, id)?.ok_or_else(|| {
        log::warn!("保存便签 {id} 后未能读回记录");
        format!("便签不存在（id: {id}）")
    })
}

/// 便签删除撤销栈上限
const MAX_NOTE_UNDO: usize = 20;

/// 记录一次可撤销的便签删除快照
fn push_note_undo(state: &AppState, action: NoteUndoAction) {
    let Ok(mut undo) = state.note_undo.lock() else {
        log::warn!("记录便签撤销快照失败：撤销栈锁不可用");
        return;
    };
    undo.push(action);
    while undo.len() > MAX_NOTE_UNDO {
        undo.remove(0);
    }
}

/// 删除指定永久便签，记录不存在时返回中文错误
#[tauri::command]
pub fn delete_note(id: i64, state: tauri::State<AppState>) -> Result<(), String> {
    let conn = state
        .db
        .lock()
        .map_err(|_| "数据库连接锁不可用".to_string())?;

    let Some(note) = fetch_note(&conn, id)? else {
        log::warn!("删除便签失败：便签 {id} 不存在");
        return Err(format!("便签不存在（id: {id}）"));
    };

    conn.execute("DELETE FROM notes WHERE id = ?1", [id])
        .map_err(|err| {
            log::error!("删除便签 {id} 失败：{err}");
            format!("删除便签失败：{err}")
        })?;

    drop(conn);
    push_note_undo(&state, NoteUndoAction::Permanent(vec![note]));
    Ok(())
}

/// 批量删除永久便签：单事务执行，任一 SQL 失败则整体回滚
#[tauri::command]
pub fn delete_notes(ids: Vec<i64>, state: tauri::State<AppState>) -> Result<usize, String> {
    if ids.is_empty() {
        return Ok(0);
    }

    let mut conn = state
        .db
        .lock()
        .map_err(|_| "数据库连接锁不可用".to_string())?;

    // 删除前先抓取快照，供 Ctrl+Z 撤销恢复
    let mut snapshots = Vec::new();
    for id in &ids {
        if let Some(note) = fetch_note(&conn, *id)? {
            snapshots.push(note);
        }
    }

    let tx = conn
        .transaction()
        .map_err(|err| format!("开启批量删除事务失败：{err}"))?;

    let mut deleted = 0usize;
    for id in &ids {
        deleted += tx
            .execute("DELETE FROM notes WHERE id = ?1", [id])
            .map_err(|err| {
                log::error!("批量删除便签 {id} 失败：{err}");
                format!("批量删除便签失败：{err}")
            })?;
    }

    tx.commit()
        .map_err(|err| format!("提交批量删除事务失败：{err}"))?;
    drop(conn);
    if !snapshots.is_empty() {
        push_note_undo(&state, NoteUndoAction::Permanent(snapshots));
    }
    log::info!("批量删除永久便签 {} 条", deleted);
    Ok(deleted)
}

/// 批量删除临时便签；只改内存，返回实际删除条数
#[tauri::command]
pub fn delete_temp_notes(ids: Vec<i64>, state: tauri::State<AppState>) -> Result<usize, String> {
    if ids.is_empty() {
        return Ok(0);
    }

    let removed = {
        let mut temps = state
            .temp_notes
            .lock()
            .map_err(|_| "临时便签锁不可用".to_string())?;
        let mut kept = Vec::with_capacity(temps.len());
        let mut removed = Vec::new();
        for note in temps.drain(..) {
            if ids.contains(&note.id) {
                removed.push(note);
            } else {
                kept.push(note);
            }
        }
        *temps = kept;
        removed
    };
    let deleted = removed.len();
    if !removed.is_empty() {
        push_note_undo(&state, NoteUndoAction::Temp(removed));
    }
    log::info!("批量删除临时便签 {deleted} 条");
    Ok(deleted)
}

/// 列出内存中的临时便签
#[tauri::command]
pub fn list_temp_notes(state: tauri::State<AppState>) -> Result<Vec<TempNote>, String> {
    let notes = state
        .temp_notes
        .lock()
        .map_err(|_| "临时便签锁不可用".to_string())?;
    let mut notes = notes.clone();
    notes.sort_by(|a, b| {
        b.pinned
            .cmp(&a.pinned)
            .then_with(|| b.updated_at.cmp(&a.updated_at))
            .then_with(|| b.id.cmp(&a.id))
    });
    Ok(notes)
}

/// 新建临时便签；只写内存，不产生 SQLite 行
#[tauri::command]
pub fn create_temp_note(state: tauri::State<AppState>) -> Result<TempNote, String> {
    let id = state.next_temp_note_id.fetch_sub(1, Ordering::SeqCst);
    let now = now_millis();
    let note = TempNote {
        id,
        title: derive_title(""),
        content: String::new(),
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
        .push(note.clone());
    record_habit_event(state.inner(), "notes", "create", "");
    Ok(note)
}

/// 更新临时便签内容、标题与可选标签；只改内存
#[tauri::command]
pub fn update_temp_note(
    id: i64,
    content: String,
    tags: Option<Vec<String>>,
    category: Option<String>,
    title: Option<String>,
    state: tauri::State<AppState>,
) -> Result<TempNote, String> {
    let mut notes = state
        .temp_notes
        .lock()
        .map_err(|_| "临时便签锁不可用".to_string())?;
    let note = notes
        .iter_mut()
        .find(|note| note.id == id)
        .ok_or_else(|| format!("临时便签不存在（id: {id}）"))?;

    note.title = normalize_title(title, &content);
    note.content = content;
    if let Some(tags) = tags {
        note.tags = normalize_tags(tags);
    }
    if let Some(category) = category {
        note.category = normalize_category(&category);
    }
    note.updated_at = now_millis();
    Ok(note.clone())
}

/// 设置临时便签的预计停留时间；seconds 为 None 表示不限
#[tauri::command]
pub fn set_temp_note_ttl(
    id: i64,
    seconds: Option<i64>,
    state: tauri::State<AppState>,
) -> Result<TempNote, String> {
    let seconds = match seconds {
        Some(value) if (1..=2_592_000).contains(&value) => Some(value),
        Some(_) => return Err("停留时间需在 1 秒到 720 小时之间".to_string()),
        None => None,
    };

    let mut notes = state
        .temp_notes
        .lock()
        .map_err(|_| "临时便签锁不可用".to_string())?;
    let note = notes
        .iter_mut()
        .find(|note| note.id == id)
        .ok_or_else(|| format!("临时便签不存在（id: {id}）"))?;

    note.ttl_seconds = seconds;
    note.expires_at = seconds.map(|value| now_millis() + value * 1_000);
    Ok(note.clone())
}

/// 设置临时便签置顶状态；只改内存
#[tauri::command]
pub fn set_temp_note_pinned(
    id: i64,
    pinned: bool,
    state: tauri::State<AppState>,
) -> Result<TempNote, String> {
    let mut notes = state
        .temp_notes
        .lock()
        .map_err(|_| "临时便签锁不可用".to_string())?;
    let note = notes
        .iter_mut()
        .find(|note| note.id == id)
        .ok_or_else(|| format!("临时便签不存在（id: {id}）"))?;

    note.pinned = pinned;
    Ok(note.clone())
}

/// 设置永久便签置顶状态；不改变更新时间，避免置顶时打乱组内顺序
#[tauri::command]
pub fn set_note_pinned(
    id: i64,
    pinned: bool,
    state: tauri::State<AppState>,
) -> Result<Note, String> {
    let conn = state
        .db
        .lock()
        .map_err(|_| "数据库连接锁不可用".to_string())?;

    let affected = conn
        .execute(
            "UPDATE notes SET pinned = ?1 WHERE id = ?2",
            params![pinned, id],
        )
        .map_err(|err| {
            log::error!("设置便签 {id} 置顶失败：{err}");
            format!("设置置顶失败：{err}")
        })?;

    if affected == 0 {
        return Err(format!("便签不存在（id: {id}）"));
    }

    fetch_note(&conn, id)?.ok_or_else(|| format!("便签不存在（id: {id}）"))
}

/// 删除临时便签；只改内存
#[tauri::command]
pub fn delete_temp_note(id: i64, state: tauri::State<AppState>) -> Result<(), String> {
    let removed = {
        let mut notes = state
            .temp_notes
            .lock()
            .map_err(|_| "临时便签锁不可用".to_string())?;
        let Some(index) = notes.iter().position(|note| note.id == id) else {
            return Err(format!("临时便签不存在（id: {id}）"));
        };
        notes.remove(index)
    };
    push_note_undo(&state, NoteUndoAction::Temp(vec![removed]));
    Ok(())
}

/// 撤销最近一次便签删除的结果
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NoteUndoResult {
    /// 恢复的便签类型：temp / permanent
    pub kind: String,
    /// 恢复的便签 id，按删除前顺序
    pub ids: Vec<i64>,
    /// 给日志与提示用的说明文字
    pub message: String,
}

/// 撤销最近一次便签删除；没有可撤销操作时返回 None
#[tauri::command]
pub fn undo_note_delete(
    app: AppHandle,
    state: tauri::State<AppState>,
) -> Result<Option<NoteUndoResult>, String> {
    let action = {
        let mut undo = state
            .note_undo
            .lock()
            .map_err(|_| "撤销栈锁不可用".to_string())?;
        undo.pop()
    };
    let Some(action) = action else {
        return Ok(None);
    };

    match action {
        NoteUndoAction::Permanent(notes) => {
            let mut conn = state
                .db
                .lock()
                .map_err(|_| "数据库连接锁不可用".to_string())?;
            let tx = conn
                .transaction()
                .map_err(|err| format!("开启撤销事务失败：{err}"))?;
            for note in &notes {
                tx.execute(
                    "INSERT OR REPLACE INTO notes \
                     (id, title, content, tags, category, created_at, updated_at, pinned) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                    params![
                        note.id,
                        note.title,
                        note.content,
                        tags_json(&note.tags),
                        note.category,
                        note.created_at,
                        note.updated_at,
                        note.pinned
                    ],
                )
                .map_err(|err| {
                    log::error!("恢复永久便签 {} 失败：{err}", note.id);
                    format!("恢复便签失败：{err}")
                })?;
            }
            tx.commit()
                .map_err(|err| format!("提交撤销事务失败：{err}"))?;
            drop(conn);
            emit_notes_updated(&app);
            let ids: Vec<i64> = notes.iter().map(|note| note.id).collect();
            log::info!("已撤销删除永久便签 {} 条", ids.len());
            Ok(Some(NoteUndoResult {
                kind: "permanent".to_string(),
                message: format!("已恢复 {} 条永久便签", ids.len()),
                ids,
            }))
        }
        NoteUndoAction::Temp(notes) => {
            let ids: Vec<i64> = notes.iter().map(|note| note.id).collect();
            {
                let mut temps = state
                    .temp_notes
                    .lock()
                    .map_err(|_| "临时便签锁不可用".to_string())?;
                for note in notes {
                    if !temps.iter().any(|item| item.id == note.id) {
                        temps.push(note);
                    }
                }
            }
            emit_temp_notes_updated(&app);
            log::info!("已撤销删除临时便签 {} 条", ids.len());
            Ok(Some(NoteUndoResult {
                kind: "temp".to_string(),
                message: format!("已恢复 {} 条临时便签", ids.len()),
                ids,
            }))
        }
    }
}

/// 升华核心逻辑：供命令与关机保护共用；事务提交成功后才从内存移除
pub fn promote_temp_note_ids(app: &AppHandle, ids: &[i64]) -> Result<Vec<i64>, String> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }

    let state = app.state::<AppState>();

    // 去重，保持用户选择顺序
    let mut seen = HashSet::new();
    let ids: Vec<i64> = ids
        .iter()
        .copied()
        .filter(|id| seen.insert(*id))
        .collect();

    let mut temps = state
        .temp_notes
        .lock()
        .map_err(|_| "临时便签锁不可用".to_string())?;
    let selected: Vec<TempNote> = ids
        .iter()
        .map(|id| {
            temps
                .iter()
                .find(|note| note.id == *id)
                .cloned()
                .ok_or_else(|| format!("临时便签不存在（id: {id}）"))
        })
        .collect::<Result<_, _>>()?;

    let mut conn = state
        .db
        .lock()
        .map_err(|_| "数据库连接锁不可用".to_string())?;
    let tx = conn
        .transaction()
        .map_err(|err| format!("开启升华事务失败：{err}"))?;

    let mut new_ids = Vec::with_capacity(selected.len());
    for note in &selected {
        tx.execute(
            "INSERT INTO notes (title, content, tags, category, created_at, updated_at, pinned) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                &note.title,
                &note.content,
                tags_json(&note.tags),
                &note.category,
                note.created_at,
                note.updated_at,
                note.pinned
            ],
        )
        .map_err(|err| {
            log::error!("升华临时便签 {} 失败：{err}", note.id);
            format!("升华便签失败：{err}")
        })?;
        new_ids.push(tx.last_insert_rowid());
    }

    tx.commit()
        .map_err(|err| format!("提交升华事务失败：{err}"))?;
    drop(conn);

    let promoted: HashSet<i64> = ids.iter().copied().collect();
    temps.retain(|note| !promoted.contains(&note.id));
    drop(temps);

    emit_notes_updated(app);
    emit_temp_notes_updated(app);
    record_habit_event(
        state.inner(),
        "notes",
        "promote",
        &new_ids.len().to_string(),
    );
    Ok(new_ids)
}

/// 把临时便签升华到 SQLite；事务提交成功后才从内存移除
#[tauri::command]
pub fn promote_temp_notes(ids: Vec<i64>, app: AppHandle) -> Result<Vec<i64>, String> {
    promote_temp_note_ids(&app, &ids)
}

/// 关机/注销时升华全部临时便签，返回升华条数
pub fn promote_all_temp_notes(app: &AppHandle) -> Result<usize, String> {
    let ids = {
        let state = app.state::<AppState>();
        let temps = state
            .temp_notes
            .lock()
            .map_err(|_| "临时便签锁不可用".to_string())?;
        temps.iter().map(|note| note.id).collect::<Vec<_>>()
    };

    if ids.is_empty() {
        return Ok(0);
    }
    let created = promote_temp_note_ids(app, &ids)?;
    Ok(created.len())
}

/// 另存为：把便签 Markdown 源文本写到用户选定路径，不改变临时/永久状态
#[tauri::command]
pub fn export_note_markdown(
    path: String,
    content: String,
    app: AppHandle,
) -> Result<(), String> {
    let mut target = PathBuf::from(path.trim());
    if target.as_os_str().is_empty() {
        return Err("未选择保存路径".to_string());
    }
    // 用户手工输入的文件名可能没有扩展名，按约定补全 .md
    if target.extension().is_none() {
        target.set_extension("md");
    }

    std::fs::write(&target, content).map_err(|err| {
        log::error!("导出便签到 {} 失败：{err}", target.display());
        format!("写入文件失败：{err}")
    })?;

    log::info!("便签已导出到 {}", target.display());
    let dir = target
        .parent()
        .map(|parent| parent.to_string_lossy().into_owned())
        .unwrap_or_default();
    if !dir.is_empty() {
        record_habit_event(&app.state::<AppState>(), "notes", "export", &dir);
    }
    Ok(())
}
