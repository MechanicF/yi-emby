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
    progress: emptyProgress(),
    silentCheck: false,
    opId: '',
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
      if (payload.op_id && this.opId && payload.op_id !== this.opId) return // DS P1：旧操作事件不污染新进度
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
        this.cancelled = true
        this.busy = false
        this.visible = true
      } else if (!this.silentCheck) {
        this.visible = true
      }
    },
    begin({ visible = true, stage = '正在检查更新', version = '' } = {}) {
      this.busy = true
      this.failed = false
      this.cancelled = false
      this.visible = visible
      this.version = version || this.version
      this.message = stage
      this.progress = { ...emptyProgress(), stage }
      this.opId = `upd-${Date.now()}-${Math.random().toString(36).slice(2, 8)}`
    },
    finish(message) {
      this.busy = false
      this.silentCheck = false
      if (message) this.message = message
    },
    fail(error) {
      const message = error?.message || '更新失败，请稍后重试'
      this.busy = false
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
        this.version = update?.version || ''
        this.finish(update?.version ? `发现新版本 ${update.version}` : '已是最新版本')
        this.visible = false
        return update
      } catch (e) {
        this.busy = false
        if (this.silentCheck) this.visible = false
        this.silentCheck = false
        console.warn('[update] silent check failed', e)
        throw e
      }
    },
    async install(version = '') {
      if (this.busy) return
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
      await this.ensureListener()
      this.silentCheck = false
      this.begin({ visible: true, stage: '正在检查更新' })
      let update
      try {
        update = await api.checkUpdate(this.opId)
      } catch (e) {
        this.fail(e)
      }
      if (!update?.version) {
        const message = update?.notice ? `${update.notice}；已是最新版本` : '已是最新版本'
        this.finish(message)
        this.progress = { ...emptyProgress(), stage: message }
        this.visible = true
        return update
      }
      this.version = update.version
      if (update.notice) toast(update.notice)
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
      if (!this.busy) return
      this.message = '正在取消更新…'
      this.progress = { ...this.progress, stage: '正在取消更新…' }
      await api.cancelUpdate()
    },
    dismiss() {
      if (!this.busy) this.visible = false
    },
    openManualDownload() {
      window.open('https://github.com/MechanicF/yi-emby/releases/latest', '_blank')
    },
  },
})
