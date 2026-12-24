<script setup>
import { computed } from 'vue'
import { storeToRefs } from 'pinia'
import { useUpdateStore } from '../stores/update.js'

const update = useUpdateStore()
const { visible, busy, failed, cancelled, version, message, notice, progress, determinate, percent, promptVisible, promptVersion, cancelling } = storeToRefs(update)

const fmtMB = (n) => `${(Number(n || 0) / 1048576).toFixed(1)} MB`
const speed = computed(() => {
  const bps = Number(progress.value.bytesPerSecond) || 0
  return bps > 0 ? `${fmtMB(bps)}/s` : ''
})
const title = computed(() => version.value ? `正在更新到 ${version.value}` : '软件更新')
</script>

<template>
  <!-- 非阻塞更新提示卡（0.6.20）：只在窗口可见时由 App.vue 触发显示，
       不抢窗口、不遮主界面；点立即更新后切换为下方进度卡 -->
  <section v-if="promptVisible && !visible" class="update-card" role="status" aria-live="polite" data-qa="update-prompt">
    <div class="update-head"><b>有新版本 {{ promptVersion }}</b></div>
    <div class="update-stage">现在下载安装并重启吗？下载进度会显示在这里，不影响继续使用。</div>
    <div class="update-actions">
      <button type="button" @click="update.dismissPrompt()">稍后</button>
      <button type="button" class="primary" @click="update.acceptPrompt()">立即更新</button>
    </div>
  </section>
  <section v-if="visible" class="update-card" role="status" aria-live="polite" data-qa="update-progress">
    <div class="update-head">
      <b>{{ title }}</b>
      <span v-if="determinate" class="update-percent">{{ percent.toFixed(1) }}%</span>
    </div>
    <div class="update-stage">{{ message || progress.stage || '正在处理更新…' }}</div>
    <!-- 0.6.24 回退原因常驻：下载完整包全程可见，不被阶段文案覆盖；
         与当前 stage 相同则不重复一行 -->
    <div v-if="notice && notice !== message && notice !== progress.stage" class="update-notice" data-qa="update-notice">{{ notice }}</div>
    <div class="update-track" :aria-valuenow="determinate ? Math.round(percent) : undefined" aria-valuemin="0" aria-valuemax="100" role="progressbar">
      <div v-if="determinate" class="update-fill" :style="{ width: percent + '%' }" />
      <div v-else-if="busy" class="update-fill indeterminate" />
      <div v-else class="update-fill" :style="{ width: percent + '%' }" />
    </div>
    <div v-if="determinate" class="update-meta">
      {{ fmtMB(progress.transferred) }} / {{ fmtMB(progress.total) }}<template v-if="speed"> · {{ speed }}</template>
    </div>
    <div class="update-actions">
      <button v-if="busy" type="button" :disabled="cancelling" @click="update.cancel()">{{ cancelling ? '取消中…' : '取消更新' }}</button>
      <template v-else>
        <button v-if="failed || cancelled" type="button" @click="update.checkAndInstall()">重试更新</button>
        <button v-if="failed" type="button" @click="update.openManualDownload()">手动下载最新版</button>
        <button type="button" @click="update.dismiss()">关闭</button>
      </template>
    </div>
  </section>
</template>

<style scoped>
.update-card {
  position: fixed;
  right: 22px;
  bottom: 22px;
  z-index: 1200;
  width: min(380px, calc(100vw - 32px));
  box-sizing: border-box;
  padding: 16px 18px 14px;
  border: 1px solid var(--border, #d8dee8);
  border-radius: 16px;
  background: var(--surface, #fff);
  color: var(--text, #111827);
  box-shadow: 0 18px 48px rgba(17, 24, 39, .18);
}
.update-head { display: flex; align-items: baseline; justify-content: space-between; gap: 16px; }
.update-head b { font-size: 15px; }
.update-percent { color: var(--accent, #2456e6); font-size: 18px; font-weight: 700; font-variant-numeric: tabular-nums; }
.update-stage { margin-top: 5px; color: var(--muted, #64748b); font-size: 13px; line-height: 1.45; overflow-wrap: anywhere; }
.update-notice { margin-top: 8px; padding: 7px 10px; border-left: 3px solid var(--accent, #2456e6); border-radius: 0 8px 8px 0; background: var(--surface-2, #eef2f8); color: var(--text, #111827); font-size: 12.5px; line-height: 1.5; overflow-wrap: anywhere; }
.update-track { height: 8px; margin-top: 12px; overflow: hidden; border-radius: 99px; background: var(--surface-2, #e5eaf2); }
.update-fill { height: 100%; border-radius: inherit; background: var(--accent, #2456e6); transition: width .25s ease; }
.update-fill.indeterminate { width: 38%; animation: update-slide 1.15s ease-in-out infinite; }
.update-meta { margin-top: 7px; color: var(--muted, #64748b); font-size: 12.5px; font-variant-numeric: tabular-nums; }
.update-actions { display: flex; justify-content: flex-end; gap: 8px; margin-top: 12px; }
.update-actions button {
  border: 1px solid var(--border, #d8dee8);
  border-radius: 9px;
  padding: 6px 11px;
  background: var(--surface, #fff);
  color: var(--text, #111827);
  cursor: pointer;
  font: inherit;
  font-size: 13px;
}
.update-actions button:disabled { opacity: .55; cursor: default; }
.update-actions button:hover { border-color: var(--accent, #2456e6); color: var(--accent, #2456e6); }
.update-actions button.primary {
  border-color: var(--accent, #2456e6);
  background: var(--accent, #2456e6);
  color: #fff;
}
.update-actions button.primary:hover { color: #fff; filter: brightness(1.08); }
@keyframes update-slide {
  0% { transform: translateX(-110%); }
  55% { transform: translateX(105%); }
  100% { transform: translateX(270%); }
}
@media (prefers-reduced-motion: reduce) {
  .update-fill { transition: none; }
  .update-fill.indeterminate { animation: none; width: 100%; opacity: .45; }
}
</style>
