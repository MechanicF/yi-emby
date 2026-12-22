<script setup>
// 徽标系统：只渲染传入的真实字段徽标（utils/format.js 生成）。
defineProps({
  badges: { type: Array, default: () => [] }, // [{label, kind}]
  small: { type: Boolean, default: false },
})
</script>

<template>
  <span v-if="badges.length" class="badges" :class="{ small }">
    <span v-for="(b, i) in badges" :key="i" class="badge-x" :class="b.kind || 'plain'">{{ b.label }}</span>
  </span>
</template>
