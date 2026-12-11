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
  }),

  actions: {
    setTab(tab: TabKey) {
      this.activeTab = tab
    },

    /// 切到便签页并请求选中、聚焦指定临时便签
    requestFocusTemp(id: number) {
      this.activeTab = 'notes'
      this.focusTempId = id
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
