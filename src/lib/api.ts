import { invoke } from '@tauri-apps/api/core'
import type {
  AiCategoryApplyItem,
  AiFileGrouping,
  AiNoteSuggestion,
  AiTagApplyItem,
  ClipItem,
  DeleteDataScope,
  FileSourceState,
  HabitSummary,
  Macro,
  MacroAction,
  Note,
  NoteKind,
  NoteUndoResult,
  QuickAction,
  QuickActionType,
  ReceiveInfo,
  SavedImage,
  Settings,
  ShareInfo,
  StorageInfo,
  TempFile,
  TempNote,
  UpdateInfo,
} from './types'

/// 通用命令调用工具，供后续业务模块复用
export function invokeCommand<T>(
  command: string,
  args?: Record<string, unknown>,
): Promise<T> {
  return invoke<T>(command, args)
}

export function hideMainWindow(): Promise<void> {
  return invokeCommand<void>('hide_main_window')
}

export function toggleMainWindow(): Promise<void> {
  return invokeCommand<void>('toggle_main_window')
}

/// 主动显示主窗口（停靠右侧、不抢占焦点），首次启动欢迎提示用
export function showMainWindow(): Promise<void> {
  return invokeCommand<void>('show_main_window')
}

/// 读取并消费首次启动标记；仅首次启动返回 true
export function takeFirstLaunch(): Promise<boolean> {
  return invokeCommand<boolean>('take_first_launch')
}

/// 用系统浏览器打开 GitHub 上的 README
export function openReadme(): Promise<void> {
  return invokeCommand<void>('open_readme')
}

export function updateShortcut(newShortcut: string): Promise<void> {
  return invokeCommand<void>('update_shortcut', { newShortcut })
}

export function getSettings(): Promise<Settings> {
  return invokeCommand<Settings>('get_settings')
}

export function saveSetting(key: string, value: string): Promise<void> {
  return invokeCommand<void>('save_setting', { key, value })
}

export function setAutoStart(enabled: boolean): Promise<boolean> {
  return invokeCommand<boolean>('set_auto_start', { enabled })
}

/// 请求 GitHub latest release；已是最新或检查关闭时返回 null
export function checkUpdate(): Promise<UpdateInfo | null> {
  return invokeCommand<UpdateInfo | null>('check_update')
}

/// 使用系统浏览器打开 GitHub 发布页
export function openUpdatePage(url: string): Promise<void> {
  return invokeCommand<void>('open_update_page', { url })
}

export function listNotes(): Promise<Note[]> {
  return invokeCommand<Note[]>('list_notes')
}

export function createNote(): Promise<Note> {
  return invokeCommand<Note>('create_note')
}

export function saveNote(
  id: number,
  content: string,
  category?: string,
  title?: string,
): Promise<Note> {
  return invokeCommand<Note>('save_note', { id, content, category, title })
}

export function deleteNote(id: number): Promise<void> {
  return invokeCommand<void>('delete_note', { id })
}

/// 批量删除永久便签，返回实际删除条数
export function deleteNotes(ids: number[]): Promise<number> {
  return invokeCommand<number>('delete_notes', { ids })
}

/// 设置永久便签置顶状态
export function setNotePinned(id: number, pinned: boolean): Promise<Note> {
  return invokeCommand<Note>('set_note_pinned', { id, pinned })
}

/// 设置临时便签置顶状态
export function setTempNotePinned(
  id: number,
  pinned: boolean,
): Promise<TempNote> {
  return invokeCommand<TempNote>('set_temp_note_pinned', { id, pinned })
}

export function listTempNotes(): Promise<TempNote[]> {
  return invokeCommand<TempNote[]>('list_temp_notes')
}

export function createTempNote(): Promise<TempNote> {
  return invokeCommand<TempNote>('create_temp_note')
}

export function updateTempNote(
  id: number,
  content: string,
  tags?: string[],
  category?: string,
  title?: string,
): Promise<TempNote> {
  return invokeCommand<TempNote>('update_temp_note', {
    id,
    content,
    tags,
    category,
    title,
  })
}

export function deleteTempNote(id: number): Promise<void> {
  return invokeCommand<void>('delete_temp_note', { id })
}

/// 批量删除临时便签，返回实际删除条数
export function deleteTempNotes(ids: number[]): Promise<number> {
  return invokeCommand<number>('delete_temp_notes', { ids })
}

/// 撤销最近一次便签删除；没有可撤销操作时返回 null
export function undoNoteDelete(): Promise<NoteUndoResult | null> {
  return invokeCommand<NoteUndoResult | null>('undo_note_delete')
}

export function promoteTempNotes(ids: number[]): Promise<number[]> {
  return invokeCommand<number[]>('promote_temp_notes', { ids })
}

/// 另存为：把便签 Markdown 源文本写入指定路径，不改变临时/永久状态
export function exportNoteMarkdown(
  path: string,
  content: string,
): Promise<void> {
  return invokeCommand<void>('export_note_markdown', { path, content })
}

export function listFiles(): Promise<TempFile[]> {
  return invokeCommand<TempFile[]>('list_files')
}

/// 轮询源文件状态：普通文件是否被外部修改 / 丢失，文件夹内部文件数量
export function checkFileSources(): Promise<FileSourceState[]> {
  return invokeCommand<FileSourceState[]>('check_file_sources')
}

export function openFile(id: number): Promise<void> {
  return invokeCommand<void>('open_file', { id })
}

/// 文件中转站容量上限（由 Rust 侧单一来源提供）
export function filesLimit(): Promise<number> {
  return invokeCommand<number>('files_limit')
}

export function importPaths(paths: string[]): Promise<TempFile[]> {
  return invokeCommand<TempFile[]>('import_paths', { paths })
}

export function clearFiles(): Promise<number> {
  return invokeCommand<number>('clear_files')
}

export function deleteFile(id: number): Promise<void> {
  return invokeCommand<void>('delete_file', { id })
}

/// 批量删除文件，返回实际删除条数
export function deleteFiles(ids: number[]): Promise<number> {
  return invokeCommand<number>('delete_files', { ids })
}

export function undoLast(): Promise<string> {
  return invokeCommand<string>('undo_last')
}

export function prepareCut(id: number): Promise<void> {
  return invokeCommand<void>('prepare_cut', { id })
}

export function finishCut(id: number, dropped: boolean): Promise<void> {
  return invokeCommand<void>('finish_cut', { id, dropped })
}

/// 准备拖出的实际路径：文件夹按设置打包成 zip 时返回压缩包路径
export function prepareDragPath(id: number): Promise<string> {
  return invokeCommand<string>('prepare_drag_path', { id })
}

export function getDragIcon(): Promise<string> {
  return invokeCommand<string>('get_drag_icon')
}

/// AI 连接测试，返回模型回复摘要
export function aiTestConnection(): Promise<string> {
  return invokeCommand<string>('ai_test_connection')
}

/// 请求便签整理建议；只在用户显式触发时调用
export function aiSuggestNotes(): Promise<AiNoteSuggestion> {
  return invokeCommand<AiNoteSuggestion>('ai_suggest_notes')
}

/// 请求文件分组建议；仅用于展示，不改变文件
export function aiGroupFiles(): Promise<AiFileGrouping> {
  return invokeCommand<AiFileGrouping>('ai_group_files')
}

/// 应用标签建议：临时便签写内存，永久便签写 DB
export function aiApplyTags(items: AiTagApplyItem[]): Promise<number> {
  return invokeCommand<number>('ai_apply_tags', { items })
}

/// 应用分类建议：临时便签写内存，永久便签写 DB
export function aiApplyCategories(items: AiCategoryApplyItem[]): Promise<number> {
  return invokeCommand<number>('ai_apply_categories', { items })
}

/// 应用合并建议：新建合并便签并删除原便签
export function aiApplyMerge(
  kind: NoteKind,
  ids: number[],
  mergedContent: string,
): Promise<number> {
  return invokeCommand<number>('ai_apply_merge', {
    kind,
    ids,
    mergedContent,
  })
}

/// 云端 OCR：识别本地图片中的文字，仅在用户显式触发时联网
export function ocrImage(path: string): Promise<string> {
  return invokeCommand<string>('ocr_image', { path })
}

/// 云端 OCR：识别系统剪贴板里的图片文字
export function ocrClipboardImage(): Promise<string> {
  return invokeCommand<string>('ocr_clipboard_image')
}

/// 保存剪贴板 / 粘贴事件中的图片到数据目录，返回 Markdown 相对路径
export function saveImageData(data: string): Promise<SavedImage> {
  return invokeCommand<SavedImage>('save_image_data', { data })
}

/// 读取系统剪贴板图片并保存到数据目录，供编辑器右键粘贴使用
export function saveClipboardImage(): Promise<SavedImage> {
  return invokeCommand<SavedImage>('save_clipboard_image')
}

/// 一键续写：基于现有正文补充描述，返回需要追加的新内容
export function aiContinueNote(content: string): Promise<string> {
  return invokeCommand<string>('ai_continue_note', { content })
}

/// AI 优化描述：润色现有正文，返回完整的新正文
export function aiPolishNote(content: string): Promise<string> {
  return invokeCommand<string>('ai_polish_note', { content })
}

/// 启动局域网分享；仅支持文件，文件夹会被跳过
export function startShare(fileIds: number[], ttlMinutes?: number): Promise<ShareInfo> {
  return invokeCommand<ShareInfo>('start_share', {
    fileIds,
    ttlMinutes: ttlMinutes ?? null,
  })
}

export function stopShareFile(fileId: number): Promise<ShareInfo | null> {
  return invokeCommand<ShareInfo | null>('stop_share_file', { fileId })
}

export function stopShare(): Promise<void> {
  return invokeCommand<void>('stop_share')
}

/// 当前分享会话；无活动会话时返回 null
export function getShareStatus(): Promise<ShareInfo | null> {
  return invokeCommand<ShareInfo | null>('get_share_status')
}

/// 开启收取：启动浏览器发送备忘的网页服务
export function startReceive(): Promise<ReceiveInfo> {
  return invokeCommand<ReceiveInfo>('start_receive')
}

/// 关闭收取服务
export function stopReceive(): Promise<void> {
  return invokeCommand<void>('stop_receive')
}

/// 收取服务状态；未启动时 active 为 false
export function getReceiveStatus(): Promise<ReceiveInfo> {
  return invokeCommand<ReceiveInfo>('get_receive_status')
}

export function listQuickActions(): Promise<QuickAction[]> {
  return invokeCommand<QuickAction[]>('list_quick_actions')
}

export function createQuickAction(
  label: string,
  actionType: QuickActionType,
  target: string,
): Promise<QuickAction> {
  return invokeCommand<QuickAction>('create_quick_action', {
    label,
    actionType,
    target,
  })
}

export function updateQuickAction(
  id: number,
  label: string,
  actionType: QuickActionType,
  target: string,
): Promise<QuickAction> {
  return invokeCommand<QuickAction>('update_quick_action', {
    id,
    label,
    actionType,
    target,
  })
}

export function deleteQuickAction(id: number): Promise<void> {
  return invokeCommand<void>('delete_quick_action', { id })
}

export function runQuickAction(id: number): Promise<void> {
  return invokeCommand<void>('run_quick_action', { id })
}

export function pinMainWindow(): Promise<void> {
  return invokeCommand<void>('pin_main_window')
}

export function listMacros(): Promise<Macro[]> {
  return invokeCommand<Macro[]>('list_macros')
}

export function createMacro(
  name: string,
  shortcut: string,
  actions: MacroAction[],
): Promise<Macro> {
  return invokeCommand<Macro>('create_macro', { name, shortcut, actions })
}

export function updateMacro(
  id: number,
  name: string,
  shortcut: string,
  actions: MacroAction[],
  enabled: boolean,
): Promise<Macro> {
  return invokeCommand<Macro>('update_macro', {
    id,
    name,
    shortcut,
    actions,
    enabled,
  })
}

export function deleteMacro(id: number): Promise<void> {
  return invokeCommand<void>('delete_macro', { id })
}

export function setMacroEnabled(id: number, enabled: boolean): Promise<void> {
  return invokeCommand<void>('set_macro_enabled', { id, enabled })
}

export function runMacro(id: number): Promise<void> {
  return invokeCommand<void>('run_macro', { id })
}

export function listClipboard(): Promise<ClipItem[]> {
  return invokeCommand<ClipItem[]>('list_clipboard')
}

export function copyClipboard(id: number, autoPaste: boolean): Promise<void> {
  return invokeCommand<void>('copy_clipboard', { id, autoPaste })
}

/// 应用内自定义右键菜单：读取/写入系统剪贴板文本
export function readClipboardText(): Promise<string> {
  return invokeCommand<string>('read_clipboard_text')
}

export function writeClipboardText(text: string): Promise<void> {
  return invokeCommand<void>('write_clipboard_text', { text })
}

export function clearClipboard(): Promise<number> {
  return invokeCommand<number>('clear_clipboard')
}

/// 把便签正文推入系统剪贴板与历史
export function pushClipboardText(text: string): Promise<void> {
  return invokeCommand<void>('push_clipboard_text', { text })
}

/// 设置临时便签停留时间；seconds 为 null 表示不限
export function setTempNoteTtl(
  id: number,
  seconds: number | null,
): Promise<TempNote> {
  return invokeCommand<TempNote>('set_temp_note_ttl', { id, seconds })
}

/// 给模型参考的本地当前时间（如 2026-12-11 20:15）
function localDateTimeText(date: Date): string {
  const pad = (value: number) => String(value).padStart(2, '0')
  return `${date.getFullYear()}-${pad(date.getMonth() + 1)}-${pad(date.getDate())} ${pad(date.getHours())}:${pad(date.getMinutes())}`
}

/// AI 解析临时便签正文里的时间信息，换算为建议的停留小时数；返回 null 表示正文没写时间
export function aiSuggestTtl(content: string): Promise<number | null> {
  return invokeCommand<number | null>('ai_suggest_ttl', {
    content,
    now: localDateTimeText(new Date()),
  })
}

/// 记录一次本地习惯事件；detail 仅存放非敏感摘要（如导出目录）
export function recordHabitEvent(
  feature: string,
  action: string,
  detail?: string,
): Promise<void> {
  return invokeCommand<void>('record_habit_event', { feature, action, detail })
}

/// 近 30 天习惯摘要
export function getHabitSummary(): Promise<HabitSummary> {
  return invokeCommand<HabitSummary>('get_habit_summary')
}

export function clearHabitStats(): Promise<void> {
  return invokeCommand<void>('clear_habit_stats')
}

/// 当前与默认数据目录信息
export function getStorageInfo(): Promise<StorageInfo> {
  return invokeCommand<StorageInfo>('get_storage_info')
}

/// 将数据库迁移到新目录，成功后由调用方重启应用
export function migrateStorage(
  target: string,
  deleteOld: boolean,
): Promise<void> {
  return invokeCommand<void>('migrate_storage', { target, deleteOld })
}

export function restartApp(): Promise<void> {
  return invokeCommand<void>('restart_app')
}

/// 删除应用数据：仅数据库 / 仅图片 / 全部；删除数据库后由调用方重启应用
export function deleteAppData(scope: DeleteDataScope): Promise<void> {
  return invokeCommand<void>('delete_app_data', { scope })
}
