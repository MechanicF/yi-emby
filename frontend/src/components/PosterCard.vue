<script setup>
import { ref, computed, watch } from 'vue'
import {
  displayTitle, displaySubtitle, itemBadges, remainingLabel, episodeShort,
  placeholderHue,
} from '../utils/format.js'
import { captureShared } from '../store.js'
import Badges from './Badges.vue'
import { imageCached, rememberImage } from '../utils/imageCache.js'

const props = defineProps({
  item: { type: Object, required: true },
  wide: { type: Boolean, default: false }, // 16:9 thumb (episodes / resume)
  index: { type: Number, default: 0 },
  anime4k: { type: String, default: '' }, // 已确认会应用的档位标签才传
})
const emit = defineEmits(['open'])
const rootEl = ref(null)
const imgLoaded = ref(false)
const imgFailed = ref(false)

const img = computed(() =>
  props.wide ? props.item.backdrop_url || props.item.poster_url : props.item.poster_url || props.item.backdrop_url)
const showImg = computed(() => !!img.value && !imgFailed.value)
watch(img, (u) => { imgLoaded.value = imageCached(u); imgFailed.value = false }, { immediate: true })
const progress = computed(() =>
  props.item.progress_pct != null ? Math.min(100, Math.max(0, props.item.progress_pct)) : null)
const badges = computed(() => itemBadges(props.item, { anime4k: props.anime4k, compact: true }))
const title = computed(() => displayTitle(props.item))
const wideSub = computed(() => {
  const parts = []
  if (props.item.type === 'Episode') parts.push(episodeShort(props.item))
  const left = remainingLabel(props.item)
  if (left) parts.push(left)
  else if (props.item.runtime_min) parts.push(`${props.item.runtime_min} 分钟`)
  return parts.filter(Boolean).join(' · ')
})
const remaining = computed(() => remainingLabel(props.item))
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
    ref="rootEl" class="poster-card" :class="{ wide }"
    role="button" tabindex="0" :aria-label="title" :title="title"
    @click="open" @keydown.enter.prevent="open" @keydown.space.prevent="open"
  >
    <div class="poster">
      <!-- 缺图/坏图：低饱和渐变 + 衬线片名 + 细框占位，绝不黑卡 -->
      <div v-if="!showImg" class="poster-ph poster-empty" :style="phStyle">
        <div class="ph-title">{{ title }}</div>
        <div class="ph-sub">{{ phSub }}</div>
      </div>
      <div v-else-if="!imgLoaded" class="poster-ph skel" />
      <img decoding="async"
        v-if="showImg" :src="img" :alt="item.name" loading="lazy"
        :class="{ loaded: imgLoaded }"
        @load="imgLoaded = true; rememberImage(img)" @error="imgFailed = true"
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
      <div class="s" :title="wide ? wideSub : displaySubtitle(item)">
        {{ wide ? wideSub : displaySubtitle(item) }}
      </div>
    </div>
  </div>
</template>
