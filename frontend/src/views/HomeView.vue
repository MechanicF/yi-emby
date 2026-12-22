<script setup>
import { ref, computed, watch, nextTick, onMounted, onBeforeUnmount } from 'vue'
import { api } from '../api/client.js'
import { store, navigate, toast, activeServer, serverDisplayName } from '../store.js'
import { prefersReducedMotion } from '../utils/color.js'
import {
  fmtRuntime, fmtClock, ticksToSec, itemBadges, anime4kLabelOf, fmtUpcoming,
  episodeShort, cleanOverview, placeholderHue, remainingLabel, displayTitle,
} from '../utils/format.js'
import RowSection from '../components/RowSection.vue'
import SkeletonRow from '../components/SkeletonRow.vue'
import EmptyState from '../components/EmptyState.vue'
import Badges from '../components/Badges.vue'

const props = defineProps({
  scrollTo: { type: String, default: '' },
  anchorNonce: { type: Number, default: 0 },
  editNonce: { type: Number, default: 0 },
})

const SECTION_DEFS = [
  { id: 'resume', label: '继续观看', desc: '接着上次的位置看' },
  { id: 'favorites', label: '我的收藏', desc: '收藏的电影与剧集' },
  { id: 'bento', label: '我的栏目', desc: '追剧日历 · DuckLog · 精选' },
  { id: 'latest', label: '最新入库', desc: '服务器最近添加的内容' },
  { id: 'libraries', label: '媒体库', desc: '当前服务器的全部媒体库' },
]
const DEFAULT_LAYOUT = SECTION_DEFS.map((s) => ({ id: s.id, visible: true }))

const loading = ref(true)
const error = ref('')
const home = ref({ views: [], resume: [], latest: [], favorites: [], upcoming: [], warnings: [] })
const rootEl = ref(null)

// ---- hero 轮播 ----
const tmdbItems = ref([])
const heroItems = computed(() => {
  if (tmdbItems.value.length) return tmdbItems.value.slice(0, 8)
  const seen = new Set()
  // H hero 轮播继续观看；无/不足继续观看时用收藏、最新入库兜底。
  // 缺 backdrop 也上，用衬线水印字兜底，不因缺图把 hero 让给有图的片。
  const pool = [
    ...(home.value.resume || []),
    ...(home.value.favorites || []),
    ...(home.value.latest || []),
  ]
  return pool.filter((i) => {
    if (seen.has(i.id)) return false
    seen.add(i.id)
    return true
  }).slice(0, 5)
})
const heroIdx = ref(0)
const hero = computed(() => heroItems.value[heroIdx.value] || heroItems.value[0] || null)
const heroPaused = ref(false)
const heroVisible = ref(true)
let heroTimer = null
let heroObserver = null
const heroEl = ref(null)

// Sliver 预览：当前之后最多 3 张（coverflow 手感轻量版）
const sliverItems = computed(() => {
  const items = heroItems.value
  if (items.length < 2) return []
  const out = []
  for (let k = 1; k < items.length && out.length < 3; k++) {
    const idx = (heroIdx.value + k) % items.length
    out.push({ item: items[idx], idx })
  }
  return out
})
// hero 拖拽切换（阈值 60px；按钮上的按下不触发）
let heroDragX = null
function onHeroPointerDown(e) {
  if (e.target.closest('button')) { heroDragX = null; return }
  heroDragX = e.clientX
}
function onHeroPointerUp(e) {
  if (heroDragX == null) return
  const dx = e.clientX - heroDragX
  heroDragX = null
  if (Math.abs(dx) > 60) heroGo(heroIdx.value + (dx < 0 ? 1 : -1))
}
function onHeroClick(e) {
  if (e.target.closest('button')) return
  if (hero.value?.is_tmdb) navigate('search', { query: hero.value.name })
}
function heroGo(i) {
  if (!heroItems.value.length) return
  heroIdx.value = (i + heroItems.value.length) % heroItems.value.length
}
// 0.3.0：首页不动态取色（G 只进详情氛围），hero 保持近黑+黄铜。
function startHeroTimer() {
  stopHeroTimer()
  if (prefersReducedMotion()) return
  heroTimer = setInterval(() => {
    if (!heroPaused.value && heroVisible.value && !document.hidden && heroItems.value.length > 1) {
      heroGo(heroIdx.value + 1)
    }
  }, 6000)
}
function stopHeroTimer() { if (heroTimer) { clearInterval(heroTimer); heroTimer = null } }

const settings = computed(() => store.settings)
const anime4kBadge = computed(() => {
  const v = settings.value?.anime4k_default
  return v && v !== 'off' ? anime4kLabelOf(v) : ''
})
const heroBadges = computed(() =>
  hero.value ? itemBadges(hero.value, { anime4k: hero.value.is_anime ? anime4kBadge.value : '' }).filter((b) => b.kind !== 'gold') : [])
const heroPlayable = computed(() => hero.value && !hero.value.is_tmdb && ['Movie', 'Episode'].includes(hero.value.type))
const heroPlayLabel = computed(() => {
  const h = hero.value
  if (!h) return ''
  if (h.progress_pct != null) {
    if (h.type === 'Episode') return `继续播放 ${episodeShort(h)}`
    const sec = ticksToSec(h.resume_ticks)
    return sec > 30 ? `继续播放 · ${fmtClock(sec)}` : '继续播放'
  }
  if (h.is_tmdb) return '在我的服务器中查找'
  return h.type === 'Episode' ? `播放 ${episodeShort(h)}` : '立即播放'
})

async function ensureServer(item) {
  if (item?.server_id && activeServer()?.id !== item.server_id) {
    await api.setActiveServer(item.server_id)
    store.servers = store.servers.map((x) => ({ ...x, active: x.id === item.server_id }))
  }
}
async function openItem(item) {
  if (item?.is_tmdb) { navigate('search', { query: item.name }); return }
  try { await ensureServer(item) } catch (e) { toast(e?.message || '切换服务器失败', 'error'); return }
  if (item.type === 'CollectionFolder') {
    navigate('library', { parentId: item.id, title: item.name })
  } else {
    navigate('detail', { itemId: item.id })
  }
}
async function playHero() {
  const h = hero.value
  if (!h) return
  if (h.is_tmdb) { navigate('search', { query: h.name }); return }
  try { await ensureServer(h) } catch (e) { toast(e?.message || '切换服务器失败', 'error'); return }
  if (!heroPlayable.value) { openItem(h); return }
  navigate('player', {
    item: h, mediaSourceId: null, startTicks: h.resume_ticks || 0,
    anime4k: 'auto', playlist: [],
  })
}

// ---- 栏目编排（home_layout）----
function parseLayout(raw) {
  let list = null
  try { list = typeof raw === 'string' ? JSON.parse(raw) : raw } catch { list = null }
  if (!Array.isArray(list)) return cloneLayout(DEFAULT_LAYOUT)
  const known = new Set(SECTION_DEFS.map((s) => s.id))
  const out = []
  for (const e of list) {
    if (e && known.has(e.id) && !out.some((o) => o.id === e.id)) {
      out.push({ id: e.id, visible: e.visible !== false })
    }
  }
  // 保存的布局里没有的新栏目补到末尾（默认显示）
  for (const d of DEFAULT_LAYOUT) if (!out.some((o) => o.id === d.id)) out.push({ ...d })
  return out
}
const cloneLayout = (l) => l.map((e) => ({ ...e }))
const layout = ref(cloneLayout(DEFAULT_LAYOUT))
const editing = ref(false)
const editLayout = ref([])
const savingLayout = ref(false)
const dragId = ref(null)
const sectionLabel = (id) => SECTION_DEFS.find((s) => s.id === id)?.label || id
const sectionDesc = (id) => SECTION_DEFS.find((s) => s.id === id)?.desc || ''

watch(() => settings.value?.home_layout, (raw) => {
  if (!editing.value) layout.value = parseLayout(raw)
}, { immediate: true })
watch(() => props.editNonce, (n) => { if (n) startEdit() })

function startEdit() {
  editLayout.value = cloneLayout(layout.value)
  editing.value = true
  nextTick(() => rootEl.value?.scrollIntoView({ behavior: prefersReducedMotion() ? 'auto' : 'smooth' }))
}
function cancelEdit() { editing.value = false }
function resetEdit() { editLayout.value = cloneLayout(DEFAULT_LAYOUT) }
async function saveEdit() {
  savingLayout.value = true
  try {
    // 保留其他 settings 字段：以最新 settings 为底，只换 home_layout
    const base = store.settings || await api.getSettings()
    const saved = await api.setSettings({ ...base, home_layout: JSON.stringify(editLayout.value) })
    store.settings = saved
    layout.value = cloneLayout(editLayout.value)
    editing.value = false
    toast('首页栏目已保存')
  } catch (e) {
    toast(e.message, 'error')
  } finally {
    savingLayout.value = false
  }
}
function moveSection(id, dir) {
  const list = editLayout.value
  const i = list.findIndex((e) => e.id === id)
  const j = i + dir
  if (i < 0 || j < 0 || j >= list.length) return
  flipReorder(() => { [list[i], list[j]] = [list[j], list[i]] })
}
// HTML5 拖拽排序 + FLIP 重排动画
function onDragStart(e, id) {
  dragId.value = id
  e.dataTransfer.effectAllowed = 'move'
  try { e.dataTransfer.setData('text/plain', id) } catch { /* noop */ }
}
function onDragOver(e, overId) {
  e.preventDefault()
  if (!dragId.value || dragId.value === overId) return
  const list = editLayout.value
  const from = list.findIndex((x) => x.id === dragId.value)
  const to = list.findIndex((x) => x.id === overId)
  if (from < 0 || to < 0) return
  flipReorder(() => {
    const [moved] = list.splice(from, 1)
    list.splice(to, 0, moved)
  })
}
function onDragEnd() { dragId.value = null }
const editListEl = ref(null)
function flipReorder(mutate) {
  const el = editListEl.value
  if (!el || prefersReducedMotion()) { mutate(); return }
  const before = new Map()
  el.querySelectorAll('[data-section]').forEach((n) => before.set(n.dataset.section, n.getBoundingClientRect().top))
  mutate()
  nextTick(() => {
    el.querySelectorAll('[data-section]').forEach((n) => {
      const dy = (before.get(n.dataset.section) ?? n.getBoundingClientRect().top) - n.getBoundingClientRect().top
      if (dy) n.animate(
        [{ transform: `translateY(${dy}px)` }, { transform: 'translateY(0)' }],
        { duration: 260, easing: 'cubic-bezier(.22,.9,.26,1)' },
      )
    })
  })
}

const visibleSections = computed(() =>
  (editing.value ? editLayout.value : layout.value).filter((e) => editing.value || e.visible))

function sectionHasData(id) {
  switch (id) {
    case 'resume': return home.value.resume?.length > 0
    case 'favorites': return home.value.favorites?.length > 0
    case 'latest': return home.value.latest?.length > 0
    case 'libraries': return home.value.views?.length > 0
    case 'bento': return bentoCards.value.length > 0
    default: return false
  }
}

// ---- Bento：只放真实数据，无数据不假装 ----
const bentoCards = computed(() => {
  const cards = []
  if (home.value.upcoming?.length) cards.push({ kind: 'upcoming' })
  cards.push({ kind: 'ducklog' }) // DuckLog 状态永远是真实状态
  const latestPick = home.value.latest?.find((i) => i.id !== hero.value?.id) || home.value.latest?.[0]
  if (latestPick) cards.push({ kind: 'latest', item: latestPick })
  const favPick = home.value.favorites?.[0]
  if (favPick) cards.push({ kind: 'favorite', item: favPick })
  return cards
})

// warnings 去重后计数：单项失败不值得吓用户（栏目无数据本就自动隐藏），
// 后台静默重试一次；黄条只在多项（>=2）失败时出现。
const uniqueWarnings = computed(() => [...new Set(home.value.warnings || [])])
const warningCountOf = (data) => new Set(data?.warnings || []).size

// ---- 首页缓存（stale-while-revalidate）----
// getHome 是一次性 DTO，前端拆不了区块请求；慢服务器（okemby Upcoming
// 必超时）不能让整页等它。策略：有缓存先渲染缓存，后台刷新后替换；
// 无缓存才骨架屏，超过 3.5s 给「响应较慢」提示而非干等。缓存按服务器
// id 隔离、仅内存（DTO 图片 URL 带 api_key=token，禁止落 localStorage）；
// 冷启动首屏靠骨架屏 + 后端单请求超时兜底。
const slowHint = ref(false)
let slowTimer = null
let loadInFlight = false

function readHomeCache() {
  const serverId = activeServer()?.id
  if (!serverId) return null
  return store.homeCache?.serverId === serverId ? store.homeCache.data : null
}
function writeHomeCache(data) {
  const serverId = activeServer()?.id
  if (!serverId || !data) return
  store.homeCache = { serverId, data, at: Date.now() }
}

function applyHome(data, { keepHero = false, anchor = true } = {}) {
  home.value = {
    views: [], resume: [], latest: [], favorites: [], upcoming: [], warnings: [],
    ...data,
  }
  store.views = home.value.views || []
  store.resumeCount = home.value.resume?.length ?? null
  store.favoritesCount = home.value.favorites?.length ?? null
  if (!keepHero) heroIdx.value = 0
  else if (heroIdx.value >= heroItems.value.length) heroIdx.value = 0
  nextTick(() => {
    observeHero()
    if (anchor) maybeScrollAnchor()
  })
}

// 单项失败后台静默重试：先渲染已到区块，不让重试拖长骨架屏
//（Upcoming 6s 超时场景重试同步等会变 12s）。重试结果 warnings
// 更少才替换（缺的栏目补上），否则保持现状、无黄条。
async function retrySingleWarning(epoch, first) {
  try {
    const again = await api.getHome()
    if (epoch !== store.homeEpoch) return
    if (warningCountOf(again) < warningCountOf(first)) {
      applyHome(again, { keepHero: true, anchor: false })
      writeHomeCache(again)
    }
  } catch { /* 静默 */ }
}

// 聚合继续观看（全服并行、最近播放排序）+ TMDB 热门 hero（无 Key 兜底服务器热门）
async function loadAggregates(epoch) {
  api.getResumeAll().then((items) => {
    if (epoch !== store.homeEpoch || !items?.length) return
    home.value = { ...home.value, resume: items }
    store.resumeCount = items.length
  }).catch(() => {})
  api.tmdbTrending().then((items) => {
    if (epoch !== store.homeEpoch || !items?.length) return
    tmdbItems.value = items.map((t) => ({
      id: `tmdb-${t.tmdb_id}`, name: t.name, type: t.media_type === 'tv' ? 'Series' : 'Movie',
      year: t.year, overview: t.overview, poster_url: t.poster_url, backdrop_url: t.backdrop_url,
      rating: t.rating, runtime_min: null, progress_pct: null, resume_ticks: 0,
      series_name: null, genres: [], is_anime: false, is_tmdb: true,
    }))
    heroIdx.value = 0
  }).catch(() => {})
}

async function load() {
  if (loadInFlight) return
  const epoch = store.homeEpoch
  error.value = ''
  const cached = readHomeCache()
  // 0.5.5 请求合并：60s 内回首页直接用缓存，不重复打五请求
  if (cached && store.homeCache?.at && Date.now() - store.homeCache.at < 60_000) {
    applyHome(cached)
    loading.value = false
    return
  }
  if (cached) {
    // 已缓存内容先显示，后台刷新（不闪骨架屏）
    applyHome(cached)
    loading.value = false
  } else {
    loading.value = true
    slowHint.value = false
    clearTimeout(slowTimer)
    slowTimer = setTimeout(() => { slowHint.value = true }, 3500)
  }
  loadInFlight = true
  try {
    const data = await api.getHome()
    // 切服后旧请求晚返回不得污染新服务器 views/counts（DS P1-1）
    if (epoch !== store.homeEpoch) return
    applyHome(data, { keepHero: !!cached, anchor: !cached })
    writeHomeCache(data)
    loadAggregates(epoch)
    if (warningCountOf(data) === 1) retrySingleWarning(epoch, data)
  } catch (e) {
    if (epoch !== store.homeEpoch) return
    if (cached) {
      // 有缓存兜底：不弹错误框，轻提示刷新失败
      toast('刷新失败，显示的是上次内容', 'error')
    } else {
      error.value = e.message
      toast(e.message, 'error')
    }
  } finally {
    loadInFlight = false
    clearTimeout(slowTimer)
    slowHint.value = false
    if (epoch === store.homeEpoch) loading.value = false
  }
}

function observeHero() {
  heroObserver?.disconnect()
  if (!heroEl.value || !('IntersectionObserver' in window)) return
  heroObserver = new IntersectionObserver((entries) => {
    heroVisible.value = entries[0].isIntersecting
  }, { threshold: 0.15 })
  heroObserver.observe(heroEl.value)
}

const flashSection = ref('')
function maybeScrollAnchor() {
  if (props.scrollTo !== 'resume') return
  nextTick(() => {
    const el = document.getElementById('home-resume')
    if (el) {
      el.scrollIntoView({ behavior: prefersReducedMotion() ? 'auto' : 'smooth', block: 'start' })
      flashSection.value = 'resume'
      setTimeout(() => { flashSection.value = '' }, 1600)
    } else if (!loading.value && !loadInFlight) {
      toast('暂时没有正在观看的内容')
    }
  })
}
watch(() => props.anchorNonce, (n) => { if (n) maybeScrollAnchor() })

onMounted(() => {
  load()
  startHeroTimer()
  if (props.editNonce) startEdit()
})
onBeforeUnmount(() => {
  stopHeroTimer()
  clearTimeout(slowTimer)
  heroObserver?.disconnect()
})

const serverName = computed(() => serverDisplayName(activeServer()))
// 0.5.8 首页改版：hero 底部继续播放聚合条带（全服 resume 前 4）
const continueStrip = computed(() => (home.value.resume || []).slice(0, 4))
const favBusy = ref(false)
async function toggleHeroFavorite() {
  const h = hero.value
  if (!h || h.is_tmdb || favBusy.value) return
  favBusy.value = true
  const next = !h.is_favorite
  try {
    await ensureServer(h)
    await api.setFavorite(h.id, next)
    h.is_favorite = next
    toast(next ? '已收藏' : '已取消收藏')
  } catch (e) { toast(e?.message || '收藏失败', 'error') } finally { favBusy.value = false }
}
const isEmpty = computed(() =>
  !loading.value && !error.value &&
  !home.value.latest?.length && !home.value.resume?.length && !home.value.favorites?.length)
</script>

<template>
  <div ref="rootEl" class="page home-page">
    <template v-if="loading">
      <div class="hero hero-full skel" aria-hidden="true" />
      <p v-if="slowHint" class="home-slow-hint">服务器响应较慢，正在加载…</p>
      <SkeletonRow title="继续观看" wide :count="4" />
      <SkeletonRow title="最新入库" :count="7" />
    </template>

    <template v-else>
      <div v-if="error" class="error-box">
        <span style="flex:1">{{ error }}</span>
        <button class="btn small" @click="load">重试</button>
      </div>
      <div v-else-if="uniqueWarnings.length >= 2" class="error-box warn">
        <span style="flex:1">部分内容加载失败：{{ uniqueWarnings.join('；') }}</span>
        <button class="btn small" @click="load">重试</button>
      </div>

      <!-- 编辑模式：栏目编排 -->
      <section v-if="editing" class="edit-panel glass">
        <div class="edit-head">
          <div>
            <h2>编辑首页栏目</h2>
            <p>拖动排序，或用 ↑ ↓ 移动；开关控制显隐。保存后立即生效。</p>
          </div>
          <span class="home-topbar-spacer" />
          <button class="btn small" @click="resetEdit">恢复默认</button>
          <button class="btn small" @click="cancelEdit">取消</button>
          <button class="btn small primary" :disabled="savingLayout" @click="saveEdit">
            {{ savingLayout ? '保存中…' : '保存' }}
          </button>
        </div>
        <div ref="editListEl" class="edit-list">
          <div
            v-for="entry in editLayout" :key="entry.id" class="edit-row"
            :class="{ dragging: dragId === entry.id, hidden: !entry.visible }"
            :data-section="entry.id" draggable="true"
            @dragstart="onDragStart($event, entry.id)"
            @dragover="onDragOver($event, entry.id)"
            @dragend="onDragEnd"
          >
            <span class="drag-handle" title="拖动排序">⠿</span>
            <span class="edit-info">
              <b>{{ sectionLabel(entry.id) }}</b>
              <small>{{ sectionDesc(entry.id) }}{{ sectionHasData(entry.id) ? '' : ' · 当前无内容' }}</small>
            </span>
            <button class="mini-btn" title="上移" @click="moveSection(entry.id, -1)">↑</button>
            <button class="mini-btn" title="下移" @click="moveSection(entry.id, 1)">↓</button>
            <button
              class="switch" :class="{ on: entry.visible }" role="switch"
              :aria-checked="entry.visible" :title="entry.visible ? '隐藏栏目' : '显示栏目'"
              @click="entry.visible = !entry.visible"
            ><i /></button>
          </div>
        </div>
      </section>

      <!-- Hero 轮播 -->
      <section
        v-if="hero" ref="heroEl" class="hero hero-full"
        @mouseenter="heroPaused = true" @mouseleave="heroPaused = false"
        @focusin="heroPaused = true" @focusout="heroPaused = false"
        @pointerdown="onHeroPointerDown" @pointerup="onHeroPointerUp" @click="onHeroClick"
      >
        <div class="hero-imgs">
          <img decoding="async"
            v-for="(h, i) in heroItems" :key="h.id" class="bg"
            :class="{ on: i === heroIdx }" :src="h.backdrop_url" alt=""
            :loading="i === 0 ? 'eager' : 'lazy'"
          />
        </div>
        <div class="shade" />
        <nav class="home-rail" aria-label="快捷导航">
          <button class="rail-logo" title="壹Emby 首页" aria-label="首页" @click="navigate('home')">壹</button>
          <button class="rail-btn on" title="首页" aria-label="首页" aria-current="page" @click="navigate('home')">⌂</button>
          <button class="rail-btn" title="媒体库" aria-label="媒体库" @click="navigate('categories')">▦</button>
          <button class="rail-btn" title="搜索" aria-label="搜索" @click="navigate('search')">⌕</button>
          <button class="rail-btn" title="收藏" aria-label="收藏" @click="navigate('favorites')">♥</button>
          <button class="rail-btn" title="继续观看" aria-label="继续观看" @click="navigate('continue')">◷</button>
          <span class="rail-sp" />
          <button class="rail-btn" title="设置" aria-label="设置" @click="navigate('settings')">⚙</button>
        </nav>
        <div
          v-if="!hero.backdrop_url" class="hero-watermark" aria-hidden="true"
          :style="{ '--ph-hue': placeholderHue(hero.name) }"
        >{{ hero.type === 'Episode' && hero.series_name ? hero.series_name : hero.name }}</div>
        <button
          v-if="!editing" class="hero-edit" title="编辑首页栏目" @click="startEdit"
        >编辑首页</button>
        <div :key="hero.id" class="inner hero-content">
          <div class="kicker">
            <template v-if="hero.progress_pct != null">继续观看 · 已看 {{ Math.round(hero.progress_pct) }}%</template>
            <template v-else-if="hero.is_tmdb">TMDB 热门 · 今日</template>
            <template v-else>今日精选{{ serverName ? ` · ${serverName}` : '' }}</template>
          </div>
          <h1 :title="hero.type === 'Episode' && hero.series_name ? hero.series_name : hero.name">{{ hero.type === 'Episode' && hero.series_name ? hero.series_name : hero.name }}</h1>
          <div class="meta">
            <span v-if="hero.rating" class="hero-rating">★ {{ Number(hero.rating).toFixed(1) }}</span>
            <Badges :badges="heroBadges" />
            <span v-if="hero.year">{{ hero.year }}</span>
            <span v-if="hero.genres?.length">{{ hero.genres.join(' / ') }}</span>
            <span v-if="hero.child_count != null && hero.type === 'Series'">全 {{ hero.child_count }} 集</span>
            <span v-else-if="hero.runtime_min">{{ fmtRuntime(hero.runtime_min) }}</span>
          </div>
          <p v-if="cleanOverview(hero.overview)" class="ov">{{ cleanOverview(hero.overview) }}</p>
          <div class="actions">
            <button class="btn primary big glow" @click="playHero">▶ {{ hero.is_tmdb ? heroPlayLabel : heroPlayable ? heroPlayLabel : '查看详情' }}</button>
            <button v-if="heroPlayable" class="btn big glass-btn" @click="openItem(hero)">详情</button>
            <button v-if="!hero.is_tmdb" class="btn big hero-ghost" :disabled="favBusy" :aria-pressed="!!hero.is_favorite" @click="toggleHeroFavorite">{{ hero.is_favorite ? '♥ 已收藏' : '＋ 收藏' }}</button>
          </div>
        </div>
        <div v-if="sliverItems.length" class="hero-slivers">
          <button
            v-for="{ item, idx } in sliverItems" :key="item.id" class="hero-sliver"
            :title="item.series_name || item.name"
            :aria-label="`切换到 ${item.series_name || item.name}`"
            @click="heroGo(idx)"
          >
            <img decoding="async"
              v-if="item.poster_url || item.backdrop_url"
              :src="item.poster_url || item.backdrop_url" alt="" loading="lazy"
            />
            <span
              v-else class="sliver-ph"
              :style="{ '--ph-hue': placeholderHue(item.name) }"
            >{{ item.series_name || item.name }}</span>
          </button>
        </div>
        <div v-if="continueStrip.length" id="home-resume" class="hero-continue">
          <div class="hc-head"><h2>继续播放</h2><small>全部服务器聚合 · 按最近播放</small></div>
          <div class="hc-cards">
            <button
              v-for="it in continueStrip" :key="`${it.server_id || ''}-${it.id}`" class="hc-card"
              :title="displayTitle(it)" @click="openItem(it)"
            >
              <img decoding="async" v-if="it.backdrop_url || it.poster_url" :src="it.backdrop_url || it.poster_url" alt="" loading="lazy" />
              <span v-else class="hc-ph" :style="{ '--ph-hue': placeholderHue(it.name) }" />
              <span class="hc-shade" />
              <em v-if="it.server_name" class="hc-server">{{ it.server_name }}</em>
              <b>{{ displayTitle(it) }}<template v-if="it.type === 'Episode' && it.episode_number"> 第 {{ it.episode_number }} 集</template></b>
              <span class="hc-left">{{ remainingLabel(it) || (it.progress_pct != null ? `已看 ${Math.round(it.progress_pct)}%` : '') }}</span>
              <i v-if="it.progress_pct != null" class="hc-progress" :style="{ width: Math.min(100, Math.max(0, it.progress_pct)) + '%' }" />
            </button>
          </div>
        </div>
        <div v-if="heroItems.length > 1" class="hero-dots">
          <button
            v-for="(h, i) in heroItems" :key="h.id" :class="{ on: i === heroIdx }"
            :aria-label="`第 ${i + 1} 张`" @click="heroGo(i)"
          />
        </div>
      </section>

      <EmptyState
        v-if="isEmpty" title="媒体库还是空的"
        desc="在 Emby 服务器上添加媒体库并完成扫描后，内容会出现在这里。"
      >
        <button class="btn primary" @click="load">重新加载</button>
      </EmptyState>

      <!-- 栏目（按 home_layout 顺序/显隐） -->
      <template v-for="entry in visibleSections" :key="entry.id">
        <div
          v-if="editing && (!entry.visible || !sectionHasData(entry.id))"
          class="section-placeholder"
        >
          {{ sectionLabel(entry.id) }}{{ !entry.visible ? '（已隐藏）' : '（当前无内容，正式显示时自动省略）' }}
        </div>

        <div
          v-else-if="entry.id === 'resume' && sectionHasData('resume') && !hero"
          id="home-resume" :class="{ flash: flashSection === 'resume' }"
        >
          <RowSection
            title="继续观看" :sub="`${home.resume.length} 部在看`"
            :items="home.resume" wide :anime4k="anime4kBadge" @open="openItem"
          />
        </div>

        <RowSection
          v-else-if="entry.id === 'favorites' && sectionHasData('favorites')"
          title="我的收藏" :sub="`${home.favorites.length} 部`"
          :items="home.favorites" more-label="全部收藏" :anime4k="anime4kBadge"
          @open="openItem" @more="navigate('favorites')"
        />

        <section v-else-if="entry.id === 'bento' && sectionHasData('bento')" class="row-section reveal">
          <div class="row-head">
            <h2>我的栏目</h2>
            <span class="row-sub">收藏 · 追剧日历 · DuckLog · 最新入库</span>
          </div>
          <div class="bento">
            <template v-for="(card, ci) in bentoCards" :key="card.kind">
              <!-- 追剧日历：upcoming 真实数据 -->
              <div v-if="card.kind === 'upcoming'" class="bento-card glass" :style="{ '--i': ci }">
                <div class="bento-title">追剧日历</div>
                <button
                  v-for="up in home.upcoming.slice(0, 4)" :key="up.id" class="upcoming-row"
                  @click="openItem(up)"
                >
                  <span class="up-when">{{ fmtUpcoming(up.premiere_date) }}</span>
                  <span class="up-name" :title="up.series_name || up.name">
                    {{ up.series_name || up.name }}
                    <small v-if="up.episode_number">第 {{ up.episode_number }} 集</small>
                  </span>
                </button>
              </div>
              <!-- DuckLog 状态卡：真实登录状态，不编造统计 -->
              <button
                v-else-if="card.kind === 'ducklog'" class="bento-card glass duck-bento"
                :style="{ '--i': ci }" @click="navigate('settings')"
              >
                <div class="bento-title">DuckLog</div>
                <template v-if="settings?.ducklog_logged_in">
                  <div class="duck-big">{{ settings.ducklog_username || '已登录' }}</div>
                  <p>观看记录同步中<br />播放进度会自动记录</p>
                </template>
                <template v-else>
                  <div class="duck-big">未登录</div>
                  <p>登录后同步观看记录<br />点击去设置登录 ›</p>
                </template>
              </button>
              <!-- 最新入库精选 / 收藏精选 -->
              <div
                v-else class="bento-card image" :style="{ '--i': ci }"
                role="button" tabindex="0" :aria-label="card.item.name" :title="card.item.name"
                @click="openItem(card.item)"
                @keydown.enter.prevent="openItem(card.item)"
                @keydown.space.prevent="openItem(card.item)"
              >
                <img decoding="async"
                  v-if="card.item.backdrop_url || card.item.poster_url"
                  :src="card.item.backdrop_url || card.item.poster_url"
                  :alt="card.item.name" loading="lazy"
                />
                <div
                  v-else class="poster-empty"
                  :style="{ '--ph-hue': placeholderHue(card.item.name), position: 'absolute', inset: 0 }"
                >
                  <div class="ph-title">{{ card.item.name }}</div>
                  <div class="ph-sub">{{ card.item.year }} · 暂无海报</div>
                </div>
                <div class="bento-img-shade" />
                <div class="bento-img-meta">
                  <div class="t" :title="card.item.name">{{ card.kind === 'latest' ? '最新入库' : '收藏' }} · {{ card.item.name }}</div>
                  <div class="s">
                    <template v-if="card.kind === 'favorite'">{{ home.favorites.length }} 部收藏</template>
                    <template v-else>{{ [card.item.year, card.item.genres?.[0]].filter(Boolean).join(' · ') }}</template>
                  </div>
                </div>
                <Badges class="bento-badges" :badges="itemBadges(card.item)" small />
              </div>
            </template>
          </div>
        </section>

        <RowSection
          v-else-if="entry.id === 'latest' && sectionHasData('latest')"
          title="最新入库" :items="home.latest" :anime4k="anime4kBadge" @open="openItem"
        />

        <section v-else-if="entry.id === 'libraries' && sectionHasData('libraries')" class="row-section reveal">
          <div class="row-head">
            <h2>媒体库</h2>
            <span class="row-sub">随当前服务器动态生成</span>
          </div>
          <div class="row-scroll">
            <div
              v-for="(v, i) in home.views" :key="v.id" class="poster-card wide lib-card"
              :style="{ '--i': i }" role="button" tabindex="0"
              :aria-label="v.name" :title="v.name"
              @click="openItem(v)" @keydown.enter.prevent="openItem(v)"
              @keydown.space.prevent="openItem(v)"
            >
              <div class="poster">
                <img decoding="async" v-if="v.backdrop_url || v.poster_url" :src="v.backdrop_url || v.poster_url" :alt="v.name" loading="lazy" />
                <div
                  v-else class="poster-ph poster-empty"
                  :style="{ '--ph-hue': placeholderHue(v.name) }"
                >
                  <div class="ph-title">{{ v.name }}</div>
                  <div class="ph-sub">媒体库</div>
                </div>
                <div class="lib-shade" />
                <div class="lib-name">{{ v.name }}</div>
                <div v-if="v.child_count != null" class="lib-count">{{ v.child_count }} 部</div>
              </div>
            </div>
          </div>
        </section>
      </template>
    </template>
  </div>
</template>
