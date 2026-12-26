<script setup>
import { storeToRefs } from 'pinia'
import { useConfirmStore } from '../stores/confirm.js'

const confirm = useConfirmStore()
const { visible, title, message, confirmText, cancelText, danger } = storeToRefs(confirm)
</script>

<template>
  <div v-if="visible" class="confirm-mask" data-qa="confirm-dialog" @click.self="confirm.settle(false)">
    <section class="confirm-card" role="alertdialog" aria-modal="true" :aria-label="title">
      <b class="confirm-title">{{ title }}</b>
      <p class="confirm-message">{{ message }}</p>
      <div class="confirm-actions">
        <button type="button" class="confirm-btn" @click="confirm.settle(false)">{{ cancelText }}</button>
        <button
          type="button"
          class="confirm-btn primary"
          :class="{ danger }"
          autofocus
          @click="confirm.settle(true)"
        >{{ confirmText }}</button>
      </div>
    </section>
  </div>
</template>

<style scoped>
.confirm-mask {
  position: fixed;
  inset: 0;
  z-index: 1300;
  display: grid;
  place-items: center;
  background: rgba(17, 24, 39, .32);
}
.confirm-card {
  width: min(400px, calc(100vw - 48px));
  box-sizing: border-box;
  padding: 24px 24px 16px;
  border: 1px solid var(--border, #d8dee8);
  border-radius: 16px;
  background: var(--surface, #fff);
  color: var(--text, #111827);
  box-shadow: 0 22px 56px rgba(17, 24, 39, .24);
}
.confirm-title { font-size: 15px; }
.confirm-message {
  margin: 8px 0 0;
  color: var(--muted, #64748b);
  font-size: 13.5px;
  line-height: 1.55;
  overflow-wrap: anywhere;
}
.confirm-actions { display: flex; justify-content: flex-end; gap: 8px; margin-top: 16px; }
.confirm-btn {
  border: 1px solid var(--border, #d8dee8);
  border-radius: 9px;
  padding: 8px 16px;
  background: var(--surface, #fff);
  color: var(--text, #111827);
  cursor: pointer;
  font: inherit;
  font-size: 13px;
}
.confirm-btn:hover { border-color: var(--accent, #2456e6); color: var(--accent, #2456e6); }
.confirm-btn.primary {
  border-color: var(--accent, #2456e6);
  background: var(--accent, #2456e6);
  color: #fff;
}
.confirm-btn.primary:hover { color: #fff; filter: brightness(1.08); }
.confirm-btn.primary.danger { border-color: #c0392b; background: #c0392b; }
</style>
