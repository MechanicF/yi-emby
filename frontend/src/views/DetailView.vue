<script setup>
import { ref, computed, onMounted, watch, nextTick } from 'vue'
import { api } from '../api/client.js'
import { store, navigate, goBack, toast } from '../store.js'
import { applyAccentFromImage } from '../utils/color.js'
import {
  fmtRuntime, fmtClock, ticksToSec, episodeShort, epTitle,
  sourceBadges, ANIME4K_OPTIONS, fmtPremiere, cleanOverview, placeholderHue,
  resolutionLabel, codecLabel, fmtBitrate, fmtBytes, remainingLabel,
} from '../utils/format.js'
import Badges from '../components/Badges.vue'
import TrackSelect from '../components/TrackSelect.vue'
import EmptyState from '../components/EmptyState.vue'

const props = defineProps({ itemId: { type: String, required: true } })

const loading = ref(true)
const error = ref('')
const detail = ref(null)
const seasons = ref([])
const seasonId = ref(null)
const episodes = ref([])
const episodesLoading = ref(false)
const favBusy = ref(false)
const overviewOpen = ref(false)
const chapterImgFailed = ref(new Set()) // 章节图加载失败 -> 渐变占位，不裂图

// 资源卡：电影/单集用 detail 自身；剧集用 mainTarget 那一集的详情
// （懒加载，不阻塞首屏）。预选轨道/Anime4K 从这里带入播放页。
const resourceItem = ref(null) // 含 media_sources 的条目
const resourceLoading = ref(false)
const mediaSourceId = ref(null)
const preAudio = ref(null)
const preSubtitle = ref(null)
const preSecondary = ref(-1)
const preAnime4k = ref('auto')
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
const mainTarget = computed(() => {
  if (!isSeries.value) return detail.value
  return episodes.value.find((e) => e.progress_pct != null && e.progress_pct < 95) || episodes.value[0] || null
})
const mainLabel = computed(() => {
  if (isSeries.value) {
    const t = mainTarget.value
    if (!t) return '播放'
    return t.progress_pct != null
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
      sub: remainingLabel(d) || (isSeries.value && d.child_count != null ? `全 ${d.child_count} 集` : ''),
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
async function loadEpisodes() {
  const gen = ++episodesGeneration
  if (!seasonId.value || !episodeSeriesId.value) { episodes.value = []; return }
  episodesLoading.value = true
  try {
    const eps = await api.getEpisodes(episodeSeriesId.value, seasonId.value)
    if (gen === episodesGeneration) episodes.value = eps
  } catch (e) {
    if (gen === episodesGeneration) toast(e.message, 'error')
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

async function load() {
  loading.value = true
  error.value = ''
  detail.value = null
  seasons.value = []
  episodes.value = []
  resourceItem.value = null
  resourceForId = null
  overviewOpen.value = false
  preAnime4k.value = 'auto'
  try {
    detail.value = await api.getDetail(props.itemId)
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
      await loadEpisodes()
      suppressSeasonWatch = false // watch 未触发（值未变）时兜底清标志
    }
    await loadResource()
    animateRatings()
  } catch (e) {
    error.value = e.message
    toast(e.message, 'error')
  } finally {
    loading.value = false
  }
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
  const next = !d.is_favorite
  d.is_favorite = next // 乐观更新
  if (store.favoritesCount != null) store.favoritesCount += next ? 1 : -1
  favBusy.value = true
  try {
    await api.setFavorite(d.id, next)
    toast(next ? '已加入收藏' : '已取消收藏')
  } catch (e) {
    d.is_favorite = !next // 失败回滚
    if (store.favoritesCount != null) store.favoritesCount += next ? -1 : 1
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
    anime4k: preAnime4k.value,
    playlist,
    playlistIndex,
    // 预选轨道只对资源卡对应的那一集/电影有意义，其余用播放页默认
    audioTrack: isResourceTarget ? preAudio.value : null,
    subtitleTrack: isResourceTarget ? preSubtitle.value : null,
    secondarySubtitleTrack: isResourceTarget ? preSecondary.value : null,
  })
}

const chapters = computed(() => detail.value?.chapters || resourceItem.value?.chapters || [])
function playChapter(ch) {
  const target = mainTarget.value
  if (!target) return
  playItem(target, { startTicks: Math.round((ch.start_sec || 0) * 10_000_000) })
}

const resourceBadges = computed(() =>
  sourceBadges(selectedSource.value, {
    anime4k: preAnime4k.value !== 'off' && preAnime4k.value !== 'auto'
      ? ANIME4K_OPTIONS.find((a) => a.v === preAnime4k.value)?.label : '',
  }))
</script>

<template>
  <div class="detail-page">
    <!-- 加载中：骨架 + 共享海报落位（FLIP 目标在信息带） -->
    <div v-if="loading" class="detail-card">
      <div class="detail-stage skel" aria-hidden="true" />
      <div class="detail-band">
        <div class="detail-poster" data-shared-target>
          <img v-if="sharedPoster" :src="sharedPoster" alt="" />
          <div v-else class="skel" style="aspect-ratio:2/3" />
        </div>
        <div class="detail-main">
          <div class="skel-line big" style="width:46%" />
          <div class="skel-line" style="width:62%" />
          <div class="skel-line" style="width:54%" />
          <div class="skel-line" style="width:38%" />
        </div>
        <div class="resource-card glass">
          <div class="skel-line" style="width:52%" />
          <div class="skel-line" style="width:88%" />
          <div class="skel-line" style="width:70%" />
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
      <div class="detail-card">
        <!-- 全屏 backdrop：无图时深色渐变 + 衬线水印字兜底 -->
        <section
          class="detail-stage"
          :style="{ '--ph-hue': placeholderHue(detail.series_name || detail.name) }"
        >
          <img
            v-if="detail.backdrop_url || detail.poster_url" class="bg"
            :class="{ 'poster-only': !detail.backdrop_url }"
            :src="detail.backdrop_url || detail.poster_url" alt=""
          />
          <div
            v-if="!detail.backdrop_url" class="detail-watermark" aria-hidden="true"
          >{{ isEpisode && detail.series_name ? detail.series_name : detail.name }}</div>
          <div class="shade" />
          <svg class="contour-reveal" viewBox="0 0 1600 700" preserveAspectRatio="none" aria-hidden="true">
            <path d="M-40,560 C260,470 420,610 720,520 C1020,430 1180,560 1640,450" />
            <path d="M-40,620 C300,530 520,660 860,570 C1180,485 1320,600 1640,520" />
            <path d="M-40,500 C220,420 380,545 660,465 C960,380 1120,500 1640,390" />
          </svg>
          <button class="back-btn" title="返回" aria-label="返回" @click="goBack()">‹<span>返回</span></button>
        </section>

        <!-- 底部信息带：海报 / 标题评分简介操作 / 资源面板 -->
        <div class="detail-band">
          <div class="detail-poster" data-shared-target>
            <img v-if="detail.poster_url" :src="detail.poster_url" :alt="detail.name" />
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
            <img v-if="detail.logo_url" class="logo" :src="detail.logo_url" :alt="detail.name" />
            <h1 v-else :title="isEpisode && detail.series_name ? detail.series_name : detail.name">{{ isEpisode && detail.series_name ? detail.series_name : detail.name }}</h1>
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
              <span v-if="detail.child_count != null && isSeries">全 {{ detail.child_count }} 集</span>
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

            <div class="detail-actions">
              <button class="btn primary big glow" :disabled="!mainTarget" @click="playItem(mainTarget)">
                ▶ {{ mainLabel }}
              </button>
              <button v-if="hasResume && !isSeries" class="btn big glass-btn" @click="playItem(detail, { fromStart: true })">
                从头播放
              </button>
              <button
                class="btn big glass-btn fav-btn" :class="{ on: detail.is_favorite }"
                :disabled="favBusy" :aria-pressed="!!detail.is_favorite" @click="toggleFavorite"
              >
                {{ detail.is_favorite ? '♥ 已收藏' : '♡ 收藏' }}
              </button>
            </div>
          </div>

          <!-- 右侧当前资源卡：一屏看全 -->
          <aside class="resource-card glass">
            <div class="rc-head">
              <span>当前资源 · 一屏看全</span>
              <span v-if="isSeries && mainTarget" class="rc-ep">{{ episodeShort(mainTarget) }}</span>
            </div>
            <template v-if="resourceLoading">
              <div class="skel-line" style="width:88%" />
              <div class="skel-line" style="width:64%" />
              <div class="skel-line" style="width:76%" />
            </template>
            <template v-else-if="selectedSource">
              <div
                v-if="selectedSource.file_name" class="file-name"
                :title="selectedSource.file_name"
              >{{ selectedSource.file_name }}</div>
              <Badges :badges="resourceBadges" />

              <div v-if="resourceItem.media_sources?.length > 1" class="pre-group">
                <div class="pre-label">版本</div>
                <div class="pre-chips">
                  <button
                    v-for="s in resourceItem.media_sources" :key="s.id"
                    class="pre-chip" :class="{ on: s.id === mediaSourceId }"
                    :aria-pressed="s.id === mediaSourceId"
                    :title="s.name || '默认版本'"
                    @click="mediaSourceId = s.id"
                  >{{ s.name || '默认版本' }}</button>
                </div>
              </div>

              <!-- 音轨/字幕改紧凑下拉：超长轨道名截断+徽标，不再撑乱面板 -->
              <div v-if="selectedSource.audio_tracks?.length" class="pre-group">
                <div class="pre-label">预选音轨</div>
                <TrackSelect
                  v-model="preAudio" :tracks="selectedSource.audio_tracks"
                  fallback="音轨" qa="audio-select"
                />
              </div>

              <div v-if="selectedSource.subtitle_tracks?.length" class="pre-group">
                <div class="pre-label">预选字幕 · 双字幕</div>
                <div class="pre-sub-label">主字幕</div>
                <TrackSelect
                  v-model="preSubtitle" :tracks="selectedSource.subtitle_tracks"
                  fallback="字幕" allow-off
                />
                <div class="pre-sub-label">副字幕</div>
                <TrackSelect
                  v-model="preSecondary" :tracks="selectedSource.subtitle_tracks"
                  fallback="字幕" allow-off
                />
              </div>

              <div class="pre-group">
                <div class="pre-label">画面增强 · Anime4K</div>
                <div class="pre-chips">
                  <button class="pre-chip" :class="{ on: preAnime4k === 'auto' }" :aria-pressed="preAnime4k === 'auto'" @click="preAnime4k = 'auto'">自动</button>
                  <button
                    v-for="a in ANIME4K_OPTIONS" :key="a.v"
                    class="pre-chip" :class="{ on: preAnime4k === a.v }"
                    :aria-pressed="preAnime4k === a.v"
                    @click="preAnime4k = a.v"
                  >{{ a.v === 'off' ? '关闭' : a.label }}</button>
                </div>
                <p class="pre-hint">自动 = 按设置档位，动漫开启、真人关闭；播放中可随时切换。</p>
              </div>
            </template>
            <p v-else class="resource-empty">
              暂无资源信息（服务器未返回媒体源），仍可直接播放，轨道在播放页选择。
            </p>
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
                <img v-if="ep.poster_url || ep.backdrop_url" :src="ep.poster_url || ep.backdrop_url" :alt="ep.name" loading="lazy" />
                <div
                  v-else class="poster-empty"
                  :style="{ '--ph-hue': placeholderHue(ep.series_name || ep.name) }"
                >
                  <div class="ph-title">{{ ep.series_name || ep.name }}</div>
                  <div class="ph-sub">{{ episodeShort(ep) }} · 暂无剧照</div>
                </div>
                <span class="ep-no">{{ episodeShort(ep) }}</span>
                <span v-if="ep.played" class="flag played ep-played">✓ 已看</span>
                <span v-else-if="(isSeries ? mainTarget?.id : detail.id) === ep.id" class="flag current-flag">当前集</span>
                <div class="play-hint"><span>▶</span></div>
                <div v-if="ep.progress_pct != null" class="progress">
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
            <button v-for="(ch, i) in chapters" :key="i" class="chapter-chip" :title="ch.name || `章节 ${i + 1}`" @click="playChapter(ch)">
              <img
                v-if="ch.image_url && !chapterImgFailed.has(i)" :src="ch.image_url" alt="" loading="lazy"
                @error="chapterImgFailed = new Set(chapterImgFailed).add(i)"
              />
              <span
                v-else class="chapter-ph"
                :style="{ '--ph-hue': placeholderHue(detail?.name || '') }"
              ><span>{{ fmtClock(ch.start_sec || 0) }}</span></span>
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
              <img v-if="c.poster_url" :src="c.poster_url" :alt="c.name" loading="lazy" />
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
