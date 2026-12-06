use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicIsize};
use std::sync::Mutex;

use tauri::Manager;

use crate::models::TempNote;

/// 应用数据目录布局，后续 notes/files/clipboard 模块共用
pub struct StoragePaths {
    pub root: PathBuf,
    pub files: PathBuf,
    pub trash: PathBuf,
    pub logs: PathBuf,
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
}

/// 初始化应用数据目录；获取系统目录失败时退回到当前工作目录
pub fn init_storage(app: &tauri::AppHandle) -> Result<StoragePaths, String> {
    let root = app.path().app_data_dir().unwrap_or_else(|err| {
        log::warn!("无法获取应用数据目录（{err}），退回当前工作目录");
        std::env::current_dir()
            .unwrap_or_default()
            .join("craftingtable-data")
    });

    let storage = StoragePaths {
        files: root.join("files"),
        trash: root.join("trash"),
        logs: root.join("logs"),
        db: root.join("craftingtable.db"),
        root,
    };

    for dir in [&storage.root, &storage.files, &storage.trash, &storage.logs] {
        std::fs::create_dir_all(dir)
            .map_err(|err| format!("创建目录 {} 失败：{err}", dir.display()))?;
    }

    Ok(storage)
}
