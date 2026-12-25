<script setup>
import { ref, computed, watch, nextTick, onMounted, onBeforeUnmount } from 'vue'
import { api } from '../api/client.js'
import { useAppStore } from '../stores/app.js'
import { toast } from '../utils/toast.js'
import { serverDisplayName } from '../utils/serverName.js'
const store = useAppStore()
const navigate = store.navigate
const activeServer = () => store.activeServer
import { prefersReducedMotion } from '../utils/color.js'
import {
  fmtRuntime, fmtClock, ticksToSec, itemBadges, anime4kLabelOf, fmtUpcoming,
  episodeShort, cleanOverview, placeholderHue, remainingLabel, displayTitle,
} from '../utils/format.js'
import RowSection from '../components/RowSection.vue'
import SkeletonRow from '../components/SkeletonRow.vue'
import EmptyState from '../components/EmptyState.vue'
import Badges from '../components/Badges.vue'
import FallbackImg from '../components/FallbackImg.vue'
import { dedupeResume, calibrationKey } from '../utils/resumeAggregate.js'
import { resumeCalibrationNote } from '../utils/ducklogResume.js'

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
  { id: 'libraries', label: '媒体库', desc: '所有服务器的媒体库' },
]
const DEFAULT_LAYOUT = SECTION_DEFS.map((s) => ({ id: s.id, visible: true }))

const loading = ref(true)
const imgFailedKeys = ref(new Set())
const heroImgFailed = ref(new Set())
const error = ref('')
const home = ref({ views: [], resume: [], latest: [], favorites: [], upcoming: [], warnings: [] })
const resumeNotes = ref({}) // DuckLog 校准标注 `${server_id}:${id}` -> 文案
const resumeWarnings = ref([]) // 聚合单服失败/超时标注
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
// 0.3.0：首页不动态取色（G 只进详情氛围），hero 保持深蓝灰+蓝 accent。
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
    store.markActiveServer(item.server_id)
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

const homeCacheKey = () => activeServer()?.id || ''
function readHomeCache() {
  const key = homeCacheKey()
  if (!key) return null
  return store.homeCache?.[key]?.data || null
}
function writeHomeCache(data) {
  const key = homeCacheKey()
  if (!key || !data) return
  store.homeCache = { ...store.homeCache, [key]: { data, at: Date.now() } }
}

// 首屏预取（0.6.14）：数据一到就预拉 hero+首行图，不等组件挂载排队
const prefetched = new Set()
function prefetchHomeImages() {
  if (prefetched.size > 500) prefetched.clear() // DS P3：防无界增长
  const urls = []
  // DS P2：eager 总量收敛到并发内（resume6+latest10+hero），
  // 可见数实测宽卡约5/海报约9-10，多出的 high 只会排队抢 hero。
  const heroFirst = heroItems.value[0]
  if (heroFirst) urls.push(heroFirst.backdrop_url || heroFirst.poster_url)
  for (const it of (home.value.resume || []).slice(0, 6)) urls.push(it.cover_url || it.backdrop_url || it.poster_url)
  for (const it of (home.value.latest || []).slice(0, 10)) urls.push(it.poster_url)
  for (const u of urls.filter(Boolean)) {
    if (prefetched.has(u)) continue
    prefetched.add(u)
    const im = new Image()
    im.fetchPriority = 'high'
    im.src = u
  }
}

function applyHome(data, { keepHero = false, anchor = true } = {}) {
  home.value = {
    views: [], resume: [], latest: [], favorites: [], upcoming: [], warnings: [],
    ...data,
  }
  // 分类页只跟当前服：从聚合 views 里按来源过滤（切服后缓存也能即时对齐）
  const actViews = (home.value.views || []).filter((v) => v.server_id === activeServer()?.id)
  store.views = actViews.length ? actViews
    : (home.value.active_views?.length ? home.value.active_views : (home.value.views || []))
  store.resumeCount = home.value.resume?.length ?? null
  store.favoritesCount = home.value.favorites?.length ?? null
  prefetchHomeImages()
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

// 继续观看多服聚合（beta.4）：首页其余栏目仍单服，仅继续观看行
// 聚合所有已登录服务器——去重（同剧/电影保留最近播放）、跨服借封面、
// 来源标注（卡片 server_name）、DuckLog 校准标注。异步替换不阻塞
// 首屏；失败静默保留单服 resume，不整页报错。
async function loadResumeAggregate(epoch) {
  try {
    const res = await api.getResumeAll()
    if (epoch !== store.homeEpoch) return
    const items = Array.isArray(res) ? res : (res?.items || [])
    const warnings = Array.isArray(res) ? [] : (res?.warnings || [])
    if (!items.length) { resumeWarnings.value = warnings; return } // 全服失败保留单服 resume，不清空（DS 二审 P2）
    home.value = { ...home.value, resume: dedupeResume(items) }
    store.resumeCount = home.value.resume.length
    resumeWarnings.value = warnings
    prefetchHomeImages()
    loadResumeCalibration(epoch)
  } catch { /* 静默保留单服继续观看 */ }
}

async function loadResumeCalibration(epoch) {
  const eps = (home.value.resume || [])
    .filter((it) => it.type === 'Episode' && it.series_id)
    .map((it) => ({
      id: it.id, server_id: it.server_id || null, series_id: it.series_id,
      season_number: it.season_number, episode_number: it.episode_number,
    }))
  if (!eps.length || typeof api.calibrateResume !== 'function') return
  try {
    const rows = await api.calibrateResume(eps)
    if (epoch !== store.homeEpoch) return
    const notes = {}
    for (const r of rows || []) {
      const note = resumeCalibrationNote(r)
      if (note) notes[calibrationKey(r.server_id, r.item_id)] = note
    }
    resumeNotes.value = notes
  } catch { resumeNotes.value = {} }
}


async function load(force = false) {
  if (loadInFlight) return
  tmdbItems.value = []
  const epoch = store.homeEpoch
  error.value = ''
  const cached = readHomeCache()
  // 0.5.5 请求合并：60s 内回首页直接用缓存，不重复打五请求
  if (!force && cached && store.homeCache?.[homeCacheKey()]?.at && Date.now() - store.homeCache[homeCacheKey()].at < 60_000) {
    applyHome(cached)
    loading.value = false
    loadResumeAggregate(epoch)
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
    slowTimer = setTimeout(() => { slowHint.value = true }, 1500)
  }
  loadInFlight = true
  try {
    const data = await api.getHome()
    // 切服后旧请求晚返回不得污染新服务器 views/counts（DS P1-1）
    if (epoch !== store.homeEpoch) return
    applyHome(data, { keepHero: !!cached, anchor: !cached })
    if (!data.warnings?.length) writeHomeCache(data) // 部分失败不缓存，下次重试
    loadResumeAggregate(epoch)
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
  const before = !!h.is_favorite
  favBusy.value = true
  const next = !before
  try {
    await ensureServer(h)
    const res = await api.setFavorite(h.id, next)
    h.is_favorite = typeof res?.is_favorite === 'boolean' ? res.is_favorite : next
    const base = h.is_favorite ? '已收藏' : '已取消收藏'
    toast(res?.ducklog_status === 'synced' ? `${base} · DuckLog 已同步` : `${base} · ${res?.ducklog_message || 'DuckLog 未同步'}`)
  } catch (e) { h.is_favorite = before; toast(e?.message || '收藏失败', 'error') } finally { favBusy.value = false }
}
const isEmpty = computed(() =>
  !loading.value && !error.value &&
  !home.value.latest?.length && !home.value.resume?.length && !home.value.favorites?.length)
</script>

<template>
  <div ref="rootEl" class="page home-page">
    <template v-if="loading">
      <p v-if="slowHint" class="home-slow-hint">服务器响应较慢，正在加载…</p>
      <SkeletonRow title="继续观看" wide :count="4" />
      <SkeletonRow title="最新入库" :count="7" />
    </template>

    <template v-else>
      <div v-if="error" class="error-box">
        <span style="flex:1">{{ error }}</span>
        <button class="btn small" @click="load">重试</button>
      </div>
      <!-- 部分栏目失败（收藏超时等）静默降级，不弹条遮挡内容（0.5.10） -->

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


      <EmptyState
        v-if="isEmpty" title="媒体库还是空的"
        desc="在 Emby 服务器上添加媒体库并完成扫描后，内容会出现在这里。"
      >
        <button class="btn primary" @click="load">重新加载</button>
      </EmptyState>

      <!-- Hero（旧版式：页内圆角大图轮播，非全屏；0.6.2 恢复） -->
      <section
        v-if="hero && !editing" ref="heroEl" class="hero"
        @mouseenter="heroPaused = true" @mouseleave="heroPaused = false"
        @pointerdown="onHeroPointerDown" @pointerup="onHeroPointerUp"
        @click="onHeroClick"
      >
        <div class="hero-imgs">
          <img decoding="async"
            v-for="(it, i) in heroItems" :key="`${it.server_id || ''}-${it.id}`" class="bg"
            :class="{ on: i === heroIdx }"
            :src="it.backdrop_url || it.poster_url || ''" :alt="it.name"
            :loading="i === 0 ? 'eager' : 'lazy'" :fetchpriority="i === 0 ? 'high' : 'low'"
            @error="heroImgFailed = new Set(heroImgFailed).add(it.backdrop_url || it.poster_url || it.id); $event.target.style.display = 'none'"
          />
        </div>
        <div class="shade" />
        <div v-if="(!hero.backdrop_url && !hero.poster_url) || heroImgFailed.has(hero.backdrop_url || hero.poster_url || hero.id)" class="hero-watermark" aria-hidden="true">{{ hero.name }}</div>
        <div :key="hero.id" class="inner hero-inner-anim">
          <div class="kicker">{{ hero.is_tmdb ? 'TMDB 热门' : (hero.progress_pct != null ? '继续观看' : '为你推荐') }}</div>
          <h1>{{ displayTitle(hero) }}</h1>
          <div class="meta">
            <span v-if="hero.year">{{ hero.year }}</span>
            <span v-if="hero.rating">★ {{ Number(hero.rating).toFixed(1) }}</span>
            <span v-if="hero.runtime_min">{{ fmtRuntime(hero.runtime_min) }}</span>
            <Badges :badges="heroBadges" small />
          </div>
          <p v-if="hero.overview" class="ov">{{ cleanOverview(hero.overview) }}</p>
          <div class="actions">
            <button class="btn primary big" @click.stop="playHero">▶ {{ heroPlayLabel }}</button>
            <button v-if="!hero.is_tmdb" class="btn glass-btn big" @click.stop="openItem(hero)">详情</button>
            <button
              v-if="!hero.is_tmdb" class="btn glass-btn big" :disabled="favBusy" :aria-busy="favBusy"
              @click.stop="toggleHeroFavorite"
            >{{ favBusy ? '收藏处理中…' : (hero.is_favorite ? '♥ 已收藏' : '♡ 收藏') }}</button>
            <button class="btn glass-btn big" :disabled="loading" @click.stop="load(true)">刷新</button>
          </div>
        </div>
        <div v-if="sliverItems.length" class="hero-slivers">
          <button
            v-for="s in sliverItems" :key="s.item.id" class="hero-sliver"
            :title="s.item.name" :aria-label="`切换到 ${s.item.name}`"
            @click.stop="heroGo(s.idx)"
          >
            <FallbackImg v-if="(s.item.poster_url || s.item.backdrop_url) && !imgFailedKeys.has('sliver-'+s.item.id)"
              :srcs="[s.item.poster_url, s.item.backdrop_url]" :alt="s.item.name"
              @fail="imgFailedKeys = new Set(imgFailedKeys).add('sliver-'+s.item.id)" />
            <span v-else class="sliver-ph" :style="{ '--ph-hue': placeholderHue(s.item.name) }">{{ s.item.name }}</span>
          </button>
        </div>
        <div v-if="heroItems.length > 1" class="hero-dots">
          <button
            v-for="(it, i) in heroItems" :key="it.id" :class="{ on: i === heroIdx }"
            :aria-label="`第 ${i + 1} 张`" @click.stop="heroGo(i)"
          />
        </div>
      </section>

      <!-- 栏目（按 home_layout 顺序/显隐） -->
      <template v-for="entry in visibleSections" :key="entry.id">
        <div
          v-if="editing && (!entry.visible || !sectionHasData(entry.id))"
          class="section-placeholder"
        >
          {{ sectionLabel(entry.id) }}{{ !entry.visible ? '（已隐藏）' : '（当前无内容，正式显示时自动省略）' }}
        </div>

        <div
          v-else-if="entry.id === 'resume' && sectionHasData('resume')"
          id="home-resume" :class="{ flash: flashSection === 'resume' }"
        >
          <RowSection
            title="继续观看"
            :sub="`${home.resume.length} 部在看${resumeWarnings.length ? ' · ' + resumeWarnings.join('；') : ''}`"
            :items="home.resume" wide cover :notes="resumeNotes" :eager-count="6" @open="openItem"
          />
        </div>

        <RowSection
          v-else-if="entry.id === 'favorites' && sectionHasData('favorites')"
          title="我的收藏" :sub="`${home.favorites.length} 部`"
          :items="home.favorites" more-label="全部收藏"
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
                <FallbackImg
                  v-if="(card.item.backdrop_url || card.item.poster_url) && !imgFailedKeys.has('bento-'+card.item.id)"
                  :srcs="[card.item.backdrop_url, card.item.poster_url]"
                  :alt="card.item.name"
                  @fail="imgFailedKeys = new Set(imgFailedKeys).add('bento-'+card.item.id)"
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
          title="最新入库" :items="home.latest" :eager-count="10" @open="openItem"
        />

        <section v-else-if="entry.id === 'libraries' && sectionHasData('libraries')" class="row-section reveal">
          <div class="row-head">
            <h2>媒体库</h2>
            <span class="row-sub">所有已登录服务器 · 点击进入对应服务器</span>
          </div>
          <div class="row-scroll">
            <div
              v-for="(v, i) in home.views" :key="`${v.server_id || ''}-${v.id}`" class="poster-card wide lib-card"
              :style="{ '--i': i }" role="button" tabindex="0"
              :aria-label="v.name" :title="v.name"
              @click="openItem(v)" @keydown.enter.prevent="openItem(v)"
              @keydown.space.prevent="openItem(v)"
            >
              <div class="poster">
                <FallbackImg v-if="(v.backdrop_url || v.poster_url) && !imgFailedKeys.has('lib-'+v.id)" :srcs="[v.backdrop_url, v.poster_url]" :alt="v.name" @fail="imgFailedKeys = new Set(imgFailedKeys).add('lib-'+v.id)" />
                <div
                  v-else class="poster-ph poster-empty"
                  :style="{ '--ph-hue': placeholderHue(v.name) }"
                >
                  <div class="ph-title">{{ v.name }}</div>
                  <div class="ph-sub">媒体库</div>
                </div>
                <div class="lib-shade" />
                <div class="lib-name">{{ v.name }}<small v-if="v.server_name" class="lib-server">{{ v.server_name }}</small></div>
                <div v-if="v.child_count != null" class="lib-count">{{ v.child_count }} 部</div>
              </div>
            </div>
          </div>
        </section>
      </template>
    </template>
  </div>
</template>
