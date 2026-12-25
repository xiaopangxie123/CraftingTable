<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref, watch } from 'vue'
import { listen } from '@tauri-apps/api/event'
import {
  checkUpdate,
  hideMainWindow,
  importPaths,
  openUpdatePage,
  pinMainWindow,
  recordHabitEvent,
} from '../../lib/api'
import { t } from '../../lib/i18n'
import type { TabKey, UpdateInfo } from '../../lib/types'
import { useNotesStore } from '../../stores/notes'
import { useSettingsStore } from '../../stores/settings'
import { useUiStore } from '../../stores/ui'
import NotesView from '../notes/NotesView.vue'
import FilesView from '../files/FilesView.vue'
import ClipboardView from '../clipboard/ClipboardView.vue'
import ActionsView from '../actions/ActionsView.vue'
import SettingsPanel from '../settings/SettingsPanel.vue'
import WelcomeDialog from '../welcome/WelcomeDialog.vue'
import TextContextMenu from '../../components/TextContextMenu.vue'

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

/// 视图切换方向：按 Tab 顺序决定向左还是向右滑动
const viewDirection = ref<'forward' | 'backward'>('forward')
/// 便签 ↔ 剪贴板互转时使用更醒目的跳转动效
const jumpFx = ref(false)
let jumpFxTimer = -1
const viewTransition = computed(() => {
  if (jumpFx.value) {
    return 'view-jump'
  }
  return viewDirection.value === 'forward' ? 'view-forward' : 'view-backward'
})

/// 只记录功能与动作，不含便签正文等敏感内容
function trackView(tab: TabKey) {
  recordHabitEvent(tab, 'view').catch((error) => {
    console.warn('[shell] 记录习惯事件失败', error)
  })
}

watch(
  () => uiStore.activeTab,
  (tab, prev) => {
    const nextIndex = TAB_KEYS.indexOf(tab)
    const prevIndex = prev ? TAB_KEYS.indexOf(prev) : nextIndex
    viewDirection.value = nextIndex >= prevIndex ? 'forward' : 'backward'
    // 一次性动效标记：读完即清空，避免影响后续普通切换
    jumpFx.value = uiStore.viewFx === 'jump'
    uiStore.viewFx = null
    if (jumpFx.value) {
      window.clearTimeout(jumpFxTimer)
      jumpFxTimer = window.setTimeout(() => {
        jumpFx.value = false
        jumpFxTimer = -1
      }, 680)
    }
    if (uiStore.visible) {
      trackView(tab)
    }
  },
)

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

/// 更新提示：仅在发现新版本且用户未关闭时显示
const updateInfo = ref<UpdateInfo | null>(null)
const updateDismissed = ref(false)

function maybeCheckUpdate() {
  if (!settingsStore.settings.updateCheckEnabled) {
    return
  }
  void checkUpdate()
    .then((info) => {
      if (!info) {
        return
      }
      updateInfo.value = info
      updateDismissed.value = false
      console.info('[update] 发现新版本', info.version)
    })
    .catch((error) => {
      console.warn('[update] 检查更新失败', error)
    })
}

function dismissUpdate() {
  updateDismissed.value = true
}

async function openReleasePage() {
  if (!updateInfo.value) {
    return
  }
  try {
    await openUpdatePage(updateInfo.value.url)
    updateDismissed.value = true
  } catch (error) {
    console.warn('[update] 打开更新页面失败', error)
  }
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
  // 等设置载入后再决定是否自动检查更新
  void settingsStore.load().then(() => {
    maybeCheckUpdate()
  })

  unlistenDragActive = await listen('drag-active', (event) => {
    uiStore.dragActive = Boolean(event.payload)
  })

  unlistenMainVisible = await listen('main-visible', (event) => {
    const visible = Boolean(event.payload)
    uiStore.visible = visible
    if (visible) {
      trackView(uiStore.activeTab)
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
})
</script>

<template>
  <section
    class="app-shell"
    :class="{ 'drag-active': uiStore.dragActive }"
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
          :title="t('设置', 'Settings')"
          :aria-label="t('设置', 'Settings')"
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
          :title="t('最小化', 'Minimize')"
          :aria-label="t('最小化', 'Minimize')"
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
            <path d="M5 12h14" />
          </svg>
        </button>
      </div>
    </header>

    <nav
      class="tab-bar"
      :aria-label="t('视图切换', 'Switch view')"
    >
      <button
        type="button"
        class="tab-btn"
        :class="{ active: uiStore.activeTab === 'notes' }"
        @click="uiStore.setTab('notes')"
      >
        {{ t('备忘', 'Notes') }}
      </button>
      <button
        type="button"
        class="tab-btn"
        :class="{ active: uiStore.activeTab === 'files' }"
        @click="uiStore.setTab('files')"
      >
        {{ t('文件', 'Files') }}
      </button>
      <button
        type="button"
        class="tab-btn"
        :class="{ active: uiStore.activeTab === 'clipboard' }"
        @click="uiStore.setTab('clipboard')"
      >
        {{ t('剪贴板', 'Clipboard') }}
      </button>
      <button
        type="button"
        class="tab-btn"
        :class="{ active: uiStore.activeTab === 'actions' }"
        @click="uiStore.setTab('actions')"
      >
        {{ t('自定义', 'Actions') }}
      </button>
    </nav>

    <div
      v-if="updateInfo && !updateDismissed"
      class="update-banner"
      role="status"
    >
      <div class="update-banner-text">
        <strong>
          {{
            t('发现新版本 {version}', 'Update {version} available', {
              version: updateInfo.version,
            })
          }}
        </strong>
        <span>
          {{
            t(
              '前往 GitHub 查看更新说明并下载。',
              'See what’s new and download it on GitHub.',
            )
          }}
        </span>
      </div>
      <div class="update-banner-actions">
        <button
          type="button"
          class="update-banner-link"
          @click="openReleasePage"
        >
          {{ t('前往 GitHub', 'Open GitHub') }}
        </button>
        <button
          type="button"
          class="update-banner-dismiss"
          :title="t('稍后', 'Later')"
          :aria-label="t('稍后', 'Later')"
          @click="dismissUpdate"
        >
          ×
        </button>
      </div>
    </div>

    <div
      class="content"
      :class="{ 'content-jump': jumpFx }"
    >
      <Transition
        :name="viewTransition"
        mode="out-in"
      >
        <KeepAlive>
          <component :is="activeView" />
        </KeepAlive>
      </Transition>
      <SettingsPanel />
    </div>

    <footer class="footer-bar">
      <span class="mode-tag">
        {{
          t(
            '临时 {temp} · 永久 {permanent}',
            'Temp {temp} · Permanent {permanent}',
            { temp: notesStore.temp.length, permanent: notesStore.permanent.length },
          )
        }}
      </span>
      <button
        v-if="uiStore.activeTab === 'notes'"
        type="button"
        class="permanent-btn"
        :disabled="notesStore.promotableIds.length === 0"
        :title="
          notesStore.promotableIds.length === 0
            ? t('先选中或勾选一条临时便签', 'Select a temporary note first')
            : t('写入数据库，成为永久便签', 'Save to the database as a permanent note')
        "
        @click="notesStore.requestPromote()"
      >
        {{
          notesStore.promotableIds.length > 1
            ? t('批量升华 ({count})', 'Promote ({count})', {
                count: notesStore.promotableIds.length,
              })
            : t('升华', 'Promote')
        }}
      </button>
    </footer>

    <TextContextMenu />
    <WelcomeDialog />
  </section>
</template>
