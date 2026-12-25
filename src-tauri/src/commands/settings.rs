use std::sync::atomic::Ordering;

use rusqlite::{params, Connection, OptionalExtension};

use crate::models::Settings;
use crate::state::AppState;

/// 读取单个设置项，键不存在时返回 None
fn read_value(conn: &Connection, key: &str) -> Result<Option<String>, String> {
    conn.query_row("SELECT value FROM settings WHERE key = ?1", [key], |row| {
        row.get(0)
    })
    .optional()
    .map_err(|err| format!("读取设置 {key} 失败：{err}"))
}

/// 快捷键的合法性：非空且不超过 64 个字符
fn valid_shortcut(value: &str) -> bool {
    !value.trim().is_empty() && value.chars().count() <= 64
}

/// 强调色只接受 #RRGGBB，避免前端注入任意 CSS
fn valid_accent_color(value: &str) -> bool {
    value.len() == 7
        && value.starts_with('#')
        && value[1..].chars().all(|ch| ch.is_ascii_hexdigit())
}

fn read_bool_setting(conn: &Connection, key: &str, default: bool) -> Result<bool, String> {
    match read_value(conn, key)? {
        Some(value) => match value.as_str() {
            "true" => Ok(true),
            "false" => Ok(false),
            _ => {
                log::warn!("设置项 {key} 的值无效（{value}），使用默认值");
                Ok(default)
            }
        },
        None => {
            log::warn!("缺少设置项 {key}，使用默认值");
            Ok(default)
        }
    }
}

fn read_int_setting(
    conn: &Connection,
    key: &str,
    default: i64,
    min: i64,
    max: i64,
) -> Result<i64, String> {
    match read_value(conn, key)? {
        Some(value) => match value.parse::<i64>() {
            Ok(number) if (min..=max).contains(&number) => Ok(number),
            _ => {
                log::warn!("设置项 {key} 的值无效（{value}），使用默认值");
                Ok(default)
            }
        },
        None => {
            log::warn!("缺少设置项 {key}，使用默认值");
            Ok(default)
        }
    }
}

fn read_text_setting(
    conn: &Connection,
    key: &str,
    default: &str,
    max_chars: usize,
) -> Result<String, String> {
    match read_value(conn, key)? {
        Some(value) if value.chars().count() <= max_chars => Ok(value),
        Some(value) => {
            log::warn!("设置项 {key} 的值过长（{}），使用默认值", value.chars().count());
            Ok(default.to_string())
        }
        None => {
            log::warn!("缺少设置项 {key}，使用默认值");
            Ok(default.to_string())
        }
    }
}

#[tauri::command]
pub fn get_settings(state: tauri::State<AppState>) -> Result<Settings, String> {
    let defaults = Settings::default();
    let conn = state
        .db
        .lock()
        .map_err(|_| "数据库连接锁不可用".to_string())?;

    let global_shortcut = match read_value(&conn, "global_shortcut")? {
        Some(value) if valid_shortcut(&value) => value,
        Some(value) => {
            log::warn!("设置项 global_shortcut 的值无效（{value}），使用默认值");
            defaults.global_shortcut.clone()
        }
        None => {
            log::warn!("缺少设置项 global_shortcut，使用默认值");
            defaults.global_shortcut.clone()
        }
    };

    let theme = match read_value(&conn, "theme")? {
        Some(value) if matches!(value.as_str(), "system" | "light" | "dark") => value,
        Some(value) => {
            log::warn!("设置项 theme 的值无效（{value}），使用默认值");
            defaults.theme.clone()
        }
        None => {
            log::warn!("缺少设置项 theme，使用默认值");
            defaults.theme.clone()
        }
    };

    let language = match read_value(&conn, "language")? {
        Some(value) if matches!(value.as_str(), "zh-CN" | "en-US") => value,
        Some(value) => {
            log::warn!("设置项 language 的值无效（{value}），使用默认值");
            defaults.language.clone()
        }
        None => {
            log::warn!("缺少设置项 language，使用默认值");
            defaults.language.clone()
        }
    };

    let accent_color = match read_value(&conn, "accent_color")? {
        Some(value) if valid_accent_color(&value) => value,
        Some(value) => {
            log::warn!("设置项 accent_color 的值无效（{value}），使用默认值");
            defaults.accent_color.clone()
        }
        None => {
            log::warn!("缺少设置项 accent_color，使用默认值");
            defaults.accent_color.clone()
        }
    };

    let clipboard_limit = match read_value(&conn, "clipboard_limit")? {
        Some(value) => match value.parse::<i64>() {
            Ok(limit) if (10..=1000).contains(&limit) => limit,
            _ => {
                log::warn!("设置项 clipboard_limit 的值无效（{value}），使用默认值");
                defaults.clipboard_limit
            }
        },
        None => {
            log::warn!("缺少设置项 clipboard_limit，使用默认值");
            defaults.clipboard_limit
        }
    };

    let clipboard_auto_paste = match read_value(&conn, "clipboard_auto_paste")? {
        Some(value) => match value.as_str() {
            "true" => true,
            "false" => false,
            _ => {
                log::warn!("设置项 clipboard_auto_paste 的值无效（{value}），使用默认值");
                defaults.clipboard_auto_paste
            }
        },
        None => {
            log::warn!("缺少设置项 clipboard_auto_paste，使用默认值");
            defaults.clipboard_auto_paste
        }
    };

    let auto_start = read_bool_setting(&conn, "auto_start", defaults.auto_start)?;
    let ai_enabled = read_bool_setting(&conn, "ai_enabled", defaults.ai_enabled)?;
    let ai_endpoint = read_text_setting(&conn, "ai_endpoint", &defaults.ai_endpoint, 512)?;
    let ai_model = read_text_setting(&conn, "ai_model", &defaults.ai_model, 128)?;
    let ai_api_key = read_text_setting(&conn, "ai_api_key", &defaults.ai_api_key, 512)?;
    let ai_ttl_enabled = read_bool_setting(&conn, "ai_ttl_enabled", defaults.ai_ttl_enabled)?;
    let ocr_enabled = read_bool_setting(&conn, "ocr_enabled", defaults.ocr_enabled)?;
    let ocr_endpoint = read_text_setting(&conn, "ocr_endpoint", &defaults.ocr_endpoint, 512)?;
    let ocr_model = read_text_setting(&conn, "ocr_model", &defaults.ocr_model, 128)?;
    let ocr_api_key = read_text_setting(&conn, "ocr_api_key", &defaults.ocr_api_key, 512)?;
    let share_port = read_int_setting(&conn, "share_port", defaults.share_port, 1024, 65535)?;
    let share_ttl_minutes = read_int_setting(
        &conn,
        "share_ttl_minutes",
        defaults.share_ttl_minutes,
        1,
        1440,
    )?;
    let share_tunnel_enabled = read_bool_setting(
        &conn,
        "share_tunnel_enabled",
        defaults.share_tunnel_enabled,
    )?;
    let share_tunnel_url = read_text_setting(
        &conn,
        "share_tunnel_url",
        &defaults.share_tunnel_url,
        512,
    )?;
    let share_one_time = read_bool_setting(&conn, "share_one_time", defaults.share_one_time)?;
    let share_permanent = read_bool_setting(&conn, "share_permanent", defaults.share_permanent)?;
    let receive_enabled = read_bool_setting(&conn, "receive_enabled", defaults.receive_enabled)?;
    let receive_port = read_int_setting(
        &conn,
        "receive_port",
        defaults.receive_port,
        1024,
        65535,
    )?;
    let receive_password_enabled = read_bool_setting(
        &conn,
        "receive_password_enabled",
        defaults.receive_password_enabled,
    )?;
    let receive_password = read_text_setting(
        &conn,
        "receive_password",
        &defaults.receive_password,
        128,
    )?;
    let edge_sense_width = read_int_setting(
        &conn,
        "edge_sense_width",
        defaults.edge_sense_width,
        1,
        64,
    )?;
    let edge_trigger_delay_ms = read_int_setting(
        &conn,
        "edge_trigger_delay_ms",
        defaults.edge_trigger_delay_ms,
        0,
        2000,
    )?;
    let edge_zone_offset_percent = read_int_setting(
        &conn,
        "edge_zone_offset_percent",
        defaults.edge_zone_offset_percent,
        -40,
        40,
    )?;
    let ui_scale_percent = read_int_setting(
        &conn,
        "ui_scale_percent",
        defaults.ui_scale_percent,
        80,
        140,
    )?;
    let habit_stats_enabled = read_bool_setting(
        &conn,
        "habit_stats_enabled",
        defaults.habit_stats_enabled,
    )?;
    let habit_hint_enabled =
        read_bool_setting(&conn, "habit_hint_enabled", defaults.habit_hint_enabled)?;
    let update_check_enabled = read_bool_setting(
        &conn,
        "update_check_enabled",
        defaults.update_check_enabled,
    )?;
    let actions_view_mode = match read_value(&conn, "actions_view_mode")? {
        Some(value) if matches!(value.as_str(), "list" | "grid") => value,
        Some(value) => {
            log::warn!("设置项 actions_view_mode 的值无效（{value}），使用默认值");
            defaults.actions_view_mode.clone()
        }
        None => {
            log::warn!("缺少设置项 actions_view_mode，使用默认值");
            defaults.actions_view_mode.clone()
        }
    };

    let folder_drag_mode = match read_value(&conn, "folder_drag_mode")? {
        Some(value) if matches!(value.as_str(), "zip" | "structure") => value,
        Some(value) => {
            log::warn!("设置项 folder_drag_mode 的值无效（{value}），使用默认值");
            defaults.folder_drag_mode.clone()
        }
        None => {
            log::warn!("缺少设置项 folder_drag_mode，使用默认值");
            defaults.folder_drag_mode.clone()
        }
    };

    Ok(Settings {
        global_shortcut,
        theme,
        language,
        accent_color,
        auto_start,
        clipboard_limit,
        clipboard_auto_paste,
        ai_enabled,
        ai_endpoint,
        ai_model,
        ai_api_key,
        ai_ttl_enabled,
        ocr_enabled,
        ocr_endpoint,
        ocr_model,
        ocr_api_key,
        share_port,
        share_ttl_minutes,
        share_tunnel_enabled,
        share_tunnel_url,
        share_one_time,
        share_permanent,
        receive_enabled,
        receive_port,
        receive_password_enabled,
        receive_password,
        edge_sense_width,
        edge_trigger_delay_ms,
        edge_zone_offset_percent,
        ui_scale_percent,
        habit_stats_enabled,
        habit_hint_enabled,
        update_check_enabled,
        actions_view_mode,
        folder_drag_mode,
    })
}

#[tauri::command]
pub fn save_setting(
    app: tauri::AppHandle,
    key: String,
    value: String,
    state: tauri::State<AppState>,
) -> Result<(), String> {
    match key.as_str() {
        "global_shortcut" => {
            if value.trim().is_empty() {
                return Err("快捷键不能为空".to_string());
            }
            if value.chars().count() > 64 {
                return Err("快捷键长度不能超过 64 个字符".to_string());
            }
        }
        "theme" => {
            if !matches!(value.as_str(), "system" | "light" | "dark") {
                return Err("主题只能是 system、light 或 dark".to_string());
            }
        }
        "language" => {
            if !matches!(value.as_str(), "zh-CN" | "en-US") {
                return Err("语言只能是 zh-CN 或 en-US".to_string());
            }
        }
        "accent_color" => {
            if !valid_accent_color(&value) {
                return Err("主题色必须是 #RRGGBB 格式".to_string());
            }
        }
        "clipboard_limit" => match value.parse::<i64>() {
            Ok(limit) if (10..=1000).contains(&limit) => {}
            Ok(_) => return Err("剪贴板保留条数必须在 10 到 1000 之间".to_string()),
            Err(_) => return Err("剪贴板保留条数必须是整数".to_string()),
        },
        "clipboard_auto_paste" => {
            if value != "true" && value != "false" {
                return Err("自动粘贴只能是 true 或 false".to_string());
            }
        }
        "ai_enabled"
        | "ai_ttl_enabled"
        | "ocr_enabled"
        | "share_tunnel_enabled"
        | "share_one_time"
        | "share_permanent"
        | "receive_enabled"
        | "habit_stats_enabled"
        | "habit_hint_enabled"
        | "update_check_enabled" => {
            if value != "true" && value != "false" {
                return Err(format!("设置项 {key} 只能是 true 或 false"));
            }
        }
        "share_tunnel_url" => {
            if value.chars().count() > 512 {
                return Err("设置项 share_tunnel_url 长度不能超过 512 个字符".to_string());
            }
            let trimmed = value.trim();
            if !trimmed.is_empty()
                && !(trimmed.starts_with("http://") || trimmed.starts_with("https://"))
            {
                return Err("公网地址必须以 http:// 或 https:// 开头".to_string());
            }
        }
        "ai_endpoint" | "ocr_endpoint" => {
            if value.chars().count() > 512 {
                return Err(format!("设置项 {key} 长度不能超过 512 个字符"));
            }
        }
        "ai_model" | "ocr_model" => {
            if value.chars().count() > 128 {
                return Err("模型名称长度不能超过 128 个字符".to_string());
            }
        }
        "ai_api_key" | "ocr_api_key" => {
            if value.chars().count() > 512 {
                return Err("API Key 长度不能超过 512 个字符".to_string());
            }
        }
        "share_port" => match value.parse::<i64>() {
            Ok(port) if (1024..=65535).contains(&port) => {}
            _ => return Err("共享端口必须在 1024 到 65535 之间".to_string()),
        },
        "receive_port" => match value.parse::<i64>() {
            Ok(port) if (1024..=65535).contains(&port) => {}
            _ => return Err("收取端口必须在 1024 到 65535 之间".to_string()),
        },
        "receive_password_enabled" => {
            if value != "true" && value != "false" {
                return Err("收取密码保护只能是 true 或 false".to_string());
            }
            if value == "true" {
                let conn = state
                    .db
                    .lock()
                    .map_err(|_| "数据库连接锁不可用".to_string())?;
                let password = read_text_setting(&conn, "receive_password", "", 128)?;
                if password.trim().is_empty() {
                    return Err("请先设置收取密码".to_string());
                }
            }
        }
        "receive_password" => {
            if value.chars().count() > 128 {
                return Err("收取密码长度不能超过 128 个字符".to_string());
            }
            if value.trim().is_empty() {
                let conn = state
                    .db
                    .lock()
                    .map_err(|_| "数据库连接锁不可用".to_string())?;
                let enabled = read_bool_setting(&conn, "receive_password_enabled", false)?;
                if enabled {
                    return Err("收取密码保护开启时密码不能为空".to_string());
                }
            }
        }
        "share_ttl_minutes" => match value.parse::<i64>() {
            Ok(ttl) if (1..=1440).contains(&ttl) => {}
            _ => return Err("共享有效期必须在 1 到 1440 分钟之间".to_string()),
        },
        "edge_sense_width" => match value.parse::<i64>() {
            Ok(width) if (1..=64).contains(&width) => {}
            _ => return Err("边缘感应宽度必须在 1 到 64 之间".to_string()),
        },
        "edge_trigger_delay_ms" => match value.parse::<i64>() {
            Ok(delay) if (0..=2000).contains(&delay) => {}
            _ => return Err("边缘触发时序必须在 0 到 2000 毫秒之间".to_string()),
        },
        "edge_zone_offset_percent" => match value.parse::<i64>() {
            Ok(offset) if (-40..=40).contains(&offset) => {}
            _ => return Err("触发区位置必须在 -40 到 40 之间".to_string()),
        },
        "ui_scale_percent" => match value.parse::<i64>() {
            Ok(scale) if (80..=140).contains(&scale) => {}
            _ => return Err("界面缩放必须在 80 到 140 之间".to_string()),
        },
        "actions_view_mode" => {
            if !matches!(value.as_str(), "list" | "grid") {
                return Err("自定义功能视图只能是 list 或 grid".to_string());
            }
        }
        "folder_drag_mode" => {
            if !matches!(value.as_str(), "zip" | "structure") {
                return Err("文件夹拖出方式只能是 zip 或 structure".to_string());
            }
        }
        _ => return Err(format!("不支持的设置项：{key}")),
    }

    // 先释放数据库锁，再进行运行时状态同步，避免回调中再次加锁时死锁
    {
        let conn = state
            .db
            .lock()
            .map_err(|_| "数据库连接锁不可用".to_string())?;

        conn.execute(
            "INSERT OR REPLACE INTO settings (key, value) VALUES (?1, ?2)",
            params![key, value],
        )
        .map_err(|err| format!("保存设置 {key} 失败：{err}"))?;
    }

    // 边缘感应参数在保存后即时生效
    let parsed = value.parse::<i64>().ok();
    match (key.as_str(), parsed) {
        ("edge_sense_width", Some(width)) => {
            state.edge_sense_width.store(width, Ordering::SeqCst);
            if let Err(err) = crate::commands::window::update_sentinel_geometry(&app) {
                log::warn!("调整边缘感应窗口失败：{err}");
            }
        }
        ("edge_trigger_delay_ms", Some(delay)) => {
            state.edge_trigger_delay_ms.store(delay, Ordering::SeqCst);
        }
        ("edge_zone_offset_percent", Some(offset)) => {
            state
                .edge_zone_offset_percent
                .store(offset, Ordering::SeqCst);
            if let Err(err) = crate::commands::window::update_sentinel_geometry(&app) {
                log::warn!("调整触发区位置失败：{err}");
            }
        }
        ("ui_scale_percent", Some(scale)) => {
            state.ui_scale_percent.store(scale, Ordering::SeqCst);
            if let Err(err) = crate::commands::window::update_main_window_layout(&app) {
                log::warn!("调整主窗口缩放失败：{err}");
            }
            if let Err(err) = crate::commands::window::update_sentinel_geometry(&app) {
                log::warn!("调整触发区缩放失败：{err}");
            }
        }
        ("accent_color", _) => {
            crate::commands::window::set_edge_hint_accent(&app, &value);
        }
        ("language", _) => {
            crate::i18n::set_english(value == "en-US");
        }
        _ => {}
    }

    log::info!("设置已保存：{key} = {value}");
    Ok(())
}
