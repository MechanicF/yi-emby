import { defineStore } from 'pinia'

// 播放中央状态（Pinia，0.6.15 状态收敛）：sidecar 状态机快照
// （phase/position/paused/…）的唯一前端落点，PlayerView 用
// storeToRefs 读写，队列/菜单/弹幕等页面临时状态仍留组件本地。
// 快照守卫（generation/seq 丢旧）仍在 PlayerView 事件入口，
// 这里只存已接受的最新状态。
export const usePlaybackStore = defineStore('playback', {
  state: () => ({
    itemId: null,
    title: '',
    phase: 'idle', // idle|loading|playing|paused|buffering|seeking|ended|stopping|error
    position: 0, // 秒
    duration: 0, // 秒
    paused: false,
    buffering: true,
    volume: 80,
    speed: 1,
    error: '',
  }),
  actions: {
    // 进入播放页/切集时初始化（与旧版 PlayerView 本地 ref 初值一致）
    resetFor(item, { startTicks = 0, title = '' } = {}) {
      this.itemId = item?.id ?? null
      this.title = title
      this.phase = 'idle'
      this.position = startTicks / 10_000_000
      this.duration = (item?.runtime_min || 0) * 60
      this.paused = false
      this.buffering = true
      this.volume = 80
      this.speed = 1
      this.error = ''
    },
    // 离开播放页清状态，避免下次进入闪现上一集的进度/暂停态
    clear() {
      this.$reset()
    },
  },
})
