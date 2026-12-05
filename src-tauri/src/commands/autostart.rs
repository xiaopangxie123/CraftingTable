use rusqlite::OptionalExtension;

use crate::state::AppState;

const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const VALUE_NAME: &str = "CraftingTable";

/// 保存开关并同步写入 Windows 当前用户启动项；返回最终状态
#[tauri::command]
pub fn set_auto_start(
    enabled: bool,
    state: tauri::State<'_, AppState>,
) -> Result<bool, String> {
    apply_auto_start(enabled)?;

    let conn = state
        .db
        .lock()
        .map_err(|_| "数据库连接锁不可用".to_string())?;
    conn.execute(
        "INSERT OR REPLACE INTO settings (key, value) VALUES ('auto_start', ?1)",
        [if enabled { "true" } else { "false" }],
    )
    .map_err(|err| format!("保存开机自启设置失败：{err}"))?;

    Ok(enabled)
}

/// 启动时按已保存的设置校正注册表；调试构建跳过，避免覆盖正式安装版的自启路径
pub fn sync_auto_start(state: &AppState) -> Result<(), String> {
    if cfg!(debug_assertions) {
        return Ok(());
    }

    let enabled = {
        let conn = state
            .db
            .lock()
            .map_err(|_| "数据库连接锁不可用".to_string())?;
        conn.query_row(
            "SELECT value FROM settings WHERE key = 'auto_start'",
            [],
            |row| row.get::<_, String>(0),
        )
        .optional()
        .map_err(|err| format!("读取开机自启设置失败：{err}"))?
        .is_some_and(|value| value == "true")
    };

    apply_auto_start(enabled)
}

#[cfg(windows)]
fn apply_auto_start(enabled: bool) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|err| format!("获取程序路径失败：{err}"))?;
    let command = format!("\"{}\"", exe.display());
    write_run_value(enabled, &command)
}

#[cfg(not(windows))]
fn apply_auto_start(_enabled: bool) -> Result<(), String> {
    Ok(())
}

#[cfg(windows)]
fn write_run_value(enabled: bool, command: &str) -> Result<(), String> {
    use windows::core::PCWSTR;
    use windows::Win32::System::Registry::{
        RegCloseKey, RegDeleteValueW, RegOpenKeyExW, RegSetValueExW, HKEY, HKEY_CURRENT_USER,
        KEY_SET_VALUE, REG_SZ,
    };

    let subkey = wide(RUN_KEY);
    let name = wide(VALUE_NAME);
    let mut key = HKEY::default();

    // SAFETY: 所有指针都指向调用期间有效的 UTF-16 缓冲区，key 成功打开后配对关闭。
    unsafe {
        let opened = RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(subkey.as_ptr()),
            None,
            KEY_SET_VALUE,
            &mut key,
        );
        if opened.0 != 0 {
            return Err(format!("打开开机启动注册表项失败（Windows 错误 {}）", opened.0));
        }

        let result = if enabled {
            let data: Vec<u8> = command
                .encode_utf16()
                .chain(std::iter::once(0))
                .flat_map(|unit| unit.to_ne_bytes())
                .collect();
            RegSetValueExW(key, PCWSTR(name.as_ptr()), None, REG_SZ, Some(&data)).0
        } else {
            RegDeleteValueW(key, PCWSTR(name.as_ptr())).0
        };

        let _ = RegCloseKey(key);

        // 2 = ERROR_FILE_NOT_FOUND，关闭时对应值本来就不存在，视为成功
        if result != 0 && !(result == 2 && !enabled) {
            return Err(format!("写入开机启动项失败（Windows 错误 {result}）"));
        }
    }

    Ok(())
}

#[cfg(windows)]
fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(std::iter::once(0)).collect()
}
