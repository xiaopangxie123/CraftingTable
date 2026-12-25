import { defineStore } from 'pinia'
import { getSettings, saveSetting } from '../lib/api'
import { setLocale } from '../lib/i18n'
import type { Language, Settings, Theme } from '../lib/types'

/// 与后端模型保持一致的默认设置
const DEFAULT_SETTINGS: Settings = {
  globalShortcut: 'Alt+Space',
  theme: 'system',
  language: 'zh-CN',
  accentColor: '#6c5ce7',
  autoStart: false,
  clipboardLimit: 100,
  clipboardAutoPaste: false,
  aiEnabled: false,
  aiEndpoint: '',
  aiModel: '',
  aiApiKey: '',
  aiTtlEnabled: false,
  ocrEnabled: false,
  ocrEndpoint: '',
  ocrModel: '',
  ocrApiKey: '',
  sharePort: 8787,
  shareTtlMinutes: 30,
  shareTunnelEnabled: false,
  shareTunnelUrl: '',
  shareOneTime: true,
  sharePermanent: false,
  receiveEnabled: false,
  receivePort: 8788,
  receivePasswordEnabled: false,
  receivePassword: '',
  edgeSenseWidth: 8,
  edgeTriggerDelayMs: 150,
  edgeZoneOffsetPercent: 0,
  uiScalePercent: 100,
  habitStatsEnabled: false,
  habitHintEnabled: true,
  updateCheckEnabled: true,
  actionsViewMode: 'list',
  folderDragMode: 'zip',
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
        setLocale(this.settings.language)
        this.applyTheme()
      }
    },

    /// 持久化界面语言并立即切换；返回是否保存成功，供设置面板提示
    async setLanguage(language: Language): Promise<boolean> {
      let saved = true
      try {
        await saveSetting('language', language)
      } catch (error) {
        console.warn('保存语言设置失败', error)
        saved = false
      }
      this.settings.language = language
      setLocale(language)
      return saved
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

    /// 持久化主题色并立即应用
    async setAccentColor(color: string): Promise<boolean> {
      let saved = true
      try {
        await saveSetting('accent_color', color)
      } catch (error) {
        console.warn('保存主题色失败', error)
        saved = false
      }
      this.settings.accentColor = color
      this.applyAccent()
      return saved
    },

    /// 持久化自定义功能的列表 / 大图标视图
    async setActionsViewMode(mode: 'list' | 'grid'): Promise<boolean> {
      let saved = true
      try {
        await saveSetting('actions_view_mode', mode)
      } catch (error) {
        console.warn('保存自定义功能视图失败', error)
        saved = false
      }
      this.settings.actionsViewMode = mode
      return saved
    },

    /// 仅更新本地状态（供后续设置项复用）
    updateLocal(partial: Partial<Settings>) {
      this.settings = { ...this.settings, ...partial }
    },

    /// 将强调色写入 CSS 变量，--accent-strong / --accent-soft 在样式中自动派生
    applyAccent() {
      const color = this.settings.accentColor || DEFAULT_SETTINGS.accentColor
      document.documentElement.style.setProperty('--accent', color)
      try {
        window.localStorage.setItem('craftingtable-accent', color)
      } catch {
        // localStorage 不可用时仅依赖当前页面 CSS 变量
      }
    },

    /// 写入 html[data-theme]，并按档位维护系统主题监听
    applyTheme() {
      document.documentElement.dataset.theme = this.effectiveTheme
      this.applyAccent()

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
