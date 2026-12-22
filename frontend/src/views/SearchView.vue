<script setup>
import { ref, watch, onMounted } from 'vue'
import { api } from '../api/client.js'
import { navigate, toast } from '../store.js'
import { resetAccent } from '../utils/color.js'
import PosterCard from '../components/PosterCard.vue'
import SkeletonRow from '../components/SkeletonRow.vue'
import EmptyState from '../components/EmptyState.vue'

const props = defineProps({ initialQuery: { type: String, default: '' } })

const query = ref(props.initialQuery || '')
const results = ref([])
const searching = ref(false)
const searched = ref(false)
const inputEl = ref(null)
let timer = null
let generation = 0

async function runSearch(q) {
  const gen = ++generation
  searching.value = true
  try {
    const res = await api.searchItems(q)
    if (gen !== generation) return
    results.value = res
    searched.value = true
  } catch (e) {
    if (gen === generation) toast(e.message, 'error')
  } finally {
    if (gen === generation) searching.value = false
  }
}

function onInput() {
  clearTimeout(timer)
  const q = query.value.trim()
  if (!q) { generation++; results.value = []; searched.value = false; searching.value = false; return }
  searching.value = true
  timer = setTimeout(() => runSearch(q), 320)
}
function submitNow() {
  clearTimeout(timer)
  const q = query.value.trim()
  if (q) runSearch(q)
}
function clearQuery() {
  query.value = ''
  onInput()
  inputEl.value?.focus()
}

// 首页搜索框带 query 进来（或已在搜索页时再次带入）
watch(() => props.initialQuery, (q) => {
  if (q && q !== query.value) {
    query.value = q
    submitNow()
  }
})

onMounted(() => {
  resetAccent()
  if (query.value.trim()) submitNow()
  else inputEl.value?.focus()
})
</script>

<template>
  <div class="page">
    <div class="kicker">— 搜索</div>
    <h1 style="margin-bottom:20px">想看什么？</h1>
    <form class="search-box glass" @submit.prevent="submitNow">
      <span class="ico">⌕</span>
      <input
        ref="inputEl" v-model="query" type="text" placeholder="搜索电影、剧集、动漫…"
        aria-label="搜索电影、剧集、动漫"
        @input="onInput" @keydown.esc="clearQuery"
      />
      <button v-if="query" type="button" class="btn small capsule" @click="clearQuery">清除</button>
    </form>

    <SkeletonRow v-if="searching" grid :count="10" />
    <EmptyState
      v-else-if="searched && !results.length"
      :title="`没找到「${query}」`" desc="换个关键词试试，或确认内容已入库。"
    />
    <EmptyState
      v-else-if="!searched" title="在全部媒体库中搜索"
      desc="输入片名即可在当前服务器的全部媒体库中搜索。"
    />
    <template v-else>
      <p class="sub" style="margin-bottom:18px">找到 {{ results.length }} 个结果</p>
      <div class="grid">
        <PosterCard
          v-for="(it, i) in results" :key="it.id" :item="it"
          :index="Math.min(i, 18)"
          @open="navigate('detail', { itemId: it.id })"
        />
      </div>
    </template>
  </div>
</template>
