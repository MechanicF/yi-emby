<script setup>
import { vListAnimate } from '../utils/autoAnimate.js'
import { ref, computed, watch, onMounted } from 'vue'
import { api } from '../api/client.js'
import { useAppStore } from '../stores/app.js'
import { toast } from '../utils/toast.js'
import { serverDisplayName } from '../utils/serverName.js'
import { aggregateSearchItems, searchDedupeKey } from '../utils/searchAggregate.js'
const store = useAppStore()
const navigate = store.navigate
const activeServer = () => store.activeServer
import { resetAccent } from '../utils/color.js'
import PosterCard from '../components/PosterCard.vue'
import SkeletonRow from '../components/SkeletonRow.vue'
import EmptyState from '../components/EmptyState.vue'

const props = defineProps({ initialQuery: { type: String, default: '' } })
const query = ref(props.initialQuery || '')
const groups = ref([])
const searched = ref(false)
const inputEl = ref(null)
let timer = null
let generation = 0
const anyLoading = computed(() => groups.value.some((g) => g.status === 'loading'))
// 跨服去重按服务器顺序（当前服优先）确定性计算，不按网络返回先后抢结果；
// 单集先在服内按剧集折叠，再跨服去重。
const displayGroups = computed(() => {
  // 不再跨服隐藏重复结果（beta.6 搜索漏服）：同资源多服都有时
  // 后到服整组被去重吞掉，看着像漏查一台。改为标注重复，
  // 每台服结果完整保留，点哪台进哪台，详情里再选版本。
  const seen = new Set()
  return groups.value.map((g) => {
    const items = g.items.map((it) => {
      const key = searchDedupeKey(it)
      const dup = seen.has(key)
      seen.add(key)
      return dup ? { ...it, _dupOtherServer: true } : it
    })
    return { ...g, items }
  })
})
const totalCount = computed(() => displayGroups.value.reduce((n, g) => n + g.items.length, 0))

async function runSearch(q) {
  const gen = ++generation
  searched.value = true
  // 每次搜索刷新服务器列表：store 里可能是旧列表，新加/刚登录的
  // 服务器不在里面就会漏查（beta.6）。
  let servers = store.servers || []
  try {
    const fresh = await api.listServers()
    if (Array.isArray(fresh) && fresh.length) { servers = fresh; store.servers = fresh }
  } catch { /* 刷新失败用现有列表继续，不整页挂 */ }
  if (gen !== generation) return
  const activeId = activeServer()?.id
  const ordered = [...servers].sort((a, b) => (b.id === activeId) - (a.id === activeId))
  groups.value = ordered.map((server) => ({ server, status: 'loading', items: [], error: '' }))
  await Promise.all(ordered.map(async (server, idx) => {
    try {
      const res = await api.searchServer(server.id, q)
      if (gen !== generation) return
      groups.value[idx] = { server, status: 'done', items: aggregateSearchItems(res || []), error: '' }
    } catch (e) {
      if (gen !== generation) return
      groups.value[idx] = { server, status: 'error', items: [], error: e?.message || '搜索失败' }
    }
  }))
}
function onInput() {
  clearTimeout(timer)
  const q = query.value.trim()
  if (!q) { generation++; groups.value = []; searched.value = false; return }
  timer = setTimeout(() => runSearch(q), 320)
}
function submitNow() { clearTimeout(timer); const q = query.value.trim(); if (q) runSearch(q) }
function clearQuery() { query.value = ''; onInput(); inputEl.value?.focus() }
async function openResult(group, item) {
  const sid = item.server_id || group.server.id
  if (sid && activeServer()?.id !== sid) {
    try {
      await api.setActiveServer(sid)
      store.markActiveServer(sid)
      store.invalidateServerScoped({ bumpEpoch: true, clearHomeCache: true })
      toast(`已切换到 ${serverDisplayName(group.server)}`)
    } catch (e) { toast(e?.message || '切换服务器失败', 'error'); return }
  }
  navigate('detail', { itemId: item.id })
}
watch(() => props.initialQuery, (q) => { if (q && q !== query.value) { query.value = q; submitNow() } })
onMounted(() => { resetAccent(); if (query.value.trim()) submitNow(); else inputEl.value?.focus() })
</script>

<template>
  <div class="page">
    <div class="kicker">— 搜索全部服务器</div>
    <h1 style="margin-bottom:24px">想看什么？</h1>
    <form class="search-box glass" @submit.prevent="submitNow">
      <span class="ico">⌕</span>
      <input ref="inputEl" v-model="query" type="text" placeholder="在所有已添加服务器中搜索…"
        aria-label="在所有已添加服务器中搜索" @input="onInput" @keydown.esc="clearQuery" />
      <button v-if="query" type="button" class="btn small capsule" @click="clearQuery">清除</button>
    </form>
    <EmptyState v-if="!searched" title="在全部服务器中搜索"
      desc="输入片名，并行搜索所有已添加的服务器，结果按服务器分组，单集按剧集折叠并去重显示。" />
    <template v-else>
      <p class="sub" style="margin-bottom:16px">找到 {{ totalCount }} 个结果{{ anyLoading ? '，其余服务器搜索中…' : '' }}</p>
      <section v-for="g in displayGroups" :key="g.server.id" class="search-group">
        <div class="search-group-head">
          <h3>{{ serverDisplayName(g.server) }}</h3>
          <span v-if="g.server.active" class="sg-active">当前服务器</span>
          <span v-if="g.status === 'loading'" class="sg-loading">搜索中…</span>
          <span v-else-if="g.status === 'error'" class="sg-err">{{ g.error }}</span>
          <span v-else class="sg-count">{{ g.items.length }} 个结果</span>
        </div>
        <SkeletonRow v-if="g.status === 'loading'" grid :count="5" />
        <div v-else-if="g.items.length" v-list-animate class="grid">
          <PosterCard v-for="(it, i) in g.items" :key="it.id" :item="it" :index="Math.min(i, 18)" :note="it._dupOtherServer ? '其他服务器也有' : (it.matched_episode_count ? `命中 ${it.matched_episode_count} 集` : '')" @open="openResult(g, it)" />
        </div>
        <p v-else-if="g.status === 'done'" class="sub">该服务器无结果</p>
      </section>
      <EmptyState v-if="!anyLoading && searched && totalCount === 0"
        :title="`没找到「${query}」`" desc="换个关键词试试，或确认内容已入库。" />
    </template>
  </div>
</template>
