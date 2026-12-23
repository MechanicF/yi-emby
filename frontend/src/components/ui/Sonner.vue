<script setup>
// shadcn-vue Toast = Sonner（vue-sonner）。唯一浅色主题；播放页影院黑用 dark。
// 样式变量映射到既有 token，不引入第二套配色。
import { computed } from 'vue'
import { Toaster } from 'vue-sonner'
import { useAppStore } from '../../stores/app.js'
const store = useAppStore()

const theme = computed(() =>
  store.route?.name === 'player' ? 'dark' : 'light')
</script>

<template>
  <Toaster
    :theme="theme" position="bottom-center" :visible-toasts="3" :duration="3800"
    :toast-options="{
      style: {
        background: 'var(--toast-bg)', color: 'var(--toast-text)',
        border: '1px solid var(--border)', borderRadius: '12px',
        fontFamily: 'inherit', fontSize: '13.5px',
      },
    }"
  />
</template>
