<script setup>
// Anime4K 分组选择器（0.5.7）：A/B/C/双段分组网格对齐，
// Restore/增强开关单独一行。详情预选/播放菜单/设置默认共用。
import { ANIME4K_OPTIONS, normalizeAnime4k } from '../utils/format.js'

const props = defineProps({
  modelValue: { type: String, default: 'off' },
  showAuto: { type: Boolean, default: false },
  restore: { type: Boolean, default: null },
  enhance: { type: Boolean, default: null },
})
const emit = defineEmits(['update:modelValue', 'update:restore', 'update:enhance'])

const byV = Object.fromEntries(ANIME4K_OPTIONS.map((a) => [a.v, a]))
const GROUPS = [
  { label: 'A', hint: '多数动画', vs: ['a-fast', 'a-hq'] },
  { label: 'B', hint: '柔和线条', vs: ['b-fast', 'b-hq'] },
  { label: 'C', hint: '低清降噪', vs: ['c-fast', 'c-hq'] },
  { label: 'A+A', hint: '双段修复，感知最强', vs: ['aa-fast', 'aa-hq'] },
  { label: 'B+B', hint: '双段柔和修复', vs: ['bb-fast', 'bb-hq'] },
  { label: 'C+A', hint: '降噪+修复', vs: ['ca-fast', 'ca-hq'] },
]
const cur = () => normalizeAnime4k(props.modelValue)
const pick = (v) => emit('update:modelValue', v)
</script>

<template>
  <div class="a4k-picker">
    <div class="a4k-row a4k-basic">
      <span class="a4k-group">基础</span>
      <button
        v-if="showAuto" type="button" class="a4k-btn"
        :class="{ on: cur() === 'auto' }" :aria-pressed="cur() === 'auto'"
        title="按设置档位，动漫开启、真人关闭" @click="pick('auto')"
      >自动</button>
      <button
        type="button" class="a4k-btn" :class="{ 'span-2': !showAuto, on: cur() === 'off' }"
        :aria-pressed="cur() === 'off'" title="原始画面" @click="pick('off')"
      >关闭</button>
    </div>
    <div v-for="g in GROUPS" :key="g.label" class="a4k-row">
      <span class="a4k-group" :title="g.hint">{{ g.label }}</span>
      <button
        v-for="v in g.vs" :key="v" type="button" class="a4k-btn"
        :class="{ on: cur() === v }" :aria-pressed="cur() === v"
        :title="`${byV[v].label} · ${byV[v].desc}`" @click="pick(v)"
      >
        {{ byV[v].label.split(' · ')[1] }}
      </button>
    </div>
    <div v-if="restore !== null || enhance !== null" class="a4k-switches">
      <button
        v-if="restore !== null" type="button" class="a4k-switch"
        :class="{ on: restore }" :aria-pressed="restore"
        @click="emit('update:restore', !restore)"
      >
        <span class="a4k-switch-label">Restore<small>线条修复</small></span>
        <span class="a4k-pill" aria-hidden="true"><i /></span>
      </button>
      <button
        v-if="enhance !== null" type="button" class="a4k-switch"
        :class="{ on: enhance }" :aria-pressed="enhance"
        @click="emit('update:enhance', !enhance)"
      >
        <span class="a4k-switch-label">增强<small>Darken+Thin</small></span>
        <span class="a4k-pill" aria-hidden="true"><i /></span>
      </button>
    </div>
  </div>
</template>
