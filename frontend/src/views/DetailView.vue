<script setup>
import { ref, computed, onMounted, onBeforeUnmount, watch, nextTick } from 'vue'
import { api } from '../api/client.js'
import { useAppStore } from '../stores/app.js'
import { toast } from '../utils/toast.js'
import { serverDisplayName } from '../utils/serverName.js'
const store = useAppStore()
const navigate = store.navigate
const goBack = store.goBack
const activeServer = () => store.activeServer
import { applyAccentFromImage } from '../utils/color.js'
import {
  fmtRuntime, fmtClock, ticksToSec, episodeShort, epTitle,
  sourceBadges, fmtPremiere, cleanOverview, placeholderHue, displayFileName,
  resolutionLabel, codecLabel, fmtBitrate, fmtBytes, remainingLabel,
} from '../utils/format.js'
import Badges from '../components/Badges.vue'
import TrackSelect from '../components/TrackSelect.vue'
import FallbackImg from '../components/FallbackImg.vue'
import EmptyState from '../components/EmptyState.vue'
import { calibrateMainTarget, calibrationNote, watchedSet, isDuckWatched } from '../utils/ducklogResume.js'

const props = defineProps({
  itemId: { type: String, required: true },
  // 版本切换/返回时条目所属服务器；与当前服不一致时 load 先切服
  serverId: { type: String, default: '' },
})

const loading = ref(true)
const error = ref('')
const detail = ref(null)
const seasons = ref([])
const seasonId = ref(null)
const episodes = ref([])
const episodesLoading = ref(false)
const episodesError = ref('')
const favBusy = ref(false)
const overviewOpen = ref(false)
const chapterImgFailed = ref(new Set()) // 章节图加载失败 -> 渐变占位，不裂图
const epImgFailed = ref(new Set()) // 分集封面全档失败 -> 占位
const posterFailed = ref(false)
const logoFailed = ref(false)
const castImgFailed = ref(new Set())

// 资源卡：电影/单集用 detail 自身；剧集用 mainTarget 那一集的详情
// （懒加载，不阻塞首屏）。预选轨道从这里带入播放页；Anime4K 只用设置默认，播放中在菜单切换。
const resourceItem = ref(null) // 含 media_sources 的条目
const resourceLoading = ref(false)
const mediaSourceId = ref(null)
const preAudio = ref(null)
const preSubtitle = ref(null)
const preSecondary = ref(-1)
let resourceForId = null

const isSeries = computed(() => detail.value?.type === 'Series')
const isEpisode = computed(() => detail.value?.type === 'Episode')
const resumeSec = computed(() => ticksToSec(detail.value?.resume_ticks))
const hasResume = computed(() => resumeSec.value > 30)
const selectedSource = computed(() =>
  resourceItem.value?.media_sources?.find((s) => s.id === mediaSourceId.value) ||
  resourceItem.value?.media_sources?.[0] || null)
// For a series the main button plays the first episode of the shown season
// (or the in-progress one); movies/episodes play themselves.
// DuckLog 校准（0.6.19）：已看记录为校准源，只校准本地续播定位/显示，
// 不回退已看、不写 Emby 服务端；未登录/无记录时 duckWatched 为空走 Emby。
const duckWatched = ref(null) // [[season, episode], ...] | null
const duckSet = computed(() => watchedSet(duckWatched.value))
const calibration = computed(() =>
  isSeries.value ? calibrateMainTarget(episodes.value, duckWatched.value) : null)
const duckNote = computed(() => calibrationNote(calibration.value))
const mainTarget = computed(() => {
  if (!isSeries.value) return detail.value
  return calibration.value?.target || null
})
const mainLabel = computed(() => {
  if (isSeries.value) {
    const t = mainTarget.value
    if (!t) return '播放'
    if (calibration.value?.ahead && calibration.value.allWatched) {
      return `从头播放 ${episodeShort(t)}`
    }
    return t.progress_pct != null || calibration.value?.ahead
      ? `继续播放 ${episodeShort(t)}`
      : `播放 ${episodeShort(t)}`
  }
  return hasResume.value ? `继续播放 · ${fmtClock(resumeSec.value)}` : '播放'
})
const sharedPoster = computed(() =>
  store.shared?.itemId === props.itemId ? store.shared.src : null)

// ---- 评分卡：只显示真实字段，不编造豆瓣/Bangumi/TMDB 分数 ----
const ratingCards = computed(() => {
  const d = detail.value
  if (!d) return []
  const cards = []
  if (d.rating) cards.push({ label: 'EMBY 评分', value: Number(d.rating), decimals: 1, sub: 'CommunityRating' })
  if (d.critic_rating != null) {
    const v = Number(d.critic_rating)
    cards.push({ label: '影评人评分', value: v, decimals: v > 10 ? 0 : 1, sub: 'CriticRating' })
  }
  if (d.official_rating) cards.push({ label: '分级', text: d.official_rating, sub: 'OfficialRating' })
  if (d.tmdb_id) cards.push({ label: 'TMDB', text: '已匹配', sub: `ID ${d.tmdb_id}` })
  if (d.runtime_min) {
    cards.push({
      label: '时长', text: fmtRuntime(d.runtime_min),
      sub: remainingLabel(d) || (isSeries.value && d.episode_count != null ? `全 ${d.episode_count} 集` : ''),
    })
  }
  const src = selectedSource.value
  if (src) {
    const res = resolutionLabel(src.width, src.height)
    const codec = codecLabel(src.video_codec)
    cards.push({
      label: '资源', text: [res, codec].filter(Boolean).join(' · ') || '已就绪',
      sub: [fmtBitrate(src.bitrate), fmtBytes(src.size_bytes)].filter(Boolean).join(' · '),
    })
  }
  const s = store.settings
  cards.push({
    label: 'DUCKLOG',
    text: s?.ducklog_logged_in ? '同步中' : '未登录',
    sub: s?.ducklog_logged_in ? (s.ducklog_username || '已登录') : '点击去登录',
    action: 'settings',
    accent: true,
  })
  return cards
})
// 评分直接显示真实值（0.3.0 动效预算：单屏 ≤2 个关键动效，不做 count-up）
const shownRatings = computed(() =>
  Object.fromEntries(ratingCards.value.filter((c) => c.value != null).map((c) => [c.label, c.value])))
function animateRatings() { /* 保留调用点，无动画 */ }

let episodesGeneration = 0
const episodeSeriesId = ref(null) // 剧集=自身；单集=series_id（有才加载选集）
const isRetryableEpisodeError = (e) =>
  /超时|timed out|timeout|无法连接|网络|连接.*失败|服务器繁忙|502|503|504/i.test(e?.message || '')
async function fetchEpisodesWithRetry(seriesId, season, gen) {
  let lastError = null
  for (let attempt = 0; attempt < 3; attempt++) {
    try {
      return await api.getEpisodes(seriesId, season)
    } catch (e) {
      lastError = e
      if (!isRetryableEpisodeError(e) || attempt === 2 || gen !== episodesGeneration) throw e
      await new Promise((resolve) => setTimeout(resolve, attempt === 0 ? 800 : 1600))
      if (gen !== episodesGeneration) throw e
    }
  }
  throw lastError
}
async function loadEpisodes() {
  const gen = ++episodesGeneration
  if (!seasonId.value || !episodeSeriesId.value) { episodes.value = []; episodesError.value = ''; return }
  episodesLoading.value = true
  episodesError.value = ''
  try {
    const eps = await fetchEpisodesWithRetry(episodeSeriesId.value, seasonId.value, gen)
    if (gen === episodesGeneration) episodes.value = eps
  } catch (e) {
    if (gen === episodesGeneration) {
      episodesError.value = e.message || '集列表加载失败'
      toast(episodesError.value, 'error')
    }
  } finally {
    if (gen === episodesGeneration) episodesLoading.value = false
  }
}

function applySourceDefaults(source) {
  if (!source) return
  preAudio.value = source.audio_tracks?.[0]?.index ?? null
  preSubtitle.value = source.subtitle_tracks?.[0]?.index ?? -1
  preSecondary.value = -1
}
watch(mediaSourceId, () => applySourceDefaults(selectedSource.value))

async function loadResource() {
  const target = mainTarget.value
  if (!target) { resourceItem.value = null; return }
  if (resourceForId === target.id) return
  resourceForId = target.id
  if (target.id === detail.value?.id && detail.value.media_sources?.length) {
    resourceItem.value = detail.value
    mediaSourceId.value = detail.value.media_sources[0]?.id ?? null
    applySourceDefaults(selectedSource.value)
    return
  }
  resourceLoading.value = true
  try {
    const d = await api.getDetail(target.id)
    if (resourceForId !== target.id) return
    resourceItem.value = d
    mediaSourceId.value = d.media_sources?.[0]?.id ?? null
    applySourceDefaults(selectedSource.value)
  } catch {
    if (resourceForId === target.id) resourceItem.value = null
  } finally {
    if (resourceForId === target.id) resourceLoading.value = false
  }
}
watch(mainTarget, loadResource)

let duckGeneration = 0
let duckAutoSwitchedFor = null
async function loadDuckCalibration(gen, itemId) {
  const dgen = ++duckGeneration
  try {
    const r = await api.ducklogWatched({ tmdbId: detail.value?.tmdb_id || 0, itemId })
    if (dgen !== duckGeneration || gen !== loadGeneration || itemId !== props.itemId) return
    duckWatched.value = r?.watched?.length ? r.watched : null
    // DuckLog 已看到更后面的季：自动定位到那一季（每条目只自动切一次，
    // 用户之后手动切季不抢）。只在当前季集已被 DuckLog 看完/落后时切。
    if (duckWatched.value && isSeries.value && duckAutoSwitchedFor !== itemId) {
      const last = duckWatched.value.at(-1)
      const curSeason = seasons.value.find((x) => x.id === seasonId.value)
      const curNum = curSeason?.season_number ?? episodes.value[0]?.season_number ?? null
      if (last && curNum != null && last[0] > curNum) {
        const targetSeason = seasons.value.find((x) => x.season_number === last[0])
        if (targetSeason) {
          duckAutoSwitchedFor = itemId
          seasonId.value = targetSeason.id // watch 触发 loadEpisodes
        }
      }
    }
  } catch {
    if (dgen === duckGeneration) duckWatched.value = null // 静默用 Emby
  }
}

let loadGeneration = 0
const cacheKey = () => `${store.servers.find((x) => x.active)?.id || ''}:${props.itemId}`
function saveDetailCache() {
  if (!detail.value) return
  store.detailCache[cacheKey()] = {
    detail: detail.value, seasons: seasons.value, seasonId: seasonId.value,
    episodes: episodes.value, episodeSeriesId: episodeSeriesId.value,
    resourceItem: resourceItem.value, mediaSourceId: mediaSourceId.value,
    scroll: document.querySelector('.main')?.scrollTop || 0,
    at: Date.now(),
  }
  const keys = Object.keys(store.detailCache)
  if (keys.length > 12) delete store.detailCache[keys[0]]
}
onBeforeUnmount(saveDetailCache)

async function load() {
  const gen = ++loadGeneration
  const itemId = props.itemId
  // 版本切换/返回：条目所属服与当前服不一致时先切服，
  // 图片/分集/弹幕/续播都跟随新服（详情缓存按服分槽）
  if (props.serverId && activeServer()?.id !== props.serverId) {
    try {
      await api.setActiveServer(props.serverId)
      store.markActiveServer(props.serverId)
      store.invalidateServerScoped()
    } catch (e) {
      error.value = e.message || '切换服务器失败'
      loading.value = false
      return
    }
    if (gen !== loadGeneration || itemId !== props.itemId) return
  }
  const cached = store.detailCache[cacheKey()]
  if (cached?.detail) {
    // 秒回：先渲染缓存（保留季/选集/滚动），后台静默刷新进度
    detail.value = cached.detail
    seasons.value = cached.seasons || []
    episodes.value = cached.episodes || []
    episodeSeriesId.value = cached.episodeSeriesId || null
    resourceItem.value = cached.resourceItem || null
    mediaSourceId.value = cached.mediaSourceId ?? null
    resourceForId = cached.resourceItem?.id || null
    suppressSeasonWatch = true
    seasonId.value = cached.seasonId ?? null
    loading.value = false
    error.value = ''
    try { await nextTick() } finally { suppressSeasonWatch = false }
    const main = document.querySelector('.main')
    if (main && cached.scroll) main.scrollTop = cached.scroll
    refreshDetail(gen, itemId)
    loadDuckCalibration(gen, itemId)
    return
  }
  loading.value = true
  error.value = ''
  duckWatched.value = null
  detail.value = null
  seasons.value = []
  episodes.value = []
  resourceItem.value = null
  resourceForId = null
  overviewOpen.value = false
  try {
    const d = await api.getDetail(itemId)
    if (gen !== loadGeneration || itemId !== props.itemId) return
    detail.value = d
    applyAccentFromImage(detail.value.backdrop_url || detail.value.poster_url)
    episodeSeriesId.value = detail.value.type === 'Series'
      ? props.itemId
      : (detail.value.series_id || null)
    if (episodeSeriesId.value) {
      seasons.value = await api.getSeasons(episodeSeriesId.value)
      // 默认季：含在看集的季无法预知，先第一季（与旧行为一致）；
      // 抑制 watch，避免与下面显式 loadEpisodes 双发请求
      suppressSeasonWatch = true
      // 单集详情默认停在它所在的那一季
      seasonId.value = (isEpisode.value
        ? seasons.value.find((s) => s.season_number === detail.value.season_number)?.id
        : null) || seasons.value[0]?.id || null
      try { await loadEpisodes() } finally { suppressSeasonWatch = false }
    }
    await loadResource()
    animateRatings()
    saveDetailCache()
    loadDuckCalibration(gen, itemId)
  } catch (e) {
    error.value = e.message
    toast(e.message, 'error')
  } finally {
    loading.value = false
  }
}

// 后台静默刷新：只更新详情/当前季选集（进度），不闪骨架不跳滚动
async function refreshDetail(gen, itemId) {
  try {
    const fresh = await api.getDetail(itemId)
    if (gen !== loadGeneration || itemId !== props.itemId) return
    detail.value = fresh
    if (seasonId.value && episodeSeriesId.value) {
      const eps = await fetchEpisodesWithRetry(episodeSeriesId.value, seasonId.value, episodesGeneration)
      if (gen === loadGeneration && itemId === props.itemId) episodes.value = eps
    }
    saveDetailCache()
  } catch { /* 静默保留缓存 */ }
}

watch(() => props.itemId, load)
let suppressSeasonWatch = false
watch(seasonId, async () => {
  if (suppressSeasonWatch) { suppressSeasonWatch = false; return }
  await loadEpisodes()
  resourceForId = null
  loadResource()
})
onMounted(load)

// ---- 季 Tab 胶囊滑动 ----
const seasonTabsEl = ref(null)
const seasonIndicator = ref({ left: 0, width: 0, visible: false })
async function moveSeasonIndicator() {
  await nextTick()
  const el = seasonTabsEl.value?.querySelector('button.on')
  if (!el) { seasonIndicator.value = { ...seasonIndicator.value, visible: false }; return }
  seasonIndicator.value = { left: el.offsetLeft, width: el.offsetWidth, visible: true }
}
watch([seasonId, seasons, episodesLoading, loading], moveSeasonIndicator)

async function toggleFavorite() {
  const d = detail.value
  if (!d || favBusy.value) return
  const before = !!d.is_favorite
  const beforeCount = store.favoritesCount
  const next = !before
  favBusy.value = true
  try {
    // 等 Emby 写后回读结果再改界面，不做乐观假成功。
    const res = await api.setFavorite(d.id, next)
    const actual = typeof res?.is_favorite === 'boolean' ? res.is_favorite : next
    if (actual !== d.is_favorite && store.favoritesCount != null) {
      store.favoritesCount += actual ? 1 : -1
    }
    d.is_favorite = actual
    const base = actual ? '已加入收藏' : '已取消收藏'
    toast(res?.ducklog_status === 'synced' ? `${base} · DuckLog 已同步` : `${base} · ${res?.ducklog_message || 'DuckLog 未同步'}`)
  } catch (e) {
    d.is_favorite = before // 失败回滚到操作前真实状态
    store.favoritesCount = beforeCount
    toast(e.message, 'error')
  } finally {
    favBusy.value = false
  }
}

function playItem(item, { fromStart = false, startTicks = null } = {}) {
  if (!item) return
  // 选集队列：整季列表 + 当前下标（播放页可前后跳集）
  let playlist = []
  let playlistIndex = null
  if (item.type === 'Episode' && episodes.value.length) {
    const idx = episodes.value.findIndex((e) => e.id === item.id)
    if (idx >= 0) { playlist = episodes.value; playlistIndex = idx }
  }
  const isResourceTarget = resourceItem.value && item.id === resourceItem.value.id
  navigate('player', {
    item,
    mediaSourceId: isResourceTarget ? mediaSourceId.value : null,
    startTicks: startTicks ?? (fromStart ? 0 : (item.resume_ticks || 0)),
    anime4k: 'auto',
    playlist,
    playlistIndex,
    // 预选轨道只对资源卡对应的那一集/电影有意义，其余用播放页默认
    audioTrack: isResourceTarget ? preAudio.value : null,
    subtitleTrack: isResourceTarget ? preSubtitle.value : null,
    secondarySubtitleTrack: isResourceTarget ? preSecondary.value : null,
  })
}

const chapters = computed(() => detail.value?.chapters || resourceItem.value?.chapters || [])
function onChapterImgLoad(i, event) {
  const img = event?.target
  // 个别服务器无图时回 1x1/空占位图：不当真图，降级紧凑胶囊
  if (img && (img.naturalWidth <= 2 || img.naturalHeight <= 2)) {
    chapterImgFailed.value = new Set(chapterImgFailed.value).add(i)
  }
}
function playChapter(ch) {
  const target = mainTarget.value
  if (!target) return
  playItem(target, { startTicks: Math.round((ch.start_sec || 0) * 10_000_000) })
}

const resourceBadges = computed(() => sourceBadges(selectedSource.value))

// ---- 其他服务器版本（0.6.10）：异步查全服同资源，不阻塞详情首屏 ----
const otherVersions = ref([])
const otherFailed = ref([])
const otherLoading = ref(false)
const switchingVersionId = ref(null)
let otherGeneration = 0
const versionIdentity = computed(() => {
  const d = detail.value
  if (!d || !['Movie', 'Series', 'Episode'].includes(d.type)) return null
  const target = mainTarget.value
  if (d.type === 'Series' && episodesLoading.value && !target) return null
  return {
    name: d.type === 'Episode' ? (d.series_name || d.name) : d.name,
    seriesName: d.series_name || null,
    itemType: d.type,
    year: d.year ?? null,
    tmdbId: d.tmdb_id ?? null,
    seasonNumber: d.type === 'Series' ? (target?.season_number ?? null) : (d.season_number ?? null),
    episodeNumber: d.type === 'Series' ? (target?.episode_number ?? null) : (d.episode_number ?? null),
    currentServerId: props.serverId || activeServer()?.id || null,
  }
})
async function loadOtherVersions() {
  const identity = versionIdentity.value
  const gen = ++otherGeneration
  if (!identity) return // 集列表加载中 identity 暂空：保留旧列表不闪烁
  if ((store.servers?.length || 0) < 2) {
    otherVersions.value = []
    otherFailed.value = []
    otherLoading.value = false
    return
  }
  otherLoading.value = true
  try {
    const r = await api.otherVersions(identity)
    if (gen !== otherGeneration) return
    otherVersions.value = r?.versions || []
    otherFailed.value = r?.failed || []
  } catch {
    if (gen === otherGeneration) { otherVersions.value = []; otherFailed.value = [] }
  } finally {
    if (gen === otherGeneration) otherLoading.value = false
  }
}
watch(versionIdentity, loadOtherVersions, { deep: true })

// 前端防线（0.6.19）：后端已过滤空壳，这里再挡一层——
// 电影/单集无媒体源、或媒体源拉取失败的版本行不显示。
const displayedOtherVersions = computed(() =>
  otherVersions.value.filter((v) =>
    v.type === 'Series' ? !v.source_error : (v.sources?.length > 0 && !v.source_error)))
function bestSource(sources) {
  if (!sources?.length) return null
  return [...sources].sort((a, b) =>
    (b.height || 0) - (a.height || 0) || (b.bitrate || 0) - (a.bitrate || 0))[0]
}
function versionSummary(v) {
  const src = bestSource(v.sources)
  if (!src) return '该服有此剧集，当前集未入库'
  const parts = [
    resolutionLabel(src.width, src.height),
    src.hdr,
    codecLabel(src.video_codec),
    fmtBitrate(src.bitrate),
    fmtBytes(src.size_bytes),
  ].filter(Boolean)
  const tracks = [
    src.audio_tracks?.length ? `音轨 ${src.audio_tracks.length}` : '',
    src.subtitle_tracks?.length ? `字幕 ${src.subtitle_tracks.length}` : '',
  ].filter(Boolean).join(' · ')
  return [parts.join(' · '), tracks].filter(Boolean).join(' ｜ ')
}
const currentVersionSummary = computed(() =>
  versionSummary({ sources: resourceItem.value?.media_sources || [] }))

// 点击版本：切到该服该条目详情（不直接播放，先看清版本再播）。
// 历史里存原服+原条目，返回时 load 按 serverId 切回原服。
async function switchVersion(v) {
  if (switchingVersionId.value) return
  switchingVersionId.value = v.server_id + ':' + v.item_id
  try {
    const fromServerId = activeServer()?.id || props.serverId || ''
    // 切服同步进度/已看标记（0.6.17）：剧集同步当前集、电影/单集同步
    // 本条目；目标服进度更新/更靠后时后端保留不回退。同步失败不阻塞
    // 切换，结果并入切换提示。sync_item_id 为空（目标服缺当前集）不乱写。
    let syncNote = ''
    const fromItemId = detail.value?.type === 'Series' ? mainTarget.value?.id : detail.value?.id
    if (fromItemId && v.sync_item_id && typeof api.syncVersionProgress === 'function') {
      try {
        const r = await api.syncVersionProgress({
          fromServerId, fromItemId, toServerId: v.server_id, toItemId: v.sync_item_id,
        })
        if (r?.message) syncNote = `，${r.message}`
      } catch { syncNote = '，进度同步失败，不影响观看' }
    }
    await api.setActiveServer(v.server_id)
    store.markActiveServer(v.server_id)
    store.invalidateServerScoped()
    store.history.push({
      name: 'detail',
      params: { itemId: props.itemId, serverId: fromServerId },
    })
    toast(`已切换到 ${v.server_name} 的版本${syncNote}`)
    navigate('detail', { itemId: v.item_id, serverId: v.server_id }, { replace: true })
  } catch (e) {
    toast(e.message || '切换版本失败', 'error')
  } finally {
    switchingVersionId.value = null
  }
}
</script>

<template>
  <div class="detail-page">
    <!-- 加载中：骨架 + 共享海报落位（FLIP 目标在信息带） -->
    <div v-if="loading" class="detail-card detail-skeleton" aria-hidden="true">
      <!-- 骨架与完成态同结构同尺寸：返回栏占位 + 海报 2:3 + 信息带，
           加载完成不跳动、不溢出 -->
      <div class="detail-toolbar">
        <div class="skel detail-skel-back" />
      </div>
      <div class="detail-band">
        <div class="detail-poster skel" data-shared-target />
        <div class="detail-main">
          <div class="skel-line detail-skel-kicker" />
          <div class="skel-line big detail-skel-title" />
          <div class="skel detail-skel-ratings" />
          <div class="skel-line detail-skel-meta" />
          <div class="skel-line detail-skel-ov" />
          <div class="skel-line detail-skel-ov short" />
          <div class="detail-skel-actions">
            <div class="skel detail-skel-btn primary" />
            <div class="skel detail-skel-btn" />
          </div>
        </div>
        <div class="resource-card glass">
          <div class="skel-line" style="width:52%" />
          <div class="skel-line" style="width:88%" />
          <div class="skel-line" style="width:70%" />
          <div class="skel-line" style="width:80%" />
        </div>
      </div>
    </div>

    <div v-else-if="error" class="page">
      <button class="btn capsule" @click="goBack()">‹ 返回</button>
      <div class="error-box">
        <span style="flex:1">{{ error }}</span>
        <button class="btn small" @click="load">重试</button>
      </div>
    </div>

    <template v-else-if="detail">
      <div class="detail-card" :style="{ '--ph-hue': placeholderHue(detail.series_name || detail.name) }">
        <!-- 顶部只留返回与氛围渐变，海报/标题信息直接开始 -->
        <div class="detail-toolbar">
          <button class="back-btn" title="返回" aria-label="返回" @click="goBack()">‹<span>返回</span></button>
        </div>

        <!-- 底部信息带：海报 / 标题评分简介操作 / 资源面板 -->
        <div class="detail-band">
          <div class="detail-poster" data-shared-target>
            <FallbackImg v-if="(detail.head_poster_url || detail.poster_url || detail.backdrop_url) && !posterFailed" :srcs="[detail.head_poster_url, detail.poster_url, detail.backdrop_url]" eager fade :alt="detail.name" @fail="posterFailed = true" />
            <div
              v-else class="poster-empty"
              :style="{ '--ph-hue': placeholderHue(detail.name) }"
            >
              <div class="ph-title">{{ isEpisode && detail.series_name ? detail.series_name : detail.name }}</div>
              <div class="ph-sub">{{ [detail.year, '暂无海报'].filter(Boolean).join(' · ') }}</div>
            </div>
          </div>

          <div class="detail-main">
            <div class="kicker">
              {{ isSeries || isEpisode ? '剧集' : '电影' }}
              <template v-if="detail.year"> · {{ detail.year }}</template>
              <template v-if="detail.genres?.[0]"> · {{ detail.genres[0] }}</template>
              <template v-if="detail.tmdb_id"> · TMDB 已匹配</template>
              · DuckLog {{ store.settings?.ducklog_logged_in ? '同步中' : '未登录' }}
            </div>
            <img decoding="async" v-if="detail.logo_url && !logoFailed" class="logo" :src="detail.logo_url" :alt="detail.name" @error="logoFailed = true" />
            <h1 v-if="!detail.logo_url || logoFailed" :title="isEpisode && detail.series_name ? detail.series_name : detail.name">{{ isEpisode && detail.series_name ? detail.series_name : detail.name }}</h1>
            <div v-if="isEpisode" class="detail-ep-title">
              {{ epTitle(detail) }}
            </div>

            <div class="rating-cards">
              <component
                :is="c.action ? 'button' : 'div'"
                v-for="(c, i) in ratingCards" :key="c.label"
                class="rating-card glass" :style="{ '--i': i }"
                @click="c.action === 'settings' && navigate('settings')"
              >
                <span class="rc-label">{{ c.label }}</span>
                <span class="rc-value" :class="{ accent: c.accent, text: c.text }">
                  <template v-if="c.value != null">{{ (shownRatings[c.label] ?? 0).toFixed(c.decimals) }}</template>
                  <template v-else>{{ c.text }}</template>
                </span>
                <span class="rc-sub">{{ c.sub }}</span>
              </component>
            </div>

            <div class="meta-line">
              <span v-if="detail.year">{{ detail.year }}</span>
              <span v-if="detail.premiere_date && !detail.year">{{ fmtPremiere(detail.premiere_date) }}</span>
              <span v-if="detail.runtime_min">{{ fmtRuntime(detail.runtime_min) }}</span>
              <span v-if="detail.episode_count != null && isSeries">全 {{ detail.episode_count }} 集</span>
              <span v-if="detail.played" class="chip accent-chip">✓ 已看</span>
              <span v-for="g in detail.genres || []" :key="g" class="chip">{{ g }}</span>
            </div>

            <p v-if="cleanOverview(detail.overview)" class="detail-ov" :class="{ open: overviewOpen }">
              {{ cleanOverview(detail.overview) }}
              <button
                v-if="cleanOverview(detail.overview).length > 140" class="ov-toggle"
                :aria-expanded="overviewOpen"
                @click="overviewOpen = !overviewOpen"
              >{{ overviewOpen ? '收起' : '展开' }}</button>
            </p>

            <div v-if="detail.progress_pct != null && !isSeries" class="detail-progress">
              <div class="progress-track"><i :style="{ width: Math.min(100, detail.progress_pct) + '%' }" /></div>
              <span>已观看 {{ Math.round(detail.progress_pct) }}%<template v-if="hasResume"> · 上次看到 {{ fmtClock(resumeSec) }}</template></span>
            </div>

            <p v-if="duckNote" class="duck-calib-note">{{ duckNote }}（按 DuckLog 已看记录校准，不影响服务器进度）</p>
            <div class="detail-actions">
              <button class="btn primary big glow" :disabled="!mainTarget" @click="playItem(mainTarget)">
                ▶ {{ mainLabel }}
              </button>
              <button v-if="hasResume && !isSeries" class="btn big glass-btn" @click="playItem(detail, { fromStart: true })">
                从头播放
              </button>
              <button
                class="btn big glass-btn fav-btn" :class="{ on: detail.is_favorite }"
                :disabled="favBusy" :aria-busy="favBusy" :aria-pressed="!!detail.is_favorite" @click="toggleFavorite"
              >
                {{ favBusy ? '收藏处理中…' : (detail.is_favorite ? '♥ 已收藏' : '♡ 收藏') }}
              </button>
            </div>
          </div>

          <!-- 右侧当前资源卡 -->
          <aside class="resource-card glass">
            <div class="rc-head">
              <span>当前资源</span>
              <span v-if="isSeries && mainTarget" class="rc-ep">{{ episodeShort(mainTarget) }}</span>
            </div>
            <template v-if="resourceLoading">
              <div class="skel-line" style="width:88%" />
              <div class="skel-line" style="width:64%" />
              <div class="skel-line" style="width:76%" />
            </template>
            <template v-else-if="selectedSource">
              <div
                v-if="displayFileName(selectedSource.file_name)" class="file-name"
                :title="displayFileName(selectedSource.file_name)"
              >{{ displayFileName(selectedSource.file_name) }}</div>
              <Badges :badges="resourceBadges" />
            </template>
            <p v-else class="resource-empty">
              暂无资源信息（服务器未返回媒体源），仍可直接播放，轨道在播放页选择。
            </p>

            <!-- 其他服务器版本：查到才显示，单服/查不到不占位 -->
            <div
              v-if="otherLoading || displayedOtherVersions.length || otherFailed.length"
              class="other-versions"
            >
              <div class="ov-head">
                <span>其他服务器版本</span>
                <span v-if="otherLoading" class="ov-loading">查找中…</span>
                <span v-else-if="displayedOtherVersions.length" class="ov-count">{{ displayedOtherVersions.length }} 个</span>
              </div>
              <div v-if="displayedOtherVersions.length" class="ov-list">
                <div class="ov-row current" aria-current="true">
                  <div class="ov-main">
                    <span class="ov-server">{{ serverDisplayName(activeServer()) }}</span>
                    <span class="ov-badge current-badge">当前版本</span>
                  </div>
                  <div v-if="currentVersionSummary" class="ov-summary">{{ currentVersionSummary }}</div>
                </div>
                <button
                  v-for="v in displayedOtherVersions"
                  :key="`${v.server_id}:${v.item_id}`"
                  class="ov-row"
                  :disabled="!!switchingVersionId"
                  :title="`切换到 ${v.server_name} 的这个版本`"
                  @click="switchVersion(v)"
                >
                  <div class="ov-main">
                    <span class="ov-server">{{ v.server_name }}</span>
                    <span class="ov-badge">{{ v.match_kind === 'tmdb' ? 'TMDB 匹配' : '标题匹配' }}</span>
                    <span v-if="v.sources?.length > 1" class="ov-badge plain">{{ v.sources.length }} 个版本</span>
                    <span class="ov-go">{{ switchingVersionId === v.server_id + ':' + v.item_id ? '切换中…' : '切换 ›' }}</span>
                  </div>
                  <div class="ov-summary">{{ versionSummary(v) }}</div>
                  <div v-if="v.progress_pct != null" class="ov-progress">
                    已观看 {{ Math.round(v.progress_pct) }}%
                  </div>
                </button>
              </div>
              <p v-for="f in otherFailed" :key="f.server_name" class="ov-failed">
                {{ f.server_name }} {{ f.reason }}
              </p>
            </div>
          </aside>
        </div>
      </div>

      <div class="page detail-body">
        <!-- 选集 -->
        <section v-if="isSeries || (isEpisode && episodes.length)" class="row-section reveal">
          <div class="row-head">
            <h2>选集</h2>
            <span v-if="episodes.length" class="row-sub">{{ episodes.length }} 集</span>
          </div>
          <div v-if="seasons.length > 1" ref="seasonTabsEl" class="season-tabs">
            <span
              class="season-indicator" :class="{ visible: seasonIndicator.visible }"
              :style="{ transform: `translateX(${seasonIndicator.left}px)`, width: seasonIndicator.width + 'px' }"
            />
            <button
              v-for="s in seasons" :key="s.id" :class="{ on: s.id === seasonId }"
              :aria-pressed="s.id === seasonId" :title="s.name"
              @click="seasonId = s.id"
            >{{ s.name }}</button>
          </div>
          <div v-if="episodesLoading" class="ep-row" aria-hidden="true">
            <div v-for="i in 5" :key="i" class="ep-card" :style="{ '--i': i - 1 }">
              <div class="thumb skel" />
              <div class="skel-line" style="width:70%;margin:12px" />
            </div>
          </div>
          <EmptyState v-else-if="episodesError" title="集列表加载失败" :desc="episodesError">
            <button class="btn small" @click="loadEpisodes">重试</button>
          </EmptyState>
          <EmptyState v-else-if="!episodes.length" title="暂无剧集" desc="这一季还没有入库的集数。" />
          <div v-else class="ep-row">
            <article
              v-for="(ep, i) in episodes" :key="ep.id" class="ep-card"
              :class="{ current: (isSeries ? mainTarget?.id : detail.id) === ep.id }" :style="{ '--i': i }"
              role="button" tabindex="0" :aria-label="`${episodeShort(ep)} ${ep.name}`"
              :title="`${episodeShort(ep)} · ${ep.name}`"
              @click="playItem(ep)" @keydown.enter.prevent="playItem(ep)"
              @keydown.space.prevent="playItem(ep)"
            >
              <div class="thumb">
                <FallbackImg
                  v-if="(ep.poster_url || ep.backdrop_url) && !epImgFailed.has(ep.id)"
                  :srcs="[ep.poster_url, ep.backdrop_url]" :alt="ep.name" :eager="i < 8"
                  @fail="epImgFailed = new Set(epImgFailed).add(ep.id)"
                />
                <div
                  v-else class="poster-empty"
                  :style="{ '--ph-hue': placeholderHue(ep.series_name || ep.name) }"
                >
                  <div class="ph-title">{{ ep.series_name || ep.name }}</div>
                  <div class="ph-sub">{{ episodeShort(ep) }} · 暂无剧照</div>
                </div>
                <span class="ep-no">{{ episodeShort(ep) }}</span>
                <span v-if="ep.played || isDuckWatched(ep, duckSet)" class="flag played ep-played">✓ 已看</span>
                <span v-else-if="(isSeries ? mainTarget?.id : detail.id) === ep.id" class="flag current-flag">当前集</span>
                <div class="play-hint"><span>▶</span></div>
                <div v-if="ep.progress_pct != null && !(isDuckWatched(ep, duckSet) && mainTarget?.id !== ep.id)" class="progress">
                  <i :style="{ width: Math.min(100, ep.progress_pct) + '%' }" />
                </div>
              </div>
              <div class="body">
                <div class="t" :title="ep.name">{{ ep.name }}</div>
                <div class="s">
                  <span v-if="ep.runtime_min">{{ ep.runtime_min }} 分钟</span>
                  <span v-if="ep.premiere_date">{{ fmtPremiere(ep.premiere_date) }}</span>
                  <span v-if="ep.rating">★ {{ Number(ep.rating).toFixed(1) }}</span>
                </div>
                <p v-if="cleanOverview(ep.overview)" class="d">{{ cleanOverview(ep.overview) }}</p>
              </div>
            </article>
          </div>
        </section>

        <!-- 章节 -->
        <section v-if="chapters.length" class="row-section reveal">
          <div class="row-head"><h2>章节</h2><span class="row-sub">点击从该章节播放</span></div>
          <div class="chapter-row">
            <button
              v-for="(ch, i) in chapters" :key="i"
              class="chapter-chip" :class="{ compact: !ch.image_url || chapterImgFailed.has(i) }"
              :title="ch.name || `章节 ${i + 1}`" @click="playChapter(ch)"
            >
              <FallbackImg
                v-if="ch.image_url && !chapterImgFailed.has(i)"
                :srcs="[ch.image_url]" alt="" eager
                @fail="chapterImgFailed = new Set(chapterImgFailed).add(i)"
                @load="onChapterImgLoad(i, $event)"
              />
              <span class="ch-info">
                <b>{{ ch.name || `章节 ${i + 1}` }}</b>
                <small>{{ fmtClock(ch.start_sec || 0) }}</small>
              </span>
            </button>
          </div>
        </section>

        <!-- 演职员 -->
        <section v-if="detail.cast?.length" class="row-section reveal">
          <div class="row-head"><h2>演职员</h2></div>
          <div class="cast-row">
            <div v-for="(c, i) in detail.cast" :key="i" class="cast" :style="{ '--i': i }">
              <FallbackImg v-if="c.poster_url && !castImgFailed.has(i)" :srcs="[c.poster_url]" :alt="c.name" :eager="i < 14" @fail="castImgFailed = new Set(castImgFailed).add(i)" />
              <div v-else class="cast-ph">{{ c.name?.slice(0, 1) }}</div>
              <div class="n" :title="c.name">{{ c.name }}</div>
              <div class="r" :title="c.role">{{ c.role }}</div>
            </div>
          </div>
        </section>
      </div>
    </template>
  </div>
</template>
