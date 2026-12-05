import { defineConfig } from 'vite'
import vue from '@vitejs/plugin-vue'

// Tauri 开发服务器固定 1420 端口，避免与常用 Vite 端口冲突
export default defineConfig({
  plugins: [vue()],
  clearScreen: false,
  server: {
    port: 1420,
    strictPort: true,
    watch: {
      ignored: ['**/src-tauri/**'],
    },
  },
})
