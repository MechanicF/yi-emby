<script setup>
// shadcn-vue Select（Reka SelectRoot 全家桶），对外收敛为
// options=[{value,label,disabled?}] + v-model，设置页一处定义全站复用。
// 浮层 Portal 到 body：不受资源卡 overflow 裁剪（旧原生 select 的问题）。
import {
  SelectRoot, SelectTrigger, SelectValue, SelectPortal, SelectContent,
  SelectViewport, SelectItem, SelectItemText, SelectItemIndicator,
  SelectScrollUpButton, SelectScrollDownButton,
} from 'reka-ui'
import { ChevronDown, Check, ChevronUp } from '@lucide/vue'
import { useAttrs } from 'vue'
import { cn } from '../../lib/utils.js'
defineOptions({ inheritAttrs: false })
const attrs = useAttrs()

const props = defineProps({
  modelValue: { type: [String, Number], default: '' },
  options: { type: Array, default: () => [] },
  placeholder: { type: String, default: '请选择' },
  disabled: { type: Boolean, default: false },
  class: { type: String, default: '' },
})
const emit = defineEmits(['update:modelValue'])
</script>

<template>
  <SelectRoot
    :model-value="modelValue" :disabled="disabled"
    @update:modelValue="emit('update:modelValue', $event)"
  >
    <SelectTrigger
      v-bind="attrs" data-slot="select-trigger"
      :class="cn('flex h-9 w-fit min-w-36 items-center justify-between gap-2 rounded-md border border-input bg-card px-3 py-2 text-sm whitespace-nowrap shadow-xs transition-colors hover:bg-accent focus-visible:outline-2 focus-visible:outline-offset-1 focus-visible:outline-ring disabled:cursor-not-allowed disabled:opacity-55 cursor-pointer [&_svg]:size-4 [&_svg]:shrink-0 [&_svg]:opacity-60', props.class)"
    >
      <SelectValue :placeholder="placeholder" />
      <ChevronDown />
    </SelectTrigger>
    <SelectPortal>
      <SelectContent
        position="popper" :side-offset="6"
        class="ui-pop-anim relative z-[200] max-h-72 min-w-36 overflow-hidden rounded-md border border-border bg-popover text-popover-foreground shadow-lg"
      >
        <SelectScrollUpButton class="flex cursor-default items-center justify-center py-1">
          <ChevronUp class="size-4" />
        </SelectScrollUpButton>
        <SelectViewport class="p-1">
          <SelectItem
            v-for="o in options" :key="o.value" :value="o.value"
            :disabled="!!o.disabled"
            class="relative flex w-full cursor-pointer items-center gap-2 rounded-sm py-1.5 pr-8 pl-2 text-sm outline-none select-none data-[highlighted]:bg-accent data-[highlighted]:text-accent-foreground data-[disabled]:pointer-events-none data-[disabled]:opacity-50"
          >
            <SelectItemText>{{ o.label }}</SelectItemText>
            <SelectItemIndicator class="absolute right-2 flex size-3.5 items-center justify-center">
              <Check class="size-4" />
            </SelectItemIndicator>
          </SelectItem>
        </SelectViewport>
        <SelectScrollDownButton class="flex cursor-default items-center justify-center py-1">
          <ChevronDown class="size-4" />
        </SelectScrollDownButton>
      </SelectContent>
    </SelectPortal>
  </SelectRoot>
</template>
