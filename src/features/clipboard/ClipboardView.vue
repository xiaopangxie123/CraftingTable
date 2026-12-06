<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref } from 'vue'
import { listen } from '@tauri-apps/api/event'
import { clearClipboard, copyClipboard, listClipboard } from '../../lib/api'
import { t } from '../../lib/i18n'
import type { ClipItem } from '../../lib/types'
import { useSettingsStore } from '../../stores/settings'

const settingsStore = useSettingsStore()

const items = ref<ClipItem[]>([])
const errorMessage = ref('')
const confirmClear = ref(false)
/// 清空进行中，避免重复提交
const busy = ref(false)
/// 正在写回剪贴板的条目，防止连续点击
const copyingId = ref<number | null>(null)
/// 写回成功后的短暂高亮
const selectedId = ref<number | null>(null)

const hasItems = computed(() => items.value.length > 0)

let selectTimer = -1
let unlistenClipboardUpdated = () => {}

function showError(actionZh: string, actionEn: string, error: unknown) {
  const detail = error instanceof Error ? error.message : String(error)
  errorMessage.value = t(
    `${actionZh}：{detail}`,
    `${actionEn}: {detail}`,
    { detail },
  )
  console.warn(`[clipboard] ${actionZh}`, error)
}

function formatClipTime(timestamp: number): string {
  const diff = Date.now() - timestamp
  if (diff < 60_000) {
    return t('刚刚', 'Just now')
  }
  if (diff < 3_600_000) {
    return t('{count} 分钟前', '{count} minutes ago', {
      count: Math.floor(diff / 60_000),
    })
  }

  const date = new Date(timestamp)
  const now = new Date()
  const sameDay =
    date.getFullYear() === now.getFullYear() &&
    date.getMonth() === now.getMonth() &&
    date.getDate() === now.getDate()

  const hours = String(date.getHours()).padStart(2, '0')
  const minutes = String(date.getMinutes()).padStart(2, '0')
  const time = `${hours}:${minutes}`
  return sameDay ? time : `${date.getMonth() + 1}/${date.getDate()} ${time}`
}

async function loadClipboard() {
  try {
    items.value = await listClipboard()
  } catch (error) {
    showError(
      '加载剪贴板历史失败',
      'Failed to load clipboard history',
      error,
    )
  }
}

function clearSelection() {
  if (selectTimer !== -1) {
    window.clearTimeout(selectTimer)
    selectTimer = -1
  }
  selectedId.value = null
}

function markSelected(id: number) {
  clearSelection()
  selectedId.value = id
  selectTimer = window.setTimeout(() => {
    selectedId.value = null
    selectTimer = -1
  }, 1500)
}

async function copyItem(item: ClipItem) {
  if (copyingId.value !== null || busy.value) {
    return
  }
  copyingId.value = item.id
  errorMessage.value = ''
  clearSelection()
  try {
    await copyClipboard(item.id, settingsStore.settings.clipboardAutoPaste)
    markSelected(item.id)
  } catch (error) {
    showError('复制到剪贴板失败', 'Failed to copy to clipboard', error)
  } finally {
    copyingId.value = null
  }
}

function requestClear() {
  if (hasItems.value && !busy.value) {
    confirmClear.value = true
  }
}

function cancelClear() {
  confirmClear.value = false
}

async function confirmClearAction() {
  confirmClear.value = false
  busy.value = true
  clearSelection()
  try {
    await clearClipboard()
    await loadClipboard()
  } catch (error) {
    showError(
      '清空剪贴板历史失败',
      'Failed to clear clipboard history',
      error,
    )
  } finally {
    busy.value = false
  }
}

onMounted(async () => {
  void loadClipboard()

  unlistenClipboardUpdated = await listen('clipboard-updated', () => {
    void loadClipboard()
  })
})

onUnmounted(() => {
  unlistenClipboardUpdated()
  unlistenClipboardUpdated = () => {}
  clearSelection()
})
</script>

<template>
  <section class="clipboard-view">
    <header class="clipboard-toolbar">
      <span class="clipboard-count">{{
        t('最近 {count} 条', 'Recent items: {count}', {
          count: items.length,
        })
      }}</span>
      <button
        type="button"
        class="clear-btn"
        :disabled="!hasItems || busy"
        @click="requestClear"
      >
        {{ t('清空', 'Clear') }}
      </button>
    </header>

    <div
      v-if="errorMessage"
      class="clipboard-error"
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
      v-if="hasItems"
      class="clipboard-list"
    >
      <button
        v-for="item in items"
        :key="item.id"
        type="button"
        class="clip-row"
        :class="{ selected: selectedId === item.id }"
        :disabled="copyingId !== null"
        @click="copyItem(item)"
      >
        <span class="clip-content">{{ item.content }}</span>
        <span class="clip-time">{{ formatClipTime(item.createdAt) }}</span>
      </button>
    </div>

    <div
      v-else
      class="clipboard-empty"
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
        <rect
          x="5"
          y="4"
          width="14"
          height="17"
          rx="2"
        />
        <path d="M9 4a3 3 0 0 1 6 0" />
        <path d="M9 11h6M9 15h6" />
      </svg>
      <p>{{ t('复制任意文本后会自动出现在这里', 'Copy any text and it will show up here') }}</p>
    </div>

    <div
      v-if="confirmClear"
      class="clear-overlay"
    >
      <div
        class="clear-card"
        role="dialog"
        aria-modal="true"
        :aria-label="t('确认清空剪贴板历史', 'Confirm clearing clipboard history')"
      >
        <p class="clear-title">
          {{
            t('清空全部 {count} 条剪贴板历史？', 'Clear all {count} clipboard items?', {
              count: items.length,
            })
          }}
        </p>
        <p class="clear-hint">
          {{ t('清空后无法恢复', 'This cannot be undone') }}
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
  </section>
</template>

<style scoped>
.clipboard-view {
  position: relative;
  display: flex;
  flex-direction: column;
  height: 100%;
  min-height: 0;
  overflow: hidden;
}

.clipboard-toolbar {
  display: flex;
  flex: 0 0 auto;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  padding: 10px 12px;
  border-bottom: 1px solid var(--divider);
}

.clipboard-count {
  color: var(--text-secondary);
  font-size: 12px;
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

.clipboard-error {
  display: flex;
  flex: 0 0 auto;
  align-items: center;
  gap: 8px;
  margin: 0;
  padding: 5px 8px 5px 12px;
  border-bottom: 1px solid var(--divider);
  color: #c46a6a;
  font-size: 11.5px;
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

.clipboard-list {
  display: flex;
  flex: 1;
  flex-direction: column;
  gap: 6px;
  min-height: 0;
  padding: 6px 8px 10px;
  overflow-y: auto;
}

.clip-row {
  display: flex;
  flex: 0 0 auto;
  flex-direction: column;
  gap: 6px;
  width: 100%;
  padding: 9px 10px;
  border: 1px solid transparent;
  border-radius: 10px;
  background: transparent;
  color: inherit;
  font-family: inherit;
  text-align: left;
  cursor: pointer;
  transition:
    background-color 0.15s ease,
    border-color 0.15s ease;
}

.clip-row:hover {
  background: var(--surface-hover);
}

.clip-row:active {
  background: var(--surface-active);
}

.clip-row.selected {
  border-color: var(--accent);
  background: var(--accent-soft);
}

.clip-row:disabled {
  cursor: default;
}

.clip-content {
  display: -webkit-box;
  overflow: hidden;
  color: var(--text-primary);
  font-size: 12px;
  line-height: 1.55;
  white-space: pre-wrap;
  overflow-wrap: anywhere;
  user-select: text;
  -webkit-line-clamp: 3;
  -webkit-box-orient: vertical;
}

.clip-time {
  color: var(--text-muted);
  font-size: 10.5px;
}

.clipboard-empty {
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

.clipboard-empty svg {
  opacity: 0.7;
}

.clipboard-empty p {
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
}

.clear-card {
  width: 100%;
  max-width: 280px;
  padding: 14px;
  border: 1px solid var(--divider);
  border-radius: 12px;
  background: var(--panel-bg);
  box-shadow: var(--shadow);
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
