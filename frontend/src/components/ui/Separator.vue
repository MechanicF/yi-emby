<script setup>
import { Separator } from 'reka-ui'
import { cn } from '../../lib/utils.js'
const props = defineProps({
  orientation: { type: String, default: 'horizontal' },
  class: { type: String, default: '' },
})
</script>

<template>
  <Separator
    data-slot="separator" :orientation="orientation"
    :class="cn('shrink-0 bg-border data-[orientation=horizontal]:h-px data-[orientation=horizontal]:w-full data-[orientation=vertical]:h-full data-[orientation=vertical]:w-px', props.class)"
  />
</template>
