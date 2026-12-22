<script setup>
// 骨架 shimmer 错峰：--i 控制动画延迟。
defineProps({
  title: { type: String, default: '' },
  count: { type: Number, default: 6 },
  wide: { type: Boolean, default: false },
  grid: { type: Boolean, default: false },
})
</script>

<template>
  <section class="row-section" aria-hidden="true">
    <div v-if="title" class="row-head"><h2>{{ title }}</h2></div>
    <div :class="grid ? 'grid' : 'row-scroll'">
      <div v-for="i in count" :key="i" class="poster-card" :class="{ wide }" :style="{ '--i': i - 1 }">
        <div class="poster skel" />
        <div class="skel-line" style="width:72%" />
        <div class="skel-line" style="width:44%" />
      </div>
    </div>
  </section>
</template>
