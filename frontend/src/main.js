import { createApp } from 'vue'
import App from './App.vue'
import { pinia } from './stores/pinia.js'
import './assets/tailwind.css'
import 'vue-sonner/style.css'
import './styles.css'

createApp(App).use(pinia).mount('#app')

// 禁用 WebView 右键菜单（输入框/文本域保留粘贴菜单）
document.addEventListener('contextmenu', (e) => {
  if (e.target?.closest?.('input, textarea, [contenteditable="true"]')) return
  e.preventDefault()
})
