<script setup lang="ts">
import { computed, onUnmounted, ref, watch } from 'vue'
import { open } from '@tauri-apps/plugin-dialog'
import {
  aiTestConnection,
  clearHabitStats,
  createMacro,
  deleteAppData,
  deleteMacro,
  getHabitSummary,
  getReceiveStatus,
  getStorageInfo,
  listMacros,
  migrateStorage,
  restartApp,
  runMacro,
  saveSetting,
  setAutoStart,
  setMacroEnabled,
  startReceive,
  stopReceive,
  updateMacro,
  updateShortcut,
} from '../../lib/api'
import { t } from '../../lib/i18n'
import type {
  DeleteDataScope,
  HabitSummary,
  Language,
  Macro,
  MacroAction,
  MacroActionType,
  ReceiveInfo,
  StorageInfo,
  Theme,
} from '../../lib/types'
import { useSettingsStore } from '../../stores/settings'
import { useUiStore } from '../../stores/ui'

const uiStore = useUiStore()
const settingsStore = useSettingsStore()

/// 设置分类：把长列表拆成四组，避免所有设置堆在一起
type SettingsCategory = 'general' | 'interaction' | 'features' | 'data'

const settingsCategory = ref<SettingsCategory>('general')
const settingsBody = ref<HTMLElement | null>(null)

/// 分类顺序，用于决定切换时内容向左还是向右滑入
const CATEGORY_ORDER: SettingsCategory[] = [
  'general',
  'interaction',
  'features',
  'data',
]
const slideDirection = ref<'forward' | 'backward'>('forward')

watch(settingsCategory, (next, prev) => {
  const nextIndex = CATEGORY_ORDER.indexOf(next)
  const prevIndex = prev ? CATEGORY_ORDER.indexOf(prev) : nextIndex
  slideDirection.value = nextIndex >= prevIndex ? 'forward' : 'backward'
  settingsBody.value?.scrollTo({ top: 0 })
})

const themeError = ref('')
const accentError = ref('')
const languageError = ref('')

async function selectLanguage(language: Language) {
  if (language === settingsStore.settings.language) {
    return
  }
  const saved = await settingsStore.setLanguage(language)
  languageError.value = saved
    ? ''
    : t('保存语言设置失败，请稍后重试', 'Failed to save language. Please try again.')
}

/// 预设主题色，兼顾浅色与深色主题下的可读性
const accentPresets = [
  { name: '紫罗兰', enName: 'Violet', color: '#6c5ce7' },
  { name: '靛蓝', enName: 'Indigo', color: '#4f46e5' },
  { name: '海蓝', enName: 'Blue', color: '#2563eb' },
  { name: '青碧', enName: 'Teal', color: '#0d9488' },
  { name: '翠绿', enName: 'Green', color: '#16a34a' },
  { name: '琥珀', enName: 'Amber', color: '#d97706' },
  { name: '珊瑚', enName: 'Coral', color: '#ea580c' },
  { name: '玫红', enName: 'Rose', color: '#db2777' },
]

async function selectTheme(theme: Theme) {
  const saved = await settingsStore.setTheme(theme)
  themeError.value = saved
    ? ''
    : t('保存主题设置失败，请稍后重试', 'Failed to save theme. Please try again.')
}

async function selectAccent(color: string) {
  if (color === settingsStore.settings.accentColor) {
    return
  }
  const saved = await settingsStore.setAccentColor(color)
  accentError.value = saved
    ? ''
    : t('保存主题色失败，请稍后重试', 'Failed to save accent color. Please try again.')
}

/* ---------- 开机自启 ---------- */

const savingAutoStart = ref(false)
const autoStartError = ref('')

async function onAutoStartChange(event: Event) {
  const input = event.target as HTMLInputElement
  const next = input.checked
  const current = settingsStore.settings.autoStart
  if (next === current) {
    return
  }

  savingAutoStart.value = true
  try {
    const applied = await setAutoStart(next)
    settingsStore.updateLocal({ autoStart: applied })
    autoStartError.value = ''
  } catch (error) {
    input.checked = current
    autoStartError.value = errorText(
      error,
      t('保存开机自启设置失败', 'Failed to save startup setting'),
    )
  } finally {
    savingAutoStart.value = false
  }
}

/* ---------- 自动检查更新 ---------- */

const savingUpdateCheck = ref(false)
const updateCheckError = ref('')

async function onUpdateCheckChange(event: Event) {
  const input = event.target as HTMLInputElement
  const next = input.checked
  const current = settingsStore.settings.updateCheckEnabled
  if (next === current) {
    return
  }

  savingUpdateCheck.value = true
  try {
    await saveSetting('update_check_enabled', String(next))
    settingsStore.updateLocal({ updateCheckEnabled: next })
    updateCheckError.value = ''
  } catch (error) {
    input.checked = current
    updateCheckError.value = errorText(
      error,
      t('保存更新设置失败', 'Failed to save update setting'),
    )
  } finally {
    savingUpdateCheck.value = false
  }
}

/* ---------- 数据存储目录 ---------- */

const storageInfo = ref<StorageInfo | null>(null)
const storageError = ref('')
const storageBusy = ref(false)
const pendingStoragePath = ref('')
const deleteOldStorage = ref(false)

async function loadStorageInfo() {
  try {
    storageInfo.value = await getStorageInfo()
  } catch (error) {
    storageError.value = errorText(
      error,
      t('读取数据目录失败', 'Failed to load data folder'),
    )
    console.warn('[settings] 读取数据目录失败', error)
  }
}

async function chooseStorageFolder() {
  if (storageBusy.value) {
    return
  }
  storageError.value = ''
  try {
    const picked = await open({
      directory: true,
      multiple: false,
      title: t('选择新的数据目录', 'Choose a new data folder'),
    })
    if (typeof picked === 'string' && picked.trim()) {
      pendingStoragePath.value = picked
      deleteOldStorage.value = false
    }
  } catch (error) {
    storageError.value = errorText(
      error,
      t('打开目录选择器失败', 'Failed to open the folder picker'),
    )
  }
}

function cancelStorageMigration() {
  if (storageBusy.value) {
    return
  }
  pendingStoragePath.value = ''
  deleteOldStorage.value = false
  storageError.value = ''
}

async function confirmStorageMigration() {
  if (storageBusy.value || !pendingStoragePath.value) {
    return
  }
  storageBusy.value = true
  storageError.value = ''
  try {
    await migrateStorage(pendingStoragePath.value, deleteOldStorage.value)
    pendingStoragePath.value = ''
    deleteOldStorage.value = false
    // 迁移成功后由后端异步重启应用，让新目录生效
    await restartApp()
  } catch (error) {
    storageError.value = errorText(
      error,
      t('迁移数据失败', 'Failed to migrate data'),
    )
    console.warn('[settings] 迁移数据失败', error)
  } finally {
    storageBusy.value = false
  }
}

/* ---------- 删除数据 ---------- */

const deleteDialogOpen = ref(false)
const deleteDataConfirm = ref<DeleteDataScope | null>(null)
const deletingData = ref(false)
const deleteDataError = ref('')
const deleteDataNotice = ref('')
/// 删除成功提示自动消失计时器
let deleteDataNoticeTimer = -1

function showDeleteDataNotice(text: string) {
  deleteDataNotice.value = text
  if (deleteDataNoticeTimer !== -1) {
    window.clearTimeout(deleteDataNoticeTimer)
  }
  deleteDataNoticeTimer = window.setTimeout(() => {
    deleteDataNotice.value = ''
    deleteDataNoticeTimer = -1
  }, 3000)
}

function clearDeleteDataNotice() {
  deleteDataNotice.value = ''
  if (deleteDataNoticeTimer !== -1) {
    window.clearTimeout(deleteDataNoticeTimer)
    deleteDataNoticeTimer = -1
  }
}

const deleteConfirmTitle = computed(() => {
  switch (deleteDataConfirm.value) {
    case 'database':
      return t('确认删除数据库？', 'Delete the database?')
    case 'images':
      return t('确认删除全部图片？', 'Delete all images?')
    case 'all':
      return t('确认删除全部数据？', 'Delete all data?')
    default:
      return ''
  }
})

const deleteConfirmHint = computed(() => {
  switch (deleteDataConfirm.value) {
    case 'database':
      return t(
        '将永久删除所有永久便签、文件索引、剪贴板历史、宏、自定义功能与设置，未升华的临时便签也会丢失；应用会自动重启并恢复默认设置。',
        'All permanent notes, file index, clipboard history, macros, custom actions and settings will be permanently deleted, and temporary notes will be lost. The app restarts with default settings.',
      )
    case 'images':
      return t(
        '将永久删除数据目录 images 下的全部图片，正文中的图片引用将失效。',
        'All images under the data folder’s images directory will be permanently deleted, and image references in notes will stop working.',
      )
    case 'all':
      return t(
        '将永久删除数据库与全部图片，未升华的临时便签也会丢失；应用会自动重启并恢复默认设置。',
        'The database and all images will be permanently deleted, and temporary notes will be lost. The app restarts with default settings.',
      )
    default:
      return ''
  }
})

function openDeleteDataDialog() {
  if (deletingData.value) {
    return
  }
  deleteDataError.value = ''
  clearDeleteDataNotice()
  deleteDataConfirm.value = null
  deleteDialogOpen.value = true
}

/// Esc 只操作弹窗（确认步骤返回选择步骤），不触发全局隐藏窗口
function onDeleteDialogKeydown(event: KeyboardEvent) {
  if (!deleteDialogOpen.value || event.key !== 'Escape') {
    return
  }
  event.preventDefault()
  event.stopPropagation()
  if (deletingData.value) {
    return
  }
  if (deleteDataConfirm.value !== null) {
    deleteDataConfirm.value = null
  } else {
    deleteDialogOpen.value = false
  }
}

watch(deleteDialogOpen, (open) => {
  if (open) {
    window.addEventListener('keydown', onDeleteDialogKeydown, true)
  } else {
    window.removeEventListener('keydown', onDeleteDialogKeydown, true)
  }
})

function closeDeleteDataDialog() {
  if (deletingData.value) {
    return
  }
  deleteDialogOpen.value = false
  deleteDataConfirm.value = null
}

async function confirmDeleteData() {
  const scope = deleteDataConfirm.value
  if (!scope || deletingData.value) {
    return
  }
  deletingData.value = true
  deleteDataError.value = ''
  try {
    await deleteAppData(scope)
    deleteDialogOpen.value = false
    deleteDataConfirm.value = null
    if (scope === 'images') {
      showDeleteDataNotice(t('已删除全部便签图片', 'All note images were deleted'))
    } else {
      // 删除数据库或全部数据后由后端异步重启应用
      showDeleteDataNotice(t('正在重启应用…', 'Restarting the app…'))
      await restartApp()
    }
  } catch (error) {
    deleteDialogOpen.value = false
    deleteDataConfirm.value = null
    deleteDataError.value = errorText(
      error,
      t('删除数据失败', 'Failed to delete data'),
    )
    console.warn('[settings] 删除数据失败', error)
  } finally {
    deletingData.value = false
  }
}

/* ---------- 快捷键录制 ---------- */

const recording = ref(false)
const savingShortcut = ref(false)
const shortcutError = ref('')

/// 纯修饰键不构成主键，录制时忽略
const MODIFIER_KEYS = new Set([
  'Control',
  'Alt',
  'Shift',
  'Meta',
  'OS',
  'Super',
  'Win',
  'AltGraph',
  'CapsLock',
])

function errorText(error: unknown, fallback: string): string {
  if (typeof error === 'string' && error.trim()) {
    return error
  }
  if (error instanceof Error && error.message) {
    return error.message
  }
  return fallback
}

/// 主键只接受字母、数字、Space、F1-F12
function resolveMainKey(event: KeyboardEvent): string | null {
  const key = event.key
  if (/^[a-z]$/i.test(key)) {
    return key.toUpperCase()
  }
  if (/^[0-9]$/.test(key)) {
    return key
  }
  if (key === ' ' || key === 'Spacebar') {
    return 'Space'
  }
  if (/^F([1-9]|1[0-2])$/i.test(key)) {
    return key.toUpperCase()
  }
  return null
}

/// 修饰键顺序固定为 Ctrl、Alt、Shift、Super
function buildShortcut(event: KeyboardEvent, mainKey: string): string {
  const parts: string[] = []
  if (event.ctrlKey) {
    parts.push('Ctrl')
  }
  if (event.altKey) {
    parts.push('Alt')
  }
  if (event.shiftKey) {
    parts.push('Shift')
  }
  if (event.metaKey) {
    parts.push('Super')
  }
  parts.push(mainKey)
  return parts.join('+')
}

async function commitShortcut(shortcut: string) {
  if (savingShortcut.value) {
    return
  }
  savingShortcut.value = true
  shortcutError.value = ''
  try {
    await updateShortcut(shortcut)
    settingsStore.updateLocal({ globalShortcut: shortcut })
    stopRecording()
  } catch (error) {
    shortcutError.value = errorText(
      error,
      t(
        '快捷键保存失败，请更换组合后重试',
        'Failed to save shortcut. Try a different combination.',
      ),
    )
    console.warn('[settings] 更新快捷键失败', error)
  } finally {
    savingShortcut.value = false
  }
}

function onRecordKeydown(event: KeyboardEvent) {
  if (!recording.value) {
    return
  }
  // 录制期间吞掉按键，避免触发 Esc 隐藏窗口、Ctrl+Z 撤销等全局行为
  event.preventDefault()
  event.stopPropagation()

  if (savingShortcut.value) {
    return
  }
  if (event.key === 'Escape') {
    stopRecording()
    return
  }
  if (MODIFIER_KEYS.has(event.key)) {
    return
  }

  const mainKey = resolveMainKey(event)
  if (!mainKey) {
    shortcutError.value = t(
      '不支持的按键，请使用字母、数字、Space 或 F1-F12',
      'Unsupported key. Use letters, numbers, Space, or F1-F12.',
    )
    return
  }
  void commitShortcut(buildShortcut(event, mainKey))
}

function startRecording() {
  stopMacroRecording()
  recording.value = true
  shortcutError.value = ''
  window.addEventListener('keydown', onRecordKeydown, true)
}

function stopRecording() {
  recording.value = false
  window.removeEventListener('keydown', onRecordKeydown, true)
}

const shortcutDisplay = computed(() =>
  recording.value
    ? t('请按下新快捷键，Esc 取消', 'Press a new shortcut, Esc to cancel')
    : settingsStore.settings.globalShortcut,
)

/// 打开时刷新宏列表；关闭时退出所有录制，避免残留监听
watch(
  () => uiStore.settingsOpen,
  (open) => {
    if (open) {
      void loadMacros()
      void loadStorageInfo()
    } else {
      stopRecording()
      stopMacroRecording()
    }
  },
)

onUnmounted(() => {
  stopRecording()
  stopMacroRecording()
  clearReceiveStatusRetry()
  if (deleteDataNoticeTimer !== -1) {
    window.clearTimeout(deleteDataNoticeTimer)
    deleteDataNoticeTimer = -1
  }
})

/* ---------- 边缘触发设置 ---------- */

const edgeSenseWidth = ref(settingsStore.settings.edgeSenseWidth)
const edgeTriggerDelayMs = ref(settingsStore.settings.edgeTriggerDelayMs)
const edgeZoneOffsetPercent = ref(settingsStore.settings.edgeZoneOffsetPercent)
const uiScalePercent = ref(settingsStore.settings.uiScalePercent)
const edgeWidthError = ref('')
const edgeDelayError = ref('')
const edgeZoneError = ref('')
const uiScaleError = ref('')
const savingEdgeWidth = ref(false)
const savingEdgeDelay = ref(false)
const savingEdgeZone = ref(false)
const savingUiScale = ref(false)

const edgeZoneOffsetLabel = computed(() => {
  if (edgeZoneOffsetPercent.value === 0) {
    return t('居中', 'Center')
  }
  return edgeZoneOffsetPercent.value < 0
    ? t('上移 {offset}%', '{offset}% up', {
        offset: Math.abs(edgeZoneOffsetPercent.value),
      })
    : t('下移 {offset}%', '{offset}% down', {
        offset: edgeZoneOffsetPercent.value,
      })
})

watch(
  () => settingsStore.settings.edgeSenseWidth,
  (value) => {
    edgeSenseWidth.value = value
  },
)
watch(
  () => settingsStore.settings.edgeTriggerDelayMs,
  (value) => {
    edgeTriggerDelayMs.value = value
  },
)
watch(
  () => settingsStore.settings.edgeZoneOffsetPercent,
  (value) => {
    edgeZoneOffsetPercent.value = value
  },
)
watch(
  () => settingsStore.settings.uiScalePercent,
  (value) => {
    uiScalePercent.value = value
  },
)

function parseEdgeInteger(
  value: unknown,
  min: number,
  max: number,
): number | null {
  if (typeof value === 'string' && value.trim() === '') {
    return null
  }
  const parsed = typeof value === 'number' ? value : Number(value)
  if (!Number.isInteger(parsed) || parsed < min || parsed > max) {
    return null
  }
  return parsed
}

async function commitEdgeSenseWidth() {
  if (savingEdgeWidth.value) {
    return
  }
  const current = settingsStore.settings.edgeSenseWidth
  const next = parseEdgeInteger(edgeSenseWidth.value, 1, 64)
  if (next === null) {
    edgeSenseWidth.value = current
    edgeWidthError.value = t(
      '感应区宽度需为 1 到 64 的整数',
      'Edge zone width must be an integer from 1 to 64',
    )
    return
  }
  if (next === current) {
    edgeSenseWidth.value = current
    edgeWidthError.value = ''
    return
  }

  savingEdgeWidth.value = true
  try {
    await saveSetting('edge_sense_width', String(next))
    settingsStore.updateLocal({ edgeSenseWidth: next })
    edgeSenseWidth.value = next
    edgeWidthError.value = ''
  } catch (error) {
    edgeSenseWidth.value = current
    edgeWidthError.value = errorText(
      error,
      t('保存感应区宽度失败', 'Failed to save edge zone width'),
    )
    console.warn('[settings] 保存感应区宽度失败', error)
  } finally {
    savingEdgeWidth.value = false
  }
}

async function commitEdgeTriggerDelayMs() {
  if (savingEdgeDelay.value) {
    return
  }
  const current = settingsStore.settings.edgeTriggerDelayMs
  const next = parseEdgeInteger(edgeTriggerDelayMs.value, 0, 2000)
  if (next === null) {
    edgeTriggerDelayMs.value = current
    edgeDelayError.value = t(
      '触发延迟需为 0 到 2000 的整数',
      'Trigger delay must be an integer from 0 to 2000',
    )
    return
  }
  if (next === current) {
    edgeTriggerDelayMs.value = current
    edgeDelayError.value = ''
    return
  }

  savingEdgeDelay.value = true
  try {
    await saveSetting('edge_trigger_delay_ms', String(next))
    settingsStore.updateLocal({ edgeTriggerDelayMs: next })
    edgeTriggerDelayMs.value = next
    edgeDelayError.value = ''
  } catch (error) {
    edgeTriggerDelayMs.value = current
    edgeDelayError.value = errorText(
      error,
      t('保存触发延迟失败', 'Failed to save trigger delay'),
    )
    console.warn('[settings] 保存触发延迟失败', error)
  } finally {
    savingEdgeDelay.value = false
  }
}

async function commitEdgeZoneOffset() {
  if (savingEdgeZone.value) {
    return
  }
  const current = settingsStore.settings.edgeZoneOffsetPercent
  const next = parseEdgeInteger(edgeZoneOffsetPercent.value, -40, 40)
  if (next === null) {
    edgeZoneOffsetPercent.value = current
    edgeZoneError.value = t(
      '触发区位置需为 -40 到 40 的整数',
      'Trigger position must be an integer from -40 to 40',
    )
    return
  }
  if (next === current) {
    edgeZoneOffsetPercent.value = current
    edgeZoneError.value = ''
    return
  }

  savingEdgeZone.value = true
  try {
    await saveSetting('edge_zone_offset_percent', String(next))
    settingsStore.updateLocal({ edgeZoneOffsetPercent: next })
    edgeZoneOffsetPercent.value = next
    edgeZoneError.value = ''
  } catch (error) {
    edgeZoneOffsetPercent.value = current
    edgeZoneError.value = errorText(
      error,
      t('保存触发区位置失败', 'Failed to save trigger position'),
    )
    console.warn('[settings] 保存触发区位置失败', error)
  } finally {
    savingEdgeZone.value = false
  }
}

async function commitUiScale() {
  if (savingUiScale.value) {
    return
  }
  const current = settingsStore.settings.uiScalePercent
  const next = parseEdgeInteger(uiScalePercent.value, 80, 140)
  if (next === null) {
    uiScalePercent.value = current
    uiScaleError.value = t(
      '界面缩放需为 80 到 140 的整数',
      'UI scale must be an integer from 80 to 140',
    )
    return
  }
  if (next === current) {
    uiScalePercent.value = current
    uiScaleError.value = ''
    return
  }

  savingUiScale.value = true
  try {
    await saveSetting('ui_scale_percent', String(next))
    settingsStore.updateLocal({ uiScalePercent: next })
    uiScalePercent.value = next
    uiScaleError.value = ''
  } catch (error) {
    uiScalePercent.value = current
    uiScaleError.value = errorText(
      error,
      t('保存界面缩放失败', 'Failed to save UI scale'),
    )
    console.warn('[settings] 保存界面缩放失败', error)
  } finally {
    savingUiScale.value = false
  }
}

/* ---------- 剪贴板设置 ---------- */

const clipboardLimit = ref(settingsStore.settings.clipboardLimit)
const clipboardError = ref('')
const savingLimit = ref(false)
const savingAutoPaste = ref(false)

watch(
  () => settingsStore.settings.clipboardLimit,
  (value) => {
    clipboardLimit.value = value
  },
)

function parseLimit(value: unknown): number | null {
  const parsed = typeof value === 'number' ? value : Number(value)
  if (!Number.isInteger(parsed) || parsed < 10 || parsed > 1000) {
    return null
  }
  return parsed
}

async function commitClipboardLimit() {
  if (savingLimit.value) {
    return
  }
  const current = settingsStore.settings.clipboardLimit
  const next = parseLimit(clipboardLimit.value)
  if (next === null) {
    clipboardLimit.value = current
    clipboardError.value = t(
      '剪贴板保留条数需为 10 到 1000 的整数',
      'Clipboard history limit must be an integer from 10 to 1000',
    )
    return
  }
  if (next === current) {
    clipboardLimit.value = current
    clipboardError.value = ''
    return
  }

  savingLimit.value = true
  try {
    await saveSetting('clipboard_limit', String(next))
    settingsStore.updateLocal({ clipboardLimit: next })
    clipboardLimit.value = next
    clipboardError.value = ''
  } catch (error) {
    clipboardLimit.value = current
    clipboardError.value = errorText(
      error,
      t('保存剪贴板保留条数失败', 'Failed to save clipboard limit'),
    )
    console.warn('[settings] 保存剪贴板保留条数失败', error)
  } finally {
    savingLimit.value = false
  }
}

/* ---------- AI 设置 ---------- */

const aiEndpoint = ref(settingsStore.settings.aiEndpoint)
const aiModel = ref(settingsStore.settings.aiModel)
const aiApiKey = ref(settingsStore.settings.aiApiKey)
const aiError = ref('')
const aiStatus = ref('')
const savingAi = ref(false)
const testingAi = ref(false)

watch(
  () => settingsStore.settings.aiEndpoint,
  (value) => {
    aiEndpoint.value = value
  },
)
watch(
  () => settingsStore.settings.aiModel,
  (value) => {
    aiModel.value = value
  },
)
watch(
  () => settingsStore.settings.aiApiKey,
  (value) => {
    aiApiKey.value = value
  },
)

async function saveAiText(
  key: 'ai_endpoint' | 'ai_model' | 'ai_api_key',
  value: string,
  field: 'aiEndpoint' | 'aiModel' | 'aiApiKey',
): Promise<boolean> {
  const trimmed = value.trim()
  if (trimmed === settingsStore.settings[field]) {
    return true
  }
  savingAi.value = true
  try {
    await saveSetting(key, trimmed)
    if (field === 'aiEndpoint') {
      settingsStore.updateLocal({ aiEndpoint: trimmed })
    } else if (field === 'aiModel') {
      settingsStore.updateLocal({ aiModel: trimmed })
    } else {
      settingsStore.updateLocal({ aiApiKey: trimmed })
    }
    aiError.value = ''
    aiStatus.value = ''
    return true
  } catch (error) {
    aiError.value = errorText(
      error,
      t('保存 AI 设置失败', 'Failed to save AI settings'),
    )
    console.warn('[settings] 保存 AI 设置失败', error)
    return false
  } finally {
    savingAi.value = false
  }
}

function commitAiEndpoint() {
  void saveAiText('ai_endpoint', aiEndpoint.value, 'aiEndpoint')
}

function commitAiModel() {
  void saveAiText('ai_model', aiModel.value, 'aiModel')
}

function commitAiApiKey() {
  void saveAiText('ai_api_key', aiApiKey.value, 'aiApiKey')
}

async function onAiEnabledChange(event: Event) {
  const input = event.target as HTMLInputElement
  const next = input.checked
  const current = settingsStore.settings.aiEnabled
  if (next === current) {
    return
  }

  savingAi.value = true
  try {
    await saveSetting('ai_enabled', next ? 'true' : 'false')
    settingsStore.updateLocal({ aiEnabled: next })
    aiError.value = ''
    aiStatus.value = ''
  } catch (error) {
    input.checked = current
    aiError.value = errorText(
      error,
      t('保存 AI 开关失败', 'Failed to save AI toggle'),
    )
    console.warn('[settings] 保存 AI 开关失败', error)
  } finally {
    savingAi.value = false
  }
}

/// 切换 AI 停留时间推荐（手动开启，消耗 Token）
async function onAiTtlChange(event: Event) {
  const input = event.target as HTMLInputElement
  const next = input.checked
  const current = settingsStore.settings.aiTtlEnabled
  if (next === current) {
    return
  }

  savingAi.value = true
  try {
    await saveSetting('ai_ttl_enabled', next ? 'true' : 'false')
    settingsStore.updateLocal({ aiTtlEnabled: next })
    aiError.value = ''
  } catch (error) {
    input.checked = current
    aiError.value = errorText(
      error,
      t(
        '保存停留时间推荐开关失败',
        'Failed to save TTL suggestion toggle',
      ),
    )
    console.warn('[settings] 保存停留时间推荐开关失败', error)
  } finally {
    savingAi.value = false
  }
}

/* ---------- 文件夹拖出 ---------- */

const savingFolderDrag = ref(false)
const folderDragError = ref('')

/// 勾选时文件夹拖出打包为 zip，取消时按原目录结构拖出
async function onFolderDragZipChange(event: Event) {
  const input = event.target as HTMLInputElement
  const next = input.checked ? 'zip' : 'structure'
  if (next === settingsStore.settings.folderDragMode) {
    return
  }

  savingFolderDrag.value = true
  try {
    await saveSetting('folder_drag_mode', next)
    settingsStore.updateLocal({ folderDragMode: next })
    folderDragError.value = ''
  } catch (error) {
    input.checked = settingsStore.settings.folderDragMode === 'zip'
    folderDragError.value = errorText(
      error,
      t('保存文件夹拖出方式失败', 'Failed to save folder drag mode'),
    )
  } finally {
    savingFolderDrag.value = false
  }
}

/// 先落盘当前输入，再用最新配置测试连接
async function testAiConnection() {
  if (testingAi.value) {
    return
  }
  aiError.value = ''
  aiStatus.value = ''

  const saved =
    (await saveAiText('ai_endpoint', aiEndpoint.value, 'aiEndpoint')) &&
    (await saveAiText('ai_model', aiModel.value, 'aiModel')) &&
    (await saveAiText('ai_api_key', aiApiKey.value, 'aiApiKey'))
  if (!saved) {
    return
  }

  testingAi.value = true
  try {
    const reply = await aiTestConnection()
    aiStatus.value = t('连接成功：{reply}', 'Connected: {reply}', {
      reply,
    })
  } catch (error) {
    aiError.value = errorText(
      error,
      t('AI 连接测试失败', 'AI connection test failed'),
    )
    console.warn('[settings] AI 连接测试失败', error)
  } finally {
    testingAi.value = false
  }
}

/* ---------- OCR 设置 ---------- */

const ocrEndpoint = ref(settingsStore.settings.ocrEndpoint)
const ocrModel = ref(settingsStore.settings.ocrModel)
const ocrApiKey = ref(settingsStore.settings.ocrApiKey)
const ocrError = ref('')
const savingOcr = ref(false)

watch(
  () => settingsStore.settings.ocrEndpoint,
  (value) => {
    ocrEndpoint.value = value
  },
)
watch(
  () => settingsStore.settings.ocrModel,
  (value) => {
    ocrModel.value = value
  },
)
watch(
  () => settingsStore.settings.ocrApiKey,
  (value) => {
    ocrApiKey.value = value
  },
)

async function saveOcrText(
  key: 'ocr_endpoint' | 'ocr_model' | 'ocr_api_key',
  value: string,
  field: 'ocrEndpoint' | 'ocrModel' | 'ocrApiKey',
): Promise<void> {
  const trimmed = value.trim()
  if (trimmed === settingsStore.settings[field]) {
    return
  }
  savingOcr.value = true
  try {
    await saveSetting(key, trimmed)
    if (field === 'ocrEndpoint') {
      settingsStore.updateLocal({ ocrEndpoint: trimmed })
    } else if (field === 'ocrModel') {
      settingsStore.updateLocal({ ocrModel: trimmed })
    } else {
      settingsStore.updateLocal({ ocrApiKey: trimmed })
    }
    ocrError.value = ''
  } catch (error) {
    ocrError.value = errorText(
      error,
      t('保存 OCR 设置失败', 'Failed to save OCR settings'),
    )
    console.warn('[settings] 保存 OCR 设置失败', error)
  } finally {
    savingOcr.value = false
  }
}

function commitOcrEndpoint() {
  void saveOcrText('ocr_endpoint', ocrEndpoint.value, 'ocrEndpoint')
}

function commitOcrModel() {
  void saveOcrText('ocr_model', ocrModel.value, 'ocrModel')
}

function commitOcrApiKey() {
  void saveOcrText('ocr_api_key', ocrApiKey.value, 'ocrApiKey')
}

async function onOcrEnabledChange(event: Event) {
  const input = event.target as HTMLInputElement
  const next = input.checked
  const current = settingsStore.settings.ocrEnabled
  if (next === current) {
    return
  }

  savingOcr.value = true
  try {
    await saveSetting('ocr_enabled', next ? 'true' : 'false')
    settingsStore.updateLocal({ ocrEnabled: next })
    ocrError.value = ''
  } catch (error) {
    input.checked = current
    ocrError.value = errorText(
      error,
      t('保存 OCR 开关失败', 'Failed to save OCR toggle'),
    )
    console.warn('[settings] 保存 OCR 开关失败', error)
  } finally {
    savingOcr.value = false
  }
}

async function onAutoPasteChange(event: Event) {
  const input = event.target as HTMLInputElement
  const next = input.checked
  const current = settingsStore.settings.clipboardAutoPaste
  if (next === current) {
    return
  }

  savingAutoPaste.value = true
  try {
    await saveSetting('clipboard_auto_paste', next ? 'true' : 'false')
    settingsStore.updateLocal({ clipboardAutoPaste: next })
    clipboardError.value = ''
  } catch (error) {
    input.checked = current
    clipboardError.value = errorText(
      error,
      t('保存自动粘贴设置失败', 'Failed to save auto-paste setting'),
    )
    console.warn('[settings] 保存自动粘贴设置失败', error)
  } finally {
    savingAutoPaste.value = false
  }
}

/* ---------- 自定义宏 ---------- */

interface MacroActionDraft {
  type: MacroActionType
  content: string
  sourcePath: string
  targetDir: string
  text: string
  url: string
  command: string
  argsText: string
}

interface MacroDraft {
  id: number | null
  name: string
  shortcut: string
  actions: MacroActionDraft[]
  enabled: boolean
}

const macros = ref<Macro[]>([])
const macrosError = ref('')
const macrosLoading = ref(false)
const macroDraft = ref<MacroDraft | null>(null)
const macroSaving = ref(false)
const macroRunningId = ref<number | null>(null)
const pendingDeleteMacroId = ref<number | null>(null)
const recordingMacro = ref(false)

async function loadMacros() {
  macrosLoading.value = true
  try {
    macros.value = await listMacros()
  } catch (error) {
    macrosError.value = errorText(
      error,
      t('读取宏列表失败', 'Failed to load macros'),
    )
    console.warn('[settings] 读取宏列表失败', error)
  } finally {
    macrosLoading.value = false
  }
}

function toDraft(macro: Macro): MacroDraft {
  return {
    id: macro.id,
    name: macro.name,
    shortcut: macro.shortcut,
    enabled: macro.enabled,
    actions: macro.actions.map((action) => ({
      type: action.type,
      content: action.content ?? '',
      sourcePath: action.sourcePath ?? '',
      targetDir: action.targetDir ?? '',
      text: action.text ?? '',
      url: action.url ?? '',
      command: action.command ?? '',
      argsText: (action.args ?? []).join('\n'),
    })),
  }
}

function emptyAction(type: MacroActionType): MacroActionDraft {
  return {
    type,
    content: '',
    sourcePath: '',
    targetDir: '',
    text: '',
    url: '',
    command: '',
    argsText: '',
  }
}

function toAction(draft: MacroActionDraft): MacroAction {
  switch (draft.type) {
    case 'write_note':
      return { type: 'write_note', content: draft.content }
    case 'move_file':
      return {
        type: 'move_file',
        sourcePath: draft.sourcePath,
        targetDir: draft.targetDir,
      }
    case 'set_clipboard':
      return { type: 'set_clipboard', text: draft.text }
    case 'open_url':
      return { type: 'open_url', url: draft.url }
    case 'run_command':
      return {
        type: 'run_command',
        command: draft.command,
        args: draft.argsText
          .split('\n')
          .map((arg) => arg.trim())
          .filter(Boolean),
      }
  }
}

function startCreateMacro() {
  stopRecording()
  stopMacroRecording()
  macrosError.value = ''
  pendingDeleteMacroId.value = null
  macroDraft.value = {
    id: null,
    name: '',
    shortcut: '',
    actions: [],
    enabled: true,
  }
}

function startEditMacro(macro: Macro) {
  stopRecording()
  stopMacroRecording()
  macrosError.value = ''
  pendingDeleteMacroId.value = null
  macroDraft.value = toDraft(macro)
}

function cancelMacroEdit() {
  stopMacroRecording()
  macroDraft.value = null
  macrosError.value = ''
}

function addMacroAction(type: MacroActionType) {
  macroDraft.value?.actions.push(emptyAction(type))
}

function onAddActionType(event: Event) {
  const select = event.target as HTMLSelectElement
  const type = select.value as MacroActionType | ''
  select.value = ''
  if (!type || !macroDraft.value) {
    return
  }
  addMacroAction(type)
}

function removeMacroAction(index: number) {
  macroDraft.value?.actions.splice(index, 1)
}

function onMacroRecordKeydown(event: KeyboardEvent) {
  if (!recordingMacro.value) {
    return
  }
  // 录制期间吞掉按键，避免触发 Esc 隐藏窗口等全局行为
  event.preventDefault()
  event.stopPropagation()

  if (event.key === 'Escape') {
    stopMacroRecording()
    return
  }
  if (MODIFIER_KEYS.has(event.key)) {
    return
  }

  const mainKey = resolveMainKey(event)
  if (!mainKey) {
    macrosError.value = t(
      '不支持的按键，请使用字母、数字、Space 或 F1-F12',
      'Unsupported key. Use letters, numbers, Space, or F1-F12.',
    )
    return
  }
  if (macroDraft.value) {
    macroDraft.value.shortcut = buildShortcut(event, mainKey)
  }
  stopMacroRecording()
}

function startMacroRecording() {
  stopRecording()
  recordingMacro.value = true
  macrosError.value = ''
  window.addEventListener('keydown', onMacroRecordKeydown, true)
}

function stopMacroRecording() {
  recordingMacro.value = false
  window.removeEventListener('keydown', onMacroRecordKeydown, true)
}

async function saveMacro() {
  const draft = macroDraft.value
  if (!draft || macroSaving.value) {
    return
  }
  macrosError.value = ''

  if (!draft.name.trim()) {
    macrosError.value = t('请填写宏名称', 'Enter a macro name')
    return
  }
  if (!draft.shortcut.trim()) {
    macrosError.value = t('请录制快捷键', 'Record a shortcut')
    return
  }
  if (draft.actions.length === 0) {
    macrosError.value = t('请至少添加一个动作', 'Add at least one action')
    return
  }

  const actions = draft.actions.map(toAction)
  macroSaving.value = true
  try {
    if (draft.id === null) {
      await createMacro(draft.name, draft.shortcut, actions)
    } else {
      await updateMacro(
        draft.id,
        draft.name,
        draft.shortcut,
        actions,
        draft.enabled,
      )
    }
    macroDraft.value = null
    await loadMacros()
  } catch (error) {
    macrosError.value = errorText(
      error,
      t('保存宏失败', 'Failed to save macro'),
    )
    console.warn('[settings] 保存宏失败', error)
  } finally {
    macroSaving.value = false
  }
}

async function toggleMacroEnabled(macro: Macro) {
  const next = !macro.enabled
  try {
    await setMacroEnabled(macro.id, next)
    macro.enabled = next
    macrosError.value = ''
  } catch (error) {
    macrosError.value = errorText(
      error,
      t('更新宏状态失败', 'Failed to update macro status'),
    )
    console.warn('[settings] 更新宏状态失败', error)
  }
}

async function runMacroNow(macro: Macro) {
  if (macroRunningId.value !== null) {
    return
  }
  macroRunningId.value = macro.id
  macrosError.value = ''
  try {
    await runMacro(macro.id)
  } catch (error) {
    macrosError.value = errorText(
      error,
      t('执行宏失败', 'Failed to run macro'),
    )
    console.warn('[settings] 执行宏失败', error)
  } finally {
    macroRunningId.value = null
  }
}

async function confirmDeleteMacro(id: number) {
  try {
    await deleteMacro(id)
    pendingDeleteMacroId.value = null
    if (macroDraft.value?.id === id) {
      macroDraft.value = null
    }
    await loadMacros()
  } catch (error) {
    macrosError.value = errorText(
      error,
      t('删除宏失败', 'Failed to delete macro'),
    )
    console.warn('[settings] 删除宏失败', error)
  }
}

/* ---------- 局域网共享设置 ---------- */

const sharePort = ref(String(settingsStore.settings.sharePort))
const shareTtl = ref(String(settingsStore.settings.shareTtlMinutes))
const shareTunnelUrl = ref(settingsStore.settings.shareTunnelUrl)
const shareSettingsError = ref('')
const savingShare = ref(false)

watch(
  () => settingsStore.settings.sharePort,
  (value) => {
    sharePort.value = String(value)
  },
)
watch(
  () => settingsStore.settings.shareTtlMinutes,
  (value) => {
    shareTtl.value = String(value)
  },
)
watch(
  () => settingsStore.settings.shareTunnelUrl,
  (value) => {
    shareTunnelUrl.value = value
  },
)

async function persistShareSetting(
  key:
    | 'share_port'
    | 'share_ttl_minutes'
    | 'share_tunnel_enabled'
    | 'share_tunnel_url'
    | 'share_one_time'
    | 'share_permanent',
  value: string,
  apply: () => void,
  label: string,
): Promise<boolean> {
  savingShare.value = true
  try {
    await saveSetting(key, value)
    apply()
    shareSettingsError.value = ''
    return true
  } catch (error) {
    shareSettingsError.value = errorText(error, label)
    console.warn(`[settings] ${label}`, error)
    return false
  } finally {
    savingShare.value = false
  }
}

async function commitSharePort() {
  const parsed = Number.parseInt(sharePort.value, 10)
  if (!Number.isInteger(parsed) || parsed < 1024 || parsed > 65535) {
    shareSettingsError.value = t(
      '端口需为 1024-65535 的整数',
      'Port must be an integer from 1024 to 65535',
    )
    sharePort.value = String(settingsStore.settings.sharePort)
    return
  }
  sharePort.value = String(parsed)
  if (parsed === settingsStore.settings.sharePort) {
    return
  }
  await persistShareSetting(
    'share_port',
    String(parsed),
    () => settingsStore.updateLocal({ sharePort: parsed }),
    t('保存分享端口失败', 'Failed to save share port'),
  )
}

async function commitShareTtl() {
  const parsed = Number.parseInt(shareTtl.value, 10)
  if (!Number.isInteger(parsed) || parsed < 1 || parsed > 1440) {
    shareSettingsError.value = t(
      '有效期需为 1-1440 分钟',
      'Expiry must be from 1 to 1440 minutes',
    )
    shareTtl.value = String(settingsStore.settings.shareTtlMinutes)
    return
  }
  shareTtl.value = String(parsed)
  if (parsed === settingsStore.settings.shareTtlMinutes) {
    return
  }
  await persistShareSetting(
    'share_ttl_minutes',
    String(parsed),
    () => settingsStore.updateLocal({ shareTtlMinutes: parsed }),
    t('保存分享有效期失败', 'Failed to save share expiry'),
  )
}

async function onShareOneTimeChange(event: Event) {
  const input = event.target as HTMLInputElement
  const next = input.checked
  const current = settingsStore.settings.shareOneTime
  if (next === current) {
    return
  }
  const saved = await persistShareSetting(
    'share_one_time',
    next ? 'true' : 'false',
    () => settingsStore.updateLocal({ shareOneTime: next }),
    t('保存“仅可下载一次”开关失败', 'Failed to save the "download once" toggle'),
  )
  if (!saved) {
    input.checked = current
  }
}

async function onSharePermanentChange(event: Event) {
  const input = event.target as HTMLInputElement
  const next = input.checked
  const current = settingsStore.settings.sharePermanent
  if (next === current) {
    return
  }
  const saved = await persistShareSetting(
    'share_permanent',
    next ? 'true' : 'false',
    () => settingsStore.updateLocal({ sharePermanent: next }),
    t('保存“永久有效”开关失败', 'Failed to save the "never expires" toggle'),
  )
  if (!saved) {
    input.checked = current
  }
}

async function onShareTunnelChange(event: Event) {
  const input = event.target as HTMLInputElement
  const next = input.checked
  const current = settingsStore.settings.shareTunnelEnabled
  if (next === current) {
    return
  }
  const saved = await persistShareSetting(
    'share_tunnel_enabled',
    next ? 'true' : 'false',
    () => settingsStore.updateLocal({ shareTunnelEnabled: next }),
    t('保存公网隧道开关失败', 'Failed to save public tunnel toggle'),
  )
  if (!saved) {
    input.checked = current
  }
}

async function commitShareTunnelUrl() {
  // 去掉末尾斜杠，避免生成 //s/ 这类重复分隔符
  const trimmed = shareTunnelUrl.value.trim().replace(/\/+$/, '')
  if (trimmed === settingsStore.settings.shareTunnelUrl) {
    shareTunnelUrl.value = trimmed
    return
  }
  const saved = await persistShareSetting(
    'share_tunnel_url',
    trimmed,
    () => settingsStore.updateLocal({ shareTunnelUrl: trimmed }),
    t('保存公网地址失败', 'Failed to save public address'),
  )
  shareTunnelUrl.value = saved ? trimmed : settingsStore.settings.shareTunnelUrl
}

/* ---------- 收取 ---------- */

const receiveInfo = ref<ReceiveInfo | null>(null)
const receiveSettingsError = ref('')
const savingReceive = ref(false)
const receivePort = ref(String(settingsStore.settings.receivePort))
const receivePassword = ref(settingsStore.settings.receivePassword)
const savingReceivePassword = ref(false)
const receivePasswordInputEl = ref<HTMLInputElement | null>(null)

watch(
  () => settingsStore.settings.receivePort,
  (value) => {
    receivePort.value = String(value)
  },
)
watch(
  () => settingsStore.settings.receivePassword,
  (value) => {
    receivePassword.value = value
  },
)

/// 切换收取密码保护；开启前要求已填写密码
async function onReceivePasswordEnabledChange(event: Event) {
  const input = event.target as HTMLInputElement
  const next = input.checked
  const current = settingsStore.settings.receivePasswordEnabled
  if (next === current) {
    return
  }
  if (next) {
    // 输入框失焦保存与开关点击可能同时发生，先确保密码已落库再开启
    if (receivePassword.value !== settingsStore.settings.receivePassword) {
      const saved = await commitReceivePassword()
      if (!saved) {
        input.checked = false
        return
      }
    }
    if (settingsStore.settings.receivePassword.trim() === '') {
      input.checked = false
      receiveSettingsError.value = t(
        '请先填写访问密码',
        'Set an access password first',
      )
      receivePasswordInputEl.value?.focus()
      return
    }
  }

  savingReceivePassword.value = true
  receiveSettingsError.value = ''
  try {
    await saveSetting('receive_password_enabled', next ? 'true' : 'false')
    settingsStore.updateLocal({ receivePasswordEnabled: next })
  } catch (error) {
    input.checked = current
    receiveSettingsError.value = errorText(
      error,
      t('切换密码保护失败', 'Failed to toggle password protection'),
    )
    console.warn('[settings] 切换收取密码保护失败', error)
  } finally {
    savingReceivePassword.value = false
  }
}

/// 保存收取访问密码；修改后立即生效，无需重启服务
async function commitReceivePassword(): Promise<boolean> {
  const value = receivePassword.value
  if (value === settingsStore.settings.receivePassword) {
    return true
  }
  if (Array.from(value).length > 128) {
    receiveSettingsError.value = t(
      '密码长度不能超过 128 个字符',
      'Password cannot exceed 128 characters',
    )
    receivePassword.value = settingsStore.settings.receivePassword
    return false
  }
  if (
    value.trim() === '' &&
    settingsStore.settings.receivePasswordEnabled
  ) {
    receiveSettingsError.value = t(
      '密码保护开启时密码不能为空',
      'Password cannot be empty while protection is on',
    )
    receivePassword.value = settingsStore.settings.receivePassword
    return false
  }

  savingReceivePassword.value = true
  receiveSettingsError.value = ''
  try {
    await saveSetting('receive_password', value)
    settingsStore.updateLocal({ receivePassword: value })
    return true
  } catch (error) {
    receivePassword.value = settingsStore.settings.receivePassword
    receiveSettingsError.value = errorText(
      error,
      t('保存收取密码失败', 'Failed to save receive password'),
    )
    console.warn('[settings] 保存收取密码失败', error)
    return false
  } finally {
    savingReceivePassword.value = false
  }
}

/// 保存收取端口；服务开启中时自动重启以应用新端口
async function commitReceivePort() {
  const parsed = Number.parseInt(receivePort.value, 10)
  if (!Number.isInteger(parsed) || parsed < 1024 || parsed > 65535) {
    receiveSettingsError.value = t(
      '端口需为 1024-65535 的整数',
      'Port must be an integer from 1024 to 65535',
    )
    receivePort.value = String(settingsStore.settings.receivePort)
    return
  }
  receivePort.value = String(parsed)
  if (parsed === settingsStore.settings.receivePort) {
    return
  }

  clearReceiveStatusRetry()
  receiveStatusRetries = 0
  savingReceive.value = true
  receiveSettingsError.value = ''
  try {
    await saveSetting('receive_port', String(parsed))
    settingsStore.updateLocal({ receivePort: parsed })
    if (settingsStore.settings.receiveEnabled) {
      // 端口变更需要重启收取服务才能生效
      await stopReceive()
      receiveInfo.value = null
      try {
        receiveInfo.value = await startReceive()
      } catch (error) {
        receiveSettingsError.value = errorText(
          error,
          t('启动收取服务失败', 'Failed to start receiving'),
        )
        console.warn('[settings] 重启收取服务失败', error)
      }
    }
  } catch (error) {
    receivePort.value = String(settingsStore.settings.receivePort)
    receiveSettingsError.value = errorText(
      error,
      t('保存收取端口失败', 'Failed to save receive port'),
    )
    console.warn('[settings] 保存收取端口失败', error)
  } finally {
    savingReceive.value = false
  }
}

/// 收取状态轮询参数：应用启动时服务可能尚未绑定完成，未激活时短间隔重试
const RECEIVE_STATUS_RETRY_MS = 400
const RECEIVE_STATUS_MAX_RETRIES = 8
let receiveStatusTimer = -1
let receiveStatusRetries = 0

function clearReceiveStatusRetry() {
  if (receiveStatusTimer !== -1) {
    window.clearTimeout(receiveStatusTimer)
    receiveStatusTimer = -1
  }
}

/// 读取收取服务状态；未激活时自动重试，避免启动竞态误显示「端口被占用」
async function refreshReceiveStatus() {
  clearReceiveStatusRetry()
  if (!settingsStore.settings.receiveEnabled) {
    receiveInfo.value = null
    receiveStatusRetries = 0
    return
  }
  try {
    const info = await getReceiveStatus()
    receiveInfo.value = info
    if (info.active) {
      receiveStatusRetries = 0
      return
    }
    if (receiveStatusRetries < RECEIVE_STATUS_MAX_RETRIES) {
      receiveStatusRetries += 1
      receiveStatusTimer = window.setTimeout(() => {
        receiveStatusTimer = -1
        void refreshReceiveStatus()
      }, RECEIVE_STATUS_RETRY_MS)
    }
  } catch (error) {
    console.warn('[settings] 读取收取状态失败', error)
  }
}

/// 开启收取或设置加载后同步服务状态
watch(
  () => settingsStore.settings.receiveEnabled,
  () => {
    receiveStatusRetries = 0
    void refreshReceiveStatus()
  },
  { immediate: true },
)

/// 打开设置面板时重新读取一次，确保显示的是当前服务状态
watch(
  () => uiStore.settingsOpen,
  (open) => {
    if (open) {
      receiveStatusRetries = 0
      void refreshReceiveStatus()
    } else {
      clearReceiveStatusRetry()
    }
  },
)

async function onReceiveChange(event: Event) {
  const input = event.target as HTMLInputElement
  const next = input.checked
  const current = settingsStore.settings.receiveEnabled
  if (next === current) {
    return
  }

  clearReceiveStatusRetry()
  receiveStatusRetries = 0
  savingReceive.value = true
  receiveSettingsError.value = ''
  try {
    await saveSetting('receive_enabled', next ? 'true' : 'false')
    settingsStore.updateLocal({ receiveEnabled: next })
    if (next) {
      receiveInfo.value = await startReceive()
    } else {
      await stopReceive()
      receiveInfo.value = null
    }
  } catch (error) {
    input.checked = current
    receiveSettingsError.value = errorText(
      error,
      t('切换收取开关失败', 'Failed to toggle receiving'),
    )
    console.warn('[settings] 切换收取失败', error)
  } finally {
    savingReceive.value = false
  }
}

/// 输入框获得焦点时全选，方便直接复制访问地址
function selectReceiveUrl(event: FocusEvent) {
  ;(event.target as HTMLInputElement).select()
}

/* ---------- 使用习惯 ---------- */

const FEATURE_LABELS: Record<string, [string, string]> = {
  notes: ['备忘', 'Notes'],
  files: ['文件', 'Files'],
  clipboard: ['剪贴板', 'Clipboard'],
  actions: ['自定义功能', 'Custom actions'],
}

const habitSummary = ref<HabitSummary | null>(null)
const habitError = ref('')
const habitLoading = ref(false)
const savingHabitStats = ref(false)
const savingHabitHint = ref(false)
const confirmingClearHabit = ref(false)
const clearingHabit = ref(false)

const topFeatureLabel = computed(() => {
  const feature = habitSummary.value?.topFeature
  if (!feature) {
    return t('暂无', 'None')
  }
  const label = FEATURE_LABELS[feature]
  return label ? t(label[0], label[1]) : feature
})

const topHourLabel = computed(() => {
  const hour = habitSummary.value?.topHour
  if (hour === null || hour === undefined) {
    return t('暂无', 'None')
  }
  return `${String(hour).padStart(2, '0')}:00`
})

async function loadHabitSummary() {
  if (!settingsStore.settings.habitStatsEnabled) {
    habitSummary.value = null
    return
  }
  habitLoading.value = true
  try {
    habitSummary.value = await getHabitSummary()
    habitError.value = ''
  } catch (error) {
    habitError.value = errorText(
      error,
      t('读取习惯统计失败', 'Failed to load usage habits'),
    )
    console.warn('[settings] 读取习惯统计失败', error)
  } finally {
    habitLoading.value = false
  }
}

/// 打开设置或统计开关变化时刷新摘要，关闭时收起内联确认
watch(
  () => [uiStore.settingsOpen, settingsStore.settings.habitStatsEnabled] as const,
  ([open, enabled]) => {
    if (!open) {
      confirmingClearHabit.value = false
      return
    }
    if (enabled) {
      void loadHabitSummary()
    } else {
      habitSummary.value = null
      habitError.value = ''
    }
  },
)

async function onHabitStatsChange(event: Event) {
  const input = event.target as HTMLInputElement
  const next = input.checked
  const current = settingsStore.settings.habitStatsEnabled
  if (next === current) {
    return
  }

  savingHabitStats.value = true
  try {
    await saveSetting('habit_stats_enabled', String(next))
    settingsStore.updateLocal({ habitStatsEnabled: next })
    habitError.value = ''
    confirmingClearHabit.value = false
  } catch (error) {
    input.checked = current
    habitError.value = errorText(
      error,
      t('保存习惯统计开关失败', 'Failed to save usage stats toggle'),
    )
    console.warn('[settings] 保存习惯统计开关失败', error)
  } finally {
    savingHabitStats.value = false
  }
}

async function onHabitHintChange(event: Event) {
  const input = event.target as HTMLInputElement
  const next = input.checked
  const current = settingsStore.settings.habitHintEnabled
  if (next === current) {
    return
  }

  savingHabitHint.value = true
  try {
    await saveSetting('habit_hint_enabled', String(next))
    settingsStore.updateLocal({ habitHintEnabled: next })
    habitError.value = ''
  } catch (error) {
    input.checked = current
    habitError.value = errorText(
      error,
      t('保存习惯提示开关失败', 'Failed to save habit hint toggle'),
    )
    console.warn('[settings] 保存习惯提示开关失败', error)
  } finally {
    savingHabitHint.value = false
  }
}

async function confirmClearHabitStats() {
  if (clearingHabit.value) {
    return
  }
  clearingHabit.value = true
  try {
    await clearHabitStats()
    confirmingClearHabit.value = false
    habitError.value = ''
    await loadHabitSummary()
  } catch (error) {
    habitError.value = errorText(
      error,
      t('清空习惯统计失败', 'Failed to clear usage stats'),
    )
    console.warn('[settings] 清空习惯统计失败', error)
  } finally {
    clearingHabit.value = false
  }
}
</script>

<template>
  <Transition name="settings-drawer">
    <aside
      v-if="uiStore.settingsOpen"
      class="settings-panel"
      :aria-label="t('设置', 'Settings')"
    >
      <header class="settings-header">
        <h2 class="settings-title">
          {{ t('设置', 'Settings') }}
        </h2>
        <button
          type="button"
          class="icon-btn"
          :title="t('关闭设置', 'Close settings')"
          :aria-label="t('关闭设置', 'Close settings')"
          @click="uiStore.toggleSettings()"
        >
          <svg
            width="16"
            height="16"
            viewBox="0 0 24 24"
            fill="none"
            stroke="currentColor"
            stroke-width="1.8"
            stroke-linecap="round"
            stroke-linejoin="round"
            aria-hidden="true"
          >
            <path d="M6 6l12 12M18 6L6 18" />
          </svg>
        </button>
      </header>

      <nav
        class="settings-categories"
        :aria-label="t('设置分类', 'Settings categories')"
      >
        <button
          type="button"
          class="settings-category-btn"
          :class="{ active: settingsCategory === 'general' }"
          :aria-pressed="settingsCategory === 'general'"
          @click="settingsCategory = 'general'"
        >
          {{ t('常规', 'General') }}
        </button>
        <button
          type="button"
          class="settings-category-btn"
          :class="{ active: settingsCategory === 'interaction' }"
          :aria-pressed="settingsCategory === 'interaction'"
          @click="settingsCategory = 'interaction'"
        >
          {{ t('交互', 'Interaction') }}
        </button>
        <button
          type="button"
          class="settings-category-btn"
          :class="{ active: settingsCategory === 'features' }"
          :aria-pressed="settingsCategory === 'features'"
          @click="settingsCategory = 'features'"
        >
          {{ t('功能', 'Features') }}
        </button>
        <button
          type="button"
          class="settings-category-btn"
          :class="{ active: settingsCategory === 'data' }"
          :aria-pressed="settingsCategory === 'data'"
          @click="settingsCategory = 'data'"
        >
          {{ t('数据', 'Data') }}
        </button>
      </nav>

      <div
        ref="settingsBody"
        class="settings-body"
      >
        <Transition
          :name="`settings-${slideDirection}`"
          mode="out-in"
        >
          <div
            :key="settingsCategory"
            class="settings-category-panel"
          >
        <section
          v-if="settingsCategory === 'general'"
          class="settings-section"
        >
          <h3 class="settings-section-title">
            {{ t('语言', 'Language') }}
          </h3>
          <div class="segmented">
            <button
              type="button"
              class="segmented-btn"
              :class="{ active: settingsStore.settings.language === 'zh-CN' }"
              @click="selectLanguage('zh-CN')"
            >
              中文
            </button>
            <button
              type="button"
              class="segmented-btn"
              :class="{ active: settingsStore.settings.language === 'en-US' }"
              @click="selectLanguage('en-US')"
            >
              English
            </button>
          </div>
          <p
            v-if="languageError"
            class="settings-error"
          >
            {{ languageError }}
          </p>
        </section>

        <section
          v-if="settingsCategory === 'general'"
          class="settings-section"
        >
          <h3 class="settings-section-title">
            {{ t('快捷键', 'Shortcut') }}
          </h3>
          <div class="settings-row">
            <span
              class="shortcut-display"
              :class="{ recording }"
              :title="settingsStore.settings.globalShortcut"
            >
              {{ shortcutDisplay }}
            </span>
            <button
              v-if="!recording"
              type="button"
              class="settings-action"
              @click="startRecording"
            >
              {{ t('修改', 'Edit') }}
            </button>
            <button
              v-else
              type="button"
              class="settings-action"
              @click="stopRecording"
            >
              {{ t('取消', 'Cancel') }}
            </button>
          </div>
          <p
            v-if="shortcutError"
            class="settings-error"
          >
            {{ shortcutError }}
          </p>
        </section>

        <section
          v-if="settingsCategory === 'general'"
          class="settings-section"
        >
          <h3 class="settings-section-title">
            {{ t('启动', 'Startup') }}
          </h3>
          <div class="settings-row">
            <label
              class="settings-label"
              for="auto-start"
            >
              {{ t('开机自动启动', 'Launch at startup') }}
            </label>
            <input
              id="auto-start"
              class="settings-toggle"
              type="checkbox"
              :checked="settingsStore.settings.autoStart"
              :disabled="savingAutoStart"
              @change="onAutoStartChange"
            >
          </div>
          <p
            v-if="autoStartError"
            class="settings-error"
          >
            {{ autoStartError }}
          </p>
        </section>

        <section
          v-if="settingsCategory === 'general'"
          class="settings-section"
        >
          <h3 class="settings-section-title">
            {{ t('更新', 'Updates') }}
          </h3>
          <div class="settings-row">
            <label
              class="settings-label"
              for="update-check"
            >
              {{ t('自动检查更新', 'Check for updates automatically') }}
            </label>
            <input
              id="update-check"
              class="settings-toggle"
              type="checkbox"
              :checked="settingsStore.settings.updateCheckEnabled"
              :disabled="savingUpdateCheck"
              @change="onUpdateCheckChange"
            >
          </div>
          <p
            v-if="updateCheckError"
            class="settings-error"
          >
            {{ updateCheckError }}
          </p>
        </section>

        <section
          v-if="settingsCategory === 'data'"
          class="settings-section"
        >
          <h3 class="settings-section-title">
            {{ t('数据存储', 'Data storage') }}
          </h3>
          <div class="settings-row storage-path-row">
            <span class="settings-label">{{ t('数据目录', 'Data folder') }}</span>
            <span
              class="storage-path"
              :title="storageInfo?.currentPath ?? ''"
            >
              {{ storageInfo?.currentPath || t('读取中…', 'Loading…') }}
            </span>
          </div>
          <div class="settings-row">
            <span class="settings-label">{{ t('更改位置', 'Change location') }}</span>
            <button
              type="button"
              class="settings-action"
              :disabled="storageBusy"
              @click="chooseStorageFolder"
            >
              {{ t('选择目录…', 'Choose folder…') }}
            </button>
          </div>

          <div
            v-if="pendingStoragePath"
            class="storage-confirm"
          >
            <p class="storage-target">
              {{ t('将迁移到：{path}', 'Migrate to: {path}', { path: pendingStoragePath }) }}
            </p>
            <label class="storage-delete-option">
              <input
                v-model="deleteOldStorage"
                class="settings-toggle"
                type="checkbox"
                :disabled="storageBusy"
              >
              <span>{{ t('迁移成功后删除旧数据', 'Delete old data after migration') }}</span>
            </label>
            <p class="settings-hint">
              {{
                deleteOldStorage
                  ? t(
                      '应用会自动重启；旧数据库文件会在下次启动时删除。',
                      'The app restarts automatically; old database files are removed on the next launch.',
                    )
                  : t(
                      '应用会自动重启；旧数据保留在原位置作为备份。',
                      'The app restarts automatically; old data stays in place as a backup.',
                    )
              }}
            </p>
            <div class="macro-editor-footer">
              <button
                type="button"
                class="settings-action"
                :disabled="storageBusy"
                @click="cancelStorageMigration"
              >
                {{ t('取消', 'Cancel') }}
              </button>
              <button
                type="button"
                class="settings-action primary"
                :disabled="storageBusy"
                @click="confirmStorageMigration"
              >
                {{ storageBusy ? t('迁移中…', 'Migrating…') : t('开始迁移', 'Migrate now') }}
              </button>
            </div>
          </div>

          <p
            v-if="storageError"
            class="settings-error"
          >
            {{ storageError }}
          </p>
          <p class="settings-hint">
            {{
              t(
                '只迁移本地数据，不移动已索引的源文件。',
                'Moves local data only; indexed source files are not touched.',
              )
            }}
          </p>

          <div class="settings-row">
            <span class="settings-label">{{ t('删除数据', 'Delete data') }}</span>
            <button
              type="button"
              class="settings-action danger"
              :disabled="deletingData"
              @click="openDeleteDataDialog"
            >
              {{ t('删除数据…', 'Delete data…') }}
            </button>
          </div>
          <p class="settings-hint">
            {{
              t(
                '可选择只删数据库、只删图片或全部删除。',
                'You can choose to delete only the database, only images, or everything.',
              )
            }}
          </p>
          <p
            v-if="deleteDataError"
            class="settings-error"
          >
            {{ deleteDataError }}
          </p>
          <p
            v-else-if="deleteDataNotice"
            class="settings-hint"
          >
            {{ deleteDataNotice }}
          </p>
        </section>

        <section
          v-if="settingsCategory === 'interaction'"
          class="settings-section"
        >
          <h3 class="settings-section-title">
            {{ t('边缘触发', 'Edge trigger') }}
          </h3>
          <div class="settings-row">
            <label
              class="settings-label"
              for="edge-sense-width"
            >
              {{ t('感应区宽度（px）', 'Edge zone width (px)') }}
            </label>
            <input
              id="edge-sense-width"
              v-model.number="edgeSenseWidth"
              class="number-input"
              type="number"
              min="1"
              max="64"
              step="1"
              :disabled="savingEdgeWidth"
              @change="commitEdgeSenseWidth"
              @blur="commitEdgeSenseWidth"
            >
          </div>
          <div class="settings-row">
            <label
              class="settings-label"
              for="edge-trigger-delay"
            >
              {{ t('触发延迟（ms）', 'Trigger delay (ms)') }}
            </label>
            <input
              id="edge-trigger-delay"
              v-model.number="edgeTriggerDelayMs"
              class="number-input"
              type="number"
              min="0"
              max="2000"
              step="1"
              :disabled="savingEdgeDelay"
              @change="commitEdgeTriggerDelayMs"
              @blur="commitEdgeTriggerDelayMs"
            >
          </div>
          <div class="settings-row">
            <label
              class="settings-label"
              for="edge-zone-offset"
            >
              {{ t('触发区上下位置', 'Trigger zone position') }}
            </label>
            <div class="settings-slider-wrap">
              <input
                id="edge-zone-offset"
                v-model.number="edgeZoneOffsetPercent"
                class="settings-range"
                type="range"
                min="-40"
                max="40"
                step="5"
                :disabled="savingEdgeZone"
                @change="commitEdgeZoneOffset"
              >
              <span class="settings-slider-value">{{ edgeZoneOffsetLabel }}</span>
            </div>
          </div>
          <div class="settings-row">
            <label
              class="settings-label"
              for="ui-scale"
            >
              {{ t('窗口与触发区缩放', 'Window and trigger zone scale') }}
            </label>
            <div class="settings-slider-wrap">
              <input
                id="ui-scale"
                v-model.number="uiScalePercent"
                class="settings-range"
                type="range"
                min="80"
                max="140"
                step="5"
                :disabled="savingUiScale"
                @change="commitUiScale"
              >
              <span class="settings-slider-value">{{ uiScalePercent }}%</span>
            </div>
          </div>
          <p
            v-if="edgeWidthError"
            class="settings-error"
          >
            {{ edgeWidthError }}
          </p>
          <p
            v-if="edgeDelayError"
            class="settings-error"
          >
            {{ edgeDelayError }}
          </p>
          <p
            v-if="edgeZoneError"
            class="settings-error"
          >
            {{ edgeZoneError }}
          </p>
          <p
            v-if="uiScaleError"
            class="settings-error"
          >
            {{ uiScaleError }}
          </p>
        </section>

        <section
          v-if="settingsCategory === 'interaction'"
          class="settings-section"
        >
          <h3 class="settings-section-title">
            {{ t('剪贴板', 'Clipboard') }}
          </h3>
          <div class="settings-row">
            <label
              class="settings-label"
              for="clipboard-limit"
            >
              {{ t('保留条数', 'History limit') }}
            </label>
            <input
              id="clipboard-limit"
              v-model.number="clipboardLimit"
              class="number-input"
              type="number"
              min="10"
              max="1000"
              step="1"
              :disabled="savingLimit"
              @change="commitClipboardLimit"
              @blur="commitClipboardLimit"
            >
          </div>
          <div class="settings-row">
            <label
              class="settings-label"
              for="clipboard-auto-paste"
            >
              {{ t('自动粘贴', 'Auto paste') }}
            </label>
            <input
              id="clipboard-auto-paste"
              class="settings-toggle"
              type="checkbox"
              :checked="settingsStore.settings.clipboardAutoPaste"
              :disabled="savingAutoPaste"
              @change="onAutoPasteChange"
            >
          </div>
          <p
            v-if="clipboardError"
            class="settings-error"
          >
            {{ clipboardError }}
          </p>
        </section>

        <section
          v-if="settingsCategory === 'features'"
          class="settings-section"
        >
          <h3 class="settings-section-title">
            {{ t('文件', 'Files') }}
          </h3>
          <div class="settings-row">
            <label
              class="settings-label"
              for="folder-drag-zip"
            >
              {{ t('文件夹拖出打包为 zip', 'Pack folders as zip when dragged out') }}
            </label>
            <input
              id="folder-drag-zip"
              class="settings-toggle"
              type="checkbox"
              :checked="settingsStore.settings.folderDragMode === 'zip'"
              :disabled="savingFolderDrag"
              @change="onFolderDragZipChange"
            >
          </div>
          <p class="settings-hint">
            {{
              t(
                '关闭后按原目录结构直接拖出。',
                'Off: drag out the original folder as-is.',
              )
            }}
          </p>
          <p
            v-if="folderDragError"
            class="settings-error"
          >
            {{ folderDragError }}
          </p>
        </section>

        <section
          v-if="settingsCategory === 'features'"
          class="settings-section"
        >
          <h3 class="settings-section-title">
            {{ t('AI 整理', 'AI organize') }}
          </h3>
          <div class="settings-row">
            <label
              class="settings-label"
              for="ai-enabled"
            >
              {{ t('启用 AI', 'Enable AI') }}
            </label>
            <input
              id="ai-enabled"
              class="settings-toggle"
              type="checkbox"
              :checked="settingsStore.settings.aiEnabled"
              :disabled="savingAi"
              @change="onAiEnabledChange"
            >
          </div>
          <div class="settings-row">
            <label
              class="settings-label"
              for="ai-endpoint"
            >
              {{ t('接口地址', 'Endpoint') }}
            </label>
            <input
              id="ai-endpoint"
              v-model="aiEndpoint"
              class="text-input"
              type="url"
              placeholder="https://api.openai.com/v1"
              :disabled="savingAi"
              @change="commitAiEndpoint"
              @blur="commitAiEndpoint"
            >
          </div>
          <div class="settings-row">
            <label
              class="settings-label"
              for="ai-model"
            >
              {{ t('模型', 'Model') }}
            </label>
            <input
              id="ai-model"
              v-model="aiModel"
              class="text-input"
              type="text"
              placeholder="gpt-4o-mini"
              :disabled="savingAi"
              @change="commitAiModel"
              @blur="commitAiModel"
            >
          </div>
          <div class="settings-row">
            <label
              class="settings-label"
              for="ai-api-key"
            >
              API Key
            </label>
            <input
              id="ai-api-key"
              v-model="aiApiKey"
              class="text-input"
              type="password"
              :placeholder="t('留空表示无需鉴权', 'Leave blank if no auth required')"
              autocomplete="off"
              :disabled="savingAi"
              @change="commitAiApiKey"
              @blur="commitAiApiKey"
            >
          </div>
          <div class="settings-row">
            <label
              class="settings-label"
              for="ai-ttl-enabled"
            >
              {{ t('AI 识别停留时间', 'AI TTL parsing') }}
            </label>
            <input
              id="ai-ttl-enabled"
              class="settings-toggle"
              type="checkbox"
              :checked="settingsStore.settings.aiTtlEnabled"
              :disabled="savingAi"
              @change="onAiTtlChange"
            >
          </div>
          <p class="settings-hint">
            {{
              t(
                '仅给出建议，不会自动设置；会产生额外 Token 消耗。',
                'Suggestions only, never applied automatically; uses extra tokens.',
              )
            }}
          </p>
          <div class="settings-row">
            <span class="settings-label">{{ t('连接测试', 'Connection test') }}</span>
            <button
              type="button"
              class="settings-action"
              :disabled="testingAi || savingAi"
              @click="testAiConnection"
            >
              {{
                testingAi
                  ? t('测试中…', 'Testing…')
                  : t('测试连接', 'Test connection')
              }}
            </button>
          </div>
          <p
            v-if="aiError"
            class="settings-error"
          >
            {{ aiError }}
          </p>
          <p
            v-else-if="aiStatus"
            class="settings-hint"
          >
            {{ aiStatus }}
          </p>
          <p class="settings-hint">
            {{
              t(
                '仅在主动点击时联网，Key 仅保存在本地。',
                'Only goes online when you trigger it; the key stays local.',
              )
            }}
          </p>
        </section>

        <section
          v-if="settingsCategory === 'features'"
          class="settings-section"
        >
          <h3 class="settings-section-title">
            {{ t('图片文字识别（OCR）', 'Image text recognition (OCR)') }}
          </h3>
          <div class="settings-row">
            <label
              class="settings-label"
              for="ocr-enabled"
            >
              {{ t('启用 OCR', 'Enable OCR') }}
            </label>
            <input
              id="ocr-enabled"
              class="settings-toggle"
              type="checkbox"
              :checked="settingsStore.settings.ocrEnabled"
              :disabled="savingOcr"
              @change="onOcrEnabledChange"
            >
          </div>
          <div class="settings-row">
            <label
              class="settings-label"
              for="ocr-endpoint"
            >
              {{ t('接口地址', 'Endpoint') }}
            </label>
            <input
              id="ocr-endpoint"
              v-model="ocrEndpoint"
              class="text-input"
              type="url"
              placeholder="https://api.openai.com/v1"
              :disabled="savingOcr"
              @change="commitOcrEndpoint"
              @blur="commitOcrEndpoint"
            >
          </div>
          <div class="settings-row">
            <label
              class="settings-label"
              for="ocr-model"
            >
              {{ t('模型', 'Model') }}
            </label>
            <input
              id="ocr-model"
              v-model="ocrModel"
              class="text-input"
              type="text"
              placeholder="gpt-4o-mini"
              :disabled="savingOcr"
              @change="commitOcrModel"
              @blur="commitOcrModel"
            >
          </div>
          <div class="settings-row">
            <label
              class="settings-label"
              for="ocr-api-key"
            >
              API Key
            </label>
            <input
              id="ocr-api-key"
              v-model="ocrApiKey"
              class="text-input"
              type="password"
              :placeholder="t('留空表示无需鉴权', 'Leave blank if no auth required')"
              autocomplete="off"
              :disabled="savingOcr"
              @change="commitOcrApiKey"
              @blur="commitOcrApiKey"
            >
          </div>
          <p
            v-if="ocrError"
            class="settings-error"
          >
            {{ ocrError }}
          </p>
          <p class="settings-hint">
            {{
              t(
                '仅在点击「识图」时联网，图片不会保存。',
                'Only goes online when you click "OCR"; images are not saved.',
              )
            }}
          </p>
        </section>

        <section
          v-if="settingsCategory === 'features'"
          class="settings-section"
        >
          <div class="macros-header">
            <h3 class="settings-section-title">
              {{ t('宏', 'Macros') }}
            </h3>
            <button
              type="button"
              class="settings-action"
              :disabled="macroSaving"
              @click="startCreateMacro"
            >
              {{ t('新建宏', 'New macro') }}
            </button>
          </div>

          <p
            v-if="macrosLoading"
            class="settings-hint"
          >
            {{ t('正在加载宏…', 'Loading macros…') }}
          </p>
          <p
            v-else-if="macros.length === 0 && !macroDraft"
            class="settings-hint"
          >
            {{ t('还没有宏。', 'No macros yet.') }}
          </p>

          <div
            v-if="macros.length > 0"
            class="macro-list"
          >
            <div
              v-for="macro in macros"
              :key="macro.id"
              class="macro-row"
            >
              <div class="macro-row-main">
                <span class="macro-name">{{ macro.name }}</span>
                <span class="macro-shortcut">{{ macro.shortcut }}</span>
              </div>
              <div class="macro-row-actions">
                <input
                  class="settings-toggle"
                  type="checkbox"
                  :checked="macro.enabled"
                  :aria-label="t('启用宏 {name}', 'Enable macro {name}', { name: macro.name })"
                  @change="toggleMacroEnabled(macro)"
                >
                <button
                  type="button"
                  class="macro-btn"
                  :disabled="macroRunningId !== null"
                  @click="runMacroNow(macro)"
                >
                  {{
                    macroRunningId === macro.id
                      ? t('执行中…', 'Running…')
                      : t('执行', 'Run')
                  }}
                </button>
                <button
                  type="button"
                  class="macro-btn"
                  @click="startEditMacro(macro)"
                >
                  {{ t('编辑', 'Edit') }}
                </button>
                <template v-if="pendingDeleteMacroId === macro.id">
                  <button
                    type="button"
                    class="macro-btn danger"
                    @click="confirmDeleteMacro(macro.id)"
                  >
                    {{ t('确认', 'Confirm') }}
                  </button>
                  <button
                    type="button"
                    class="macro-btn"
                    @click="pendingDeleteMacroId = null"
                  >
                    {{ t('取消', 'Cancel') }}
                  </button>
                </template>
                <button
                  v-else
                  type="button"
                  class="macro-btn danger"
                  @click="pendingDeleteMacroId = macro.id"
                >
                  {{ t('删除', 'Delete') }}
                </button>
              </div>
            </div>
          </div>

          <div
            v-if="macroDraft"
            class="macro-editor"
          >
            <div class="settings-row">
              <label
                class="settings-label"
                for="macro-name"
              >
                {{ t('名称', 'Name') }}
              </label>
              <input
                id="macro-name"
                v-model="macroDraft.name"
                class="text-input"
                type="text"
                :placeholder="t('例如：记录灵感', 'e.g. Capture idea')"
                :disabled="macroSaving"
              >
            </div>
            <div class="settings-row">
              <span class="settings-label">{{ t('快捷键', 'Shortcut') }}</span>
              <span
                class="shortcut-display"
                :class="{ recording: recordingMacro }"
              >
                {{
                  recordingMacro
                    ? t('请按下快捷键，Esc 取消', 'Press a shortcut, Esc to cancel')
                    : macroDraft.shortcut || t('未录制', 'Not recorded')
                }}
              </span>
              <button
                v-if="!recordingMacro"
                type="button"
                class="settings-action"
                :disabled="macroSaving"
                @click="startMacroRecording"
              >
                {{ t('录制', 'Record') }}
              </button>
              <button
                v-else
                type="button"
                class="settings-action"
                @click="stopMacroRecording"
              >
                {{ t('取消', 'Cancel') }}
              </button>
            </div>

            <div class="macro-actions-header">
              <span class="settings-section-title">{{ t('动作', 'Actions') }}</span>
              <select
                class="macro-type-select"
                :disabled="macroSaving"
                @change="onAddActionType"
              >
                <option value="">
                  {{ t('+ 添加动作', '+ Add action') }}
                </option>
                <option value="write_note">
                  {{ t('写临时便签', 'Write note') }}
                </option>
                <option value="move_file">
                  {{ t('移动文件', 'Move file') }}
                </option>
                <option value="set_clipboard">
                  {{ t('写剪贴板', 'Set clipboard') }}
                </option>
                <option value="open_url">
                  {{ t('打开链接', 'Open URL') }}
                </option>
                <option value="run_command">
                  {{ t('执行命令', 'Run command') }}
                </option>
              </select>
            </div>

            <div
              v-for="(action, index) in macroDraft.actions"
              :key="index"
              class="macro-action"
            >
              <div class="macro-action-head">
                <select
                  v-model="action.type"
                  class="macro-type-select"
                  :disabled="macroSaving"
                >
                  <option value="write_note">
                    {{ t('写临时便签', 'Write note') }}
                  </option>
                  <option value="move_file">
                    {{ t('移动文件', 'Move file') }}
                  </option>
                  <option value="set_clipboard">
                    {{ t('写剪贴板', 'Set clipboard') }}
                  </option>
                  <option value="open_url">
                    {{ t('打开链接', 'Open URL') }}
                  </option>
                  <option value="run_command">
                    {{ t('执行命令', 'Run command') }}
                  </option>
                </select>
                <button
                  type="button"
                  class="macro-btn danger"
                  :disabled="macroSaving"
                  @click="removeMacroAction(index)"
                >
                  {{ t('移除', 'Remove') }}
                </button>
              </div>

              <textarea
                v-if="action.type === 'write_note'"
                v-model="action.content"
                class="macro-textarea"
                :placeholder="t('便签内容', 'Note content')"
                :disabled="macroSaving"
              />
              <template v-else-if="action.type === 'move_file'">
                <input
                  v-model="action.sourcePath"
                  class="text-input macro-field"
                  type="text"
                  :placeholder="t('源文件路径', 'Source file path')"
                  :disabled="macroSaving"
                >
                <input
                  v-model="action.targetDir"
                  class="text-input macro-field"
                  type="text"
                  :placeholder="t('目标目录', 'Target folder')"
                  :disabled="macroSaving"
                >
              </template>
              <input
                v-else-if="action.type === 'set_clipboard'"
                v-model="action.text"
                class="text-input macro-field"
                type="text"
                :placeholder="t('剪贴板文本', 'Clipboard text')"
                :disabled="macroSaving"
              >
              <input
                v-else-if="action.type === 'open_url'"
                v-model="action.url"
                class="text-input macro-field"
                type="url"
                placeholder="https://..."
                :disabled="macroSaving"
              >
              <template v-else-if="action.type === 'run_command'">
                <input
                  v-model="action.command"
                  class="text-input macro-field"
                  type="text"
                  :placeholder="t('命令（可执行文件）', 'Command (executable)')"
                  :disabled="macroSaving"
                >
                <textarea
                  v-model="action.argsText"
                  class="macro-textarea macro-field"
                  :placeholder="t('参数，每行一个', 'Arguments, one per line')"
                  :disabled="macroSaving"
                />
              </template>
            </div>

            <p
              v-if="macroDraft.actions.length === 0"
              class="settings-hint"
            >
              {{ t('至少添加一个动作。', 'Add at least one action.') }}
            </p>
            <p class="settings-hint">
              {{
                t(
                  '执行命令每次都会弹窗确认；取消后跳过该动作。',
                  'Run command asks for confirmation each time; cancel skips the action.',
                )
              }}
            </p>

            <p
              v-if="macrosError"
              class="settings-error"
            >
              {{ macrosError }}
            </p>
            <div class="macro-editor-footer">
              <button
                type="button"
                class="settings-action"
                :disabled="macroSaving"
                @click="cancelMacroEdit"
              >
                {{ t('取消', 'Cancel') }}
              </button>
              <button
                type="button"
                class="settings-action primary"
                :disabled="macroSaving"
                @click="saveMacro"
              >
                {{
                  macroSaving ? t('保存中…', 'Saving…') : t('保存宏', 'Save macro')
                }}
              </button>
            </div>
          </div>

          <p
            v-if="!macroDraft && macrosError"
            class="settings-error"
          >
            {{ macrosError }}
          </p>
        </section>

        <section
          v-if="settingsCategory === 'features'"
          class="settings-section"
        >
          <h3 class="settings-section-title">
            {{ t('文件分享', 'File sharing') }}
          </h3>
          <div class="settings-row">
            <label
              class="settings-label"
              for="share-port"
            >
              {{ t('端口', 'Port') }}
            </label>
            <input
              id="share-port"
              v-model="sharePort"
              class="text-input"
              type="number"
              min="1024"
              max="65535"
              :disabled="savingShare"
              @change="commitSharePort"
              @blur="commitSharePort"
            >
          </div>
          <div class="settings-row">
            <label
              class="settings-label"
              for="share-ttl"
            >
              {{ t('有效期（分钟）', 'Expires in (min)') }}
            </label>
            <input
              id="share-ttl"
              v-model="shareTtl"
              class="text-input"
              type="number"
              min="1"
              max="1440"
              :disabled="savingShare || settingsStore.settings.sharePermanent"
              @change="commitShareTtl"
              @blur="commitShareTtl"
            >
          </div>
          <div class="settings-row">
            <label
              class="settings-label"
              for="share-one-time"
            >
              {{ t('仅可下载一次', 'Download once') }}
            </label>
            <input
              id="share-one-time"
              class="settings-toggle"
              type="checkbox"
              :checked="settingsStore.settings.shareOneTime"
              :disabled="savingShare"
              @change="onShareOneTimeChange"
            >
          </div>
          <div class="settings-row">
            <label
              class="settings-label"
              for="share-permanent"
            >
              {{ t('永久有效', 'Never expires') }}
            </label>
            <input
              id="share-permanent"
              class="settings-toggle"
              type="checkbox"
              :checked="settingsStore.settings.sharePermanent"
              :disabled="savingShare"
              @change="onSharePermanentChange"
            >
          </div>
          <div class="settings-row">
            <label
              class="settings-label"
              for="share-tunnel"
            >
              {{ t('公网分享', 'Public sharing') }}
            </label>
            <input
              id="share-tunnel"
              class="settings-toggle"
              type="checkbox"
              :checked="settingsStore.settings.shareTunnelEnabled"
              :disabled="savingShare"
              @change="onShareTunnelChange"
            >
          </div>
          <div class="settings-row">
            <label
              class="settings-label"
              for="share-tunnel-url"
            >
              {{ t('公网地址', 'Public address') }}
            </label>
            <input
              id="share-tunnel-url"
              v-model="shareTunnelUrl"
              class="text-input"
              type="url"
              :placeholder="
                t(
                  'https://example.com 或 https://example.com:8787',
                  'https://example.com or https://example.com:8787',
                )
              "
              :disabled="savingShare"
              @change="commitShareTunnelUrl"
              @blur="commitShareTunnelUrl"
            >
          </div>
          <p
            v-if="shareSettingsError"
            class="settings-error"
          >
            {{ shareSettingsError }}
          </p>
          <p class="settings-hint">
            {{
              settingsStore.settings.shareTunnelEnabled
                ? settingsStore.settings.shareTunnelUrl
                  ? t(
                      '公网分享：{url}',
                      'Public sharing: {url}',
                      { url: settingsStore.settings.shareTunnelUrl },
                    )
                  : t(
                      '公网分享：未填写公网地址，分享链接仍使用局域网地址',
                      'Public sharing: no public address set, links still use the LAN address',
                    )
                : t('仅局域网（未启用公网分享）', 'LAN only (public sharing off)')
            }}
          </p>
          <p class="settings-hint">
            {{
              t(
                '修改后需重新开始分享才会生效。',
                'Restart sharing for changes to take effect.',
              )
            }}
          </p>
        </section>

        <section
          v-if="settingsCategory === 'features'"
          class="settings-section"
        >
          <h3 class="settings-section-title">
            {{ t('收取', 'Receive') }}
          </h3>
          <div class="settings-row">
            <label
              class="settings-label"
              for="receive-enabled"
            >
              {{ t('启用收取', 'Enable receiving') }}
            </label>
            <input
              id="receive-enabled"
              class="settings-toggle"
              type="checkbox"
              :checked="settingsStore.settings.receiveEnabled"
              :disabled="savingReceive"
              @change="onReceiveChange"
            >
          </div>
          <p class="settings-hint">
            {{
              t(
                '同一局域网的设备可用浏览器发送文字到临时便签；应用退出后停止服务。',
                'Devices on the same LAN can send text to temporary notes via a browser; stops when the app exits.',
              )
            }}
          </p>
          <div class="settings-row">
            <label
              class="settings-label"
              for="receive-port"
            >
              {{ t('端口', 'Port') }}
            </label>
            <input
              id="receive-port"
              v-model="receivePort"
              class="text-input"
              type="number"
              min="1024"
              max="65535"
              :disabled="savingReceive"
              @change="commitReceivePort"
              @blur="commitReceivePort"
            >
          </div>
          <div class="settings-row">
            <label
              class="settings-label"
              for="receive-password-enabled"
            >
              {{ t('密码保护', 'Password protection') }}
            </label>
            <input
              id="receive-password-enabled"
              class="settings-toggle"
              type="checkbox"
              :checked="settingsStore.settings.receivePasswordEnabled"
              :disabled="savingReceivePassword"
              @change="onReceivePasswordEnabledChange"
            >
          </div>
          <div class="settings-row">
            <label
              class="settings-label"
              for="receive-password"
            >
              {{ t('访问密码', 'Access password') }}
            </label>
            <input
              id="receive-password"
              ref="receivePasswordInputEl"
              v-model="receivePassword"
              class="text-input"
              type="password"
              autocomplete="new-password"
              :placeholder="t('未设置', 'Not set')"
              :disabled="savingReceivePassword"
              @change="commitReceivePassword"
              @blur="commitReceivePassword"
            >
          </div>
          <p class="settings-hint">
            {{
              t(
                '开启后访问页面需输入密码；修改密码后立即生效。',
                'When enabled, the page requires the password; password changes take effect immediately.',
              )
            }}
          </p>
          <div
            v-if="settingsStore.settings.receiveEnabled"
            class="settings-row"
          >
            <label
              class="settings-label"
              for="receive-url"
            >
              {{ t('访问地址', 'Address') }}
            </label>
            <input
              id="receive-url"
              class="text-input"
              type="text"
              readonly
              :value="receiveInfo?.url || ''"
              :placeholder="
                receiveInfo?.active
                  ? ''
                  : t(
                      '服务未启动，端口 {port} 可能被占用',
                      'Service not running; port {port} may be in use',
                      { port: settingsStore.settings.receivePort },
                    )
              "
              @focus="selectReceiveUrl"
            >
          </div>
          <p
            v-if="receiveSettingsError"
            class="settings-error"
          >
            {{ receiveSettingsError }}
          </p>
          <p class="settings-hint">
            {{
              settingsStore.settings.receivePasswordEnabled
                ? t(
                    '端口 {port}，已开启密码保护。',
                    'Port {port}, password protection is on.',
                    { port: settingsStore.settings.receivePort },
                  )
                : t(
                    '端口 {port}，未设置密码保护，请仅在可信网络内开启。',
                    'Port {port}, no password protection — only enable on trusted networks.',
                    { port: settingsStore.settings.receivePort },
                  )
            }}
          </p>
        </section>

        <section
          v-if="settingsCategory === 'data'"
          class="settings-section"
        >
          <h3 class="settings-section-title">
            {{ t('使用习惯', 'Usage habits') }}
          </h3>
          <div class="settings-row">
            <label
              class="settings-label"
              for="habit-stats"
            >
              {{ t('本地习惯统计', 'Local usage stats') }}
            </label>
            <input
              id="habit-stats"
              class="settings-toggle"
              type="checkbox"
              :checked="settingsStore.settings.habitStatsEnabled"
              :disabled="savingHabitStats"
              @change="onHabitStatsChange"
            >
          </div>
          <p class="settings-hint">
            {{
              t(
                '只保存在本机 SQLite，不联网，最多保留 90 天。',
                'Stored only in local SQLite, never sent online, kept for up to 90 days.',
              )
            }}
          </p>
          <div class="settings-row">
            <label
              class="settings-label"
              for="habit-hint"
            >
              {{ t('使用习惯提示', 'Habit hints') }}
            </label>
            <input
              id="habit-hint"
              class="settings-toggle"
              type="checkbox"
              :checked="settingsStore.settings.habitHintEnabled"
              :disabled="savingHabitHint"
              @change="onHabitHintChange"
            >
          </div>
          <p class="settings-hint">
            {{
              t(
                '每天最多一次，仅在窗口隐藏时提醒。',
                'At most once a day, only while the window is hidden.',
              )
            }}
          </p>

          <template v-if="settingsStore.settings.habitStatsEnabled">
            <div class="habit-summary">
              <p
                v-if="habitLoading"
                class="settings-hint"
              >
                {{ t('正在加载摘要…', 'Loading summary…') }}
              </p>
              <template v-else>
                <div class="settings-row">
                  <span class="settings-label">{{ t('事件总数', 'Total events') }}</span>
                  <span class="habit-value">{{ habitSummary?.eventCount ?? 0 }}</span>
                </div>
                <div class="settings-row">
                  <span class="settings-label">{{ t('最常用功能', 'Top feature') }}</span>
                  <span class="habit-value">{{ topFeatureLabel }}</span>
                </div>
                <div class="settings-row">
                  <span class="settings-label">{{ t('最常用时段', 'Top time') }}</span>
                  <span class="habit-value">{{ topHourLabel }}</span>
                </div>
                <div class="settings-row">
                  <span class="settings-label">{{ t('最常用另存为目录', 'Top export folder') }}</span>
                  <span
                    class="habit-value"
                    :title="habitSummary?.topExportDir ?? ''"
                  >
                    {{ habitSummary?.topExportDir || t('暂无', 'None') }}
                  </span>
                </div>
              </template>
            </div>
            <div class="settings-row habit-clear-row">
              <template v-if="confirmingClearHabit">
                <button
                  type="button"
                  class="settings-action danger"
                  :disabled="clearingHabit"
                  @click="confirmClearHabitStats"
                >
                  {{
                    clearingHabit
                      ? t('清空中…', 'Clearing…')
                      : t('删除', 'Delete')
                  }}
                </button>
                <button
                  type="button"
                  class="settings-action"
                  :disabled="clearingHabit"
                  @click="confirmingClearHabit = false"
                >
                  {{ t('取消', 'Cancel') }}
                </button>
              </template>
              <button
                v-else
                type="button"
                class="settings-action"
                @click="confirmingClearHabit = true"
              >
                {{ t('清空统计数据', 'Clear stats') }}
              </button>
            </div>
          </template>

          <p
            v-if="habitError"
            class="settings-error"
          >
            {{ habitError }}
          </p>
        </section>

        <section
          v-if="settingsCategory === 'general'"
          class="settings-section"
        >
          <h3 class="settings-section-title">
            {{ t('外观主题', 'Appearance') }}
          </h3>
          <div class="segmented">
            <button
              type="button"
              class="segmented-btn"
              :class="{
                active: settingsStore.settings.theme === 'system',
              }"
              @click="selectTheme('system')"
            >
              {{ t('跟随系统', 'System') }}
            </button>
            <button
              type="button"
              class="segmented-btn"
              :class="{ active: settingsStore.settings.theme === 'light' }"
              @click="selectTheme('light')"
            >
              {{ t('浅色', 'Light') }}
            </button>
            <button
              type="button"
              class="segmented-btn"
              :class="{ active: settingsStore.settings.theme === 'dark' }"
              @click="selectTheme('dark')"
            >
              {{ t('深色', 'Dark') }}
            </button>
          </div>
          <p
            v-if="themeError"
            class="settings-error"
          >
            {{ themeError }}
          </p>

          <div class="accent-picker">
            <span class="settings-label">{{ t('主题色', 'Accent color') }}</span>
            <div class="accent-options">
              <button
                v-for="preset in accentPresets"
                :key="preset.color"
                type="button"
                class="accent-option"
                :class="{ active: settingsStore.settings.accentColor === preset.color }"
                :title="t(preset.name, preset.enName)"
                :aria-label="t(preset.name, preset.enName)"
                @click="selectAccent(preset.color)"
              >
                <span
                  class="accent-dot"
                  :style="{ background: preset.color }"
                />
                <span class="accent-name">{{ t(preset.name, preset.enName) }}</span>
              </button>
            </div>
          </div>
          <p
            v-if="accentError"
            class="settings-error"
          >
            {{ accentError }}
          </p>
        </section>
          </div>
        </Transition>
      </div>

      <Teleport to="body">
        <div
          v-if="deleteDialogOpen"
          class="data-dialog-overlay"
          @click.self="closeDeleteDataDialog"
        >
          <div
            class="data-dialog-card"
            role="dialog"
            aria-modal="true"
            :aria-label="t('删除数据', 'Delete data')"
          >
            <template v-if="deleteDataConfirm === null">
              <p class="data-dialog-title">
                {{ t('删除数据', 'Delete data') }}
              </p>
              <p class="data-dialog-hint">
                {{
                  t(
                    '请选择要删除的内容，删除后无法恢复。',
                    'Choose what to delete. This cannot be undone.',
                  )
                }}
              </p>
              <div class="data-dialog-options">
                <button
                  type="button"
                  class="data-option"
                  @click="deleteDataConfirm = 'database'"
                >
                  <strong>{{ t('只删数据库', 'Database only') }}</strong>
                  <span>
                    {{
                      t(
                        '永久便签、文件索引、剪贴板历史、宏、自定义功能与设置',
                        'Permanent notes, file index, clipboard history, macros, custom actions and settings',
                      )
                    }}
                  </span>
                </button>
                <button
                  type="button"
                  class="data-option"
                  @click="deleteDataConfirm = 'images'"
                >
                  <strong>{{ t('只删照片', 'Images only') }}</strong>
                  <span>
                    {{
                      t(
                        '便签正文中插入的图片',
                        'Images inserted into notes',
                      )
                    }}
                  </span>
                </button>
                <button
                  type="button"
                  class="data-option danger"
                  @click="deleteDataConfirm = 'all'"
                >
                  <strong>{{ t('全部删除', 'Delete all') }}</strong>
                  <span>
                    {{
                      t(
                        '数据库与全部图片一并删除',
                        'Both the database and all images',
                      )
                    }}
                  </span>
                </button>
              </div>
              <div class="data-dialog-actions">
                <button
                  type="button"
                  class="plain-btn"
                  @click="closeDeleteDataDialog"
                >
                  {{ t('取消', 'Cancel') }}
                </button>
              </div>
            </template>

            <template v-else>
              <p class="data-dialog-title">
                {{ deleteConfirmTitle }}
              </p>
              <p class="data-dialog-hint">
                {{ deleteConfirmHint }}
              </p>
              <p class="data-dialog-warning">
                {{ t('此操作无法恢复。', 'This cannot be undone.') }}
              </p>
              <div class="data-dialog-actions">
                <button
                  type="button"
                  class="plain-btn"
                  :disabled="deletingData"
                  @click="deleteDataConfirm = null"
                >
                  {{ t('取消', 'Cancel') }}
                </button>
                <button
                  type="button"
                  class="danger-btn"
                  :disabled="deletingData"
                  @click="confirmDeleteData"
                >
                  {{
                    deletingData
                      ? t('删除中…', 'Deleting…')
                      : t('确认删除', 'Delete')
                  }}
                </button>
              </div>
            </template>
          </div>
        </div>
      </Teleport>
    </aside>
  </Transition>
</template>

<style scoped>
.storage-path-row {
  align-items: flex-start;
}

.storage-path {
  flex: 1;
  min-width: 0;
  color: var(--text-secondary);
  font-size: 11px;
  line-height: 1.5;
  text-align: right;
  word-break: break-all;
}

.storage-confirm {
  padding: 10px;
  border: 1px solid var(--divider);
  border-radius: 10px;
  background: var(--surface);
}

.storage-target {
  margin: 0;
  color: var(--text-secondary);
  font-size: 12px;
  line-height: 1.5;
  word-break: break-all;
}

.storage-delete-option {
  display: flex;
  align-items: center;
  gap: 8px;
  color: var(--text-secondary);
  font-size: 12px;
  cursor: pointer;
}

.habit-summary {
  padding-top: 10px;
  border-top: 1px solid var(--divider);
}

.habit-value {
  flex: 0 1 auto;
  min-width: 0;
  overflow: hidden;
  color: var(--text-primary);
  font-size: 12px;
  white-space: nowrap;
  text-overflow: ellipsis;
}

.habit-clear-row {
  justify-content: flex-end;
}

.settings-action.danger {
  border-color: rgb(196 106 106 / 45%);
  color: #c46a6a;
}

.settings-action.danger:hover:not(:disabled) {
  background: rgb(196 106 106 / 12%);
  color: #c46a6a;
}

/* 删除数据弹窗：两步确认，覆盖整个窗口 */
.data-dialog-overlay {
  position: fixed;
  inset: 0;
  z-index: 60;
  display: flex;
  align-items: center;
  justify-content: center;
  padding: 20px;
  background: rgba(12, 12, 20, 0.24);
  backdrop-filter: blur(2px);
  -webkit-backdrop-filter: blur(2px);
  animation: overlay-fade-in 0.16s ease both;
}

.data-dialog-card {
  width: 100%;
  max-width: 290px;
  padding: 14px;
  border: 1px solid var(--divider);
  border-radius: 12px;
  background: var(--panel-bg);
  box-shadow: var(--shadow);
  animation: dialog-pop-in 0.18s ease both;
}

.data-dialog-title {
  margin: 0 0 6px;
  color: var(--text-primary);
  font-size: 12.5px;
  font-weight: 600;
}

.data-dialog-hint {
  margin: 0 0 10px;
  color: var(--text-muted);
  font-size: 11.5px;
  line-height: 1.6;
}

.data-dialog-warning {
  margin: 0 0 12px;
  color: #c46a6a;
  font-size: 11.5px;
  line-height: 1.6;
}

.data-dialog-options {
  display: flex;
  flex-direction: column;
  gap: 6px;
  margin-bottom: 10px;
}

.data-option {
  display: flex;
  flex-direction: column;
  gap: 2px;
  padding: 8px 10px;
  border: 1px solid var(--divider);
  border-radius: 9px;
  background: transparent;
  color: var(--text-primary);
  text-align: left;
  cursor: pointer;
}

.data-option strong {
  font-size: 12px;
  font-weight: 600;
}

.data-option span {
  color: var(--text-muted);
  font-size: 11px;
  line-height: 1.5;
}

.data-option:hover {
  background: var(--surface-hover);
}

.data-option.danger strong {
  color: #c46a6a;
}

.data-dialog-actions {
  display: flex;
  justify-content: flex-end;
  gap: 8px;
}

.plain-btn,
.danger-btn {
  height: 26px;
  padding: 0 12px;
  border: 1px solid var(--divider);
  border-radius: 8px;
  background: transparent;
  color: var(--text-secondary);
  font-size: 11.5px;
  cursor: pointer;
}

.plain-btn:hover:not(:disabled) {
  background: var(--surface-hover);
  color: var(--text-primary);
}

.plain-btn:disabled,
.danger-btn:disabled {
  cursor: not-allowed;
  opacity: 0.7;
}

.danger-btn {
  border-color: transparent;
  background: #b95555;
  color: #fff;
}

.danger-btn:hover:not(:disabled) {
  background: #a64848;
}
</style>
