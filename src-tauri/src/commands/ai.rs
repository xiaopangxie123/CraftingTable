//! AI 自动归类：仅在用户显式触发时访问 OpenAI 兼容端点。
//! AI 默认关闭，关闭或未配置时不创建 HTTP 客户端，也不发起任何请求。

use std::collections::{HashMap, HashSet};
use std::sync::atomic::Ordering;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, State};

use crate::commands::notes::{
    derive_title, normalize_category, normalize_tags, parse_tags, row_to_note, tags_json,
    NOTE_COLUMNS,
};
use crate::models::{Note, TempNote};
use crate::state::AppState;

/// 单次请求超时；超时后返回可读错误，不重试
const REQUEST_TIMEOUT: Duration = Duration::from_secs(25);
/// 单类便签最多送入模型的数量，控制提示词体积
const MAX_NOTES_PER_KIND: usize = 50;
/// 单条便签正文最多送入的字符数
const MAX_CONTENT_CHARS: usize = 600;
const NOTE_SYSTEM_PROMPT: &str = "你是便签整理助手，只输出 JSON，不要输出解释或 Markdown 代码块。";
const FILE_SYSTEM_PROMPT: &str = "你是文件整理助手，只输出 JSON，不要输出解释或 Markdown 代码块。";
const CONTINUE_SYSTEM_PROMPT: &str =
    "你是中文写作助手，只输出需要追加的新内容，不要解释、不要重复原文、不要使用 Markdown 代码块。";
const POLISH_SYSTEM_PROMPT: &str =
    "你是中文写作助手，只输出润色后的完整正文，保持原意与结构，不要解释、不要使用 Markdown 代码块。";
const TTL_SYSTEM_PROMPT: &str =
    "你是时间解析助手，只输出 JSON，不要输出解释或 Markdown 代码块。";
/// 续写 / 润色的正文长度上限，避免提示词过长
const MAX_REWRITE_CHARS: usize = 6000;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TagSuggestion {
    pub kind: String,
    pub id: i64,
    pub title: String,
    pub tags: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CategorySuggestion {
    pub kind: String,
    pub id: i64,
    pub title: String,
    pub category: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MergeSuggestion {
    pub kind: String,
    pub ids: Vec<i64>,
    pub reason: String,
    pub merged_content: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PromoteSuggestion {
    pub id: i64,
    pub title: String,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NoteSuggestion {
    pub tags: Vec<TagSuggestion>,
    pub categories: Vec<CategorySuggestion>,
    pub merges: Vec<MergeSuggestion>,
    pub promote: Vec<PromoteSuggestion>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileGroup {
    pub label: String,
    pub file_ids: Vec<i64>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileGrouping {
    pub groups: Vec<FileGroup>,
}

#[derive(Debug, Deserialize)]
struct RawSuggestion {
    #[serde(default)]
    tags: Vec<RawTag>,
    #[serde(default)]
    categories: Vec<RawCategory>,
    #[serde(default)]
    merges: Vec<RawMerge>,
    #[serde(default)]
    promote: Vec<RawPromote>,
}

#[derive(Debug, Deserialize)]
struct RawCategory {
    kind: String,
    id: i64,
    #[serde(default)]
    category: String,
}

#[derive(Debug, Deserialize)]
struct RawTag {
    kind: String,
    id: i64,
    #[serde(default)]
    tags: Vec<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawMerge {
    kind: String,
    #[serde(default)]
    ids: Vec<i64>,
    #[serde(default)]
    reason: String,
    #[serde(default)]
    merged_content: String,
}

#[derive(Debug, Deserialize)]
struct RawPromote {
    id: i64,
    #[serde(default)]
    reason: String,
}

#[derive(Debug, Deserialize)]
struct RawGrouping {
    #[serde(default)]
    groups: Vec<RawGroup>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawGroup {
    #[serde(default)]
    label: String,
    #[serde(default)]
    file_ids: Vec<i64>,
}

/// 应用标签建议：kind 为 temp / permanent
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TagApplyItem {
    pub kind: String,
    pub id: i64,
    #[serde(default)]
    pub tags: Vec<String>,
}

/// 应用分类建议：kind 为 temp / permanent
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CategoryApplyItem {
    pub kind: String,
    pub id: i64,
    #[serde(default)]
    pub category: String,
}

struct AiConfig {
    endpoint: String,
    model: String,
    api_key: String,
}

/// 当前 Unix 毫秒时间戳；系统时钟异常时退回 0
fn now_millis() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as i64)
        .unwrap_or_default()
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

/// 校验续写 / 润色的输入正文，返回去空白后的文本
fn prepare_rewrite_source(content: &str, action: &str) -> Result<String, String> {
    let source = content.trim();
    if source.is_empty() {
        return Err(format!("便签内容为空，无法{action}"));
    }
    if source.chars().count() > MAX_REWRITE_CHARS {
        return Err(format!(
            "便签内容过长，{action}最多支持 {MAX_REWRITE_CHARS} 个字符"
        ));
    }
    Ok(source.to_string())
}

/// 统一清理模型回复；空内容视为失败
fn finish_rewrite(reply: String) -> Result<String, String> {
    let text = strip_code_fence(&reply);
    if text.is_empty() {
        return Err("AI 返回内容为空".to_string());
    }
    Ok(text)
}

fn emit_notes_updated(app: &AppHandle) {
    if let Err(err) = app.emit("notes-updated", ()) {
        log::warn!("发送 notes-updated 事件失败：{err}");
    }
}

fn emit_temp_notes_updated(app: &AppHandle) {
    if let Err(err) = app.emit("temp-notes-updated", ()) {
        log::warn!("发送 temp-notes-updated 事件失败：{err}");
    }
}

fn read_setting(conn: &Connection, key: &str) -> Option<String> {
    conn.query_row("SELECT value FROM settings WHERE key = ?1", [key], |row| {
        row.get(0)
    })
    .optional()
    .ok()
    .flatten()
}

/// 读取 AI 配置；测试连接允许在关闭状态下进行，其余命令要求已启用
fn load_ai_config(state: &State<'_, AppState>, require_enabled: bool) -> Result<AiConfig, String> {
    let conn = state
        .db
        .lock()
        .map_err(|_| "数据库连接锁不可用".to_string())?;

    let enabled = read_setting(&conn, "ai_enabled")
        .map(|value| value == "true")
        .unwrap_or(false);
    if require_enabled && !enabled {
        return Err("AI 未开启，请先在设置中启用".to_string());
    }

    let endpoint = read_setting(&conn, "ai_endpoint").unwrap_or_default();
    let model = read_setting(&conn, "ai_model").unwrap_or_default();
    let api_key = read_setting(&conn, "ai_api_key").unwrap_or_default();

    if endpoint.trim().is_empty() {
        return Err("请先在设置中填写 AI 接口地址".to_string());
    }
    if model.trim().is_empty() {
        return Err("请先在设置中填写 AI 模型".to_string());
    }

    Ok(AiConfig {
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

/// 从模型回复中提取 JSON，容忍代码块包裹与前后说明文字
fn extract_json(content: &str) -> Result<serde_json::Value, String> {
    let trimmed = content.trim();
    let body = if let Some(rest) = trimmed.strip_prefix("```") {
        let rest = rest.trim();
        let rest = rest.strip_prefix("json").unwrap_or(rest).trim();
        rest.strip_suffix("```").unwrap_or(rest).trim()
    } else {
        trimmed
    };

    let candidate = match (body.find('{'), body.rfind('}')) {
        (Some(start), Some(end)) if end > start => &body[start..=end],
        _ => body,
    };

    serde_json::from_str(candidate).map_err(|err| {
        log::error!(
            "AI 返回内容不是有效 JSON：{err}；原始内容：{}",
            truncate_chars(content, 300)
        );
        "AI 返回内容不是有效 JSON".to_string()
    })
}

/// 统一处理超时、状态码与响应结构错误
async fn chat_completion(
    config: &AiConfig,
    system_prompt: &str,
    user_prompt: &str,
) -> Result<String, String> {
    let client = reqwest::Client::builder()
        .timeout(REQUEST_TIMEOUT)
        .build()
        .map_err(|err| {
            log::error!("创建 AI HTTP 客户端失败：{err}");
            "创建 AI 客户端失败".to_string()
        })?;

    let url = chat_url(&config.endpoint);
    let request_body = serde_json::json!({
        "model": &config.model,
        "messages": [
            { "role": "system", "content": system_prompt },
            { "role": "user", "content": user_prompt }
        ],
        "temperature": 0.2,
        "stream": false
    });

    let mut request = client.post(&url).json(&request_body);
    if !config.api_key.is_empty() {
        request = request.bearer_auth(&config.api_key);
    }

    let response = request.send().await.map_err(|err| {
        log::error!("AI 请求 {url} 失败：{err}");
        if err.is_timeout() {
            "AI 请求超时，请稍后重试".to_string()
        } else {
            format!("AI 请求失败：{err}")
        }
    })?;

    let status = response.status();
    let text = response
        .text()
        .await
        .map_err(|err| format!("读取 AI 响应失败：{err}"))?;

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
            404 => "AI 接口地址无效",
            429 => "请求过于频繁，请稍后重试",
            _ => "AI 服务返回错误",
        };
        log::error!("AI 请求失败（HTTP {}）：{detail}", status.as_u16());
        return Err(format!("{readable}（HTTP {}）：{detail}", status.as_u16()));
    }

    let value: serde_json::Value = serde_json::from_str(&text).map_err(|err| {
        log::error!("AI 响应不是合法 JSON：{err}");
        "AI 返回内容无法解析".to_string()
    })?;

    value
        .pointer("/choices/0/message/content")
        .and_then(|content| content.as_str())
        .map(ToOwned::to_owned)
        .ok_or_else(|| {
            log::error!("AI 响应缺少 choices[0].message.content");
            "AI 返回内容为空".to_string()
        })
}

fn load_notes(state: &State<'_, AppState>) -> Result<(Vec<TempNote>, Vec<Note>), String> {
    let temps = {
        let mut notes = state
            .temp_notes
            .lock()
            .map_err(|_| "临时便签锁不可用".to_string())?
            .clone();
        notes.sort_by(|a, b| b.updated_at.cmp(&a.updated_at).then_with(|| b.id.cmp(&a.id)));
        notes.into_iter().take(MAX_NOTES_PER_KIND).collect::<Vec<_>>()
    };

    let permanents = {
        let conn = state
            .db
            .lock()
            .map_err(|_| "数据库连接锁不可用".to_string())?;
        let mut stmt = conn
            .prepare(&format!(
                "SELECT {NOTE_COLUMNS} FROM notes ORDER BY updated_at DESC, id DESC LIMIT {MAX_NOTES_PER_KIND}"
            ))
            .map_err(|err| format!("读取便签失败：{err}"))?;
        let rows = stmt
            .query_map([], row_to_note)
            .map_err(|err| format!("读取便签失败：{err}"))?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|err| format!("读取便签失败：{err}"))?;
        rows
    };

    Ok((temps, permanents))
}

fn notes_payload(temps: &[TempNote], permanents: &[Note]) -> serde_json::Value {
    let temp_items: Vec<_> = temps
        .iter()
        .map(|note| {
            serde_json::json!({
                "kind": "temp",
                "id": note.id,
                "title": note.title,
                "content": truncate_chars(&note.content, MAX_CONTENT_CHARS),
                "tags": note.tags,
                "category": note.category
            })
        })
        .collect();
    let permanent_items: Vec<_> = permanents
        .iter()
        .map(|note| {
            serde_json::json!({
                "kind": "permanent",
                "id": note.id,
                "title": note.title,
                "content": truncate_chars(&note.content, MAX_CONTENT_CHARS),
                "tags": note.tags,
                "category": note.category
            })
        })
        .collect();

    serde_json::json!({ "temp": temp_items, "permanent": permanent_items })
}

/// 过滤模型给出的非法 id / 类型，并限制建议数量
fn validate_suggestions(
    raw: RawSuggestion,
    temps: &[TempNote],
    permanents: &[Note],
) -> NoteSuggestion {
    let temp_ids: HashSet<i64> = temps.iter().map(|note| note.id).collect();
    let permanent_ids: HashSet<i64> = permanents.iter().map(|note| note.id).collect();

    let title_of = |kind: &str, id: i64| -> String {
        let found = if kind == "temp" {
            temps.iter().find(|note| note.id == id).map(|note| note.title.clone())
        } else {
            permanents
                .iter()
                .find(|note| note.id == id)
                .map(|note| note.title.clone())
        };
        found.unwrap_or_else(|| "未命名便签".to_string())
    };

    let mut tags = Vec::new();
    let mut seen_tags = HashSet::new();
    for item in raw.tags {
        let valid = match item.kind.as_str() {
            "temp" => temp_ids.contains(&item.id),
            "permanent" => permanent_ids.contains(&item.id),
            _ => false,
        };
        if !valid || !seen_tags.insert((item.kind.clone(), item.id)) {
            continue;
        }
        let tags_value = normalize_tags(item.tags)
            .into_iter()
            .take(5)
            .collect::<Vec<_>>();
        if tags_value.is_empty() {
            continue;
        }
        tags.push(TagSuggestion {
            title: title_of(&item.kind, item.id),
            kind: item.kind,
            id: item.id,
            tags: tags_value,
        });
    }

    let mut categories = Vec::new();
    let mut seen_categories = HashSet::new();
    for item in raw.categories {
        let valid = match item.kind.as_str() {
            "temp" => temp_ids.contains(&item.id),
            "permanent" => permanent_ids.contains(&item.id),
            _ => false,
        };
        if !valid || !seen_categories.insert((item.kind.clone(), item.id)) {
            continue;
        }
        let category = normalize_category(&item.category);
        if category.is_empty() {
            continue;
        }
        categories.push(CategorySuggestion {
            title: title_of(&item.kind, item.id),
            kind: item.kind,
            id: item.id,
            category,
        });
    }

    let mut merges = Vec::new();
    for item in raw.merges {
        if item.kind != "temp" && item.kind != "permanent" {
            continue;
        }
        let mut ids = Vec::new();
        for id in item.ids {
            if !ids.contains(&id) {
                ids.push(id);
            }
        }
        if ids.len() < 2 {
            continue;
        }
        let target_ids = if item.kind == "temp" {
            &temp_ids
        } else {
            &permanent_ids
        };
        if !ids.iter().all(|id| target_ids.contains(id)) {
            continue;
        }
        let content = item.merged_content.trim().to_string();
        if content.is_empty() {
            continue;
        }
        let reason = if item.reason.trim().is_empty() {
            "内容相似，可合并".to_string()
        } else {
            truncate_chars(item.reason.trim(), 120)
        };
        merges.push(MergeSuggestion {
            kind: item.kind,
            ids,
            reason,
            merged_content: content,
        });
        if merges.len() >= 5 {
            break;
        }
    }

    let mut promote = Vec::new();
    let mut seen_promote = HashSet::new();
    for item in raw.promote {
        if !temp_ids.contains(&item.id) || !seen_promote.insert(item.id) {
            continue;
        }
        let reason = if item.reason.trim().is_empty() {
            "适合长期保留".to_string()
        } else {
            truncate_chars(item.reason.trim(), 120)
        };
        promote.push(PromoteSuggestion {
            title: title_of("temp", item.id),
            id: item.id,
            reason,
        });
        if promote.len() >= 5 {
            break;
        }
    }

    NoteSuggestion {
        tags,
        categories,
        merges,
        promote,
    }
}

/// 测试连接：仅要求 endpoint/model 已配置，不要求 AI 已开启
#[tauri::command]
pub async fn ai_test_connection(state: State<'_, AppState>) -> Result<String, String> {
    let config = load_ai_config(&state, false)?;
    let reply = chat_completion(&config, "你是连接测试助手。", "请只回复：连接正常").await?;
    let reply = reply.trim();
    Ok(if reply.is_empty() {
        "连接成功".to_string()
    } else {
        truncate_chars(reply, 80)
    })
}

/// 收集现有分类与标签，按出现次数降序，供 AI 优先复用
fn existing_taxonomy(temps: &[TempNote], permanents: &[Note]) -> (Vec<String>, Vec<String>) {
    fn top(values: HashMap<String, usize>, limit: usize) -> Vec<String> {
        let mut items: Vec<(String, usize)> = values.into_iter().collect();
        items.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        items
            .into_iter()
            .take(limit)
            .map(|(value, _)| value)
            .collect()
    }

    let mut categories: HashMap<String, usize> = HashMap::new();
    let mut tags: HashMap<String, usize> = HashMap::new();
    let entries = temps
        .iter()
        .map(|note| (note.category.as_str(), note.tags.as_slice()))
        .chain(
            permanents
                .iter()
                .map(|note| (note.category.as_str(), note.tags.as_slice())),
        );
    for (category, note_tags) in entries {
        let category = category.trim();
        if !category.is_empty() {
            *categories.entry(category.to_string()).or_insert(0) += 1;
        }
        for tag in note_tags {
            let tag = tag.trim();
            if !tag.is_empty() {
                *tags.entry(tag.to_string()).or_insert(0) += 1;
            }
        }
    }

    (top(categories, 30), top(tags, 60))
}

#[tauri::command]
pub async fn ai_suggest_notes(state: State<'_, AppState>) -> Result<NoteSuggestion, String> {
    let config = load_ai_config(&state, true)?;
    let (temps, permanents) = load_notes(&state)?;
    if temps.is_empty() && permanents.is_empty() {
        return Ok(NoteSuggestion {
            tags: Vec::new(),
            categories: Vec::new(),
            merges: Vec::new(),
            promote: Vec::new(),
        });
    }

    let (existing_categories, existing_tags) = existing_taxonomy(&temps, &permanents);
    let category_hint = if existing_categories.is_empty() {
        "暂无".to_string()
    } else {
        serde_json::to_string(&existing_categories).unwrap_or_default()
    };
    let tag_hint = if existing_tags.is_empty() {
        "暂无".to_string()
    } else {
        serde_json::to_string(&existing_tags).unwrap_or_default()
    };

    let payload = notes_payload(&temps, &permanents);
    let prompt = format!(
        "请分析下列便签并返回 JSON：\n{payload}\n\n\
         现有分类（按用户使用频率排序，必须优先复用）：{category_hint}\n\
         现有标签（按用户使用频率排序，必须优先复用）：{tag_hint}\n\
         输出格式：\n\
         {{\"tags\":[{{\"kind\":\"temp\",\"id\":-1,\"tags\":[\"标签\"]}}],\
         \"categories\":[{{\"kind\":\"temp\",\"id\":-1,\"category\":\"工作\"}}],\
         \"merges\":[{{\"kind\":\"temp\",\"ids\":[-1,-2],\"reason\":\"原因\",\"mergedContent\":\"合并后的完整内容\"}}],\
         \"promote\":[{{\"id\":-1,\"reason\":\"原因\"}}]}}\n\
         要求：tags 为每条便签给出 1-3 个简短中文标签；必须优先复用「现有标签」中语义一致的项，只有确实没有合适标签时才创建新标签，不要重复；\
         categories 为每条便签给出 1 个简短分类（2-6 个汉字）；必须优先从「现有分类」中选择最贴合的一项，只有确实没有合适分类时才创建新分类，不要留空；\
         分类与标签都要贴合用户既有使用习惯，避免产生同义或碎片化的新分类、新标签；\
         merges 仅在同类型且内容高度相似时给出，每条至少 2 条，mergedContent 保留全部关键信息；\
         promote 只针对临时便签，最多 5 条；除确实无法判断外不要返回空数组。"
    );

    let reply = chat_completion(&config, NOTE_SYSTEM_PROMPT, &prompt).await?;
    let value = extract_json(&reply)?;
    let raw: RawSuggestion = serde_json::from_value(value).map_err(|err| {
        log::error!("AI 便签建议结构不符：{err}");
        "AI 返回的建议结构无法识别".to_string()
    })?;

    Ok(validate_suggestions(raw, &temps, &permanents))
}

/// 仅返回分组建议，不移动、不删除任何文件
#[tauri::command]
pub async fn ai_group_files(state: State<'_, AppState>) -> Result<FileGrouping, String> {
    let config = load_ai_config(&state, true)?;

    let files = {
        let conn = state
            .db
            .lock()
            .map_err(|_| "数据库连接锁不可用".to_string())?;
        let mut stmt = conn
            .prepare("SELECT id, name, is_dir FROM files ORDER BY created_at DESC, id DESC")
            .map_err(|err| format!("读取文件列表失败：{err}"))?;
        let rows = stmt
            .query_map([], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, bool>(2)?,
                ))
            })
            .map_err(|err| format!("读取文件列表失败：{err}"))?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|err| format!("读取文件列表失败：{err}"))?;
        rows
    };

    if files.is_empty() {
        return Ok(FileGrouping { groups: Vec::new() });
    }

    let payload: Vec<_> = files
        .iter()
        .map(|(id, name, is_dir)| serde_json::json!({ "id": id, "name": name, "isDir": is_dir }))
        .collect();
    let prompt = format!(
        "请把下列临时文件按用途或类型分组，返回 JSON：\
         {{\"groups\":[{{\"label\":\"分组名\",\"fileIds\":[1,2]}}]}}。\
         要求：每个文件最多出现一次，分组 2-6 个，label 为简短中文；不确定时归入「其他」。\
         文件：{}",
        serde_json::to_string(&payload).unwrap_or_default()
    );

    let reply = chat_completion(&config, FILE_SYSTEM_PROMPT, &prompt).await?;
    let value = extract_json(&reply)?;
    let raw: RawGrouping = serde_json::from_value(value).map_err(|err| {
        log::error!("AI 文件分组结构不符：{err}");
        "AI 返回的分组结构无法识别".to_string()
    })?;

    let known: HashSet<i64> = files.iter().map(|(id, _, _)| *id).collect();
    let mut used = HashSet::new();
    let mut groups = Vec::new();
    for group in raw.groups {
        let label = if group.label.trim().is_empty() {
            "其他".to_string()
        } else {
            truncate_chars(group.label.trim(), 20)
        };
        let mut ids = Vec::new();
        for id in group.file_ids {
            if known.contains(&id) && used.insert(id) {
                ids.push(id);
            }
        }
        if !ids.is_empty() {
            groups.push(FileGroup { label, file_ids: ids });
        }
        if groups.len() >= 8 {
            break;
        }
    }

    // 模型漏掉的文件归入「其他」，保证展示时不丢条目
    let remaining: Vec<i64> = files
        .iter()
        .map(|(id, _, _)| *id)
        .filter(|id| !used.contains(id))
        .collect();
    if !remaining.is_empty() {
        if let Some(other) = groups.iter_mut().find(|group| group.label == "其他") {
            other.file_ids.extend(remaining);
        } else {
            groups.push(FileGroup {
                label: "其他".to_string(),
                file_ids: remaining,
            });
        }
    }

    Ok(FileGrouping { groups })
}

/// 应用标签建议：临时便签写内存，永久便签写 DB；未知类型跳过并记录日志
#[tauri::command]
pub fn ai_apply_tags(
    items: Vec<TagApplyItem>,
    app: AppHandle,
    state: State<AppState>,
) -> Result<usize, String> {
    if items.is_empty() {
        return Ok(0);
    }

    let now = now_millis();
    let mut applied = 0usize;

    let temp_items: Vec<&TagApplyItem> = items.iter().filter(|item| item.kind == "temp").collect();
    if !temp_items.is_empty() {
        let mut temps = state
            .temp_notes
            .lock()
            .map_err(|_| "临时便签锁不可用".to_string())?;
        for item in temp_items {
            match temps.iter_mut().find(|note| note.id == item.id) {
                Some(note) => {
                    note.tags = normalize_tags(item.tags.clone());
                    note.updated_at = now;
                    applied += 1;
                }
                None => log::warn!("AI 标签建议跳过不存在的临时便签 {}", item.id),
            }
        }
    }

    let permanent_items: Vec<&TagApplyItem> = items
        .iter()
        .filter(|item| item.kind == "permanent")
        .collect();
    if !permanent_items.is_empty() {
        let mut conn = state
            .db
            .lock()
            .map_err(|_| "数据库连接锁不可用".to_string())?;
        let tx = conn
            .transaction()
            .map_err(|err| format!("开启标签更新事务失败：{err}"))?;
        for item in permanent_items {
            let affected = tx
                .execute(
                    "UPDATE notes SET tags = ?1, updated_at = ?2 WHERE id = ?3",
                    params![tags_json(&normalize_tags(item.tags.clone())), now, item.id],
                )
                .map_err(|err| format!("更新便签标签失败：{err}"))?;
            if affected == 0 {
                return Err(format!("永久便签不存在（id: {}）", item.id));
            }
            applied += 1;
        }
        tx.commit()
            .map_err(|err| format!("提交标签更新事务失败：{err}"))?;
    }

    for item in items
        .iter()
        .filter(|item| item.kind != "temp" && item.kind != "permanent")
    {
        log::warn!("AI 标签建议跳过未知类型：{}", item.kind);
    }

    emit_notes_updated(&app);
    emit_temp_notes_updated(&app);
    log::info!("AI 标签建议已应用 {applied} 条");
    Ok(applied)
}

/// 应用分类建议：临时便签写内存，永久便签写 DB
#[tauri::command]
pub fn ai_apply_categories(
    items: Vec<CategoryApplyItem>,
    app: AppHandle,
    state: State<AppState>,
) -> Result<usize, String> {
    if items.is_empty() {
        return Ok(0);
    }

    let now = now_millis();
    let mut applied = 0usize;

    let temp_items: Vec<&CategoryApplyItem> =
        items.iter().filter(|item| item.kind == "temp").collect();
    if !temp_items.is_empty() {
        let mut temps = state
            .temp_notes
            .lock()
            .map_err(|_| "临时便签锁不可用".to_string())?;
        for item in temp_items {
            match temps.iter_mut().find(|note| note.id == item.id) {
                Some(note) => {
                    note.category = normalize_category(&item.category);
                    note.updated_at = now;
                    applied += 1;
                }
                None => log::warn!("AI 分类建议跳过不存在的临时便签 {}", item.id),
            }
        }
    }

    let permanent_items: Vec<&CategoryApplyItem> = items
        .iter()
        .filter(|item| item.kind == "permanent")
        .collect();
    if !permanent_items.is_empty() {
        let mut conn = state
            .db
            .lock()
            .map_err(|_| "数据库连接锁不可用".to_string())?;
        let tx = conn
            .transaction()
            .map_err(|err| format!("开启分类更新事务失败：{err}"))?;
        for item in permanent_items {
            let affected = tx
                .execute(
                    "UPDATE notes SET category = ?1, updated_at = ?2 WHERE id = ?3",
                    params![normalize_category(&item.category), now, item.id],
                )
                .map_err(|err| format!("更新便签分类失败：{err}"))?;
            if affected == 0 {
                return Err(format!("永久便签不存在（id: {}）", item.id));
            }
            applied += 1;
        }
        tx.commit()
            .map_err(|err| format!("提交分类更新事务失败：{err}"))?;
    }

    emit_notes_updated(&app);
    emit_temp_notes_updated(&app);
    log::info!("AI 分类建议已应用 {applied} 条");
    Ok(applied)
}

/// 应用合并建议：新建一条合并后的便签并删除原便签，返回新便签 id
#[tauri::command]
pub fn ai_apply_merge(
    kind: String,
    ids: Vec<i64>,
    merged_content: String,
    app: AppHandle,
    state: State<AppState>,
) -> Result<i64, String> {
    let mut unique = Vec::new();
    for id in ids {
        if !unique.contains(&id) {
            unique.push(id);
        }
    }
    if unique.len() < 2 {
        return Err("合并至少需要两条便签".to_string());
    }

    let content = merged_content.trim().to_string();
    if content.is_empty() {
        return Err("合并内容为空，无法应用".to_string());
    }
    let title = derive_title(&content);
    let now = now_millis();

    match kind.as_str() {
        "temp" => {
            let mut temps = state
                .temp_notes
                .lock()
                .map_err(|_| "临时便签锁不可用".to_string())?;
            let mut tags: Vec<String> = Vec::new();
            let mut category = String::new();
            for id in &unique {
                let note = temps
                    .iter()
                    .find(|note| note.id == *id)
                    .ok_or_else(|| format!("临时便签不存在（id: {id}）"))?;
                for tag in &note.tags {
                    if !tags.contains(tag) {
                        tags.push(tag.clone());
                    }
                }
                if category.is_empty() && !note.category.is_empty() {
                    category = note.category.clone();
                }
            }

            let new_id = state.next_temp_note_id.fetch_sub(1, Ordering::SeqCst);
            temps.retain(|note| !unique.contains(&note.id));
            temps.push(TempNote {
                id: new_id,
                title,
                content,
                tags,
                category,
                ttl_seconds: None,
                expires_at: None,
                pinned: false,
                created_at: now,
                updated_at: now,
            });
            drop(temps);

            emit_temp_notes_updated(&app);
            log::info!("AI 合并 {} 条临时便签为 {new_id}", unique.len());
            Ok(new_id)
        }
        "permanent" => {
            let mut conn = state
                .db
                .lock()
                .map_err(|_| "数据库连接锁不可用".to_string())?;
            let tx = conn
                .transaction()
                .map_err(|err| format!("开启合并事务失败：{err}"))?;

            let mut tags: Vec<String> = Vec::new();
            let mut category = String::new();
            for id in &unique {
                let (raw, note_category): (String, String) = tx
                    .query_row(
                        "SELECT tags, category FROM notes WHERE id = ?1",
                        [*id],
                        |row| Ok((row.get(0)?, row.get(1)?)),
                    )
                    .optional()
                    .map_err(|err| format!("读取便签标签失败：{err}"))?
                    .ok_or_else(|| format!("永久便签不存在（id: {id}）"))?;
                for tag in parse_tags(&raw) {
                    if !tags.contains(&tag) {
                        tags.push(tag);
                    }
                }
                if category.is_empty() && !note_category.is_empty() {
                    category = note_category;
                }
            }

            tx.execute(
                "INSERT INTO notes (title, content, tags, category, created_at, updated_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![title, content, tags_json(&tags), category, now, now],
            )
            .map_err(|err| format!("写入合并便签失败：{err}"))?;
            let new_id = tx.last_insert_rowid();

            for id in &unique {
                tx.execute("DELETE FROM notes WHERE id = ?1", [*id])
                    .map_err(|err| format!("删除原便签失败：{err}"))?;
            }
            tx.commit()
                .map_err(|err| format!("提交合并事务失败：{err}"))?;

            emit_notes_updated(&app);
            log::info!("AI 合并 {} 条永久便签为 {new_id}", unique.len());
            Ok(new_id)
        }
        _ => Err(format!("未知便签类型：{kind}")),
    }
}

/// 一键续写：基于现有正文继续补充描述，只返回需要追加的新内容
#[tauri::command]
pub async fn ai_continue_note(
    content: String,
    state: State<'_, AppState>,
) -> Result<String, String> {
    let source = prepare_rewrite_source(&content, "续写")?;
    let config = load_ai_config(&state, true)?;
    let prompt = format!(
        "请基于下面的便签内容继续补充描述，保持原有语气、要点与 Markdown 结构，\
         只输出需要追加的新内容，不要重复原文：\n\n{source}"
    );
    let reply = chat_completion(&config, CONTINUE_SYSTEM_PROMPT, &prompt).await?;
    finish_rewrite(reply)
}

/// AI 优化描述：润色现有正文，使其更通顺、易理解
#[tauri::command]
pub async fn ai_polish_note(content: String, state: State<'_, AppState>) -> Result<String, String> {
    let source = prepare_rewrite_source(&content, "优化")?;
    let config = load_ai_config(&state, true)?;
    let prompt = format!(
        "请优化下面的便签内容，让语句更通顺、更易理解；保持原意、信息量与 Markdown 结构，\
         只输出优化后的完整正文：\n\n{source}"
    );
    let reply = chat_completion(&config, POLISH_SYSTEM_PROMPT, &prompt).await?;
    finish_rewrite(reply)
}

/// AI 解析临时便签正文中的时间信息，换算为建议的停留小时数；没写时间时返回 None
#[tauri::command]
pub async fn ai_suggest_ttl(
    content: String,
    now: String,
    state: State<'_, AppState>,
) -> Result<Option<i64>, String> {
    let source = content.trim();
    if source.chars().count() < 4 {
        return Ok(None);
    }

    let config = load_ai_config(&state, true)?;
    {
        let conn = state
            .db
            .lock()
            .map_err(|_| "数据库连接锁不可用".to_string())?;
        let enabled = read_setting(&conn, "ai_ttl_enabled")
            .map(|value| value == "true")
            .unwrap_or(false);
        if !enabled {
            return Err("AI 停留时间推荐未开启".to_string());
        }
    }

    let now = truncate_chars(now.trim(), 40);
    let source = truncate_chars(source, 2000);
    let prompt = format!(
        "当前时间是 {now}。请从下面的临时便签里找出用户写出的时间信息（如「1小时后」「今晚 8 点」\
         「明天上午」「下周一」「三天内」），换算成从现在起还有多少小时，用作这条便签的到期时间。规则：\
         1. 只依据正文中明确出现的时间，不要估算任务本身需要多久；\
         2. 相对时间按上面给出的当前时间计算；\
         3. 「改天」「有空再说」「长期保留」这类没有具体时间的说法视为没有时间信息；\
         4. 正文里出现多个互不相同的时间（如同时提到「1 点」和「3 点」、「明天」和「下周」），\
         无法确定该用哪个时不要给建议，返回 null；同一个时间点的不同表述（如「明天下午 2 点」）仍算一个时间；\
         5. 结果四舍五入到整小时，最少 1 小时、最多 720 小时，超出范围视为没有时间信息。\
         只输出 JSON：{{\"hours\": 1}} 或 {{\"hours\": null}}。\n\n{source}"
    );
    let reply = chat_completion(&config, TTL_SYSTEM_PROMPT, &prompt).await?;
    let value = extract_json(&reply)?;
    let hours = match value.get("hours") {
        None | Some(serde_json::Value::Null) => None,
        Some(value) => value
            .as_i64()
            .or_else(|| value.as_f64().map(|number| number.round() as i64))
            .or_else(|| value.as_str().and_then(|text| text.trim().parse::<i64>().ok())),
    };

    Ok(hours.map(|value| value.clamp(1, 720)))
}
