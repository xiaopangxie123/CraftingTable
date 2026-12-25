use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicIsize};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use tauri::Manager;

use crate::models::{Note, TempNote};

/// 数据目录配置文件；始终放在默认应用数据目录，避免跟随数据库移动后丢失
const STORAGE_CONFIG_FILE: &str = "storage.json";
/// 待删除的旧数据文件清单；下次启动时旧数据库已关闭，可以安全删除
const STORAGE_CLEANUP_FILE: &str = "storage-cleanup.json";

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct StorageConfig {
    root: String,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CleanupConfig {
    files: Vec<String>,
}

/// 应用数据目录布局，后续 notes/files/clipboard 模块共用
pub struct StoragePaths {
    pub root: PathBuf,
    pub files: PathBuf,
    pub trash: PathBuf,
    pub logs: PathBuf,
    /// 便签正文插入的图片，随数据目录一并迁移
    pub images: PathBuf,
    pub db: PathBuf,
}

/// files 表的一行，temp 文件台的落库记录
#[derive(Debug, Clone)]
pub struct FileRecord {
    pub id: i64,
    pub name: String,
    pub original_path: String,
    pub stored_path: String,
    pub size: i64,
    pub is_dir: bool,
    /// 文件夹内部的文件数量（递归）；普通文件为 0
    pub child_count: i64,
    /// 索引时记录的源文件修改时间（Unix 毫秒）；0 表示尚未记录
    pub source_mtime: i64,
    pub created_at: i64,
}

/// 撤销时用于恢复的单条记录：记录本体 + 备份位置
#[derive(Debug, Clone)]
pub struct FileEntrySnapshot {
    pub record: FileRecord,
    pub backup: PathBuf,
}

/// 一次可撤销操作，entries 按原顺序恢复
#[derive(Debug, Clone)]
pub struct UndoAction {
    pub description: String,
    pub entries: Vec<FileEntrySnapshot>,
}

/// 一次可撤销的便签删除操作，保存被删便签的完整快照
#[derive(Debug, Clone)]
pub enum NoteUndoAction {
    /// 被删除的永久便签，按原顺序写回数据库
    Permanent(Vec<Note>),
    /// 被删除的临时便签，按原顺序放回内存
    Temp(Vec<TempNote>),
}

/// 已准备但尚未结束的剪切拖拽（备份用于拖放成功后撤销）
#[derive(Debug, Clone)]
pub struct PendingCut {
    pub record: FileRecord,
    pub backup: PathBuf,
}

/// 全局应用状态：单连接 + Mutex 足以支撑本应用的低频写入
pub struct AppState {
    pub db: Mutex<rusqlite::Connection>,
    pub storage: StoragePaths,
    /// 文件拖拽是否正在进入主窗口，用于避免拖拽结束后立即停靠
    pub drag_active: AtomicBool,
    /// 是否由边缘悬停临时呼出；为 true 时鼠标离开窗口自动隐藏
    pub preview_open: AtomicBool,
    /// 撤销栈，栈顶是最近一次操作
    pub undo: Mutex<Vec<UndoAction>>,
    /// 便签删除撤销栈，栈顶是最近一次删除操作
    pub note_undo: Mutex<Vec<NoteUndoAction>>,
    /// 已 prepare_cut、等待 finish_cut 的条目
    pub pending_cuts: Mutex<HashMap<i64, PendingCut>>,
    /// 最近一个非本应用的前台窗口 HWND，自动粘贴时用于恢复焦点
    pub last_foreground: AtomicIsize,
    /// 临时便签：只存内存，退出即丢
    pub temp_notes: Mutex<Vec<TempNote>>,
    /// 临时便签使用负数 id，避免与 SQLite 永久便签冲突
    pub next_temp_note_id: AtomicI64,
    /// 右边缘感应条宽度（逻辑像素），由设置 edge_sense_width 同步
    pub edge_sense_width: AtomicI64,
    /// 边缘悬停触发延迟（毫秒），由设置 edge_trigger_delay_ms 同步
    pub edge_trigger_delay_ms: AtomicI64,
    /// 触发区垂直偏移百分比，由设置 edge_zone_offset_percent 同步
    pub edge_zone_offset_percent: AtomicI64,
    /// 主窗口与触发区缩放百分比，由设置 ui_scale_percent 同步
    pub ui_scale_percent: AtomicI64,
    /// 本次启动是否为首次启动（启动时数据库文件尚不存在），由欢迎弹窗读取并消费
    pub first_launch: AtomicBool,
}

/// 默认数据目录；获取系统目录失败时退回到当前工作目录
pub fn default_root(app: &tauri::AppHandle) -> PathBuf {
    app.path().app_data_dir().unwrap_or_else(|err| {
        log::warn!("无法获取应用数据目录（{err}），退回当前工作目录");
        std::env::current_dir()
            .unwrap_or_default()
            .join("craftingtable-data")
    })
}

/// 数据目录配置文件的固定位置，位于默认应用数据目录
fn config_path(app: &tauri::AppHandle) -> PathBuf {
    default_root(app).join(STORAGE_CONFIG_FILE)
}

/// 读取用户自定义的数据目录；文件缺失、格式错误或路径非绝对路径时忽略
fn read_custom_root(app: &tauri::AppHandle) -> Option<PathBuf> {
    let path = config_path(app);
    let text = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return None,
        Err(err) => {
            log::warn!("读取数据目录配置 {} 失败：{err}", path.display());
            return None;
        }
    };

    match serde_json::from_str::<StorageConfig>(&text) {
        Ok(config) => {
            let root = PathBuf::from(config.root);
            if root.is_absolute() {
                Some(root)
            } else {
                log::warn!("数据目录配置不是绝对路径，已忽略：{}", root.display());
                None
            }
        }
        Err(err) => {
            log::warn!("解析数据目录配置失败：{err}");
            None
        }
    }
}

/// 将数据目录写入配置；先写临时文件再替换，避免中途失败留下半个 JSON
pub fn write_custom_root(app: &tauri::AppHandle, root: &Path) -> Result<(), String> {
    let path = config_path(app);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|err| format!("创建配置目录 {} 失败：{err}", parent.display()))?;
    }

    let content = serde_json::to_string_pretty(&StorageConfig {
        root: root.to_string_lossy().into_owned(),
    })
    .map_err(|err| format!("序列化数据目录配置失败：{err}"))?;

    let temp = path.with_extension("json.tmp");
    fs::write(&temp, content)
        .map_err(|err| format!("写入数据目录配置 {} 失败：{err}", temp.display()))?;
    fs::rename(&temp, &path).map_err(|err| {
        let _ = fs::remove_file(&temp);
        format!("保存数据目录配置 {} 失败：{err}", path.display())
    })
}

/// 旧数据清理清单位置，与数据目录配置放在一起
fn cleanup_path(app: &tauri::AppHandle) -> PathBuf {
    default_root(app).join(STORAGE_CLEANUP_FILE)
}

/// 记录迁移后需要删除的旧文件；实际删除推迟到下次启动
pub fn write_cleanup_files(app: &tauri::AppHandle, paths: &[PathBuf]) -> Result<(), String> {
    let path = cleanup_path(app);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|err| format!("创建配置目录 {} 失败：{err}", parent.display()))?;
    }

    let content = serde_json::to_string_pretty(&CleanupConfig {
        files: paths
            .iter()
            .map(|path| path.to_string_lossy().into_owned())
            .collect(),
    })
    .map_err(|err| format!("序列化旧数据清单失败：{err}"))?;

    let temp = path.with_extension("json.tmp");
    fs::write(&temp, content)
        .map_err(|err| format!("写入旧数据清单 {} 失败：{err}", temp.display()))?;
    fs::rename(&temp, &path).map_err(|err| {
        let _ = fs::remove_file(&temp);
        format!("保存旧数据清单 {} 失败：{err}", path.display())
    })
}

/// 启动时执行上次迁移留下的清理任务；active_db 对应的文件永远不会被删除
pub fn process_cleanup(app: &tauri::AppHandle, active_db: &Path) {
    let path = cleanup_path(app);
    let text = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return,
        Err(err) => {
            log::warn!("读取旧数据清单失败：{err}");
            return;
        }
    };

    let files = match serde_json::from_str::<CleanupConfig>(&text) {
        Ok(config) => config.files,
        Err(err) => {
            log::warn!("解析旧数据清单失败：{err}");
            let _ = fs::remove_file(&path);
            return;
        }
    };

    let active = active_db.to_string_lossy().to_lowercase();
    for file in files {
        let candidate = PathBuf::from(&file);
        // 同时保护当前数据库的 -wal / -shm 附属文件
        if candidate.to_string_lossy().to_lowercase().starts_with(&active) {
            log::warn!("跳过删除当前数据库：{}", candidate.display());
            continue;
        }
        // 迁移后的旧图片目录按目录整体删除
        if candidate.is_dir() {
            match fs::remove_dir_all(&candidate) {
                Ok(()) => log::info!("已删除旧数据目录：{}", candidate.display()),
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
                Err(err) => {
                    log::warn!("删除旧数据目录 {} 失败：{err}", candidate.display())
                }
            }
            continue;
        }
        match fs::remove_file(&candidate) {
            Ok(()) => log::info!("已删除旧数据文件：{}", candidate.display()),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => log::warn!("删除旧数据文件 {} 失败：{err}", candidate.display()),
        }
    }
    let _ = fs::remove_file(&path);
}

fn build_storage(root: PathBuf) -> StoragePaths {
    StoragePaths {
        files: root.join("files"),
        trash: root.join("trash"),
        logs: root.join("logs"),
        images: root.join("images"),
        db: root.join("craftingtable.db"),
        root,
    }
}

fn ensure_dirs(storage: &StoragePaths) -> Result<(), String> {
    for dir in [
        &storage.root,
        &storage.files,
        &storage.trash,
        &storage.logs,
        &storage.images,
    ] {
        fs::create_dir_all(dir)
            .map_err(|err| format!("创建目录 {} 失败：{err}", dir.display()))?;
    }
    Ok(())
}

/// 初始化应用数据目录；优先使用配置中的自定义目录，不可用时回退默认目录
pub fn init_storage(app: &tauri::AppHandle) -> Result<StoragePaths, String> {
    let default_root = default_root(app);

    if let Some(custom_root) = read_custom_root(app) {
        let storage = build_storage(custom_root);
        match ensure_dirs(&storage) {
            Ok(()) => {
                log::info!("使用自定义数据目录：{}", storage.root.display());
                return Ok(storage);
            }
            Err(err) => {
                log::error!("自定义数据目录不可用，回退默认目录：{err}");
            }
        }
    }

    let storage = build_storage(default_root);
    ensure_dirs(&storage)?;
    Ok(storage)
}
