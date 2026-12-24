<script setup>
// 沉浸式标题栏窗控（0.5.2）：decorations=false 后自绘最小化/最大化/关闭，
// 原生手感：46px 宽、贴窗口右上角、关闭 hover 红底白图标。
// mock（浏览器截图 QA）下只渲染不动作。
import { ref, onMounted, onBeforeUnmount } from 'vue'
import { isTauri, isElectron } from '../api/client.js'
import { useAppStore } from '../stores/app.js'
const store = useAppStore()
const goBack = store.goBack
import { api } from '../api/client.js'

const maximized = ref(false)
let win = null
let unlistenResize = null

async function refresh() {
  if (win) { try { maximized.value = await win.isMaximized() } catch { /* noop */ } }
}
onMounted(async () => {
  if (isElectron) {
    win = {
      minimize: () => window.yiemby.window.minimize(),
      toggleMaximize: () => window.yiemby.window.toggleMaximize(),
      close: () => window.yiemby.window.close(),
      isMaximized: () => window.yiemby.window.isMaximized(),
    }
    await refresh()
    unlistenResize = window.yiemby.window.onStateChanged(() => refresh())
    return
  }
  if (!isTauri) return
  try {
    const { getCurrentWindow } = await import('@tauri-apps/api/window')
    win = getCurrentWindow()
    await refresh()
    unlistenResize = await win.onResized(refresh)
  } catch { /* 窗控不可用时静默，Alt+F4 仍可关 */ }
})
onBeforeUnmount(() => { try { unlistenResize?.() } catch { /* noop */ } })

// 播放页点关闭先返回详情/首页，不直接退出整个程序（真机反馈）。
// 0.6.21 必须走 PlayerView.exit() 同步清理（清黑层+停播），
// 旧版直接 goBack 绕过 exit，mpv 子窗/黑层残留盖详情页数十秒。
async function onClose() {
  if (store.route?.name === 'player') {
    window.dispatchEvent(new CustomEvent('yiemby-player-exit'))
    return
  }
  // 先告诉后端这是用户真关窗，否则播放中关窗拦截会把 X 当 mpv 异常退出吞掉
  try { await api.requestClose() } catch { /* noop */ }
  act((w) => w.close())
}
async function act(fn) {
  if (!win) return
  try { await fn(win) } catch { /* noop */ }
  refresh()
}
</script>

<template>
  <div class="win-controls" role="group" aria-label="窗口控制">
    <button class="win-btn" title="最小化" aria-label="最小化" @click="act((w) => w.minimize())">
      <svg width="10" height="10" viewBox="0 0 10 10" aria-hidden="true"><path d="M0 5h10" stroke="currentColor" stroke-width="1" /></svg>
    </button>
    <button
      class="win-btn" :title="maximized ? '向下还原' : '最大化'"
      :aria-label="maximized ? '向下还原' : '最大化'"
      @click="act((w) => w.toggleMaximize())"
    >
      <svg v-if="!maximized" width="10" height="10" viewBox="0 0 10 10" aria-hidden="true">
        <rect x="0.5" y="0.5" width="9" height="9" fill="none" stroke="currentColor" stroke-width="1" />
      </svg>
      <svg v-else width="10" height="10" viewBox="0 0 10 10" aria-hidden="true">
        <path d="M2.5 2.5v-2h7v7h-2M0.5 2.5h7v7h-7z" fill="none" stroke="currentColor" stroke-width="1" />
      </svg>
    </button>
    <button class="win-btn close" :title="store.route?.name === 'player' ? '返回' : '关闭'" :aria-label="store.route?.name === 'player' ? '返回' : '关闭'" @click="onClose">
      <svg width="10" height="10" viewBox="0 0 10 10" aria-hidden="true">
        <path d="M0 0l10 10M10 0L0 10" stroke="currentColor" stroke-width="1" />
      </svg>
    </button>
  </div>
</template>
