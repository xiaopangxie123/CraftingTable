use std::sync::atomic::{AtomicBool, Ordering};

use rusqlite::Connection;

/// 后端文案语言开关；只影响面向用户的提示与通知，日志保持中文便于排查
static ENGLISH: AtomicBool = AtomicBool::new(false);

/// 从 settings 表读取语言并初始化；应用启动与切换语言时调用
pub fn load(conn: &Connection) {
    let english = conn
        .query_row("SELECT value FROM settings WHERE key = 'language'", [], |row| {
            row.get::<_, String>(0)
        })
        .map(|value| value == "en-US")
        .unwrap_or(false);
    set_english(english);
}

pub fn set_english(english: bool) {
    ENGLISH.store(english, Ordering::Relaxed);
}

pub fn is_english() -> bool {
    ENGLISH.load(Ordering::Relaxed)
}

/// 按当前语言返回中文或英文文案
pub fn tr(zh: &str, en: &str) -> String {
    if is_english() {
        en.to_string()
    } else {
        zh.to_string()
    }
}
