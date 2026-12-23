import { defineStore } from 'pinia'

// 应用内确认框（0.6.20）：替代 window.confirm 原生模态弹窗。
// 原生弹窗在窗口最小化/被遮挡时会被系统带回前台并阻塞渲染，
// 主窗口只剩底色（真机白屏实锤）；应用内卡片非阻塞、不抢窗口。
let resolver = null

export const useConfirmStore = defineStore('confirm', {
  state: () => ({
    visible: false,
    title: '',
    message: '',
    confirmText: '确定',
    cancelText: '取消',
    danger: false,
  }),
  actions: {
    ask({ title = '请确认', message = '', confirmText = '确定', cancelText = '取消', danger = false } = {}) {
      // 已有确认框时先按取消结算旧的，避免 Promise 悬挂
      if (resolver) { const r = resolver; resolver = null; r(false) }
      this.title = title
      this.message = message
      this.confirmText = confirmText
      this.cancelText = cancelText
      this.danger = !!danger
      this.visible = true
      return new Promise((resolve) => { resolver = resolve })
    },
    settle(ok) {
      this.visible = false
      if (resolver) { const r = resolver; resolver = null; r(!!ok) }
    },
  },
})

export function confirmDialog(options) {
  return useConfirmStore().ask(options)
}
