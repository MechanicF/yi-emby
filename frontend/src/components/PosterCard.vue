<script setup>
import { ref, computed, watch, onMounted, onBeforeUnmount } from 'vue'
import {
  displayTitle, displaySubtitle, itemBadges, remainingLabel, episodeShort,
  placeholderHue,
} from '../utils/format.js'
import { useAppStore } from '../stores/app.js'
const store = useAppStore()
const captureShared = store.captureShared
import Badges from './Badges.vue'
import { imageCached, rememberImage } from '../utils/imageCache.js'

const props = defineProps({
  item: { type: Object, required: true },
  wide: { type: Boolean, default: false }, // 16:9 thumb (episodes / resume)
  cover: { type: Boolean, default: false }, // 继续观看封面优先：剧照只作最后兜底
  note: { type: String, default: '' }, // DuckLog 校准等标注（副标题追加）
  index: { type: Number, default: 0 },
  anime4k: { type: String, default: '' }, // 已确认会应用的档位标签才传
  eager: { type: Boolean, default: false }, // 首屏图：立即加载+高优先级
})
const emit = defineEmits(['open'])
const rootEl = ref(null)
const imgLoaded = ref(false)
const imgFailed = ref(false)

// 图片候选链：主图（wide=backdrop / 窄=poster）失败自动切另一张，
// 都失败才占位。0.6.2：继续观看前几张 backdrop 经图片代理加载不出
// 时不再整卡空白。complete 竞态：浏览器缓存命中时 load 可能在
// Vue 绑定前完成，挂载后主动查 complete/naturalWidth。
const imgStage = ref(0)
const imgCandidates = computed(() => {
  // cover（继续观看）：宽卡 backdrop→剧集封面→剧照，窄卡剧集封面→
  // backdrop→剧照；统一封面优先，不再有剧照/封面混排。
  const chain = props.cover
    ? (props.wide
      ? [props.item.backdrop_url, props.item.cover_url, props.item.poster_url]
      : [props.item.cover_url, props.item.backdrop_url, props.item.poster_url])
    : (props.wide
      ? [props.item.backdrop_url, props.item.poster_url]
      : [props.item.poster_url, props.item.backdrop_url])
  return [...new Set(chain.filter(Boolean))]
})
const imgRetry = ref(0)
const img = computed(() => {
  const u = imgCandidates.value[imgStage.value] || ''
  // 失败重试一次带 r 参数绕开浏览器对 502 的缓存，imgproxy 侧自愈重拉
  return u && imgRetry.value ? `${u}${u.includes('?') ? '&' : '?'}r=${imgRetry.value}` : u
})
const showImg = computed(() => !!img.value && !imgFailed.value)
// 横滚懒加载（0.6.14）：非首屏卡进入视口附近（rootMargin 800px 预取一屏）
// 才挂 src，首页不再 56 张同时抢并发；eager 卡直接加载。
const nearView = ref(false)
let io = null
let nearTimer = null
function armObserver() {
  io?.disconnect(); io = null
  clearTimeout(nearTimer)
  if (props.eager || !('IntersectionObserver' in window)) { nearView.value = true; return }
  // IO 在横滚/虚拟容器里偶发不触发会整排封面空白（beta.4 继续观看）：
  // 700ms 兜底强制挂图，懒加载只是优化不能成为不显示的理由。
  nearTimer = setTimeout(() => { nearView.value = true }, 700)
  io = new IntersectionObserver((es) => {
    if (es.some((e) => e.isIntersecting)) { nearView.value = true; io?.disconnect(); io = null }
  }, { rootMargin: '800px' })
  if (rootEl.value) io.observe(rootEl.value)
  else nearView.value = true
}
onMounted(() => {
  armObserver()
  // 缓存图 load 可能早于监听：挂载后复核 complete，防骨架/透明层藏图
  setTimeout(() => {
    const el = rootEl.value?.querySelector('img')
    if (el?.complete && el.naturalWidth > 0) { imgLoaded.value = true; rememberImage(img.value) }
  }, 350)
})
// DS P2：nearView 是单向闩锁——切服/换 item 复用同一卡时必须重置并
// 重新观察，否则新服整排图绕过懒加载同时抢并发；eager 后变 true
// （首行数据补齐）也要立即加载。
watch(() => props.eager, (v) => { if (v) { nearView.value = true; io?.disconnect(); io = null } })
onBeforeUnmount(() => { io?.disconnect(); clearTimeout(retryTimer); clearTimeout(nearTimer) })
// 切服后同 id 不同服/同卡换图都必须重置（0.6.3）：只看 id 时
// imgFailed/imgStage 残留会让新服图片整卡空白。
watch(() => [props.item.server_id, props.item.id, props.item.poster_url, props.item.cover_url, props.item.backdrop_url],
  () => {
    clearTimeout(retryTimer); retryTimer = null // DS P2：旧图重试定时器不得串到新图
    imgStage.value = 0; imgRetry.value = 0; imgFailed.value = false; imgLoaded.value = imageCached(img.value)
    if (!props.eager && !imgLoaded.value) { nearView.value = false; armObserver() }
  })
watch(img, (u) => { imgLoaded.value = imageCached(u) }, { immediate: true })
let retryTimer = null
function onImgError() {
  if (imgRetry.value < 3) {
    // 原地退避重试 3 次（坏缓存自愈/代理冷缓存并发瞬断，beta.6）
    const wait = [800, 2000, 4000][imgRetry.value]
    retryTimer = setTimeout(() => { imgRetry.value += 1 }, wait)
    return
  }
  if (imgStage.value < imgCandidates.value.length - 1) {
    imgStage.value += 1
    imgRetry.value = 0
    imgLoaded.value = imageCached(img.value)
  } else {
    imgFailed.value = true // 占位（片名渐变卡）可见，不留空白/裂图
  }
}
function onImgRef(el) {
  if (el && el.complete && el.naturalWidth > 0 && !imgLoaded.value) {
    imgLoaded.value = true
    rememberImage(img.value)
  } else if (el && el.complete && el.naturalWidth === 0 && el.src && !imgFailed.value) {
    onImgError() // pre-attach 已失败，error 事件不会再来（DS P3 防双触发）
  }
}
const progress = computed(() =>
  props.item.progress_pct != null ? Math.min(100, Math.max(0, props.item.progress_pct)) : null)
const badges = computed(() => itemBadges(props.item, { anime4k: props.anime4k, compact: true }))
const title = computed(() => displayTitle(props.item))
const wideSub = computed(() => {
  const parts = []
  if (props.note) parts.push(props.note)
  if (props.item.type === 'Episode') parts.push(episodeShort(props.item))
  const left = remainingLabel(props.item)
  if (left) parts.push(left)
  else if (props.item.runtime_min) parts.push(`${props.item.runtime_min} 分钟`)
  return parts.filter(Boolean).join(' · ')
})
const remaining = computed(() => remainingLabel(props.item))
const metaSub = computed(() =>
  props.wide ? wideSub.value : [props.note, displaySubtitle(props.item)].filter(Boolean).join(' · '))
const phStyle = computed(() => ({ '--ph-hue': placeholderHue(title.value) }))
const phSub = computed(() =>
  [props.item.year, '暂无海报'].filter(Boolean).join(' · '))

function open() {
  // 共享元素飞入详情：先捕获海报几何，父级再导航。
  if (props.item.type !== 'CollectionFolder') captureShared(props.item, rootEl.value)
  emit('open', props.item)
}
</script>

<template>
  <div
    ref="rootEl" class="poster-card" :class="{ wide }" :style="{ '--i': index }"
    role="button" tabindex="0" :aria-label="title" :title="title"
    @click="open" @keydown.enter.prevent="open" @keydown.space.prevent="open"
  >
    <div class="poster">
      <!-- 缺图/坏图：低饱和渐变 + 衬线片名 + 细框占位，绝不黑卡 -->
      <div v-if="!showImg" class="poster-ph poster-empty" :style="phStyle">
        <div class="ph-title">{{ title }}</div>
        <div class="ph-sub">{{ phSub }}</div>
      </div>
      <div v-else-if="!imgLoaded || !nearView" class="poster-ph skel" />
      <img decoding="async"
        v-if="showImg && nearView" :key="img" :ref="onImgRef" :src="img" :alt="item.name"
        :loading="eager ? 'eager' : 'lazy'" :fetchpriority="eager ? 'high' : 'auto'"
        :class="{ loaded: imgLoaded }"
        @load="imgLoaded = true; rememberImage(img)" @error="onImgError"
      />
      <div class="poster-top">
        <Badges :badges="badges" small />
        <span class="poster-flags">
          <span v-if="item.is_favorite" class="flag fav" title="已收藏">♥</span>
          <span v-if="item.played" class="flag played" title="已看">✓ 已看</span>
          <span v-if="item.server_name" class="flag server" :title="`来源：${item.server_name}`">{{ item.server_name }}</span>
        </span>
      </div>
      <template v-if="wide">
        <div v-if="showImg" class="poster-overlay">
          <div class="t" :title="title">{{ title }}</div>
          <div v-if="wideSub" class="s">{{ wideSub }}</div>
        </div>
        <span v-else-if="remaining" class="poster-remaining">{{ remaining }}</span>
      </template>
      <div v-else class="play-hint" aria-hidden="true"><span>▶</span></div>
      <div v-if="progress != null" class="progress"><i :style="{ width: progress + '%' }" /></div>
    </div>
    <div class="poster-meta">
      <div class="t" :title="title">{{ title }}</div>
      <div class="s" :title="metaSub">{{ metaSub }}</div>
    </div>
  </div>
</template>
