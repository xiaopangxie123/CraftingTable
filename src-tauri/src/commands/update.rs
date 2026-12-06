use std::time::Duration;

use rusqlite::OptionalExtension;
use serde::{Deserialize, Serialize};

use crate::state::AppState;

/// GitHub 仓库的 latest release 接口与发布页前缀
const RELEASES_API: &str =
    "https://api.github.com/repos/xiaopangxie123/CraftingTable/releases/latest";
const RELEASES_TAG_PREFIX: &str =
    "https://github.com/xiaopangxie123/CraftingTable/releases/tag/";
const RELEASES_LATEST_PAGE: &str =
    "https://github.com/xiaopangxie123/CraftingTable/releases/latest";
const REQUEST_TIMEOUT: Duration = Duration::from_secs(8);

/// 发现的新版本信息，序列化为前端使用的 camelCase 字段
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateInfo {
    pub version: String,
    pub url: String,
}

#[derive(Debug, Deserialize)]
struct GitHubRelease {
    tag_name: String,
    html_url: String,
}

/// 读取自动检查更新开关；键缺失时按默认开启处理
fn update_check_enabled(state: &AppState) -> Result<bool, String> {
    let conn = state
        .db
        .lock()
        .map_err(|_| "数据库连接锁不可用".to_string())?;
    let value: Option<String> = conn
        .query_row(
            "SELECT value FROM settings WHERE key = 'update_check_enabled'",
            [],
            |row| row.get(0),
        )
        .optional()
        .map_err(|err| format!("读取更新设置失败：{err}"))?;
    Ok(value.as_deref() != Some("false"))
}

/// 将版本号解析为最多三段数字，非数字部分按 0 处理
fn version_parts(value: &str) -> Vec<u64> {
    value
        .trim()
        .trim_start_matches('v')
        .trim_start_matches('V')
        .split(['.', '-', '+'])
        .take(3)
        .map(|part| part.parse::<u64>().unwrap_or(0))
        .collect()
}

/// 只允许仓库自己的发布页地址
fn is_release_page(url: &str) -> bool {
    url.starts_with(RELEASES_TAG_PREFIX) || url == RELEASES_LATEST_PAGE
}

/// 按数字段比较版本，latest 大于 current 时返回 true
fn is_newer(latest: &str, current: &str) -> bool {
    let latest = version_parts(latest);
    let current = version_parts(current);
    for index in 0..3 {
        let left = latest.get(index).copied().unwrap_or(0);
        let right = current.get(index).copied().unwrap_or(0);
        if left != right {
            return left > right;
        }
    }
    false
}

/// 请求 GitHub latest release；检查关闭、已是最新或请求失败时不返回更新
#[tauri::command]
pub async fn check_update(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
) -> Result<Option<UpdateInfo>, String> {
    if !update_check_enabled(&state)? {
        return Ok(None);
    }

    let current = app.package_info().version.to_string();
    let client = reqwest::Client::builder()
        .timeout(REQUEST_TIMEOUT)
        .user_agent(format!("CraftingTable/{current}"))
        .build()
        .map_err(|err| {
            log::warn!("创建更新检查客户端失败：{err}");
            "创建更新检查客户端失败".to_string()
        })?;

    let response = client
        .get(RELEASES_API)
        .header(reqwest::header::ACCEPT, "application/vnd.github+json")
        .send()
        .await
        .map_err(|err| {
            log::warn!("检查更新请求失败：{err}");
            "检查更新失败".to_string()
        })?;

    let status = response.status();
    if !status.is_success() {
        log::warn!("检查更新返回状态码 {status}");
        return Err(format!("检查更新失败（HTTP {status}）"));
    }

    let release: GitHubRelease = response.json().await.map_err(|err| {
        log::warn!("解析更新响应失败：{err}");
        "解析更新响应失败".to_string()
    })?;

    let latest = release
        .tag_name
        .trim()
        .trim_start_matches('v')
        .trim_start_matches('V')
        .to_string();
    if latest.is_empty() || !is_newer(&latest, &current) {
        log::info!("检查更新：当前已是最新版本 {current}");
        return Ok(None);
    }

    // 只接受仓库自己的发布页，避免把任意地址交给系统浏览器
    let url = if is_release_page(&release.html_url) {
        release.html_url
    } else {
        RELEASES_LATEST_PAGE.to_string()
    };

    log::info!("检查更新：发现新版本 {latest}（当前 {current}）");
    Ok(Some(UpdateInfo {
        version: latest,
        url,
    }))
}

/// 在前端点击提示后打开 GitHub 发布页
#[tauri::command]
pub fn open_update_page(url: String) -> Result<(), String> {
    if !is_release_page(&url) {
        return Err("更新地址无效".to_string());
    }
    tauri_plugin_opener::open_url(&url, None::<&str>)
        .map_err(|err| format!("打开更新页面失败：{err}"))
}
