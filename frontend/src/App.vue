<script setup>
import { ref, computed, watch, nextTick, onMounted, defineAsyncComponent } from 'vue'
import { useDebounceFn } from '@vueuse/core'
import { api } from './api/client.js'
import { useAppStore } from './stores/app.js'
import { toast } from './utils/toast.js'
const store = useAppStore()
const updateStore = useUpdateStore()
const navigate = store.navigate
import { setImageCacheMb } from './utils/imageCache.js'
import { prefersReducedMotion } from './utils/color.js'
import TopBar from './components/TopBar.vue'
import WindowControls from './components/WindowControls.vue'
import Sonner from './components/ui/Sonner.vue'
import UpdateProgress from './components/UpdateProgress.vue'
import ConfirmDialog from './components/ConfirmDialog.vue'
import { useUpdateStore } from './stores/update.js'
// 命令面板懒加载：cmdk 不进首屏，Ctrl+K 前已 idle 预取
const CommandPalette = defineAsyncComponent(() => import('./components/CommandPalette.vue'))
import HomeView from './views/HomeView.vue'
const LibraryView = defineAsyncComponent(() => import('./views/LibraryView.vue'))
const CategoriesView = defineAsyncComponent(() => import('./views/CategoriesView.vue'))
const SearchView = defineAsyncComponent(() => import('./views/SearchView.vue'))
const FavoritesView = defineAsyncComponent(() => import('./views/FavoritesView.vue'))
const ContinueView = defineAsyncComponent(() => import('./views/ContinueView.vue'))
const DetailView = defineAsyncComponent(() => import('./views/DetailView.vue'))
const PlayerView = defineAsyncComponent(() => import('./views/PlayerView.vue'))
import ServersView from './views/ServersView.vue'
const SettingsView = defineAsyncComponent(() => import('./views/SettingsView.vue'))

const booting = ref(true)
const route = computed(() => store.route)
const noServer = computed(() => store.serversLoaded && store.servers.length === 0)
// Without a server only the server/settings pages make sense.
const effectiveRoute = computed(() => {
  if (noServer.value && !['servers', 'settings'].includes(route.value.name)) {
    return { name: 'servers', params: {} }
  }
  return route.value
})

// View identity for transitions/remounts. Home is keyed by homeEpoch
// (server switch) only — anchor/edit params must not remount it (that
// would re-issue getHome). Search similarly keeps its state and reacts
// to the query prop.
const viewKey = computed(() => {
  const r = effectiveRoute.value
  switch (r.name) {
    case 'home': return `home-${store.homeEpoch}`
    case 'library': return `library-${store.homeEpoch}-${r.params.parentId}`
    case 'detail': return `detail-${r.params.serverId || store.homeEpoch}-${r.params.itemId}`
    case 'search': return 'search'
    default: return `${r.name}-${store.homeEpoch}`
  }
})

// 唯一主题：L 冷灰浅色（0.6.9 砍深色，Simon 定版「黑色系不要」）。
// 播放页由 CSS .player 作用域保持影院黑，那是放映底色不是主题。
function applyLightTheme() {
  document.documentElement.dataset.theme = 'light'
  if (store.route?.name !== 'player') api.setCaptionColor('light')
}

// ---- 滚动 reveal（0.6.2）：.reveal 栏目进入 .main 视口时加 .in ----
// MutationObserver 兜住异步渲染的栏目；reduced-motion 直接全显。
let revealIO = null
let revealMO = null
function setupReveal() {
  if (prefersReducedMotion()) return
  document.documentElement.classList.add('motion-js')
  const root = document.querySelector('.main')
  if (!root) return // DS P1：booting 期 .main 不存在，root=null 会抛错卡启动
  // 0.6.4 验收实锤：播放页 v-else 销毁 .shell/.main，返回后是新 root，
  // 旧 observer/scan 盯着脱离文档的旧节点，reveal 整段空白。
  // setupReveal 改可重入：断旧观察者、绑新 root，路由离开播放页重跑。
  revealIO?.disconnect(); revealMO?.disconnect()
  revealIO = new IntersectionObserver((entries) => {
    for (const e of entries) {
      if (e.isIntersecting) { e.target.classList.add('in'); revealIO.unobserve(e.target) }
    }
  }, { root, rootMargin: '0px 0px -6% 0px', threshold: 0.04 })
  const scan = useDebounceFn(() => {
      root.querySelectorAll('.reveal:not(.in)').forEach((el) => {
        // 已在视口内直接显形，不等 IO 回调（切服/返回时防整段空白）
        const r = el.getBoundingClientRect()
        const rr = root.getBoundingClientRect()
        if (r.top < rr.bottom && r.bottom > rr.top) el.classList.add('in')
        else revealIO.observe(el)
      })
  }, 16)
  scan()
  // 兜底（0.6.4 返回首页空白）：IO/MO 漏扫时 900ms 后视口内 reveal
  // 强制显形，绝不整段空白等滚动。
  const failsafe = () => {
    root.querySelectorAll('.reveal:not(.in)').forEach((el) => {
      const r = el.getBoundingClientRect()
      const rr = root.getBoundingClientRect()
      if (r.top < rr.bottom + 400 && r.bottom > rr.top - 400) el.classList.add('in')
    })
  }
  setTimeout(failsafe, 900)
  // 异步栏目（章节/演职员详情数据后到）也要兜底：每次 scan 后再排一次
  const scanWithFailsafe = () => { scan(); setTimeout(failsafe, 900) }
  revealMO = new MutationObserver(scanWithFailsafe)
  revealMO.observe(root, { childList: true, subtree: true })
}

// 路由变化重绑 reveal（播放返回首页 .main 已重挂，必须换新 root）
watch(() => store.route?.name, (name) => {
  if (name === 'player') return
  nextTick(() => { setupReveal(); setTimeout(setupReveal, 400) })
})

// 等窗口真正可见再提示更新（0.6.20）：最小化/隐藏期间不弹任何东西，
// 恢复可见后才显示应用内提示卡。document.hidden 在最小化时为 true；
// window-state 事件兜底（部分平台 hidden 切换滞后）。
async function waitForWindowVisible() {
  const isHiddenNow = async () => {
    if (document.hidden) return true
    try {
      const st = await api.getWindowState()
      if (st && (st.minimized || st.visible === false)) return true
    } catch { /* 状态拿不到时只看 document.hidden */ }
    return false
  }
  if (!(await isHiddenNow())) return
  return new Promise((resolve) => {
    let done = false
    let offState = null
    const finish = async () => {
      if (done || (await isHiddenNow())) return
      done = true
      document.removeEventListener('visibilitychange', finish)
      window.removeEventListener('focus', finish)
      try { offState?.() } catch { /* 已注销 */ }
      resolve()
    }
    document.addEventListener('visibilitychange', finish)
    window.addEventListener('focus', finish)
    api.on('window-state', ({ payload }) => {
      // 主进程状态为准，不再叠加 document.hidden（其翻转可能滞后致悬挂）
      if (payload && !payload.minimized && payload.visible !== false) {
        if (done) return
        done = true
        document.removeEventListener('visibilitychange', finish)
        window.removeEventListener('focus', finish)
        try { offState?.() } catch { /* 已注销 */ }
        resolve()
      }
    }).then((off) => { offState = off; if (done) { try { off() } catch {} } }).catch(() => {})
    // 兜底超时：10 分钟仍未恢复也放行，提示卡非阻塞不会遮白窗口
    setTimeout(() => {
      if (done) return
      done = true
      document.removeEventListener('visibilitychange', finish)
      window.removeEventListener('focus', finish)
      try { offState?.() } catch { /* 已注销 */ }
      resolve()
    }, 10 * 60 * 1000)
  })
}
onMounted(async () => {
  document.title = api.appVersion ? `壹Emby v${api.appVersion}` : '壹Emby'
  applyLightTheme()
  try {
    store.servers = await api.listServers()
    // 存量服务器可能还没回填 ServerName：后台回填后刷新几次，
    // 顶栏/列表从主机名自动变成服务器名，不用重启或切页。
    if (store.servers.some((s) => !s.server_name)) {
      ;[1200, 3000, 6000, 12000, 20000].forEach((delay) => setTimeout(async () => {
        if (!store.servers.some((s) => !s.server_name)) return
        try { store.servers = await api.listServers() } catch { /* 静默 */ }
      }, delay))
    }
  } catch (e) {
    toast(e.message, 'error')
  } finally {
    store.serversLoaded = true
    booting.value = false
    if (store.servers.length === 0) navigate('servers', {}, { replace: true })
    await nextTick()
    setupReveal()
  }
  api.on('update-helper-failed', () => {
    toast('增量更新替换失败，已回滚旧版本。可在设置里重试更新，或手动下载最新版安装', 'error')
  }).catch(() => {})
  // 注意：不要在这里再发一次 getHome——HomeView 自己会加载并填充
  // store.views；双发重请求曾让慢服务器首页雪上加霜（2026-12-22 真机转圈）。
  // 启动静默检查更新（失败不打扰）
  if (!api.isMock) {
    setTimeout(async () => {
      try {
        const u = await updateStore.checkOnly()
        if (u?.version) {
          try { await api.notify('壹Emby 有新版本', `版本 ${u.version} 可用`) } catch { /* 静默 */ }
          // 非阻塞提示卡替代 window.confirm：原生模态弹窗在最小化
          // 期间弹出会把窗口带回前台并阻塞渲染，主窗口白屏只剩弹窗
          // （真机实锤）。等窗口可见后再提示，卡片在右下角不遮界面。
          await waitForWindowVisible()
          updateStore.offerUpdate(u.version)
        }
      } catch { /* 静默 */ }
    }, 4000)
  }
  api.getSettings().then((s) => {
    store.settings = s
    setImageCacheMb(s.image_cache_mb)
    applyLightTheme()
  }).catch(() => {})
  // Mock-only QA deep links (#detail / #player / #settings /
  // #settings-advanced / #detail-movie) for screenshot checks in a
  // plain browser. Never active inside Tauri.
  if (api.isMock && store.servers.length) {
    const qaHash = location.hash
    // QA 深链直达详情/播放时也填顶栏分类（真实流程由首页 getHome 填充）
    if (qaHash && qaHash !== '#welcome') {
      api.getHome().then((h) => {
        store.views = h.views || []
        store.resumeCount = h.resume?.length ?? null
        store.favoritesCount = h.favorites?.length ?? null
      }).catch(() => {})
    }
    if (qaHash === '#detail') navigate('detail', { itemId: 'mock-1' }, { replace: true })
    else if (qaHash === '#detail-zhonggui') navigate('detail', { itemId: 'mock-zhonggui' }, { replace: true })
    else if (qaHash === '#categories') navigate('categories', {}, { replace: true })
    else if (qaHash === '#library') navigate('library', { parentId: 'view-movie', title: '电影' }, { replace: true })
    else if (qaHash === '#search') navigate('search', { query: '繁花' }, { replace: true })
    else if (qaHash === '#favorites') navigate('favorites', {}, { replace: true })
    else if (qaHash === '#continue') navigate('continue', {}, { replace: true })
    else if (qaHash === '#servers') navigate('servers', {}, { replace: true })
    else if (qaHash === '#update-progress') setTimeout(() => updateStore.checkAndInstall().catch(() => {}), 600)
    else if (qaHash === '#update-prompt') setTimeout(() => updateStore.offerUpdate('0.6.20'), 600)
    else if (qaHash === '#update-prompt-wait') setTimeout(async () => { await waitForWindowVisible(); updateStore.offerUpdate('0.6.20') }, 1500)
    else if (qaHash === '#welcome') { store.servers = []; navigate('servers', {}, { replace: true }) }
    else if (qaHash === '#detail-movie') {
      // 真人电影详情（超长音轨名 mock）+ 自动展开音轨下拉
      navigate('detail', { itemId: 'mock-27' }, { replace: true })
      setTimeout(() => document.querySelector('[data-qa="audio-select"]')?.click(), 900)
    } else if (qaHash === '#settings' || qaHash === '#settings-advanced') {
      navigate('settings', {}, { replace: true })
      if (qaHash === '#settings-advanced') {
        setTimeout(() => document.querySelector('[data-qa="duck-advanced"]')?.click(), 500)
      }
    }
    else if (qaHash === '#player') {
      try {
        const eps = await api.getEpisodes('mock-1', 'mock-1-season-1')
        const idx = Math.min(17, eps.length - 1)
        navigate('player', {
          item: eps[idx], playlist: eps, playlistIndex: idx,
          startTicks: eps[idx]?.resume_ticks || 0, anime4k: 'hq',
        }, { replace: true })
      } catch { /* QA only */ }
    }
  }
})

// ---- 共享元素飞入（FLIP 克隆层）----
// PosterCard 点击时 captureShared 记录海报几何；进入详情后克隆图从
// 原位置飞到详情海报落位（DetailView 加载中也会渲染落位占位）。
// 不用 View Transitions：详情数据异步到达、海报落位时序不稳，
// FLIP 在 WebView2/浏览器行为一致且可控。
const flyEl = ref(null)
const flyImgEl = ref(null)
let flyTimer = null
let flyGeneration = 0
// 封面预加载（0.6.19）：图没加载完不飞入，骨架占位同尺寸顶着，
// 避免飞入层拿着未加载的图溢出/错位。超时或失败直接放弃飞入。
function preloadImage(src, timeoutMs = 900) {
  return new Promise((resolve) => {
    const img = new Image()
    let done = false
    const finish = (ok) => { if (!done) { done = true; resolve(ok) } }
    const timer = setTimeout(() => finish(false), timeoutMs)
    img.onload = async () => {
      clearTimeout(timer)
      try { await img.decode?.() } catch { /* decode 失败仍可显示 */ }
      finish(img.naturalWidth > 0)
    }
    img.onerror = () => { clearTimeout(timer); finish(false) }
    img.src = src
    if (img.complete && img.naturalWidth > 0) { clearTimeout(timer); finish(true) }
  })
}
watch(() => effectiveRoute.value.name, async (name) => {
  if (name !== 'detail' || !store.shared || prefersReducedMotion()) return
  const shared = store.shared
  if (Date.now() - shared.t > 1500) { store.shared = null; return }
  const gen = ++flyGeneration
  // 先预加载封面，加载完成才飞入；未完成期间详情骨架占位同尺寸显示
  const preloaded = await preloadImage(shared.src)
  if (gen !== flyGeneration) return
  if (!preloaded) { store.shared = null; return }
  await nextTick()
  // 等详情落位元素出现（最多 ~700ms）
  let target = null
  for (let i = 0; i < 14 && !target; i++) {
    target = document.querySelector('[data-shared-target]')
    if (!target) await new Promise((r) => setTimeout(r, 50))
    if (gen !== flyGeneration) return
  }
  const el = flyEl.value
  const img = flyImgEl.value
  if (!el || !img) { store.shared = null; return }
  const { rect, src } = shared
  img.src = src
  el.style.display = 'block'
  el.style.left = rect.x + 'px'
  el.style.top = rect.y + 'px'
  el.style.width = rect.width + 'px'
  el.style.height = rect.height + 'px'
  el.style.opacity = '1'
  const finish = () => {
    clearTimeout(flyTimer)
    el.style.display = 'none'
    img.classList.remove('img-loaded')
    // 落位元素可能已被完成态海报替换，两个都恢复可见
    document.querySelectorAll('[data-shared-target]').forEach((n) => { n.style.visibility = '' })
    store.shared = null
  }
  if (!target) {
    el.animate([{ opacity: 1 }, { opacity: 0 }], { duration: 260, easing: 'ease' }).onfinish = finish
    return
  }
  const t = target.getBoundingClientRect()
  // 飞行期间隐藏落位海报，避免双影；落位/兜底时恢复
  target.style.visibility = 'hidden'
  const dx = t.x - rect.x
  const dy = t.y - rect.y
  const sx = t.width / rect.width
  const sy = t.height / rect.height
  // 图片已预加载完成，淡入后再飞；容器 overflow 裁剪，图不溢出
  requestAnimationFrame(() => img.classList.add('img-loaded'))
  // beta.7：直线短飞（340ms），去掉上抬弧线与落位过冲，遮挡文字时间减半
  const anim = el.animate([
    { transform: 'translate(0,0) scale(1,1)', borderRadius: '12px', opacity: 1, offset: 0 },
    {
      transform: `translate(${dx * 0.55}px, ${dy * 0.55}px) scale(${1 + (sx - 1) * 0.55}, ${1 + (sy - 1) * 0.55})`,
      borderRadius: '14px', opacity: 1, offset: 0.55,
    },
    {
      transform: `translate(${dx}px, ${dy}px) scale(${sx}, ${sy})`,
      borderRadius: '16px', opacity: 1, offset: 0.88,
    },
    {
      transform: `translate(${dx}px, ${dy}px) scale(${sx}, ${sy})`,
      borderRadius: '16px', opacity: 1, offset: 1,
    },
  ], { duration: 340, easing: 'cubic-bezier(.22,.9,.26,1)' })
  clearTimeout(flyTimer)
  anim.onfinish = () => {
    document.querySelectorAll('[data-shared-target]').forEach((n) => { n.style.visibility = '' })
    el.animate([{ opacity: 1 }, { opacity: 0 }], { duration: 140 }).onfinish = finish
  }
  flyTimer = setTimeout(finish, 560) // 兜底清理（beta.7 飞入 340ms）
})
// beta.7 图片诊断：路由稳定 3 秒后数一遍页面图片真加载情况进主日志，
// 下次空白不用猜是请求没发、代理没回还是渲染藏图。
watch(() => effectiveRoute.value.name, (name) => {
  setTimeout(() => {
    const imgs = [...document.images]
    const ok = imgs.filter((i) => i.complete && i.naturalWidth > 0).length
    const broken = imgs.filter((i) => i.complete && i.naturalWidth === 0 && i.src).length
    const sample = imgs.filter((i) => i.complete && i.naturalWidth === 0 && i.src).slice(0, 3).map((i) => { try { const u = new URL(i.src); return `${u.protocol}//${u.host}` } catch { return 'bad-url' } }).join(',')
    console.log(`[imgdiag] route=${name} total=${imgs.length} ok=${ok} broken=${broken} pending=${imgs.length - ok - broken} brokenSrc=${sample || '-'}`)
  }, 3000)
})
</script>

<template>
  <div v-if="booting" class="boot" data-tauri-drag-region>
    <WindowControls class="boot-controls" />
    <div>
      <img class="logo-mark boot-mark" src="./assets/logo.png" alt="壹Emby" />
      <div class="spinner" style="margin:0 auto" />
    </div>
  </div>

  <PlayerView
    v-else-if="effectiveRoute.name === 'player'"
    :key="effectiveRoute.params.item.id"
    :item="effectiveRoute.params.item"
    :media-source-id="effectiveRoute.params.mediaSourceId ?? null"
    :start-ticks="effectiveRoute.params.startTicks ?? 0"
    :anime4k="effectiveRoute.params.anime4k ?? 'auto'"
    :playlist="effectiveRoute.params.playlist ?? []"
    :playlist-index="effectiveRoute.params.playlistIndex ?? null"
    :audio-track="effectiveRoute.params.audioTrack ?? null"
    :subtitle-track="effectiveRoute.params.subtitleTrack ?? null"
    :secondary-subtitle-track="effectiveRoute.params.secondarySubtitleTrack ?? null"
  />

  <div v-else class="shell">
    <TopBar />
    <main class="main">
      <div :key="viewKey" class="page-anim" :class="`dir-${store.direction}`">
        <HomeView
          v-if="effectiveRoute.name === 'home'"
          :scroll-to="effectiveRoute.params.scrollTo || ''"
          :anchor-nonce="effectiveRoute.params.nonce || 0"
          :edit-nonce="effectiveRoute.params.editNonce || 0"
        />
        <CategoriesView v-else-if="effectiveRoute.name === 'categories'" />
        <LibraryView
          v-else-if="effectiveRoute.name === 'library'"
          :parent-id="effectiveRoute.params.parentId"
          :title="effectiveRoute.params.title || '媒体库'"
          :collection-type="effectiveRoute.params.collectionType || ''"
        />
        <SearchView
          v-else-if="effectiveRoute.name === 'search'"
          :initial-query="effectiveRoute.params.query || ''"
        />
        <FavoritesView v-else-if="effectiveRoute.name === 'favorites'" />
        <ContinueView v-else-if="effectiveRoute.name === 'continue'" />
        <DetailView
          v-else-if="effectiveRoute.name === 'detail'"
          :item-id="effectiveRoute.params.itemId"
          :server-id="effectiveRoute.params.serverId || ''"
        />
        <ServersView v-else-if="effectiveRoute.name === 'servers'" />
        <SettingsView v-else-if="effectiveRoute.name === 'settings'" />
        <HomeView v-else />
      </div>
    </main>
  </div>

  <div ref="flyEl" class="shared-fly" aria-hidden="true">
    <img decoding="async" ref="flyImgEl" class="img-fade" alt="" />
  </div>

  <Sonner />
  <UpdateProgress />
  <ConfirmDialog />
  <CommandPalette />
</template>
