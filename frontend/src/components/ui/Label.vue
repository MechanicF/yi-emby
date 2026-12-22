<script setup>
import { Label } from 'reka-ui'
import { cn } from '../../lib/utils.js'
const props = defineProps({ class: { type: String, default: '' } })
</script>

<template>
  <Label data-slot="label" :class="cn('text-sm font-medium leading-none select-none', props.class)">
    <slot />
  </Label>
</template>
