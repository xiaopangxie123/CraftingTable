<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref } from 'vue'
import { convertFileSrc } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'
import { startDrag } from '@crabnebula/tauri-plugin-drag'
import {
  aiGroupFiles,
  checkFileSources,
  clearFiles,
  deleteFile,
  deleteFiles,
  filesLimit,
  finishCut,
  getDragIcon,
  getShareStatus,
  listFiles,
  openFile,
  prepareCut,
  prepareDragPath,
  startShare,
  stopShare,
  stopShareFile,
  undoLast,
} from '../../lib/api'
import { t } from '../../lib/i18n'
import type { AiFileGrouping, ShareInfo, TempFile } from '../../lib/types'
import { useSettingsStore } from '../../stores/settings'
import { useUiStore } from '../../stores/ui'

const uiStore = useUiStore()
const settingsStore = useSettingsStore()

const IMAGE_EXTENSIONS = new Set([
  'png',
  'jpg',
  'jpeg',
  'gif',
  'webp',
  'bmp',
  'ico',
  'svg',
  'avif',
])

const files = ref<TempFile[]>([])
const errorMessage = ref('')
const iconPath = ref('')
const confirmClear = ref(false)
/// 导入/清空/撤销进行中，用于禁用重复操作
const busy = ref(false)
/// 拖出进行中，避免指针移动重复触发 startDrag
const dragging = ref(false)
/// 正在删除的文件 id
const deletingId = ref<number | null>(null)
/// 缩略图加载失败的文件 id，失败时回退为类型图标
const failedThumbs = ref(new Set<number>())
/// 单次导入上限，由 Rust 命令提供，默认 10
const maxFiles = ref(10)
/// 多选删除：勾选的文件 id
const checkedIds = ref<number[]>([])
const confirmBatchDelete = ref(false)
/// AI 分组结果；仅用于展示，不移动/删除文件
const aiGrouping = ref<AiFileGrouping | null>(null)
const aiGroupLoading = ref(false)
const aiError = ref('')
const aiEnabled = computed(() => settingsStore.settings.aiEnabled)
/// 局域网分享面板
const shareInfo = ref<ShareInfo | null>(null)
const shareOpen = ref(false)
const shareLoading = ref(false)
const shareRefreshing = ref(false)
const shareError = ref('')
const copiedShareUrl = ref('')
let copiedTimer: number | null = null
/// 源文件状态轮询定时器
let sourceTimer: number | null = null
/// 单文件分享的有效期选择
const shareDurationOpen = ref(false)
const shareDurationFile = ref<TempFile | null>(null)
const shareMinutes = ref(30)
const sharePermanent = ref(false)
const shareDurationError = ref('')
const shareStoppingId = ref<number | null>(null)

const totalSize = computed(() =>
  files.value.reduce((sum, file) => sum + file.size, 0),
)
const hasFiles = computed(() => files.value.length > 0)

/// 当前仍在有效分享中的文件；已过期文件不计入
const sharedFileIds = computed(() => {
  const ids = new Set<number>()
  for (const file of shareInfo.value?.files ?? []) {
    if (!isShareFileExpired(file.expiresAt)) {
      ids.add(file.id)
    }
  }
  return ids
})
const sharedFileCount = computed(() => sharedFileIds.value.size)

function isFileSharing(file: TempFile): boolean {
  return sharedFileIds.value.has(file.id)
}

/// 分组视图数据；未启用分组时退化为单个「全部文件」分组
const displayGroups = computed(() => {
  if (!aiGrouping.value) {
    return [{ label: '', files: files.value }]
  }
  const byId = new Map(files.value.map((file) => [file.id, file]))
  return aiGrouping.value.groups
    .map((group) => ({
      label: group.label,
      files: group.fileIds
        .map((id) => byId.get(id))
        .filter((file): file is TempFile => file !== undefined),
    }))
    .filter((group) => group.files.length > 0)
})

let unlistenFilesUpdated = () => {}
let unlistenShareUpdated = () => {}
let dragStart: { x: number; y: number; shiftKey: boolean; id: number } | null =
  null
/// 本次指针操作已转为拖拽时，抑制随后误触发的点击打开
let suppressFileClick = false

function showError(action: string, error: unknown) {
  const detail = error instanceof Error ? error.message : String(error)
  errorMessage.value = t('{action}：{detail}', '{action}: {detail}', {
    action,
    detail,
  })
  console.warn(`[files] ${action}`, error)
}

function formatSize(bytes: number): string {
  if (bytes < 1024) {
    return `${bytes} B`
  }
  if (bytes < 1024 * 1024) {
    return `${trimDecimal((bytes / 1024).toFixed(1))} KB`
  }
  return `${trimDecimal((bytes / (1024 * 1024)).toFixed(1))} MB`
}

function trimDecimal(value: string): string {
  return value.endsWith('.0') ? value.slice(0, -2) : value
}

function formatCreatedAt(timestamp: number): string {
  const date = new Date(timestamp)
  const now = new Date()
  const startOfToday = new Date(
    now.getFullYear(),
    now.getMonth(),
    now.getDate(),
  ).getTime()
  const startOfDate = new Date(
    date.getFullYear(),
    date.getMonth(),
    date.getDate(),
  ).getTime()

  if (startOfDate === startOfToday) {
    const hours = String(date.getHours()).padStart(2, '0')
    const minutes = String(date.getMinutes()).padStart(2, '0')
    return `${hours}:${minutes}`
  }
  return `${date.getMonth() + 1}/${date.getDate()}`
}

function extensionOf(name: string): string {
  const dot = name.lastIndexOf('.')
  return dot > 0 ? name.slice(dot + 1).toLowerCase() : ''
}

function extensionLabel(name: string): string {
  const extension = extensionOf(name)
  return extension.length > 4 ? extension.slice(0, 4) : extension
}

function isImage(file: TempFile): boolean {
  return !file.isDir && IMAGE_EXTENSIONS.has(extensionOf(file.name))
}

function thumbnailSrc(file: TempFile): string {
  return convertFileSrc(file.storedPath)
}

function markThumbFailed(id: number) {
  failedThumbs.value = new Set(failedThumbs.value).add(id)
}

async function loadFiles() {
  try {
    files.value = await listFiles()
    // 文件集合变化后旧分组可能失效，回到普通列表
    aiGrouping.value = null    // 列表变化后清理已不存在的勾选项
    const existing = new Set(files.value.map((file) => file.id))
    const kept = checkedIds.value.filter((id) => existing.has(id))
    if (kept.length !== checkedIds.value.length) {
      checkedIds.value = kept
    }
    if (checkedIds.value.length === 0) {
      confirmBatchDelete.value = false
    }
    // 刚加载完先查一次状态，避免首帧误显示为正常
    void refreshSourceStates()
  } catch (error) {
    showError(t('加载文件列表失败', 'Failed to load files'), error)
  }
}

async function loadLimit() {
  try {
    maxFiles.value = await filesLimit()
  } catch (error) {
    console.warn('[files] 获取文件上限失败', error)
  }
}

async function loadDragIcon() {
  try {
    iconPath.value = await getDragIcon()
  } catch (error) {
    console.warn('[files] 获取拖拽图标失败', error)
  }
}

/// 轮询源文件状态：单文件标记外部修改 / 丢失，文件夹刷新内部文件数量
async function refreshSourceStates() {
  if (document.hidden || files.value.length === 0) {
    return
  }
  try {
    const states = await checkFileSources()
    if (states.length === 0) {
      return
    }
    const byId = new Map(states.map((state) => [state.id, state]))
    for (const file of files.value) {
      const state = byId.get(file.id)
      if (!state) {
        continue
      }
      file.sourceStatus = state.status
      if (file.isDir) {
        file.childCount = state.childCount
      }
    }
  } catch (error) {
    console.warn('[files] 检查源文件状态失败', error)
  }
}

/// 源文件状态文案，用于状态点的悬停提示
function sourceStatusLabel(
  status: TempFile['sourceStatus'],
  isDir: boolean,
): string {
  if (status === 'updated') {
    return t('源文件已被外部修改', 'Source changed on disk')
  }
  if (status === 'missing') {
    return isDir
      ? t('源文件夹已丢失', 'Source folder is missing')
      : t('源文件已丢失', 'Source file is missing')
  }
  return isDir
    ? t('源文件夹正常', 'Source folder is intact')
    : t('源文件正常', 'Source file is intact')
}

function requestClear() {
  if (hasFiles.value && !busy.value) {
    confirmClear.value = true
  }
}

function cancelClear() {
  confirmClear.value = false
}

async function confirmClearAction() {
  confirmClear.value = false
  busy.value = true
  try {
    await clearFiles()
    await loadFiles()
  } catch (error) {
    showError(t('清空文件列表失败', 'Failed to clear files'), error)
  } finally {
    busy.value = false
  }
}

async function deleteFileAction(file: TempFile) {
  if (deletingId.value !== null || busy.value) {
    return
  }
  deletingId.value = file.id
  try {
    await deleteFile(file.id)
    checkedIds.value = checkedIds.value.filter((id) => id !== file.id)
    await loadFiles()
  } catch (error) {
    showError(t('移除文件索引失败', 'Failed to remove file from list'), error)
  } finally {
    deletingId.value = null
  }
}

function toggleCheck(id: number) {
  checkedIds.value = checkedIds.value.includes(id)
    ? checkedIds.value.filter((item) => item !== id)
    : [...checkedIds.value, id]
}

function requestBatchDelete() {
  if (checkedIds.value.length > 0 && !busy.value) {
    confirmBatchDelete.value = true
  }
}

/// 批量删除所选文件：单事务移除索引，不删除源文件
async function confirmBatchDeleteAction() {
  const ids = [...checkedIds.value]
  if (ids.length === 0 || busy.value) {
    return
  }

  confirmBatchDelete.value = false
  busy.value = true
  try {
    await deleteFiles(ids)
    checkedIds.value = checkedIds.value.filter((id) => !ids.includes(id))
    await loadFiles()
  } catch (error) {
    showError(t('批量移除文件索引失败', 'Failed to remove selected files'), error)
  } finally {
    busy.value = false
  }
}

/// 请求 AI 文件分组：只在用户点击后联网，结果仅改变展示
async function requestAiGrouping() {
  if (!aiEnabled.value || aiGroupLoading.value) {
    return
  }
  aiGroupLoading.value = true
  aiError.value = ''
  try {
    aiGrouping.value = await aiGroupFiles()
  } catch (error) {
    aiError.value = error instanceof Error ? error.message : String(error)
    console.warn('[files] AI 分组失败', error)
  } finally {
    aiGroupLoading.value = false
  }
}

/* ---------- 局域网分享 ---------- */

function formatShareExpiry(timestamp: number): string {
  if (timestamp <= 0) {
    return t('永久有效', 'Permanent')
  }
  const date = new Date(timestamp)
  const now = new Date()
  const hours = String(date.getHours()).padStart(2, '0')
  const minutes = String(date.getMinutes()).padStart(2, '0')
  const sameDay =
    date.getFullYear() === now.getFullYear() &&
    date.getMonth() === now.getMonth() &&
    date.getDate() === now.getDate()
  if (sameDay) {
    return `${hours}:${minutes}`
  }
  const month = String(date.getMonth() + 1).padStart(2, '0')
  const day = String(date.getDate()).padStart(2, '0')
  return `${month}-${day} ${hours}:${minutes}`
}

function isShareFileExpired(expiresAt: number): boolean {
  return expiresAt > 0 && Date.now() >= expiresAt
}

async function refreshShareStatus() {
  try {
    shareInfo.value = await getShareStatus()
  } catch (error) {
    console.warn('[files] 获取分享状态失败', error)
  }
}

async function openShare() {
  shareError.value = ''
  shareOpen.value = true
  if (shareInfo.value || shareLoading.value) {
    return
  }
  if (checkedIds.value.length === 0) {
    shareError.value = t('请先勾选要分享的文件', 'Select files to share first')
    return
  }

  shareLoading.value = true
  try {
    shareInfo.value = await startShare([...checkedIds.value])
  } catch (error) {
    shareError.value = error instanceof Error ? error.message : String(error)
    console.warn('[files] 启动分享失败', error)
  } finally {
    shareLoading.value = false
  }
}

/// 单独分享一个文件：先选择该文件的有效期，再启动/追加到分享会话
function shareSingle(file: TempFile) {
  if (file.isDir || shareLoading.value) {
    return
  }
  if (isFileSharing(file)) {
    shareError.value = ''
    shareOpen.value = true
    return
  }
  shareDurationFile.value = file
  shareMinutes.value = settingsStore.settings.shareTtlMinutes || 30
  sharePermanent.value = settingsStore.settings.sharePermanent
  shareDurationError.value = ''
  shareOpen.value = false
  shareDurationOpen.value = true
}

function closeShareDuration() {
  if (shareLoading.value) {
    return
  }
  shareDurationOpen.value = false
  shareDurationFile.value = null
  shareDurationError.value = ''
  if (shareInfo.value) {
    shareOpen.value = true
  }
}

async function startSingleShare() {
  const file = shareDurationFile.value
  if (!file) {
    return
  }

  const minutes = Math.round(Number(shareMinutes.value))
  if (!sharePermanent.value && (!Number.isFinite(minutes) || minutes < 1 || minutes > 1440)) {
    shareDurationError.value = t(
      '有效期需在 1–1440 分钟之间，或选择永久有效',
      'Validity must be 1–1440 minutes, or choose Permanent',
    )
    return
  }

  shareLoading.value = true
  shareDurationError.value = ''
  try {
    shareInfo.value = await startShare(
      [file.id],
      sharePermanent.value ? 0 : minutes,
    )
    shareDurationOpen.value = false
    shareDurationFile.value = null
    shareOpen.value = true
  } catch (error) {
    shareDurationError.value = error instanceof Error ? error.message : String(error)
    console.warn('[files] 单独分享失败', error)
  } finally {
    shareLoading.value = false
  }
}

async function refreshShare() {
  if (shareRefreshing.value) {
    return
  }
  shareRefreshing.value = true
  shareError.value = ''
  try {
    await refreshShareStatus()
    if (!shareInfo.value) {
      shareError.value = t('分享已结束', 'Sharing has ended')
    }
  } finally {
    shareRefreshing.value = false
  }
}

async function stopShareAction() {
  try {
    await stopShare()
    shareInfo.value = null
    shareOpen.value = false
  } catch (error) {
    shareError.value = error instanceof Error ? error.message : String(error)
    console.warn('[files] 停止分享失败', error)
  }
}

async function stopSingleShare(fileId: number) {
  if (shareStoppingId.value !== null) {
    return
  }
  shareStoppingId.value = fileId
  shareError.value = ''
  try {
    const info = await stopShareFile(fileId)
    shareInfo.value = info
    if (!info) {
      shareOpen.value = false
    }
  } catch (error) {
    shareError.value = error instanceof Error ? error.message : String(error)
    console.warn('[files] 停止单文件分享失败', error)
  } finally {
    shareStoppingId.value = null
  }
}

async function copyShareLink(url: string) {
  try {
    await navigator.clipboard.writeText(url)
    copiedShareUrl.value = url
    if (copiedTimer !== null) {
      window.clearTimeout(copiedTimer)
    }
    copiedTimer = window.setTimeout(() => {
      copiedShareUrl.value = ''
      copiedTimer = null
    }, 1500)
  } catch (error) {
    shareError.value = t('复制链接失败，请手动选择复制', 'Failed to copy link. Please copy it manually')
    console.warn('[files] 复制分享链接失败', error)
  }
}

async function undoAction() {
  if (busy.value) {
    return
  }
  busy.value = true
  try {
    await undoLast()
    await loadFiles()
  } catch (error) {
    showError(t('撤销失败', 'Undo failed'), error)
  } finally {
    busy.value = false
  }
}

function isTextInputFocused(): boolean {
  const element = document.activeElement
  if (!(element instanceof HTMLElement)) {
    return false
  }
  return (
    element.tagName === 'INPUT' ||
    element.tagName === 'TEXTAREA' ||
    element.isContentEditable
  )
}

function onKeydown(event: KeyboardEvent) {
  if (uiStore.activeTab !== 'files' || busy.value) {
    return
  }
  if (!(event.ctrlKey || event.metaKey) || event.shiftKey) {
    return
  }
  if (event.key.toLowerCase() !== 'z' || isTextInputFocused()) {
    return
  }
  event.preventDefault()
  void undoAction()
}

function onRowPointerDown(event: PointerEvent, file: TempFile) {
  if (event.button !== 0 || busy.value || deletingId.value !== null) {
    return
  }
  suppressFileClick = false
  dragStart = {
    x: event.clientX,
    y: event.clientY,
    shiftKey: event.shiftKey,
    id: file.id,
  }
}

function onWindowPointerMove(event: PointerEvent) {
  const start = dragStart
  if (!start) {
    return
  }
  // 左键已松开：取消本次拖拽判定
  if ((event.buttons & 1) === 0) {
    dragStart = null
    return
  }
  const distance = Math.hypot(event.clientX - start.x, event.clientY - start.y)
  if (distance <= 4) {
    return
  }

  dragStart = null
  suppressFileClick = true
  event.preventDefault()
  void beginDrag(start.id, start.shiftKey)
}

/// 点击条目用系统默认程序打开索引对应的源文件
async function openFileAction(file: TempFile) {
  if (suppressFileClick) {
    suppressFileClick = false
    return
  }
  try {
    await openFile(file.id)
  } catch (error) {
    showError(t('打开文件失败', 'Failed to open file'), error)
  }
}

function onWindowPointerUp() {
  dragStart = null
}

async function beginDrag(id: number, shift: boolean) {
  if (dragging.value) {
    return
  }
  const file = files.value.find((item) => item.id === id)
  if (!file) {
    return
  }
  if (!iconPath.value) {
    showError(
      t('拖出文件失败', 'Failed to drag out file'),
      new Error(t('拖拽图标尚未就绪', 'Drag icon is not ready yet')),
    )
    return
  }

  dragging.value = true
  try {
    // 文件夹在 zip 模式下拖出的是压缩包，不能走剪切（源文件夹不能被系统移走）
    const archiveMode =
      file.isDir && settingsStore.settings.folderDragMode === 'zip'
    const cut = shift && !archiveMode
    // Shift 走剪切：先备份原文件，拖放成功后再删除
    if (cut) {
      await prepareCut(id)
    }
    const dragPath = await prepareDragPath(id)
    await startDrag(
      {
        item: [dragPath],
        icon: iconPath.value,
        mode: cut ? 'move' : 'copy',
      },
      (event) => {
        onDragFinished(id, event.result === 'Dropped')
      },
    )
  } catch (error) {
    showError(
      shift
        ? t('剪切文件失败', 'Failed to cut file')
        : t('拖出文件失败', 'Failed to drag out file'),
      error,
    )
    // 剪切准备成功但启动拖拽失败时，丢弃挂起备份还原状态
    if (shift) {
      try {
        await finishCut(id, false)
      } catch (cleanupError) {
        console.warn('[files] 清理剪切状态失败', cleanupError)
      }
    }
  } finally {
    dragging.value = false
  }
}

/// 回调由插件异步触发，这里用 void 包住并单独记录失败
function onDragFinished(id: number, dropped: boolean) {
  void (async () => {
    try {
      await finishCut(id, dropped)
    } catch (error) {
      console.warn('[files] 更新拖拽结果失败', error)
    }
    await loadFiles()
  })()
}

onMounted(async () => {
  void loadFiles()
  void loadLimit()
  void loadDragIcon()
  void refreshShareStatus()

  window.addEventListener('keydown', onKeydown)
  window.addEventListener('pointermove', onWindowPointerMove)
  window.addEventListener('pointerup', onWindowPointerUp)

  unlistenFilesUpdated = await listen('files-updated', () => {
    void loadFiles()
  })
  unlistenShareUpdated = await listen('share-updated', () => {
    void refreshShareStatus()
  })

  sourceTimer = window.setInterval(() => {
    void refreshSourceStates()
  }, 3000)
})

onUnmounted(() => {
  window.removeEventListener('keydown', onKeydown)
  window.removeEventListener('pointermove', onWindowPointerMove)
  window.removeEventListener('pointerup', onWindowPointerUp)
  unlistenFilesUpdated()
  unlistenFilesUpdated = () => {}
  unlistenShareUpdated()
  unlistenShareUpdated = () => {}
  if (copiedTimer !== null) {
    window.clearTimeout(copiedTimer)
    copiedTimer = null
  }
  if (sourceTimer !== null) {
    window.clearInterval(sourceTimer)
    sourceTimer = null
  }
  dragStart = null
})
</script>

<template>
  <section class="files-view">
    <header class="files-toolbar">
      <div class="files-summary">
        <span
          class="files-count"
          :title="t('单次最多导入 {count} 个文件', 'Up to {count} files per import', { count: maxFiles })"
        >
          {{ t('{count} 个文件', '{count} files', { count: files.length }) }}
        </span>
        <span class="files-total">{{ formatSize(totalSize) }}</span>
      </div>
      <div class="files-actions">
        <button
          v-if="checkedIds.length > 0 || shareInfo"
          type="button"
          class="share-btn"
          :class="{ active: shareInfo && sharedFileCount > 0 }"
          :disabled="busy"
          :title="t(
            '通过链接分享选中的文件（公网地址、下载次数与有效期可在设置中配置）',
            'Share selected files via link (public address, download limit and validity are configurable in settings)',
          )"
          @click="openShare"
        >
          {{ shareInfo && sharedFileCount > 0
            ? t('分享中 · {count} 个', 'Sharing · {count}', { count: sharedFileCount })
            : t('分享所选', 'Share selected') }}
        </button>
        <button
          v-if="aiEnabled"
          type="button"
          class="ai-btn"
          :disabled="busy || aiGroupLoading || !hasFiles"
          :title="aiGrouping
            ? t('重新请求 AI 分组', 'Request AI grouping again')
            : t('让 AI 按类型分组（仅改变展示）', 'Group by type with AI (display only)')"
          @click="requestAiGrouping"
        >
          {{ aiGroupLoading ? t('分组中…', 'Grouping…') : t('AI 分组', 'AI grouping') }}
        </button>
        <button
          v-if="aiGrouping"
          type="button"
          class="clear-btn"
          @click="aiGrouping = null"
        >
          {{ t('恢复列表', 'Restore list') }}
        </button>
        <button
          v-if="checkedIds.length > 0"
          type="button"
          class="batch-delete-btn"
          :disabled="busy"
          @click="requestBatchDelete"
        >
          {{ t('删除所选 {count}', 'Delete {count} selected', { count: checkedIds.length }) }}
        </button>
        <button
          type="button"
          class="clear-btn"
          :disabled="!hasFiles || busy"
          @click="requestClear"
        >
          {{ t('清空', 'Clear') }}
        </button>
      </div>
    </header>

    <div
      v-if="errorMessage"
      class="files-error"
    >
      <span class="error-text">{{ errorMessage }}</span>
      <button
        type="button"
        class="error-close"
        :title="t('关闭', 'Close')"
        :aria-label="t('关闭错误提示', 'Dismiss error')"
        @click="errorMessage = ''"
      >
        ×
      </button>
    </div>

    <div
      v-if="aiError"
      class="files-error"
    >
      <span class="error-text">{{ aiError }}</span>
      <button
        type="button"
        class="error-close"
        :title="t('关闭', 'Close')"
        :aria-label="t('关闭错误提示', 'Dismiss error')"
        @click="aiError = ''"
      >
        ×
      </button>
    </div>

    <div
      v-if="hasFiles"
      class="files-list"
    >
      <template
        v-for="(group, groupIndex) in displayGroups"
        :key="`${group.label}-${groupIndex}`"
      >
        <div
          v-if="aiGrouping"
          class="ai-group-header"
        >
          {{ group.label }} · {{ t('{count} 个', '{count} files', { count: group.files.length }) }}
        </div>
      <div
        v-for="file in group.files"
        :key="file.id"
        class="file-row"
        :title="`${file.originalPath}\n${t('点击打开，拖动可拖出', 'Click to open, drag to drag out')}`"
        @pointerdown="onRowPointerDown($event, file)"
        @click="openFileAction(file)"
      >
        <input
          class="file-check"
          type="checkbox"
          :checked="checkedIds.includes(file.id)"
          :aria-label="t('选择文件 {name}', 'Select file {name}', { name: file.name })"
          @pointerdown.stop
          @click.stop
          @change="toggleCheck(file.id)"
        />
        <span class="file-thumb">
          <img
            v-if="isImage(file) && !failedThumbs.has(file.id)"
            :src="thumbnailSrc(file)"
            :alt="file.name"
            loading="lazy"
            decoding="async"
            @error="markThumbFailed(file.id)"
          />
          <svg
            v-else-if="file.isDir"
            width="18"
            height="18"
            viewBox="0 0 24 24"
            fill="none"
            stroke="currentColor"
            stroke-width="1.6"
            stroke-linecap="round"
            stroke-linejoin="round"
            aria-hidden="true"
          >
            <path d="M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v9a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V7z" />
          </svg>
          <span
            v-else-if="extensionLabel(file.name)"
            class="file-ext"
          >
            {{ extensionLabel(file.name) }}
          </span>
          <svg
            v-else
            width="18"
            height="18"
            viewBox="0 0 24 24"
            fill="none"
            stroke="currentColor"
            stroke-width="1.6"
            stroke-linecap="round"
            stroke-linejoin="round"
            aria-hidden="true"
          >
            <path d="M15 3H5a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h9l5-5V5a2 2 0 0 0-2-2z" />
            <path d="M14 21v-5a2 2 0 0 1 2-2h5" />
          </svg>
        </span>
        <span class="file-meta">
          <span class="file-name">
            <span
              class="file-status-dot"
              :class="`is-${file.sourceStatus || 'ok'}`"
              :title="sourceStatusLabel(file.sourceStatus, file.isDir)"
              aria-hidden="true"
            />
            {{ file.name }}
          </span>
          <span class="file-sub">
            <template v-if="file.isDir">
              {{ t('文件夹 · {count} 个文件', 'Folder · {count} files', { count: file.childCount }) }}
            </template>
            <template v-else>{{ t('文件', 'File') }}</template>
            · {{ formatSize(file.size) }}
          </span>
        </span>
        <span
          v-if="isFileSharing(file)"
          class="file-sharing"
          :title="t('正在分享文件', 'Sharing file')"
        >{{ t('分享中', 'Sharing') }}</span>
        <span class="file-time">{{ formatCreatedAt(file.createdAt) }}</span>
        <button
          v-if="!file.isDir"
          type="button"
          class="file-share"
          :class="{ sharing: isFileSharing(file) }"
          :title="isFileSharing(file)
            ? t('正在分享，点击管理', 'Sharing. Click to manage')
            : t('单独分享此文件', 'Share this file')"
          :disabled="shareLoading"
          @pointerdown.stop
          @click.stop="shareSingle(file)"
        >
          <svg
            width="14"
            height="14"
            viewBox="0 0 24 24"
            fill="none"
            stroke="currentColor"
            stroke-width="1.7"
            stroke-linecap="round"
            stroke-linejoin="round"
            aria-hidden="true"
          >
            <circle
              cx="18"
              cy="5"
              r="3"
            />
            <circle
              cx="6"
              cy="12"
              r="3"
            />
            <circle
              cx="18"
              cy="19"
              r="3"
            />
            <path d="M8.6 13.5l6.8 4M15.4 6.5l-6.8 4" />
          </svg>
        </button>
        <button
          type="button"
          class="file-delete"
          :title="t('删除临时文件', 'Delete temporary file')"
          :disabled="deletingId === file.id"
          @pointerdown.stop
          @click.stop="deleteFileAction(file)"
        >
          <svg
            width="14"
            height="14"
            viewBox="0 0 24 24"
            fill="none"
            stroke="currentColor"
            stroke-width="1.7"
            stroke-linecap="round"
            stroke-linejoin="round"
            aria-hidden="true"
          >
            <path d="M4 7h16" />
            <path d="M9 7V5h6v2" />
            <path d="M7 7l1 13h8l1-13" />
            <path d="M10 11v6M14 11v6" />
          </svg>
        </button>
      </div>
      </template>
    </div>

    <div
      v-else
      class="files-empty"
    >
      <svg
        width="36"
        height="36"
        viewBox="0 0 24 24"
        fill="none"
        stroke="currentColor"
        stroke-width="1.5"
        stroke-linecap="round"
        stroke-linejoin="round"
        aria-hidden="true"
      >
        <path d="M12 3v12" />
        <path d="M7 10l5 5 5-5" />
        <path d="M4 19h16" />
      </svg>
      <p>{{ t('把文件或文件夹拖进窗口，或从桌面拖到右边缘 · 单次最多 {count} 个', 'Drag files or folders into the window, or to the right edge from the desktop · Up to {count} per import', { count: maxFiles }) }}</p>
    </div>

    <div
      v-if="confirmClear"
      class="clear-overlay"
    >
      <div
        class="clear-card"
        role="dialog"
        aria-modal="true"
        :aria-label="t('确认清空临时文件', 'Clear temporary files?')"
      >
        <p class="clear-title">
          {{ t('清空 {count} 个文件索引？', 'Clear {count} file entries?', { count: files.length }) }}
        </p>
        <p class="clear-hint">
          {{ t('只移除索引，不会删除源文件；可 Ctrl+Z 撤销', 'Only the entries are removed, not the source files. Press Ctrl+Z to undo') }}
        </p>
        <div class="clear-actions">
          <button
            type="button"
            class="plain-btn"
            @click="cancelClear"
          >
            {{ t('取消', 'Cancel') }}
          </button>
          <button
            type="button"
            class="danger-btn"
            @click="confirmClearAction"
          >
            {{ t('清空', 'Clear') }}
          </button>
        </div>
      </div>
    </div>

    <div
      v-if="confirmBatchDelete"
      class="clear-overlay"
    >
      <div
        class="clear-card"
        role="dialog"
        aria-modal="true"
        :aria-label="t('确认删除所选文件索引', 'Delete selected file entries?')"
      >
        <p class="clear-title">
          {{ t('删除所选 {count} 个文件索引？', 'Delete {count} selected file entries?', { count: checkedIds.length }) }}
        </p>
        <p class="clear-hint">
          {{ t('只移除索引，不会删除源文件；可 Ctrl+Z 撤销', 'Only the entries are removed, not the source files. Press Ctrl+Z to undo') }}
        </p>
        <div class="clear-actions">
          <button
            type="button"
            class="plain-btn"
            @click="confirmBatchDelete = false"
          >
            {{ t('取消', 'Cancel') }}
          </button>
          <button
            type="button"
            class="danger-btn"
            @click="confirmBatchDeleteAction"
          >
            {{ t('删除', 'Delete') }}
          </button>
        </div>
      </div>
    </div>

    <div
      v-if="shareDurationOpen"
      class="clear-overlay"
    >
      <div
        class="share-card"
        role="dialog"
        aria-modal="true"
        :aria-label="t('设置文件分享时长', 'Set file share duration')"
      >
        <p class="clear-title">
          {{ t('分享文件', 'Share file') }}
        </p>
        <p
          class="share-file-target"
          :title="shareDurationFile?.name"
        >
          {{ shareDurationFile?.name }}
        </p>
        <div class="share-duration-row">
          <label for="share-minutes">{{ t('有效期', 'Validity') }}</label>
          <input
            id="share-minutes"
            v-model.number="shareMinutes"
            class="share-duration-input"
            type="number"
            min="1"
            max="1440"
            :disabled="sharePermanent || shareLoading"
          >
          <span>{{ t('分钟', 'min') }}</span>
        </div>
        <label class="share-duration-check">
          <input
            v-model="sharePermanent"
            type="checkbox"
            :disabled="shareLoading"
          >
          {{ t('永久有效', 'Permanent') }}
        </label>
        <p class="clear-hint">
          {{ t('仅影响这一个文件；已有分享中的其他文件链接保持不变。', 'Affects only this file. Links of other shared files remain unchanged.') }}
        </p>
        <p
          v-if="shareDurationError"
          class="share-error"
        >
          {{ shareDurationError }}
        </p>
        <p
          v-if="shareLoading"
          class="clear-hint"
        >
          {{ t('正在启动分享服务…', 'Starting share service…') }}
        </p>
        <div class="clear-actions">
          <button
            type="button"
            class="plain-btn"
            :disabled="shareLoading"
            @click="closeShareDuration"
          >
            {{ t('取消', 'Cancel') }}
          </button>
          <button
            type="button"
            class="plain-btn"
            :disabled="shareLoading"
            @click="startSingleShare"
          >
            {{ shareLoading ? t('处理中…', 'Working…') : t('开始分享', 'Start sharing') }}
          </button>
        </div>
      </div>
    </div>

    <div
      v-if="shareOpen"
      class="clear-overlay"
    >
      <div
        class="share-card"
        role="dialog"
        aria-modal="true"
        :aria-label="t('文件分享', 'File sharing')"
      >
        <p class="clear-title">
          {{ t('文件分享', 'File sharing') }}
        </p>

        <p
          v-if="shareLoading"
          class="clear-hint"
        >
          {{ t('正在启动分享服务…', 'Starting share service…') }}
        </p>
        <p
          v-else-if="shareError"
          class="share-error"
        >
          {{ shareError }}
        </p>
        <template v-else-if="shareInfo">
          <p class="share-url">
            {{ shareInfo.url }}
          </p>
          <p class="clear-hint">
            {{ t('每个文件按各自有效期失效；追加新文件不会影响其他文件的链接。', 'Each file expires on its own schedule. Adding new files does not affect links of other files.') }}
          </p>
          <div class="share-files">
            <div
              v-for="file in shareInfo.files"
              :key="file.id"
              class="share-file"
            >
              <div class="share-file-main">
                <span
                  class="share-file-name"
                  :title="file.name"
                >{{ file.name }}</span>
                <span class="share-file-expiry">
                  {{ file.expiresAt > 0
                    ? t('有效期至 {time}', 'Expires {time}', { time: formatShareExpiry(file.expiresAt) })
                    : t('永久有效', 'Permanent') }}
                </span>
              </div>
              <span
                v-if="isShareFileExpired(file.expiresAt)"
                class="share-used"
              >{{ t('已过期', 'Expired') }}</span>
              <span
                v-else-if="file.used"
                class="share-used"
              >{{ t('已使用', 'Used') }}</span>
              <button
                v-else
                type="button"
                class="macro-btn"
                @click="copyShareLink(file.url)"
              >
                {{ copiedShareUrl === file.url ? t('已复制', 'Copied') : t('复制链接', 'Copy link') }}
              </button>
              <button
                type="button"
                class="share-stop"
                :disabled="shareStoppingId !== null"
                @click="stopSingleShare(file.id)"
              >
                {{ shareStoppingId === file.id ? t('停止中…', 'Stopping…') : t('停止', 'Stop') }}
              </button>
            </div>
          </div>
          <p class="clear-hint">
            {{ t('停止单个文件后，该文件链接立即失效，其他文件不受影响。', 'Stopping a single file invalidates its link immediately; other files are unaffected.') }}
          </p>
          <p class="clear-hint">
            {{ t(
              '{mode}；文件由本机直接提供下载。',
              '{mode}; files are served directly from this device.',
              {
                mode: shareInfo.oneTime
                  ? t('每个链接仅能下载一次', 'each link can be downloaded once')
                  : t('链接在有效期内可重复下载', 'links can be downloaded repeatedly while valid'),
              },
            ) }}
          </p>
          <div class="clear-actions">
            <button
              type="button"
              class="plain-btn"
              :disabled="shareRefreshing"
              @click="refreshShare"
            >
              {{ shareRefreshing ? t('刷新中…', 'Refreshing…') : t('刷新状态', 'Refresh status') }}
            </button>
            <button
              type="button"
              class="plain-btn"
              @click="shareOpen = false"
            >
              {{ t('关闭', 'Close') }}
            </button>
            <button
              type="button"
              class="danger-btn"
              @click="stopShareAction"
            >
              {{ t('停止分享', 'Stop sharing') }}
            </button>
          </div>
        </template>
        <div
          v-else
          class="clear-actions"
        >
          <button
            type="button"
            class="plain-btn"
            @click="shareOpen = false"
          >
            {{ t('关闭', 'Close') }}
          </button>
        </div>
      </div>
    </div>
  </section>
</template>

<style scoped>
.files-view {
  position: relative;
  display: flex;
  flex-direction: column;
  height: 100%;
  min-height: 0;
  overflow: hidden;
}

.files-toolbar {
  display: flex;
  flex: 0 0 auto;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  padding: 10px 12px;
  border-bottom: 1px solid var(--divider);
}

.files-summary {
  display: flex;
  align-items: baseline;
  gap: 8px;
  min-width: 0;
}

.files-count {
  color: var(--text-secondary);
  font-size: 12px;
}

.files-total {
  color: var(--text-muted);
  font-size: 11px;
}

.clear-btn {
  flex: 0 0 auto;
  height: 26px;
  padding: 0 12px;
  border: 1px solid var(--divider);
  border-radius: 8px;
  background: var(--surface);
  color: var(--text-secondary);
  font-size: 11.5px;
  cursor: pointer;
  transition:
    background-color 0.15s ease,
    color 0.15s ease,
    opacity 0.15s ease;
}

.clear-btn:hover:not(:disabled) {
  background: var(--surface-hover);
  color: var(--text-primary);
}

.clear-btn:disabled {
  cursor: not-allowed;
  opacity: 0.5;
}

.files-actions {
  display: flex;
  flex: 0 0 auto;
  align-items: center;
  gap: 6px;
}

.batch-delete-btn {
  flex: 0 0 auto;
  height: 26px;
  padding: 0 12px;
  border: 1px solid transparent;
  border-radius: 8px;
  background: rgba(185, 85, 85, 0.16);
  color: #c05b5b;
  font-size: 11.5px;
  cursor: pointer;
  transition: background-color 0.15s ease;
}

.batch-delete-btn:hover:not(:disabled) {
  background: rgba(185, 85, 85, 0.26);
}

.batch-delete-btn:disabled {
  cursor: not-allowed;
  opacity: 0.5;
}

.ai-btn {
  flex: 0 0 auto;
  height: 26px;
  padding: 0 10px;
  border: 1px solid var(--divider);
  border-radius: 8px;
  background: var(--accent-soft);
  color: var(--accent);
  font-size: 11.5px;
  cursor: pointer;
  transition:
    background-color 0.15s ease,
    opacity 0.15s ease;
}

.ai-btn:hover:not(:disabled) {
  background: var(--surface-active);
}

.ai-btn:disabled {
  cursor: not-allowed;
  opacity: 0.5;
}

.share-btn {
  flex: 0 0 auto;
  height: 26px;
  padding: 0 10px;
  border: 1px solid var(--divider);
  border-radius: 8px;
  background: transparent;
  color: var(--text-secondary);
  font-size: 11.5px;
  cursor: pointer;
  transition: background-color 0.15s ease;
}

.share-btn:hover:not(:disabled) {
  background: var(--surface-hover);
  color: var(--text-primary);
}

.share-btn.active {
  border-color: transparent;
  background: var(--accent-soft);
  color: var(--accent);
  font-weight: 600;
}

.share-btn:disabled {
  cursor: not-allowed;
  opacity: 0.5;
}

.ai-group-header {
  flex: 0 0 auto;
  margin: 8px 8px 2px;
  color: var(--text-muted);
  font-size: 10.5px;
  font-weight: 600;
  letter-spacing: 0.03em;
}

.files-error {
  display: flex;
  flex: 0 0 auto;
  align-items: center;
  gap: 8px;
  margin: 0;
  padding: 5px 8px 5px 12px;
  border-bottom: 1px solid var(--divider);
  color: #c46a6a;
  font-size: 11.5px;
  animation: slide-down-in 0.16s ease both;
}

.error-text {
  flex: 1;
  min-width: 0;
  overflow: hidden;
  white-space: nowrap;
  text-overflow: ellipsis;
}

.error-close {
  display: flex;
  flex: 0 0 auto;
  width: 18px;
  height: 18px;
  align-items: center;
  justify-content: center;
  padding: 0;
  border: none;
  border-radius: 5px;
  background: transparent;
  color: inherit;
  font-size: 14px;
  line-height: 1;
  cursor: pointer;
}

.error-close:hover {
  background: rgba(196, 106, 106, 0.16);
}

.files-list {
  display: flex;
  flex: 1;
  flex-direction: column;
  min-height: 0;
  padding: 4px 6px 8px;
  overflow-y: auto;
}

.file-row {
  display: flex;
  flex: 0 0 auto;
  align-items: center;
  gap: 9px;
  padding: 7px 8px;
  border-radius: 8px;
  cursor: grab;
  transition: background-color 0.15s ease;
  animation: fade-row-in 0.16s ease both;
}

.file-row:hover {
  background: var(--surface-hover);
}

.file-row:active {
  cursor: grabbing;
}

.file-check {
  flex: 0 0 auto;
  width: 13px;
  height: 13px;
  margin: 0;
  accent-color: var(--accent);
  cursor: pointer;
}

.file-thumb {
  display: inline-flex;
  flex: 0 0 auto;
  align-items: center;
  justify-content: center;
  width: 34px;
  height: 34px;
  overflow: hidden;
  border-radius: 8px;
  background: var(--surface);
  color: var(--text-secondary);
}

.file-thumb img {
  width: 100%;
  height: 100%;
  object-fit: cover;
}

.file-ext {
  color: var(--text-secondary);
  font-size: 9px;
  font-weight: 600;
  letter-spacing: 0.03em;
  text-transform: uppercase;
}

.file-meta {
  display: flex;
  flex: 1;
  flex-direction: column;
  gap: 2px;
  min-width: 0;
}

.file-name {
  overflow: hidden;
  color: var(--text-primary);
  font-size: 12.5px;
  white-space: nowrap;
  text-overflow: ellipsis;
}

/* 源文件状态点：绿正常 / 黄已更新 / 红已丢失 */
.file-status-dot {
  display: inline-block;
  width: 6px;
  height: 6px;
  margin-right: 6px;
  border-radius: 50%;
  vertical-align: middle;
  background: #4c9e6a;
}

.file-status-dot.is-updated {
  background: #c99a3b;
}

.file-status-dot.is-missing {
  background: #c05b5b;
}

.file-sub {
  color: var(--text-muted);
  font-size: 10.5px;
}

.file-time {
  flex: 0 0 auto;
  color: var(--text-muted);
  font-size: 10.5px;
}

.file-delete {
  display: inline-flex;
  flex: 0 0 auto;
  align-items: center;
  justify-content: center;
  width: 24px;
  height: 24px;
  padding: 0;
  border: none;
  border-radius: 6px;
  background: transparent;
  color: var(--text-muted);
  cursor: pointer;
  opacity: 0.6;
  transition:
    background-color 0.15s ease,
    color 0.15s ease,
    opacity 0.15s ease;
}

.file-row:hover .file-delete,
.file-delete:focus-visible {
  opacity: 1;
}

.file-delete:hover:not(:disabled) {
  background: rgba(185, 85, 85, 0.16);
  color: #d98b8b;
}

.file-delete:disabled {
  cursor: default;
  opacity: 0.35;
}

.file-share {
  display: inline-flex;
  flex: 0 0 auto;
  align-items: center;
  justify-content: center;
  width: 24px;
  height: 24px;
  padding: 0;
  border: none;
  border-radius: 6px;
  background: transparent;
  color: var(--text-muted);
  cursor: pointer;
  opacity: 0.6;
  transition:
    background-color 0.15s ease,
    color 0.15s ease,
    opacity 0.15s ease;
}

.file-row:hover .file-share,
.file-share:focus-visible {
  opacity: 1;
}

.file-share:hover:not(:disabled) {
  background: var(--accent-soft);
  color: var(--accent);
}

.file-share:disabled {
  cursor: default;
  opacity: 0.35;
}

.file-share.sharing {
  background: var(--accent-soft);
  color: var(--accent);
  opacity: 1;
}

.file-sharing {
  flex: 0 0 auto;
  padding: 0 6px;
  border-radius: 999px;
  background: var(--accent-soft);
  color: var(--accent);
  font-size: 10px;
  font-weight: 600;
  line-height: 17px;
  white-space: nowrap;
}

.files-empty {
  display: flex;
  flex: 1;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  gap: 10px;
  min-height: 0;
  padding: 20px;
  color: var(--text-muted);
}

.files-empty svg {
  opacity: 0.7;
}

.files-empty p {
  margin: 0;
  font-size: 12.5px;
  line-height: 1.6;
  text-align: center;
}

/* 应用内确认覆盖层，不使用 window.confirm */
.clear-overlay {
  position: absolute;
  inset: 0;
  z-index: 5;
  display: flex;
  align-items: center;
  justify-content: center;
  padding: 20px;
  background: rgba(12, 12, 20, 0.24);
  backdrop-filter: blur(2px);
  -webkit-backdrop-filter: blur(2px);
  animation: overlay-fade-in 0.16s ease both;
}

.clear-card {
  width: 100%;
  max-width: 280px;
  padding: 14px;
  border: 1px solid var(--divider);
  border-radius: 12px;
  background: var(--panel-bg);
  box-shadow: var(--shadow);
  animation: dialog-pop-in 0.18s ease both;
}

.clear-title {
  margin: 0 0 6px;
  color: var(--text-primary);
  font-size: 12.5px;
  font-weight: 600;
}

.clear-hint {
  margin: 0 0 12px;
  color: var(--text-muted);
  font-size: 11.5px;
  line-height: 1.6;
}

.clear-actions {
  display: flex;
  justify-content: flex-end;
  gap: 8px;
}

.share-card {
  display: flex;
  flex-direction: column;
  width: 100%;
  max-width: 340px;
  max-height: 100%;
  padding: 14px;
  border: 1px solid var(--divider);
  border-radius: 12px;
  background: var(--panel-bg);
  box-shadow: var(--shadow);
  animation: dialog-pop-in 0.18s ease both;
}

.share-url {
  margin: 0 0 4px;
  padding: 6px 8px;
  border-radius: 8px;
  background: var(--surface);
  color: var(--text-primary);
  font-family: ui-monospace, SFMono-Regular, Consolas, monospace;
  font-size: 11px;
  overflow-wrap: anywhere;
  user-select: text;
}

.share-files {
  flex: 1;
  min-height: 0;
  max-height: 180px;
  margin: 8px 0;
  overflow-y: auto;
  border: 1px solid var(--divider);
  border-radius: 8px;
}

.share-file {
  display: flex;
  align-items: center;
  gap: 6px;
  padding: 6px 8px;
}

.share-file + .share-file {
  border-top: 1px solid var(--divider);
}

.share-file-main {
  display: flex;
  flex: 1;
  flex-direction: column;
  gap: 2px;
  min-width: 0;
}

.share-file-name {
  min-width: 0;
  overflow: hidden;
  color: var(--text-primary);
  font-size: 11px;
  white-space: nowrap;
  text-overflow: ellipsis;
}

.share-file-expiry {
  color: var(--text-muted);
  font-size: 10px;
  white-space: nowrap;
}

.share-file-target {
  margin: 0;
  overflow: hidden;
  color: var(--text-secondary);
  font-size: 11.5px;
  white-space: nowrap;
  text-overflow: ellipsis;
}

.share-duration-row {
  display: flex;
  align-items: center;
  gap: 8px;
  margin: 12px 0 8px;
  color: var(--text-secondary);
  font-size: 11.5px;
}

.share-duration-input {
  width: 82px;
  height: 26px;
  padding: 0 8px;
  border: 1px solid var(--divider);
  border-radius: 8px;
  background: var(--surface);
  color: var(--text-primary);
  font-size: 11.5px;
}

.share-duration-input:disabled {
  opacity: 0.45;
}

.share-duration-check {
  display: flex;
  align-items: center;
  gap: 6px;
  margin-bottom: 10px;
  color: var(--text-secondary);
  font-size: 11.5px;
}

.share-used {
  flex: 0 0 auto;
  padding: 0 6px;
  border-radius: 999px;
  background: var(--surface-active);
  color: var(--text-muted);
  font-size: 10px;
  line-height: 18px;
}

.share-error {
  margin: 0 0 10px;
  color: #c46a6a;
  font-size: 11.5px;
  line-height: 1.6;
}

.share-stop {
  flex: 0 0 auto;
  height: 22px;
  padding: 0 8px;
  border: 1px solid transparent;
  border-radius: 6px;
  background: transparent;
  color: var(--text-muted);
  font-size: 10.5px;
  cursor: pointer;
}

.share-stop:hover:not(:disabled) {
  background: rgba(185, 85, 85, 0.14);
  color: #d98b8b;
}

.share-stop:disabled {
  cursor: default;
  opacity: 0.4;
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

.plain-btn:hover {
  background: var(--surface-hover);
  color: var(--text-primary);
}

.danger-btn {
  border-color: transparent;
  background: #b95555;
  color: #fff;
}

.danger-btn:hover {
  background: #a64848;
}
</style>
