<script setup lang="ts">
import { computed, nextTick, onMounted, onUnmounted, ref, watch } from 'vue'
import { listen } from '@tauri-apps/api/event'
import {
  hideMainWindow,
  importPaths,
  pinMainWindow,
  recordHabitEvent,
} from '../../lib/api'
import type { TabKey } from '../../lib/types'
import { useNotesStore } from '../../stores/notes'
import { useSettingsStore } from '../../stores/settings'
import { useUiStore } from '../../stores/ui'
import NotesView from '../notes/NotesView.vue'
import FilesView from '../files/FilesView.vue'
import ClipboardView from '../clipboard/ClipboardView.vue'
import ActionsView from '../actions/ActionsView.vue'
import SettingsPanel from '../settings/SettingsPanel.vue'

const uiStore = useUiStore()
const settingsStore = useSettingsStore()
const notesStore = useNotesStore()

const views = {
  notes: NotesView,
  files: FilesView,
  clipboard: ClipboardView,
  actions: ActionsView,
}

const TAB_KEYS: TabKey[] = ['notes', 'files', 'clipboard', 'actions']

const activeView = computed(() => views[uiStore.activeTab])

/// 只记录功能与动作，不含便签正文等敏感内容
function trackView(tab: TabKey) {
  recordHabitEvent(tab, 'view').catch((error) => {
    console.warn('[shell] 记录习惯事件失败', error)
  })
}

watch(
  () => uiStore.activeTab,
  (tab) => {
    if (uiStore.visible) {
      trackView(tab)
    }
  },
)

// 呼出时重放渐显动画：只改变透明度，不做位移，避免灰色首帧
const fadeIn = ref(false)
let fadeTimer = -1

async function playFadeIn() {
  if (fadeTimer !== -1) {
    window.clearTimeout(fadeTimer)
    fadeTimer = -1
  }
  fadeIn.value = false
  await nextTick()
  fadeIn.value = true
  fadeTimer = window.setTimeout(() => {
    fadeIn.value = false
    fadeTimer = -1
  }, 200)
}

let unlistenDragActive = () => {}
let unlistenMainVisible = () => {}
let unlistenFilesDropped = () => {}
let unlistenOpenView = () => {}
let unlistenOpenSettings = () => {}

/// 点击窗口内部即视为“完全打开”，移走鼠标不再自动隐藏
function handlePointerDown() {
  pinMainWindow().catch((error) => {
    console.warn('[shell] 固定窗口失败', error)
  })
}

/// 导入中标记：忽略并发的重复拖入，避免重复导入
const importing = ref(false)

/// 拖入事件统一在壳层处理，文件视图尚未挂载时也不会丢事件
/// 隐藏窗口，失败时在控制台留下可定位信息
function handleHideWindow() {
  hideMainWindow().catch((error) => {
    console.warn('[shell] 隐藏窗口失败', error)
  })
}

async function handleFilesDropped(paths: string[]) {
  if (importing.value || paths.length === 0) {
    return
  }
  importing.value = true
  try {
    const imported = await importPaths(paths)
    // 达到上限被拒绝时不强行切换标签页，只保留系统通知
    if (imported.length > 0) {
      uiStore.setTab('files')
    }
  } catch (error) {
    // 后端已发送系统通知，这里只记录日志
    console.warn('[shell] 导入拖入文件失败', error)
  } finally {
    importing.value = false
  }
}

onMounted(async () => {
  void settingsStore.load()

  unlistenDragActive = await listen('drag-active', (event) => {
    uiStore.dragActive = Boolean(event.payload)
  })

  unlistenMainVisible = await listen('main-visible', (event) => {
    const visible = Boolean(event.payload)
    uiStore.visible = visible
    if (visible) {
      trackView(uiStore.activeTab)
      void playFadeIn()
    }
  })

  unlistenFilesDropped = await listen<string[]>('files-dropped', (event) => {
    const paths = Array.isArray(event.payload) ? event.payload : []
    void handleFilesDropped(paths)
  })

  // 托盘菜单：切到指定视图或打开设置
  unlistenOpenView = await listen<string>('open-view', (event) => {
    const tab = event.payload as TabKey
    if (TAB_KEYS.includes(tab)) {
      uiStore.setTab(tab)
    }
    uiStore.settingsOpen = false
  })

  unlistenOpenSettings = await listen('open-settings', () => {
    uiStore.settingsOpen = true
  })
})

onUnmounted(() => {
  unlistenDragActive()
  unlistenMainVisible()
  unlistenFilesDropped()
  unlistenOpenView()
  unlistenOpenSettings()
  unlistenDragActive = () => {}
  unlistenMainVisible = () => {}
  unlistenFilesDropped = () => {}
  unlistenOpenView = () => {}
  unlistenOpenSettings = () => {}
  if (fadeTimer !== -1) {
    window.clearTimeout(fadeTimer)
    fadeTimer = -1
  }
})
</script>

<template>
  <section
    class="app-shell"
    :class="{ 'drag-active': uiStore.dragActive, 'fade-in': fadeIn }"
    @pointerdown="handlePointerDown"
  >
    <header
      class="title-bar"
      data-tauri-drag-region
    >
      <span
        class="product-name"
        data-tauri-drag-region
      >
        CraftingTable
      </span>
      <div
        class="title-actions"
        @mousedown.stop
      >
        <button
          type="button"
          class="icon-btn"
          title="设置"
          aria-label="设置"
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
            <circle
              cx="12"
              cy="12"
              r="3"
            />
            <path
              d="M19.4 15a1.65 1.65 0 0 0 .33 1.82l.06.06a2 2 0 1 1-2.83 2.83l-.06-.06a1.65 1.65 0 0 0-1.82-.33 1.65 1.65 0 0 0-1 1.51V21a2 2 0 1 1-4 0v-.09a1.65 1.65 0 0 0-1.08-1.51 1.65 1.65 0 0 0-1.82.33l-.06.06a2 2 0 1 1-2.83-2.83l.06-.06a1.65 1.65 0 0 0 .33-1.82 1.65 1.65 0 0 0-1.51-1H3a2 2 0 1 1 0-4h.09a1.65 1.65 0 0 0 1.51-1 1.65 1.65 0 0 0-.33-1.82l-.06-.06a2 2 0 1 1 2.83-2.83l.06.06a1.65 1.65 0 0 0 1.82.33H9a1.65 1.65 0 0 0 1-1.51V3a2 2 0 1 1 4 0v.09a1.65 1.65 0 0 0 1 1.51 1.65 1.65 0 0 0 1.82-.33l.06-.06a2 2 0 1 1 2.83 2.83l-.06.06a1.65 1.65 0 0 0-.33 1.82V9a1.65 1.65 0 0 0 1.51 1H21a2 2 0 1 1 0 4h-.09a1.65 1.65 0 0 0-1.51 1z"
            />
          </svg>
        </button>
        <button
          type="button"
          class="icon-btn"
          title="隐藏窗口"
          aria-label="隐藏窗口"
          @click="handleHideWindow"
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
            <path d="M3 3l18 18" />
            <path d="M10.6 10.6a2 2 0 0 0 2.8 2.8" />
            <path d="M9.9 5.1A10.4 10.4 0 0 1 12 5c7 0 10 7 10 7a17.8 17.8 0 0 1-3.2 4.2" />
            <path d="M6.6 6.6A17.8 17.8 0 0 0 2 12s3 7 10 7a10.4 10.4 0 0 0 5.4-1.6" />
          </svg>
        </button>
      </div>
    </header>

    <nav
      class="tab-bar"
      aria-label="视图切换"
    >
      <button
        type="button"
        class="tab-btn"
        :class="{ active: uiStore.activeTab === 'notes' }"
        @click="uiStore.setTab('notes')"
      >
        备忘
      </button>
      <button
        type="button"
        class="tab-btn"
        :class="{ active: uiStore.activeTab === 'files' }"
        @click="uiStore.setTab('files')"
      >
        文件
      </button>
      <button
        type="button"
        class="tab-btn"
        :class="{ active: uiStore.activeTab === 'clipboard' }"
        @click="uiStore.setTab('clipboard')"
      >
        剪贴板
      </button>
      <button
        type="button"
        class="tab-btn"
        :class="{ active: uiStore.activeTab === 'actions' }"
        @click="uiStore.setTab('actions')"
      >
        自定义
      </button>
    </nav>

    <div class="content">
      <KeepAlive>
        <component :is="activeView" />
      </KeepAlive>
      <SettingsPanel />
    </div>

    <footer class="footer-bar">
      <span class="mode-tag">
        临时 {{ notesStore.temp.length }} · 永久 {{ notesStore.permanent.length }}
      </span>
      <button
        v-if="uiStore.activeTab === 'notes'"
        type="button"
        class="permanent-btn"
        :disabled="notesStore.promotableIds.length === 0"
        :title="
          notesStore.promotableIds.length === 0
            ? '先选中或勾选一条临时便签'
            : '写入数据库，成为永久便签'
        "
        @click="notesStore.requestPromote()"
      >
        {{
          notesStore.promotableIds.length > 1
            ? `批量升华 (${notesStore.promotableIds.length})`
            : '升华'
        }}
      </button>
    </footer>
  </section>
</template>
