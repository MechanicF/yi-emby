<script>
import { ref } from 'vue'

// 全局同时只展开一个轨道下拉（音轨/主字幕/副字幕互斥）
const activeUid = ref(null)
let uidSeq = 0
</script>

<script setup>
// 紧凑轨道下拉：选中行 = 名称单行截断 + 语言/编码徽标 + 箭头；
// 展开为面板内嵌列表（不浮层，避免被资源卡 overflow 裁剪），
// 每行同样截断，title tooltip 显示原始全名。超长音轨名不再撑乱面板。
import { computed, ref as vueRef, onMounted, onBeforeUnmount } from 'vue'
import { trackParts } from '../utils/format.js'

const props = defineProps({
  modelValue: { type: Number, default: null },
  tracks: { type: Array, default: () => [] },
  fallback: { type: String, default: '轨道' },
  allowOff: { type: Boolean, default: false },
  offLabel: { type: String, default: '关闭' },
  qa: { type: String, default: '' },
})
const emit = defineEmits(['update:modelValue'])

const uid = ++uidSeq
const rootEl = vueRef(null)
const open = computed(() => activeUid.value === uid)

const options = computed(() => [
  ...(props.allowOff
    ? [{ index: -1, name: props.offLabel, badges: [], full: props.offLabel }]
    : []),
  ...props.tracks.map((tr) => ({ index: tr.index, ...trackParts(tr, props.fallback) })),
])
const selected = computed(() =>
  options.value.find((o) => o.index === props.modelValue) || options.value[0] || null)

const btnEl = vueRef(null)
function toggle() { activeUid.value = open.value ? null : uid }
function close(refocus = false) {
  activeUid.value = null
  if (refocus) btnEl.value?.focus()
}
// 全键盘可达：↑/↓ 在选项间移动，Home/End 首尾，Esc 关闭并回焦
function onListKey(e) {
  const opts = [...(rootEl.value?.querySelectorAll('.ts-opt') || [])]
  if (!opts.length) return
  const i = opts.indexOf(document.activeElement)
  if (e.key === 'ArrowDown') { e.preventDefault(); opts[Math.min(i + 1, opts.length - 1)]?.focus() }
  else if (e.key === 'ArrowUp') { e.preventDefault(); opts[Math.max(i - 1, 0)]?.focus() }
  else if (e.key === 'Home') { e.preventDefault(); opts[0]?.focus() }
  else if (e.key === 'End') { e.preventDefault(); opts[opts.length - 1]?.focus() }
}
function pick(o) {
  emit('update:modelValue', o.index)
  activeUid.value = null
}
function onDocClick(e) {
  if (open.value && rootEl.value && !rootEl.value.contains(e.target)) activeUid.value = null
}
onMounted(() => document.addEventListener('click', onDocClick))
onBeforeUnmount(() => {
  document.removeEventListener('click', onDocClick)
  if (open.value) activeUid.value = null
})
</script>

<template>
  <div ref="rootEl" class="track-select" :class="{ open }" @keydown.esc="close(true)" @keydown="onListKey">
    <button
      ref="btnEl" type="button" class="ts-btn" :data-qa="qa || undefined"
      :aria-label="`${fallback}：${selected?.full || '无'}`"
      :title="selected?.full" aria-haspopup="listbox" :aria-expanded="open"
      @click="toggle"
    >
      <span class="ts-name">{{ selected?.name || '无' }}</span>
      <span v-if="selected?.badges?.length" class="ts-badges">
        <i v-for="b in selected.badges" :key="b">{{ b }}</i>
      </span>
      <span class="ts-chev" aria-hidden="true">▾</span>
    </button>
    <div v-if="open" class="ts-list" role="listbox">
      <button
        v-for="o in options" :key="o.index" type="button" class="ts-opt"
        :class="{ on: o.index === modelValue }" :title="o.full"
        role="option" :aria-selected="o.index === modelValue"
        @click="pick(o)"
      >
        <span class="ts-check" aria-hidden="true">{{ o.index === modelValue ? '✓' : '' }}</span>
        <span class="ts-name">{{ o.name }}</span>
        <span v-if="o.badges.length" class="ts-badges">
          <i v-for="b in o.badges" :key="b">{{ b }}</i>
        </span>
      </button>
    </div>
  </div>
</template>
