import { defineStore } from 'pinia'
import type { TabKey } from '../lib/types'

export const useUiStore = defineStore('ui', {
  state: () => ({
    activeTab: 'notes' as TabKey,
    settingsOpen: false,
    dragActive: false,
    visible: false,
  }),

  actions: {
    setTab(tab: TabKey) {
      this.activeTab = tab
    },

    toggleSettings() {
      this.settingsOpen = !this.settingsOpen
    },
  },
})
