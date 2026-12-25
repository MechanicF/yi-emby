<script setup>
// 图片兜底链（0.6.2）：srcs 依次尝试，error 自动切下一档，
// 全部失败 emit fail 由父级渲染占位。分集封面/继续观看同根因：
// 无 tag 的 Primary URL 经图片代理 404，旧版无 @error 直接裂图。
import { ref, computed, watch, onBeforeUnmount, onMounted } from 'vue'

const props = defineProps({
  srcs: { type: Array, default: () => [] },
  alt: { type: String, default: '' },
  eager: { type: Boolean, default: false },
  // fade: 图片加载完成前透明占位（容器已定尺寸），完成再淡入，不溢出不跳动
  fade: { type: Boolean, default: false },
})
const emit = defineEmits(['fail', 'load'])
const stage = ref(0)
const retry = ref(0)
const candidates = computed(() => [...new Set((props.srcs || []).filter(Boolean))])
const src = computed(() => {
  const u = candidates.value[stage.value] || ''
  return u && retry.value ? `${u}${u.includes('?') ? '&' : '?'}r=${retry.value}` : u
})
// DS P2：父级内联数组每次渲染新引用，按内容比较才重置，
// 否则 stage 永远推不到下一候选、第一候选无限重试。
watch(candidates, (next, prev) => {
  if (JSON.stringify(next) !== JSON.stringify(prev)) { clearTimeout(retryTimer); retryTimer = null; stage.value = 0; retry.value = 0 }
})
const loaded = ref(false)
const imgEl = ref(null)
// 近视口才挂 src（横滚行原生 lazy 偶发不触发整排空白，beta.6 全查）：
// IO rootMargin 800 预取 + 700ms 兜底强制挂图，懒加载不能成不显示理由。
const nearView = ref(false)
let nearIO = null
let nearTimer = null
function armNear() {
  if (props.eager || !('IntersectionObserver' in window)) { nearView.value = true; return }
  nearTimer = setTimeout(() => { nearView.value = true }, 700)
  nearIO = new IntersectionObserver((es) => {
    if (es.some((e) => e.isIntersecting)) { nearView.value = true; nearIO?.disconnect(); nearIO = null }
  }, { rootMargin: '800px' })
  if (imgEl.value) nearIO.observe(imgEl.value)
  else nearView.value = true
}
watch(() => stage.value, () => { loaded.value = false })
// 缓存图可能在监听挂上前已 complete，load 事件不再发：挂载与
// src 变化后都核 complete，防 fade 透明层把已加载图藏住（详情封面）。
function checkComplete() {
  const el = imgEl.value
  if (!el?.complete) return
  if (el.naturalWidth > 0) loaded.value = true
  else if (nearView.value && el.getAttribute('src')) onError()
}
watch(src, () => { loaded.value = false; requestAnimationFrame(checkComplete) })
onMounted(() => { armNear(); checkComplete(); requestAnimationFrame(checkComplete) })
function onLoad(event) {
  loaded.value = true
  emit('load', event)
}
let retryTimer = null
onBeforeUnmount(() => { clearTimeout(retryTimer); clearTimeout(nearTimer); nearIO?.disconnect() })
function onError() {
  // 图片代理冷缓存/并发瞬断：同候选退避重试 3 次再切下一档，
  // 一次失败就永久占位是章节/演职员整排空白的常见成因（beta.6）。
  if (retry.value < 3) {
    const wait = [800, 2000, 4000][retry.value]
    retryTimer = setTimeout(() => { retry.value += 1 }, wait)
    return
  }
  if (stage.value < candidates.value.length - 1) { stage.value += 1; retry.value = 0 }
  else emit('fail') // 父级渲染占位
}
</script>

<template>
  <img
    v-if="src" ref="imgEl" decoding="async" :src="nearView ? src : undefined" :alt="alt" :loading="eager ? 'eager' : 'lazy'" :fetchpriority="eager ? 'high' : 'auto'"
    :class="{ 'img-fade': fade, 'img-loaded': loaded }"
    @error="onError" @load="onLoad"
  />
</template>
