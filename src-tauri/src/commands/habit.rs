//! 本地习惯统计：仅记录功能、动作与非敏感摘要（目录 / 数量 / 类型），
//! 不记录命令正文、URL 或剪贴板内容；数据只保存在本地 SQLite。

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rusqlite::{params, OptionalExtension};
use tauri::{AppHandle, Manager, State};

use crate::models::HabitSummary;
use crate::state::AppState;

/// 允许记录的功能，其余调用直接忽略
const ALLOWED_FEATURES: [&str; 4] = ["notes", "files", "clipboard", "actions"];
/// 摘要字段最大字符数，避免异常输入撑大本地表
const DETAIL_MAX_CHARS: usize = 512;
/// 快捷键设置缺失或不可读时的回退值
const DEFAULT_SHORTCUT: &str = "Alt+Space";
/// 习惯成立的最少事件数与覆盖天数
const HINT_MIN_EVENTS: i64 = 5;
const HINT_MIN_DAYS: i64 = 3;
/// 启动后延迟检查，避免开机即打扰；之后每 15 分钟检查一次
const HINT_START_DELAY: Duration = Duration::from_secs(5);
const HINT_INTERVAL: Duration = Duration::from_secs(15 * 60);

/// 当前 Unix 毫秒时间戳；系统时钟异常时退回 0
fn now_millis() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as i64)
        .unwrap_or_default()
}

/// 记录一次习惯事件；开关关闭、功能非法或写入失败都只记日志，不影响主流程
pub fn record_habit_event(state: &AppState, feature: &str, action: &str, detail: &str) {
    if !ALLOWED_FEATURES.contains(&feature) {
        return;
    }

    let detail: String = detail.chars().take(DETAIL_MAX_CHARS).collect();
    if let Err(err) = insert_event(state, feature, action, &detail) {
        log::warn!("记录习惯事件失败（{feature}/{action}）：{err}");
    }
}

fn insert_event(state: &AppState, feature: &str, action: &str, detail: &str) -> Result<(), String> {
    let conn = state
        .db
        .lock()
        .map_err(|_| "数据库连接锁不可用".to_string())?;

    let enabled = conn
        .query_row(
            "SELECT value FROM settings WHERE key = 'habit_stats_enabled'",
            [],
            |row| row.get::<_, String>(0),
        )
        .optional()
        .map_err(|err| format!("读取习惯统计开关失败：{err}"))?;
    if enabled.as_deref() != Some("true") {
        return Ok(());
    }

    // 本地时间由 SQLite 计算，避免依赖系统时区换算
    conn.execute(
        "INSERT INTO habit_events (feature, action, detail, hour, day, created_at) \
         VALUES (?1, ?2, ?3, CAST(strftime('%H','now','localtime') AS INTEGER), \
         strftime('%Y-%m-%d','now','localtime'), ?4)",
        params![feature, action, detail, now_millis()],
    )
    .map_err(|err| format!("写入习惯事件失败：{err}"))?;

    // 顺带清理 90 天前的历史，保持本地表体积可控
    conn.execute(
        "DELETE FROM habit_events WHERE day < date('now','localtime','-90 day')",
        [],
    )
    .map_err(|err| format!("清理习惯事件失败：{err}"))?;

    Ok(())
}

/// 前端记录视图切换等轻量事件；失败时返回错误，由前端自行忽略
#[tauri::command(rename = "record_habit_event")]
pub fn record_habit_view(
    feature: String,
    action: String,
    detail: Option<String>,
    state: State<AppState>,
) -> Result<(), String> {
    if !ALLOWED_FEATURES.contains(&feature.as_str()) {
        return Err(format!("不支持的习惯功能：{feature}"));
    }

    record_habit_event(
        state.inner(),
        &feature,
        &action,
        detail.as_deref().unwrap_or_default(),
    );
    Ok(())
}

/// 近 30 天习惯摘要：最常用功能、最活跃时段与最常用导出目录
#[tauri::command]
pub fn get_habit_summary(state: State<AppState>) -> Result<HabitSummary, String> {
    let conn = state
        .db
        .lock()
        .map_err(|_| "数据库连接锁不可用".to_string())?;

    let event_count: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM habit_events WHERE day >= date('now','localtime','-30 day')",
            [],
            |row| row.get(0),
        )
        .map_err(|err| format!("统计习惯事件总数失败：{err}"))?;

    let top_feature: Option<String> = conn
        .query_row(
            "SELECT feature FROM habit_events WHERE day >= date('now','localtime','-30 day') \
             GROUP BY feature ORDER BY COUNT(*) DESC, feature ASC LIMIT 1",
            [],
            |row| row.get(0),
        )
        .optional()
        .map_err(|err| format!("统计最常用功能失败：{err}"))?;

    let top_hour: Option<i64> = conn
        .query_row(
            "SELECT hour FROM habit_events WHERE day >= date('now','localtime','-30 day') \
             GROUP BY hour ORDER BY COUNT(*) DESC, hour ASC LIMIT 1",
            [],
            |row| row.get(0),
        )
        .optional()
        .map_err(|err| format!("统计最活跃时段失败：{err}"))?;

    let top_export_dir: Option<String> = conn
        .query_row(
            "SELECT detail FROM habit_events \
             WHERE day >= date('now','localtime','-30 day') AND action = 'export' AND detail <> '' \
             GROUP BY detail ORDER BY COUNT(*) DESC, detail ASC LIMIT 1",
            [],
            |row| row.get(0),
        )
        .optional()
        .map_err(|err| format!("统计导出目录失败：{err}"))?;

    Ok(HabitSummary {
        event_count,
        top_feature,
        top_hour,
        top_export_dir,
    })
}

/// 清空全部习惯事件，并把最近提示日期重置为空
#[tauri::command]
pub fn clear_habit_stats(state: State<AppState>) -> Result<(), String> {
    let conn = state
        .db
        .lock()
        .map_err(|_| "数据库连接锁不可用".to_string())?;

    conn.execute("DELETE FROM habit_events", [])
        .map_err(|err| format!("清空习惯事件失败：{err}"))?;
    conn.execute(
        "INSERT OR REPLACE INTO settings (key, value) VALUES ('habit_last_hint_day', '')",
        [],
    )
    .map_err(|err| format!("重置习惯提示日期失败：{err}"))?;

    log::info!("本地习惯统计已清空");
    Ok(())
}

/// 提示相关设置快照，读取后立即释放数据库锁
struct HintSettings {
    stats_enabled: bool,
    hint_enabled: bool,
    last_hint_day: String,
    shortcut: String,
}

fn read_hint_settings(app: &AppHandle) -> Result<HintSettings, String> {
    let app_state = app.state::<AppState>();
    let conn = app_state
        .db
        .lock()
        .map_err(|_| "数据库连接锁不可用".to_string())?;

    let read = |key: &str| {
        conn.query_row("SELECT value FROM settings WHERE key = ?1", [key], |row| {
            row.get::<_, String>(0)
        })
        .optional()
        .ok()
        .flatten()
    };

    Ok(HintSettings {
        stats_enabled: read("habit_stats_enabled").as_deref() == Some("true"),
        hint_enabled: read("habit_hint_enabled").as_deref() == Some("true"),
        last_hint_day: read("habit_last_hint_day").unwrap_or_default(),
        shortcut: read("global_shortcut").unwrap_or_else(|| DEFAULT_SHORTCUT.to_string()),
    })
}

/// 用 SQLite 计算本地当前小时（0-23）与日期（YYYY-MM-DD）
fn local_hour_and_day(app: &AppHandle) -> Result<(i64, String), String> {
    let app_state = app.state::<AppState>();
    let conn = app_state
        .db
        .lock()
        .map_err(|_| "数据库连接锁不可用".to_string())?;

    conn.query_row(
        "SELECT CAST(strftime('%H','now','localtime') AS INTEGER), \
         strftime('%Y-%m-%d','now','localtime')",
        [],
        |row| Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?)),
    )
    .map_err(|err| format!("读取本地时间失败：{err}"))
}

/// 近 30 天同一时段最常用的功能与出现次数、覆盖天数
fn top_feature_for_hour(app: &AppHandle, hour: i64) -> Result<Option<(String, i64, i64)>, String> {
    let app_state = app.state::<AppState>();
    let conn = app_state
        .db
        .lock()
        .map_err(|_| "数据库连接锁不可用".to_string())?;

    conn.query_row(
        "SELECT feature, COUNT(*) AS cnt, COUNT(DISTINCT day) AS days \
         FROM habit_events \
         WHERE day >= date('now','localtime','-30 day') AND hour = ?1 \
         GROUP BY feature \
         ORDER BY cnt DESC, feature ASC \
         LIMIT 1",
        params![hour],
        |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, i64>(2)?,
            ))
        },
    )
    .optional()
    .map_err(|err| format!("统计当前时段习惯失败：{err}"))
}

fn mark_hint_shown(app: &AppHandle, day: &str) -> Result<(), String> {
    let app_state = app.state::<AppState>();
    let conn = app_state
        .db
        .lock()
        .map_err(|_| "数据库连接锁不可用".to_string())?;

    conn.execute(
        "INSERT OR REPLACE INTO settings (key, value) VALUES ('habit_last_hint_day', ?1)",
        params![day],
    )
    .map(|_| ())
    .map_err(|err| format!("写入习惯提示日期失败：{err}"))
}

fn feature_label(feature: &str) -> &str {
    let english = crate::i18n::is_english();
    match feature {
        "notes" => {
            if english {
                "Notes"
            } else {
                "备忘"
            }
        }
        "files" => {
            if english {
                "Files"
            } else {
                "文件"
            }
        }
        "clipboard" => {
            if english {
                "Clipboard"
            } else {
                "剪贴板"
            }
        }
        "actions" => {
            if english {
                "Quick actions"
            } else {
                "自定义功能"
            }
        }
        _ => feature,
    }
}

/// 检查是否满足习惯提示条件；任何异常都只记日志，不向 UI 抛错
pub fn maybe_show_habit_hint(app: &AppHandle) {
    if let Err(err) = show_habit_hint(app) {
        log::warn!("检查使用习惯提示失败：{err}");
    }
}

fn show_habit_hint(app: &AppHandle) -> Result<(), String> {
    let settings = read_hint_settings(app)?;
    if !settings.stats_enabled || !settings.hint_enabled {
        return Ok(());
    }

    // 窗口已打开时不再打扰
    if crate::commands::window::main_window_is_visible(app) {
        return Ok(());
    }

    let (hour, today) = local_hour_and_day(app)?;
    let Some((feature, count, days)) = top_feature_for_hour(app, hour)? else {
        return Ok(());
    };
    if count < HINT_MIN_EVENTS || days < HINT_MIN_DAYS {
        return Ok(());
    }
    // 同一天最多提示一次
    if settings.last_hint_day == today {
        return Ok(());
    }

    let label = feature_label(&feature);
    let body = if crate::i18n::is_english() {
        format!(
            "You often open {label} around this time. Press {} to summon it.",
            settings.shortcut
        )
    } else {
        format!(
            "这个时间你常打开「{label}」，按 {} 可以直接呼出。",
            settings.shortcut
        )
    };

    use tauri_plugin_notification::NotificationExt;
    if let Err(err) = app
        .notification()
        .builder()
        .title(crate::i18n::tr("CraftingTable 使用习惯", "CraftingTable habits"))
        .body(&body)
        .show()
    {
        log::warn!("发送使用习惯提示失败：{err}");
        return Ok(());
    }

    if let Err(err) = mark_hint_shown(app, &today) {
        log::warn!("记录使用习惯提示日期失败：{err}");
    }
    log::info!("已发送使用习惯提示：{feature}（{count} 次 / {days} 天）");
    Ok(())
}

/// 启动后台线程：先延迟 5 秒，之后每 15 分钟检查一次；线程内不持锁休眠
pub fn start_hint_loop(app: AppHandle) {
    let spawned = std::thread::Builder::new()
        .name("habit-hint".to_string())
        .spawn(move || {
            std::thread::sleep(HINT_START_DELAY);
            loop {
                maybe_show_habit_hint(&app);
                std::thread::sleep(HINT_INTERVAL);
            }
        });

    if let Err(err) = spawned {
        log::warn!("启动使用习惯提示线程失败：{err}");
    }
}
