import { defineStore } from 'pinia'
import { api } from '../api/client.js'
import { toast } from '../utils/toast.js'

// 全局更新状态（0.6.18）：升级提示与设置页共用同一份状态。
// 此前 update-progress 只被设置页监听，启动提示点升级后只有 toast，
// 中途进设置页又因本地 updateBusy=false 把进度条藏掉——真机实锤。
let listenerReady = null

const emptyProgress = () => ({ stage: '', transferred: 0, total: 0, percent: 0, bytesPerSecond: 0 })

export const useUpdateStore = defineStore('update', {
  state: () => ({
    visible: false,
    busy: false,
    failed: false,
    cancelled: false,
    version: '',
    message: '',
    // 0.6.24 回退原因常驻区：增量清单/下载失败、代理回退等中文原因
    // 一旦出现就保留到本次操作收口（下载全量全程/取消/失败/完成卡
    // 上都可见），不被后续 stage 覆盖。此前原因只在 stage 闪现一瞬，
    // 真机截图下载完整包时完全看不到为何走全量。
    notice: '',
    progress: emptyProgress(),
    silentCheck: false,
    opId: '',
    // 启动检查发现新版时的非阻塞提示卡（0.6.20，替代 window.confirm
    // 原生模态弹窗——最小化期间弹出会把窗口带回前台且阻塞渲染致白屏）
    promptVisible: false,
    promptVersion: '',
    cancelling: false, // 取消中反馈（0.6.20）：点取消立即锁定按钮+文案，进度事件不得覆盖
  }),
  getters: {
    determinate: (s) => Number(s.progress.total) > 0,
    percent: (s) => Math.max(0, Math.min(100, Number(s.progress.percent) || 0)),
  },
  actions: {
    async ensureListener() {
      if (!listenerReady) {
        listenerReady = api.on('update-progress', ({ payload }) => this.applyProgress(payload))
          .catch((e) => { listenerReady = null; console.warn('[update] progress listener failed', e); return () => {} })
      }
      return listenerReady
    },
    applyProgress(payload) {
      if (!payload) return
      if (this.opId && payload.op_id !== this.opId) return // 旧/空 op_id 事件不污染新进度
      // 常驻原因：收到即保留，后续 stage 事件不覆盖；取消中也不丢
      if (payload.notice) this.notice = String(payload.notice)
      else if (payload.stage && /改用完整安装包|已改用直连/.test(payload.stage)) this.notice = payload.stage
      // 检查阶段曾回退、安装阶段增量真走通时，旧「改用完整安装包」
      // 已不成立，清掉免得与实际下载增量自相矛盾（代理提示保留）
      if (/下载增量/.test(payload.stage || '') && /改用完整安装包/.test(this.notice)) this.notice = ''
      if (payload.cancelling) {
        this.cancelling = true
        this.message = '正在取消更新…'
        this.progress = { ...this.progress, stage: '正在取消更新…', bytesPerSecond: 0 }
        this.visible = true
        return
      }
      // 取消中：在途下载的进度事件不得把「正在取消」刷回「正在下载」，
      // 否则用户以为取消无效反复点（真机反馈取消慢/没反应）。
      if (this.cancelling && !payload.cancelled) return
      const prev = this.progress
      const hasBytes = Number(payload.total) > 0
      // 阶段/提示类事件常带 total=0，不能把已下载字节和百分比清零。
      this.progress = {
        stage: payload.stage || prev.stage || '',
        transferred: hasBytes ? Number(payload.transferred) || 0 : prev.transferred,
        total: hasBytes ? Number(payload.total) || 0 : prev.total,
        percent: hasBytes || Number(payload.percent) >= 100
          ? Number(payload.percent) || 0
          : prev.percent,
        bytesPerSecond: hasBytes ? Number(payload.bytesPerSecond) || 0 : prev.bytesPerSecond,
      }
      if (payload.stage) this.message = payload.stage
      if (payload.cancelled) {
        // 只标记，不提前释放 busy：invoke 随后抛错由 fail() 收口，
        // 提前放行会让重试与旧操作收尾竞态互相覆盖状态。
        this.cancelled = true
        this.cancelling = false
        this.visible = true
      } else if (!this.silentCheck) {
        this.visible = true
      }
    },
    begin({ visible = true, stage = '正在检查更新', version = '' } = {}) {
      this.busy = true
      this.cancelling = false
      this.failed = false
      this.cancelled = false
      this.visible = visible
      this.version = version || this.version
      this.notice = '' // 新操作清空常驻原因，旧原因不串到下一次
      this.message = stage
      this.progress = { ...emptyProgress(), stage }
      this.opId = `upd-${Date.now()}-${Math.random().toString(36).slice(2, 8)}`
    },
    finish(message) {
      this.busy = false
      this.cancelling = false
      this.silentCheck = false
      if (message) this.message = message
    },
    fail(error) {
      const message = error?.message || '更新失败，请稍后重试'
      this.busy = false
      this.cancelling = false
      this.silentCheck = false
      this.visible = true
      if (message === '已取消更新') {
        this.cancelled = true
        this.failed = false
        this.message = '已取消更新'
        this.progress = { ...this.progress, stage: '已取消更新', bytesPerSecond: 0 }
      } else {
        this.failed = true
        this.message = message
        this.progress = { ...this.progress, stage: message, bytesPerSecond: 0 }
        toast(message, 'error')
      }
      throw error
    },
    async checkOnly() {
      if (this.busy) return null
      await this.ensureListener()
      this.silentCheck = true
      this.begin({ visible: false, stage: '正在检查更新' })
      try {
        const update = await api.checkUpdate(this.opId)
        if (update?.notice) this.notice = update.notice
        this.version = update?.version || ''
        this.finish(update?.version ? `发现新版本 ${update.version}` : '已是最新版本')
        this.visible = false
        return update
      } catch (e) {
        this.busy = false
        this.cancelling = false
        if (this.silentCheck) this.visible = false
        this.silentCheck = false
        console.warn('[update] silent check failed', e)
        throw e
      }
    },
    async install(version = '') {
      if (this.busy) return
      this.promptVisible = false
      await this.ensureListener()
      this.silentCheck = false
      this.begin({ visible: true, stage: '正在准备下载更新', version })
      try {
        await api.installUpdate(this.opId)
        this.progress = { ...this.progress, stage: '下载完成，正在重启安装', percent: 100, bytesPerSecond: 0 }
        this.finish('下载完成，正在重启安装')
        this.visible = true
      } catch (e) {
        this.fail(e)
      }
    },
    async checkAndInstall() {
      if (this.busy) return null
      this.promptVisible = false
      await this.ensureListener()
      this.silentCheck = false
      this.begin({ visible: true, stage: '正在检查更新' })
      let update
      try {
        update = await api.checkUpdate(this.opId)
      } catch (e) {
        this.fail(e)
      }
      if (update?.notice) this.notice = update.notice // 常驻区，不只 toast 闪现
      if (!update?.version) {
        const message = '已是最新版本' // 原因在常驻 notice 区，不重复拼接
        this.finish(message)
        this.progress = { ...emptyProgress(), stage: message }
        this.visible = true
        return update
      }
      this.version = update.version
      this.message = `发现新版本 ${update.version}，正在下载，完成后自动重启…`
      this.progress = { ...emptyProgress(), stage: this.message }
      try {
        await api.installUpdate(this.opId)
        this.progress = { ...this.progress, stage: '下载完成，正在重启安装', percent: 100, bytesPerSecond: 0 }
        this.finish('下载完成，正在重启安装')
        this.visible = true
      } catch (e) {
        this.fail(e)
      }
      return update
    },
    async cancel() {
      if (!this.busy || this.cancelling) return
      // 立即反馈：按钮禁用+文案锁定，不等后端 settle 才有反应
      this.cancelling = true
      this.message = '正在取消更新…'
      this.progress = { ...this.progress, stage: '正在取消更新…', bytesPerSecond: 0 }
      this.visible = true
      try { await api.cancelUpdate() } catch { /* 后端 settle 后由 fail/finish 收口 */ }
    },
    dismiss() {
      if (!this.busy) this.visible = false
    },
    offerUpdate(version) {
      if (!version || this.busy) return
      this.promptVersion = version
      this.promptVisible = true
    },
    dismissPrompt() {
      this.promptVisible = false
    },
    async acceptPrompt() {
      const version = this.promptVersion
      this.promptVisible = false
      await this.install(version)
    },
    openManualDownload() {
      window.open('https://github.com/MechanicF/yi-emby/releases/latest', '_blank')
    },
  },
})
