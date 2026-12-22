<script setup>
// 图片兜底链（0.6.2）：srcs 依次尝试，error 自动切下一档，
// 全部失败 emit fail 由父级渲染占位。分集封面/继续观看同根因：
// 无 tag 的 Primary URL 经图片代理 404，旧版无 @error 直接裂图。
import { ref, computed, watch } from 'vue'

const props = defineProps({
  srcs: { type: Array, default: () => [] },
  alt: { type: String, default: '' },
})
const emit = defineEmits(['fail', 'load'])
const stage = ref(0)
const candidates = computed(() => [...new Set((props.srcs || []).filter(Boolean))])
const src = computed(() => candidates.value[stage.value] || '')
watch(candidates, () => { stage.value = 0 })
function onError() {
  if (stage.value < candidates.value.length - 1) stage.value += 1
  else emit('fail')
}
</script>

<template>
  <img
    v-if="src" decoding="async" :src="src" :alt="alt" loading="lazy"
    @error="onError" @load="emit('load')"
  />
</template>
