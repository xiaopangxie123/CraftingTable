<script setup lang="ts">
import { computed, nextTick, onMounted, onUnmounted, ref } from 'vue'
import { readClipboardText, writeClipboardText } from '../lib/api'
import {
  extraContextActions,
  pasteHandlers,
  type ContextMenuAction,
} from '../lib/contextActions'
import { t } from '../lib/i18n'

type EditableField = HTMLInputElement | HTMLTextAreaElement

/// 只对这些文本输入类型提供右键菜单；number/date 等不支持选区操作
const TEXT_INPUT_TYPES = new Set([
  'text',
  'search',
  'url',
  'tel',
  'email',
  'password',
])

const visible = ref(false)
const x = ref(0)
const y = ref(0)
const menuEl = ref<HTMLElement | null>(null)
const editable = ref<EditableField | null>(null)
const selectionText = ref('')
const rangeStart = ref(0)
const rangeEnd = ref(0)

const hasSelection = computed(() => selectionText.value.length > 0)

/// 当前输入框匹配到的扩展菜单项（如便签的 AI 续写 / 优化）
const matchedActions = computed<ContextMenuAction[]>(() => {
  const field = editable.value
  if (!field) {
    return []
  }
  return extraContextActions.value.filter((action) => action.match(field))
})

/// 正在执行的扩展菜单项，执行期间保持菜单显示并置灰其他项
const busyActionId = ref('')

async function runExtraAction(action: ContextMenuAction) {
  const field = editable.value
  if (!field || busyActionId.value) {
    return
  }

  busyActionId.value = action.id
  try {
    await action.run(field)
  } catch (error) {
    console.warn('[context-menu] 扩展菜单执行失败', error)
  } finally {
    busyActionId.value = ''
    hide()
  }
}

function isEditableField(element: Element): element is EditableField {
  if (element instanceof HTMLTextAreaElement) {
    return true
  }
  if (element instanceof HTMLInputElement) {
    return TEXT_INPUT_TYPES.has(element.type)
  }
  return false
}

function hide() {
  visible.value = false
  editable.value = null
  selectionText.value = ''
}

/// 先按光标位置展开，再按菜单尺寸限制在窗口内
async function openAt(clientX: number, clientY: number) {
  x.value = clientX
  y.value = clientY
  visible.value = true
  await nextTick()

  const rect = menuEl.value?.getBoundingClientRect()
  if (!rect) {
    return
  }
  const margin = 6
  x.value = Math.max(
    margin,
    Math.min(clientX, window.innerWidth - rect.width - margin),
  )
  y.value = Math.max(
    margin,
    Math.min(clientY, window.innerHeight - rect.height - margin),
  )
}

function onContextMenu(event: MouseEvent) {
  const target = event.target
  // 菜单自身的右键不重复弹出
  if (target instanceof Node && menuEl.value?.contains(target)) {
    event.preventDefault()
    return
  }

  const element = target instanceof Element ? target : null
  const field = element?.closest('input, textarea')
  if (field && isEditableField(field) && !field.disabled) {
    event.preventDefault()
    if (document.activeElement !== field) {
      field.focus()
    }
    const start = field.selectionStart ?? field.value.length
    const end = field.selectionEnd ?? start
    editable.value = field
    selectionText.value = field.value.slice(start, end)
    rangeStart.value = start
    rangeEnd.value = end
    void openAt(event.clientX, event.clientY)
    return
  }

  // 普通文本选中时只提供复制
  const selected = window.getSelection()?.toString() ?? ''
  if (selected) {
    event.preventDefault()
    editable.value = null
    selectionText.value = selected
    void openAt(event.clientX, event.clientY)
    return
  }

  hide()
}

/// 点击菜单会转移焦点，操作前恢复原选区
function restoreRange(field: EditableField) {
  field.focus()
  field.setSelectionRange(rangeStart.value, rangeEnd.value)
}

async function copySelection(): Promise<boolean> {
  if (!selectionText.value) {
    return false
  }
  try {
    await writeClipboardText(selectionText.value)
    return true
  } catch (error) {
    console.warn('[context-menu] 复制失败', error)
    return false
  }
}

async function handleCut() {
  const field = editable.value
  if (!field || !hasSelection.value || field.readOnly) {
    hide()
    return
  }

  const copied = await copySelection()
  if (copied) {
    restoreRange(field)
    // execCommand 会触发 input 事件并保留撤销栈
    if (!document.execCommand('delete')) {
      field.setRangeText('', rangeStart.value, rangeEnd.value, 'end')
      field.dispatchEvent(new Event('input', { bubbles: true }))
    }
  }
  hide()
}

async function handleCopy() {
  await copySelection()
  hide()
}

async function handlePaste() {
  const field = editable.value
  if (!field || field.readOnly) {
    hide()
    return
  }

  try {
    restoreRange(field)
    // 剪贴板只有图片时读取文本会失败，按空文本处理并交给图片粘贴处理器
    const text = await readClipboardText().catch(() => '')
    if (text) {
      if (!document.execCommand('insertText', false, text)) {
        const start = field.selectionStart ?? field.value.length
        const end = field.selectionEnd ?? start
        field.setRangeText(text, start, end, 'end')
        field.dispatchEvent(new Event('input', { bubbles: true }))
      }
      return
    }
    for (const handler of pasteHandlers.value) {
      if (await handler(field)) {
        return
      }
    }
  } catch (error) {
    console.warn('[context-menu] 粘贴失败', error)
  } finally {
    hide()
  }
}

function handleSelectAll() {
  const field = editable.value
  if (!field) {
    return
  }
  field.focus()
  field.select()
  hide()
}

function onPointerDown(event: PointerEvent) {
  if (!visible.value) {
    return
  }
  const target = event.target
  if (target instanceof Node && menuEl.value?.contains(target)) {
    return
  }
  hide()
}

/// Esc 只关闭菜单，不能继续触发全局的“隐藏主窗口”
function onKeyDown(event: KeyboardEvent) {
  if (!visible.value || event.key !== 'Escape') {
    return
  }
  event.preventDefault()
  event.stopPropagation()
  hide()
}

function onWindowBlur() {
  hide()
}

function onViewportChange() {
  hide()
}

onMounted(() => {
  window.addEventListener('contextmenu', onContextMenu, true)
  window.addEventListener('pointerdown', onPointerDown, true)
  window.addEventListener('keydown', onKeyDown, true)
  window.addEventListener('blur', onWindowBlur)
  window.addEventListener('resize', onViewportChange)
  window.addEventListener('scroll', onViewportChange, true)
})

onUnmounted(() => {
  window.removeEventListener('contextmenu', onContextMenu, true)
  window.removeEventListener('pointerdown', onPointerDown, true)
  window.removeEventListener('keydown', onKeyDown, true)
  window.removeEventListener('blur', onWindowBlur)
  window.removeEventListener('resize', onViewportChange)
  window.removeEventListener('scroll', onViewportChange, true)
})
</script>

<template>
  <Teleport to="body">
    <div
      v-if="visible"
      ref="menuEl"
      class="text-context-menu"
      :style="{ left: `${x}px`, top: `${y}px` }"
      role="menu"
      @mousedown.prevent
      @contextmenu.prevent
    >
      <button
        v-if="editable && !editable.readOnly"
        type="button"
        class="text-context-item"
        :disabled="!hasSelection"
        role="menuitem"
        @click="handleCut"
      >
        <span>{{ t('剪切', 'Cut') }}</span>
        <span class="text-context-shortcut">Ctrl+X</span>
      </button>
      <button
        v-if="editable || hasSelection"
        type="button"
        class="text-context-item"
        :disabled="!hasSelection"
        role="menuitem"
        @click="handleCopy"
      >
        <span>{{ t('复制', 'Copy') }}</span>
        <span class="text-context-shortcut">Ctrl+C</span>
      </button>
      <button
        v-if="editable && !editable.readOnly"
        type="button"
        class="text-context-item"
        role="menuitem"
        @click="handlePaste"
      >
        <span>{{ t('粘贴', 'Paste') }}</span>
        <span class="text-context-shortcut">Ctrl+V</span>
      </button>
      <button
        v-if="editable"
        type="button"
        class="text-context-item"
        role="menuitem"
        @click="handleSelectAll"
      >
        <span>{{ t('全选', 'Select all') }}</span>
        <span class="text-context-shortcut">Ctrl+A</span>
      </button>
      <template v-if="matchedActions.length > 0">
        <div class="text-context-divider" />
        <button
          v-for="action in matchedActions"
          :key="action.id"
          type="button"
          class="text-context-item"
          role="menuitem"
          :disabled="!!busyActionId || (action.disabled?.() ?? false)"
          @click="runExtraAction(action)"
        >
          <span>
            {{
              busyActionId === action.id
                ? t('处理中…', 'Working…')
                : action.label()
            }}
          </span>
        </button>
      </template>
    </div>
  </Teleport>
</template>

<style scoped>
.text-context-menu {
  position: fixed;
  z-index: 1000;
  min-width: 152px;
  padding: 4px;
  border: 1px solid var(--divider);
  border-radius: 10px;
  background: var(--panel-bg);
  box-shadow: 0 10px 28px rgba(0, 0, 0, 0.18);
  backdrop-filter: blur(20px) saturate(140%);
  -webkit-backdrop-filter: blur(20px) saturate(140%);
  user-select: none;
}

.text-context-item {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 18px;
  width: 100%;
  height: 28px;
  padding: 0 9px;
  border: none;
  border-radius: 7px;
  background: transparent;
  color: var(--text-primary);
  font-size: 12px;
  text-align: left;
  cursor: pointer;
}

.text-context-item:hover:not(:disabled) {
  background: var(--surface-hover);
}

.text-context-item:disabled {
  color: var(--text-muted);
  cursor: default;
}

.text-context-shortcut {
  color: var(--text-muted);
  font-size: 10px;
}

.text-context-divider {
  height: 1px;
  margin: 4px 6px;
  background: var(--divider);
}
</style>
