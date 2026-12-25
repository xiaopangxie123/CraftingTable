//! 局域网文件共享：axum HTTP 服务 + 会话/一次性 token + TTL。
//! 只允许分享文件中转站内已落库的副本，不提供目录列表，不发起公网连接。

use std::net::{IpAddr, Ipv4Addr};
use std::path::PathBuf;
use std::sync::{Arc, Mutex as StdMutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use axum::extract::{Path, State as AxumState};
use axum::http::header::{CONTENT_DISPOSITION, CONTENT_TYPE};
use axum::http::{HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::Router;
use rand::RngCore;
use rusqlite::{Connection, OptionalExtension};
use serde::Serialize;
use tauri::{AppHandle, Emitter, State};

use crate::commands::habit::record_habit_event;
use crate::state::AppState;

static SHARE: OnceLock<StdMutex<Option<RunningShare>>> = OnceLock::new();

fn share_state() -> &'static StdMutex<Option<RunningShare>> {
    SHARE.get_or_init(|| StdMutex::new(None))
}

fn lock_state() -> std::sync::MutexGuard<'static, Option<RunningShare>> {
    share_state()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

struct RunningShare {
    session_token: String,
    /// 0 表示永久有效
    expires_at: i64,
    one_time: bool,
    url: String,
    files: Arc<StdMutex<Vec<ShareEntry>>>,
    shutdown: Option<tokio::sync::oneshot::Sender<()>>,
}

#[derive(Clone)]
struct ShareEntry {
    id: i64,
    name: String,
    path: PathBuf,
    token: String,
    used: bool,
    /// 单个文件的过期时间；0 表示永久有效
    expires_at: i64,
}

#[derive(Clone)]
struct ShareContext {
    session_token: Arc<String>,
    one_time: bool,
    files: Arc<StdMutex<Vec<ShareEntry>>>,
    app: AppHandle,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ShareFileLink {
    pub id: i64,
    pub name: String,
    pub url: String,
    pub used: bool,
    /// 单个文件的过期时间；0 表示永久有效
    pub expires_at: i64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ShareInfo {
    pub active: bool,
    pub url: String,
    /// 0 表示永久有效
    pub expires_at: i64,
    pub one_time: bool,
    pub files: Vec<ShareFileLink>,
}

pub(crate) fn now_millis() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as i64)
        .unwrap_or_default()
}

fn entry_is_live(entry: &ShareEntry, now: i64) -> bool {
    entry.expires_at == 0 || now < entry.expires_at
}

fn has_live_entries(entries: &[ShareEntry], now: i64) -> bool {
    entries.iter().any(|entry| entry_is_live(entry, now))
}

/// 会话整体有效期：任一文件永久则返回 0，否则取最晚的文件过期时间
fn session_expiry(entries: &[ShareEntry]) -> i64 {
    if entries.iter().any(|entry| entry.expires_at == 0) {
        0
    } else {
        entries
            .iter()
            .map(|entry| entry.expires_at)
            .max()
            .unwrap_or_default()
    }
}

fn file_link(base_url: &str, session_token: &str, entry: &ShareEntry) -> ShareFileLink {
    ShareFileLink {
        id: entry.id,
        name: entry.name.clone(),
        url: format!("{base_url}/s/{session_token}/{}", entry.token),
        used: entry.used,
        expires_at: entry.expires_at,
    }
}

pub(crate) fn read_int_setting(conn: &Connection, key: &str, default: i64) -> i64 {
    conn.query_row("SELECT value FROM settings WHERE key = ?1", [key], |row| {
        row.get::<_, String>(0)
    })
    .optional()
    .ok()
    .flatten()
    .and_then(|value| value.parse::<i64>().ok())
    .unwrap_or(default)
}

pub(crate) fn read_bool_setting(conn: &Connection, key: &str, default: bool) -> bool {
    conn.query_row("SELECT value FROM settings WHERE key = ?1", [key], |row| {
        row.get::<_, String>(0)
    })
    .optional()
    .ok()
    .flatten()
    .map(|value| matches!(value.as_str(), "true" | "1"))
    .unwrap_or(default)
}

pub(crate) fn read_text_setting(conn: &Connection, key: &str, default: &str) -> String {
    conn.query_row("SELECT value FROM settings WHERE key = ?1", [key], |row| {
        row.get::<_, String>(0)
    })
    .optional()
    .ok()
    .flatten()
    .unwrap_or_else(|| default.to_string())
}

/// 校验并规范化公网地址：仅接受 http(s)，去掉末尾斜杠
pub(crate) fn public_base_url(raw: &str) -> Option<String> {
    let trimmed = raw.trim().trim_end_matches('/');
    if trimmed.is_empty() || trimmed.chars().count() > 512 {
        return None;
    }
    if !(trimmed.starts_with("http://") || trimmed.starts_with("https://")) {
        return None;
    }
    Some(trimmed.to_string())
}

/// 128 位随机 token，32 位十六进制字符串
fn random_token() -> String {
    let mut bytes = [0u8; 16];
    rand::thread_rng().fill_bytes(&mut bytes);
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

pub(crate) fn lan_ip() -> Option<IpAddr> {
    // UDP connect 不会发送数据，只用于让系统选择出口网卡地址
    let socket = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    socket.connect("8.8.8.8:80").ok()?;
    socket.local_addr().ok().map(|addr| addr.ip())
}

/// RFC 5987 的文件名百分号编码，保证响应头为 ASCII
fn percent_encode(value: &str) -> String {
    let mut encoded = String::new();
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            encoded.push(byte as char);
        } else {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }
    encoded
}

pub(crate) fn notify(app: &AppHandle, title: &str, body: &str) {
    use tauri_plugin_notification::NotificationExt;

    if let Err(err) = app.notification().builder().title(title).body(body).show() {
        log::warn!("发送分享通知失败：{err}");
    }
}

/// 停止当前会话；服务任务收到信号后优雅退出并清理全局状态
fn stop_running_share() {
    let shutdown = {
        let mut guard = lock_state();
        guard.take().and_then(|mut running| running.shutdown.take())
    };
    if let Some(sender) = shutdown {
        let _ = sender.send(());
    }
}

async fn root_handler() -> StatusCode {
    StatusCode::NOT_FOUND
}

async fn download_handler(
    Path((session, file_token)): Path<(String, String)>,
    AxumState(ctx): AxumState<ShareContext>,
) -> Response {
    if session != *ctx.session_token {
        return (StatusCode::NOT_FOUND, "链接无效").into_response();
    }

    let (path, name) = {
        let Ok(mut files) = ctx.files.lock() else {
            return (StatusCode::INTERNAL_SERVER_ERROR, "内部错误").into_response();
        };
        let now = now_millis();
        let Some(entry) = files.iter_mut().find(|entry| entry.token == file_token) else {
            return (StatusCode::NOT_FOUND, "链接无效").into_response();
        };
        if entry.expires_at > 0 && now >= entry.expires_at {
            return (StatusCode::GONE, "文件分享已过期").into_response();
        }
        if ctx.one_time && entry.used {
            return (StatusCode::GONE, "该链接已使用").into_response();
        }
        // 仅“下载一次”模式才锁定 token；可重复模式保持链接可用
        if ctx.one_time {
            entry.used = true;
        }
        (entry.path.clone(), entry.name.clone())
    };

    // 通知前端刷新「已使用」状态
    if ctx.one_time {
        if let Err(err) = ctx.app.emit("share-updated", ()) {
            log::warn!("发送 share-updated 事件失败：{err}");
        }
    }

    match tokio::fs::read(&path).await {
        Ok(bytes) => {
            let mut response = bytes.into_response();
            let headers = response.headers_mut();
            headers.insert(
                CONTENT_TYPE,
                HeaderValue::from_static("application/octet-stream"),
            );
            let disposition = format!(
                "attachment; filename=\"download\"; filename*=UTF-8''{}",
                percent_encode(&name)
            );
            if let Ok(value) = HeaderValue::from_str(&disposition) {
                headers.insert(CONTENT_DISPOSITION, value);
            }
            log::info!("分享文件已下载：{}", path.display());
            response
        }
        Err(err) => {
            log::warn!("读取分享文件 {} 失败：{err}", path.display());
            (StatusCode::NOT_FOUND, "文件不存在").into_response()
        }
    }
}

/// 启动分享：仅接受文件，索引模式下直接分享源文件
#[tauri::command]
pub async fn start_share(
    file_ids: Vec<i64>,
    ttl_minutes: Option<i64>,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<ShareInfo, String> {
    if let Some(minutes) = ttl_minutes {
        if minutes != 0 && !(1..=1440).contains(&minutes) {
            return Err("分享时长需在 1–1440 分钟之间，或选择永久有效".to_string());
        }
    }

    let mut unique = Vec::with_capacity(file_ids.len());
    for id in file_ids {
        if !unique.contains(&id) {
            unique.push(id);
        }
    }
    if unique.is_empty() {
        return Err("请先选择要分享的文件".to_string());
    }

    let (port, default_ttl_minutes, one_time, permanent, tunnel_enabled, tunnel_url, records) = {
        let conn = state
            .db
            .lock()
            .map_err(|_| "数据库连接锁不可用".to_string())?;
        let port = read_int_setting(&conn, "share_port", 8787).clamp(1024, 65535) as u16;
        let default_ttl_minutes = read_int_setting(&conn, "share_ttl_minutes", 30).clamp(1, 1440);
        let one_time = read_bool_setting(&conn, "share_one_time", true);
        let permanent = read_bool_setting(&conn, "share_permanent", false);
        let tunnel_enabled = read_bool_setting(&conn, "share_tunnel_enabled", false);
        let tunnel_url = read_text_setting(&conn, "share_tunnel_url", "");

        let mut stmt = conn
            .prepare("SELECT id, name, stored_path, is_dir FROM files WHERE id = ?1")
            .map_err(|err| format!("读取文件记录失败：{err}"))?;
        let mut records = Vec::new();
        for id in unique {
            let record = stmt
                .query_row([id], |row| {
                    Ok((
                        row.get::<_, i64>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                        row.get::<_, bool>(3)?,
                    ))
                })
                .optional()
                .map_err(|err| format!("读取文件记录失败：{err}"))?;
            if let Some(record) = record {
                records.push(record);
            }
        }
        (
            port,
            default_ttl_minutes,
            one_time,
            permanent,
            tunnel_enabled,
            tunnel_url,
            records,
        )
    };

    let now = now_millis();
    let default_expires_at = if permanent {
        0
    } else {
        now + default_ttl_minutes * 60_000
    };
    let entry_expires_at = match ttl_minutes {
        Some(0) => 0,
        Some(minutes) => now + minutes * 60_000,
        None => default_expires_at,
    };

    let mut entries = Vec::new();
    let mut skipped = 0usize;
    for (id, name, stored_path, is_dir) in records {
        if is_dir {
            skipped += 1;
            continue;
        }
        let path = PathBuf::from(&stored_path);
        let canonical = match path.canonicalize() {
            Ok(path) => path,
            Err(err) => {
                log::warn!("分享跳过不可访问的文件 {}：{err}", path.display());
                skipped += 1;
                continue;
            }
        };
        entries.push(ShareEntry {
            id,
            name,
            path: canonical,
            token: random_token(),
            used: false,
            expires_at: entry_expires_at,
        });
    }

    if entries.is_empty() {
        return Err("所选文件中没有可分享的文件（文件夹或已删除的文件不支持分享）".to_string());
    }
    if skipped > 0 {
        notify(
            &app,
            &crate::i18n::tr("部分文件未加入分享", "Some files were not shared"),
            &if crate::i18n::is_english() {
                format!("{skipped} file(s) were skipped because they are folders or missing.")
            } else {
                format!("{skipped} 个文件因是文件夹或不存在被跳过。")
            },
        );
    }

    // 已有进行中的分享时，把新文件追加到同一会话，保证每个文件可独立分享且旧链接不失效
    {
        let mut guard = lock_state();
        if let Some(running) = guard.as_mut() {
            let mut files = running
                .files
                .lock()
                .map_err(|_| "分享文件锁不可用".to_string())?;
            if has_live_entries(&files, now_millis()) {
                let mut added = 0usize;
                for entry in entries {
                    if !files.iter().any(|item| item.id == entry.id) {
                        files.push(entry);
                        added += 1;
                    }
                }
                running.expires_at = session_expiry(&files);
                let links = files
                    .iter()
                    .map(|entry| file_link(&running.url, &running.session_token, entry))
                    .collect::<Vec<_>>();
                let info = ShareInfo {
                    active: true,
                    url: running.url.clone(),
                    expires_at: running.expires_at,
                    one_time: running.one_time,
                    files: links,
                };
                drop(files);
                drop(guard);

                if added > 0 {
                    record_habit_event(state.inner(), "files", "share", &added.to_string());
                    if let Err(err) = app.emit("share-updated", ()) {
                        log::warn!("发送 share-updated 事件失败：{err}");
                    }
                    log::info!("分享会话追加 {added} 个文件");
                }
                return Ok(info);
            }
        }
    }

    stop_running_share();

    let session_token = random_token();
    let session_expires_at = session_expiry(&entries);
    let files = Arc::new(StdMutex::new(entries.clone()));
    let context = ShareContext {
        session_token: Arc::new(session_token.clone()),
        one_time,
        files: files.clone(),
        app: app.clone(),
    };

    let router = Router::new()
        .route("/", get(root_handler))
        .route("/s/{session}/{file}", get(download_handler))
        .with_state(context);

    let listener = tokio::net::TcpListener::bind(("0.0.0.0", port))
        .await
        .map_err(|err| {
            log::error!("启动分享服务失败（端口 {port}）：{err}");
            format!("启动分享服务失败（端口 {port} 可能被占用）：{err}")
        })?;

    let ip = lan_ip().unwrap_or(IpAddr::V4(Ipv4Addr::LOCALHOST));
    let lan_url = format!("http://{ip}:{port}");
    // 配置了公网地址时优先使用，便于用户自行通过端口转发或第三方隧道分享到公网
    let url = if tunnel_enabled {
        match public_base_url(&tunnel_url) {
            Some(base) => {
                log::info!("使用公网分享地址：{base}（本机端口 {port}）");
                base
            }
            None => {
                log::warn!("公网分享已启用但地址无效（{tunnel_url}），本次使用局域网地址");
                lan_url
            }
        }
    } else {
        lan_url
    };
    let (shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel::<()>();
    let cleanup_token = session_token.clone();
    let cleanup_app = app.clone();
    let cleanup_files = files.clone();

    tauri::async_runtime::spawn(async move {
        let server = axum::serve(listener, router).with_graceful_shutdown(async move {
            let mut shutdown_rx = shutdown_rx;
            loop {
                tokio::select! {
                    _ = &mut shutdown_rx => break,
                    _ = tokio::time::sleep(Duration::from_secs(30)) => {
                        let all_expired = cleanup_files
                            .lock()
                            .map(|files| !has_live_entries(&files, now_millis()))
                            .unwrap_or(false);
                        if all_expired {
                            log::info!("分享文件均已过期，自动停止服务");
                            break;
                        }
                    }
                }
            }
        });

        if let Err(err) = server.await {
            log::error!("分享服务异常退出：{err}");
        }

        // 仅当全局仍是本次会话时清理，避免误删随后启动的新会话
        let matched = {
            let mut guard = lock_state();
            match guard.as_ref() {
                Some(running) if running.session_token == cleanup_token => {
                    *guard = None;
                    true
                }
                _ => false,
            }
        };
        if matched {
            if let Err(err) = cleanup_app.emit("share-updated", ()) {
                log::warn!("发送 share-updated 事件失败：{err}");
            }
        }
    });

    {
        let mut guard = lock_state();
        *guard = Some(RunningShare {
            session_token: session_token.clone(),
            expires_at: session_expires_at,
            one_time,
            url: url.clone(),
            files,
            shutdown: Some(shutdown_tx),
        });
    }

    log::info!(
        "局域网分享已启动：{url}（{}，{} 个文件，链接{}）",
        if session_expires_at == 0 {
            "永久有效".to_string()
        } else {
            "按文件有效期".to_string()
        },
        entries.len(),
        if one_time { "仅一次" } else { "可重复下载" }
    );
    record_habit_event(state.inner(), "files", "share", &entries.len().to_string());

    Ok(ShareInfo {
        active: true,
        url: url.clone(),
        expires_at: session_expires_at,
        one_time,
        files: entries
            .iter()
            .map(|entry| file_link(&url, &session_token, entry))
            .collect(),
    })
}

/// 停止分享单个文件；其他文件链接保持有效。返回更新后的会话，全部停止时返回 None
#[tauri::command]
pub fn stop_share_file(
    file_id: i64,
    app: AppHandle,
) -> Result<Option<ShareInfo>, String> {
    let remaining = {
        let mut guard = lock_state();
        let Some(running) = guard.as_mut() else {
            return Ok(None);
        };
        let mut files = running
            .files
            .lock()
            .map_err(|_| "分享文件锁不可用".to_string())?;
        files.retain(|entry| entry.id != file_id);
        if files.is_empty() {
            None
        } else {
            running.expires_at = session_expiry(&files);
            Some(ShareInfo {
                active: true,
                url: running.url.clone(),
                expires_at: running.expires_at,
                one_time: running.one_time,
                files: files
                    .iter()
                    .map(|entry| file_link(&running.url, &running.session_token, entry))
                    .collect(),
            })
        }
    };

    if remaining.is_none() {
        stop_running_share();
    }
    if let Err(err) = app.emit("share-updated", ()) {
        log::warn!("发送 share-updated 事件失败：{err}");
    }
    log::info!("已停止分享文件 id={file_id}");
    Ok(remaining)
}

#[tauri::command]
pub fn stop_share(app: AppHandle) -> Result<(), String> {
    stop_running_share();
    if let Err(err) = app.emit("share-updated", ()) {
        log::warn!("发送 share-updated 事件失败：{err}");
    }
    log::info!("局域网分享已停止");
    Ok(())
}

#[tauri::command]
pub fn get_share_status() -> Result<Option<ShareInfo>, String> {
    let guard = lock_state();
    let Some(running) = guard.as_ref() else {
        return Ok(None);
    };
    let files = running
        .files
        .lock()
        .map_err(|_| "分享状态锁不可用".to_string())?;
    if !has_live_entries(&files, now_millis()) {
        return Ok(None);
    }

    let links = files
        .iter()
        .map(|entry| file_link(&running.url, &running.session_token, entry))
        .collect();
    let expires_at = session_expiry(&files);

    Ok(Some(ShareInfo {
        active: true,
        url: running.url.clone(),
        expires_at,
        one_time: running.one_time,
        files: links,
    }))
}
