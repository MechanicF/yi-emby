import { reactive } from 'vue'
import { prefersReducedMotion } from './utils/color.js'

// Tiny hand-rolled router/store — no vue-router dependency needed for a
// single-window desktop app. route: { name, params }
export const store = reactive({
  route: { name: 'home', params: {} },
  history: [],
  direction: 'forward', // forward | back — drives page transition
  servers: [],
  serversLoaded: false,
  views: [], // media libraries of the active server, for the top bar
  settings: null,
  // Bumped on server switch: App keys HomeView by this, so the home page
  // remounts and issues exactly one getHome for the new server (no
  // double request — see App.vue note).
  homeEpoch: 0,
  // Counts learned from real loads only (null = unknown, hide in UI).
  resumeCount: null,
  favoritesCount: null,
  // Last getHome DTO { serverId, data } for stale-while-revalidate:
  // home renders cached content instantly, refresh replaces it.
  homeCache: {}, // 按 serverId 分槽（0.6.3 切服互不覆盖）
  // Shared-element (poster FLIP) payload captured at click time:
  // { itemId, src, rect:{x,y,width,height}, t }
  shared: null,
  // 详情页缓存（0.6.2）：播放退出回详情秒回，保留季/滚动，进度后台刷新
  detailCache: {},
})

// Toast = shadcn-vue Sonner（vue-sonner）；同文案去重合并计数（×N），
// id 固定为 kind+文案，重复调用更新同一条并重置计时。
import { toast as sonnerToast } from 'vue-sonner'
const toastCounts = new Map()
const cleanToastMessage = (message) => String(message || '')
  .replace(/^Error invoking remote method '[^']+':\s*/i, '')
  .replace(/^(?:\[?IPC\]?|invoke)\s*[:：-]\s*/i, '')
export function toast(message, kind = 'info') {
  message = cleanToastMessage(message)
  const id = `${kind}:${message}`
  const count = (toastCounts.get(id) || 0) + 1
  toastCounts.set(id, count)
  const text = count > 1 ? `${message} ×${count}` : message
  const opts = {
    id, duration: 3800,
    onDismiss: () => toastCounts.delete(id),
    onAutoClose: () => toastCounts.delete(id),
  }
  if (kind === 'error') sonnerToast.error(text, opts)
  else sonnerToast.success(text, opts)
}

export function navigate(name, params = {}, { replace = false } = {}) {
  if (!replace && store.route.name !== 'player') {
    store.history.push({ ...store.route })
    if (store.history.length > 40) store.history.shift()
  }
  store.direction = 'forward'
  store.route = { name, params }
  document.querySelector('.main')?.scrollTo(0, 0)
  window.scrollTo(0, 0)
}

export function goBack(fallback = 'home') {
  const prev = store.history.pop()
  store.direction = 'back'
  store.shared = null
  store.route = prev && prev.name !== 'player' ? prev : { name: fallback, params: {} }
  // 返回首页空白根因之一：.main 滚动位置残留在深处，内容在视口上方
  requestAnimationFrame(() => document.querySelector('.main')?.scrollTo(0, 0))
}

export const activeServer = () => store.servers.find((s) => s.active) || null
const isUrlLikeName = (v) => /^(https?:\/\/|www\.)/i.test(String(v || '').trim()) || String(v || '').includes('://')
const cleanServerName = (v) => {
  const name = String(v || '').trim()
  return name && !isUrlLikeName(name) ? name : ''
}
export const serverHostname = (address) => {
  try { return new URL(address).hostname } catch {
    return String(address || '').replace(/^[^/]+:\/\//, '').split(/[/:?#]/)[0].split('@').pop() || ''
  }
}
// 全站统一：自定义名 > Emby ServerName > 纯主机名，永不显示完整 URL。
// display_name 是后端解析结果；其余分支兼容旧 DTO/mock 与存量 URL name。
export const serverDisplayName = (s) => {
  if (!s) return ''
  return cleanServerName(s.display_name)
    || cleanServerName(s.custom_name)
    || cleanServerName(s.server_name)
    || cleanServerName(s.name)
    || serverHostname(s.address)
    || 'Emby 服务器'
}

// Capture the clicked poster's geometry for the detail-page FLIP.
// Called by PosterCard / hero / episode cards before navigating.
export function captureShared(item, el) {
  if (!item || !el || prefersReducedMotion()) { store.shared = null; return }
  const img = el.querySelector?.('img') || el
  const r = (img.getBoundingClientRect ? img : el).getBoundingClientRect()
  const src = item.poster_url || item.backdrop_url
  if (!src || r.width < 8) { store.shared = null; return }
  store.shared = {
    itemId: item.id,
    src,
    rect: { x: r.x, y: r.y, width: r.width, height: r.height },
    t: Date.now(),
  }
}
