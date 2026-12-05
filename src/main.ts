import { createApp } from 'vue'
import { createPinia } from 'pinia'
import App from './App.vue'
import './styles.css'
import { hideMainWindow } from './lib/api'

// 应用入口：挂载 Vue 与 Pinia
const app = createApp(App)
app.use(createPinia())
app.mount('#app')

// 主窗口有焦点时按 Esc 隐藏；其余按键不拦截
window.addEventListener('keydown', (event) => {
  if (event.key === 'Escape') {
    hideMainWindow().catch((error) => {
      console.warn('[window] 隐藏窗口失败', error)
    })
  }
})

// 关闭 WebView2 默认右键菜单
window.addEventListener('contextmenu', (event) => {
  event.preventDefault()
})

// 文件拖入时让 WebView2 显示“可放置”光标而不是禁止图标。
// 实际文件路径由 Rust 窗口拖放事件（files-dropped）处理，这里只接管浏览器默认行为。
window.addEventListener('dragenter', (event) => {
  event.preventDefault()
})
window.addEventListener('dragover', (event) => {
  event.preventDefault()
  if (event.dataTransfer) {
    event.dataTransfer.dropEffect = 'copy'
  }
})
window.addEventListener('drop', (event) => {
  event.preventDefault()
})
