<script setup>
// shadcn-vue Input：v-model 兼容 .number 修饰符（modelModifiers）
import { cn } from '../../lib/utils.js'

const props = defineProps({
  modelValue: { type: [String, Number], default: '' },
  modelModifiers: { type: Object, default: () => ({}) },
  class: { type: String, default: '' },
})
const emit = defineEmits(['update:modelValue'])
// IME 组合输入保护：组合期间不回写 modelValue，避免拼音中间态打断输入
let composing = false
function onInput(e) {
  if (composing) return
  let v = e.target.value
  if (props.modelModifiers.number) v = v === '' ? '' : Number(v)
  emit('update:modelValue', v)
}
</script>

<template>
  <input
    data-slot="input" :value="modelValue" @input="onInput"
    @compositionstart="composing = true"
    @compositionend="composing = false; onInput($event)"
    :class="cn('flex h-9 w-full min-w-0 rounded-md border border-input bg-card px-3 py-1 text-sm text-foreground shadow-xs transition-colors placeholder:text-muted-foreground focus-visible:outline-2 focus-visible:outline-offset-1 focus-visible:outline-ring disabled:cursor-not-allowed disabled:opacity-55', props.class)"
  />
</template>
