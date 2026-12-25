//! 便签图片：把剪贴板图片保存到数据目录的 images 子目录，
//! 返回相对路径供 Markdown 引用；数据目录迁移时随数据库一并复制。

use std::fs;
use std::time::{SystemTime, UNIX_EPOCH};

use arboard::Clipboard;
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use serde::Serialize;
use tauri::State;

use crate::i18n::tr;
use crate::state::AppState;

/// 单张图片大小上限，避免把超大文件写入数据目录
const MAX_IMAGE_BYTES: usize = 20 * 1024 * 1024;

/// 保存结果：relativePath 直接写入 Markdown，fileName 用于展示与排查
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedImage {
    pub relative_path: String,
    pub file_name: String,
}

fn unique_name(extension: &str) -> String {
    let millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis())
        .unwrap_or(0);
    let random: u32 = rand::random();
    format!("img-{millis}-{random:08x}.{extension}")
}

/// 写入 images 目录并返回 Markdown 相对路径
fn save_bytes(state: &State<AppState>, bytes: &[u8], extension: &str) -> Result<SavedImage, String> {
    if bytes.is_empty() {
        return Err(tr("图片内容为空", "The image is empty"));
    }
    if bytes.len() > MAX_IMAGE_BYTES {
        return Err(tr(
            "图片不能超过 20 MB",
            "Images cannot exceed 20 MB",
        ));
    }

    let dir = &state.storage.images;
    fs::create_dir_all(dir).map_err(|err| {
        log::error!("创建图片目录 {} 失败：{err}", dir.display());
        tr("保存图片失败", "Failed to save the image")
    })?;

    let file_name = unique_name(extension);
    let path = dir.join(&file_name);
    fs::write(&path, bytes).map_err(|err| {
        log::error!("保存图片 {} 失败：{err}", path.display());
        tr("保存图片失败", "Failed to save the image")
    })?;

    Ok(SavedImage {
        relative_path: format!("images/{file_name}"),
        file_name,
    })
}

/// 保存剪贴板 / 粘贴事件传来的 data URL（如 data:image/png;base64,...）
#[tauri::command]
pub fn save_image_data(data: String, state: State<AppState>) -> Result<SavedImage, String> {
    let (header, payload) = data
        .split_once(',')
        .ok_or_else(|| tr("图片数据格式无效", "Invalid image data"))?;
    let mime = header
        .strip_prefix("data:")
        .and_then(|rest| rest.split(';').next())
        .unwrap_or_default();
    let extension = match mime {
        "image/png" => "png",
        "image/jpeg" => "jpg",
        "image/webp" => "webp",
        "image/gif" => "gif",
        "image/bmp" => "bmp",
        _ => {
            return Err(tr(
                "仅支持 PNG、JPG、WEBP、GIF、BMP 图片",
                "Only PNG, JPG, WEBP, GIF, and BMP images are supported",
            ))
        }
    };

    let bytes = STANDARD.decode(payload).map_err(|err| {
        log::warn!("解码图片数据失败：{err}");
        tr("图片数据格式无效", "Invalid image data")
    })?;
    save_bytes(&state, &bytes, extension)
}

/// 读取系统剪贴板图片并编码为 PNG 字节；没有图片时返回可读错误
pub(crate) fn clipboard_image_png() -> Result<Vec<u8>, String> {
    let mut clipboard = Clipboard::new().map_err(|err| {
        log::warn!("打开系统剪贴板失败：{err}");
        tr("无法访问系统剪贴板", "Unable to access the system clipboard")
    })?;
    let clip_image = clipboard.get_image().map_err(|err| {
        log::info!("读取剪贴板图片失败：{err}");
        tr("剪贴板中没有图片", "No image in the clipboard")
    })?;
    let buffer = image::RgbaImage::from_raw(
        clip_image.width as u32,
        clip_image.height as u32,
        clip_image.bytes.into_owned(),
    )
    .ok_or_else(|| tr("读取剪贴板图片失败", "Failed to read the clipboard image"))?;
    let mut png = Vec::new();
    image::DynamicImage::ImageRgba8(buffer)
        .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .map_err(|err| {
            log::warn!("编码剪贴板图片失败：{err}");
            tr("读取剪贴板图片失败", "Failed to read the clipboard image")
        })?;
    Ok(png)
}

/// 读取系统剪贴板图片并保存到数据目录，供编辑器右键「粘贴」使用
#[tauri::command]
pub fn save_clipboard_image(state: State<AppState>) -> Result<SavedImage, String> {
    let png = clipboard_image_png()?;
    save_bytes(&state, &png, "png")
}
