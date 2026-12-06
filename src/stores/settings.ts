import { defineStore } from 'pinia'
import { getSettings, saveSetting } from '../lib/api'
import type { Settings, Theme } from '../lib/types'

/// 与后端模型保持一致的默认设置
const DEFAULT_SETTINGS: Settings = {
  globalShortcut: 'Alt+Space',
  theme: 'system',
  autoStart: false,
  clipboardLimit: 100,
  clipboardAutoPaste: false,
  aiEnabled: false,
  aiEndpoint: '',
  aiModel: '',
  aiApiKey: '',
  sharePort: 8787,
  shareTtlMinutes: 30,
  shareTunnelEnabled: false,
  shareTunnelUrl: '',
  shareOneTime: true,
  sharePermanent: false,
  edgeSenseWidth: 8,
  edgeTriggerDelayMs: 150,
  edgeZoneOffsetPercent: 0,
  uiScalePercent: 100,
  habitStatsEnabled: false,
  habitHintEnabled: true,
}

const systemThemeQuery = window.matchMedia('(prefers-color-scheme: dark)')

/// 系统主题监听只注册一次：保存取消函数，切到手动主题时移除
let detachSystemThemeListener: (() => void) | null = null

export const useSettingsStore = defineStore('settings', {
  state: () => ({
    settings: { ...DEFAULT_SETTINGS } as Settings,
    loaded: false,
    systemDark: systemThemeQuery.matches,
  }),

  getters: {
    /// 将 system 解析为实际生效的 light / dark
    effectiveTheme(state): 'light' | 'dark' {
      if (state.settings.theme === 'system') {
        return state.systemDark ? 'dark' : 'light'
      }
      return state.settings.theme
    },
  },

  actions: {
    /// 读取后端设置；失败时回退默认值并继续应用主题
    async load() {
      try {
        this.settings = await getSettings()
      } catch (error) {
        console.warn('读取设置失败，使用默认值', error)
        this.settings = { ...DEFAULT_SETTINGS }
      } finally {
        this.systemDark = systemThemeQuery.matches
        this.loaded = true
        this.applyTheme()
      }
    },

    /// 持久化主题后立即应用到文档；返回是否保存成功，供设置面板提示
    async setTheme(theme: Theme): Promise<boolean> {
      let saved = true
      try {
        await saveSetting('theme', theme)
      } catch (error) {
        console.warn('保存主题设置失败', error)
        saved = false
      }
      this.settings.theme = theme
      this.applyTheme()
      return saved
    },

    /// 仅更新本地状态（供后续设置项复用）
    updateLocal(partial: Partial<Settings>) {
      this.settings = { ...this.settings, ...partial }
    },

    /// 写入 html[data-theme]，并按档位维护系统主题监听
    applyTheme() {
      document.documentElement.dataset.theme = this.effectiveTheme

      if (this.settings.theme === 'system') {
        if (!detachSystemThemeListener) {
          const handleSystemChange = (event: MediaQueryListEvent) => {
            this.systemDark = event.matches
            this.applyTheme()
          }
          systemThemeQuery.addEventListener('change', handleSystemChange)
          detachSystemThemeListener = () => {
            systemThemeQuery.removeEventListener('change', handleSystemChange)
            detachSystemThemeListener = null
          }
        }
      } else if (detachSystemThemeListener) {
        detachSystemThemeListener()
      }
    },
  },
})
