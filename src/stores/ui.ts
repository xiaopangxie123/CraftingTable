import { defineStore } from 'pinia'
import type { TabKey } from '../lib/types'

export const useUiStore = defineStore('ui', {
  state: () => ({
    activeTab: 'notes' as TabKey,
    settingsOpen: false,
    dragActive: false,
    visible: false,
    /// 待聚焦的临时便签：剪贴板「存为便签」写入，便签页消费后清空
    focusTempId: null as number | null,
    /// 下一次视图切换使用的动效：jump 表示便签 ↔ 剪贴板互转的跳转动效
    viewFx: null as 'jump' | null,
    /// 便签「推入剪贴板」后自增，剪贴板页据此高亮最新条目
    clipboardPulse: 0,
  }),

  actions: {
    setTab(tab: TabKey) {
      this.activeTab = tab
    },

    /// 切到便签页并请求选中、聚焦指定临时便签
    requestFocusTemp(id: number) {
      this.viewFx = 'jump'
      this.activeTab = 'notes'
      this.focusTempId = id
    },

    /// 从便签跳到剪贴板页，并高亮刚推入的条目
    requestClipboardJump() {
      this.viewFx = 'jump'
      this.activeTab = 'clipboard'
      this.clipboardPulse += 1
    },

    /// 取出剪贴板高亮标记并清空，避免重复高亮
    consumeClipboardPulse(): boolean {
      if (this.clipboardPulse === 0) {
        return false
      }
      this.clipboardPulse = 0
      return true
    },

    /// 取出待聚焦便签并清空标记，避免重复聚焦
    consumeFocusTemp(): number | null {
      const id = this.focusTempId
      this.focusTempId = null
      return id
    },

    toggleSettings() {
      this.settingsOpen = !this.settingsOpen
    },
  },
})
