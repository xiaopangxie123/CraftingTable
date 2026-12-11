use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{params, Connection, OptionalExtension};
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, State};

use crate::commands::habit::record_habit_event;
use crate::models::TempFile;
use crate::state::{AppState, FileEntrySnapshot, FileRecord, PendingCut, UndoAction};

/// 撤销栈上限，超出时丢弃最旧的备份
const MAX_UNDO: usize = 20;

/// 单次拖入最多导入的文件数；不限制中转站累计数量
const MAX_FILES: usize = 10;

const SELECT_COLUMNS: &str =
    "id, name, original_path, stored_path, size, is_dir, child_count, created_at, source_mtime";

/// 当前 Unix 毫秒时间戳；系统时钟异常时退回 0
fn now_millis() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as i64)
        .unwrap_or_default()
}

/// 文件修改时间转 Unix 毫秒；读取失败时返回 None
fn mtime_millis(meta: &fs::Metadata) -> Option<i64> {
    let modified = meta.modified().ok()?;
    let elapsed = modified.duration_since(UNIX_EPOCH).ok()?;
    Some(elapsed.as_millis() as i64)
}

fn row_to_record(row: &rusqlite::Row<'_>) -> rusqlite::Result<FileRecord> {
    Ok(FileRecord {
        id: row.get(0)?,
        name: row.get(1)?,
        original_path: row.get(2)?,
        stored_path: row.get(3)?,
        size: row.get(4)?,
        is_dir: row.get(5)?,
        child_count: row.get(6)?,
        created_at: row.get(7)?,
        source_mtime: row.get(8)?,
    })
}

fn to_temp_file(record: &FileRecord) -> TempFile {
    TempFile {
        id: record.id,
        name: record.name.clone(),
        original_path: record.original_path.clone(),
        stored_path: record.stored_path.clone(),
        size: record.size,
        is_dir: record.is_dir,
        child_count: record.child_count,
        created_at: record.created_at,
    }
}

fn fetch_record(conn: &Connection, id: i64) -> Result<Option<FileRecord>, String> {
    conn.query_row(
        &format!("SELECT {SELECT_COLUMNS} FROM files WHERE id = ?1"),
        [id],
        row_to_record,
    )
    .optional()
    .map_err(|err| {
        log::error!("读取文件记录 {id} 失败：{err}");
        format!("读取文件记录失败：{err}")
    })
}

/// 文件大小；文件夹递归求和，读取失败的条目按 0 计
fn path_size(path: &Path) -> u64 {
    let Ok(meta) = fs::metadata(path) else {
        return 0;
    };
    if meta.is_file() {
        return meta.len();
    }
    let Ok(entries) = fs::read_dir(path) else {
        return 0;
    };
    entries
        .flatten()
        .map(|entry| path_size(&entry.path()))
        .sum()
}

/// 递归统计文件夹内的文件数量；普通文件计 1，读取失败的条目按 0 计
fn path_file_count(path: &Path) -> u64 {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return 0;
    };
    if meta.file_type().is_symlink() {
        return 0;
    }
    if meta.is_file() {
        return 1;
    }
    let Ok(entries) = fs::read_dir(path) else {
        return 0;
    };
    entries
        .flatten()
        .map(|entry| path_file_count(&entry.path()))
        .sum()
}

/// 递归复制文件或文件夹，保留目录结构
fn copy_entry(source: &Path, target: &Path) -> std::io::Result<()> {
    let meta = fs::symlink_metadata(source)?;
    if meta.is_dir() {
        fs::create_dir_all(target)?;
        for entry in fs::read_dir(source)? {
            let entry = entry?;
            copy_entry(&entry.path(), &target.join(entry.file_name()))?;
        }
        Ok(())
    } else {
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::copy(source, target)?;
        Ok(())
    }
}

fn remove_entry(path: &Path) -> std::io::Result<()> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_dir() => fs::remove_dir_all(path),
        Ok(_) => fs::remove_file(path),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(err),
    }
}

/// 清理失败只记日志，不影响主流程
fn remove_quiet(path: &Path) {
    if let Err(err) = remove_entry(path) {
        log::warn!("清理 {} 失败：{err}", path.display());
    }
}

/// 优先 rename；跨卷等场景失败时递归复制后删除原路径
fn move_entry(source: &Path, target: &Path) -> std::io::Result<()> {
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent)?;
    }
    if fs::rename(source, target).is_ok() {
        return Ok(());
    }
    copy_entry(source, target)?;
    remove_entry(source)
}

fn emit_files_updated(app: &AppHandle) {
    if let Err(err) = app.emit("files-updated", ()) {
        log::warn!("发送 files-updated 事件失败：{err}");
    }
}

fn notify_import_failed(app: &AppHandle, failures: usize) {
    use tauri_plugin_notification::NotificationExt;

    if let Err(err) = app
        .notification()
        .builder()
        .title(crate::i18n::tr(
            "文件导入未完全成功",
            "Some files could not be imported",
        ))
        .body(if crate::i18n::is_english() {
            format!("{failures} item(s) failed to import. See logs for details.")
        } else {
            format!("有 {failures} 项导入失败，详情见日志。")
        })
        .show()
    {
        log::warn!("发送导入失败通知失败：{err}");
    }
}

/// 单次拖入超过上限时通知用户：skipped 为本次未导入的数量
fn notify_limit_reached(app: &AppHandle, skipped: usize) {
    use tauri_plugin_notification::NotificationExt;

    if let Err(err) = app
        .notification()
        .builder()
        .title(crate::i18n::tr(
            "单次导入超过上限",
            "Import limit reached",
        ))
        .body(if crate::i18n::is_english() {
            format!("At most {MAX_FILES} files can be imported at once; {skipped} skipped.")
        } else {
            format!("一次最多导入 {MAX_FILES} 个文件，已跳过 {skipped} 个。")
        })
        .show()
    {
        log::warn!("发送单次导入上限通知失败：{err}");
    }
}

/// 超过上限时移除最旧操作，并删除其备份
fn trim_undo(undo: &mut Vec<UndoAction>) {
    while undo.len() > MAX_UNDO {
        let oldest = undo.remove(0);
        for entry in oldest.entries {
            if !entry.backup.as_os_str().is_empty() {
                remove_quiet(&entry.backup);
            }
        }
    }
}

#[tauri::command]
pub fn list_files(app: AppHandle, state: State<AppState>) -> Result<Vec<TempFile>, String> {
    let conn = state
        .db
        .lock()
        .map_err(|_| "数据库连接锁不可用".to_string())?;

    let mut stmt = conn
        .prepare(&format!(
            "SELECT {SELECT_COLUMNS} FROM files ORDER BY created_at DESC, id DESC"
        ))
        .map_err(|err| {
            log::error!("准备文件列表查询失败：{err}");
            format!("读取文件列表失败：{err}")
        })?;

    let records = stmt
        .query_map([], row_to_record)
        .map_err(|err| format!("读取文件列表失败：{err}"))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|err| format!("读取文件列表失败：{err}"))?;

    // 索引模式下的缩略图直接读取源文件，需要把源文件加入 asset 协议作用域
    for record in &records {
        if record.is_dir {
            continue;
        }
        if let Err(err) = app.asset_protocol_scope().allow_file(&record.stored_path) {
            log::warn!("允许缩略图访问 {} 失败：{err}", record.stored_path);
        }
    }

    Ok(records.iter().map(to_temp_file).collect())
}

/// 点击列表条目时用系统默认程序打开索引对应的源文件
#[tauri::command]
pub fn open_file(id: i64, state: State<AppState>) -> Result<(), String> {
    let record = {
        let conn = state
            .db
            .lock()
            .map_err(|_| "数据库连接锁不可用".to_string())?;
        fetch_record(&conn, id)?.ok_or_else(|| "文件记录不存在".to_string())?
    };

    let path = Path::new(&record.stored_path);
    if !path.exists() {
        return Err(format!("源文件已不存在：{}", path.display()));
    }

    tauri_plugin_opener::open_path(path, None::<&str>)
        .map_err(|err| format!("打开文件失败：{err}"))?;
    // 用户已看到最新内容，刷新基线以清除「已更新」标记
    if let Ok(conn) = state.db.lock() {
        refresh_source_mtime(&conn, id, path);
    }
    record_habit_event(state.inner(), "files", "open", "");
    Ok(())
}

/// 用户已经获取最新内容（打开 / 拖出）后刷新基线，清除「已更新」标记
fn refresh_source_mtime(conn: &Connection, id: i64, path: &Path) {
    let Ok(meta) = fs::metadata(path) else {
        return;
    };
    let Some(mtime) = mtime_millis(&meta) else {
        return;
    };
    if let Err(err) = conn.execute(
        "UPDATE files SET source_mtime = ?1 WHERE id = ?2",
        params![mtime, id],
    ) {
        log::warn!("更新源文件修改时间失败（id: {id}）：{err}");
    }
}

/// 源文件状态：ok 正常 / updated 已被外部修改 / missing 已丢失
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileSourceState {
    pub id: i64,
    pub status: &'static str,
    /// 文件夹最新的内部文件数量；普通文件为 0
    pub child_count: i64,
}

/// 轮询源文件状态：普通文件对比修改时间，文件夹刷新内部文件数量
#[tauri::command]
pub async fn check_file_sources(
    state: State<'_, AppState>,
) -> Result<Vec<FileSourceState>, String> {
    let records = {
        let conn = state
            .db
            .lock()
            .map_err(|_| "数据库连接锁不可用".to_string())?;
        let mut stmt = conn
            .prepare(&format!("SELECT {SELECT_COLUMNS} FROM files"))
            .map_err(|err| format!("读取文件列表失败：{err}"))?;
        let rows = stmt
            .query_map([], row_to_record)
            .map_err(|err| format!("读取文件列表失败：{err}"))?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|err| format!("读取文件列表失败：{err}"))?;
        rows
    };
    if records.is_empty() {
        return Ok(Vec::new());
    }

    let (states, child_updates, mtime_updates) = tauri::async_runtime::spawn_blocking(move || {
        let mut states = Vec::with_capacity(records.len());
        let mut child_updates = Vec::new();
        let mut mtime_updates = Vec::new();
        for record in records {
            let path = Path::new(&record.stored_path);
            let Ok(meta) = fs::symlink_metadata(path) else {
                states.push(FileSourceState {
                    id: record.id,
                    status: "missing",
                    child_count: record.child_count,
                });
                continue;
            };
            if record.is_dir {
                // 文件夹丢失时保留上次数量，避免临时断开外接盘后显示 0
                let count = i64::try_from(path_file_count(path)).unwrap_or(i64::MAX);
                if count != record.child_count {
                    child_updates.push((record.id, count));
                }
                states.push(FileSourceState {
                    id: record.id,
                    status: "ok",
                    child_count: count,
                });
                continue;
            }
            let current = mtime_millis(&meta).unwrap_or_default();
            let status = if record.source_mtime == 0 {
                // 老数据没有基线，静默补记，避免升级后全部显示「已更新」
                mtime_updates.push((record.id, current));
                "ok"
            } else if current != record.source_mtime {
                "updated"
            } else {
                "ok"
            };
            states.push(FileSourceState {
                id: record.id,
                status,
                child_count: 0,
            });
        }
        (states, child_updates, mtime_updates)
    })
    .await
    .map_err(|err| format!("检查源文件失败：{err}"))?;

    if !child_updates.is_empty() || !mtime_updates.is_empty() {
        let conn = state
            .db
            .lock()
            .map_err(|_| "数据库连接锁不可用".to_string())?;
        for (id, count) in child_updates {
            if let Err(err) = conn.execute(
                "UPDATE files SET child_count = ?1 WHERE id = ?2",
                params![count, id],
            ) {
                log::warn!("刷新文件夹数量失败（id: {id}）：{err}");
            }
        }
        for (id, mtime) in mtime_updates {
            if let Err(err) = conn.execute(
                "UPDATE files SET source_mtime = ?1 WHERE id = ?2",
                params![mtime, id],
            ) {
                log::warn!("补记源文件修改时间失败（id: {id}）：{err}");
            }
        }
    }

    Ok(states)
}

/// 单次导入上限，供前端提示使用
#[tauri::command]
pub fn files_limit() -> usize {
    MAX_FILES
}

#[tauri::command]
pub fn import_paths(
    paths: Vec<String>,
    app: AppHandle,
    state: State<AppState>,
) -> Result<Vec<TempFile>, String> {
    if paths.is_empty() {
        return Ok(Vec::new());
    }

    // 单次拖入最多导入 MAX_FILES 个；多次少量拖入不受累计数量限制
    let mut limit_skipped = 0usize;
    let accepted = if paths.len() > MAX_FILES {
        limit_skipped = paths.len() - MAX_FILES;
        &paths[..MAX_FILES]
    } else {
        &paths[..]
    };

    log::info!(
        "开始导入拖入路径：{} 个（超出单次上限跳过 {limit_skipped} 个）",
        accepted.len()
    );
    let mut failures = 0usize;
    let mut indexed = Vec::new();

    for raw in accepted {
        let source = PathBuf::from(raw);
        // 拖入的路径可能在读取前已被移动或删除
        let Ok(meta) = fs::metadata(&source) else {
            log::warn!("导入跳过不存在的路径：{}", source.display());
            failures += 1;
            continue;
        };
        let Some(name) = source.file_name().map(|n| n.to_string_lossy().into_owned()) else {
            log::warn!("导入跳过无法取名的路径：{}", source.display());
            failures += 1;
            continue;
        };

        // 只记录索引，不复制文件；stored_path 与 source 指向同一路径
        let size = i64::try_from(path_size(&source)).unwrap_or(i64::MAX);
        let is_dir = meta.is_dir();
        let child_count = if is_dir {
            i64::try_from(path_file_count(&source)).unwrap_or(i64::MAX)
        } else {
            0
        };
        // 文件夹不检测单个文件变动，只有普通文件记录修改时间
        let source_mtime = if is_dir {
            0
        } else {
            mtime_millis(&meta).unwrap_or_default()
        };
        indexed.push((
            name,
            raw.clone(),
            raw.clone(),
            size,
            is_dir,
            child_count,
            now_millis(),
            source_mtime,
        ));
    }

    let mut imported = Vec::with_capacity(indexed.len());
    if !indexed.is_empty() {
        let conn = state
            .db
            .lock()
            .map_err(|_| "数据库连接锁不可用".to_string())?;

        for (name, original_path, stored_path, size, is_dir, child_count, created_at, source_mtime) in
            indexed
        {
            let inserted = conn.execute(
                "INSERT INTO files \
                 (name, original_path, stored_path, size, is_dir, child_count, created_at, source_mtime) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    name,
                    original_path,
                    stored_path,
                    size,
                    is_dir,
                    child_count,
                    created_at,
                    source_mtime
                ],
            );
            match inserted {
                Ok(_) => {
                    let id = conn.last_insert_rowid();
                    imported.push(TempFile {
                        id,
                        name,
                        original_path,
                        stored_path,
                        size,
                        is_dir,
                        child_count,
                        created_at,
                    });
                }
                Err(err) => {
                    log::error!("写入文件记录 {} 失败：{err}", stored_path);
                    failures += 1;
                }
            }
        }
    }

    if failures > 0 {
        notify_import_failed(&app, failures);
    }
    if limit_skipped > 0 {
        notify_limit_reached(&app, limit_skipped);
    }
    log::info!(
        "拖入导入完成：成功 {} 个，失败 {} 个，超出单次上限跳过 {} 个",
        imported.len(),
        failures,
        limit_skipped
    );
    emit_files_updated(&app);
    if !imported.is_empty() {
        record_habit_event(state.inner(), "files", "import", &imported.len().to_string());
    }
    Ok(imported)
}

/// 清空中转站只移除索引，不移动或删除源文件
#[tauri::command]
pub fn clear_files(app: AppHandle, state: State<AppState>) -> Result<usize, String> {
    let records = {
        let conn = state
            .db
            .lock()
            .map_err(|_| "数据库连接锁不可用".to_string())?;
        let mut stmt = conn
            .prepare(&format!(
                "SELECT {SELECT_COLUMNS} FROM files ORDER BY created_at DESC, id DESC"
            ))
            .map_err(|err| format!("读取文件列表失败：{err}"))?;
        let rows = stmt
            .query_map([], row_to_record)
            .map_err(|err| format!("读取文件列表失败：{err}"))?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|err| format!("读取文件列表失败：{err}"))?
    };

    if records.is_empty() {
        emit_files_updated(&app);
        return Ok(0);
    }

    // 清空时丢弃同一文件挂起的剪切备份
    {
        let mut pending = state
            .pending_cuts
            .lock()
            .map_err(|_| "剪切状态锁不可用".to_string())?;
        for record in &records {
            if let Some(cut) = pending.remove(&record.id) {
                remove_quiet(&cut.backup);
            }
        }
    }

    {
        let conn = state
            .db
            .lock()
            .map_err(|_| "数据库连接锁不可用".to_string())?;
        conn.execute("DELETE FROM files", [])
            .map_err(|err| format!("清空文件索引失败：{err}"))?;
    }

    let cleared = records.len();
    let entries = records
        .into_iter()
        .map(|record| FileEntrySnapshot {
            record,
            backup: PathBuf::new(),
        })
        .collect();

    let mut undo = state
        .undo
        .lock()
        .map_err(|_| "撤销栈锁不可用".to_string())?;
    undo.push(UndoAction {
        description: "清空临时文件".to_string(),
        entries,
    });
    trim_undo(&mut undo);
    drop(undo);

    emit_files_updated(&app);
    Ok(cleared)
}

/// 删除条目只移除索引，不移动或删除源文件
#[tauri::command]
pub fn delete_file(id: i64, app: AppHandle, state: State<AppState>) -> Result<(), String> {
    let record = {
        let conn = state
            .db
            .lock()
            .map_err(|_| "数据库连接锁不可用".to_string())?;
        fetch_record(&conn, id)?.ok_or_else(|| "文件记录不存在".to_string())?
    };

    // 同一文件若处于剪切拖拽挂起状态，先清理备份，避免残留
    {
        let mut pending = state
            .pending_cuts
            .lock()
            .map_err(|_| "剪切状态锁不可用".to_string())?;
        if let Some(cut) = pending.remove(&id) {
            remove_quiet(&cut.backup);
        }
    }

    {
        let conn = state
            .db
            .lock()
            .map_err(|_| "数据库连接锁不可用".to_string())?;
        conn.execute("DELETE FROM files WHERE id = ?1", [id])
            .map_err(|err| format!("删除文件记录失败：{err}"))?;
    }

    let mut undo = state
        .undo
        .lock()
        .map_err(|_| "撤销栈锁不可用".to_string())?;
    undo.push(UndoAction {
        description: "删除临时文件".to_string(),
        entries: vec![FileEntrySnapshot {
            record,
            backup: PathBuf::new(),
        }],
    });
    trim_undo(&mut undo);
    drop(undo);

    emit_files_updated(&app);
    Ok(())
}

/// 批量删除只移除索引，不移动或删除源文件
#[tauri::command]
pub fn delete_files(
    ids: Vec<i64>,
    app: AppHandle,
    state: State<AppState>,
) -> Result<usize, String> {
    let mut unique = Vec::with_capacity(ids.len());
    for id in ids {
        if !unique.contains(&id) {
            unique.push(id);
        }
    }
    if unique.is_empty() {
        return Ok(0);
    }

    // 同一文件若处于剪切拖拽挂起状态，先清理备份，避免残留
    {
        let mut pending = state
            .pending_cuts
            .lock()
            .map_err(|_| "剪切状态锁不可用".to_string())?;
        for id in &unique {
            if let Some(cut) = pending.remove(id) {
                remove_quiet(&cut.backup);
            }
        }
    }

    let records = {
        let conn = state
            .db
            .lock()
            .map_err(|_| "数据库连接锁不可用".to_string())?;
        let mut found = Vec::with_capacity(unique.len());
        for id in &unique {
            if let Some(record) = fetch_record(&conn, *id)? {
                found.push(record);
            }
        }
        found
    };
    if records.is_empty() {
        emit_files_updated(&app);
        return Ok(0);
    }

    let deleted = records.len();
    {
        let mut conn = state
            .db
            .lock()
            .map_err(|_| "数据库连接锁不可用".to_string())?;
        let tx = conn
            .transaction()
            .map_err(|err| format!("开启删除事务失败：{err}"))?;
        for record in &records {
            tx.execute("DELETE FROM files WHERE id = ?1", [record.id])
                .map_err(|err| format!("删除文件记录 {} 失败：{err}", record.id))?;
        }
        tx.commit()
            .map_err(|err| format!("提交删除事务失败：{err}"))?;
    }

    let entries = records
        .into_iter()
        .map(|record| FileEntrySnapshot {
            record,
            backup: PathBuf::new(),
        })
        .collect();
    let mut undo = state
        .undo
        .lock()
        .map_err(|_| "撤销栈锁不可用".to_string())?;
    undo.push(UndoAction {
        description: "批量删除临时文件".to_string(),
        entries,
    });
    trim_undo(&mut undo);
    drop(undo);

    log::info!("批量删除完成：成功 {deleted} 个");
    emit_files_updated(&app);
    Ok(deleted)
}

#[tauri::command]
pub fn undo_last(app: AppHandle, state: State<AppState>) -> Result<String, String> {
    let action = {
        let mut undo = state
            .undo
            .lock()
            .map_err(|_| "撤销栈锁不可用".to_string())?;
        undo.pop().ok_or_else(|| "没有可撤销的操作".to_string())?
    };

    // 恢复前清空挂起的剪切，避免同一文件出现两份备份
    {
        let mut pending = state
            .pending_cuts
            .lock()
            .map_err(|_| "剪切状态锁不可用".to_string())?;
        for (_, cut) in pending.drain() {
            remove_quiet(&cut.backup);
        }
    }

    let mut restored = 0usize;
    {
        let conn = state
            .db
            .lock()
            .map_err(|_| "数据库连接锁不可用".to_string())?;
        for entry in &action.entries {
            // 索引删除没有备份文件；只有剪切操作需要把快照移回源路径
            if !entry.backup.as_os_str().is_empty() {
                let target = PathBuf::from(&entry.record.stored_path);
                if let Err(err) = move_entry(&entry.backup, &target) {
                    log::error!("恢复 {} 失败：{err}", target.display());
                    continue;
                }
            }
            let record = &entry.record;
            if let Err(err) = conn.execute(
                "INSERT OR REPLACE INTO files \
                 (id, name, original_path, stored_path, size, is_dir, child_count, created_at, source_mtime) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                params![
                    record.id,
                    record.name,
                    record.original_path,
                    record.stored_path,
                    record.size,
                    record.is_dir,
                    record.child_count,
                    record.created_at,
                    record.source_mtime
                ],
            ) {
                log::error!("恢复文件记录 {} 失败：{err}", record.id);
                continue;
            }
            restored += 1;
        }
    }

    emit_files_updated(&app);
    if restored == 0 {
        return Err(format!("撤销失败：{} 未恢复任何文件", action.description));
    }
    Ok(format!("已恢复 {restored} 个文件"))
}

#[tauri::command]
pub fn prepare_cut(id: i64, state: State<AppState>) -> Result<(), String> {
    let record = {
        let conn = state
            .db
            .lock()
            .map_err(|_| "数据库连接锁不可用".to_string())?;
        fetch_record(&conn, id)?.ok_or_else(|| format!("文件记录不存在（id: {id}）"))?
    };

    // 保留原文件供拖拽使用，备份放在 trash 下等待 finish_cut 处理
    let backup = state
        .storage
        .trash
        .join(format!("cut-{}", now_millis()))
        .join(format!("{}-{}", record.id, record.name));
    copy_entry(Path::new(&record.stored_path), &backup).map_err(|err| {
        log::error!("准备剪切备份 {} 失败：{err}", record.stored_path);
        format!("准备剪切失败：{err}")
    })?;

    let mut pending = state
        .pending_cuts
        .lock()
        .map_err(|_| "剪切状态锁不可用".to_string())?;
    if let Some(previous) = pending.insert(id, PendingCut { record, backup }) {
        // 同一文件重复准备剪切时，旧备份已失效
        remove_quiet(&previous.backup);
    }
    Ok(())
}

#[tauri::command]
pub fn finish_cut(
    id: i64,
    dropped: bool,
    app: AppHandle,
    state: State<AppState>,
) -> Result<(), String> {
    let pending = {
        let mut cuts = state
            .pending_cuts
            .lock()
            .map_err(|_| "剪切状态锁不可用".to_string())?;
        cuts.remove(&id)
    };

    let Some(cut) = pending else {
        // 普通拖出（复制模式）没有挂起备份，属于正常情况
        log::debug!("完成剪切时未找到挂起记录（id: {id}）");
        return Ok(());
    };

    if dropped {
        {
            let conn = state
                .db
                .lock()
                .map_err(|_| "数据库连接锁不可用".to_string())?;
            if let Err(err) = conn.execute("DELETE FROM files WHERE id = ?1", [id]) {
                log::error!("删除剪切文件记录 {id} 失败：{err}");
            }
        }
        // 源文件的实际移动由系统拖放（mode = move）完成；
        // 这里不额外删除源文件，避免目标只复制时误删用户文件
        let mut undo = state
            .undo
            .lock()
            .map_err(|_| "撤销栈锁不可用".to_string())?;
        undo.push(UndoAction {
            description: "剪切文件".to_string(),
            entries: vec![FileEntrySnapshot {
                record: cut.record,
                backup: cut.backup,
            }],
        });
        trim_undo(&mut undo);
    } else {
        // 取消拖拽：原文件仍在原位，丢弃备份即可
        remove_quiet(&cut.backup);
    }

    emit_files_updated(&app);
    Ok(())
}

/// 定位随应用分发的 7z.dll；开发态回退到源码目录
fn resolve_7z_dll(app: &AppHandle) -> Result<PathBuf, String> {
    let mut candidates = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.join("7z.dll"));
            candidates.push(dir.join("resources").join("7z.dll"));
        }
    }
    if let Ok(resource) = app.path().resource_dir() {
        candidates.push(resource.join("7z.dll"));
        candidates.push(resource.join("resources").join("7z.dll"));
    }
    candidates.push(
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("resources")
            .join("7z.dll"),
    );

    candidates
        .into_iter()
        .find(|path| path.is_file())
        .ok_or_else(|| "未找到 7z.dll，无法打包文件夹".to_string())
}

/// 压缩包文件名中的非法字符替换为下划线
fn sanitize_file_name(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|ch| match ch {
            '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '_',
            _ => ch,
        })
        .collect();
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        "folder".to_string()
    } else {
        trimmed.to_string()
    }
}

/// 清理上一次拖出留下的压缩包；被占用的文件忽略
fn cleanup_archives(dir: &Path) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        remove_quiet(&entry.path());
    }
}

/// 准备拖出的路径：普通文件返回源文件；文件夹按设置打包 zip 或返回原路径
#[tauri::command]
pub async fn prepare_drag_path(
    id: i64,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<String, String> {
    let (record, folder_drag_mode) = {
        let conn = state
            .db
            .lock()
            .map_err(|_| "数据库连接锁不可用".to_string())?;
        let record =
            fetch_record(&conn, id)?.ok_or_else(|| format!("文件记录不存在（id: {id}）"))?;
        let mode = conn
            .query_row(
                "SELECT value FROM settings WHERE key = 'folder_drag_mode'",
                [],
                |row| row.get::<_, String>(0),
            )
            .optional()
            .ok()
            .flatten()
            .unwrap_or_else(|| "zip".to_string());
        (record, mode)
    };

    if !record.is_dir {
        // 单文件拖出后视为已同步最新内容，刷新基线清除「已更新」标记
        if let Ok(conn) = state.db.lock() {
            refresh_source_mtime(&conn, id, Path::new(&record.stored_path));
        }
        return Ok(record.stored_path);
    }
    if folder_drag_mode != "zip" {
        return Ok(record.stored_path);
    }

    let source = PathBuf::from(&record.stored_path);
    if !source.is_dir() {
        return Err(format!("文件夹已不存在：{}", source.display()));
    }
    let dll = resolve_7z_dll(&app)?;
    let cache_dir = state.storage.root.join("drag-zip");
    fs::create_dir_all(&cache_dir)
        .map_err(|err| format!("创建压缩包缓存目录失败：{err}"))?;
    // 拖动期间缓存目录里只保留当前压缩包，文件名直接用文件夹名，不加时间戳
    let target = cache_dir.join(format!("{}.zip", sanitize_file_name(&record.name)));

    let cache_for_task = cache_dir.clone();
    let target_for_task = target.clone();
    tauri::async_runtime::spawn_blocking(move || {
        cleanup_archives(&cache_for_task);
        crate::services::sevenzip::create_zip(&dll, &source, &target_for_task)
    })
    .await
    .map_err(|err| format!("打包任务执行失败：{err}"))??;

    Ok(target.to_string_lossy().into_owned())
}

#[tauri::command]
pub fn get_drag_icon(app: AppHandle) -> Result<String, String> {
    let dir = app.path().app_data_dir().map_err(|err| {
        log::warn!("获取应用数据目录失败：{err}");
        "无法获取应用数据目录".to_string()
    })?;

    if let Err(err) = fs::create_dir_all(&dir) {
        log::error!("创建应用数据目录 {} 失败：{err}", dir.display());
        return Err("创建拖拽图标目录失败".to_string());
    }

    // 拖拽插件需要磁盘上的图标文件，首次使用时从内置资源写入
    let icon_path = dir.join("drag-icon.png");
    if !icon_path.exists() {
        const ICON: &[u8] = include_bytes!("../../icons/32x32.png");
        fs::write(&icon_path, ICON).map_err(|err| {
            log::error!("写入拖拽图标 {} 失败：{err}", icon_path.display());
            "写入拖拽图标失败".to_string()
        })?;
    }

    Ok(icon_path.to_string_lossy().into_owned())
}
