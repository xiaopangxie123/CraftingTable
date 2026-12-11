//! Windows 文件拖放：在主窗口及其 WebView2 子窗口上注册 OLE 投放目标。
//!
//! 主窗口创建时是隐藏的，WebView2 的部分子窗口可能在 wry 注册投放目标之后才出现，
//! 导致文件拖到窗口里时没有目标接收（表现为禁止光标、前端收不到事件）。这里在窗口
//! 显示后重新枚举子窗口并覆盖注册，确保拖放事件稳定送达。

use std::cell::Cell;
use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::path::PathBuf;

use tauri::{AppHandle, Manager};
use windows::core::{implement, BOOL, Ref};
use windows::Win32::Foundation::{HWND, LPARAM, POINTL};
use windows::Win32::System::Com::{IDataObject, DVASPECT_CONTENT, FORMATETC, TYMED_HGLOBAL};
use windows::Win32::System::Ole::{
    IDropTarget, IDropTarget_Impl, RegisterDragDrop, RevokeDragDrop, CF_HDROP, DROPEFFECT,
    DROPEFFECT_COPY, DROPEFFECT_NONE,
};
use windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS;
use windows::Win32::UI::Shell::{DragFinish, DragQueryFileW, HDROP};
use windows::Win32::UI::WindowsAndMessaging::EnumChildWindows;

use super::window::{handle_drag_drop, handle_drag_enter, handle_drag_leave, MAIN_LABEL};

/// 在主线程重新安装投放目标；可在任意线程调用。
pub fn install(app: AppHandle) {
    let handle = app.clone();
    if let Err(err) = app.run_on_main_thread(move || install_now(&handle)) {
        log::warn!("调度文件拖放目标注册失败：{err}");
    }
}

fn install_now(app: &AppHandle) {
    let Some(window) = app.get_webview_window(MAIN_LABEL) else {
        return;
    };
    let Ok(root) = window.hwnd() else {
        log::warn!("获取主窗口句柄失败，无法注册拖放目标");
        return;
    };

    let mut handles = vec![root];
    // SAFETY: EnumChildWindows 同步枚举，回调只向当前栈上的 Vec 追加窗口句柄。
    unsafe {
        let _ = EnumChildWindows(
            Some(root),
            Some(enum_child),
            LPARAM(&mut handles as *mut _ as isize),
        );
    }

    for hwnd in handles {
        let target: IDropTarget = FileDropTarget {
            app: app.clone(),
            entered: Cell::new(false),
        }
        .into();
        // SAFETY: 句柄来自主窗口及后代；Revoke/Register 只改变该窗口的 OLE 投放注册。
        unsafe {
            let _ = RevokeDragDrop(hwnd);
            match RegisterDragDrop(hwnd, &target) {
                Ok(()) => {
                    log::info!("已注册文件拖放目标：{hwnd:?}");
                    // OLE 已持有引用；泄漏本地引用，保证目标与进程同生命周期。
                    std::mem::forget(target);
                }
                Err(err) => log::warn!("注册文件拖放目标失败：{hwnd:?}，{err}"),
            }
        }
    }
}

unsafe extern "system" fn enum_child(hwnd: HWND, lparam: LPARAM) -> BOOL {
    // SAFETY: lparam 指向 install_now 栈上的 Vec，枚举期间保持有效。
    let handles = unsafe { &mut *(lparam.0 as *mut Vec<HWND>) };
    handles.push(hwnd);
    BOOL(1)
}

#[implement(IDropTarget)]
struct FileDropTarget {
    app: AppHandle,
    entered: Cell<bool>,
}

impl IDropTarget_Impl for FileDropTarget_Impl {
    fn DragEnter(
        &self,
        data: Ref<'_, IDataObject>,
        _keys: MODIFIERKEYS_FLAGS,
        _point: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> windows::core::Result<()> {
        let mut paths = Vec::new();
        let source = unsafe { collect_paths(data, &mut paths) };
        if source.is_none() {
            log::warn!("原生拖入但没有读到文件路径");
            unsafe {
                *effect = DROPEFFECT_NONE;
            }
            return Ok(());
        }
        self.entered.set(true);
        log::info!("原生拖入文件：{} 个", paths.len());
        // wry 的投放目标可能已被本目标覆盖，这里同步进入拖拽态，避免漏掉 Enter
        handle_drag_enter(&self.app);
        unsafe {
            *effect = DROPEFFECT_COPY;
        }
        Ok(())
    }

    fn DragOver(
        &self,
        _keys: MODIFIERKEYS_FLAGS,
        _point: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> windows::core::Result<()> {
        let wanted = if self.entered.get() {
            DROPEFFECT_COPY
        } else {
            DROPEFFECT_NONE
        };
        unsafe {
            *effect = wanted;
        }
        Ok(())
    }

    fn DragLeave(&self) -> windows::core::Result<()> {
        self.entered.set(false);
        // 无论是否由本目标接收，离开都撤销拖拽态，避免窗口卡在待拖入状态
        handle_drag_leave(&self.app);
        Ok(())
    }

    fn Drop(
        &self,
        data: Ref<'_, IDataObject>,
        _keys: MODIFIERKEYS_FLAGS,
        _point: &POINTL,
        _effect: *mut DROPEFFECT,
    ) -> windows::core::Result<()> {
        let entered = self.entered.replace(false);
        let mut paths = Vec::new();
        let source = unsafe { collect_paths(data, &mut paths) };
        if let Some(hdrop) = source {
            unsafe {
                DragFinish(hdrop);
            }
        }
        log::info!("原生放下文件：{:?}", paths);
        // 即使不是本目标接收，也要清理拖拽态；只有进入过才导入文件
        if entered {
            handle_drag_drop(&self.app, &paths);
        } else {
            handle_drag_drop(&self.app, &[]);
        }
        Ok(())
    }
}

/// 从 IDataObject 读取 CF_HDROP 文件路径；返回值用于在 Drop 后调用 DragFinish。
unsafe fn collect_paths(data: Ref<'_, IDataObject>, out: &mut Vec<PathBuf>) -> Option<HDROP> {
    let format = FORMATETC {
        cfFormat: CF_HDROP.0,
        ptd: std::ptr::null_mut(),
        dwAspect: DVASPECT_CONTENT.0,
        lindex: -1,
        tymed: TYMED_HGLOBAL.0 as u32,
    };
    let data = data.as_ref()?;
    let medium = unsafe { data.GetData(&format) }.ok()?;
    let hdrop = HDROP(unsafe { medium.u.hGlobal.0 } as _);
    let count = unsafe { DragQueryFileW(hdrop, u32::MAX, None) };
    if count == 0 {
        return None;
    }
    for index in 0..count {
        let len = unsafe { DragQueryFileW(hdrop, index, None) } as usize;
        let mut buffer = vec![0u16; len + 1];
        unsafe {
            DragQueryFileW(hdrop, index, Some(&mut buffer));
        }
        out.push(PathBuf::from(OsString::from_wide(&buffer[..len])));
    }
    Some(hdrop)
}
