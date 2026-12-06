import { ref } from 'vue'
import type { Language } from './types'

/// 当前界面语言；组件模板调用 t() 时会读取它，因此切换后自动重新渲染
export const locale = ref<Language>('zh-CN')

/// 切换语言并同步 html lang，供屏幕阅读器与字体渲染使用
export function setLocale(next: Language) {
  locale.value = next
  document.documentElement.lang = next
}

/// 轻量文案函数：中文作为默认值，英文随语言切换；{name} 形式的占位符会被替换
export function t(
  zh: string,
  en: string,
  params?: Record<string, string | number>,
): string {
  const text = locale.value === 'en-US' ? en : zh
  if (!params) {
    return text
  }
  return text.replace(/\{(\w+)\}/g, (match, key: string) => {
    const value = params[key]
    return value === undefined || value === null ? match : String(value)
  })
}

/// 当前是否为英文，便于个别需要按语言调整格式的场景
export function isEnglish(): boolean {
  return locale.value === 'en-US'
}
