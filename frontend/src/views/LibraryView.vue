<script setup>
import { ref, watch, onMounted, onBeforeUnmount } from 'vue'
import { api } from '../api/client.js'
import { store, navigate, toast } from '../store.js'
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

watch(() => props.parentId, () => load(true))
watch(sort, () => load(true))

onMounted(() => {
  resetAccent()
  observer = new IntersectionObserver((entries) => {
    if (entries[0].isIntersecting && !loading.value && !loadingMore.value && items.value.length < total.value) {
      load(false)
    }
  }, { rootMargin: '600px' })
  load(true)
})
// The sentinel node is recreated whenever the loading state flips
// (sort change / reload), so re-observe the fresh node each time.
watch(sentinel, (el, old) => {
  if (old) observer?.unobserve(old)
  if (el) observer?.observe(el)
})
onBeforeUnmount(() => observer?.disconnect())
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
      <div v-else class="grid">
        <PosterCard
          v-for="(it, i) in items" :key="it.id" :item="it"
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
