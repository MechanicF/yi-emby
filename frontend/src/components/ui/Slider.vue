<script setup>
// shadcn-vue Slider（Reka）：单值 v-model:number 对外，内部数组形态
import { computed } from 'vue'
import { SliderRoot, SliderTrack, SliderRange, SliderThumb } from 'reka-ui'
import { cn } from '../../lib/utils.js'

const props = defineProps({
  modelValue: { type: Number, default: 0 },
  min: { type: Number, default: 0 },
  max: { type: Number, default: 100 },
  step: { type: Number, default: 1 },
  disabled: { type: Boolean, default: false },
  class: { type: String, default: '' },
})
const emit = defineEmits(['update:modelValue'])
const arr = computed({
  get: () => [props.modelValue],
  set: (v) => emit('update:modelValue', v[0]),
})
</script>

<template>
  <SliderRoot
    v-model="arr" data-slot="slider" :min="min" :max="max" :step="step"
    :disabled="disabled"
    :class="cn('relative flex w-full touch-none items-center select-none data-[disabled]:opacity-55', props.class)"
  >
    <SliderTrack class="relative h-1.5 w-full grow overflow-hidden rounded-full bg-secondary border border-border">
      <SliderRange class="absolute h-full bg-primary" />
    </SliderTrack>
    <SliderThumb
      class="block size-4 shrink-0 cursor-pointer rounded-full border border-primary bg-card shadow transition-colors focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-ring disabled:pointer-events-none"
    />
  </SliderRoot>
</template>
