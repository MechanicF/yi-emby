<script setup>
import { ref, computed, watch, onMounted, onBeforeUnmount } from 'vue'
import { useVirtualizer } from '@tanstack/vue-virtual'
import { api } from '../api/client.js'
import { useAppStore } from '../stores/app.js'
import { toast } from '../utils/toast.js'
const store = useAppStore()
const navigate = store.navigate
import { resetAccent } from '../utils/color.js'
import PosterCard from '../components/PosterCard.vue'
import SkeletonRow from '../components/SkeletonRow.vue'
import EmptyState from '../components/EmptyState.vue'

const props = defineProps({
  parentId: { type: String, required: true },
  title: { type: String, default: '媒体库' },
  collectionType: { type: String, default: '' },
})

const PAGE = 60
const SORTS = [
  { v: 'name', label: '按名称' },
  { v: 'date', label: '最近入库' },
  { v: 'year', label: '按年份' },
  { v: 'rating', label: '按评分' },
]
const items = ref([])
const total = ref(0)
const sort = ref('name')
const loading = ref(true)
const loadingMore = ref(false)
const error = ref('')
const sentinel = ref(null)
let observer = null
let generation = 0

// ---- 虚拟网格（0.6.8 TanStack Virtual，只上媒体库网格）----
// feature flag：settings.library_virtual 关 = 回退老 .grid 全量渲染。
// 行虚拟化：每行 cols 张卡，行高估算 + measureElement 实测修正。
// 容器内不挂 AutoAnimate/reveal/content-visibility（行回收冲突）。
const virtualOn = computed(() => store.settings?.library_virtual !== false)
const gridWrap = ref(null)
const gridW = ref(1200)
const scrollMargin = ref(0)
let scrollEl = null
let resizeObs = null
const cols = computed(() => Math.max(1, Math.floor((gridW.value + 16) / 166)))
const cardW = computed(() => (gridW.value - (cols.value - 1) * 16) / cols.value)
// 行高估算（measureElement 实测修正）：卡 padding 20 + 边框 2 +
// 海报 (cardW-22)*1.5 + 元信息（标题 2 行 min-height 2.9em≈56 +
// 副标题一行 ≈18 + 上下 padding 12 ≈ 86）+ 行距 20。
const ROW_META_H = 106 // padding/边框/元信息合计
const ROW_GAP = 20
const rowH = computed(() => Math.round((cardW.value - 22) * 1.5 + ROW_META_H + ROW_GAP))
const rowCount = computed(() => Math.ceil(items.value.length / cols.value))
const rowVirtualizer = useVirtualizer(computed(() => ({
  count: virtualOn.value ? rowCount.value : 0,
  getScrollElement: () => scrollEl,
  estimateSize: () => rowH.value,
  overscan: 3,
  scrollMargin: scrollMargin.value,
  getItemKey: (i) => items.value[i * cols.value]?.id || `row-${i}`,
})))
const virtualRows = computed(() => rowVirtualizer.value.getVirtualItems())
const totalSize = computed(() => rowVirtualizer.value.getTotalSize())
function rowItems(rowIndex) {
  return items.value.slice(rowIndex * cols.value, rowIndex * cols.value + cols.value)
}
function measureRow(el) {
  if (el) rowVirtualizer.value.measureElement(el)
}
function syncGridMetrics() {
  if (!gridWrap.value || !scrollEl) return
  gridW.value = gridWrap.value.clientWidth || gridW.value
  const wr = gridWrap.value.getBoundingClientRect()
  const sr = scrollEl.getBoundingClientRect()
  scrollMargin.value = Math.max(0, Math.round(scrollEl.scrollTop + wr.top - sr.top))
}

async function load(reset) {
  const gen = ++generation
  if (reset) { loading.value = true; items.value = []; total.value = 0 }
  else loadingMore.value = true
  error.value = ''
  try {
    const res = await api.getItems({
      parentId: props.parentId,
      start: reset ? 0 : items.value.length,
      limit: PAGE,
      sort: sort.value,
      collectionType: props.collectionType || null,
    })
    if (gen !== generation) return
    items.value = reset ? res.items : [...items.value, ...res.items]
    total.value = res.total
  } catch (e) {
    if (gen === generation) { error.value = e.message; toast(e.message, 'error') }
  } finally {
    if (gen === generation) { loading.value = false; loadingMore.value = false }
  }
}

function openItem(item) {
  if (item.type === 'CollectionFolder' || item.type === 'Playlist')
    navigate('library', { parentId: item.id, title: item.name, collectionType: item.type === 'Playlist' ? 'Playlist' : (item.collection_type || '') })
  else navigate('detail', { itemId: item.id })
}

watch(() => props.parentId, () => { if (scrollEl) scrollEl.scrollTop = 0; load(true) })
watch(sort, () => { if (scrollEl) scrollEl.scrollTop = 0; load(true) })
watch(cols, () => rowVirtualizer.value.measure())
watch(virtualOn, () => { requestAnimationFrame(syncGridMetrics) })

onMounted(() => {
  resetAccent()
  scrollEl = document.querySelector('.main')
  if ('ResizeObserver' in window) {
    resizeObs = new ResizeObserver(() => syncGridMetrics())
    if (gridWrap.value) resizeObs.observe(gridWrap.value)
  }
  observer = new IntersectionObserver((entries) => {
    if (entries[0].isIntersecting && !loading.value && !loadingMore.value && items.value.length < total.value) {
      load(false)
    }
  }, { rootMargin: '600px' })
  load(true)
})
// The sentinel/wrap nodes are recreated whenever the loading state flips
// (sort change / reload), so re-observe the fresh nodes each time.
watch(gridWrap, (el, old) => {
  if (old) resizeObs?.unobserve(old)
  if (el) { resizeObs?.observe(el); syncGridMetrics() }
})
watch(sentinel, (el, old) => {
  if (old) observer?.unobserve(old)
  if (el) observer?.observe(el)
})
onBeforeUnmount(() => {
  observer?.disconnect()
  resizeObs?.disconnect()
})
</script>

<template>
  <div class="page">
    <div class="page-head">
      <div style="flex:1;min-width:0">
        <div class="kicker">— 媒体库</div>
        <h1 :title="title" style="white-space:nowrap;overflow:hidden;text-overflow:ellipsis">{{ title }}</h1>
        <p class="sub">共 {{ total }} 部</p>
      </div>
      <div class="seg-capsules" role="tablist" aria-label="排序方式">
        <button
          v-for="s in SORTS" :key="s.v" :class="{ on: sort === s.v }"
          role="tab" :aria-selected="sort === s.v"
          @click="sort = s.v"
        >{{ s.label }}</button>
      </div>
    </div>

    <SkeletonRow v-if="loading" grid :count="14" />
    <template v-else>
      <div v-if="error" class="error-box">
        <span style="flex:1">{{ error }}</span>
        <button class="btn small" @click="load(true)">重试</button>
      </div>
      <EmptyState
        v-else-if="!items.length" title="这个媒体库是空的"
        desc="等服务器扫描完成后回来看看。"
      />
      <!-- 虚拟网格：只渲染视口附近行（TanStack Virtual） -->
      <div
        v-else-if="virtualOn" ref="gridWrap" class="vgrid"
        data-virtual="on" :data-total-items="items.length"
        :style="{ height: totalSize + 'px' }"
      >
        <div
          v-for="row in virtualRows" :key="row.key"
          :ref="measureRow" :data-index="row.index" class="vgrid-row"
          :style="{
            transform: `translateY(${row.start - scrollMargin}px)`,
            gridTemplateColumns: `repeat(${cols}, 1fr)`,
          }"
        >
          <PosterCard
            v-for="(it, i) in rowItems(row.index)"
            :key="`${it.server_id || ''}-${it.id}`" :item="it"
            :index="Math.min(i, 18)" @open="openItem"
          />
        </div>
      </div>
      <!-- flag 关：老网格全量渲染（回退路径） -->
      <div v-else ref="gridWrap" class="grid" data-virtual="off" :data-total-items="items.length">
        <PosterCard
          v-for="(it, i) in items" :key="`${it.server_id || ''}-${it.id}`" :item="it"
          :index="Math.min(i, 18)" @open="openItem"
        />
      </div>
      <div ref="sentinel" style="height:8px" />
      <div v-if="loadingMore" class="spinner" style="margin:36px auto" />
      <p v-else-if="items.length && items.length >= total" class="list-end">
        — 已显示全部 {{ total }} 部 —
      </p>
    </template>
  </div>
</template>
