//! 通过 7z.dll 把文件夹打包成 zip。
//!
//! 7-Zip（https://www.7-zip.org）以 LGPL + unRAR 限制授权，这里只做运行时动态加载，
//! 不静态链接；7z.dll 与授权文本随应用一起分发，见 README 的第三方组件说明。

use std::ffi::c_void;
use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use libloading::Library;

/// HRESULT 常量
const S_OK: i32 = 0;
const E_NOINTERFACE: i32 = 0x8000_4002u32 as i32;
const E_INVALIDARG: i32 = 0x8007_0057u32 as i32;
const E_FAIL: i32 = 0x8000_4005u32 as i32;

/// PROPVARIANT 的类型值
const VT_EMPTY: u16 = 0;
const VT_BSTR: u16 = 8;
const VT_BOOL: u16 = 11;
const VT_UI4: u16 = 19;
const VT_UI8: u16 = 21;
const VT_FILETIME: u16 = 64;

/// 7z.dll 用到的属性编号（IArchive.h 中的 kpid*）
const KPID_PATH: u32 = 3;
const KPID_IS_DIR: u32 = 6;
const KPID_SIZE: u32 = 7;
const KPID_ATTRIB: u32 = 9;
const KPID_MTIME: u32 = 12;

/// 文件属性：普通文件 / 文件夹
const FILE_ATTRIBUTE_ARCHIVE: u32 = 0x20;
const FILE_ATTRIBUTE_DIRECTORY: u32 = 0x10;

const IID_UNKNOWN: Guid = guid(
    0x0000_0000,
    0x0000,
    0x0000,
    [0xC0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46],
);
/// {23170F69-40C1-278A-1000-000110010000}：zip 格式处理器
const CLSID_ZIP: Guid = guid(
    0x2317_0F69,
    0x40C1,
    0x278A,
    [0x10, 0x00, 0x00, 0x01, 0x10, 0x01, 0x00, 0x00],
);
/// {23170F69-40C1-278A-0000-000600A00000}：IOutArchive
const IID_OUT_ARCHIVE: Guid = guid(
    0x2317_0F69,
    0x40C1,
    0x278A,
    [0x00, 0x00, 0x00, 0x06, 0x00, 0xA0, 0x00, 0x00],
);
/// {23170F69-40C1-278A-0000-000300020000}：ISequentialOutStream
const IID_SEQ_OUT_STREAM: Guid = guid(
    0x2317_0F69,
    0x40C1,
    0x278A,
    [0x00, 0x00, 0x00, 0x03, 0x00, 0x02, 0x00, 0x00],
);
/// {23170F69-40C1-278A-0000-000300010000}：ISequentialInStream
const IID_SEQ_IN_STREAM: Guid = guid(
    0x2317_0F69,
    0x40C1,
    0x278A,
    [0x00, 0x00, 0x00, 0x03, 0x00, 0x01, 0x00, 0x00],
);
/// {23170F69-40C1-278A-0000-000600800000}：IArchiveUpdateCallback
const IID_UPDATE_CALLBACK: Guid = guid(
    0x2317_0F69,
    0x40C1,
    0x278A,
    [0x00, 0x00, 0x00, 0x06, 0x00, 0x80, 0x00, 0x00],
);

const fn guid(data1: u32, data2: u16, data3: u16, data4: [u8; 8]) -> Guid {
    Guid {
        data1,
        data2,
        data3,
        data4,
    }
}

#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq)]
struct Guid {
    data1: u32,
    data2: u16,
    data3: u16,
    data4: [u8; 8],
}

/// 与 Windows PROPVARIANT 布局一致（x64 下共 24 字节）
#[repr(C)]
struct PropVariant {
    vt: u16,
    reserved1: u16,
    reserved2: u16,
    reserved3: u16,
    data: [u64; 2],
}

impl PropVariant {
    fn empty() -> Self {
        Self {
            vt: VT_EMPTY,
            reserved1: 0,
            reserved2: 0,
            reserved3: 0,
            data: [0, 0],
        }
    }

    /// BSTR 由 oleaut32 分配，7-Zip 读取后会自行释放
    fn from_str(value: &str) -> Self {
        let mut wide: Vec<u16> = value.encode_utf16().collect();
        wide.push(0);
        let bstr = unsafe { SysAllocString(wide.as_ptr()) };
        let mut variant = Self::empty();
        variant.vt = VT_BSTR;
        variant.data[0] = bstr as usize as u64;
        variant
    }

    fn from_bool(value: bool) -> Self {
        let mut variant = Self::empty();
        variant.vt = VT_BOOL;
        // VARIANT_TRUE 为 -1，低 16 位全 1
        variant.data[0] = if value { 0xFFFF } else { 0 };
        variant
    }

    fn from_u64(value: u64) -> Self {
        let mut variant = Self::empty();
        variant.vt = VT_UI8;
        variant.data[0] = value;
        variant
    }

    fn from_u32(value: u32) -> Self {
        let mut variant = Self::empty();
        variant.vt = VT_UI4;
        variant.data[0] = u64::from(value);
        variant
    }

    fn from_filetime(value: u64) -> Self {
        let mut variant = Self::empty();
        variant.vt = VT_FILETIME;
        variant.data[0] = value;
        variant
    }
}

#[link(name = "oleaut32")]
extern "system" {
    fn SysAllocString(value: *const u16) -> *mut u16;
}

#[repr(C)]
struct UnknownVtbl {
    query_interface: unsafe extern "system" fn(*mut c_void, *const Guid, *mut *mut c_void) -> i32,
    add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
    release: unsafe extern "system" fn(*mut c_void) -> u32,
}

#[repr(C)]
struct OutArchiveVtbl {
    query_interface: unsafe extern "system" fn(*mut c_void, *const Guid, *mut *mut c_void) -> i32,
    add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
    release: unsafe extern "system" fn(*mut c_void) -> u32,
    update_items:
        unsafe extern "system" fn(*mut c_void, *mut c_void, u32, *mut c_void) -> i32,
    get_file_time_type: unsafe extern "system" fn(*mut c_void, *mut u32) -> i32,
}

#[repr(C)]
struct OutStreamVtbl {
    query_interface: unsafe extern "system" fn(*mut c_void, *const Guid, *mut *mut c_void) -> i32,
    add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
    release: unsafe extern "system" fn(*mut c_void) -> u32,
    write: unsafe extern "system" fn(*mut c_void, *const u8, u32, *mut u32) -> i32,
}

#[repr(C)]
struct InStreamVtbl {
    query_interface: unsafe extern "system" fn(*mut c_void, *const Guid, *mut *mut c_void) -> i32,
    add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
    release: unsafe extern "system" fn(*mut c_void) -> u32,
    read: unsafe extern "system" fn(*mut c_void, *mut u8, u32, *mut u32) -> i32,
}

#[repr(C)]
struct CallbackVtbl {
    query_interface: unsafe extern "system" fn(*mut c_void, *const Guid, *mut *mut c_void) -> i32,
    add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
    release: unsafe extern "system" fn(*mut c_void) -> u32,
    set_total: unsafe extern "system" fn(*mut c_void, u64) -> i32,
    set_completed: unsafe extern "system" fn(*mut c_void, *const u64) -> i32,
    get_update_item_info:
        unsafe extern "system" fn(*mut c_void, u32, *mut i32, *mut i32, *mut u32) -> i32,
    get_property: unsafe extern "system" fn(*mut c_void, u32, u32, *mut PropVariant) -> i32,
    get_stream: unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> i32,
    set_operation_result: unsafe extern "system" fn(*mut c_void, i32) -> i32,
}

/// 待写入压缩包的一个条目
struct ArchiveItem {
    /// 压缩包内路径，统一用反斜杠分隔
    path: String,
    is_dir: bool,
    size: u64,
    /// 修改时间，Windows FILETIME（1601 年起的 100 纳秒）
    mtime: Option<u64>,
    source: PathBuf,
}

/// 系统时间转 Windows FILETIME
fn to_filetime(time: std::time::SystemTime) -> Option<u64> {
    let duration = time.duration_since(std::time::UNIX_EPOCH).ok()?;
    // 1970-01-01 与 1601-01-01 相差 11644473600 秒
    let seconds = duration.as_secs().checked_add(11_644_473_600)?;
    seconds
        .checked_mul(10_000_000)?
        .checked_add(u64::from(duration.subsec_nanos()) / 100)
}

/// 输出到本地文件；先写到 .part，成功后改名，避免留下半个压缩包
#[repr(C)]
#[allow(dead_code)] // vtbl 必须位于首位，7-Zip 通过它回调，Rust 侧不会直接读取
struct OutStream {
    vtbl: *const OutStreamVtbl,
    file: File,
    refs: u32,
}

#[repr(C)]
#[allow(dead_code)] // vtbl 必须位于首位，7-Zip 通过它回调
struct InStream {
    vtbl: *const InStreamVtbl,
    file: File,
    refs: u32,
}

#[repr(C)]
#[allow(dead_code)] // vtbl 必须位于首位，7-Zip 通过它回调
struct UpdateCallback {
    vtbl: *const CallbackVtbl,
    refs: u32,
    items: Vec<ArchiveItem>,
    /// SetOperationResult 收到的失败结果，供调用方检查
    error: Option<i32>,
}

impl OutStream {
    fn new(file: File) -> Self {
        Self {
            vtbl: &OUT_STREAM_VTBL,
            file,
            refs: 1,
        }
    }
}

impl InStream {
    fn new(file: File) -> Self {
        Self {
            vtbl: &IN_STREAM_VTBL,
            file,
            refs: 1,
        }
    }
}

impl UpdateCallback {
    fn new(items: Vec<ArchiveItem>) -> Self {
        Self {
            vtbl: &CALLBACK_VTBL,
            refs: 1,
            items,
            error: None,
        }
    }
}

/* ---------- ISequentialOutStream ---------- */

static OUT_STREAM_VTBL: OutStreamVtbl = OutStreamVtbl {
    query_interface: out_stream_query_interface,
    add_ref: out_stream_add_ref,
    release: out_stream_release,
    write: out_stream_write,
};

unsafe extern "system" fn out_stream_query_interface(
    this: *mut c_void,
    iid: *const Guid,
    out: *mut *mut c_void,
) -> i32 {
    let stream = unsafe { &mut *(this as *mut OutStream) };
    let Some(iid) = (unsafe { iid.as_ref() }) else {
        return E_INVALIDARG;
    };
    if *iid == IID_UNKNOWN || *iid == IID_SEQ_OUT_STREAM {
        stream.refs = stream.refs.saturating_add(1);
        unsafe {
            *out = this;
        }
        S_OK
    } else {
        E_NOINTERFACE
    }
}

unsafe extern "system" fn out_stream_add_ref(this: *mut c_void) -> u32 {
    let stream = unsafe { &mut *(this as *mut OutStream) };
    stream.refs = stream.refs.saturating_add(1);
    stream.refs
}

unsafe extern "system" fn out_stream_release(this: *mut c_void) -> u32 {
    // 对象位于 create_zip 的栈上，引用计数只用于统计
    let stream = unsafe { &mut *(this as *mut OutStream) };
    stream.refs = stream.refs.saturating_sub(1);
    stream.refs
}

unsafe extern "system" fn out_stream_write(
    this: *mut c_void,
    data: *const u8,
    size: u32,
    processed: *mut u32,
) -> i32 {
    let stream = unsafe { &mut *(this as *mut OutStream) };
    if size == 0 {
        if !processed.is_null() {
            unsafe {
                *processed = 0;
            }
        }
        return S_OK;
    }
    let buffer = unsafe { std::slice::from_raw_parts(data, size as usize) };
    match stream.file.write(buffer) {
        Ok(written) => {
            if !processed.is_null() {
                unsafe {
                    *processed = written as u32;
                }
            }
            if written == size as usize {
                S_OK
            } else {
                E_FAIL
            }
        }
        Err(err) => {
            log::error!("写入压缩包失败：{err}");
            E_FAIL
        }
    }
}

/* ---------- ISequentialInStream ---------- */

static IN_STREAM_VTBL: InStreamVtbl = InStreamVtbl {
    query_interface: in_stream_query_interface,
    add_ref: in_stream_add_ref,
    release: in_stream_release,
    read: in_stream_read,
};

unsafe extern "system" fn in_stream_query_interface(
    this: *mut c_void,
    iid: *const Guid,
    out: *mut *mut c_void,
) -> i32 {
    let stream = unsafe { &mut *(this as *mut InStream) };
    let Some(iid) = (unsafe { iid.as_ref() }) else {
        return E_INVALIDARG;
    };
    if *iid == IID_UNKNOWN || *iid == IID_SEQ_IN_STREAM {
        stream.refs = stream.refs.saturating_add(1);
        unsafe {
            *out = this;
        }
        S_OK
    } else {
        E_NOINTERFACE
    }
}

unsafe extern "system" fn in_stream_add_ref(this: *mut c_void) -> u32 {
    let stream = unsafe { &mut *(this as *mut InStream) };
    stream.refs = stream.refs.saturating_add(1);
    stream.refs
}

unsafe extern "system" fn in_stream_release(this: *mut c_void) -> u32 {
    let stream = unsafe { &mut *(this as *mut InStream) };
    stream.refs = stream.refs.saturating_sub(1);
    if stream.refs == 0 {
        // 由 7-Zip 持有的输入流，最后一个引用释放时回收
        drop(unsafe { Box::from_raw(this as *mut InStream) });
        return 0;
    }
    stream.refs
}

unsafe extern "system" fn in_stream_read(
    this: *mut c_void,
    data: *mut u8,
    size: u32,
    processed: *mut u32,
) -> i32 {
    let stream = unsafe { &mut *(this as *mut InStream) };
    if size == 0 {
        if !processed.is_null() {
            unsafe {
                *processed = 0;
            }
        }
        return S_OK;
    }
    let buffer = unsafe { std::slice::from_raw_parts_mut(data, size as usize) };
    match stream.file.read(buffer) {
        Ok(read) => {
            if !processed.is_null() {
                unsafe {
                    *processed = read as u32;
                }
            }
            S_OK
        }
        Err(err) => {
            log::error!("读取待压缩文件失败：{err}");
            E_FAIL
        }
    }
}

/* ---------- IArchiveUpdateCallback ---------- */

static CALLBACK_VTBL: CallbackVtbl = CallbackVtbl {
    query_interface: callback_query_interface,
    add_ref: callback_add_ref,
    release: callback_release,
    set_total: callback_set_total,
    set_completed: callback_set_completed,
    get_update_item_info: callback_get_update_item_info,
    get_property: callback_get_property,
    get_stream: callback_get_stream,
    set_operation_result: callback_set_operation_result,
};

unsafe extern "system" fn callback_query_interface(
    this: *mut c_void,
    iid: *const Guid,
    out: *mut *mut c_void,
) -> i32 {
    let callback = unsafe { &mut *(this as *mut UpdateCallback) };
    let Some(iid) = (unsafe { iid.as_ref() }) else {
        return E_INVALIDARG;
    };
    if *iid == IID_UNKNOWN || *iid == IID_UPDATE_CALLBACK {
        callback.refs = callback.refs.saturating_add(1);
        unsafe {
            *out = this;
        }
        S_OK
    } else {
        E_NOINTERFACE
    }
}

unsafe extern "system" fn callback_add_ref(this: *mut c_void) -> u32 {
    let callback = unsafe { &mut *(this as *mut UpdateCallback) };
    callback.refs = callback.refs.saturating_add(1);
    callback.refs
}

unsafe extern "system" fn callback_release(this: *mut c_void) -> u32 {
    // 对象位于 create_zip 的栈上，引用计数只用于统计
    let callback = unsafe { &mut *(this as *mut UpdateCallback) };
    callback.refs = callback.refs.saturating_sub(1);
    callback.refs
}

unsafe extern "system" fn callback_set_total(_this: *mut c_void, _total: u64) -> i32 {
    S_OK
}

unsafe extern "system" fn callback_set_completed(
    _this: *mut c_void,
    _completed: *const u64,
) -> i32 {
    S_OK
}

unsafe extern "system" fn callback_get_update_item_info(
    _this: *mut c_void,
    _index: u32,
    new_data: *mut i32,
    new_properties: *mut i32,
    index_in_archive: *mut u32,
) -> i32 {
    if !new_data.is_null() {
        unsafe {
            *new_data = 1;
        }
    }
    if !new_properties.is_null() {
        unsafe {
            *new_properties = 1;
        }
    }
    if !index_in_archive.is_null() {
        unsafe {
            *index_in_archive = u32::MAX;
        }
    }
    S_OK
}

unsafe extern "system" fn callback_get_property(
    this: *mut c_void,
    index: u32,
    prop_id: u32,
    value: *mut PropVariant,
) -> i32 {
    let callback = unsafe { &mut *(this as *mut UpdateCallback) };
    let Some(item) = callback.items.get(index as usize) else {
        return E_INVALIDARG;
    };
    if value.is_null() {
        return E_INVALIDARG;
    }

    let variant = match prop_id {
        KPID_PATH => PropVariant::from_str(&item.path),
        KPID_IS_DIR => PropVariant::from_bool(item.is_dir),
        KPID_SIZE => {
            if item.is_dir {
                return S_OK;
            }
            PropVariant::from_u64(item.size)
        }
        KPID_ATTRIB => PropVariant::from_u32(if item.is_dir {
            FILE_ATTRIBUTE_DIRECTORY
        } else {
            FILE_ATTRIBUTE_ARCHIVE
        }),
        KPID_MTIME => match item.mtime {
            Some(time) => PropVariant::from_filetime(time),
            None => return S_OK,
        },
        // 未提供的属性统一返回空值；返回 S_FALSE 会让 7-Zip 提前结束更新
        _ => return S_OK,
    };
    unsafe {
        *value = variant;
    }
    S_OK
}

unsafe extern "system" fn callback_get_stream(
    this: *mut c_void,
    index: u32,
    out: *mut *mut c_void,
) -> i32 {
    let callback = unsafe { &mut *(this as *mut UpdateCallback) };
    let Some(item) = callback.items.get(index as usize) else {
        return E_INVALIDARG;
    };
    if item.is_dir || out.is_null() {
        return E_INVALIDARG;
    }

    let file = match File::open(&item.source) {
        Ok(file) => file,
        Err(err) => {
            log::error!("打开待压缩文件 {} 失败：{err}", item.source.display());
            return E_FAIL;
        }
    };
    let boxed = Box::new(InStream::new(file));
    unsafe {
        *out = Box::into_raw(boxed) as *mut c_void;
    }
    S_OK
}

unsafe extern "system" fn callback_set_operation_result(
    this: *mut c_void,
    operation_result: i32,
) -> i32 {
    let callback = unsafe { &mut *(this as *mut UpdateCallback) };
    if operation_result != 0 {
        callback.error = Some(operation_result);
    }
    S_OK
}

/* ---------- 入口 ---------- */

/// 7z.dll 的导出函数：按 CLSID/IID 创建 COM 对象
type CreateObjectFn =
    unsafe extern "system" fn(*const Guid, *const Guid, *mut *mut c_void) -> i32;

/// 已加载的 7z.dll；进程内只加载一次，随进程退出释放
static SEVEN_ZIP_LIB: std::sync::OnceLock<Option<Library>> = std::sync::OnceLock::new();

fn load_library(dll_path: &Path) -> Result<&'static Library, String> {
    let cached = SEVEN_ZIP_LIB.get_or_init(|| match unsafe { Library::new(dll_path) } {
        Ok(library) => {
            log::info!("已加载 7-Zip 组件：{}", dll_path.display());
            Some(library)
        }
        Err(err) => {
            log::error!("加载 7z.dll 失败（{}）：{err}", dll_path.display());
            None
        }
    });
    cached
        .as_ref()
        .ok_or_else(|| format!("无法加载 7z.dll：{}", dll_path.display()))
}

/// 递归收集目录下的条目，根目录本身也写入压缩包
fn collect_items(root: &Path) -> Result<Vec<ArchiveItem>, String> {
    let root_name = root
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .ok_or_else(|| format!("无法读取文件夹名称：{}", root.display()))?;

    let mut items = Vec::new();
    let mut stack = vec![(root.to_path_buf(), root_name)];
    while let Some((path, archive_path)) = stack.pop() {
        let meta = match std::fs::symlink_metadata(&path) {
            Ok(meta) => meta,
            Err(err) => {
                log::warn!("读取 {} 失败，已跳过：{err}", path.display());
                continue;
            }
        };
        // 符号链接一律跳过，避免循环引用或压缩到意外内容
        if meta.file_type().is_symlink() {
            log::warn!("跳过符号链接：{}", path.display());
            continue;
        }

        let is_dir = meta.is_dir();
        items.push(ArchiveItem {
            path: if is_dir {
                format!("{archive_path}\\")
            } else {
                archive_path.clone()
            },
            is_dir,
            size: if is_dir { 0 } else { meta.len() },
            mtime: meta.modified().ok().and_then(to_filetime),
            source: path.clone(),
        });

        if !is_dir {
            continue;
        }
        let entries = match std::fs::read_dir(&path) {
            Ok(entries) => entries,
            Err(err) => {
                log::warn!("读取目录 {} 失败，已跳过其内容：{err}", path.display());
                continue;
            }
        };
        for entry in entries.flatten() {
            let child_name = entry.file_name().to_string_lossy().into_owned();
            stack.push((
                entry.path(),
                format!("{archive_path}\\{child_name}"),
            ));
        }
    }

    // 父目录必须排在其子项之前，按层级排序保证稳定
    items.sort_by(|left, right| {
        left.path
            .trim_end_matches('\\')
            .cmp(right.path.trim_end_matches('\\'))
    });
    if items.is_empty() {
        return Err(format!("文件夹为空或无法读取：{}", root.display()));
    }
    Ok(items)
}

/// 用 7z.dll 把 `source` 文件夹打包到 `target`（.zip）
pub fn create_zip(dll_path: &Path, source: &Path, target: &Path) -> Result<(), String> {
    if !source.is_dir() {
        return Err(format!("不是文件夹：{}", source.display()));
    }
    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|err| format!("创建压缩包目录失败：{err}"))?;
    }

    let partial = target.with_extension("zip.part");
    let _ = std::fs::remove_file(&partial);
    let file = File::create(&partial).map_err(|err| format!("创建压缩包失败：{err}"))?;
    let items = collect_items(source)?;

    let library = load_library(dll_path)?;
    let create_object: libloading::Symbol<'_, CreateObjectFn> = unsafe {
        library
            .get(b"CreateObject\0")
            .map_err(|err| format!("7z.dll 缺少 CreateObject 导出：{err}"))?
    };

    let mut archive: *mut c_void = std::ptr::null_mut();
    let hr = unsafe { create_object(&CLSID_ZIP, &IID_OUT_ARCHIVE, &mut archive) };
    if hr < 0 || archive.is_null() {
        let _ = std::fs::remove_file(&partial);
        return Err(format!("7z.dll 无法创建 zip 处理器（HRESULT {hr:#x}）"));
    }

    let mut out_stream = OutStream::new(file);
    let mut callback = UpdateCallback::new(items);

    let result = unsafe {
        let vtbl = *(archive as *const *const OutArchiveVtbl);
        ((*vtbl).update_items)(
            archive,
            &mut out_stream as *mut OutStream as *mut c_void,
            callback.items.len() as u32,
            &mut callback as *mut UpdateCallback as *mut c_void,
        )
    };

    unsafe {
        let vtbl = *(archive as *const *const UnknownVtbl);
        let _ = ((*vtbl).release)(archive);
    }

    // 显式关闭输出流，确保数据全部落盘
    if let Err(err) = out_stream.file.flush() {
        log::warn!("刷新压缩包缓冲失败：{err}");
    }
    drop(out_stream);

    if result < 0 {
        let _ = std::fs::remove_file(&partial);
        return Err(format!("打包失败（HRESULT {result:#x}）"));
    }
    if let Some(code) = callback.error {
        let _ = std::fs::remove_file(&partial);
        return Err(format!("打包时写入条目失败（{code}）"));
    }

    std::fs::rename(&partial, target).map_err(|err| {
        let _ = std::fs::remove_file(&partial);
        format!("保存压缩包失败：{err}")
    })?;
    log::info!(
        "已打包 {} 个条目到 {}",
        callback.items.len(),
        target.display()
    );
    Ok(())
}
