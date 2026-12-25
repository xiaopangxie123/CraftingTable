mod commands;
mod db;
mod i18n;
mod models;
mod services;
mod state;

use std::path::PathBuf;
use std::time::Instant;

use tauri::Manager;
use tauri_plugin_log::{Target, TargetKind};

/// Builder 阶段拿不到 AppHandle，按 Windows 约定使用 %APPDATA%\com.craftingtable.app\logs
fn log_dir() -> Option<PathBuf> {
    std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .map(|appdata| appdata.join("com.craftingtable.app").join("logs"))
}

/// 启动失败：写日志、发系统通知，随后返回 Err 让应用退出
fn startup_failed(app: &tauri::AppHandle, message: &str) -> Box<dyn std::error::Error> {
    log::error!("启动失败：{message}");
    notify_startup_failed(app, message);
    message.to_string().into()
}

fn notify_startup_failed(app: &tauri::AppHandle, message: &str) {
    use tauri_plugin_notification::NotificationExt;

    if let Err(err) = app
        .notification()
        .builder()
        .title(crate::i18n::tr(
            "CraftingTable 启动失败",
            "CraftingTable failed to start",
        ))
        .body(message)
        .show()
    {
        log::warn!("发送启动失败通知失败：{err}");
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let started = Instant::now();

    let mut log_targets = Vec::new();
    // 目录不可写时降级为控制台输出，不能让日志初始化阻断应用启动
    match log_dir() {
        Some(dir) => match std::fs::create_dir_all(&dir) {
            Ok(()) => log_targets.push(Target::new(TargetKind::Folder {
                path: dir,
                file_name: Some("craftingtable.log".to_string()),
            })),
            Err(err) => eprintln!("创建日志目录 {} 失败：{err}，日志降级为控制台", dir.display()),
        },
        None => eprintln!("无法确定日志目录，日志降级为控制台"),
    }
    // 至少保留一个目标；调试构建始终输出到控制台
    #[cfg(debug_assertions)]
    log_targets.push(Target::new(TargetKind::Stdout));
    if log_targets.is_empty() {
        log_targets.push(Target::new(TargetKind::Stdout));
    }

    tauri::Builder::default()
        .plugin(
            tauri_plugin_log::Builder::new()
                .level(log::LevelFilter::Info)
                .targets(log_targets)
                .build(),
        )
        .plugin(tauri_plugin_global_shortcut::Builder::new().build())
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_drag::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .setup(move |app| {
            // 数据库是核心依赖，初始化失败直接终止启动
            let storage = match state::init_storage(app.handle()) {
                Ok(storage) => storage,
                Err(err) => return Err(startup_failed(app.handle(), &err)),
            };
            // 数据库文件尚不存在即视为首次启动，供前端弹出欢迎提示
            let first_launch = !storage.db.exists();
            // 上次迁移若选择删除旧数据，此时旧数据库已关闭，可以安全清理
            state::process_cleanup(app.handle(), &storage.db);
            let conn = match db::open(&storage.db) {
                Ok(conn) => conn,
                Err(err) => return Err(startup_failed(app.handle(), &err)),
            };
            // 后端通知与托盘菜单需要跟随界面语言
            i18n::load(&conn);

            let app_state = state::AppState {
                db: std::sync::Mutex::new(conn),
                storage,
                drag_active: std::sync::atomic::AtomicBool::new(false),
                preview_open: std::sync::atomic::AtomicBool::new(false),
                undo: std::sync::Mutex::new(Vec::new()),
                note_undo: std::sync::Mutex::new(Vec::new()),
                pending_cuts: std::sync::Mutex::new(std::collections::HashMap::new()),
                last_foreground: std::sync::atomic::AtomicIsize::new(0),
                temp_notes: std::sync::Mutex::new(Vec::new()),
                next_temp_note_id: std::sync::atomic::AtomicI64::new(-1),
                edge_sense_width: std::sync::atomic::AtomicI64::new(8),
                edge_trigger_delay_ms: std::sync::atomic::AtomicI64::new(150),
                edge_zone_offset_percent: std::sync::atomic::AtomicI64::new(0),
                ui_scale_percent: std::sync::atomic::AtomicI64::new(100),
                first_launch: std::sync::atomic::AtomicBool::new(first_launch),
            };
            log::info!("数据目录：{}", app_state.storage.root.display());
            // 允许预览区通过资源协议读取数据目录 images 下的便签图片
            if let Err(err) = app
                .asset_protocol_scope()
                .allow_directory(&app_state.storage.images, true)
            {
                log::warn!("允许访问便签图片目录失败：{err}");
            }
            if let Err(err) = commands::autostart::sync_auto_start(&app_state) {
                log::warn!("同步开机自启设置失败：{err}");
            }
            app.manage(app_state);

            // 边缘感应参数需在创建感应窗口前载入
            commands::window::load_edge_settings(app.handle());

            // 主窗口：亚克力背景、右侧停靠并隐藏，等待快捷键或边缘拖拽呼出
            if let Some(main) = app.get_webview_window(commands::window::MAIN_LABEL) {
                if let Err(err) = window_vibrancy::apply_acrylic(&main, None) {
                    log::warn!("应用亚克力效果失败：{err}");
                }
                commands::window::round_window_corners(&main);
                if let Err(err) = commands::window::update_main_window_layout(app.handle()) {
                    log::warn!("主窗口布局失败：{err}");
                }
                if let Err(err) = main.hide() {
                    log::warn!("隐藏主窗口失败：{err}");
                }
                commands::window::register_main_window_events(app.handle(), &main);
                commands::shutdown::install_shutdown_guard(app.handle());
            } else {
                log::warn!("未找到主窗口，跳过窗口初始化");
            }

            // WebView2 的子窗口可能晚于 wry 初始化，显示前再覆盖注册一次原生拖放目标
            commands::dragdrop::install(app.handle().clone());
            {
                let handle = app.handle().clone();
                std::thread::spawn(move || {
                    std::thread::sleep(std::time::Duration::from_millis(1200));
                    #[cfg(windows)]
                    if let Some(main) = handle.get_webview_window(commands::window::MAIN_LABEL) {
                        commands::window::disable_webview_autofill(&main);
                    }
                    commands::dragdrop::install(handle);
                });
            }

            if let Err(err) = commands::window::create_sentinel(app.handle()) {
                log::warn!("边缘感应窗口初始化失败：{err}");
            }
            if let Err(err) = commands::window::create_tray_menu_window(app.handle()) {
                log::warn!("托盘菜单窗口初始化失败：{err}");
            }

            services::watcher::start(app.handle().clone());
            services::clipboard_watcher::start(app.handle().clone());
            commands::habit::start_hint_loop(app.handle().clone());
            commands::window::register_shortcut_from_settings(app.handle());
            commands::macros::register_enabled_macros(app.handle());

            // 收取：设置中开启后随应用启动
            {
                let handle = app.handle().clone();
                tauri::async_runtime::spawn(async move {
                    let enabled = {
                        let state = handle.state::<state::AppState>();
                        let Ok(conn) = state.db.lock() else {
                            return;
                        };
                        conn.query_row(
                            "SELECT value FROM settings WHERE key = 'receive_enabled'",
                            [],
                            |row| row.get::<_, String>(0),
                        )
                        .map(|value| matches!(value.as_str(), "true" | "1"))
                        .unwrap_or(false)
                    };
                    if enabled {
                        if let Err(err) = commands::receive::start_server(handle).await {
                            log::warn!("自动启动收取服务失败：{err}");
                        }
                    }
                });
            }

            if let Err(err) = commands::window::create_tray(app.handle()) {
                log::warn!("创建系统托盘失败：{err}");
            }

            log::info!(
                "CraftingTable ready in {} ms",
                started.elapsed().as_millis()
            );
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::files::list_files,
            commands::files::open_file,
            commands::files::files_limit,
            commands::files::import_paths,
            commands::files::clear_files,
            commands::files::delete_file,
            commands::files::delete_files,
            commands::files::undo_last,
            commands::files::prepare_cut,
            commands::files::finish_cut,
            commands::files::prepare_drag_path,
            commands::files::check_file_sources,
            commands::files::get_drag_icon,
            commands::notes::list_notes,
            commands::notes::create_note,
            commands::notes::save_note,
            commands::notes::delete_note,
            commands::notes::delete_notes,
            commands::notes::list_temp_notes,
            commands::notes::set_temp_note_pinned,
            commands::notes::set_note_pinned,
            commands::notes::create_temp_note,
            commands::notes::update_temp_note,
            commands::notes::delete_temp_note,
            commands::notes::delete_temp_notes,
            commands::notes::undo_note_delete,
            commands::notes::set_temp_note_ttl,
            commands::notes::promote_temp_notes,
            commands::notes::export_note_markdown,
            commands::ai::ai_test_connection,
            commands::ai::ai_suggest_notes,
            commands::ai::ai_group_files,
            commands::ai::ai_apply_tags,
            commands::ai::ai_apply_categories,
            commands::ai::ai_apply_merge,
            commands::ai::ai_continue_note,
            commands::ai::ai_polish_note,
            commands::ai::ai_suggest_ttl,
            commands::ocr::ocr_image,
            commands::ocr::ocr_clipboard_image,
            commands::images::save_image_data,
            commands::images::save_clipboard_image,
            commands::autostart::set_auto_start,
            commands::settings::get_settings,
            commands::settings::save_setting,
            commands::clipboard::list_clipboard,
            commands::clipboard::copy_clipboard,
            commands::clipboard::clear_clipboard,
            commands::clipboard::read_clipboard_text,
            commands::clipboard::write_clipboard_text,
            commands::clipboard::push_clipboard_text,
            commands::macros::list_macros,
            commands::macros::create_macro,
            commands::macros::update_macro,
            commands::macros::delete_macro,
            commands::macros::set_macro_enabled,
            commands::macros::run_macro,
            commands::share::start_share,
            commands::share::stop_share_file,
            commands::share::stop_share,
            commands::share::get_share_status,
            commands::receive::start_receive,
            commands::receive::stop_receive,
            commands::receive::get_receive_status,
            commands::quick_actions::list_quick_actions,
            commands::quick_actions::create_quick_action,
            commands::quick_actions::update_quick_action,
            commands::quick_actions::delete_quick_action,
            commands::quick_actions::run_quick_action,
            commands::habit::record_habit_view,
            commands::habit::get_habit_summary,
            commands::habit::clear_habit_stats,
            commands::window::toggle_main_window,
            commands::window::show_main_window,
            commands::window::hide_main_window,
            commands::window::pin_main_window,
            commands::window::update_shortcut,
            commands::window::tray_menu_action,
            commands::welcome::take_first_launch,
            commands::welcome::open_readme,
            commands::storage::get_storage_info,
            commands::storage::delete_app_data,
            commands::storage::migrate_storage,
            commands::storage::restart_app,
            commands::update::check_update,
            commands::update::open_update_page
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
