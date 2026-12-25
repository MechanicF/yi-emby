<script setup>
import { ref } from 'vue'
import PosterCard from './PosterCard.vue'

defineProps({
  title: { type: String, required: true },
  sub: { type: String, default: '' },
  items: { type: Array, default: () => [] },
  wide: { type: Boolean, default: false },
  cover: { type: Boolean, default: false }, // 继续观看封面优先透传
  notes: { type: Object, default: () => ({}) }, // `${server_id}:${id}` -> 标注
  moreLabel: { type: String, default: '' },
  anime4k: { type: String, default: '' },
  eagerCount: { type: Number, default: 0 }, // 首行前 N 张首屏优先
})
const emit = defineEmits(['open', 'more'])
const scroller = ref(null)
function scrollBy(dir) {
  scroller.value?.scrollBy({ left: dir * scroller.value.clientWidth * 0.8, behavior: matchMedia('(prefers-reduced-motion: reduce)').matches ? 'auto' : 'smooth' })
}
</script>

<template>
  <section v-if="items.length" class="row-section reveal">
    <div class="row-head">
      <h2>{{ title }}</h2>
      <span v-if="sub" class="row-sub">{{ sub }}</span>
      <span class="row-head-spacer" />
      <button v-if="moreLabel" class="more" @click="emit('more')">{{ moreLabel }} ›</button>
      <span class="row-arrows">
        <button title="向左滚动" aria-label="向左滚动" @click="scrollBy(-1)">‹</button>
        <button title="向右滚动" aria-label="向右滚动" @click="scrollBy(1)">›</button>
      </span>
    </div>
    <div ref="scroller" class="row-scroll" :class="{ dock: wide }">
      <PosterCard
        v-for="(it, i) in items" :key="`${it.server_id || ''}-${it.id}`" :item="it" :wide="wide"
        :cover="cover" :note="notes[`${it.server_id || ''}:${it.id}`] || ''"
        :index="i" :eager="i < eagerCount" :anime4k="it.is_anime ? anime4k : ''"
        @open="emit('open', $event)"
      />
    </div>
  </section>
</template>
