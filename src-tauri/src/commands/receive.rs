//! 局域网收取：同一局域网（或已配置的公网地址）的设备可通过浏览器打开一个简单网页，
//! 把文本发送到本机 CraftingTable，收到后直接加入临时便签。
//! 默认关闭，仅在设置中开启后启动；不提供鉴权，请只在可信网络内使用。

use std::sync::{Mutex as StdMutex, OnceLock};

use axum::extract::{DefaultBodyLimit, State as AxumState};
use axum::http::{header::CONTENT_TYPE, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::Router;
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, State};

use super::share::{
    lan_ip, notify, now_millis, public_base_url, read_bool_setting, read_int_setting,
    read_text_setting,
};
use crate::commands::habit::record_habit_event;
use crate::commands::notes::derive_title;
use crate::models::TempNote;
use crate::state::AppState;

/// 收取服务默认端口；与文件分享（默认 8787）错开
const DEFAULT_RECEIVE_PORT: u16 = 8788;
/// 单条备忘的最大字符数
const MAX_TEXT_CHARS: usize = 20_000;

static RECEIVE: OnceLock<StdMutex<Option<RunningReceive>>> = OnceLock::new();

fn receive_state() -> &'static StdMutex<Option<RunningReceive>> {
    RECEIVE.get_or_init(|| StdMutex::new(None))
}

fn lock_state() -> std::sync::MutexGuard<'static, Option<RunningReceive>> {
    receive_state()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

struct RunningReceive {
    session_id: u64,
    url: String,
    port: u16,
    shutdown: Option<tokio::sync::oneshot::Sender<()>>,
}

/// 读取收取端口设置，非法或缺失时回退默认端口
fn configured_port(conn: &rusqlite::Connection) -> u16 {
    let port = read_int_setting(conn, "receive_port", DEFAULT_RECEIVE_PORT as i64);
    if (1024..=65535).contains(&port) {
        port as u16
    } else {
        DEFAULT_RECEIVE_PORT
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReceiveInfo {
    pub active: bool,
    pub url: String,
    pub port: u16,
}

const RECEIVE_PAGE: &str = r##"<!doctype html>
<html lang="zh-CN">
<head>
<meta charset="utf-8" />
<meta name="viewport" content="width=device-width, initial-scale=1, viewport-fit=cover" />
<title>发送到 CraftingTable</title>
<style>
:root { color-scheme: light dark; }
* { box-sizing: border-box; }
body {
  margin: 0;
  min-height: 100vh;
  display: flex;
  align-items: center;
  justify-content: center;
  padding: 24px 18px;
  background: #f5f5f7;
  color: #1c1c1e;
  font-family: -apple-system, BlinkMacSystemFont, "Segoe UI", "PingFang SC", "Microsoft YaHei", sans-serif;
}
main {
  width: 100%;
  max-width: 420px;
  padding: 22px;
  border-radius: 16px;
  background: #fff;
  box-shadow: 0 10px 30px rgba(0, 0, 0, 0.08);
}
h1 { margin: 0 0 6px; font-size: 18px; font-weight: 600; }
.hint { margin: 0 0 14px; font-size: 13px; line-height: 1.6; color: #6b6b70; }
input[type=password] {
  width: 100%;
  margin-bottom: 10px;
  padding: 12px;
  border: 1px solid #d8d8dc;
  border-radius: 10px;
  background: transparent;
  color: inherit;
  font: inherit;
  font-size: 15px;
}
input[type=password]:focus { outline: 2px solid #6c5ce7; outline-offset: -1px; border-color: transparent; }
textarea {
  width: 100%;
  min-height: 180px;
  padding: 12px;
  border: 1px solid #d8d8dc;
  border-radius: 10px;
  background: transparent;
  color: inherit;
  font: inherit;
  font-size: 15px;
  line-height: 1.6;
  resize: vertical;
}
textarea:focus { outline: 2px solid #6c5ce7; outline-offset: -1px; border-color: transparent; }
button {
  width: 100%;
  margin-top: 14px;
  padding: 12px;
  border: none;
  border-radius: 10px;
  background: #6c5ce7;
  color: #fff;
  font: inherit;
  font-size: 15px;
  font-weight: 600;
  cursor: pointer;
}
button:disabled { opacity: 0.55; cursor: default; }
.status { min-height: 20px; margin: 12px 0 0; font-size: 13px; color: #6b6b70; }
.status.error { color: #d0342c; }
.status.success { color: #1f9d55; font-weight: 600; }
.toast {
  position: fixed;
  top: 18px;
  left: 50%;
  z-index: 10;
  padding: 10px 16px;
  border-radius: 999px;
  background: #1f9d55;
  color: #fff;
  font-size: 14px;
  font-weight: 600;
  box-shadow: 0 6px 20px rgba(0, 0, 0, 0.18);
  opacity: 0;
  pointer-events: none;
  transform: translate(-50%, -12px);
  transition: opacity 0.2s ease, transform 0.2s ease;
}
.toast.show { opacity: 1; transform: translate(-50%, 0); }
@media (prefers-color-scheme: dark) {
  body { background: #161618; color: #ececf1; }
  main { background: #202024; box-shadow: none; }
  input[type=password], textarea { border-color: #3a3a40; }
  .hint, .status { color: #9b9ba3; }
  .status.success { color: #4ade80; }
}
</style>
</head>
<body>
<div id="toast" class="toast" role="status" aria-live="polite"></div>
<main>
  <h1>发送到 CraftingTable</h1>
  <p class="hint">内容会作为一条临时便签出现在电脑上，退出 CraftingTable 后即丢失。</p>
  <!--PASSWORD_FIELD-->
  <textarea id="text" placeholder="写点什么…" autofocus></textarea>
  <button id="send" type="button">发送</button>
  <p id="status" class="status" role="status"></p>
</main>
<script>
var text = document.getElementById('text');
var btn = document.getElementById('send');
var status = document.getElementById('status');
var pwd = document.getElementById('password');
var toast = document.getElementById('toast');
var toastTimer = null;

function setStatus(message, kind) {
  status.textContent = message;
  status.className = kind ? 'status ' + kind : 'status';
}

function showToast(message) {
  toast.textContent = message;
  toast.classList.add('show');
  if (toastTimer) {
    clearTimeout(toastTimer);
  }
  toastTimer = setTimeout(function () {
    toast.classList.remove('show');
    toastTimer = null;
  }, 2200);
}

async function send() {
  var value = text.value.trim();
  if (!value) {
    setStatus('内容不能为空', 'error');
    return;
  }
  if (pwd && !pwd.value) {
    setStatus('请输入访问密码', 'error');
    pwd.focus();
    return;
  }
  btn.disabled = true;
  setStatus('发送中…', '');
  try {
    var res = await fetch('/receive', {
      method: 'POST',
      headers: pwd
        ? { 'Content-Type': 'application/json;charset=UTF-8' }
        : { 'Content-Type': 'text/plain;charset=UTF-8' },
      body: pwd ? JSON.stringify({ text: value, password: pwd.value }) : value
    });
    if (!res.ok) {
      throw new Error((await res.text()) || '发送失败');
    }
    text.value = '';
    setStatus('已发送到电脑，可以继续写下一段', 'success');
    showToast('发送成功');
    text.focus();
  } catch (err) {
    setStatus(err && err.message ? err.message : '发送失败，请确认电脑端已开启收取', 'error');
  } finally {
    btn.disabled = false;
  }
}

btn.addEventListener('click', send);
text.addEventListener('keydown', function (event) {
  if ((event.ctrlKey || event.metaKey) && event.key === 'Enter') {
    send();
  }
});
if (pwd) {
  pwd.addEventListener('keydown', function (event) {
    if (event.key === 'Enter') {
      event.preventDefault();
      send();
    }
  });
}
</script>
</body>
</html>"##;

/// 读取密码保护开关与当前密码
fn receive_auth(app: &AppHandle) -> (bool, String) {
    let state = app.state::<AppState>();
    let Ok(conn) = state.db.lock() else {
        return (false, String::new());
    };
    (
        read_bool_setting(&conn, "receive_password_enabled", false),
        read_text_setting(&conn, "receive_password", ""),
    )
}

async fn page_handler(AxumState(app): AxumState<AppHandle>) -> Response {
    let (password_enabled, _) = receive_auth(&app);
    let password_field = if password_enabled {
        "<input id=\"password\" type=\"password\" placeholder=\"访问密码\" autocomplete=\"current-password\" />"
    } else {
        ""
    };
    let html = RECEIVE_PAGE.replace("<!--PASSWORD_FIELD-->", password_field);
    let mut response = html.into_response();
    response.headers_mut().insert(
        CONTENT_TYPE,
        HeaderValue::from_static("text/html; charset=utf-8"),
    );
    response
}

/// 接收一段文本并写入临时便签
async fn receive_handler(
    AxumState(app): AxumState<AppHandle>,
    headers: HeaderMap,
    body: String,
) -> Response {
    let (password_enabled, password) = receive_auth(&app);
    let text = if password_enabled {
        // 开启密码保护后，页面以 JSON 提交正文与密码
        let is_json = headers
            .get(CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .map(|value| value.to_ascii_lowercase().starts_with("application/json"))
            .unwrap_or(false);
        if !is_json {
            return (StatusCode::UNAUTHORIZED, "需要密码").into_response();
        }
        let Ok(payload) = serde_json::from_str::<serde_json::Value>(&body) else {
            return (StatusCode::BAD_REQUEST, "请求格式无效").into_response();
        };
        let provided = payload
            .get("password")
            .and_then(|value| value.as_str())
            .unwrap_or("");
        if password.is_empty() || provided != password {
            return (StatusCode::UNAUTHORIZED, "密码错误").into_response();
        }
        payload
            .get("text")
            .and_then(|value| value.as_str())
            .unwrap_or("")
            .trim()
            .to_string()
    } else {
        body.trim().to_string()
    };
    if text.is_empty() {
        return (StatusCode::BAD_REQUEST, "内容不能为空").into_response();
    }

    let content: String = text.chars().take(MAX_TEXT_CHARS).collect();
    let state = app.state::<AppState>();
    let id = state
        .next_temp_note_id
        .fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
    let now = now_millis();
    let note = TempNote {
        id,
        title: derive_title(&content),
        content,
        tags: Vec::new(),
        category: String::new(),
        ttl_seconds: None,
        expires_at: None,
        pinned: false,
        created_at: now,
        updated_at: now,
    };

    match state.temp_notes.lock() {
        Ok(mut notes) => notes.push(note.clone()),
        Err(_) => {
            return (StatusCode::INTERNAL_SERVER_ERROR, "临时便签锁不可用").into_response();
        }
    }

    if let Err(err) = app.emit("temp-notes-updated", ()) {
        log::warn!("发送 temp-notes-updated 事件失败：{err}");
    }
    record_habit_event(state.inner(), "notes", "receive", "");
    log::info!("收取到一条备忘：{}", note.title);

    let preview: String = note
        .content
        .lines()
        .next()
        .unwrap_or_default()
        .chars()
        .take(40)
        .collect();
    notify(
        &app,
        &crate::i18n::tr("收到一条备忘", "Memo received"),
        &if preview.is_empty() {
            crate::i18n::tr("已加入临时便签", "Added to temporary notes").to_string()
        } else {
            preview
        },
    );

    StatusCode::OK.into_response()
}

/// 启动收取服务；已启动时直接返回现有地址
pub async fn start_server(app: AppHandle) -> Result<ReceiveInfo, String> {
    if let Some(info) = current_info() {
        return Ok(info);
    }

    let (tunnel_enabled, tunnel_url, port) = {
        let state = app.state::<AppState>();
        let conn = state
            .db
            .lock()
            .map_err(|_| "数据库连接锁不可用".to_string())?;
        (
            read_bool_setting(&conn, "share_tunnel_enabled", false),
            read_text_setting(&conn, "share_tunnel_url", ""),
            configured_port(&conn),
        )
    };

    let router = Router::new()
        .route("/", get(page_handler))
        .route("/receive", post(receive_handler))
        .layer(DefaultBodyLimit::max(64 * 1024))
        .with_state(app.clone());

    let listener = tokio::net::TcpListener::bind(("0.0.0.0", port))
        .await
        .map_err(|err| {
            log::error!("启动收取服务失败（端口 {port}）：{err}");
            format!("启动收取服务失败（端口 {port} 可能被占用）：{err}")
        })?;

    let ip = lan_ip().unwrap_or(std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST));
    let lan_url = format!("http://{}:{port}", ip);
    // 配置了公网地址时优先展示，供用户自行做端口转发或隧道
    let url = if tunnel_enabled {
        match public_base_url(&tunnel_url) {
            Some(base) => base,
            None => {
                log::warn!("已配置公网地址但无效（{tunnel_url}），收取使用局域网地址");
                lan_url
            }
        }
    } else {
        lan_url
    };

    let session_id: u64 = rand::random();
    let (shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel::<()>();
    tauri::async_runtime::spawn(async move {
        let server = axum::serve(listener, router)
            .with_graceful_shutdown(async move {
                let shutdown_rx = shutdown_rx;
                let _ = &mut shutdown_rx.await;
            });
        if let Err(err) = server.await {
            log::error!("收取服务异常退出：{err}");
        }

        let mut guard = lock_state();
        if matches!(guard.as_ref(), Some(running) if running.session_id == session_id) {
            *guard = None;
            log::info!("收取服务已停止");
        }
    });

    {
        let mut guard = lock_state();
        *guard = Some(RunningReceive {
            session_id,
            url: url.clone(),
            port,
            shutdown: Some(shutdown_tx),
        });
    }

    log::info!("收取服务已启动：{url}");
    Ok(ReceiveInfo {
        active: true,
        url,
        port,
    })
}

fn current_info() -> Option<ReceiveInfo> {
    let guard = lock_state();
    guard.as_ref().map(|running| ReceiveInfo {
        active: true,
        url: running.url.clone(),
        port: running.port,
    })
}

/// 开启收取（设置中打开开关时调用）
#[tauri::command]
pub async fn start_receive(app: AppHandle) -> Result<ReceiveInfo, String> {
    start_server(app).await
}

/// 关闭收取服务
#[tauri::command]
pub fn stop_receive() -> Result<(), String> {
    let shutdown = {
        let mut guard = lock_state();
        guard.take().and_then(|mut running| running.shutdown.take())
    };
    if let Some(sender) = shutdown {
        let _ = sender.send(());
    }
    log::info!("收取服务已关闭");
    Ok(())
}

/// 查询收取服务状态
#[tauri::command]
pub fn get_receive_status(state: State<'_, AppState>) -> Result<ReceiveInfo, String> {
    if let Some(info) = current_info() {
        return Ok(info);
    }
    let port = {
        let conn = state
            .db
            .lock()
            .map_err(|_| "数据库连接锁不可用".to_string())?;
        configured_port(&conn)
    };
    Ok(ReceiveInfo {
        active: false,
        url: String::new(),
        port,
    })
}
