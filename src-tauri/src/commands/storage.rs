use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::params;
use serde::Serialize;
use tauri::{AppHandle, State};

use crate::i18n::{is_english, tr};
use crate::state::{self, AppState};

/// 数据目录信息，供设置面板展示
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StorageInfo {
    pub current_path: String,
    pub default_path: String,
    pub is_custom: bool,
}

/// 路径比较：大小写与末尾分隔符不敏感，仅用于判断是否为同一目录
fn normalize_path(path: &Path) -> String {
    path.to_string_lossy()
        .replace('/', "\\")
        .trim_end_matches('\\')
        .to_lowercase()
}

fn same_path(left: &Path, right: &Path) -> bool {
    normalize_path(left) == normalize_path(right)
}

fn unique_suffix() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis())
        .unwrap_or(0)
}

/// 为 SQLite 附属文件（-wal / -shm）拼接后缀
fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(suffix);
    PathBuf::from(name)
}

#[tauri::command]
pub fn get_storage_info(app: AppHandle, state: State<AppState>) -> StorageInfo {
    let current = state.storage.root.clone();
    let default = state::default_root(&app);
    StorageInfo {
        current_path: current.to_string_lossy().into_owned(),
        default_path: default.to_string_lossy().into_owned(),
        is_custom: !same_path(&current, &default),
    }
}

/// 将数据库迁移到新目录：复制数据库 → 写入配置 → 由前端触发重启
/// delete_old 为 true 时登记旧数据库清理任务，下次启动后删除
#[tauri::command]
pub fn migrate_storage(
    target: String,
    delete_old: bool,
    app: AppHandle,
    state: State<AppState>,
) -> Result<(), String> {
    // 临时便签只存在内存，重启后会丢失，必须先让用户处理
    let temp_count = state
        .temp_notes
        .lock()
        .map(|notes| notes.len())
        .unwrap_or(0);
    if temp_count > 0 {
        return Err(if is_english() {
            format!(
                "There are {temp_count} temporary note(s). Promote or delete them before migrating."
            )
        } else {
            format!("还有 {temp_count} 条临时便签，请先升华或删除后再迁移")
        });
    }

    let raw = target.trim();
    if raw.is_empty() {
        return Err(tr("数据目录不能为空", "Data folder cannot be empty"));
    }
    let target_root = PathBuf::from(raw);
    if !target_root.is_absolute() {
        return Err(tr(
            "请选择绝对路径作为数据目录",
            "Choose an absolute path for the data folder",
        ));
    }
    if same_path(&target_root, &state.storage.root) {
        return Err(tr(
            "目标目录与当前数据目录相同",
            "The target folder is the same as the current data folder",
        ));
    }

    fs::create_dir_all(&target_root).map_err(|err| {
        if is_english() {
            format!("Failed to create {}: {err}", target_root.display())
        } else {
            format!("创建目录 {} 失败：{err}", target_root.display())
        }
    })?;

    let target_db = target_root.join("craftingtable.db");
    if target_db.exists() {
        return Err(tr(
            "目标目录已存在 CraftingTable 数据，请选择空目录",
            "The target folder already contains CraftingTable data. Choose an empty folder.",
        ));
    }

    let temp_db = target_root.join(format!("craftingtable.db.migrating-{}", unique_suffix()));

    // VACUUM INTO 会生成一致的数据库快照，无需关闭当前连接
    {
        let conn = state
            .db
            .lock()
            .map_err(|_| tr("数据库连接锁不可用", "Database is busy"))?;
        conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")
            .map_err(|err| {
                if is_english() {
                    format!("Failed to flush the database: {err}")
                } else {
                    format!("刷新数据库失败：{err}")
                }
            })?;
        let temp_text = temp_db.to_string_lossy();
        conn.execute("VACUUM INTO ?1", params![temp_text.as_ref()])
            .map_err(|err| {
                let _ = fs::remove_file(&temp_db);
                if is_english() {
                    format!("Failed to copy the database: {err}")
                } else {
                    format!("复制数据库到新目录失败：{err}")
                }
            })?;
    }

    if let Err(err) = fs::rename(&temp_db, &target_db) {
        let _ = fs::remove_file(&temp_db);
        return Err(if is_english() {
            format!("Failed to finalize the migrated database: {err}")
        } else {
            format!("写入新数据目录失败：{err}")
        });
    }

    if let Err(err) = state::write_custom_root(&app, &target_root) {
        let _ = fs::remove_file(&target_db);
        return Err(err);
    }

    // 旧数据库当前仍被占用，登记到下次启动时删除
    if delete_old {
        let old_db = state.storage.db.clone();
        let old_files = [
            old_db.clone(),
            with_suffix(&old_db, "-wal"),
            with_suffix(&old_db, "-shm"),
        ];
        if let Err(err) = state::write_cleanup_files(&app, &old_files) {
            log::warn!("登记旧数据清理任务失败：{err}");
        }
    }

    log::info!("数据目录已迁移：{}", target_root.display());
    Ok(())
}

/// 迁移完成后异步重启，让新配置生效
#[tauri::command]
pub fn restart_app(app: AppHandle) {
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(400));
        app.restart();
    });
}
