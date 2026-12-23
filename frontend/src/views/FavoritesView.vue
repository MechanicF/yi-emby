<script setup>
import { vListAnimate } from '../utils/autoAnimate.js'
import { ref, onMounted } from 'vue'
import { api } from '../api/client.js'
import { useAppStore } from '../stores/app.js'
import { toast } from '../utils/toast.js'
const store = useAppStore()
const navigate = store.navigate
import { resetAccent } from '../utils/color.js'
import PosterCard from '../components/PosterCard.vue'
import SkeletonRow from '../components/SkeletonRow.vue'
import EmptyState from '../components/EmptyState.vue'

const loading = ref(true)
const error = ref('')
const items = ref([])

async function load() {
  loading.value = true
  error.value = ''
  try {
    items.value = await api.getFavorites()
    store.favoritesCount = items.value.length
  } catch (e) {
    error.value = e.message
    toast(e.message, 'error')
  } finally {
    loading.value = false
  }
}

onMounted(() => { resetAccent(); load() })
</script>

<template>
  <div class="page">
    <div class="page-head">
      <div style="flex:1;min-width:0">
        <div class="kicker">— 收藏</div>
        <h1>我的收藏</h1>
        <p class="sub">共 {{ items.length }} 部 · 与 Emby 收藏同步</p>
      </div>
      <button class="btn capsule" @click="load">刷新</button>
    </div>

    <SkeletonRow v-if="loading" grid :count="10" />
    <template v-else>
      <div v-if="error" class="error-box">
        <span style="flex:1">{{ error }}</span>
        <button class="btn small" @click="load">重试</button>
      </div>
      <EmptyState
        v-else-if="!items.length" title="还没有收藏"
        desc="在详情页点「收藏」，喜欢的电影和剧集会出现在这里。"
      >
        <button class="btn primary" @click="navigate('home')">去首页逛逛</button>
      </EmptyState>
      <div v-else v-list-animate class="grid">
        <PosterCard
          v-for="(it, i) in items" :key="it.id" :item="it"
          :index="Math.min(i, 18)"
          @open="navigate('detail', { itemId: it.id })"
        />
      </div>
    </template>
  </div>
</template>
