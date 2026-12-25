//! 云端 OCR：仅在用户显式点击「识图」时读取本地图片，
//! 访问设置中配置的 OpenAI 兼容视觉端点。OCR 默认关闭，
//! 关闭或未配置时不创建 HTTP 客户端，也不发起任何请求。

use std::path::Path;
use std::time::Duration;

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use rusqlite::{Connection, OptionalExtension};
use tauri::State;

use crate::state::AppState;

/// 单次识别超时；大图上传较慢，比纯文本请求更宽松
const REQUEST_TIMEOUT: Duration = Duration::from_secs(45);
/// 单张图片大小上限，避免把超大文件读入内存
const MAX_IMAGE_BYTES: u64 = 10 * 1024 * 1024;
const SYSTEM_PROMPT: &str =
    "你是 OCR 助手，只输出图片中识别到的文字，不要解释、不要翻译、不要添加 Markdown 代码块。";

struct OcrConfig {
    endpoint: String,
    model: String,
    api_key: String,
}

fn read_setting(conn: &Connection, key: &str) -> Option<String> {
    conn.query_row("SELECT value FROM settings WHERE key = ?1", [key], |row| {
        row.get(0)
    })
    .optional()
    .ok()
    .flatten()
}

/// 读取 OCR 配置；要求已启用且填写了接口地址与模型
fn load_config(state: &State<'_, AppState>) -> Result<OcrConfig, String> {
    let conn = state
        .db
        .lock()
        .map_err(|_| "数据库连接锁不可用".to_string())?;

    let enabled = read_setting(&conn, "ocr_enabled")
        .map(|value| value == "true")
        .unwrap_or(false);
    if !enabled {
        return Err("OCR 未开启，请先在设置中启用".to_string());
    }

    let endpoint = read_setting(&conn, "ocr_endpoint").unwrap_or_default();
    let model = read_setting(&conn, "ocr_model").unwrap_or_default();
    let api_key = read_setting(&conn, "ocr_api_key").unwrap_or_default();

    if endpoint.trim().is_empty() {
        return Err("请先在设置中填写 OCR 接口地址".to_string());
    }
    if model.trim().is_empty() {
        return Err("请先在设置中填写 OCR 模型".to_string());
    }

    Ok(OcrConfig {
        endpoint: endpoint.trim().to_string(),
        model: model.trim().to_string(),
        api_key: api_key.trim().to_string(),
    })
}

/// 兼容 base URL 与完整 chat/completions 地址两种写法
fn chat_url(endpoint: &str) -> String {
    let trimmed = endpoint.trim().trim_end_matches('/');
    if trimmed.ends_with("/chat/completions") {
        trimmed.to_string()
    } else {
        format!("{trimmed}/chat/completions")
    }
}

/// 按扩展名推断图片 MIME；不支持的格式直接拒绝
fn image_mime(path: &Path) -> Result<&'static str, String> {
    let extension = path
        .extension()
        .map(|value| value.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    match extension.as_str() {
        "png" => Ok("image/png"),
        "jpg" | "jpeg" => Ok("image/jpeg"),
        "webp" => Ok("image/webp"),
        "gif" => Ok("image/gif"),
        "bmp" => Ok("image/bmp"),
        _ => Err("仅支持 PNG、JPG、WEBP、GIF、BMP 图片".to_string()),
    }
}

/// 按字符截断，避免中文被截成半个字节
fn truncate_chars(value: &str, max: usize) -> String {
    let mut result = String::new();
    for (index, ch) in value.chars().enumerate() {
        if index >= max {
            result.push('…');
            break;
        }
        result.push(ch);
    }
    result
}

/// 去掉模型可能包裹的 Markdown 代码块
fn strip_code_fence(content: &str) -> String {
    let trimmed = content.trim();
    if let Some(rest) = trimmed.strip_prefix("```") {
        let rest = rest.trim();
        let rest = rest
            .strip_prefix("text")
            .or_else(|| rest.strip_prefix("markdown"))
            .unwrap_or(rest)
            .trim();
        return rest.strip_suffix("```").unwrap_or(rest).trim().to_string();
    }
    trimmed.to_string()
}

/// 识别本地图片中的文字；成功时返回纯文本，失败时返回可读错误
#[tauri::command]
pub async fn ocr_image(path: String, state: State<'_, AppState>) -> Result<String, String> {
    // 配置与图片在进入 await 前读取，避免跨 await 持有数据库锁
    let config = load_config(&state)?;

    let file = Path::new(&path);
    if !file.is_file() {
        return Err("图片文件不存在".to_string());
    }
    let mime = image_mime(file)?;
    let size = std::fs::metadata(file)
        .map_err(|err| {
            log::error!("读取图片信息 {path} 失败：{err}");
            "读取图片信息失败".to_string()
        })?
        .len();
    if size > MAX_IMAGE_BYTES {
        return Err("图片不能超过 10 MB".to_string());
    }
    let bytes = std::fs::read(file).map_err(|err| {
        log::error!("读取图片 {path} 失败：{err}");
        "读取图片失败".to_string()
    })?;

    let data_url = format!("data:{mime};base64,{}", STANDARD.encode(&bytes));
    recognize(config, data_url).await
}

/// 识别系统剪贴板里的图片文字；仅在用户显式触发时调用
#[tauri::command]
pub async fn ocr_clipboard_image(state: State<'_, AppState>) -> Result<String, String> {
    let config = load_config(&state)?;
    let data_url = clipboard_image_data_url()?;
    recognize(config, data_url).await
}

/// 读取剪贴板图片并编码为 PNG data URL；没有图片时返回可读错误
fn clipboard_image_data_url() -> Result<String, String> {
    let png = crate::commands::images::clipboard_image_png()?;
    if png.len() as u64 > MAX_IMAGE_BYTES {
        return Err("图片不能超过 10 MB".to_string());
    }
    Ok(format!("data:image/png;base64,{}", STANDARD.encode(&png)))
}

/// 把 data URL 发送到视觉端点并解析识别结果
async fn recognize(config: OcrConfig, data_url: String) -> Result<String, String> {
    let client = reqwest::Client::builder()
        .timeout(REQUEST_TIMEOUT)
        .build()
        .map_err(|err| {
            log::error!("创建 OCR HTTP 客户端失败：{err}");
            "创建 OCR 客户端失败".to_string()
        })?;

    let url = chat_url(&config.endpoint);
    let request_body = serde_json::json!({
        "model": &config.model,
        "messages": [
            { "role": "system", "content": SYSTEM_PROMPT },
            { "role": "user", "content": [
                { "type": "text", "text": "请识别并输出这张图片中的全部文字，保留原有换行与阅读顺序。" },
                { "type": "image_url", "image_url": { "url": data_url } }
            ]}
        ],
        "temperature": 0,
        "stream": false
    });

    let mut request = client.post(&url).json(&request_body);
    if !config.api_key.is_empty() {
        request = request.bearer_auth(&config.api_key);
    }

    let response = request.send().await.map_err(|err| {
        log::error!("OCR 请求 {url} 失败：{err}");
        if err.is_timeout() {
            "OCR 请求超时，请稍后重试".to_string()
        } else {
            format!("OCR 请求失败：{err}")
        }
    })?;

    let status = response.status();
    let text = response
        .text()
        .await
        .map_err(|err| format!("读取 OCR 响应失败：{err}"))?;

    if !status.is_success() {
        let detail = serde_json::from_str::<serde_json::Value>(&text)
            .ok()
            .and_then(|value| {
                value
                    .pointer("/error/message")
                    .and_then(|message| message.as_str())
                    .map(ToOwned::to_owned)
            })
            .unwrap_or_else(|| truncate_chars(text.trim(), 200));
        let readable = match status.as_u16() {
            401 | 403 => "API Key 无效或无权限",
            404 => "OCR 接口地址无效",
            413 => "图片过大，服务端拒绝接收",
            429 => "请求过于频繁，请稍后重试",
            _ => "OCR 服务返回错误",
        };
        log::error!("OCR 请求失败（HTTP {}）：{detail}", status.as_u16());
        return Err(format!("{readable}（HTTP {}）：{detail}", status.as_u16()));
    }

    let value: serde_json::Value = serde_json::from_str(&text).map_err(|err| {
        log::error!("OCR 响应不是合法 JSON：{err}");
        "OCR 返回内容无法解析".to_string()
    })?;

    let content = value
        .pointer("/choices/0/message/content")
        .and_then(|content| content.as_str())
        .ok_or_else(|| {
            log::error!("OCR 响应缺少 choices[0].message.content");
            "OCR 返回内容为空".to_string()
        })?;

    let recognized = strip_code_fence(content);
    if recognized.is_empty() {
        return Err("未识别到文字".to_string());
    }
    log::info!("OCR 识别完成，输出 {} 个字符", recognized.chars().count());
    Ok(recognized)
}
