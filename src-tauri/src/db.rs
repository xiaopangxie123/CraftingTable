use std::path::Path;

use rusqlite::Connection;

/// 版本化迁移脚本，索引即版本号，按顺序执行且只执行一次
const MIGRATIONS: &[&str] = &[
    // v1：四张表、索引与默认设置
    r#"
    CREATE TABLE IF NOT EXISTS notes (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        title TEXT NOT NULL DEFAULT '',
        content TEXT NOT NULL DEFAULT '',
        created_at INTEGER NOT NULL,
        updated_at INTEGER NOT NULL
    );
    CREATE TABLE IF NOT EXISTS files (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        name TEXT NOT NULL,
        original_path TEXT NOT NULL,
        stored_path TEXT NOT NULL,
        size INTEGER NOT NULL DEFAULT 0,
        is_dir INTEGER NOT NULL DEFAULT 0,
        created_at INTEGER NOT NULL
    );
    CREATE TABLE IF NOT EXISTS clipboard (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        content TEXT NOT NULL,
        hash TEXT NOT NULL,
        created_at INTEGER NOT NULL
    );
    CREATE TABLE IF NOT EXISTS settings (
        key TEXT PRIMARY KEY,
        value TEXT NOT NULL
    );
    CREATE INDEX IF NOT EXISTS idx_clipboard_hash ON clipboard(hash);
    CREATE INDEX IF NOT EXISTS idx_clipboard_created_at ON clipboard(created_at);
    CREATE INDEX IF NOT EXISTS idx_files_created_at ON files(created_at);
    CREATE INDEX IF NOT EXISTS idx_notes_updated_at ON notes(updated_at);
    INSERT OR IGNORE INTO settings (key, value) VALUES ('global_shortcut', 'Alt+Space');
    INSERT OR IGNORE INTO settings (key, value) VALUES ('theme', 'system');
    INSERT OR IGNORE INTO settings (key, value) VALUES ('clipboard_limit', '100');
    INSERT OR IGNORE INTO settings (key, value) VALUES ('clipboard_auto_paste', 'false');
    "#,
    // v2：便签标签、宏表与 P1 设置默认值
    r#"
    ALTER TABLE notes ADD COLUMN tags TEXT NOT NULL DEFAULT '';
    CREATE TABLE IF NOT EXISTS macros (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        name TEXT NOT NULL,
        shortcut TEXT NOT NULL,
        actions_json TEXT NOT NULL DEFAULT '[]',
        enabled INTEGER NOT NULL DEFAULT 1,
        created_at INTEGER NOT NULL
    );
    CREATE UNIQUE INDEX IF NOT EXISTS idx_macros_shortcut ON macros(shortcut);
    INSERT OR IGNORE INTO settings (key, value) VALUES ('ai_enabled', 'false');
    INSERT OR IGNORE INTO settings (key, value) VALUES ('ai_endpoint', '');
    INSERT OR IGNORE INTO settings (key, value) VALUES ('ai_model', '');
    INSERT OR IGNORE INTO settings (key, value) VALUES ('ai_api_key', '');
    INSERT OR IGNORE INTO settings (key, value) VALUES ('share_port', '8787');
    INSERT OR IGNORE INTO settings (key, value) VALUES ('share_ttl_minutes', '30');
    INSERT OR IGNORE INTO settings (key, value) VALUES ('share_tunnel_enabled', 'false');
    INSERT OR IGNORE INTO settings (key, value) VALUES ('share_tunnel_url', '');
    INSERT OR IGNORE INTO settings (key, value) VALUES ('edge_sense_width', '8');
    INSERT OR IGNORE INTO settings (key, value) VALUES ('edge_trigger_delay_ms', '150');
    INSERT OR IGNORE INTO settings (key, value) VALUES ('habit_stats_enabled', 'false');
    "#,
    // v3：自定义功能按键（执行命令 / 打开网页 / 打开文件或软件）
    r#"
    CREATE TABLE IF NOT EXISTS quick_actions (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        label TEXT NOT NULL,
        action_type TEXT NOT NULL,
        target TEXT NOT NULL,
        created_at INTEGER NOT NULL
    );
    CREATE INDEX IF NOT EXISTS idx_quick_actions_created_at ON quick_actions(created_at);
    "#,
    // v4：文件中转站改为索引模式，stored_path 指向源文件，不再保留副本
    r#"
    UPDATE files SET stored_path = original_path WHERE stored_path <> original_path;
    "#,
    // v5：本地习惯统计事件与提示设置
    r#"
    CREATE TABLE IF NOT EXISTS habit_events (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        feature TEXT NOT NULL,
        action TEXT NOT NULL,
        detail TEXT NOT NULL DEFAULT '',
        hour INTEGER NOT NULL,
        day TEXT NOT NULL,
        created_at INTEGER NOT NULL
    );
    CREATE INDEX IF NOT EXISTS idx_habit_events_day ON habit_events(day);
    CREATE INDEX IF NOT EXISTS idx_habit_events_feature_hour ON habit_events(feature, hour);
    INSERT OR IGNORE INTO settings (key, value) VALUES ('habit_hint_enabled', 'true');
    INSERT OR IGNORE INTO settings (key, value) VALUES ('habit_last_hint_day', '');
    "#,
    // v6：分享支持“仅下载一次”和“永久有效”开关
    r#"
    INSERT OR IGNORE INTO settings (key, value) VALUES ('share_one_time', 'true');
    INSERT OR IGNORE INTO settings (key, value) VALUES ('share_permanent', 'false');
    "#,
    // v7：便签新增分类字段，供手动编辑与 AI 分类
    r#"
    ALTER TABLE notes ADD COLUMN category TEXT NOT NULL DEFAULT '';
    "#,
    // v8：开机自启设置
    r#"
    INSERT OR IGNORE INTO settings (key, value) VALUES ('auto_start', 'false');
    "#,
    // v9：触发区上下位置与界面缩放
    r#"
    INSERT OR IGNORE INTO settings (key, value) VALUES ('edge_zone_offset_percent', '0');
    INSERT OR IGNORE INTO settings (key, value) VALUES ('ui_scale_percent', '100');
    "#,
    // v10：主题强调色
    r#"
    INSERT OR IGNORE INTO settings (key, value) VALUES ('accent_color', '#6c5ce7');
    "#,
    // v11：界面语言
    r#"
    INSERT OR IGNORE INTO settings (key, value) VALUES ('language', 'zh-CN');
    "#,
    // v12：自动检查更新，默认开启
    r#"
    INSERT OR IGNORE INTO settings (key, value) VALUES ('update_check_enabled', 'true');
    "#,
    // v13：AI 判断临时便签停留时间，默认关闭
    r#"
    INSERT OR IGNORE INTO settings (key, value) VALUES ('ai_ttl_enabled', 'false');
    "#,
    // v14：文件夹条目记录内部文件数量；文件夹拖出方式默认打包 zip
    r#"
    ALTER TABLE files ADD COLUMN child_count INTEGER NOT NULL DEFAULT 0;
    INSERT OR IGNORE INTO settings (key, value) VALUES ('folder_drag_mode', 'zip');
    "#,
    // v15：记录源文件修改时间，用于检测外部修改 / 丢失
    r#"
    ALTER TABLE files ADD COLUMN source_mtime INTEGER NOT NULL DEFAULT 0;
    "#,
    // v16：便签置顶标记
    r#"
    ALTER TABLE notes ADD COLUMN pinned INTEGER NOT NULL DEFAULT 0;
    "#,
    // v17：收取（浏览器发送备忘到临时便签），默认关闭
    r#"
    INSERT OR IGNORE INTO settings (key, value) VALUES ('receive_enabled', 'false');
    "#,
    // v18：收取服务端口，默认 8788（与文件分享 8787 错开）
    r#"
    INSERT OR IGNORE INTO settings (key, value) VALUES ('receive_port', '8788');
    "#,
    // v19：收取密码保护，默认关闭
    r#"
    INSERT OR IGNORE INTO settings (key, value) VALUES ('receive_password_enabled', 'false');
    INSERT OR IGNORE INTO settings (key, value) VALUES ('receive_password', '');
    "#,
];

/// 打开（或创建）数据库并执行迁移
pub fn open(db_path: &Path) -> Result<Connection, String> {
    let mut conn = Connection::open(db_path)
        .map_err(|err| format!("打开数据库 {} 失败：{err}", db_path.display()))?;

    conn.execute_batch("PRAGMA journal_mode = WAL; PRAGMA foreign_keys = ON;")
        .map_err(|err| format!("初始化数据库 PRAGMA 失败：{err}"))?;

    migrate(&mut conn)?;
    Ok(conn)
}

/// 依据 PRAGMA user_version 逐版本执行迁移，可重复调用
fn migrate(conn: &mut Connection) -> Result<(), String> {
    let mut version: i64 = conn
        .pragma_query_value(None, "user_version", |row| row.get(0))
        .map_err(|err| format!("读取数据库版本失败：{err}"))?;

    while (version as usize) < MIGRATIONS.len() {
        let next = version + 1;
        let tx = conn
            .transaction()
            .map_err(|err| format!("开启迁移事务失败：{err}"))?;
        tx.execute_batch(MIGRATIONS[version as usize])
            .map_err(|err| format!("执行数据库迁移 v{next} 失败：{err}"))?;
        tx.pragma_update(None, "user_version", next)
            .map_err(|err| format!("写入数据库版本 v{next} 失败：{err}"))?;
        tx.commit()
            .map_err(|err| format!("提交数据库迁移 v{next} 失败：{err}"))?;
        version = next;
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn migrations_are_idempotent() {
        let path =
            std::env::temp_dir().join(format!("craftingtable-test-{}.db", std::process::id()));

        let conn = open(&path).expect("首次打开数据库");
        let version: i64 = conn
            .pragma_query_value(None, "user_version", |row| row.get(0))
            .unwrap();
        assert_eq!(version, MIGRATIONS.len() as i64);
        let tags_column: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM pragma_table_info('notes') WHERE name = 'tags'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(tags_column, 1);
        let macros_table: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'macros'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(macros_table, 1);
        let shortcut: String = conn
            .query_row(
                "SELECT value FROM settings WHERE key = 'global_shortcut'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(shortcut, "Alt+Space");
        drop(conn);

        // 重复打开不应再次执行迁移或覆盖已有数据
        let conn = open(&path).expect("二次打开数据库");
        let version: i64 = conn
            .pragma_query_value(None, "user_version", |row| row.get(0))
            .unwrap();
        assert_eq!(version, MIGRATIONS.len() as i64);
        let quick_actions_table: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'quick_actions'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(quick_actions_table, 1);
        drop(conn);

        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(path.with_extension("db-wal"));
        let _ = std::fs::remove_file(path.with_extension("db-shm"));
    }
}
