<script setup lang="ts">
import { onMounted, onUnmounted, ref } from 'vue'
import { openReadme, showMainWindow, takeFirstLaunch } from '../../lib/api'
import { t } from '../../lib/i18n'

/// 仅首次启动显示：后端在启动时判定并消费标记
const visible = ref(false)
/// 正在打开 GitHub，避免重复点击
const opening = ref(false)
const errorMessage = ref('')

function close() {
  visible.value = false
  errorMessage.value = ''
}

async function openReadmePage() {
  if (opening.value) {
    return
  }
  opening.value = true
  errorMessage.value = ''
  try {
    await openReadme()
    close()
  } catch (error) {
    const detail = error instanceof Error ? error.message : String(error)
    errorMessage.value = t(
      '打开 README 失败：{detail}',
      'Failed to open README: {detail}',
      { detail },
    )
    console.warn('[welcome] 打开 README 失败', error)
  } finally {
    opening.value = false
  }
}

/// Esc 关闭欢迎弹窗，同时阻止全局 Esc 隐藏窗口
function handleKeydown(event: KeyboardEvent) {
  if (event.key !== 'Escape' || !visible.value) {
    return
  }
  event.stopImmediatePropagation()
  close()
}

onMounted(async () => {
  window.addEventListener('keydown', handleKeydown, true)
  try {
    if (!(await takeFirstLaunch())) {
      return
    }
    visible.value = true
    // 首次启动主窗口默认隐藏，主动呼出以便看到提示
    await showMainWindow()
  } catch (error) {
    console.warn('[welcome] 读取首次启动标记失败', error)
  }
})

onUnmounted(() => {
  window.removeEventListener('keydown', handleKeydown, true)
})
</script>

<template>
  <Transition name="welcome-dialog">
    <div
      v-if="visible"
      class="welcome-overlay"
    >
      <div
        class="welcome-card"
        role="dialog"
        aria-modal="true"
        :aria-label="t('欢迎使用 CraftingTable', 'Welcome to CraftingTable')"
      >
        <p class="welcome-title">
          {{ t('欢迎使用 CraftingTable', 'Welcome to CraftingTable') }}
        </p>
        <p class="welcome-text">
          {{
            t(
              '这是你第一次启动 CraftingTable。建议先阅读 GitHub 上的 README，了解快捷键、临时便签与文件中转等基本用法。',
              'This is your first launch of CraftingTable. Read the README on GitHub to learn the shortcuts, temporary notes, and file transfer.',
            )
          }}
        </p>
        <p
          v-if="errorMessage"
          class="welcome-error"
        >
          {{ errorMessage }}
        </p>
        <div class="welcome-actions">
          <button
            type="button"
            class="welcome-plain"
            @click="close"
          >
            {{ t('取消', 'Cancel') }}
          </button>
          <button
            type="button"
            class="welcome-primary"
            :disabled="opening"
            @click="openReadmePage"
          >
            {{ opening ? t('打开中…', 'Opening…') : t('阅读 README', 'Read README') }}
          </button>
        </div>
      </div>
    </div>
  </Transition>
</template>

<style scoped>
.welcome-overlay {
  position: absolute;
  inset: 0;
  z-index: 30;
  display: flex;
  align-items: center;
  justify-content: center;
  padding: 20px;
  background: rgba(12, 12, 20, 0.28);
  backdrop-filter: blur(2px);
  -webkit-backdrop-filter: blur(2px);
}

.welcome-card {
  width: 100%;
  max-width: 300px;
  padding: 16px;
  border: 1px solid var(--divider);
  border-radius: 12px;
  background: var(--panel-bg);
  box-shadow: var(--shadow);
}

.welcome-title {
  margin: 0 0 8px;
  color: var(--text-primary);
  font-size: 13.5px;
  font-weight: 600;
}

.welcome-text {
  margin: 0 0 14px;
  color: var(--text-secondary);
  font-size: 11.5px;
  line-height: 1.7;
}

.welcome-error {
  margin: -6px 0 12px;
  color: #c46a6a;
  font-size: 11.5px;
  line-height: 1.5;
  word-break: break-word;
}

.welcome-actions {
  display: flex;
  justify-content: flex-end;
  gap: 8px;
}

.welcome-plain {
  height: 26px;
  padding: 0 12px;
  border: 1px solid var(--divider);
  border-radius: 8px;
  background: transparent;
  color: var(--text-secondary);
  font-size: 11.5px;
  cursor: pointer;
}

.welcome-plain:hover {
  background: var(--surface-hover);
  color: var(--text-primary);
}

.welcome-primary {
  height: 26px;
  padding: 0 14px;
  border: none;
  border-radius: 8px;
  background: var(--accent);
  color: #fff;
  font-size: 11.5px;
  cursor: pointer;
  transition: background-color 0.15s ease;
}

.welcome-primary:hover:not(:disabled) {
  background: var(--accent-strong);
}

.welcome-primary:disabled {
  cursor: not-allowed;
  opacity: 0.6;
}

/* 进入与关闭都做淡入淡出 + 卡片轻微缩放，与其他弹窗一致 */
.welcome-dialog-enter-active,
.welcome-dialog-leave-active {
  transition: opacity 0.16s ease;
}

.welcome-dialog-enter-from,
.welcome-dialog-leave-to {
  opacity: 0;
}

.welcome-dialog-enter-active .welcome-card,
.welcome-dialog-leave-active .welcome-card {
  transition:
    opacity 0.18s ease,
    transform 0.18s ease;
}

.welcome-dialog-enter-from .welcome-card,
.welcome-dialog-leave-to .welcome-card {
  opacity: 0;
  transform: translateY(-6px) scale(0.97);
}

@media (prefers-reduced-motion: reduce) {
  .welcome-dialog-enter-active,
  .welcome-dialog-leave-active,
  .welcome-dialog-enter-active .welcome-card,
  .welcome-dialog-leave-active .welcome-card {
    transition: none;
  }
}
</style>
