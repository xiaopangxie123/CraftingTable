<script setup lang="ts">
import {
  computed,
  nextTick,
  onActivated,
  onDeactivated,
  onMounted,
  onUnmounted,
  ref,
  watch,
} from 'vue'
import { open, save as saveFileDialog } from '@tauri-apps/plugin-dialog'
import { sendNotification } from '@tauri-apps/plugin-notification'
import { listen } from '@tauri-apps/api/event'
import type { UnlistenFn } from '@tauri-apps/api/event'
import { convertFileSrc } from '@tauri-apps/api/core'
import {
  aiApplyMerge,
  aiApplyCategories,
  aiApplyTags,
  aiContinueNote,
  aiPolishNote,
  aiSuggestNotes,
  aiSuggestTtl,
  exportNoteMarkdown,
  getStorageInfo,
  listNotes,
  listTempNotes,
  ocrClipboardImage,
  ocrImage,
  pushClipboardText,
  saveClipboardImage,
  saveImageData,
} from '../../lib/api'
import {
  registerContextActions,
  registerPasteHandler,
} from '../../lib/contextActions'
import { extractTaskLines, renderMarkdown, toggleTaskAt } from '../../lib/markdown'
import type {
  AiCategorySuggestion,
  AiNoteSuggestion,
  AiTagSuggestion,
  Note,
  NoteKind,
  TempNote,
  ViewMode,
} from '../../lib/types'
import { useNotesStore } from '../../stores/notes'
import { useSettingsStore } from '../../stores/settings'
import { useUiStore } from '../../stores/ui'
import { t } from '../../lib/i18n'

const store = useNotesStore()
const settingsStore = useSettingsStore()
const uiStore = useUiStore()

const kind = ref<NoteKind | null>(null)
const selectedId = ref<number | null>(null)
const title = ref('')
const content = ref('')
/// 用户是否手动改过标题；未改过时继续按内容首行自动推导
const titleEdited = ref(false)
/// 标题输入版本，用于避免迟到的保存响应覆盖正在输入的内容
let titleVersion = 0
/// 当前便签分类：手动输入或采用 AI 分类建议
const category = ref('')
const mode = ref<ViewMode>('edit')
const errorMessage = ref('')
const confirmDelete = ref(false)
const exporting = ref(false)
const promoting = ref(false)
const batchDeleting = ref(false)
/// 正在撤销最近一次便签删除
const undoingNote = ref(false)
/// 正在把正文推入剪贴板
const pushingClipboard = ref(false)
/// 推入成功后的短暂提示
const clipboardPushed = ref(false)
let clipboardPushedTimer = -1

/* ---------- 临时便签停留时间（TTL） ---------- */
/// 停留时间上限：720 小时
const MAX_TTL_SECONDS = 720 * 3600
/// 常用停留时间预设（秒）：5 / 10 / 30 分钟，1 / 2 / 5 小时
const TTL_PRESETS = [300, 600, 1800, 3600, 7200, 18000]
/// 停留时间修改弹窗
const ttlDialogOpen = ref(false)
const ttlInputEl = ref<HTMLInputElement | null>(null)
/// 弹窗内自定义停留数值与单位
const ttlCustomValue = ref('')
const ttlCustomUnit = ref<'hour' | 'minute' | 'second'>('minute')
const ttlDialogError = ref('')
const ttlSaving = ref(false)
/// 当前时间刻度：定时刷新，让到期便签自动变灰
const nowTick = ref(Date.now())
/// AI 推荐的小时数与对应便签 id，防止串到其他便签
const aiTtlSuggestion = ref<number | null>(null)
const aiTtlNoteId = ref<number | null>(null)
let ttlSuggestTimer = -1
let ttlSuggesting = false
let ttlClockTimer = -1
/// 后端便签更新事件的取消函数
const unlistenNoteEvents: UnlistenFn[] = []
/// 图片 OCR 进行中状态，避免重复触发
const ocrLoading = ref(false)
/// 正在保存剪贴板图片，防止重复插入
const insertingImage = ref(false)
/// 数据目录根路径，用于把 Markdown 中的 images/ 相对路径解析为可访问地址
const storageRoot = ref('')
/// 多选升华：勾选的临时便签 id
const checkedTempIds = ref<number[]>([])
/// 多选删除：勾选的永久便签 id
const checkedPermanentIds = ref<number[]>([])
const confirmBatchDelete = ref(false)
/// 临时便签批量删除的内联确认
const confirmTempBatchDelete = ref(false)

/* ---------- AI 整理 ---------- */
const aiOpen = ref(false)
const aiLoading = ref(false)
const aiApplying = ref(false)
const aiError = ref('')
const suggestion = ref<AiNoteSuggestion | null>(null)
/// 勾选的标签建议，键为 `${kind}:${id}`
const checkedTagKeys = ref<string[]>([])
const checkedCategoryKeys = ref<string[]>([])
const checkedMergeIndexes = ref<number[]>([])
const checkedPromoteIds = ref<number[]>([])
const aiEnabled = computed(() => settingsStore.settings.aiEnabled)
const aiSelectedCount = computed(
  () =>
    checkedTagKeys.value.length +
    checkedCategoryKeys.value.length +
    checkedMergeIndexes.value.length +
    checkedPromoteIds.value.length,
)

/* ---------- AI 续写 / 优化描述 ---------- */
const aiWriting = ref(false)

/// 右键菜单只作用于便签正文编辑器
function isNoteEditor(field: HTMLInputElement | HTMLTextAreaElement): boolean {
  return (
    field instanceof HTMLTextAreaElement && field.dataset.noteEditor === 'true'
  )
}

async function runAiRewrite(mode: 'continue' | 'polish') {
  if (aiWriting.value) {
    return
  }
  if (!settingsStore.settings.aiEnabled) {
    showError(
      t('AI 处理', 'AI action'),
      new Error(t('请先在设置中启用 AI', 'Enable AI in Settings first')),
    )
    return
  }

  const source = content.value.trim()
  if (!source) {
    showError(
      t('AI 处理', 'AI action'),
      new Error(t('便签内容为空', 'The note is empty')),
    )
    return
  }

  aiWriting.value = true
  try {
    const result =
      mode === 'continue'
        ? await aiContinueNote(source)
        : await aiPolishNote(source)
    const text = result.trim()
    if (!text) {
      showError(
        t('AI 处理失败', 'AI request failed'),
        new Error(t('AI 返回内容为空', 'AI returned empty content')),
      )
      return
    }
    content.value =
      mode === 'continue' ? `${content.value.trimEnd()}\n${text}` : text
    scheduleSave()
  } catch (error) {
    showError(t('AI 处理失败', 'AI request failed'), error)
  } finally {
    aiWriting.value = false
  }
}

/// 注册正文编辑器的扩展右键菜单，组件卸载时注销
const disposeContextActions = registerContextActions([
  {
    id: 'ai-continue-note',
    label: () => t('AI 续写', 'AI continue'),
    match: isNoteEditor,
    disabled: () => !settingsStore.settings.aiEnabled || aiWriting.value,
    run: () => runAiRewrite('continue'),
  },
  {
    id: 'ai-polish-note',
    label: () => t('AI 优化描述', 'AI polish description'),
    match: isNoteEditor,
    disabled: () => !settingsStore.settings.aiEnabled || aiWriting.value,
    run: () => runAiRewrite('polish'),
  },
])

const textareaEl = ref<HTMLTextAreaElement | null>(null)
const previewEl = ref<HTMLDivElement | null>(null)

const tempNotes = computed(() => store.temp)
const permanentNotes = computed(() => store.permanent)

interface NoteGroup<T> {
  key: string
  label: string
  notes: T[]
}

/// 按分类分组，保持原有排序；置顶便签单独成组放在最前，未分类固定放在最后
function groupByCategory<T extends { category: string; pinned: boolean }>(
  notes: T[],
): NoteGroup<T>[] {
  const groups = new Map<string, NoteGroup<T>>()
  const pinned: T[] = []
  for (const note of notes) {
    if (note.pinned) {
      pinned.push(note)
      continue
    }
    const category = note.category.trim()
    const key = category || '__none__'
    let group = groups.get(key)
    if (!group) {
      group = { key, label: category || t('未分类', 'Uncategorized'), notes: [] }
      groups.set(key, group)
    }
    group.notes.push(note)
  }
  const result = [...groups.values()]
  const emptyIndex = result.findIndex((group) => group.key === '__none__')
  if (emptyIndex >= 0) {
    const [empty] = result.splice(emptyIndex, 1)
    result.push(empty)
  }
  if (pinned.length > 0) {
    result.unshift({ key: '__pinned__', label: t('置顶', 'Pinned'), notes: pinned })
  }
  return result
}

const tempGroups = computed(() => groupByCategory(store.temp))
const permanentGroups = computed(() => groupByCategory(store.permanent))

const selectedNote = computed<Note | TempNote | null>(() => {
  if (kind.value === 'temp') {
    return store.temp.find((note) => note.id === selectedId.value) ?? null
  }
  if (kind.value === 'permanent') {
    return store.permanent.find((note) => note.id === selectedId.value) ?? null
  }
  return null
})
const kindLabel = computed(() =>
  kind.value === 'temp'
    ? t('临时', 'Temporary')
    : kind.value === 'permanent'
      ? t('永久', 'Permanent')
      : '',
)
/// 把渲染结果中指向 images/ 的相对图片地址改写为资源协议地址
function resolveMarkdownImages(html: string): string {
  const base = storageRoot.value.replace(/[\\/]+$/, '')
  if (!base) {
    return html
  }
  const separator = base.includes('\\') ? '\\' : '/'
  const template = document.createElement('template')
  template.innerHTML = html
  template.content.querySelectorAll<HTMLImageElement>('img').forEach((img) => {
    const source = img.getAttribute('src') ?? ''
    if (!source.startsWith('images/')) {
      return
    }
    const name = source.slice('images/'.length)
    // 只解析 images 目录下的单层文件名，避免越出数据目录
    if (!name || name.includes('/') || name.includes('\\') || name.includes('..')) {
      return
    }
    img.setAttribute(
      'src',
      convertFileSrc(`${base}${separator}images${separator}${name}`),
    )
  })
  return template.innerHTML
}

const previewHtml = computed(() =>
  resolveMarkdownImages(renderMarkdown(content.value)),
)
const hasSelection = computed(() => selectedNote.value !== null)

const SAVE_DELAY = 500

let saveTimer = -1
let dirty = false
let saveVersion = 0
let detachCheckboxes: (() => void) | null = null

function showError(action: string, error: unknown) {
  const detail = error instanceof Error ? error.message : String(error)
  errorMessage.value = t('{action}：{detail}', '{action}: {detail}', {
    action,
    detail,
  })
  console.warn(`[notes] ${action}`, error)
}

/// 两个便签列表容器，用于置顶时计算行位置做 FLIP 动画
const tempListEl = ref<HTMLElement | null>(null)
/// 左侧便签列表区域，用于判断 Ctrl+V 是否发生在列表内
const listPanelsEl = ref<HTMLElement | null>(null)
const permListEl = ref<HTMLElement | null>(null)

/// 置顶 / 取消置顶后的 FLIP 动画：被操作的行滑到新位置，其余行平滑让位
async function animatePinMove(
  container: HTMLElement | null,
  pinId: number,
  action: () => Promise<unknown>,
) {
  const reduceMotion = window.matchMedia('(prefers-reduced-motion: reduce)').matches
  const rowsBefore = new Map<number, number>()
  if (!reduceMotion && container) {
    container
      .querySelectorAll<HTMLElement>('.note-row[data-note-id]')
      .forEach((row) => {
        rowsBefore.set(Number(row.dataset.noteId), row.getBoundingClientRect().top)
      })
  }

  await action()
  await nextTick()

  if (reduceMotion || !container) {
    return
  }

  container
    .querySelectorAll<HTMLElement>('.note-row[data-note-id]')
    .forEach((row) => {
      const id = Number(row.dataset.noteId)
      const prevTop = rowsBefore.get(id)
      if (prevTop === undefined) {
        return
      }
      const deltaY = prevTop - row.getBoundingClientRect().top
      if (Math.abs(deltaY) < 1) {
        return
      }
      if (id === pinId) {
        // 被置顶的行滑过其他行时保持在上层
        row.style.position = 'relative'
        row.style.zIndex = '1'
      }
      // 临时关闭过渡，避免与位移动画叠加
      row.style.transition = 'none'
      const animation = row.animate(
        [{ transform: `translateY(${deltaY}px)` }, { transform: 'none' }],
        { duration: 280, easing: 'cubic-bezier(0.22, 1, 0.36, 1)' },
      )
      animation.finished
        .catch(() => {})
        .finally(() => {
          row.style.transition = ''
        })
    })
}

/// 切换临时便签置顶
async function toggleTempPin(note: TempNote) {
  try {
    await animatePinMove(tempListEl.value, note.id, () =>
      store.toggleTempPin(note.id, !note.pinned),
    )
  } catch (error) {
    showError(t('置顶临时便签失败', 'Failed to pin temporary note'), error)
  }
}

/// 切换永久便签置顶
async function togglePermanentPin(note: Note) {
  try {
    await animatePinMove(permListEl.value, note.id, () =>
      store.togglePermanentPin(note.id, !note.pinned),
    )
  } catch (error) {
    showError(t('置顶便签失败', 'Failed to pin note'), error)
  }
}

function formatUpdatedAt(timestamp: number): string {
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
  const dayDiff = Math.round((startOfToday - startOfDate) / 86400000)

  if (dayDiff <= 0) {
    const hours = String(date.getHours()).padStart(2, '0')
    const minutes = String(date.getMinutes()).padStart(2, '0')
    return `${hours}:${minutes}`
  }
  if (dayDiff === 1) {
    return t('昨天', 'Yesterday')
  }
  if (dayDiff < 7) {
    return t('{count} 天前', '{count} days ago', { count: dayDiff })
  }
  return `${date.getMonth() + 1}/${date.getDate()}`
}

async function focusEditor() {
  await nextTick()
  textareaEl.value?.focus()
}

function noteExists(noteKind: NoteKind, id: number): boolean {
  return noteKind === 'temp'
    ? store.temp.some((note) => note.id === id)
    : store.permanent.some((note) => note.id === id)
}

function scheduleSave() {
  dirty = true
  if (saveTimer !== -1) {
    window.clearTimeout(saveTimer)
  }
  saveTimer = window.setTimeout(() => {
    void flushSave()
  }, SAVE_DELAY)
}

/// 立即保存挂起的修改；临时便签同步到 Rust 内存，永久便签写库
async function flushSave() {
  if (saveTimer !== -1) {
    window.clearTimeout(saveTimer)
    saveTimer = -1
  }

  const id = selectedId.value
  const currentKind = kind.value
  if (!dirty || id === null || currentKind === null) {
    return
  }

  dirty = false
  const version = ++saveVersion
  const payload = content.value
  const payloadCategory = category.value
  const payloadTitle = titleEdited.value ? title.value : undefined
  const payloadTitleVersion = titleVersion

  try {
    const saved =
      currentKind === 'temp'
        ? await store.updateTemp(id, payload, undefined, payloadCategory, payloadTitle)
        : await store.savePermanent(id, payload, payloadCategory, payloadTitle)
    if (version !== saveVersion) {
      return
    }
    // 未在保存期间继续改标题时，同步后端规范化后的标题（含自动推导结果）
    if (
      selectedId.value === id &&
      kind.value === currentKind &&
      titleVersion === payloadTitleVersion
    ) {
      title.value = saved.title
    }
    errorMessage.value = ''
    if (currentKind === 'temp') {
      // 内容稳定落盘后再等 3 秒，避免每次按键都消耗 Token
      scheduleTtlSuggestion()
    }
  } catch (error) {
    if (version !== saveVersion) {
      return
    }
    // 便签已被删除时，忽略迟到的保存失败
    if (!noteExists(currentKind, id)) {
      return
    }
    dirty = true
    showError(t('保存便签失败', 'Failed to save note'), error)
  }
}

/// 与 Rust derive_title 保持一致，用于判断当前标题是否被手动固定
function deriveTitle(content: string): string {
  const line = content
    .split(/\r?\n/)
    .map((value) => value.trimStart())
    .find((value) => value.trim().length > 0)
    ?.trim()
  if (!line) {
    return '未命名便签'
  }
  return Array.from(line).slice(0, 40).join('')
}

function loadEditor(
  note: Note | TempNote,
  noteKind: NoteKind,
  focusAfter = true,
) {
  selectedId.value = note.id
  kind.value = noteKind
  title.value = note.title
  // 非空且与内容首行不一致时，说明是用户固定过的标题，重新选中后仍需保留
  titleEdited.value =
    note.title.trim().length > 0 &&
    note.title !== deriveTitle(note.content)
  content.value = note.content
  category.value = note.category ?? ''
  // 只有临时便签有停留时间
  ttlDialogOpen.value = false
  ttlDialogError.value = ''
  cancelTtlSuggestion()
  nowTick.value = Date.now()
  mode.value = 'edit'
  confirmDelete.value = false
  errorMessage.value = ''
  if (focusAfter) {
    void focusEditor()
  }
}

function clearSelection() {
  selectedId.value = null
  kind.value = null
  title.value = ''
  titleEdited.value = false
  content.value = ''
  category.value = ''
  mode.value = 'edit'
  confirmDelete.value = false
  detachPreviewListeners()
}

/// 当前选中项失效时回退到第一条临时便签，其次第一条永久便签
function ensureSelection() {
  if (selectedNote.value) {
    return
  }
  const [temp] = store.temp
  if (temp) {
    loadEditor(temp, 'temp')
    return
  }
  const [permanent] = store.permanent
  if (permanent) {
    loadEditor(permanent, 'permanent')
    return
  }
  clearSelection()
}

async function loadNotes() {
  try {
    await store.loadAll()
    ensureSelection()
  } catch (error) {
    showError(t('加载便签失败', 'Failed to load notes'), error)
  }
}

/// 外部新增便签（收取 / 宏 / AI）时只合并新条目，避免覆盖正在编辑的本地内容
async function syncExternalNotes() {
  try {
    const [permanent, temp] = await Promise.all([listNotes(), listTempNotes()])
    const knownTemp = new Set(store.temp.map((note) => note.id))
    const addedTemp = temp.filter((note) => !knownTemp.has(note.id))
    if (addedTemp.length > 0) {
      store.temp = [...addedTemp, ...store.temp]
    }
    const knownPermanent = new Set(store.permanent.map((note) => note.id))
    const addedPermanent = permanent.filter(
      (note) => !knownPermanent.has(note.id),
    )
    if (addedPermanent.length > 0) {
      store.permanent = [...addedPermanent, ...store.permanent]
    }
  } catch (error) {
    console.warn('[notes] 同步外部便签失败', error)
  }
}

/// 消费剪贴板「存为便签」请求：选中并聚焦新建的临时便签
function applyPendingFocus() {
  const id = uiStore.consumeFocusTemp()
  if (id === null) {
    return
  }
  const note = store.temp.find((item) => item.id === id)
  if (note) {
    loadEditor(note, 'temp')
  }
}

async function selectNote(noteKind: NoteKind, id: number) {
  if (kind.value === noteKind && selectedId.value === id) {
    return
  }
  await flushSave()
  const note =
    noteKind === 'temp'
      ? store.temp.find((item) => item.id === id)
      : store.permanent.find((item) => item.id === id)
  if (note) {
    loadEditor(note, noteKind)
  }
}

/// 新建便签默认进入临时列表，只写 Rust 内存
async function createTempAction() {
  await flushSave()
  try {
    const note = await store.createTemp()
    loadEditor(note, 'temp')
  } catch (error) {
    showError(t('新建临时便签失败', 'Failed to create temporary note'), error)
  }
}

/// 选择图片 → 云端 OCR → 识别结果直接写入一条临时便签
async function recognizeImageToNote() {
  if (ocrLoading.value) {
    return
  }
  if (!settingsStore.settings.ocrEnabled) {
    showError(
      t('图片文字识别', 'Image text recognition'),
      new Error(t('请先在设置中启用 OCR', 'Enable OCR in Settings first')),
    )
    return
  }

  let picked: string | null
  try {
    const selected = await open({
      multiple: false,
      directory: false,
      filters: [
        {
          name: t('图片', 'Images'),
          extensions: ['png', 'jpg', 'jpeg', 'webp', 'gif', 'bmp'],
        },
      ],
    })
    picked = typeof selected === 'string' ? selected : null
  } catch (error) {
    showError(t('打开图片选择器失败', 'Failed to open the image picker'), error)
    return
  }
  if (!picked) {
    return
  }

  ocrLoading.value = true
  try {
    await flushSave()
    const text = (await ocrImage(picked)).trim()
    if (!text) {
      showError(
        t('图片文字识别', 'Image text recognition'),
        new Error(t('未识别到文字', 'No text recognized')),
      )
      return
    }
    const note = await store.createTemp()
    loadEditor(await store.updateTemp(note.id, text), 'temp')
  } catch (error) {
    showError(t('图片文字识别失败', 'Failed to recognize image text'), error)
  } finally {
    ocrLoading.value = false
  }
}

/// 列表区域 Ctrl+V：识别剪贴板图片中的文字并新建临时便签
async function recognizeClipboardImageToNote() {
  if (ocrLoading.value) {
    return
  }
  if (!settingsStore.settings.ocrEnabled) {
    showError(
      t('图片文字识别', 'Image text recognition'),
      new Error(t('请先在设置中启用 OCR', 'Enable OCR in Settings first')),
    )
    return
  }

  ocrLoading.value = true
  try {
    await flushSave()
    const text = (await ocrClipboardImage()).trim()
    if (!text) {
      showError(
        t('图片文字识别', 'Image text recognition'),
        new Error(t('未识别到文字', 'No text recognized')),
      )
      return
    }
    const note = await store.createTemp()
    loadEditor(await store.updateTemp(note.id, text), 'temp')
  } catch (error) {
    showError(t('图片文字识别失败', 'Failed to recognize image text'), error)
  } finally {
    ocrLoading.value = false
  }
}

/// 当前焦点是否在文本输入控件内；复选框等按钮类控件不算
function isTextEntryFocused(): boolean {
  const element = document.activeElement
  if (element instanceof HTMLTextAreaElement) {
    return true
  }
  if (element instanceof HTMLInputElement) {
    return ![
      'checkbox',
      'radio',
      'button',
      'submit',
      'reset',
      'range',
      'color',
    ].includes(element.type)
  }
  return element instanceof HTMLElement && element.isContentEditable
}

/// 焦点在便签列表区域时按 Ctrl+V：读取剪贴板图片并 OCR
function onNotesKeydown(event: KeyboardEvent) {
  // 其他监听器已处理或按住不放的重复按键直接忽略，避免重复识别
  if (event.defaultPrevented || event.repeat) {
    return
  }
  if (uiStore.activeTab !== 'notes' || uiStore.settingsOpen) {
    return
  }
  if (!(event.ctrlKey || event.metaKey) || event.shiftKey || event.altKey) {
    return
  }
  const key = event.key.toLowerCase()
  if (key === 'z') {
    // 文本输入框内保留原生文本撤销；预览、列表或空白处才撤销便签删除
    if (isTextEntryFocused() || ttlDialogOpen.value || aiOpen.value) {
      return
    }
    event.preventDefault()
    void undoLastNoteDelete()
    return
  }
  if (key !== 'v' || isTextEntryFocused()) {
    return
  }
  const active = document.activeElement
  const inList =
    active === document.body ||
    (active instanceof Node && listPanelsEl.value?.contains(active))
  if (!inList) {
    return
  }
  event.preventDefault()
  void recognizeClipboardImageToNote()
}

/// 挂在 window 上的监听器引用，保证热更新或重建时只保留最新一个监听
const NOTES_KEYDOWN_HANDLER = '__craftingTableNotesKeydown'

function mountNotesKeydown() {
  const holder = window as unknown as Record<string, unknown>
  const previous = holder[NOTES_KEYDOWN_HANDLER]
  if (typeof previous === 'function') {
    window.removeEventListener('keydown', previous as EventListener)
  }
  holder[NOTES_KEYDOWN_HANDLER] = onNotesKeydown
  window.addEventListener('keydown', onNotesKeydown)
}

function unmountNotesKeydown() {
  window.removeEventListener('keydown', onNotesKeydown)
  const holder = window as unknown as Record<string, unknown>
  if (holder[NOTES_KEYDOWN_HANDLER] === onNotesKeydown) {
    delete holder[NOTES_KEYDOWN_HANDLER]
  }
}

function readFileAsDataUrl(file: File): Promise<string> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader()
    reader.onload = () => resolve(String(reader.result))
    reader.onerror = () =>
      reject(new Error(t('读取图片失败', 'Failed to read the image')))
    reader.readAsDataURL(file)
  })
}

/// 在正文光标处插入 Markdown 片段，插入后恢复光标并保存
function insertMarkdownAtCursor(snippet: string) {
  const element = textareaEl.value
  const start = element?.selectionStart ?? content.value.length
  const end = element?.selectionEnd ?? start
  const before = content.value.slice(0, start)
  const after = content.value.slice(end)
  // 图片语法独占一行，避免与相邻文字粘连
  const prefix = before && !before.endsWith('\n') ? '\n' : ''
  const suffix = after && !after.startsWith('\n') ? '\n' : ''
  const inserted = `${prefix}${snippet}${suffix}`
  content.value = `${before}${inserted}${after}`
  scheduleSave()
  void nextTick(() => {
    const target = textareaEl.value
    if (!target) {
      return
    }
    const cursor = start + inserted.length
    target.focus()
    target.setSelectionRange(cursor, cursor)
  })
}

/// 编辑器 Ctrl+V：剪贴板里是图片时保存到数据目录并插入 Markdown 图片语法
async function handleEditorPaste(event: ClipboardEvent) {
  const items = event.clipboardData?.items
  if (!items) {
    return
  }
  // 剪贴板同时带文本时按普通文本粘贴处理，只有纯图片才插入图片
  if ((event.clipboardData?.getData('text/plain') ?? '').length > 0) {
    return
  }
  const imageItem = Array.from(items).find(
    (item) => item.kind === 'file' && item.type.startsWith('image/'),
  )
  if (!imageItem) {
    return
  }
  const file = imageItem.getAsFile()
  if (!file) {
    return
  }
  event.preventDefault()
  if (insertingImage.value) {
    return
  }

  insertingImage.value = true
  try {
    const dataUrl = await readFileAsDataUrl(file)
    const saved = await saveImageData(dataUrl)
    insertMarkdownAtCursor(`![image](${saved.relativePath})`)
  } catch (error) {
    showError(t('插入图片失败', 'Failed to insert image'), error)
  } finally {
    insertingImage.value = false
  }
}

/// 读取系统剪贴板图片并保存到数据目录，在光标处插入 Markdown 图片语法
async function insertClipboardImageAtCursor() {
  if (insertingImage.value) {
    return
  }
  insertingImage.value = true
  try {
    const saved = await saveClipboardImage()
    insertMarkdownAtCursor(`![image](${saved.relativePath})`)
  } catch (error) {
    showError(t('插入图片失败', 'Failed to insert image'), error)
  } finally {
    insertingImage.value = false
  }
}

/// 右键「粘贴」：剪贴板没有文本时把图片保存并插入便签正文
const disposePasteHandler = registerPasteHandler(async (field) => {
  if (!isNoteEditor(field) || textareaEl.value !== field) {
    return false
  }
  await insertClipboardImageAtCursor()
  return true
})

/// 读取当前数据目录，供预览区解析 images/ 相对路径
async function loadStorageRoot() {
  try {
    storageRoot.value = (await getStorageInfo()).currentPath
  } catch (error) {
    console.warn('[notes] 读取数据目录失败', error)
  }
}

function onInput(event: Event) {
  content.value = (event.target as HTMLTextAreaElement).value
  scheduleSave()
}

function onTitleInput() {
  // 清空标题时回到自动推导模式，后续正文修改仍会更新标题
  titleEdited.value = title.value.trim().length > 0
  titleVersion += 1
  scheduleSave()
}

function detachPreviewListeners() {
  detachCheckboxes?.()
  detachCheckboxes = null
}

function handleCheckboxToggle(index: number) {
  const line = extractTaskLines(content.value)[index]
  if (line === undefined) {
    return
  }
  content.value = toggleTaskAt(content.value, line)
  scheduleSave()
}

function bindCheckboxes() {
  detachPreviewListeners()
  const root = previewEl.value
  if (!root) {
    return
  }

  const boxes = Array.from(
    root.querySelectorAll<HTMLInputElement>('input[type="checkbox"]'),
  )
  const handlers: Array<{ element: HTMLInputElement; handler: () => void }> = []

  boxes.forEach((box, index) => {
    box.disabled = false
    box.removeAttribute('disabled')
    const handler = () => handleCheckboxToggle(index)
    box.addEventListener('change', handler)
    handlers.push({ element: box, handler })
  })

  detachCheckboxes = () => {
    for (const item of handlers) {
      item.element.removeEventListener('change', item.handler)
    }
  }
}

async function refreshPreview() {
  await nextTick()
  bindCheckboxes()
}

async function setMode(next: ViewMode) {
  if (next === mode.value) {
    return
  }

  if (next === 'preview') {
    await flushSave()
    mode.value = 'preview'
    await refreshPreview()
  } else {
    mode.value = 'edit'
    detachPreviewListeners()
    await focusEditor()
  }
}

function toggleTempCheck(id: number) {
  checkedTempIds.value = checkedTempIds.value.includes(id)
    ? checkedTempIds.value.filter((item) => item !== id)
    : [...checkedTempIds.value, id]
  if (checkedTempIds.value.length === 0) {
    confirmTempBatchDelete.value = false
  }
}

/// 临时便签是否已全选
const allTempsChecked = computed(
  () =>
    tempNotes.value.length > 0 &&
    checkedTempIds.value.length === tempNotes.value.length,
)

/// 永久便签是否已全选
const allPermanentsChecked = computed(
  () =>
    permanentNotes.value.length > 0 &&
    checkedPermanentIds.value.length === permanentNotes.value.length,
)

/// 全选 / 取消全选临时便签
function toggleSelectAllTemps() {
  checkedTempIds.value = allTempsChecked.value
    ? []
    : tempNotes.value.map((note) => note.id)
  if (checkedTempIds.value.length === 0) {
    confirmTempBatchDelete.value = false
  }
}

/// 全选 / 取消全选永久便签
function toggleSelectAllPermanents() {
  checkedPermanentIds.value = allPermanentsChecked.value
    ? []
    : permanentNotes.value.map((note) => note.id)
  if (checkedPermanentIds.value.length === 0) {
    confirmBatchDelete.value = false
  }
}

function togglePermanentCheck(id: number) {
  checkedPermanentIds.value = checkedPermanentIds.value.includes(id)
    ? checkedPermanentIds.value.filter((item) => item !== id)
    : [...checkedPermanentIds.value, id]
}

/// 批量删除永久便签：确认后事务删除，必要时切换当前选中项
async function deleteCheckedPermanents() {
  const ids = [...checkedPermanentIds.value]
  if (ids.length === 0 || batchDeleting.value) {
    return
  }

  batchDeleting.value = true
  confirmBatchDelete.value = false

  const selectedWillBeDeleted =
    kind.value === 'permanent' &&
    selectedId.value !== null &&
    ids.includes(selectedId.value)

  // 当前编辑项即将被删：取消挂起的保存，避免迟到响应写回
  if (selectedWillBeDeleted) {
    if (saveTimer !== -1) {
      window.clearTimeout(saveTimer)
      saveTimer = -1
    }
    dirty = false
    saveVersion += 1
  }

  const index = store.permanent.findIndex(
    (note) => note.id === selectedId.value,
  )

  try {
    await store.removePermanents(ids)
  } catch (error) {
    if (selectedWillBeDeleted) {
      dirty = true
    }
    showError(t('批量删除便签失败', 'Failed to delete selected notes'), error)
    return
  } finally {
    batchDeleting.value = false
  }

  checkedPermanentIds.value = checkedPermanentIds.value.filter(
    (id) => !ids.includes(id),
  )

  if (!selectedWillBeDeleted) {
    errorMessage.value = ''
    return
  }

  const next =
    store.permanent[Math.min(Math.max(index, 0), store.permanent.length - 1)]
  if (next) {
    loadEditor(next, 'permanent')
  } else {
    const [temp] = store.temp
    if (temp) {
      loadEditor(temp, 'temp')
    } else {
      clearSelection()
    }
  }
  errorMessage.value = ''
}

/// 批量删除临时便签：确认后清空内存，必要时切换当前选中项
async function deleteCheckedTemps() {
  const ids = [...checkedTempIds.value]
  if (ids.length === 0 || batchDeleting.value) {
    return
  }

  batchDeleting.value = true
  confirmTempBatchDelete.value = false

  const selectedWillBeDeleted =
    kind.value === 'temp' &&
    selectedId.value !== null &&
    ids.includes(selectedId.value)

  // 当前编辑项即将被删：取消挂起的保存，避免迟到响应写回
  if (selectedWillBeDeleted) {
    if (saveTimer !== -1) {
      window.clearTimeout(saveTimer)
      saveTimer = -1
    }
    dirty = false
    saveVersion += 1
  }

  const index = store.temp.findIndex((note) => note.id === selectedId.value)

  try {
    await store.removeTemps(ids)
  } catch (error) {
    if (selectedWillBeDeleted) {
      dirty = true
    }
    showError(
      t('批量删除临时便签失败', 'Failed to delete selected temporary notes'),
      error,
    )
    return
  } finally {
    batchDeleting.value = false
  }

  checkedTempIds.value = checkedTempIds.value.filter(
    (id) => !ids.includes(id),
  )

  if (!selectedWillBeDeleted) {
    errorMessage.value = ''
    return
  }

  const next = store.temp[Math.min(Math.max(index, 0), store.temp.length - 1)]
  if (next) {
    loadEditor(next, 'temp')
  } else {
    const [permanent] = store.permanent
    if (permanent) {
      loadEditor(permanent, 'permanent')
    } else {
      clearSelection()
    }
  }
  errorMessage.value = ''
}

/// 撤销最近一次便签删除；没有可撤销操作时忽略
async function undoLastNoteDelete() {
  if (undoingNote.value) {
    return
  }
  undoingNote.value = true
  try {
    const result = await store.undoDelete()
    if (!result || result.ids.length === 0) {
      return
    }
    const targetId = result.ids[0]
    if (result.kind === 'temp') {
      const restored = store.temp.find((note) => note.id === targetId)
      if (restored) {
        loadEditor(restored, 'temp', false)
      }
    } else {
      const restored = store.permanent.find((note) => note.id === targetId)
      if (restored) {
        loadEditor(restored, 'permanent', false)
      }
    }
    errorMessage.value = ''
  } catch (error) {
    showError(t('撤销失败', 'Undo failed'), error)
  } finally {
    undoingNote.value = false
  }
}

/// 升华失败时发送系统通知，配合 Rust 侧日志与事务回滚
async function notifyPromoteFailure(message: string) {
  try {
    await sendNotification({
      title: t('升华便签失败', 'Failed to promote note'),
      body: message,
    })
  } catch (error) {
    console.warn('[notes] 发送升华失败通知失败', error)
  }
}

/// 升华一批临时便签：先落盘编辑器内容，再事务写入 SQLite
async function promoteTempIds(ids: number[]) {
  const unique = [...new Set(ids)]
  if (unique.length === 0 || promoting.value) {
    return
  }

  promoting.value = true
  await flushSave()

  try {
    const created = await store.promote(unique)
    checkedTempIds.value = checkedTempIds.value.filter(
      (id) => !unique.includes(id),
    )

    const selectedWasPromoted =
      kind.value === 'temp' &&
      selectedId.value !== null &&
      unique.includes(selectedId.value)
    if (selectedWasPromoted) {
      const promotedId = created[0]
      const promoted =
        promotedId === undefined
          ? undefined
          : store.permanent.find((note) => note.id === promotedId)
      if (promoted) {
        loadEditor(promoted, 'permanent')
      } else {
        ensureSelection()
      }
    }
    errorMessage.value = ''
  } catch (error) {
    showError(t('升华便签失败', 'Failed to promote note'), error)
    const detail = error instanceof Error ? error.message : String(error)
    void notifyPromoteFailure(detail)
  } finally {
    promoting.value = false
  }
}

function promoteOne(id: number) {
  void promoteTempIds([id])
}

function promoteChecked() {
  void promoteTempIds(checkedTempIds.value)
}

/// 另存为：写入用户选定路径的 .md，不改变临时/永久状态
async function exportSelected() {
  if (!hasSelection.value || exporting.value) {
    return
  }

  await flushSave()

  const safeTitle = (selectedNote.value?.title || t('未命名便签', 'Untitled Note'))
    .replace(/[\\/:*?"<>|]/g, '_')
    .slice(0, 40)
  exporting.value = true
  try {
    const path = await saveFileDialog({
      defaultPath: `${safeTitle}.md`,
      filters: [{ name: 'Markdown', extensions: ['md'] }],
    })
    if (!path) {
      return
    }
    await exportNoteMarkdown(path, content.value)
    errorMessage.value = ''
  } catch (error) {
    showError(t('另存为失败', 'Failed to save as'), error)
  } finally {
    exporting.value = false
  }
}

/* ---------- 推入剪贴板 ---------- */

/// 把当前便签正文写入系统剪贴板并加入剪贴板历史
async function pushToClipboard() {
  if (pushingClipboard.value || clipboardPushed.value) {
    return
  }
  if (!content.value.trim()) {
    showError(
      t('推入剪贴板失败', 'Failed to push to clipboard'),
      new Error(t('便签内容为空', 'The note is empty')),
    )
    return
  }

  pushingClipboard.value = true
  try {
    await pushClipboardText(content.value)
    errorMessage.value = ''
    clipboardPushed.value = true
    clipboardPushedTimer = window.setTimeout(() => {
      clipboardPushed.value = false
      clipboardPushedTimer = -1
    }, 1500)
    // 跳到剪贴板页并高亮刚推入的条目
    uiStore.requestClipboardJump()
  } catch (error) {
    showError(t('推入剪贴板失败', 'Failed to push to clipboard'), error)
  } finally {
    pushingClipboard.value = false
  }
}

/* ---------- 停留时间（TTL） ---------- */

/// 到期判断：expiresAt 为空表示不限
function isExpired(note: TempNote): boolean {
  return note.expiresAt !== null && note.expiresAt <= nowTick.value
}

/// 当前选中的临时便签；仅便签页使用
const selectedTempNote = computed<TempNote | null>(() => {
  if (kind.value !== 'temp' || selectedId.value === null) {
    return null
  }
  return store.temp.find((note) => note.id === selectedId.value) ?? null
})

const currentExpired = computed(() => {
  const note = selectedTempNote.value
  return (
    note !== null &&
    note.expiresAt !== null &&
    note.expiresAt <= nowTick.value
  )
})

/// 取消挂起的 AI 停留时间判断，并清空旧建议
function cancelTtlSuggestion() {
  if (ttlSuggestTimer !== -1) {
    window.clearTimeout(ttlSuggestTimer)
    ttlSuggestTimer = -1
  }
  aiTtlSuggestion.value = null
  aiTtlNoteId.value = null
}

/// 把秒数格式化为可读的停留时间，例如「1 小时 30 分钟」「45 秒」
function formatTtlDuration(seconds: number): string {
  const hours = Math.floor(seconds / 3600)
  const minutes = Math.floor((seconds % 3600) / 60)
  const secs = seconds % 60
  const parts: string[] = []
  if (hours > 0) {
    parts.push(t('{n} 小时', '{n}h', { n: hours }))
  }
  if (minutes > 0) {
    parts.push(t('{n} 分钟', '{n}m', { n: minutes }))
  }
  if (secs > 0) {
    parts.push(t('{n} 秒', '{n}s', { n: secs }))
  }
  return parts.join(' ')
}

/// 当前临时便签的停留时间展示文本
const ttlDisplay = computed(() => {
  const note = selectedTempNote.value
  if (!note || note.ttlSeconds === null) {
    return t('不限', 'Unlimited')
  }
  return formatTtlDuration(note.ttlSeconds)
})

/// 当前临时便签是否设置了停留时间
const hasTtl = computed(() => {
  const note = selectedTempNote.value
  return note !== null && note.ttlSeconds !== null
})

/// 秒数换算为弹窗内最合适的单位，便于继续微调
function ttlToInput(seconds: number): {
  value: string
  unit: 'hour' | 'minute' | 'second'
} {
  if (seconds % 3600 === 0) {
    return { value: String(seconds / 3600), unit: 'hour' }
  }
  if (seconds % 60 === 0) {
    return { value: String(seconds / 60), unit: 'minute' }
  }
  return { value: String(seconds), unit: 'second' }
}

function openTtlDialog() {
  if (kind.value !== 'temp' || selectedId.value === null) {
    return
  }
  const seconds = selectedTempNote.value?.ttlSeconds ?? null
  if (seconds !== null) {
    const initial = ttlToInput(seconds)
    ttlCustomValue.value = initial.value
    ttlCustomUnit.value = initial.unit
  } else {
    ttlCustomValue.value = ''
    ttlCustomUnit.value = 'minute'
  }
  ttlDialogError.value = ''
  ttlDialogOpen.value = true
  void nextTick(() => {
    ttlInputEl.value?.focus()
    ttlInputEl.value?.select()
  })
}

function closeTtlDialog() {
  if (ttlSaving.value) {
    return
  }
  ttlDialogOpen.value = false
  ttlDialogError.value = ''
}

/// 设置停留时间；seconds 为 null 表示不限
async function applyTtlSeconds(seconds: number | null) {
  if (kind.value !== 'temp' || selectedId.value === null) {
    return
  }
  const id = selectedId.value
  ttlSaving.value = true
  try {
    await store.setTempTtl(id, seconds)
    cancelTtlSuggestion()
    errorMessage.value = ''
    ttlDialogOpen.value = false
    ttlDialogError.value = ''
  } catch (error) {
    if (ttlDialogOpen.value) {
      ttlDialogError.value =
        error instanceof Error ? error.message : String(error)
    } else {
      showError(t('设置停留时间失败', 'Failed to set keep time'), error)
    }
  } finally {
    ttlSaving.value = false
  }
}

/// 从弹窗自定义输入换算秒数并应用
function confirmTtlCustom() {
  const raw = ttlCustomValue.value.trim()
  const value = Number(raw)
  const multiplier =
    ttlCustomUnit.value === 'hour'
      ? 3600
      : ttlCustomUnit.value === 'minute'
        ? 60
        : 1
  if (
    raw === '' ||
    !Number.isFinite(value) ||
    !Number.isInteger(value) ||
    value < 1 ||
    value * multiplier > MAX_TTL_SECONDS
  ) {
    ttlDialogError.value = t(
      '请输入有效的整数时间（1 秒到 720 小时）',
      'Enter a whole number from 1 second to 720 hours',
    )
    return
  }
  ttlDialogError.value = ''
  void applyTtlSeconds(value * multiplier)
}

/// 点击预设快速应用停留时间
function applyTtlPreset(seconds: number) {
  ttlDialogError.value = ''
  void applyTtlSeconds(seconds)
}

/// 清空停留时间，恢复为不限
function clearTtl() {
  void applyTtlSeconds(null)
}

/// 最近一次请求过建议的「便签 + 正文」，避免同一内容重复消耗 Token
let lastTtlRequestKey = ''

/// 修改停止 3 秒后请 AI 从正文里解析时间，给出停留时长建议
function scheduleTtlSuggestion() {
  cancelTtlSuggestion()
  if (!settingsStore.settings.aiEnabled || !settingsStore.settings.aiTtlEnabled) {
    return
  }
  if (kind.value !== 'temp' || selectedId.value === null) {
    return
  }
  const noteId = selectedId.value
  const source = content.value
  if (source.trim().length < 4) {
    return
  }
  // 正文没变过就不再请求；改动后（包括已设置停留时间）重新识别一次
  const requestKey = `${noteId}\u0000${source}`
  if (requestKey === lastTtlRequestKey) {
    return
  }
  ttlSuggestTimer = window.setTimeout(() => {
    ttlSuggestTimer = -1
    void requestTtlSuggestion(noteId, source, requestKey)
  }, 3000)
}

/// 请求 AI 建议；仅在便签未切换、内容未变化且与当前停留时间不同时展示
async function requestTtlSuggestion(
  noteId: number,
  source: string,
  requestKey: string,
) {
  if (ttlSuggesting || kind.value !== 'temp' || selectedId.value !== noteId) {
    return
  }
  ttlSuggesting = true
  try {
    const hours = await aiSuggestTtl(source)
    lastTtlRequestKey = requestKey
    const note = selectedTempNote.value
    if (
      hours !== null &&
      kind.value === 'temp' &&
      selectedId.value === noteId &&
      content.value === source &&
      note !== null &&
      note.ttlSeconds !== hours * 3600
    ) {
      aiTtlSuggestion.value = hours
      aiTtlNoteId.value = noteId
    }
  } catch (error) {
    // Token 类辅助功能失败不打扰输入，只记录日志
    console.warn('[notes] AI 停留时间推荐失败', error)
  } finally {
    ttlSuggesting = false
  }
}

/// 采用 AI 建议的停留时间
function applyAiTtl() {
  if (aiTtlSuggestion.value === null || aiTtlNoteId.value !== selectedId.value) {
    return
  }
  void applyTtlSeconds(aiTtlSuggestion.value * 3600)
}

function dismissAiTtl() {
  cancelTtlSuggestion()
}

/// 升华当前选中的临时便签（到期提示用）
function promoteSelected() {
  if (kind.value === 'temp' && selectedId.value !== null) {
    void promoteOne(selectedId.value)
  }
}

/* ---------- AI 整理 ---------- */

function tagKeyOf(item: AiTagSuggestion): string {
  return `${item.kind}:${item.id}`
}

function toggleTagKey(key: string) {
  checkedTagKeys.value = checkedTagKeys.value.includes(key)
    ? checkedTagKeys.value.filter((item) => item !== key)
    : [...checkedTagKeys.value, key]
}

function categoryKeyOf(item: AiCategorySuggestion): string {
  return `${item.kind}:${item.id}`
}

function toggleCategoryKey(key: string) {
  checkedCategoryKeys.value = checkedCategoryKeys.value.includes(key)
    ? checkedCategoryKeys.value.filter((item) => item !== key)
    : [...checkedCategoryKeys.value, key]
}

function toggleMergeIndex(index: number) {
  checkedMergeIndexes.value = checkedMergeIndexes.value.includes(index)
    ? checkedMergeIndexes.value.filter((item) => item !== index)
    : [...checkedMergeIndexes.value, index]
}

function togglePromoteId(id: number) {
  checkedPromoteIds.value = checkedPromoteIds.value.includes(id)
    ? checkedPromoteIds.value.filter((item) => item !== id)
    : [...checkedPromoteIds.value, id]
}

function previewText(text: string): string {
  const chars = Array.from(text)
  return chars.length > 120 ? `${chars.slice(0, 120).join('')}…` : text
}

/// 请求 AI 建议：只在用户点击后联网，结果仅预览，确认前不改数据
async function openAiSuggest() {
  if (!aiEnabled.value || aiLoading.value) {
    return
  }

  await flushSave()
  aiOpen.value = true
  aiLoading.value = true
  aiError.value = ''
  suggestion.value = null
  checkedTagKeys.value = []
  checkedCategoryKeys.value = []
  checkedMergeIndexes.value = []
  checkedPromoteIds.value = []

  try {
    const result = await aiSuggestNotes()
    suggestion.value = result
    checkedTagKeys.value = result.tags.map(tagKeyOf)
    checkedCategoryKeys.value = result.categories.map(categoryKeyOf)
    checkedMergeIndexes.value = result.merges.map((_, index) => index)
    checkedPromoteIds.value = result.promote.map((item) => item.id)
  } catch (error) {
    aiError.value =
      error instanceof Error ? error.message : String(error)
    console.warn('[notes] 获取 AI 建议失败', error)
  } finally {
    aiLoading.value = false
  }
}

function closeAi() {
  if (aiApplying.value) {
    return
  }
  aiOpen.value = false
  suggestion.value = null
  aiError.value = ''
}

/// 应用勾选的建议：先标签，再合并，最后升华仍存在的临时便签
async function applyAiSuggestions() {
  const data = suggestion.value
  if (!data || aiApplying.value) {
    return
  }

  aiApplying.value = true
  aiError.value = ''
  await flushSave()

  try {
    const categoryItems = data.categories
      .filter((item) => checkedCategoryKeys.value.includes(categoryKeyOf(item)))
      .map((item) => ({
        kind: item.kind,
        id: item.id,
        category: item.category,
      }))
    if (categoryItems.length > 0) {
      await aiApplyCategories(categoryItems)
    }

    const tagItems = data.tags
      .filter((item) => checkedTagKeys.value.includes(tagKeyOf(item)))
      .map((item) => ({ kind: item.kind, id: item.id, tags: item.tags }))
    if (tagItems.length > 0) {
      await aiApplyTags(tagItems)
    }

    const merges = data.merges.filter((_, index) =>
      checkedMergeIndexes.value.includes(index),
    )
    for (const merge of merges) {
      await aiApplyMerge(merge.kind, merge.ids, merge.mergedContent)
    }

    const existingTemp = new Set(store.temp.map((note) => note.id))
    const promoteIds = data.promote
      .filter((item) => checkedPromoteIds.value.includes(item.id))
      .map((item) => item.id)
      .filter((id) => existingTemp.has(id))
    if (promoteIds.length > 0) {
      await store.promote(promoteIds)
    }

    await store.loadAll()
    ensureSelection()
    // AI 可能更新了当前便签的分类，同步到编辑器
    if (selectedNote.value) {
      category.value = selectedNote.value.category ?? ''
    }
    aiOpen.value = false
    suggestion.value = null
  } catch (error) {
    aiError.value = error instanceof Error ? error.message : String(error)
    console.warn('[notes] 应用 AI 建议失败', error)
  } finally {
    aiApplying.value = false
  }
}

function requestDelete() {
  if (hasSelection.value) {
    confirmDelete.value = true
  }
}

function cancelDelete() {
  confirmDelete.value = false
}

async function confirmDeleteAction() {
  const id = selectedId.value
  const currentKind = kind.value
  if (id === null || currentKind === null) {
    return
  }
  confirmDelete.value = false

  // 取消挂起的保存，并让迟到的保存响应失效
  if (saveTimer !== -1) {
    window.clearTimeout(saveTimer)
    saveTimer = -1
  }
  dirty = false
  saveVersion += 1

  const list = currentKind === 'temp' ? store.temp : store.permanent
  const index = list.findIndex((note) => note.id === id)

  try {
    if (currentKind === 'temp') {
      await store.removeTemp(id)
    } else {
      await store.removePermanent(id)
    }
  } catch (error) {
    // 删除失败时保留待保存内容，避免编辑内容丢失
    dirty = true
    showError(t('删除便签失败', 'Failed to delete note'), error)
    return
  }

  checkedTempIds.value = checkedTempIds.value.filter((item) => item !== id)
  checkedPermanentIds.value = checkedPermanentIds.value.filter(
    (item) => item !== id,
  )
  if (checkedPermanentIds.value.length === 0) {
    confirmBatchDelete.value = false
  }

  const remaining = currentKind === 'temp' ? store.temp : store.permanent
  const next = remaining[Math.min(Math.max(index, 0), remaining.length - 1)]
  if (next) {
    loadEditor(next, currentKind)
    return
  }

  // 同类已清空，尝试切到另一类
  const [temp] = store.temp
  const [permanent] = store.permanent
  if (temp) {
    loadEditor(temp, 'temp')
  } else if (permanent) {
    loadEditor(permanent, 'permanent')
  } else {
    clearSelection()
  }
  errorMessage.value = ''
}

// 底部「升华」入口需要知道当前可提升的临时便签：勾选优先，否则当前选中
watch(
  [kind, selectedId, checkedTempIds],
  () => {
    const ids =
      checkedTempIds.value.length > 0
        ? checkedTempIds.value
        : kind.value === 'temp' && selectedId.value !== null
          ? [selectedId.value]
          : []
    store.setPromotableIds(ids)
  },
  { immediate: true, deep: true },
)

// 底部按钮点击后，由本组件先 flush 编辑器再执行升华
watch(
  () => store.promoteRequest,
  () => {
    void promoteTempIds(store.promotableIds)
  },
)

// 列表重载（升华/批量删除后）时清理已不存在的勾选项，并回退失效选择
watch([tempNotes, permanentNotes], () => {
  const existing = new Set(store.permanent.map((note) => note.id))
  const kept = checkedPermanentIds.value.filter((id) => existing.has(id))
  if (kept.length !== checkedPermanentIds.value.length) {
    checkedPermanentIds.value = kept
  }
  if (kept.length === 0) {
    confirmBatchDelete.value = false
  }
  const existingTemp = new Set(store.temp.map((note) => note.id))
  const keptTemp = checkedTempIds.value.filter((id) => existingTemp.has(id))
  if (keptTemp.length !== checkedTempIds.value.length) {
    checkedTempIds.value = keptTemp
  }
  if (keptTemp.length === 0) {
    confirmTempBatchDelete.value = false
  }
  if (kind.value !== null && !selectedNote.value) {
    ensureSelection()
  }
})

watch(previewHtml, () => {
  if (mode.value === 'preview') {
    void refreshPreview()
  }
})

onMounted(async () => {
  // 每秒刷新时间刻度，让到期便签无需操作也能自动变灰
  ttlClockTimer = window.setInterval(() => {
    nowTick.value = Date.now()
  }, 1_000)
  void loadStorageRoot()
  mountNotesKeydown()
  await loadNotes()
  applyPendingFocus()

  // 收取、宏、AI 等后端新增便签时同步列表
  try {
    unlistenNoteEvents.push(
      await listen('temp-notes-updated', () => {
        void syncExternalNotes()
      }),
    )
    unlistenNoteEvents.push(
      await listen('notes-updated', () => {
        void syncExternalNotes()
      }),
    )
  } catch (error) {
    console.warn('[notes] 订阅便签更新事件失败', error)
  }
})

watch(
  () => uiStore.focusTempId,
  (id) => {
    if (id !== null) {
      applyPendingFocus()
    }
  },
)

onActivated(() => {
  // 切回便签页时刷新时间刻度，避免到期状态延迟显示
  nowTick.value = Date.now()
  applyPendingFocus()
  if (mode.value === 'edit' && selectedId.value !== null) {
    void focusEditor()
  }
})

onDeactivated(() => {
  void flushSave()
})

onUnmounted(() => {
  void flushSave()
  detachPreviewListeners()
  unmountNotesKeydown()
  store.setPromotableIds([])
  disposeContextActions()
  disposePasteHandler()
  if (clipboardPushedTimer !== -1) {
    window.clearTimeout(clipboardPushedTimer)
    clipboardPushedTimer = -1
  }
  cancelTtlSuggestion()
  if (ttlClockTimer !== -1) {
    window.clearInterval(ttlClockTimer)
    ttlClockTimer = -1
  }
  for (const unlisten of unlistenNoteEvents) {
    unlisten()
  }
  unlistenNoteEvents.length = 0
})
</script>

<template>
  <section class="notes-view">
    <div
      ref="listPanelsEl"
      class="list-panels"
    >
      <aside class="note-panel temp-panel">
        <header class="panel-header">
          <span class="panel-title">
            {{ t('临时', 'Temporary') }}
            <span class="panel-count">{{ tempNotes.length }}</span>
          </span>
          <div class="panel-actions">
            <button
              v-if="checkedTempIds.length > 0"
              type="button"
              class="panel-action"
              :title="allTempsChecked
                ? t('取消全选临时便签', 'Clear temporary selection')
                : t('全选临时便签', 'Select all temporary notes')"
              @click="toggleSelectAllTemps"
            >
              {{ allTempsChecked ? t('取消全选', 'Clear') : t('全选', 'All') }}
            </button>
            <button
              v-if="checkedTempIds.length === 0"
              type="button"
              class="panel-action"
              :disabled="ocrLoading"
              :title="
                settingsStore.settings.ocrEnabled
                  ? t('选择图片，用云端 OCR 识别文字并写入临时便签', 'Pick an image, recognize text with cloud OCR, and add it to a temporary note')
                  : t('请先在设置中启用 OCR', 'Enable OCR in Settings first')
              "
              @click="recognizeImageToNote"
            >
              {{ ocrLoading ? t('识别中…', 'OCR…') : t('识图', 'OCR') }}
            </button>
            <button
              v-if="checkedTempIds.length > 0"
              type="button"
              class="panel-action promote"
              :disabled="promoting"
              @click="promoteChecked"
            >
              {{ t('升华 {count}', 'Promote {count}', { count: checkedTempIds.length }) }}
            </button>
            <button
              v-if="checkedTempIds.length > 0"
              type="button"
              class="panel-action danger"
              :disabled="batchDeleting"
              @click="confirmTempBatchDelete = true"
            >
              {{ t('删除 {count}', 'Delete {count}', { count: checkedTempIds.length }) }}
            </button>
            <button
              v-if="checkedTempIds.length === 0"
              type="button"
              class="panel-action"
              @click="createTempAction"
            >
              {{ t('新建', 'New') }}
            </button>
          </div>
        </header>
        <div
          v-if="confirmTempBatchDelete"
          class="panel-confirm"
        >
          <span>{{ t('删除所选 {count} 条临时便签？', 'Delete the {count} selected temporary notes?', { count: checkedTempIds.length }) }}</span>
          <button
            type="button"
            class="confirm-btn"
            @click="deleteCheckedTemps"
          >
            {{ t('删除', 'Delete') }}
          </button>
          <button
            type="button"
            class="cancel-btn"
            @click="confirmTempBatchDelete = false"
          >
            {{ t('取消', 'Cancel') }}
          </button>
        </div>
        <div
          ref="tempListEl"
          class="panel-list"
        >
          <TransitionGroup
            tag="div"
            name="note-row"
            class="note-rows"
            appear
          >
            <template
              v-for="group in tempGroups"
              :key="group.key"
            >
            <div
              v-if="group.key !== '__none__' || tempGroups.length > 1"
              :key="`header-${group.key}`"
              class="note-group-header"
            >
              <span class="note-group-title">{{ group.label }}</span>
              <span class="note-group-count">{{ group.notes.length }}</span>
            </div>
            <div
              v-for="note in group.notes"
              :key="note.id"
              class="note-row"
              :data-note-id="note.id"
              :class="{ active: kind === 'temp' && note.id === selectedId, expired: isExpired(note) }"
            >
              <input
                class="note-check"
                type="checkbox"
                :checked="checkedTempIds.includes(note.id)"
                :aria-label="t('选择临时便签 {title}', 'Select temporary note {title}', { title: note.title || t('未命名便签', 'Untitled Note') })"
                @change="toggleTempCheck(note.id)"
              />
              <button
                type="button"
                class="note-item"
                @click="selectNote('temp', note.id)"
              >
                <span class="note-item-title">{{ note.title || t('未命名便签', 'Untitled Note') }}</span>
                <span
                  v-if="note.category || note.tags.length > 0"
                  class="note-meta"
                >
                  <span
                    v-if="note.category"
                    class="note-category"
                  >{{ note.category }}</span>
                  <span
                    v-for="tag in note.tags"
                    :key="tag"
                    class="note-tag"
                  >#{{ tag }}</span>
                </span>
                <span class="note-item-time">
                  <span
                    v-if="isExpired(note)"
                    class="note-ttl-badge"
                  >{{ t('已到期', 'Expired') }}</span>
                  {{ formatUpdatedAt(note.updatedAt) }}
                </span>
              </button>
              <button
                type="button"
                class="pin-btn"
                :class="{ active: note.pinned }"
                :title="note.pinned
                  ? t('取消置顶', 'Unpin')
                  : t('置顶这条临时便签', 'Pin this temporary note')"
                :aria-label="note.pinned ? t('取消置顶', 'Unpin') : t('置顶', 'Pin')"
                @click.stop="toggleTempPin(note)"
              >
                <svg
                  width="12"
                  height="12"
                  viewBox="0 0 24 24"
                  :fill="note.pinned ? 'currentColor' : 'none'"
                  stroke="currentColor"
                  stroke-width="1.7"
                  stroke-linecap="round"
                  stroke-linejoin="round"
                  aria-hidden="true"
                >
                  <path d="M9 4h6l-1 6 4 4H6l4-4-1-6z" />
                  <path d="M12 14v6" />
                </svg>
              </button>
              <button
                type="button"
                class="promote-btn"
                :title="t('升华这条临时便签', 'Promote this temporary note')"
                :disabled="promoting"
                @click.stop="promoteOne(note.id)"
              >
                {{ t('升华', 'Promote') }}
              </button>
            </div>
            </template>
          </TransitionGroup>
          <p
            v-if="tempNotes.length === 0"
            class="panel-empty"
          >
            {{ t('暂无临时便签', 'No temporary notes') }}
          </p>
        </div>
      </aside>

      <aside class="note-panel permanent-panel">
        <header class="panel-header">
          <span class="panel-title">
            {{ t('永久', 'Permanent') }}
            <span class="panel-count">{{ permanentNotes.length }}</span>
          </span>
          <div class="panel-actions">
            <button
              v-if="checkedPermanentIds.length > 0"
              type="button"
              class="panel-action"
              :title="allPermanentsChecked
                ? t('取消全选永久便签', 'Clear permanent selection')
                : t('全选永久便签', 'Select all permanent notes')"
              @click="toggleSelectAllPermanents"
            >
              {{ allPermanentsChecked ? t('取消全选', 'Clear') : t('全选', 'All') }}
            </button>
            <button
              v-if="checkedPermanentIds.length > 0"
              type="button"
              class="panel-action danger"
              :disabled="batchDeleting"
              @click="confirmBatchDelete = true"
            >
              {{ t('删除 {count}', 'Delete {count}', { count: checkedPermanentIds.length }) }}
            </button>
          </div>
        </header>
        <div
          v-if="confirmBatchDelete"
          class="panel-confirm"
        >
          <span>{{ t('删除所选 {count} 条？', 'Delete the {count} selected notes?', { count: checkedPermanentIds.length }) }}</span>
          <button
            type="button"
            class="confirm-btn"
            @click="deleteCheckedPermanents"
          >
            {{ t('删除', 'Delete') }}
          </button>
          <button
            type="button"
            class="cancel-btn"
            @click="confirmBatchDelete = false"
          >
            {{ t('取消', 'Cancel') }}
          </button>
        </div>
        <div
          ref="permListEl"
          class="panel-list"
        >
          <TransitionGroup
            tag="div"
            name="note-row"
            class="note-rows"
            appear
          >
            <template
              v-for="group in permanentGroups"
              :key="group.key"
            >
            <div
              v-if="group.key !== '__none__' || permanentGroups.length > 1"
              :key="`header-${group.key}`"
              class="note-group-header"
            >
              <span class="note-group-title">{{ group.label }}</span>
              <span class="note-group-count">{{ group.notes.length }}</span>
            </div>
            <div
              v-for="note in group.notes"
              :key="note.id"
              class="note-row"
              :data-note-id="note.id"
              :class="{ active: kind === 'permanent' && note.id === selectedId }"
            >
              <input
                class="note-check"
                type="checkbox"
                :checked="checkedPermanentIds.includes(note.id)"
                :aria-label="t('选择永久便签 {title}', 'Select permanent note {title}', { title: note.title || t('未命名便签', 'Untitled Note') })"
                @change="togglePermanentCheck(note.id)"
              />
              <button
                type="button"
                class="note-item"
                @click="selectNote('permanent', note.id)"
              >
                <span class="note-item-title">{{ note.title || t('未命名便签', 'Untitled Note') }}</span>
                <span
                  v-if="note.category || note.tags.length > 0"
                  class="note-meta"
                >
                  <span
                    v-if="note.category"
                    class="note-category"
                  >{{ note.category }}</span>
                  <span
                    v-for="tag in note.tags"
                    :key="tag"
                    class="note-tag"
                  >#{{ tag }}</span>
                </span>
                <span class="note-item-time">{{ formatUpdatedAt(note.updatedAt) }}</span>
              </button>
              <button
                type="button"
                class="pin-btn"
                :class="{ active: note.pinned }"
                :title="note.pinned
                  ? t('取消置顶', 'Unpin')
                  : t('置顶这条便签', 'Pin this note')"
                :aria-label="note.pinned ? t('取消置顶', 'Unpin') : t('置顶', 'Pin')"
                @click.stop="togglePermanentPin(note)"
              >
                <svg
                  width="12"
                  height="12"
                  viewBox="0 0 24 24"
                  :fill="note.pinned ? 'currentColor' : 'none'"
                  stroke="currentColor"
                  stroke-width="1.7"
                  stroke-linecap="round"
                  stroke-linejoin="round"
                  aria-hidden="true"
                >
                  <path d="M9 4h6l-1 6 4 4H6l4-4-1-6z" />
                  <path d="M12 14v6" />
                </svg>
              </button>
            </div>
            </template>
          </TransitionGroup>
          <p
            v-if="permanentNotes.length === 0"
            class="panel-empty"
          >
            {{ t('暂无永久便签', 'No permanent notes') }}
          </p>
        </div>
      </aside>
    </div>

    <div
      v-if="!hasSelection"
      class="notes-empty"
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
        <path d="M15 3H5a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h9l5-5V5a2 2 0 0 0-2-2z" />
        <path d="M14 21v-5a2 2 0 0 1 2-2h5" />
        <path d="M8 8h8M8 12h5" />
      </svg>
      <p>{{ t('选择一条便签，或新建临时便签', 'Select a note, or create a temporary note') }}</p>
      <button
        type="button"
        class="primary-btn"
        @click="createTempAction"
      >
        {{ t('新建临时便签', 'New Temporary Note') }}
      </button>
      <div
        v-if="errorMessage"
        class="editor-error"
      >
        <span class="error-text">{{ errorMessage }}</span>
        <button
          type="button"
          class="error-close"
          :title="t('关闭', 'Close')"
          :aria-label="t('关闭错误提示', 'Dismiss error message')"
          @click="errorMessage = ''"
        >
          ×
        </button>
      </div>
    </div>

    <div
      v-else
      class="note-editor"
      :class="{ expired: currentExpired }"
    >
      <header class="editor-header">
        <div class="editor-title-block">
          <input
            v-model="title"
            class="editor-title editor-title-input"
            type="text"
            maxlength="80"
            :placeholder="t('未命名便签', 'Untitled Note')"
            :aria-label="t('便签标题', 'Note title')"
            @input="onTitleInput"
          >
          <span class="editor-time">
            <span
              class="kind-badge"
              :class="kind"
            >
              {{ kindLabel }}
            </span>
            {{ selectedNote ? formatUpdatedAt(selectedNote.updatedAt) : '' }}
          </span>
          <input
            v-model="category"
            class="category-input"
            type="text"
            maxlength="32"
            :placeholder="t('分类', 'Category')"
            :aria-label="t('便签分类', 'Note category')"
            @input="scheduleSave"
          >
        </div>
        <div class="editor-actions">
          <button
            type="button"
            class="tool-btn"
            :disabled="!aiEnabled || aiLoading"
            :title="
              aiEnabled
                ? t('让 AI 给出标签、合并与升华建议', 'Let AI suggest tags, merges, and promotions')
                : t('请先在设置中启用 AI', 'Enable AI in Settings first')
            "
            @click="openAiSuggest"
          >
            {{ aiLoading ? t('整理中…', 'Organizing…') : t('AI 整理', 'AI Organize') }}
          </button>
          <button
            type="button"
            class="tool-btn"
            :disabled="pushingClipboard || !content.trim()"
            :title="t('把当前正文写入系统剪贴板并加入剪贴板历史', 'Copy this note into the clipboard and clipboard history')"
            @click="pushToClipboard"
          >
            {{ clipboardPushed
              ? t('已加入', 'Added')
              : pushingClipboard
                ? t('写入中…', 'Sending…')
                : t('推入剪贴板', 'To clipboard') }}
          </button>
          <button
            type="button"
            class="tool-btn"
            :disabled="exporting"
            :title="t('另存为 .md（不改变临时/永久状态）', 'Save as .md (does not change temporary/permanent status)')"
            @click="exportSelected"
          >
            {{ t('另存为', 'Save as') }}
          </button>
          <div
            class="segmented mode-switch"
            role="group"
            :aria-label="t('编辑模式', 'Editor mode')"
          >
            <button
              type="button"
              class="segmented-btn"
              :class="{ active: mode === 'edit' }"
              @click="setMode('edit')"
            >
              {{ t('编辑', 'Edit') }}
            </button>
            <button
              type="button"
              class="segmented-btn"
              :class="{ active: mode === 'preview' }"
              @click="setMode('preview')"
            >
              {{ t('预览', 'Preview') }}
            </button>
          </div>
          <button
            type="button"
            class="icon-btn delete-btn"
            :title="t('删除便签', 'Delete note')"
            :aria-label="t('删除便签', 'Delete note')"
            @click="requestDelete"
          >
            <svg
              width="15"
              height="15"
              viewBox="0 0 24 24"
              fill="none"
              stroke="currentColor"
              stroke-width="1.8"
              stroke-linecap="round"
              stroke-linejoin="round"
              aria-hidden="true"
            >
              <path d="M3 6h18" />
              <path d="M8 6V4h8v2" />
              <path d="M6 6l1 14h10l1-14" />
              <path d="M10 10v6M14 10v6" />
            </svg>
          </button>
        </div>
      </header>

      <div
        v-if="kind === 'temp'"
        class="ttl-bar"
        :class="{ expired: currentExpired }"
      >
        <span class="ttl-caption">{{ t('停留', 'Keep') }}</span>
        <span class="ttl-value">{{ ttlDisplay }}</span>
        <button
          type="button"
          class="ttl-link"
          :aria-label="t('修改停留时间', 'Edit keep time')"
          @click="openTtlDialog"
        >
          {{ t('修改', 'Edit') }}
        </button>
        <button
          v-if="hasTtl"
          type="button"
          class="ttl-link"
          @click="clearTtl"
        >
          {{ t('清除', 'Clear') }}
        </button>
        <span
          v-if="aiTtlSuggestion !== null && aiTtlNoteId === selectedId"
          class="ttl-ai"
        >
          {{
            t('识别到 {hours} 小时', 'Found {hours}h', {
              hours: aiTtlSuggestion,
            })
          }}
          <button
            type="button"
            class="ttl-link"
            @click="applyAiTtl"
          >
            {{ t('采用', 'Use') }}
          </button>
          <button
            type="button"
            class="ttl-link"
            @click="dismissAiTtl"
          >
            {{ t('忽略', 'Ignore') }}
          </button>
        </span>
        <span
          v-if="currentExpired"
          class="ttl-expired"
        >
          <span class="ttl-expired-label">{{ t('已到期', 'Expired') }}</span>
          <button
            type="button"
            class="ttl-link"
            @click="promoteSelected"
          >
            {{ t('升华', 'Promote') }}
          </button>
          <button
            type="button"
            class="ttl-link"
            @click="exportSelected"
          >
            {{ t('另存为', 'Save as') }}
          </button>
          <button
            type="button"
            class="ttl-link danger"
            @click="requestDelete"
          >
            {{ t('丢弃', 'Discard') }}
          </button>
        </span>
      </div>

      <div
        v-if="confirmDelete"
        class="delete-confirm"
      >
        <span>{{ kind === 'temp' ? t('删除这条临时便签？', 'Delete this temporary note?') : t('删除这条永久便签？', 'Delete this permanent note?') }}</span>
        <button
          type="button"
          class="confirm-btn"
          @click="confirmDeleteAction"
        >
          {{ t('删除', 'Delete') }}
        </button>
        <button
          type="button"
          class="cancel-btn"
          @click="cancelDelete"
        >
          {{ t('取消', 'Cancel') }}
        </button>
      </div>

      <div
        v-if="errorMessage"
        class="editor-error"
      >
        <span class="error-text">{{ errorMessage }}</span>
        <button
          type="button"
          class="error-close"
          :title="t('关闭', 'Close')"
          :aria-label="t('关闭错误提示', 'Dismiss error message')"
          @click="errorMessage = ''"
        >
          ×
        </button>
      </div>

      <textarea
        v-if="mode === 'edit'"
        ref="textareaEl"
        class="note-textarea"
        data-note-editor="true"
        :value="content"
        :placeholder="t('记点什么...', 'Jot something down...')"
        spellcheck="false"
        @input="onInput"
        @paste="handleEditorPaste"
      />
      <div
        v-else
        ref="previewEl"
        class="markdown-body"
        v-html="previewHtml"
      />
    </div>

    <Transition name="ai-dialog">
    <div
      v-if="aiOpen"
      class="ai-overlay"
      role="dialog"
      aria-modal="true"
      :aria-label="t('AI 整理建议', 'AI Organize Suggestions')"
    >
      <div class="ai-card">
        <header class="ai-header">
          <h3 class="ai-title">
            {{ t('AI 整理建议', 'AI Organize Suggestions') }}
          </h3>
          <button
            type="button"
            class="ai-close"
            :disabled="aiApplying"
            @click="closeAi"
          >
            {{ t('关闭', 'Close') }}
          </button>
        </header>

        <p
          v-if="aiLoading"
          class="ai-status"
        >
          {{ t('正在请求 AI，请稍候…', 'Requesting AI suggestions, please wait…') }}
        </p>
        <p
          v-else-if="aiError"
          class="ai-error"
        >
          {{ aiError }}
        </p>
        <template v-else-if="suggestion">
          <p
            v-if="
              suggestion.tags.length === 0 &&
              suggestion.categories.length === 0 &&
              suggestion.merges.length === 0 &&
              suggestion.promote.length === 0
            "
            class="ai-status"
          >
            {{ t('没有发现可以整理的建议。', 'No organizing suggestions found.') }}
          </p>

          <div class="ai-body">
            <section
              v-if="suggestion.categories.length > 0"
              class="ai-section"
            >
              <h4 class="ai-section-title">
                {{ t('分类建议', 'Category Suggestions') }}
              </h4>
              <label
                v-for="item in suggestion.categories"
                :key="categoryKeyOf(item)"
                class="ai-item"
              >
                <input
                  type="checkbox"
                  :checked="checkedCategoryKeys.includes(categoryKeyOf(item))"
                  :disabled="aiApplying"
                  @change="toggleCategoryKey(categoryKeyOf(item))"
                >
                <span class="ai-item-body">
                  <span class="ai-item-title">{{ item.title }}</span>
                  <span class="ai-category">{{ item.category }}</span>
                </span>
              </label>
            </section>

            <section
              v-if="suggestion.tags.length > 0"
              class="ai-section"
            >
              <h4 class="ai-section-title">
                {{ t('标签建议', 'Tag Suggestions') }}
              </h4>
              <label
                v-for="item in suggestion.tags"
                :key="tagKeyOf(item)"
                class="ai-item"
              >
                <input
                  type="checkbox"
                  :checked="checkedTagKeys.includes(tagKeyOf(item))"
                  :disabled="aiApplying"
                  @change="toggleTagKey(tagKeyOf(item))"
                >
                <span class="ai-item-body">
                  <span class="ai-item-title">{{ item.title }}</span>
                  <span class="ai-tags">
                    <span
                      v-for="tag in item.tags"
                      :key="tag"
                      class="ai-tag"
                    >{{ tag }}</span>
                  </span>
                </span>
              </label>
            </section>

            <section
              v-if="suggestion.merges.length > 0"
              class="ai-section"
            >
              <h4 class="ai-section-title">
                {{ t('合并建议', 'Merge Suggestions') }}
              </h4>
              <label
                v-for="(item, index) in suggestion.merges"
                :key="`${item.kind}-${index}`"
                class="ai-item"
              >
                <input
                  type="checkbox"
                  :checked="checkedMergeIndexes.includes(index)"
                  :disabled="aiApplying"
                  @change="toggleMergeIndex(index)"
                >
                <span class="ai-item-body">
                  <span class="ai-item-title">
                    {{ t('{count} 条{kind}便签 · {reason}', '{count} {kind} notes · {reason}', { count: item.ids.length, kind: item.kind === 'temp' ? t('临时', 'Temporary').toLowerCase() : t('永久', 'Permanent').toLowerCase(), reason: item.reason }) }}
                  </span>
                  <span class="ai-item-sub">{{ previewText(item.mergedContent) }}</span>
                </span>
              </label>
              <p class="ai-hint">
                {{ t('合并会新建一条便签并删除原便签，请先确认预览内容。', 'Merging creates a new note and deletes the originals. Please review the preview first.') }}
              </p>
            </section>

            <section
              v-if="suggestion.promote.length > 0"
              class="ai-section"
            >
              <h4 class="ai-section-title">
                {{ t('建议升华的临时便签', 'Temporary Notes Recommended for Promotion') }}
              </h4>
              <label
                v-for="item in suggestion.promote"
                :key="item.id"
                class="ai-item"
              >
                <input
                  type="checkbox"
                  :checked="checkedPromoteIds.includes(item.id)"
                  :disabled="aiApplying"
                  @change="togglePromoteId(item.id)"
                >
                <span class="ai-item-body">
                  <span class="ai-item-title">{{ item.title }}</span>
                  <span class="ai-item-sub">{{ item.reason }}</span>
                </span>
              </label>
            </section>
          </div>
        </template>

        <footer class="ai-footer">
          <button
            type="button"
            class="cancel-btn"
            :disabled="aiApplying"
            @click="closeAi"
          >
            {{ t('取消', 'Cancel') }}
          </button>
          <button
            type="button"
            class="primary-btn"
            :disabled="aiApplying || aiLoading || aiSelectedCount === 0"
            @click="applyAiSuggestions"
          >
            {{ aiApplying ? t('应用中…', 'Applying…') : t('应用所选 ({count})', 'Apply Selected ({count})', { count: aiSelectedCount }) }}
          </button>
        </footer>
      </div>
    </div>
    </Transition>

    <Transition name="ttl-dialog">
      <div
        v-if="ttlDialogOpen"
        class="ttl-overlay"
        role="dialog"
        aria-modal="true"
        :aria-label="t('修改停留时间', 'Edit keep time')"
        @click.self="closeTtlDialog"
        @keydown.esc.stop.prevent="closeTtlDialog"
      >
        <div class="ttl-card">
          <header class="ttl-card-header">
            <h3 class="ttl-card-title">
              {{ t('修改停留时间', 'Edit keep time') }}
            </h3>
            <button
              type="button"
              class="ai-close"
              :disabled="ttlSaving"
              @click="closeTtlDialog"
            >
              {{ t('关闭', 'Close') }}
            </button>
          </header>

          <p class="ttl-card-label">{{ t('常用预设', 'Presets') }}</p>
          <div class="ttl-presets">
            <button
              v-for="preset in TTL_PRESETS"
              :key="preset"
              type="button"
              class="ttl-preset"
              :class="{ active: selectedTempNote?.ttlSeconds === preset }"
              :disabled="ttlSaving"
              @click="applyTtlPreset(preset)"
            >
              {{ formatTtlDuration(preset) }}
            </button>
          </div>

          <p class="ttl-card-label">{{ t('自定义', 'Custom') }}</p>
          <div class="ttl-custom-row">
            <input
              ref="ttlInputEl"
              v-model="ttlCustomValue"
              class="ttl-custom-input"
              type="number"
              min="1"
              step="1"
              :placeholder="t('不限', '∞')"
              :aria-label="t('停留时间数值', 'Keep time value')"
              @keydown.enter.prevent="confirmTtlCustom"
            >
            <select
              v-model="ttlCustomUnit"
              class="ttl-custom-unit"
              :aria-label="t('停留时间单位', 'Keep time unit')"
            >
              <option value="hour">{{ t('小时', 'Hours') }}</option>
              <option value="minute">{{ t('分钟', 'Minutes') }}</option>
              <option value="second">{{ t('秒', 'Seconds') }}</option>
            </select>
          </div>
          <p class="ttl-card-hint">
            {{ t('范围 1 秒到 720 小时', 'From 1 second to 720 hours') }}
          </p>
          <p
            v-if="ttlDialogError"
            class="ttl-card-error"
          >
            {{ ttlDialogError }}
          </p>

          <footer class="ttl-card-actions">
            <button
              type="button"
              class="ttl-action"
              :disabled="ttlSaving"
              @click="clearTtl"
            >
              {{ t('设为不限', 'No limit') }}
            </button>
            <span class="ttl-card-spacer" />
            <button
              type="button"
              class="ttl-action"
              :disabled="ttlSaving"
              @click="closeTtlDialog"
            >
              {{ t('取消', 'Cancel') }}
            </button>
            <button
              type="button"
              class="ttl-action primary"
              :disabled="ttlSaving"
              @click="confirmTtlCustom"
            >
              {{ ttlSaving ? t('保存中…', 'Saving…') : t('确定', 'OK') }}
            </button>
          </footer>
        </div>
      </div>
    </Transition>
  </section>
</template>

<style scoped>
.notes-view {
  position: relative;
  display: flex;
  flex-direction: column;
  height: 100%;
  min-height: 0;
  overflow: hidden;
}

/* 上方：左临时 / 右永久 两个并排列表面板 */
.list-panels {
  display: flex;
  flex: 0 0 38%;
  min-height: 150px;
  border-bottom: 1px solid var(--divider);
}

.note-panel {
  display: flex;
  flex: 1 1 0;
  flex-direction: column;
  min-width: 0;
  min-height: 0;
}

.note-panel + .note-panel {
  border-left: 1px solid var(--divider);
}

.panel-header {
  display: flex;
  flex: 0 0 auto;
  align-items: center;
  justify-content: space-between;
  gap: 6px;
  height: 32px;
  padding: 0 8px 0 10px;
}

.panel-title {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  min-width: 0;
  overflow: hidden;
  color: var(--text-secondary);
  font-size: 11.5px;
  font-weight: 600;
  white-space: nowrap;
}

.panel-count {
  padding: 0 5px;
  border-radius: 999px;
  background: var(--surface);
  color: var(--text-muted);
  font-size: 10px;
  font-weight: 500;
}

.panel-actions {
  display: flex;
  flex: 0 0 auto;
  align-items: center;
  gap: 4px;
}

.panel-action {
  height: 22px;
  padding: 0 7px;
  border: 1px solid var(--divider);
  border-radius: 6px;
  background: transparent;
  color: var(--text-secondary);
  font-size: 10.5px;
  white-space: nowrap;
  cursor: pointer;
  transition:
    background-color 0.15s ease,
    color 0.15s ease;
}

.panel-action:hover {
  background: var(--surface-hover);
  color: var(--text-primary);
}

.panel-action.promote {
  border-color: transparent;
  background: var(--accent-soft);
  color: var(--accent);
}

.panel-action.promote:hover {
  background: var(--surface-active);
}

.panel-action.danger {
  border-color: transparent;
  background: rgba(185, 85, 85, 0.16);
  color: #c05b5b;
}

.panel-action.danger:hover:not(:disabled) {
  background: rgba(185, 85, 85, 0.26);
}

.panel-action:disabled {
  cursor: not-allowed;
  opacity: 0.6;
}

.panel-confirm {
  display: flex;
  flex: 0 0 auto;
  align-items: center;
  gap: 4px;
  padding: 4px 8px;
  border-bottom: 1px solid var(--divider);
  background: var(--surface);
  color: var(--text-secondary);
  font-size: 10.5px;
  animation: slide-down-in 0.16s ease both;
}

.panel-confirm span {
  flex: 1;
  min-width: 0;
  overflow: hidden;
  white-space: nowrap;
  text-overflow: ellipsis;
}

.panel-confirm .confirm-btn,
.panel-confirm .cancel-btn {
  height: 20px;
  padding: 0 7px;
  font-size: 10px;
}

.panel-list {
  display: flex;
  flex: 1;
  flex-direction: column;
  gap: 2px;
  min-height: 0;
  padding: 0 6px 6px;
  overflow-y: auto;
}

.note-group-header {
  display: flex;
  align-items: center;
  gap: 5px;
  margin-top: 7px;
  padding: 2px 4px 1px;
  color: var(--text-muted);
  font-size: 10px;
  letter-spacing: 0.03em;
}

/* 第一个分组标题不需要额外上间距 */
.note-rows > .note-group-header:first-child {
  margin-top: 0;
}

.note-group-title {
  overflow: hidden;
  max-width: 130px;
  white-space: nowrap;
  text-overflow: ellipsis;
}

.note-group-count {
  padding: 0 5px;
  border-radius: 999px;
  background: var(--surface-hover);
  font-size: 9px;
  line-height: 14px;
}

.note-row {
  display: flex;
  align-items: center;
  gap: 4px;
  padding: 2px 4px;
  border-radius: 8px;
  transition: background-color 0.15s ease;
}

/* 便签行的入场、离场与重排（TransitionGroup） */
.note-row-enter-from {
  opacity: 0;
  transform: translateY(3px);
}

.note-row-enter-active {
  transition:
    opacity 0.16s ease,
    transform 0.16s ease;
}

/* 删除时脱离文档流，其余行立即平滑补位 */
.note-row-leave-active {
  position: absolute;
  left: 0;
  right: 0;
  transition:
    opacity 0.16s ease,
    transform 0.16s ease;
}

.note-row-leave-to {
  opacity: 0;
  transform: translateX(-14px);
}

.note-row-move {
  transition: transform 0.2s ease;
}

.note-rows {
  position: relative;
  display: flex;
  flex: 0 0 auto;
  flex-direction: column;
  gap: 2px;
}

@media (prefers-reduced-motion: reduce) {
  .note-row-enter-active,
  .note-row-leave-active,
  .note-row-move,
  .ai-dialog-enter-active,
  .ai-dialog-leave-active,
  .ai-dialog-enter-active .ai-card,
  .ai-dialog-leave-active .ai-card {
    transition: none;
  }
}

.note-row:hover {
  background: var(--surface-hover);
}

.note-row.active {
  background: var(--surface-active);
}

.note-check {
  flex: 0 0 auto;
  width: 13px;
  height: 13px;
  margin: 0;
  accent-color: var(--accent);
  cursor: pointer;
}

.note-item {
  display: flex;
  flex: 1;
  flex-direction: column;
  gap: 2px;
  min-width: 0;
  padding: 5px 4px;
  border: none;
  border-radius: 6px;
  background: transparent;
  text-align: left;
  cursor: pointer;
}

.note-item-title {
  overflow: hidden;
  color: var(--text-primary);
  font-size: 12px;
  white-space: nowrap;
  text-overflow: ellipsis;
}

.note-row.active .note-item-title {
  color: var(--accent);
  font-weight: 600;
}

.note-item-time {
  color: var(--text-muted);
  font-size: 10px;
}

.note-row.expired .note-item-title {
  color: var(--text-secondary);
}

.note-row.expired .note-item-time {
  opacity: 0.75;
}

.note-ttl-badge {
  margin-right: 4px;
  padding: 0 5px;
  border-radius: 999px;
  background: var(--surface-active);
  color: var(--text-secondary);
  font-size: 9px;
}

.note-meta {
  display: flex;
  flex-wrap: wrap;
  gap: 4px;
  margin-top: 1px;
}

.note-category {
  padding: 0 6px;
  border-radius: 999px;
  background: var(--accent-soft);
  color: var(--accent);
  font-size: 9.5px;
  line-height: 16px;
}

.note-tag {
  color: var(--text-muted);
  font-size: 9.5px;
  line-height: 16px;
}

.category-input {
  width: 100%;
  margin-top: 5px;
  padding: 3px 0;
  border: none;
  border-bottom: 1px dashed var(--divider);
  background: transparent;
  color: var(--text-secondary);
  font-size: 11px;
  outline: none;
}

.category-input:focus {
  border-bottom-color: var(--accent);
}

.category-input::placeholder {
  color: var(--text-muted);
  font-size: 10.5px;
}

.promote-btn {
  flex: 0 0 auto;
  height: 20px;
  padding: 0 6px;
  border: 1px solid var(--divider);
  border-radius: 6px;
  background: transparent;
  color: var(--text-muted);
  font-size: 10px;
  cursor: pointer;
  opacity: 0;
  transition:
    opacity 0.15s ease,
    background-color 0.15s ease,
    color 0.15s ease;
}

.note-row:hover .promote-btn,
.note-row.active .promote-btn {
  opacity: 1;
}

.promote-btn:hover {
  border-color: transparent;
  background: var(--accent-soft);
  color: var(--accent);
}

/* 置顶按钮：置顶时常亮，未置顶时悬停/选中显示 */
.pin-btn {
  display: inline-flex;
  flex: 0 0 auto;
  align-items: center;
  justify-content: center;
  width: 20px;
  height: 20px;
  padding: 0;
  border: none;
  border-radius: 6px;
  background: transparent;
  color: var(--text-muted);
  cursor: pointer;
  opacity: 0;
  transition:
    opacity 0.15s ease,
    background-color 0.15s ease,
    color 0.15s ease;
}

.note-row:hover .pin-btn,
.note-row.active .pin-btn,
.pin-btn.active {
  opacity: 1;
}

.pin-btn:hover {
  background: var(--accent-soft);
  color: var(--accent);
}

.pin-btn.active {
  color: var(--accent);
}

.panel-empty {
  margin: 6px 4px;
  color: var(--text-muted);
  font-size: 11px;
}

/* 下方：共享编辑器 */
.note-editor {
  display: flex;
  flex: 1;
  flex-direction: column;
  min-width: 0;
  min-height: 0;
}

.editor-header {
  display: flex;
  flex: 0 0 auto;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  padding: 8px 12px 7px;
  border-bottom: 1px solid var(--divider);
}

/* 临时便签停留时间条 */
.ttl-bar {
  display: flex;
  flex: 0 0 auto;
  flex-wrap: wrap;
  align-items: center;
  gap: 6px;
  padding: 5px 14px;
  border-bottom: 1px solid var(--divider);
  color: var(--text-secondary);
  font-size: 10.5px;
}

.ttl-bar.expired {
  background: var(--surface-hover);
}

.ttl-caption {
  color: var(--text-muted);
}

.ttl-value {
  color: var(--text-primary);
}

.ttl-link {
  padding: 0;
  border: none;
  background: transparent;
  color: var(--accent);
  font-family: inherit;
  font-size: 10.5px;
  cursor: pointer;
}

.ttl-link:hover {
  text-decoration: underline;
}

.ttl-link.danger {
  color: #c05b5b;
}

/* 停留时间修改弹窗 */
.ttl-overlay {
  position: absolute;
  inset: 0;
  z-index: 7;
  display: flex;
  align-items: center;
  justify-content: center;
  padding: 14px;
  background: rgba(12, 12, 20, 0.28);
  backdrop-filter: blur(2px);
  -webkit-backdrop-filter: blur(2px);
}

.ttl-dialog-enter-active,
.ttl-dialog-leave-active {
  transition: opacity 0.16s ease;
}

.ttl-dialog-enter-from,
.ttl-dialog-leave-to {
  opacity: 0;
}

.ttl-dialog-enter-active .ttl-card,
.ttl-dialog-leave-active .ttl-card {
  transition:
    opacity 0.18s ease,
    transform 0.18s ease;
}

.ttl-dialog-enter-from .ttl-card,
.ttl-dialog-leave-to .ttl-card {
  opacity: 0;
  transform: translateY(-6px) scale(0.97);
}

.ttl-card {
  display: flex;
  flex-direction: column;
  width: 100%;
  max-width: 320px;
  padding: 12px;
  border: 1px solid var(--divider);
  border-radius: 12px;
  background: var(--panel-bg);
  box-shadow: var(--shadow);
}

.ttl-card-header {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  margin-bottom: 10px;
}

.ttl-card-title {
  margin: 0;
  color: var(--text-primary);
  font-size: 13px;
  font-weight: 600;
}

.ttl-card-label {
  margin: 0 0 6px;
  color: var(--text-muted);
  font-size: 11px;
}

.ttl-presets {
  display: grid;
  grid-template-columns: repeat(3, minmax(0, 1fr));
  gap: 6px;
  margin-bottom: 12px;
}

.ttl-preset {
  height: 28px;
  padding: 0 6px;
  border: 1px solid var(--divider);
  border-radius: 8px;
  background: var(--surface);
  color: var(--text-secondary);
  font-family: inherit;
  font-size: 11px;
  white-space: nowrap;
  cursor: pointer;
  transition:
    background-color 0.15s ease,
    border-color 0.15s ease,
    color 0.15s ease;
}

.ttl-preset:hover:not(:disabled) {
  background: var(--surface-hover);
  color: var(--text-primary);
}

.ttl-preset.active {
  border-color: var(--accent);
  background: var(--accent-soft);
  color: var(--accent);
}

.ttl-preset:disabled {
  cursor: not-allowed;
  opacity: 0.6;
}

.ttl-custom-row {
  display: flex;
  gap: 6px;
}

.ttl-custom-input,
.ttl-custom-unit {
  height: 28px;
  border: 1px solid var(--divider);
  border-radius: 8px;
  background: var(--surface);
  color: var(--text-primary);
  font-family: inherit;
  font-size: 12px;
}

.ttl-custom-input {
  flex: 1 1 auto;
  min-width: 0;
  padding: 0 8px;
}

.ttl-custom-unit {
  flex: 0 0 auto;
  padding: 0 6px;
  cursor: pointer;
}

.ttl-card-hint {
  margin: 6px 0 0;
  color: var(--text-muted);
  font-size: 10.5px;
  line-height: 1.5;
}

.ttl-card-error {
  margin: 6px 0 0;
  color: #c46a6a;
  font-size: 11px;
  line-height: 1.5;
}

.ttl-card-actions {
  display: flex;
  align-items: center;
  gap: 6px;
  margin-top: 12px;
}

.ttl-card-spacer {
  flex: 1 1 auto;
}

.ttl-action {
  height: 26px;
  padding: 0 10px;
  border: 1px solid var(--divider);
  border-radius: 8px;
  background: transparent;
  color: var(--text-secondary);
  font-family: inherit;
  font-size: 11.5px;
  cursor: pointer;
}

.ttl-action:hover:not(:disabled) {
  background: var(--surface-hover);
  color: var(--text-primary);
}

.ttl-action.primary {
  border-color: transparent;
  background: var(--accent);
  color: #fff;
}

.ttl-action.primary:hover:not(:disabled) {
  background: var(--accent-strong);
  color: #fff;
}

.ttl-action:disabled {
  cursor: not-allowed;
  opacity: 0.6;
}

.ttl-ai {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  color: var(--text-secondary);
}

.ttl-expired {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  margin-left: auto;
}

.ttl-expired-label {
  color: var(--text-muted);
}

.note-editor.expired .editor-title-input,
.note-editor.expired .note-textarea,
.note-editor.expired .markdown-body {
  color: var(--text-secondary);
}

.editor-title-block {
  display: flex;
  flex: 1 1 auto;
  flex-direction: column;
  gap: 2px;
  min-width: 0;
}

.editor-title {
  margin: 0;
  overflow: hidden;
  font-size: 13px;
  font-weight: 600;
  white-space: nowrap;
  text-overflow: ellipsis;
}

.editor-title-input {
  width: 100%;
  padding: 0;
  border: none;
  border-bottom: 1px dashed transparent;
  background: transparent;
  color: var(--text-primary);
  font-family: inherit;
  outline: none;
  transition: border-color 0.15s ease;
}

.editor-title-input:hover {
  border-bottom-color: var(--divider);
}

.editor-title-input:focus {
  border-bottom-color: var(--accent);
}

.editor-title-input::placeholder {
  color: var(--text-muted);
  font-weight: 500;
}

.editor-time {
  display: inline-flex;
  align-items: center;
  gap: 5px;
  color: var(--text-muted);
  font-size: 10.5px;
}

.kind-badge {
  padding: 0 5px;
  border-radius: 999px;
  background: var(--surface);
  color: var(--text-muted);
  font-size: 9.5px;
  line-height: 15px;
}

.kind-badge.temp {
  background: var(--accent-soft);
  color: var(--accent);
}

.editor-actions {
  display: flex;
  flex: 0 0 auto;
  align-items: center;
  gap: 6px;
}

.tool-btn {
  height: 24px;
  padding: 0 8px;
  border: 1px solid var(--divider);
  border-radius: 7px;
  background: transparent;
  color: var(--text-secondary);
  font-size: 11px;
  cursor: pointer;
  transition:
    background-color 0.15s ease,
    color 0.15s ease;
}

.tool-btn:hover:not(:disabled) {
  background: var(--surface-hover);
  color: var(--text-primary);
}

.tool-btn:disabled {
  cursor: not-allowed;
  opacity: 0.6;
}

.mode-switch {
  padding: 2px;
}

.mode-switch .segmented-btn {
  flex: 0 0 auto;
  height: 22px;
  padding: 0 9px;
  font-size: 11px;
}

.delete-btn {
  transition:
    background-color 0.15s ease,
    color 0.15s ease,
    transform 0.12s ease;
}

.delete-btn:active {
  transform: scale(0.86);
}

.delete-btn:hover {
  color: #c05b5b;
}

.delete-confirm {
  display: flex;
  flex: 0 0 auto;
  align-items: center;
  gap: 8px;
  padding: 6px 12px;
  border-bottom: 1px solid var(--divider);
  background: var(--surface);
  color: var(--text-secondary);
  font-size: 11.5px;
  animation: slide-down-in 0.16s ease both;
}

.delete-confirm span {
  flex: 1;
}

.confirm-btn,
.cancel-btn {
  height: 22px;
  padding: 0 10px;
  border: 1px solid var(--divider);
  border-radius: 6px;
  background: transparent;
  color: var(--text-secondary);
  font-size: 11px;
  cursor: pointer;
}

.confirm-btn {
  border-color: transparent;
  background: #b95555;
  color: #fff;
}

.confirm-btn:hover {
  background: #a64848;
}

.cancel-btn:hover {
  background: var(--surface-hover);
  color: var(--text-primary);
}

.editor-error {
  display: flex;
  flex: 0 0 auto;
  align-items: center;
  gap: 8px;
  margin: 0;
  padding: 5px 8px 5px 12px;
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

.note-textarea {
  flex: 1;
  width: 100%;
  min-height: 0;
  padding: 12px;
  border: none;
  background: transparent;
  color: var(--text-primary);
  font-family: inherit;
  font-size: 13px;
  line-height: 1.7;
  resize: none;
  user-select: text;
}

.note-textarea:focus,
.note-textarea:focus-visible {
  outline: none;
}

.note-textarea::placeholder {
  color: var(--text-muted);
}

/* 预览区 */
.markdown-body {
  flex: 1;
  min-height: 0;
  padding: 12px 14px;
  overflow-x: hidden;
  overflow-y: auto;
  color: var(--text-primary);
  font-size: 13px;
  line-height: 1.7;
  overflow-wrap: break-word;
  user-select: text;
}

.markdown-body :deep(h1),
.markdown-body :deep(h2),
.markdown-body :deep(h3),
.markdown-body :deep(h4) {
  margin: 0 0 8px;
  font-size: 14px;
  line-height: 1.4;
}

.markdown-body :deep(h1) {
  font-size: 16px;
}

.markdown-body :deep(h2) {
  font-size: 15px;
}

.markdown-body :deep(p) {
  margin: 0 0 8px;
}

.markdown-body :deep(ul),
.markdown-body :deep(ol) {
  margin: 0 0 8px;
  padding-left: 20px;
}

.markdown-body :deep(li) {
  margin: 2px 0;
}

.markdown-body :deep(li > input[type='checkbox']) {
  margin: 0 6px 0 0;
  vertical-align: middle;
  accent-color: var(--accent);
  cursor: pointer;
}

.markdown-body :deep(code) {
  padding: 1px 4px;
  border-radius: 4px;
  background: var(--surface);
  font-family: 'Cascadia Code', Consolas, monospace;
  font-size: 12px;
}

.markdown-body :deep(pre) {
  margin: 0 0 8px;
  padding: 10px;
  border-radius: 8px;
  background: var(--surface);
  overflow-x: auto;
}

.markdown-body :deep(pre code) {
  padding: 0;
  background: transparent;
}

.markdown-body :deep(blockquote) {
  margin: 0 0 8px;
  padding-left: 10px;
  border-left: 2px solid var(--divider);
  color: var(--text-secondary);
}

.markdown-body :deep(a) {
  color: var(--accent);
}

.markdown-body :deep(img) {
  max-width: 100%;
  border-radius: 6px;
}

.markdown-body :deep(table) {
  margin: 0 0 8px;
  border-collapse: collapse;
}

.markdown-body :deep(th),
.markdown-body :deep(td) {
  padding: 4px 8px;
  border: 1px solid var(--divider);
}

.markdown-body :deep(hr) {
  margin: 12px 0;
  border: none;
  border-top: 1px solid var(--divider);
}

/* 空状态 */
.notes-empty {
  display: flex;
  flex: 1;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  gap: 10px;
  min-width: 0;
  min-height: 0;
  padding: 20px;
  color: var(--text-muted);
}

.notes-empty svg {
  opacity: 0.7;
}

.notes-empty p {
  margin: 0;
  font-size: 12.5px;
}

.primary-btn {
  height: 28px;
  padding: 0 14px;
  border: none;
  border-radius: 8px;
  background: var(--accent);
  color: #fff;
  font-size: 12px;
  cursor: pointer;
  transition: background-color 0.15s ease;
}

.primary-btn:hover {
  background: var(--accent-strong);
}

/* AI 整理预览 */
.ai-overlay {
  position: absolute;
  inset: 0;
  z-index: 6;
  display: flex;
  align-items: center;
  justify-content: center;
  padding: 14px;
  background: rgba(12, 12, 20, 0.28);
  backdrop-filter: blur(2px);
  -webkit-backdrop-filter: blur(2px);
}

/* AI 整理弹窗：进入与关闭都做淡入淡出 + 卡片轻微缩放 */
.ai-dialog-enter-active,
.ai-dialog-leave-active {
  transition: opacity 0.16s ease;
}

.ai-dialog-enter-from,
.ai-dialog-leave-to {
  opacity: 0;
}

.ai-dialog-enter-active .ai-card,
.ai-dialog-leave-active .ai-card {
  transition:
    opacity 0.18s ease,
    transform 0.18s ease;
}

.ai-dialog-enter-from .ai-card,
.ai-dialog-leave-to .ai-card {
  opacity: 0;
  transform: translateY(-6px) scale(0.97);
}

.ai-card {
  display: flex;
  flex-direction: column;
  width: 100%;
  max-width: 370px;
  max-height: 100%;
  padding: 12px;
  border: 1px solid var(--divider);
  border-radius: 12px;
  background: var(--panel-bg);
  box-shadow: var(--shadow);
}

.ai-header {
  display: flex;
  flex: 0 0 auto;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  margin-bottom: 8px;
}

.ai-title {
  margin: 0;
  color: var(--text-primary);
  font-size: 13px;
  font-weight: 600;
}

.ai-close {
  height: 22px;
  padding: 0 8px;
  border: 1px solid var(--divider);
  border-radius: 6px;
  background: transparent;
  color: var(--text-secondary);
  font-size: 11px;
  cursor: pointer;
}

.ai-close:hover:not(:disabled) {
  background: var(--surface-hover);
  color: var(--text-primary);
}

.ai-close:disabled {
  cursor: not-allowed;
  opacity: 0.6;
}

.ai-status,
.ai-error {
  margin: 6px 0;
  font-size: 11.5px;
  line-height: 1.6;
}

.ai-status {
  color: var(--text-muted);
}

.ai-error {
  color: #c46a6a;
}

.ai-body {
  flex: 1;
  min-height: 0;
  padding-right: 2px;
  overflow-y: auto;
}

.ai-section + .ai-section {
  margin-top: 10px;
}

.ai-section-title {
  margin: 0 0 5px;
  color: var(--text-secondary);
  font-size: 11px;
  font-weight: 600;
}

.ai-item {
  display: flex;
  align-items: flex-start;
  gap: 6px;
  padding: 4px 2px;
  cursor: pointer;
}

.ai-item input {
  flex: 0 0 auto;
  margin: 2px 0 0;
  accent-color: var(--accent);
  cursor: pointer;
}

.ai-item-body {
  display: flex;
  flex-direction: column;
  gap: 2px;
  min-width: 0;
}

.ai-item-title {
  color: var(--text-primary);
  font-size: 11.5px;
}

.ai-item-sub {
  color: var(--text-muted);
  font-size: 10.5px;
  line-height: 1.5;
  overflow-wrap: anywhere;
}

.ai-tags {
  display: flex;
  flex-wrap: wrap;
  gap: 3px;
}

.ai-tag {
  padding: 0 5px;
  border-radius: 999px;
  background: var(--accent-soft);
  color: var(--accent);
  font-size: 9.5px;
  line-height: 16px;
}

.ai-category {
  align-self: flex-start;
  padding: 0 6px;
  border-radius: 999px;
  background: var(--accent-soft);
  color: var(--accent);
  font-size: 10px;
  line-height: 16px;
}

.ai-hint {
  margin: 2px 0 0;
  color: var(--text-muted);
  font-size: 10px;
  line-height: 1.5;
}

.ai-footer {
  display: flex;
  flex: 0 0 auto;
  justify-content: flex-end;
  gap: 8px;
  margin-top: 10px;
}

.ai-footer .primary-btn:disabled,
.ai-footer .cancel-btn:disabled {
  cursor: not-allowed;
  opacity: 0.6;
}
</style>
