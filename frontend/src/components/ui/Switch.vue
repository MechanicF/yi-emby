<script setup>
// shadcn-vue Switch（Reka SwitchRoot/Thumb，键盘/aria 由 Reka 负责）
import { SwitchRoot, SwitchThumb } from 'reka-ui'
import { cn } from '../../lib/utils.js'

const props = defineProps({
  modelValue: { type: Boolean, default: false },
  disabled: { type: Boolean, default: false },
  class: { type: String, default: '' },
})
const emit = defineEmits(['update:modelValue'])
</script>

<template>
  <SwitchRoot
    data-slot="switch" :model-value="modelValue" :disabled="disabled"
    :class="cn('peer inline-flex h-6 w-11 shrink-0 cursor-pointer items-center rounded-full border border-input bg-secondary px-0.5 transition-colors data-[state=checked]:bg-primary data-[state=checked]:border-transparent focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-ring disabled:cursor-not-allowed disabled:opacity-55', props.class)"
    @update:modelValue="emit('update:modelValue', $event)"
  >
    <SwitchThumb
      class="pointer-events-none block size-5 rounded-full bg-card shadow transition-transform data-[state=checked]:translate-x-5"
    />
  </SwitchRoot>
</template>
