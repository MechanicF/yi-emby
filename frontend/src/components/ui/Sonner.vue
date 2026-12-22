<script setup>
// shadcn-vue Toast = Sonner（vue-sonner）。主题跟随应用：播放页/深色用 dark。
// 样式变量映射到既有 token，不引入第二套配色。
import { computed } from 'vue'
import { Toaster } from 'vue-sonner'
import { store } from '../../store.js'

const theme = computed(() =>
  store.route?.name === 'player' || store.settings?.theme === 'dark' ? 'dark' : 'light')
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
