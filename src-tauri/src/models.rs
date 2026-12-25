use serde::{Deserialize, Serialize};

/// 便签，序列化为前端使用的 camelCase 字段（createdAt / updatedAt）
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Note {
    pub id: i64,
    pub title: String,
    pub content: String,
    pub tags: Vec<String>,
    pub category: String,
    /// 是否置顶；置顶便签排在列表最前
    pub pinned: bool,
    pub created_at: i64,
    pub updated_at: i64,
}

/// 临时便签：只存在于 Rust 内存，不写 SQLite
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TempNote {
    pub id: i64,
    pub title: String,
    pub content: String,
    pub tags: Vec<String>,
    pub category: String,
    /// 预计停留秒数；None 表示不限
    pub ttl_seconds: Option<i64>,
    /// 到期时间（Unix 毫秒）；None 表示不限
    pub expires_at: Option<i64>,
    /// 是否置顶；置顶便签排在列表最前
    pub pinned: bool,
    pub created_at: i64,
    pub updated_at: i64,
}

/// 临时文件台条目，序列化为前端使用的 camelCase 字段
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TempFile {
    pub id: i64,
    pub name: String,
    pub original_path: String,
    pub stored_path: String,
    pub size: i64,
    pub is_dir: bool,
    /// 文件夹内部的文件数量（递归）；普通文件为 0
    pub child_count: i64,
    pub created_at: i64,
}

/// 剪贴板历史条目，序列化为前端使用的 camelCase 字段
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ClipItem {
    pub id: i64,
    pub content: String,
    pub created_at: i64,
}

/// 应用设置，序列化为前端使用的 camelCase 字段
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    pub global_shortcut: String,
    pub theme: String,
    /// 界面语言：zh-CN / en-US
    pub language: String,
    /// 主题强调色，格式 #RRGGBB
    pub accent_color: String,
    /// 是否随 Windows 登录自动启动
    pub auto_start: bool,
    pub clipboard_limit: i64,
    pub clipboard_auto_paste: bool,
    pub ai_enabled: bool,
    pub ai_endpoint: String,
    pub ai_model: String,
    pub ai_api_key: String,
    /// AI 判断临时便签停留时间（手动开启，会产生额外 Token 消耗）
    pub ai_ttl_enabled: bool,
    /// 云端 OCR 开关
    pub ocr_enabled: bool,
    /// OCR 视觉模型接口地址（OpenAI 兼容）
    pub ocr_endpoint: String,
    pub ocr_model: String,
    pub ocr_api_key: String,
    pub share_port: i64,
    pub share_ttl_minutes: i64,
    pub share_tunnel_enabled: bool,
    pub share_tunnel_url: String,
    /// 分享链接是否仅可下载一次
    pub share_one_time: bool,
    /// 分享是否永久有效（忽略有效期分钟数）
    pub share_permanent: bool,
    /// 收取：允许同局域网设备通过浏览器发送备忘文本
    pub receive_enabled: bool,
    /// 收取服务端口，范围 1024–65535
    pub receive_port: i64,
    /// 收取页面是否开启密码保护，默认关闭
    pub receive_password_enabled: bool,
    /// 收取页面访问密码；仅在开启密码保护时校验
    pub receive_password: String,
    /// 边缘感应宽度（逻辑像素）
    pub edge_sense_width: i64,
    /// 边缘触发延迟（毫秒）
    pub edge_trigger_delay_ms: i64,
    /// 触发区相对屏幕垂直中心的偏移百分比，负数上移，正数下移
    pub edge_zone_offset_percent: i64,
    /// 主窗口与触发区缩放百分比，范围 80–140
    pub ui_scale_percent: i64,
    /// 本地习惯统计开关
    pub habit_stats_enabled: bool,
    /// 习惯提示开关，默认开启
    pub habit_hint_enabled: bool,
    /// 启动时自动检查更新，默认开启
    pub update_check_enabled: bool,
    /// 自定义功能视图：list（列表）/ grid（大图标）
    pub actions_view_mode: String,
    /// 文件夹拖出方式：zip（打包压缩包）/ structure（按原结构拖出）
    pub folder_drag_mode: String,
}

/// 本地习惯摘要，统计近 30 天的功能、时段与导出目录偏好
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HabitSummary {
    pub event_count: i64,
    pub top_feature: Option<String>,
    pub top_hour: Option<i64>,
    pub top_export_dir: Option<String>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            global_shortcut: "Alt+Space".to_string(),
            theme: "system".to_string(),
            language: "zh-CN".to_string(),
            accent_color: "#6c5ce7".to_string(),
            auto_start: false,
            clipboard_limit: 100,
            clipboard_auto_paste: false,
            ai_enabled: false,
            ai_endpoint: String::new(),
            ai_model: String::new(),
            ai_api_key: String::new(),
            ai_ttl_enabled: false,
            ocr_enabled: false,
            ocr_endpoint: String::new(),
            ocr_model: String::new(),
            ocr_api_key: String::new(),
            share_port: 8787,
            share_ttl_minutes: 30,
            share_tunnel_enabled: false,
            share_tunnel_url: String::new(),
            share_one_time: true,
            share_permanent: false,
            receive_enabled: false,
            receive_port: 8788,
            receive_password_enabled: false,
            receive_password: String::new(),
            edge_sense_width: 8,
            edge_trigger_delay_ms: 150,
            edge_zone_offset_percent: 0,
            ui_scale_percent: 100,
            habit_stats_enabled: false,
            habit_hint_enabled: true,
            update_check_enabled: true,
            actions_view_mode: "list".to_string(),
            folder_drag_mode: "zip".to_string(),
        }
    }
}
