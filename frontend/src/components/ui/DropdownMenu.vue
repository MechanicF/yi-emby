<script setup>
// shadcn-vue DropdownMenu（Reka）：trigger 插槽 + items 数据驱动。
// items: [{ key, label, desc?, checked?, disabled?, danger?, separator? }]
import {
  DropdownMenuRoot, DropdownMenuTrigger, DropdownMenuPortal,
  DropdownMenuContent, DropdownMenuItem, DropdownMenuSeparator,
} from 'reka-ui'
import { Check } from '@lucide/vue'
import { cn } from '../../lib/utils.js'

const props = defineProps({
  items: { type: Array, default: () => [] },
  align: { type: String, default: 'start' },
  class: { type: String, default: '' },
  label: { type: String, default: '' },
})
const emit = defineEmits(['select'])
</script>

<template>
  <DropdownMenuRoot>
    <DropdownMenuTrigger as-child>
      <slot name="trigger" />
    </DropdownMenuTrigger>
    <DropdownMenuPortal>
      <DropdownMenuContent
        :align="align" :side-offset="6" :aria-label="label || undefined"
        :class="cn('ui-pop-anim z-[200] min-w-56 overflow-hidden rounded-md border border-border bg-popover p-1 text-popover-foreground shadow-lg', props.class)"
      >
        <template v-for="it in items" :key="it.key">
          <DropdownMenuSeparator v-if="it.separator" class="-mx-1 my-1 h-px bg-border" />
          <DropdownMenuItem
            v-else :disabled="!!it.disabled"
            class="relative flex cursor-pointer items-center gap-2 rounded-sm px-2 py-1.5 text-sm outline-none select-none data-[highlighted]:bg-accent data-[highlighted]:text-accent-foreground data-[disabled]:pointer-events-none data-[disabled]:opacity-50"
            :class="it.danger ? 'text-destructive' : ''"
            @select="emit('select', it)"
          >
            <span class="flex min-w-0 flex-1 flex-col">
              <span class="truncate">{{ it.label }}</span>
              <span v-if="it.desc" class="truncate text-xs text-muted-foreground">{{ it.desc }}</span>
            </span>
            <Check v-if="it.checked" class="size-4 shrink-0" />
            <span v-else-if="it.badge" class="shrink-0 text-xs text-muted-foreground">{{ it.badge }}</span>
          </DropdownMenuItem>
        </template>
        <slot />
      </DropdownMenuContent>
    </DropdownMenuPortal>
  </DropdownMenuRoot>
</template>
