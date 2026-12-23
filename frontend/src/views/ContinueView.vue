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
import { resumeCalibrationNote } from '../utils/ducklogResume.js'
import EmptyState from '../components/EmptyState.vue'

const loading = ref(true)
const error = ref('')
const items = ref([])
const removing = ref(null)
const calibration = ref({}) // item_id -> DuckLog 校准（0.6.19）

async function load() {
  loading.value = true
  error.value = ''
  try {
    items.value = await api.getResume()
    store.resumeCount = items.value.length
    loadCalibration()
  } catch (e) {
    error.value = e.message
    toast(e.message, 'error')
  } finally {
    loading.value = false
  }
}

// DuckLog 校准 overlay：异步拉，不阻塞列表；无记录/未登录静默无标注。
async function loadCalibration() {
  const eps = items.value
    .filter((it) => it.type === 'Episode' && it.series_id)
    .map((it) => ({
      id: it.id, series_id: it.series_id,
      season_number: it.season_number, episode_number: it.episode_number,
    }))
  if (!eps.length || typeof api.calibrateResume !== 'function') return
  try {
    const rows = await api.calibrateResume(eps)
    calibration.value = Object.fromEntries((rows || []).map((r) => [r.item_id, r]))
  } catch { calibration.value = {} }
}

async function remove(it) {
  if (removing.value) return
  removing.value = it.id
  try {
    await api.removeResume(it.id)
    items.value = items.value.filter((x) => x.id !== it.id)
    store.resumeCount = items.value.length
    toast('已移除观看记录')
  } catch (e) {
    toast(e.message, 'error')
  } finally {
    removing.value = null
  }
}

onMounted(() => { resetAccent(); load() })
</script>

<template>
  <div class="page">
    <div class="page-head">
      <div style="flex:1;min-width:0">
        <div class="kicker">— 继续观看</div>
        <h1>继续观看</h1>
        <p class="sub">共 {{ items.length }} 部 · 点卡片接着上次位置看</p>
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
        v-else-if="!items.length" title="没有在看的"
        desc="开始播放一部电影或剧集后，会出现在这里。"
      >
        <button class="btn primary" @click="navigate('home')">去首页逛逛</button>
      </EmptyState>
      <div v-else v-list-animate class="grid">
        <div v-for="(it, i) in items" :key="it.id" class="continue-cell">
          <PosterCard
            :item="it" :index="Math.min(i, 18)"
            @open="navigate('detail', { itemId: it.id })"
          />
          <p v-if="resumeCalibrationNote(calibration[it.id])" class="continue-calib">
            {{ resumeCalibrationNote(calibration[it.id]) }}
          </p>
          <button
            class="continue-remove" :disabled="removing === it.id"
            title="移除观看记录" aria-label="移除观看记录"
            @click.stop="remove(it)"
          >{{ removing === it.id ? '…' : '✕' }}</button>
        </div>
      </div>
    </template>
  </div>
</template>

<style scoped>
.continue-cell { position: relative; }
.continue-remove {
  position: absolute; top: 8px; right: 8px; z-index: 3;
  width: 28px; height: 28px; border-radius: 50%;
  border: 1px solid var(--border); background: var(--surface);
  color: var(--muted); cursor: pointer; font-size: 12px; line-height: 1;
  opacity: 0; transition: opacity .15s ease;
}
.continue-cell:hover .continue-remove,
.continue-remove:focus-visible { opacity: 1; }
.continue-remove:hover { color: #b3261e; }
</style>
