<script setup>
// 空状态：纯 CSS/SVG 爆米花线描（不用 Lottie 依赖，黄铜描边）。
defineProps({
  title: { type: String, default: '这里还是空的' },
  desc: { type: String, default: '' },
})
</script>

<template>
  <div class="empty-state">
    <svg class="popcorn" viewBox="0 0 120 110" aria-hidden="true">
      <g class="kernels">
        <circle cx="34" cy="30" r="13" />
        <circle cx="56" cy="20" r="15" />
        <circle cx="79" cy="27" r="13" />
        <circle cx="45" cy="38" r="12" />
        <circle cx="68" cy="38" r="12" />
      </g>
      <path class="bucket" d="M26 46 L94 46 L86 104 Q85 108 80 108 L40 108 Q35 108 34 104 Z" />
      <path class="stripe" d="M46 46 L50 108 L60 108 L58 46 Z" />
      <path class="stripe" d="M70 46 L66 108 L76 108 L80 46 Z" />
    </svg>
    <h2>{{ title }}</h2>
    <p v-if="desc">{{ desc }}</p>
    <div v-if="$slots.default" class="empty-actions"><slot /></div>
  </div>
</template>
