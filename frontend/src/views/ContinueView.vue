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
import { dedupeResume, calibrationKey } from '../utils/resumeAggregate.js'
import EmptyState from '../components/EmptyState.vue'

const loading = ref(true)
const error = ref('')
const items = ref([])
const removing = ref(null)
const calibration = ref({}) // `${server_id}:${item_id}` -> DuckLog 校准
const warnings = ref([]) // 聚合单服失败/超时标注

async function load() {
  loading.value = true
  error.value = ''
  try {
    // 多服聚合（beta.4）：去重保留最近播放、跨服借封面、来源标注；
    // 单服失败只标注不整页报错。聚合接口异常退单服列表。
    try {
      const res = await api.getResumeAll()
      const list = Array.isArray(res) ? res : (res?.items || [])
      warnings.value = Array.isArray(res) ? [] : (res?.warnings || [])
      items.value = dedupeResume(list)
    } catch {
      warnings.value = []
      items.value = await api.getResume()
    }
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
      id: it.id, server_id: it.server_id || null, series_id: it.series_id,
      season_number: it.season_number, episode_number: it.episode_number,
    }))
  if (!eps.length || typeof api.calibrateResume !== 'function') return
  try {
    const rows = await api.calibrateResume(eps)
    calibration.value = Object.fromEntries((rows || []).map((r) => [calibrationKey(r.server_id, r.item_id), r]))
  } catch { calibration.value = {} }
}

async function remove(it) {
  if (removing.value) return
  removing.value = it.id
  try {
    await api.removeResume(it.id, it.server_id || null)
    items.value = items.value.filter((x) => !(x.id === it.id && x.server_id === it.server_id))
    store.resumeCount = items.value.length
    toast('已移除观看记录')
  } catch (e) {
    toast(e.message, 'error')
  } finally {
    removing.value = null
  }
}

async function open(it) {
  try {
    if (it.server_id && store.activeServer?.id !== it.server_id) {
      await api.setActiveServer(it.server_id)
      store.markActiveServer(it.server_id)
    }
  } catch (e) { toast(e?.message || '切换服务器失败', 'error'); return }
  navigate('detail', { itemId: it.id })
}

onMounted(() => { resetAccent(); load() })
</script>

<template>
  <div class="page">
    <div class="page-head">
      <div style="flex:1;min-width:0">
        <div class="kicker">— 继续观看</div>
        <h1>继续观看</h1>
        <p class="sub">共 {{ items.length }} 部 · 点卡片接着上次位置看<template v-if="warnings.length"> · {{ warnings.join('；') }}</template></p>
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
        <div v-for="(it, i) in items" :key="`${it.server_id || ''}-${it.id}`" class="continue-cell">
          <PosterCard
            :item="it" :index="Math.min(i, 18)" cover :eager="i < 12"
            @open="open(it)"
          />
          <p v-if="resumeCalibrationNote(calibration[calibrationKey(it.server_id, it.id)])" class="continue-calib">
            {{ resumeCalibrationNote(calibration[calibrationKey(it.server_id, it.id)]) }}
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
