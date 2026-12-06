<script setup lang="ts">
import { onMounted, ref } from 'vue'
import {
  createQuickAction,
  deleteQuickAction,
  listQuickActions,
  runQuickAction,
  updateQuickAction,
} from '../../lib/api'
import type { QuickAction, QuickActionType } from '../../lib/types'

interface ActionDraft {
  id: number | null
  label: string
  actionType: QuickActionType
  target: string
}

const actions = ref<QuickAction[]>([])
const errorMessage = ref('')
const loading = ref(false)
const saving = ref(false)
const runningId = ref<number | null>(null)
const pendingDeleteId = ref<number | null>(null)
const draft = ref<ActionDraft | null>(null)
const viewMode = ref<'list' | 'grid'>('list')

function toggleView() {
  viewMode.value = viewMode.value === 'list' ? 'grid' : 'list'
  pendingDeleteId.value = null
}

const typeLabels: Record<QuickActionType, string> = {
  run_command: '命令',
  open_url: '网页',
  open_path: '文件/软件',
}

const placeholders: Record<QuickActionType, string> = {
  run_command: '例如：notepad.exe 或 start https://example.com',
  open_url: 'https://example.com',
  open_path: 'C:\\Program Files\\App\\App.exe',
}

function errorText(error: unknown, fallback: string): string {
  if (error instanceof Error) {
    return error.message
  }
  return typeof error === 'string' && error ? error : fallback
}

async function loadActions() {
  loading.value = true
  try {
    actions.value = await listQuickActions()
    const existing = new Set(actions.value.map((item) => item.id))
    if (pendingDeleteId.value !== null && !existing.has(pendingDeleteId.value)) {
      pendingDeleteId.value = null
    }
  } catch (error) {
    errorMessage.value = errorText(error, '读取自定义功能失败')
    console.warn('[actions] 读取失败', error)
  } finally {
    loading.value = false
  }
}

function startCreate() {
  errorMessage.value = ''
  pendingDeleteId.value = null
  draft.value = {
    id: null,
    label: '',
    actionType: 'run_command',
    target: '',
  }
}

function startEdit(action: QuickAction) {
  errorMessage.value = ''
  pendingDeleteId.value = null
  draft.value = {
    id: action.id,
    label: action.label,
    actionType: action.actionType,
    target: action.target,
  }
}

function cancelEdit() {
  draft.value = null
  errorMessage.value = ''
}

async function saveAction() {
  const current = draft.value
  if (!current || saving.value) {
    return
  }
  errorMessage.value = ''

  if (!current.label.trim()) {
    errorMessage.value = '请填写名称'
    return
  }
  if (!current.target.trim()) {
    errorMessage.value = '请填写执行内容'
    return
  }

  saving.value = true
  try {
    if (current.id === null) {
      await createQuickAction(
        current.label,
        current.actionType,
        current.target,
      )
    } else {
      await updateQuickAction(
        current.id,
        current.label,
        current.actionType,
        current.target,
      )
    }
    draft.value = null
    await loadActions()
  } catch (error) {
    errorMessage.value = errorText(error, '保存自定义功能失败')
    console.warn('[actions] 保存失败', error)
  } finally {
    saving.value = false
  }
}

async function confirmDelete(id: number) {
  try {
    await deleteQuickAction(id)
    pendingDeleteId.value = null
    if (draft.value?.id === id) {
      draft.value = null
    }
    await loadActions()
  } catch (error) {
    errorMessage.value = errorText(error, '删除自定义功能失败')
    console.warn('[actions] 删除失败', error)
  }
}

async function runAction(action: QuickAction) {
  if (runningId.value !== null) {
    return
  }
  runningId.value = action.id
  errorMessage.value = ''
  try {
    await runQuickAction(action.id)
  } catch (error) {
    errorMessage.value = errorText(error, '执行失败')
    console.warn('[actions] 执行失败', error)
  } finally {
    runningId.value = null
  }
}

onMounted(() => {
  void loadActions()
})
</script>

<template>
  <section class="actions-view">
    <header class="actions-toolbar">
      <div class="actions-summary">
        <span class="actions-count">{{ actions.length }} 个功能</span>
        <span class="actions-hint">命令 / 网页 / 文件</span>
      </div>
      <div class="toolbar-actions">
        <button
          type="button"
          class="view-toggle"
          :title="viewMode === 'list' ? '切换为大图标' : '切换为列表'"
          :aria-label="viewMode === 'list' ? '切换为大图标' : '切换为列表'"
          @click="toggleView"
        >
          <svg
            v-if="viewMode === 'list'"
            width="14"
            height="14"
            viewBox="0 0 24 24"
            fill="none"
            stroke="currentColor"
            stroke-width="1.8"
            stroke-linecap="round"
            stroke-linejoin="round"
            aria-hidden="true"
          >
            <rect
              x="3"
              y="3"
              width="7"
              height="7"
              rx="1.5"
            />
            <rect
              x="14"
              y="3"
              width="7"
              height="7"
              rx="1.5"
            />
            <rect
              x="3"
              y="14"
              width="7"
              height="7"
              rx="1.5"
            />
            <rect
              x="14"
              y="14"
              width="7"
              height="7"
              rx="1.5"
            />
          </svg>
          <svg
            v-else
            width="14"
            height="14"
            viewBox="0 0 24 24"
            fill="none"
            stroke="currentColor"
            stroke-width="1.8"
            stroke-linecap="round"
            stroke-linejoin="round"
            aria-hidden="true"
          >
            <path d="M8 6h13M8 12h13M8 18h13" />
            <circle
              cx="3.5"
              cy="6"
              r="1"
            />
            <circle
              cx="3.5"
              cy="12"
              r="1"
            />
            <circle
              cx="3.5"
              cy="18"
              r="1"
            />
          </svg>
        </button>
        <button
          type="button"
          class="add-btn"
          :disabled="saving"
          @click="startCreate"
        >
          添加
        </button>
      </div>
    </header>

    <div
      v-if="errorMessage"
      class="actions-error"
    >
      <span class="error-text">{{ errorMessage }}</span>
      <button
        type="button"
        class="error-close"
        title="关闭"
        aria-label="关闭错误提示"
        @click="errorMessage = ''"
      >
        ×
      </button>
    </div>

    <div
      v-if="loading && actions.length === 0"
      class="actions-empty"
    >
      <p>正在加载…</p>
    </div>
    <div
      v-else-if="actions.length === 0 && !draft"
      class="actions-empty"
    >
      <p>还没有自定义功能</p>
      <p class="actions-empty-hint">
        点击「添加」创建执行命令、打开网页或打开文件/软件的按钮
      </p>
    </div>

    <div
      v-if="actions.length > 0 && viewMode === 'list'"
      class="actions-list"
    >
      <div
        v-for="action in actions"
        :key="action.id"
        class="action-card"
      >
        <div class="action-main">
          <span
            class="action-type"
            :class="`type-${action.actionType}`"
          >{{ typeLabels[action.actionType] }}</span>
          <span class="action-label">{{ action.label }}</span>
          <span
            class="action-target"
            :title="action.target"
          >{{ action.target }}</span>
        </div>
        <div class="action-buttons">
          <button
            type="button"
            class="run-btn"
            :disabled="runningId !== null || saving"
            @click="runAction(action)"
          >
            {{ runningId === action.id ? '执行中…' : '执行' }}
          </button>
          <button
            type="button"
            class="mini-btn"
            :disabled="saving"
            @click="startEdit(action)"
          >
            编辑
          </button>
          <template v-if="pendingDeleteId === action.id">
            <button
              type="button"
              class="mini-btn danger"
              :disabled="saving"
              @click="confirmDelete(action.id)"
            >
              确认
            </button>
            <button
              type="button"
              class="mini-btn"
              @click="pendingDeleteId = null"
            >
              取消
            </button>
          </template>
          <button
            v-else
            type="button"
            class="mini-btn danger"
            :disabled="saving"
            @click="pendingDeleteId = action.id"
          >
            删除
          </button>
        </div>
      </div>
    </div>

    <div
      v-if="actions.length > 0 && viewMode === 'grid'"
      class="actions-grid"
    >
      <div
        v-for="action in actions"
        :key="action.id"
        class="action-tile"
        :class="{ running: runningId === action.id }"
        role="button"
        tabindex="0"
        @click="runAction(action)"
        @keydown.enter.prevent="runAction(action)"
      >
        <span class="tile-icon">
          <svg
            v-if="action.actionType === 'run_command'"
            width="22"
            height="22"
            viewBox="0 0 24 24"
            fill="none"
            stroke="currentColor"
            stroke-width="1.7"
            stroke-linecap="round"
            stroke-linejoin="round"
            aria-hidden="true"
          >
            <rect
              x="3"
              y="4"
              width="18"
              height="16"
              rx="3"
            />
            <path d="M7 9l3 3-3 3" />
            <path d="M12.5 15H17" />
          </svg>
          <svg
            v-else-if="action.actionType === 'open_url'"
            width="22"
            height="22"
            viewBox="0 0 24 24"
            fill="none"
            stroke="currentColor"
            stroke-width="1.7"
            stroke-linecap="round"
            stroke-linejoin="round"
            aria-hidden="true"
          >
            <circle
              cx="12"
              cy="12"
              r="9"
            />
            <path d="M3 12h18" />
            <ellipse
              cx="12"
              cy="12"
              rx="4"
              ry="9"
            />
          </svg>
          <svg
            v-else
            width="22"
            height="22"
            viewBox="0 0 24 24"
            fill="none"
            stroke="currentColor"
            stroke-width="1.7"
            stroke-linecap="round"
            stroke-linejoin="round"
            aria-hidden="true"
          >
            <path d="M3 7a2 2 0 0 1 2-2h5l2 2h7a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z" />
          </svg>
        </span>
        <span class="tile-label">{{ action.label }}</span>
        <span class="tile-meta">{{ typeLabels[action.actionType] }}</span>

        <div
          class="tile-actions"
          @click.stop
        >
          <button
            type="button"
            class="tile-btn"
            title="编辑"
            aria-label="编辑"
            :disabled="saving"
            @click="startEdit(action)"
          >
            <svg
              width="11"
              height="11"
              viewBox="0 0 24 24"
              fill="none"
              stroke="currentColor"
              stroke-width="2"
              stroke-linecap="round"
              stroke-linejoin="round"
              aria-hidden="true"
            >
              <path d="M4 20h4L18 10l-4-4L4 16z" />
              <path d="M13 6l4 4" />
            </svg>
          </button>
          <button
            type="button"
            class="tile-btn danger"
            title="删除"
            aria-label="删除"
            :disabled="saving"
            @click="pendingDeleteId = action.id"
          >
            <svg
              width="11"
              height="11"
              viewBox="0 0 24 24"
              fill="none"
              stroke="currentColor"
              stroke-width="2"
              stroke-linecap="round"
              stroke-linejoin="round"
              aria-hidden="true"
            >
              <path d="M4 7h16" />
              <path d="M9 7V5h6v2" />
              <path d="M7 7l1 13h8l1-13" />
            </svg>
          </button>
        </div>

        <span
          v-if="runningId === action.id"
          class="tile-running"
        >执行中…</span>

        <div
          v-if="pendingDeleteId === action.id"
          class="tile-confirm"
          @click.stop
        >
          <span>删除这个功能？</span>
          <div class="tile-confirm-buttons">
            <button
              type="button"
              class="tile-confirm-btn danger"
              :disabled="saving"
              @click="confirmDelete(action.id)"
            >
              删除
            </button>
            <button
              type="button"
              class="tile-confirm-btn"
              @click="pendingDeleteId = null"
            >
              取消
            </button>
          </div>
        </div>
      </div>
    </div>

    <div
      v-if="draft"
      class="action-editor"
    >
      <div class="editor-row">
        <label
          class="editor-label"
          for="quick-label"
        >名称</label>
        <input
          id="quick-label"
          v-model="draft.label"
          class="editor-input"
          type="text"
          maxlength="32"
          autocomplete="off"
          spellcheck="false"
          placeholder="例如：打开终端"
          :disabled="saving"
        >
      </div>
      <div class="editor-row">
        <label
          class="editor-label"
          for="quick-type"
        >类型</label>
        <select
          id="quick-type"
          v-model="draft.actionType"
          class="editor-input"
          :disabled="saving"
        >
          <option value="run_command">
            执行命令
          </option>
          <option value="open_url">
            打开网页
          </option>
          <option value="open_path">
            打开文件/软件
          </option>
        </select>
      </div>
      <div class="editor-row editor-row-column">
        <label
          class="editor-label"
          for="quick-target"
        >执行内容</label>
        <textarea
          id="quick-target"
          v-model="draft.target"
          class="editor-textarea"
          :placeholder="placeholders[draft.actionType]"
          :disabled="saving"
        />
      </div>
      <div class="editor-footer">
        <button
          type="button"
          class="mini-btn"
          :disabled="saving"
          @click="cancelEdit"
        >
          取消
        </button>
        <button
          type="button"
          class="save-btn"
          :disabled="saving"
          @click="saveAction"
        >
          {{ saving ? '保存中…' : '保存' }}
        </button>
      </div>
    </div>
  </section>
</template>

<style scoped>
.actions-view {
  display: flex;
  flex-direction: column;
  height: 100%;
  min-height: 0;
  padding: 10px 10px 0;
  overflow-y: auto;
}

.actions-toolbar {
  display: flex;
  flex: 0 0 auto;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  padding-bottom: 8px;
}

.actions-summary {
  display: flex;
  align-items: baseline;
  gap: 6px;
  min-width: 0;
}

.actions-count {
  color: var(--text-primary);
  font-size: 12px;
  font-weight: 600;
}

.actions-hint {
  color: var(--text-muted);
  font-size: 10px;
}

.toolbar-actions {
  display: flex;
  flex: 0 0 auto;
  align-items: center;
  gap: 6px;
}

.view-toggle {
  display: flex;
  width: 26px;
  height: 26px;
  align-items: center;
  justify-content: center;
  padding: 0;
  border: 1px solid var(--divider);
  border-radius: 8px;
  background: transparent;
  color: var(--text-secondary);
  cursor: pointer;
  transition:
    background-color 0.15s ease,
    color 0.15s ease;
}

.view-toggle:hover {
  background: var(--surface-hover);
  color: var(--text-primary);
}

.add-btn,
.run-btn,
.save-btn {
  flex: 0 0 auto;
  height: 26px;
  padding: 0 12px;
  border: 1px solid transparent;
  border-radius: 8px;
  background: var(--accent);
  color: #fff;
  font-size: 11.5px;
  cursor: pointer;
  transition: background-color 0.15s ease;
}

.add-btn:hover:not(:disabled),
.run-btn:hover:not(:disabled),
.save-btn:hover:not(:disabled) {
  background: var(--accent-strong);
}

.add-btn:disabled,
.run-btn:disabled,
.save-btn:disabled {
  cursor: not-allowed;
  opacity: 0.55;
}

.actions-error {
  display: flex;
  flex: 0 0 auto;
  align-items: flex-start;
  gap: 8px;
  margin: 0 0 8px;
  padding: 6px 8px;
  border-radius: 8px;
  background: rgba(185, 85, 85, 0.12);
  color: #c46a6a;
  font-size: 11px;
  line-height: 1.5;
}

.error-text {
  flex: 1;
  min-width: 0;
  padding-top: 1px;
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

.actions-list {
  display: flex;
  flex: 0 0 auto;
  flex-direction: column;
  gap: 6px;
}

.actions-grid {
  display: grid;
  flex: 0 0 auto;
  grid-template-columns: repeat(3, minmax(0, 1fr));
  gap: 8px;
}

.action-tile {
  position: relative;
  display: flex;
  min-height: 98px;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  gap: 4px;
  padding: 12px 8px 10px;
  border: 1px solid var(--divider);
  border-radius: 10px;
  background: var(--surface);
  cursor: pointer;
  text-align: center;
  transition:
    background-color 0.15s ease,
    border-color 0.15s ease;
}

.action-tile:hover {
  border-color: var(--accent);
  background: var(--surface-hover);
}

.action-tile:focus-visible {
  outline: 2px solid var(--accent);
  outline-offset: 1px;
}

.action-tile.running {
  cursor: progress;
}

.tile-icon {
  display: flex;
  width: 38px;
  height: 38px;
  align-items: center;
  justify-content: center;
  border-radius: 10px;
  background: var(--accent-soft);
  color: var(--accent);
}

.tile-label {
  max-width: 100%;
  overflow: hidden;
  color: var(--text-primary);
  font-size: 12px;
  font-weight: 500;
  white-space: nowrap;
  text-overflow: ellipsis;
}

.tile-meta {
  color: var(--text-muted);
  font-size: 9.5px;
}

.tile-actions {
  position: absolute;
  top: 4px;
  right: 4px;
  display: flex;
  gap: 2px;
  opacity: 0;
  transition: opacity 0.15s ease;
}

.action-tile:hover .tile-actions,
.action-tile:focus-within .tile-actions {
  opacity: 1;
}

.tile-btn {
  display: flex;
  width: 20px;
  height: 20px;
  align-items: center;
  justify-content: center;
  padding: 0;
  border: none;
  border-radius: 5px;
  background: var(--surface-active);
  color: var(--text-secondary);
  cursor: pointer;
}

.tile-btn:hover:not(:disabled) {
  color: var(--text-primary);
}

.tile-btn.danger:hover:not(:disabled) {
  color: #c05b5b;
}

.tile-btn:disabled {
  cursor: not-allowed;
  opacity: 0.5;
}

.tile-running {
  position: absolute;
  inset: 0;
  display: flex;
  align-items: center;
  justify-content: center;
  border-radius: 10px;
  background: rgba(0, 0, 0, 0.28);
  color: #fff;
  font-size: 11px;
}

.tile-confirm {
  position: absolute;
  inset: 0;
  display: flex;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  gap: 6px;
  padding: 6px;
  border-radius: 10px;
  background: var(--panel-bg);
  cursor: default;
}

.tile-confirm > span {
  color: var(--text-secondary);
  font-size: 10.5px;
}

.tile-confirm-buttons {
  display: flex;
  gap: 4px;
}

.tile-confirm-btn {
  height: 22px;
  padding: 0 8px;
  border: 1px solid var(--divider);
  border-radius: 6px;
  background: var(--surface);
  color: var(--text-secondary);
  font-size: 10px;
  cursor: pointer;
}

.tile-confirm-btn:hover:not(:disabled) {
  background: var(--surface-hover);
  color: var(--text-primary);
}

.tile-confirm-btn.danger {
  border-color: transparent;
  background: rgba(185, 85, 85, 0.14);
  color: #c05b5b;
}

.tile-confirm-btn:disabled {
  cursor: not-allowed;
  opacity: 0.5;
}

.action-card {
  display: flex;
  align-items: center;
  gap: 8px;
  padding: 8px;
  border: 1px solid var(--divider);
  border-radius: 10px;
  background: var(--surface);
}

.action-main {
  display: flex;
  flex: 1;
  flex-direction: column;
  gap: 3px;
  min-width: 0;
}

.action-type {
  align-self: flex-start;
  padding: 0 6px;
  border-radius: 999px;
  background: var(--accent-soft);
  color: var(--accent);
  font-size: 9.5px;
  line-height: 16px;
}

.action-label {
  overflow: hidden;
  color: var(--text-primary);
  font-size: 12px;
  font-weight: 500;
  white-space: nowrap;
  text-overflow: ellipsis;
}

.action-target {
  overflow: hidden;
  color: var(--text-muted);
  font-size: 10px;
  white-space: nowrap;
  text-overflow: ellipsis;
}

.action-buttons {
  display: flex;
  flex: 0 0 auto;
  align-items: center;
  gap: 4px;
}

.mini-btn {
  height: 24px;
  padding: 0 8px;
  border: 1px solid var(--divider);
  border-radius: 6px;
  background: transparent;
  color: var(--text-secondary);
  font-size: 10.5px;
  cursor: pointer;
  transition: background-color 0.15s ease;
}

.mini-btn:hover:not(:disabled) {
  background: var(--surface-hover);
  color: var(--text-primary);
}

.mini-btn.danger {
  border-color: transparent;
  background: rgba(185, 85, 85, 0.14);
  color: #c05b5b;
}

.mini-btn:disabled {
  cursor: not-allowed;
  opacity: 0.5;
}

.actions-empty {
  display: flex;
  flex: 0 0 auto;
  flex-direction: column;
  align-items: center;
  gap: 6px;
  padding: 32px 12px;
  color: var(--text-muted);
  text-align: center;
}

.actions-empty p {
  margin: 0;
  font-size: 12px;
}

.actions-empty-hint {
  font-size: 10.5px !important;
  line-height: 1.6;
}

.action-editor {
  display: flex;
  flex: 0 0 auto;
  flex-direction: column;
  gap: 8px;
  margin-top: 10px;
  margin-bottom: 10px;
  padding: 10px;
  border: 1px solid var(--divider);
  border-radius: 10px;
  background: var(--panel-bg);
}

.editor-row {
  display: flex;
  align-items: center;
  gap: 8px;
}

.editor-row-column {
  align-items: flex-start;
}

.editor-label {
  flex: 0 0 52px;
  color: var(--text-secondary);
  font-size: 11px;
}

.editor-input,
.editor-textarea {
  flex: 1;
  min-width: 0;
  padding: 6px 8px;
  border: 1px solid var(--divider);
  border-radius: 8px;
  outline: none;
  background: var(--surface);
  color: var(--text-primary);
  font-family: inherit;
  font-size: 11.5px;
}

.editor-input {
  height: 30px;
  padding: 0 8px;
}

.editor-textarea {
  min-height: 64px;
  line-height: 1.5;
  resize: vertical;
}

.editor-input:focus,
.editor-textarea:focus {
  border-color: var(--accent);
}

.editor-input:disabled,
.editor-textarea:disabled {
  cursor: not-allowed;
  opacity: 0.6;
}

.editor-footer {
  display: flex;
  justify-content: flex-end;
  gap: 6px;
}
</style>
