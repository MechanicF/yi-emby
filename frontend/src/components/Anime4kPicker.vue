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
  { label: '通用修复', hint: '多数动画通用 · A', vs: ['a-fast', 'a-hq'] },
  { label: '柔和修复', hint: '柔和线条 / 720p · B', vs: ['b-fast', 'b-hq'] },
  { label: '降噪超分', hint: '低清先降噪再超分 · C', vs: ['c-fast', 'c-hq'] },
  { label: '双段强修复', hint: '双段修复，感知最强 · A+A', vs: ['aa-fast', 'aa-hq'] },
  { label: '双段柔和', hint: '双段柔和修复 · B+B', vs: ['bb-fast', 'bb-hq'] },
  { label: '降噪修复', hint: '降噪 + 修复 · C+A', vs: ['ca-fast', 'ca-hq'] },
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
      <span class="a4k-group"><b>{{ g.label }}</b><small>{{ g.hint }}</small></span>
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
        <span class="a4k-switch-label">线条修复<small>Restore · 修复压缩糊掉的线条</small></span>
        <span class="a4k-pill" aria-hidden="true"><i /></span>
      </button>
      <button
        v-if="enhance !== null" type="button" class="a4k-switch"
        :class="{ on: enhance }" :aria-pressed="enhance"
        @click="emit('update:enhance', !enhance)"
      >
        <span class="a4k-switch-label">线条增强<small>Darken+Thin · 线条加深变细</small></span>
        <span class="a4k-pill" aria-hidden="true"><i /></span>
      </button>
    </div>
    <p class="a4k-notes">
      快速 = 性能优先，高质量 = 画质优先（更吃显卡）；双段连跑两遍，效果最强也最吃性能。
      1080p 只做线条修复不放大，4K 自动关闭。真人影视建议关闭。
    </p>
  </div>
</template>
