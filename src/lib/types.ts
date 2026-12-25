/// 主题档位：跟随系统 / 浅色 / 深色
export type Theme = 'system' | 'light' | 'dark'

/// 界面语言：简体中文 / English
export type Language = 'zh-CN' | 'en-US'

/// 外壳中的四个视图标识
export type TabKey = 'notes' | 'files' | 'clipboard' | 'actions'

/// 自定义功能按键的执行类型
export type QuickActionType = 'run_command' | 'open_url' | 'open_path'

/// 自定义功能按键
export interface QuickAction {
  id: number
  label: string
  actionType: QuickActionType
  target: string
  createdAt: number
}

/// 便签编辑器模式
export type ViewMode = 'edit' | 'preview'

/// 便签来源：临时内存 / 永久 SQLite
export type NoteKind = 'temp' | 'permanent'

/// 与后端 Note 结构一致（Rust 侧 serde camelCase）
export interface Note {
  id: number
  title: string
  content: string
  tags: string[]
  category: string
  /// 是否置顶；置顶便签排在列表最前
  pinned: boolean
  createdAt: number
  updatedAt: number
}

/// 临时便签：只存在 Rust 内存，退出即丢
export interface TempNote {
  id: number
  title: string
  content: string
  tags: string[]
  category: string
  /// 预计停留秒数；null 表示不限
  ttlSeconds: number | null
  /// 到期时间（毫秒时间戳）；null 表示不限
  expiresAt: number | null
  /// 是否置顶；置顶便签排在列表最前
  pinned: boolean
  createdAt: number
  updatedAt: number
}

/// 撤销便签删除的结果
export interface NoteUndoResult {
  /// 恢复的便签类型：temp / permanent
  kind: NoteKind
  /// 恢复的便签 id，按删除前顺序
  ids: number[]
  /// 给日志与提示用的说明文字
  message: string
}

/// 与后端 TempFile 结构一致（Rust 侧 serde camelCase）
export interface TempFile {
  id: number
  name: string
  originalPath: string
  storedPath: string
  size: number
  isDir: boolean
  /// 文件夹内部的文件数量（递归）；普通文件为 0
  childCount: number
  createdAt: number
  /// 源文件状态，由 3 秒轮询写入；仅前端使用
  sourceStatus?: FileSourceStatus
}

/// 源文件状态：ok 正常 / updated 已被外部修改 / missing 已丢失
export type FileSourceStatus = 'ok' | 'updated' | 'missing'

/// 与后端 FileSourceState 结构一致
export interface FileSourceState {
  id: number
  status: FileSourceStatus
  /// 文件夹最新的内部文件数量；普通文件为 0
  childCount: number
}

/// 与后端 ClipItem 结构一致（Rust 侧 serde camelCase）
export interface ClipItem {
  id: number
  content: string
  createdAt: number
}

/// AI 标签建议：kind 标识临时/永久
export interface AiTagSuggestion {
  kind: NoteKind
  id: number
  title: string
  tags: string[]
}

/// AI 分类建议
export interface AiCategorySuggestion {
  kind: NoteKind
  id: number
  title: string
  category: string
}

/// AI 合并建议：同类型的多条便签合并为一条
export interface AiMergeSuggestion {
  kind: NoteKind
  ids: number[]
  reason: string
  mergedContent: string
}

/// AI 建议升华的临时便签
export interface AiPromoteSuggestion {
  id: number
  title: string
  reason: string
}

/// 一次便签整理的全部建议
export interface AiNoteSuggestion {
  tags: AiTagSuggestion[]
  categories: AiCategorySuggestion[]
  merges: AiMergeSuggestion[]
  promote: AiPromoteSuggestion[]
}

/// 应用标签建议的入参
export interface AiTagApplyItem {
  kind: NoteKind
  id: number
  tags: string[]
}

/// 应用分类建议的入参
export interface AiCategoryApplyItem {
  kind: NoteKind
  id: number
  category: string
}

/// AI 文件分组：仅用于展示，不移动/删除文件
export interface AiFileGroup {
  label: string
  fileIds: number[]
}

export interface AiFileGrouping {
  groups: AiFileGroup[]
}

/// 宏动作类型，与后端 actions_json 的 type 字段一致
export type MacroActionType =
  | 'write_note'
  | 'move_file'
  | 'set_clipboard'
  | 'open_url'
  | 'run_command'

/// 单个宏动作；不同 type 使用不同字段
export interface MacroAction {
  type: MacroActionType
  content?: string
  sourcePath?: string
  targetDir?: string
  text?: string
  url?: string
  command?: string
  args?: string[]
}

/// 与后端 Macro 结构一致
export interface Macro {
  id: number
  name: string
  shortcut: string
  actions: MacroAction[]
  enabled: boolean
  createdAt: number
}

/// 局域网分享中的单个文件链接
export interface ShareFileLink {
  id: number
  name: string
  url: string
  used: boolean
  /// 单个文件的过期时间；0 表示永久有效
  expiresAt: number
}

/// 当前分享会话；active 为 false 时不返回
export interface ShareInfo {
  active: boolean
  url: string
  /// 0 表示永久有效
  expiresAt: number
  /// 是否仅可下载一次
  oneTime: boolean
  files: ShareFileLink[]
}

/// 收取服务状态
export interface ReceiveInfo {
  active: boolean
  url: string
  port: number
}

/// 与后端 Settings 结构一致（Rust 侧 serde camelCase）
export interface Settings {
  globalShortcut: string
  theme: Theme
  /// 界面语言
  language: Language
  /// 主题强调色，格式 #RRGGBB
  accentColor: string
  /// 是否随 Windows 登录自动启动
  autoStart: boolean
  clipboardLimit: number
  clipboardAutoPaste: boolean
  aiEnabled: boolean
  aiEndpoint: string
  aiModel: string
  aiApiKey: string
  /// AI 判断临时便签停留时间（手动开启，消耗 Token）
  aiTtlEnabled: boolean
  /// 云端 OCR 开关
  ocrEnabled: boolean
  /// OCR 视觉模型接口地址（OpenAI 兼容）
  ocrEndpoint: string
  ocrModel: string
  ocrApiKey: string
  sharePort: number
  shareTtlMinutes: number
  shareTunnelEnabled: boolean
  shareTunnelUrl: string
  shareOneTime: boolean
  sharePermanent: boolean
  /// 收取：允许同局域网设备通过浏览器发送备忘文本
  receiveEnabled: boolean
  /// 收取服务端口，范围 1024–65535
  receivePort: number
  /// 收取页面是否开启密码保护
  receivePasswordEnabled: boolean
  /// 收取页面访问密码
  receivePassword: string
  /// P2 预留：边缘感应宽度
  edgeSenseWidth: number
  /// P2 预留：边缘触发时序
  edgeTriggerDelayMs: number
  /// 触发区垂直偏移百分比，负数上移，正数下移
  edgeZoneOffsetPercent: number
  /// 主窗口与触发区缩放百分比
  uiScalePercent: number
  /// 本地习惯统计开关，默认关闭
  habitStatsEnabled: boolean
  /// 使用习惯提示开关，默认开启
  habitHintEnabled: boolean
  /// 启动时自动检查更新，默认开启
  updateCheckEnabled: boolean
  /// 自定义功能视图：列表 / 大图标
  actionsViewMode: 'list' | 'grid'
  /// 文件夹拖出方式：zip（打包成压缩包）/ structure（按原结构拖出）
  folderDragMode: 'zip' | 'structure'
}

/// 发现的新版本信息
export interface UpdateInfo {
  version: string
  /// GitHub 发布页地址
  url: string
}

/// 本地数据目录信息
export interface StorageInfo {
  currentPath: string
  defaultPath: string
  isCustom: boolean
}

/// 保存到数据目录 images 子目录的便签图片
export interface SavedImage {
  /// Markdown 中引用的相对路径，如 images/img-xxx.png
  relativePath: string
  fileName: string
}

/// 删除数据范围：仅数据库 / 仅图片 / 全部
export type DeleteDataScope = 'database' | 'images' | 'all'

/// 近 30 天本地习惯摘要（Rust 侧 serde camelCase）
export interface HabitSummary {
  eventCount: number
  topFeature: string | null
  topHour: number | null
  topExportDir: string | null
}
