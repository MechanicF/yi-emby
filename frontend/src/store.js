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
  toasts: [], // Toast Stack：最多 3 条叠放
  // Bumped on server switch: App keys HomeView by this, so the home page
  // remounts and issues exactly one getHome for the new server (no
  // double request — see App.vue note).
  homeEpoch: 0,
  // Counts learned from real loads only (null = unknown, hide in UI).
  resumeCount: null,
  favoritesCount: null,
  // Last getHome DTO { serverId, data } for stale-while-revalidate:
  // home renders cached content instantly, refresh replaces it.
  homeCache: null,
  // Shared-element (poster FLIP) payload captured at click time:
  // { itemId, src, rect:{x,y,width,height}, t }
  shared: null,
})

let toastSeq = 0
const toastTimers = new Map()
export function toast(message, kind = 'info') {
  // 同文案去重合并：计数 +1 并重置消失计时，不再三条叠在一起
  const existing = store.toasts.find((t) => t.message === message && t.kind === kind)
  if (existing) {
    existing.count = (existing.count || 1) + 1
    store.toasts = [...store.toasts.filter((t) => t.id !== existing.id), existing]
    clearTimeout(toastTimers.get(existing.id))
    toastTimers.set(existing.id, setTimeout(() => {
      store.toasts = store.toasts.filter((t) => t.id !== existing.id)
      toastTimers.delete(existing.id)
    }, 3800))
    return
  }
  const id = ++toastSeq
  store.toasts = [...store.toasts.slice(-2), { message, kind, id, count: 1 }]
  toastTimers.set(id, setTimeout(() => {
    store.toasts = store.toasts.filter((t) => t.id !== id)
    toastTimers.delete(id)
  }, 3800))
}

export function navigate(name, params = {}, { replace = false } = {}) {
  if (!replace && store.route.name !== 'player') {
    store.history.push({ ...store.route })
    if (store.history.length > 40) store.history.shift()
  }
  store.direction = 'forward'
  store.route = { name, params }
  window.scrollTo(0, 0)
}

export function goBack(fallback = 'home') {
  const prev = store.history.pop()
  store.direction = 'back'
  store.shared = null
  store.route = prev && prev.name !== 'player' ? prev : { name: fallback, params: {} }
}

export const activeServer = () => store.servers.find((s) => s.active) || null
export const serverDisplayName = (s) => (s ? s.server_name || s.name || 'Emby 服务器' : '')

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
