<script setup>
// shadcn-vue Button（源码自有，Reka Primitive 支持 as/asChild）
import { Primitive } from 'reka-ui'
import { cn } from '../../lib/utils.js'
import { buttonVariants } from './button.js'

const props = defineProps({
  variant: { type: String, default: 'default' },
  size: { type: String, default: 'default' },
  as: { type: String, default: 'button' },
  asChild: { type: Boolean, default: false },
  class: { type: String, default: '' },
})
</script>

<template>
  <Primitive
    :as="as" :as-child="asChild" data-slot="button"
    :class="cn(buttonVariants({ variant, size }), props.class)"
  >
    <slot />
  </Primitive>
</template>
