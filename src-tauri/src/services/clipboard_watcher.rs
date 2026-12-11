use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rusqlite::{params, OptionalExtension};
use sha2::{Digest, Sha256};
use tauri::{AppHandle, Emitter, Manager};

use crate::state::AppState;

/// 剪贴板轮询间隔；比边缘感应慢，避免频繁打开系统剪贴板
const POLL_INTERVAL: Duration = Duration::from_millis(600);
/// 单条文本最大字符数，超出部分截断（按字符边界安全截断）
const MAX_CHARS: usize = 100_000;
/// 设置项缺失或非法时的保留条数
const DEFAULT_LIMIT: i64 = 100;

/// 启动剪贴板监听线程；失败只记录日志，不影响应用运行
pub fn start(app: AppHandle) {
    let spawned = std::thread::Builder::new()
        .name("clipboard-watcher".to_string())
        .spawn(move || run(app));

    if let Err(err) = spawned {
        log::warn!("启动剪贴板监听线程失败：{err}");
    }
}

fn run(app: AppHandle) {
    // 当前已入库内容的 hash，用于跳过重复轮询
    let mut last_hash: Option<String> = None;

    loop {
        if let Some(text) = read_clipboard_text() {
            // 保留原始前后空白，只做长度截断
            let text = truncate_chars(&text);
            let hash = hash_text(&text);
            if last_hash.as_deref() != Some(hash.as_str()) {
                match store(&app, &text, &hash) {
                    Ok(()) => {
                        last_hash = Some(hash);
                        if let Err(err) = app.emit("clipboard-updated", ()) {
                            log::warn!("发送 clipboard-updated 事件失败：{err}");
                        }
                    }
                    // 入库失败不更新 hash，下个周期重试
                    Err(err) => log::warn!("记录剪贴板内容失败：{err}"),
                }
            }
        }

        std::thread::sleep(POLL_INTERVAL);
    }
}

/// 读取剪贴板文本；无文本、非文本内容或读取失败都返回 None
fn read_clipboard_text() -> Option<String> {
    let mut clipboard = match arboard::Clipboard::new() {
        Ok(clipboard) => clipboard,
        Err(err) => {
            log::warn!("打开系统剪贴板失败：{err}");
            return None;
        }
    };

    match clipboard.get_text() {
        Ok(text) if !text.trim().is_empty() => Some(text),
        _ => None,
    }
}

/// 按字符数截断，保证落在 UTF-8 字符边界上
fn truncate_chars(text: &str) -> String {
    match text.char_indices().nth(MAX_CHARS) {
        Some((index, _)) => text[..index].to_string(),
        None => text.to_string(),
    }
}

fn hash_text(text: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(text.as_bytes());
    format!("{:x}", hasher.finalize())
}

/// 由其他功能主动把文本加入剪贴板历史（不读取系统剪贴板）
pub fn push_text(app: &AppHandle, text: &str) -> Result<(), String> {
    if text.trim().is_empty() {
        return Err("内容为空，无法加入剪贴板历史".to_string());
    }
    let text = truncate_chars(text);
    let hash = hash_text(&text);
    store(app, &text, &hash)?;
    if let Err(err) = app.emit("clipboard-updated", ()) {
        log::warn!("发送 clipboard-updated 事件失败：{err}");
    }
    Ok(())
}

fn now_millis() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as i64)
        .unwrap_or_default()
}

/// 读取保留条数，缺失或非法时使用默认值
fn read_limit(conn: &rusqlite::Connection) -> i64 {
    let stored = conn
        .query_row(
            "SELECT value FROM settings WHERE key = 'clipboard_limit'",
            [],
            |row| row.get::<_, String>(0),
        )
        .optional();

    match stored {
        Ok(Some(value)) => match value.parse::<i64>() {
            Ok(limit) if (10..=1000).contains(&limit) => limit,
            _ => DEFAULT_LIMIT,
        },
        _ => DEFAULT_LIMIT,
    }
}

/// 同 hash 只保留一条并置顶，随后按上限裁剪
fn store(app: &AppHandle, content: &str, hash: &str) -> Result<(), String> {
    let state = app.state::<AppState>();
    let conn = state
        .db
        .lock()
        .map_err(|_| "数据库连接锁不可用".to_string())?;

    let limit = read_limit(&conn);
    let now = now_millis();

    let existing: Option<i64> = conn
        .query_row("SELECT id FROM clipboard WHERE hash = ?1 LIMIT 1", [hash], |row| {
            row.get(0)
        })
        .optional()
        .map_err(|err| format!("查询剪贴板内容失败：{err}"))?;

    match existing {
        Some(id) => conn
            .execute(
                "UPDATE clipboard SET created_at = ?1 WHERE id = ?2",
                params![now, id],
            )
            .map_err(|err| format!("更新剪贴板内容失败：{err}"))?,
        None => conn
            .execute(
                "INSERT INTO clipboard (content, hash, created_at) VALUES (?1, ?2, ?3)",
                params![content, hash, now],
            )
            .map_err(|err| format!("写入剪贴板内容失败：{err}"))?,
    };

    conn.execute(
        "DELETE FROM clipboard WHERE id NOT IN \
         (SELECT id FROM clipboard ORDER BY created_at DESC, id DESC LIMIT ?1)",
        [limit],
    )
    .map_err(|err| format!("裁剪剪贴板历史失败：{err}"))?;

    Ok(())
}
