import { defineStore } from 'pinia'
import { prefersReducedMotion } from '../utils/color.js'

// 应用中央状态（Pinia，0.6.15 状态收敛）：路由/服务器/当前服/设置/
// 首页与详情缓存全部收在这里，页面组件只读状态、调 action，
// 不再各处散落手写 reactive。播放状态见 stores/playback.js。
// 路由仍是手写轻量路由（单窗口桌面应用不需要 vue-router），
// 只是状态与跳转动作统一归 store 管。
export const useAppStore = defineStore('app', {
  state: () => ({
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
    // 首页缓存按 serverId 分槽（0.6.3 切服互不覆盖），
    // stale-while-revalidate：先渲染缓存，后台刷新替换。
    homeCache: {},
    // Shared-element (poster FLIP) payload captured at click time:
    // { itemId, src, rect:{x,y,width,height}, t }
    shared: null,
    // 详情页缓存（0.6.2）：播放退出回详情秒回，保留季/滚动，进度后台刷新
    detailCache: {},
  }),
  getters: {
    activeServer: (state) => state.servers.find((s) => s.active) || null,
    noServer: (state) => state.serversLoaded && state.servers.length === 0,
  },
  actions: {
    navigate(name, params = {}, { replace = false } = {}) {
      if (!replace && this.route.name !== 'player') {
        this.history.push({ ...this.route })
        if (this.history.length > 40) this.history.shift()
      }
      this.direction = 'forward'
      this.route = { name, params }
      document.querySelector('.main')?.scrollTo(0, 0)
      window.scrollTo(0, 0)
    },
    goBack(fallback = 'home') {
      const prev = this.history.pop()
      this.direction = 'back'
      this.shared = null
      this.route = prev && prev.name !== 'player' ? prev : { name: fallback, params: {} }
      // 返回首页空白根因之一：.main 滚动位置残留在深处，内容在视口上方
      requestAnimationFrame(() => document.querySelector('.main')?.scrollTo(0, 0))
    },
    // 标记当前服（只改 active 标记，不清缓存；清理由调用方按场景选
    // invalidateServerScoped 的档位，保持各入口原有语义）。
    markActiveServer(id) {
      this.servers = this.servers.map((s) => ({ ...s, active: s.id === id }))
    },
    // 切服后旧服的分类/计数作废；bumpEpoch 让首页重挂载只发一次
    // getHome，clearHistory 用于手动切服/删服后返回栈作废，
    // clearHomeCache 用于搜索跨服跳转（首页缓存整槽重拉）。
    invalidateServerScoped({ bumpEpoch = false, clearHistory = false, clearHomeCache = false, clearCounts = true } = {}) {
      this.views = []
      if (clearCounts) { this.resumeCount = null; this.favoritesCount = null }
      if (bumpEpoch) this.homeEpoch++
      if (clearHistory) this.history = []
      if (clearHomeCache) this.homeCache = null
    },
    // Capture the clicked poster's geometry for the detail-page FLIP.
    // Called by PosterCard / hero / episode cards before navigating.
    captureShared(item, el) {
      if (!item || !el || prefersReducedMotion()) { this.shared = null; return }
      const img = el.querySelector?.('img') || el
      const r = (img.getBoundingClientRect ? img : el).getBoundingClientRect()
      const src = item.poster_url || item.backdrop_url
      if (!src || r.width < 8) { this.shared = null; return }
      this.shared = {
        itemId: item.id,
        src,
        rect: { x: r.x, y: r.y, width: r.width, height: r.height },
        t: Date.now(),
      }
    },
  },
})
