<script setup>
import { vListAnimate } from '../utils/autoAnimate.js'
// C 分类单独页（0.5.2 Simon 选）：分类成页卡片网格，顶栏不再横排分类。
import { ref, computed, onMounted } from 'vue'
import { api } from '../api/client.js'
import { useAppStore } from '../stores/app.js'
import { serverDisplayName } from '../utils/serverName.js'
const store = useAppStore()
const navigate = store.navigate
const activeServer = () => store.activeServer
import { placeholderHue } from '../utils/format.js'
import EmptyState from '../components/EmptyState.vue'
import FallbackImg from '../components/FallbackImg.vue'
import UiInput from '../components/ui/Input.vue'
import UiSelect from '../components/ui/Select.vue'

const sort = ref('server') // server | name | count
const query = ref('')
const loading = ref(false)
const imgFailed = ref(new Set())
const server = computed(() => activeServer())

const views = computed(() => {
  let list = [...store.views]
  const q = query.value.trim().toLowerCase()
  if (q) list = list.filter((v) => v.name.toLowerCase().includes(q))
  if (sort.value === 'name') list.sort((a, b) => a.name.localeCompare(b.name, 'zh'))
  else if (sort.value === 'count') list.sort((a, b) => (b.child_count || 0) - (a.child_count || 0))
  return list
})

onMounted(async () => {
  if (store.views.length) return
  loading.value = true
  try {
    const h = await api.getHome()
    store.views = h.views || []
    store.resumeCount = h.resume?.length ?? null
    store.favoritesCount = h.favorites?.length ?? null
  } catch { /* 空态兜底 */ } finally { loading.value = false }
})

function open(v) {
  navigate('library', { parentId: v.id, title: v.name, collectionType: v.collection_type || '' })
}
</script>

<template>
  <div class="page categories-page">
    <div class="cat-head">
      <h1 class="cat-title">媒体库</h1>
      <span class="cat-sub">
        {{ server ? serverDisplayName(server) : '' }} · {{ store.views.length }} 个分类
      </span>
      <span class="cat-spacer" />
      <UiInput v-model="query" class="w-52 rounded-full" type="text" placeholder="搜索分类…" aria-label="搜索分类" />
      <UiSelect v-model="sort" :options="[{value:'server',label:'按服务器顺序'},{value:'name',label:'按名称'},{value:'count',label:'按部数'}]" aria-label="分类排序" />
    </div>

    <div v-if="loading" class="cat-grid" aria-hidden="true">
      <div v-for="i in 12" :key="i" class="cat-card skeleton-card" />
    </div>
    <EmptyState
      v-else-if="!views.length"
      title="没有分类"
      :hint="query ? '换个关键词试试' : '当前服务器没有返回媒体库分类'"
    />
    <div v-else v-list-animate class="cat-grid">
      <button
        v-for="(v, i) in views" :key="v.id" class="cat-card"
        :style="{ '--i': Math.min(i, 18), '--ph-hue': placeholderHue(v.name) }"
        :title="v.name" @click="open(v)"
      >
        <span class="cat-cover">
          <FallbackImg v-if="(v.backdrop_url || v.poster_url) && !imgFailed.has(v.id)" :srcs="[v.backdrop_url, v.poster_url]" alt="" @fail="imgFailed = new Set(imgFailed).add(v.id)" />
          <span class="cat-name">{{ v.name }}</span>
        </span>
        <span class="cat-meta">
          <span>{{ v.child_count != null ? `${v.child_count.toLocaleString()} 部` : '—' }}</span>
          <span class="cat-enter">进入 ›</span>
        </span>
      </button>
    </div>
  </div>
</template>

<style scoped>
.cat-head { display: flex; align-items: baseline; gap: 14px; flex-wrap: wrap; margin-bottom: 22px; }
.cat-title { font-family: var(--serif); font-size: 34px; font-weight: 600; }
.cat-sub { color: var(--muted); font-size: 13px; }
.cat-spacer { flex: 1; }
.cat-search, .cat-sort {
  min-height: 38px; padding: 0 14px; border-radius: 999px;
  background: var(--surface); border: 1px solid var(--border-strong);
  font-size: 13.5px; color: var(--text);
}
.cat-grid {
  display: grid; gap: 18px;
  grid-template-columns: repeat(auto-fill, minmax(240px, 1fr));
}
.cat-card {
  text-align: left; border-radius: 16px; overflow: hidden;
  background: var(--surface); border: 1px solid var(--border);
  transition: transform 0.18s ease, border-color 0.18s ease, box-shadow 0.18s ease;
  animation: cat-in 0.4s ease both; animation-delay: calc(var(--i, 0) * 28ms);
}
.cat-card:hover {
  transform: translateY(-3px); border-color: var(--border-hover);
  box-shadow: var(--shadow-menu);
}
@keyframes cat-in { from { opacity: 0; transform: translateY(10px); } to { opacity: 1; } }
.cat-cover {
  position: relative; display: block; aspect-ratio: 16 / 8.2; overflow: hidden;
  background: linear-gradient(135deg,
    hsl(var(--ph-hue, 40) 32% 30%), hsl(calc(var(--ph-hue, 40) + 40) 28% 16%));
}
.cat-cover img {
  position: absolute; inset: 0; width: 100%; height: 100%;
  object-fit: cover; opacity: 0.85;
}
.cat-name {
  position: absolute; left: 18px; bottom: 14px; right: 14px;
  font-family: var(--serif); font-size: 20px; font-weight: 600; color: #fff;
  text-shadow: 0 2px 14px rgba(0,0,0,0.55);
  white-space: nowrap; overflow: hidden; text-overflow: ellipsis;
}
.cat-meta {
  display: flex; align-items: center; justify-content: space-between;
  padding: 12px 18px; color: var(--muted); font-size: 13px;
}
.cat-enter { color: var(--accent); font-weight: 600; }
.skeleton-card { aspect-ratio: 16 / 11; background: var(--surface-2); }
@media (prefers-reduced-motion: reduce) { .cat-card { animation: none; } }
</style>
