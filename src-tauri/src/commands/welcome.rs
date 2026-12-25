use std::sync::atomic::Ordering;

use crate::state::AppState;

/// GitHub 仓库首页，README 所在页面
const README_URL: &str = "https://github.com/xiaopangxie123/CraftingTable";

/// 读取并消费本次启动的「首次启动」标记：仅首次启动后的第一次调用返回 true
#[tauri::command]
pub fn take_first_launch(state: tauri::State<AppState>) -> bool {
    state.first_launch.swap(false, Ordering::SeqCst)
}

/// 在系统浏览器中打开 GitHub 上的 README
#[tauri::command]
pub fn open_readme() -> Result<(), String> {
    tauri_plugin_opener::open_url(README_URL, None::<&str>)
        .map_err(|err| format!("打开 README 失败：{err}"))
}
