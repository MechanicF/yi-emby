<script setup>
import { ref, computed, watch, onMounted, onBeforeUnmount, nextTick } from 'vue'
import { api } from '../api/client.js'
import { goBack, toast, store } from '../store.js'
import WindowControls from '../components/WindowControls.vue'
import Anime4kPicker from '../components/Anime4kPicker.vue'
import Danmaku from 'danmaku/dist/esm/danmaku.dom.js'
import {
  fmtClock, episodeShort, epTitle, displayTitle,
  trackLabel, trackShort, ANIME4K_OPTIONS, anime4kLabelOf,
  placeholderHue,
} from '../utils/format.js'

const props = defineProps({
  item: { type: Object, required: true },
  mediaSourceId: { type: String, default: null },
  startTicks: { type: Number, default: 0 },
  anime4k: { type: String, default: 'auto' },
  playlist: { type: Array, default: () => [] },
  playlistIndex: { type: Number, default: null },
  // 详情页预选轨道（null = 用播放页默认）
  audioTrack: { type: Number, default: null },
  subtitleTrack: { type: Number, default: null },
  secondarySubtitleTrack: { type: Number, default: null },
})

const current = ref(props.item)
// 队列模型：playlistIndex 有值时 playlist 是整季列表；否则 playlist
// 是「后续集」旧模型，拼成 [当前, ...后续]。
const queueItems = ref(
  props.playlistIndex != null ? [...props.playlist] : [props.item, ...props.playlist])
const currentIndex = ref(props.playlistIndex ?? 0)
const queueOpen = ref(queueItems.value.length > 1 && window.innerWidth > 1150)

const title = ref(displayTitle(props.item))
const position = ref(props.startTicks / 10_000_000)
const duration = ref((props.item.runtime_min || 0) * 60)
const paused = ref(false)
const volume = ref(80)
const speed = ref(1)
const buffering = ref(true)
const starting = ref(true) // start() 到 mpv file-loaded 之间
const loadStuck = ref(false) // mpv 长时间无画面（黑屏卡死）提示
let loadStuckTimer = null
function armLoadStuck() {
  clearTimeout(loadStuckTimer); loadStuck.value = false
  loadStuckTimer = setTimeout(() => { if (starting.value) loadStuck.value = true }, 25000)
}
const loaded = ref(false)
let cmdQueue = [] // 加载期操作排队，loaded 后顺序执行（seek 只留最新）
const error = ref('')
const showUi = ref(true)
const openMenu = ref(null) // speed | audio | subtitle | anime4k
const anime4kState = ref(props.anime4k)
const mediaSource = ref(null)
const chapters = ref([])
const trickplay = ref(null)
const scrubbing = ref(null)
const videoArea = ref(null)
const rootEl = ref(null)
const queueListEl = ref(null)
const screenshotBusy = ref(false)

// 当前轨道（mpv 实际）与用户选择（预选/菜单，跨集保留）
const curAudio = ref(null)
const curSubtitle = ref(null)
const curSecondary = ref(-1)
const chosenAudio = ref(props.audioTrack)
const chosenSubtitle = ref(props.subtitleTrack)
const chosenSecondary = ref(props.secondarySubtitleTrack)

const SPEEDS = [0.5, 0.75, 1, 1.25, 1.5, 2, 3]
const anime4kLabel = computed(() => anime4kLabelOf(anime4kState.value))
// 副标题只给剧集（集数标题）；电影不显示年份（Simon 真机反馈）
const subtitle = computed(() => {
  const it = current.value
  return it.type === 'Episode' ? epTitle(it) : ''
})
const shownPosition = computed(() => scrubbing.value ?? position.value)
const fillPct = computed(() => duration.value ? Math.min(100, (shownPosition.value / duration.value) * 100) : 0)
const nextItem = computed(() => queueItems.value[currentIndex.value + 1] || null)
// 右上角实时速率徽标：player-state 的 cache_speed_bps / buffer_sec。
// EMA 平滑 + UI 最多约 1 秒刷新一次，防数字跳动；无数据「↓ --」。
const rateBps = ref(null)
const bufferSec = ref(null)
let rateEma = null
let pendingBufferSec = null
let rateUiAt = 0
function updateRate(payload) {
  let dirty = false
  if ('cache_speed_bps' in payload) {
    const v = payload.cache_speed_bps
    rateEma = v == null ? null : (rateEma == null ? v : rateEma * 0.65 + v * 0.35)
    dirty = true
  }
  if ('buffer_sec' in payload) {
    pendingBufferSec = payload.buffer_sec ?? null
    dirty = true
  }
  if (!dirty) return
  const now = Date.now()
  if (now - rateUiAt >= 900 || rateBps.value == null || rateEma == null) {
    rateBps.value = rateEma
    bufferSec.value = pendingBufferSec
    rateUiAt = now
  }
}
function resetRate() {
  rateEma = null
  pendingBufferSec = null
  rateBps.value = null
  bufferSec.value = null
  rateUiAt = 0
}
// 无速率数据时返回空串：不显示「↓ --」占位，徽标与加载文案都不渲染速率段
const rateLabel = computed(() => {
  const v = rateBps.value
  if (v == null) return ''
  const speed = '↓ ' + (v >= 1048576 ? `${(v / 1048576).toFixed(1)} MB/s`
    : v >= 1024 ? `${(v / 1024).toFixed(0)} KB/s`
      : `${Math.round(v)} B/s`)
  return bufferSec.value != null ? `${speed} · 缓冲 ${Math.round(bufferSec.value)}s` : speed
})
const audioLabel = computed(() => {
  const tr = mediaSource.value?.audio_tracks?.find((t) => t.index === curAudio.value)
  return tr ? `音轨 ${trackShort(tr)}` : '音轨'
})
const subtitleLabel = computed(() => {
  const tracks = mediaSource.value?.subtitle_tracks || []
  const main = tracks.find((t) => t.index === curSubtitle.value)
  const sec = tracks.find((t) => t.index === curSecondary.value)
  if (!main && !sec) return '字幕关'
  if (main && sec) return `双字幕 ${trackShort(main)}+${trackShort(sec)}`
  return `字幕 ${trackShort(main || sec)}`
})

// ---- 跳过片头：仅 chapters 能确定区间时 ----
const introRange = computed(() => {
  const chs = chapters.value || []
  const start = chs.find((c) =>
    c.marker_type === 'IntroStart' || /片头|intro/i.test(c.name || ''))
  if (!start) return null
  const end = chs.find((c) =>
    c.marker_type === 'IntroEnd' && c.start_sec > start.start_sec) ||
    chs.filter((c) => c.start_sec > start.start_sec)
      .sort((a, b) => a.start_sec - b.start_sec)[0]
  if (!end || end.start_sec <= start.start_sec) return null
  // 区间过长（>5 分钟）多半不是片头，不显示
  if (end.start_sec - start.start_sec > 300) return null
  return { start: start.start_sec, end: end.start_sec }
})
const showSkipIntro = computed(() =>
  introRange.value &&
  shownPosition.value >= introRange.value.start &&
  shownPosition.value < introRange.value.end - 1)
function skipIntro() {
  if (!introRange.value) return
  position.value = introRange.value.end
  resetDanmuClock(introRange.value.end)
  cmd('seek_to', introRange.value.end)
  toast('已跳过片头')
  pokeUi()
}

let unlisteners = []
let hideTimer = null
let resizeObserver = null
let disposed = false
let leaving = false

function pokeUi() {
  showUi.value = true
  clearTimeout(hideTimer)
  clearTimeout(blackTimer)
  hideTimer = setTimeout(() => {
    if (!paused.value && !openMenu.value && !error.value) showUi.value = false
  }, 3000)
}

// rect 上报：rAF 合并同帧多次调用（防抖）+ 变化才上报（去重）。
// 队列折叠动画期间 ResizeObserver 每帧触发，mpv 跟随动画平滑缩放；
// 静止时重复调用零 invoke。burst 在关键时机多点补报兜底
// （动画/全屏切换的最终尺寸可能晚于单次测量）。
let lastRectKey = ''
let rectQueued = false
function reportRect() {
  if (rectQueued || disposed) return
  rectQueued = true
  requestAnimationFrame(() => {
    rectQueued = false
    if (disposed || !videoArea.value) return
    const r = videoArea.value.getBoundingClientRect()
    const rect = {
      x: Math.round(r.x), y: Math.round(r.y),
      width: Math.round(r.width),
      // 菜单 popover 向上展开时临时收高视频矩形，给浮层让出下沿
      // （HTML 浮层进 mpv 矩形会被原生子窗口盖住 airspace）
      height: Math.max(80, Math.round(r.height) - menuInset.value),
    }
    if (rect.width <= 0 || rect.height <= 0) return
    const key = `${rect.x},${rect.y},${rect.width},${rect.height}`
    if (key === lastRectKey) return
    lastRectKey = key
    api.setVideoRect(rect).catch(() => { /* rect 上报绝不打断播放 UI */ })
  })
}
function reportRectBurst() {
  for (const ms of [0, 80, 200, 400, 900]) setTimeout(reportRect, ms)
}
let resizeTrailTimer = null
function onWindowResize() {
  reportRect()
  clearTimeout(resizeTrailTimer)
  resizeTrailTimer = setTimeout(reportRectBurst, 250)
}

function applyMediaSource(ms) {
  if (!ms) return
  mediaSource.value = ms
  const audioIdx = ms.audio_tracks?.map((t) => t.index) || []
  const subIdx = ms.subtitle_tracks?.map((t) => t.index) || []
  curAudio.value = chosenAudio.value != null && audioIdx.includes(chosenAudio.value)
    ? chosenAudio.value : (audioIdx[0] ?? null)
  curSubtitle.value = chosenSubtitle.value != null &&
    (chosenSubtitle.value === -1 || subIdx.includes(chosenSubtitle.value))
    ? chosenSubtitle.value : (subIdx[0] ?? -1)
  curSecondary.value = chosenSecondary.value != null &&
    (chosenSecondary.value === -1 || subIdx.includes(chosenSecondary.value))
    ? chosenSecondary.value : -1
}

// play() 返回后把预选/已选轨道下发给 mpv。时机风险：若 Rust 的 play
// 在 mpv loadfile 完成前就返回，轨道命令可能被随后加载的默认轨道
// 覆盖——player-state 回报会纠正 UI 显示，用户可在菜单重选。
async function applyTrackChoices() {
  const ms = mediaSource.value
  if (!ms) return
  // 显式下发最终选择（含默认值与副字幕关闭），UI 与 mpv 一致（DS P2-2）
  if (curAudio.value != null) await cmd('audio_track', curAudio.value)
  await cmd('subtitle_track', curSubtitle.value)
  await cmd('secondary_subtitle_track', curSecondary.value)
}

let playSeq = 0
// 黑屏看门狗（0.5.10）：file-loaded 后 10s 无首帧（playback-restart）
// 且进度未推进，自动换 vo/hwdec 重试并提示；最多两档，之后给手动重试。
const BLACK_RETRIES = [
  { voOverride: 'gpu', hwdecOverride: 'd3d11-copy', label: '兼容渲染 + D3D11 Copy 硬解' },
  { voOverride: 'gpu-next', hwdecOverride: 'no', label: '软解' },
]
let blackRetryIdx = 0
let firstFrameSeen = false
let blackTimer = null
function armBlackWatchdog(item, startTicks, sourceId, seq) {
  clearTimeout(blackTimer)
  if (api.isMock) return
  const startPos = startTicks / 10_000_000
  blackTimer = setTimeout(() => {
    if (disposed || seq !== playSeq || firstFrameSeen || error.value) return
    if (position.value > startPos + 1) return // 进度在走，画面大概率正常
    if (paused.value || buffering.value) { // 暂停/缓冲不误判，延后复查
      armBlackWatchdog(item, startTicks, sourceId, seq); return
    }
    if (blackRetryIdx < BLACK_RETRIES.length) {
      const r = BLACK_RETRIES[blackRetryIdx++]
      toast(`画面未出现，自动切换${r.label}重试…`)
      start(item, { startTicks: Math.round(position.value * 10_000_000), sourceId, ...r, keepBlackRetry: true })
    } else {
      loadStuck.value = true
      buffering.value = true
      toast('画面仍未出现，可重试或返回', 'error')
    }
  }, 10000)
}
async function start(item, { startTicks = 0, sourceId = null, voOverride = null, hwdecOverride = null, keepBlackRetry = false } = {}) {
  if (!keepBlackRetry) blackRetryIdx = 0
  firstFrameSeen = false
  clearTimeout(blackTimer)
  const seq = ++playSeq
  buffering.value = true
  starting.value = true
  armLoadStuck()
  loaded.value = false
  cmdQueue = []
  error.value = ''
  current.value = item
  title.value = displayTitle(item)
  position.value = startTicks / 10_000_000
  duration.value = (item.runtime_min || 0) * 60
  paused.value = false
  chapters.value = []
  trickplay.value = null
  resetRate()
  clearDanmu(startTicks / 10_000_000)
  // 0.3.0：播放页不取色（G 只进详情氛围）
  try {
    const res = await api.play({
      itemId: item.id, mediaSourceId: sourceId, startTicks, anime4k: anime4kState.value,
      voOverride, hwdecOverride,
    })
    if (seq !== playSeq || disposed) return // 快速切集旧响应不覆盖新集（DS P1-2）
    applyMediaSource(res?.media_source)
    chapters.value = res?.chapters || []
    trickplay.value = res?.trickplay || null
    if (res?.notice) toast(res.notice) // mpv 降级独立窗口等提示（后端 PlayResultDto.notice）
    // 剧集标题用剧名（副标题拼集名），避免与 res.title 重复拼接
    if (res?.title && item.type !== 'Episode') title.value = res.title
    if (res?.duration_sec) duration.value = res.duration_sec
    // buffering/starting 等 mpv file-loaded（player-state.loaded）再清；
    // mock 无 file-loaded 事件，emitState 带 loaded:true 同样走事件清。
    // 播放开始后匹配弹幕（切集重新匹配；失败静默，不阻塞播放）
    if (danmuOn.value) loadDanmu(item)
    await applyTrackChoices()
    // mpv loadfile 完成可能重置默认轨，稍后同集再下发一次
    setTimeout(() => { if (seq === playSeq && !disposed) applyTrackChoices() }, 900)
    await nextTick()
    reportRectBurst()
    scrollQueueToCurrent()
    pokeUi()
  } catch (e) {
    if (seq !== playSeq || disposed) return
    buffering.value = false
    starting.value = false
    cmdQueue = []
    error.value = e.message
    showUi.value = true
  }
}

async function cmd(c, value = null) {
  // 加载期（mpv 未 file-loaded）操作排队静默等待，不再反复 toast
  // 「播放器未运行」；seek 只保留最新一次，loaded 后顺序执行。
  if (starting.value && c !== 'fullscreen') {
    if (c === 'seek_to' || c === 'seek_by') {
      cmdQueue = cmdQueue.filter(([q]) => q !== 'seek_to' && q !== 'seek_by')
    }
    cmdQueue.push([c, value])
    return
  }
  try { await api.playerCmd(c, value) } catch (e) {
    if (starting.value || /未运行|未加载/.test(e.message)) return
    toast(e.message, 'error')
  }
}
async function flushCmdQueue() {
  const q = cmdQueue
  cmdQueue = []
  for (const [c, v] of q) {
    try { await api.playerCmd(c, v) } catch { /* 加载后单条失败不刷屏 */ }
  }
}

const togglePause = () => { paused.value = !paused.value; cmd('toggle'); pokeUi() }
const seekBy = (s) => {
  position.value = Math.max(0, Math.min(position.value + s, duration.value || position.value + s))
  resetDanmuClock(position.value)
  cmd('seek_by', s); pokeUi()
}
function setVolume(v) { volume.value = Math.max(0, Math.min(100, v)); cmd('volume', volume.value); pokeUi() }
function setSpeed(v) { speed.value = v; cmd('speed', v); openMenu.value = null; pokeUi() }
function setAudio(index) {
  curAudio.value = index; chosenAudio.value = index
  cmd('audio_track', index); openMenu.value = null; pokeUi()
}
function setSubtitle(index) {
  curSubtitle.value = index; chosenSubtitle.value = index
  cmd('subtitle_track', index); pokeUi() // 双字幕菜单保持打开，方便接着选副字幕
}
function setSecondary(index) {
  curSecondary.value = index; chosenSecondary.value = index
  cmd('secondary_subtitle_track', index); pokeUi()
}
function setAnime4k(v) {
  anime4kState.value = v; cmd('anime4k', v); openMenu.value = null
  toast(`Anime4K：${anime4kLabelOf(v)}`); pokeUi()
}
function cycleAnime4k() {
  const order = ANIME4K_OPTIONS.map((a) => a.v)
  const cur = anime4kState.value === 'fast' ? 'a-fast'
    : anime4kState.value === 'hq' ? 'a-hq' : anime4kState.value
  const idx = order.indexOf(cur)
  setAnime4k(order[(idx + 1) % order.length])
}
const a4kRestore = ref(true)
const a4kEnhance = ref(false)
watch(() => store.settings, (s) => {
  if (!s) return
  a4kRestore.value = s.anime4k_restore !== false
  a4kEnhance.value = !!s.anime4k_enhance
}, { immediate: true })
function toggleA4kOpt(kind, value) {
  if (kind === 'restore') {
    a4kRestore.value = value ?? !a4kRestore.value
    cmd('anime4k_restore', a4kRestore.value)
    toast(`Anime4K Restore：${a4kRestore.value ? '开' : '关'}`)
  } else {
    a4kEnhance.value = value ?? !a4kEnhance.value
    cmd('anime4k_enhance', a4kEnhance.value)
    toast(`Anime4K 增强（Darken+Thin）：${a4kEnhance.value ? '开' : '关'}`)
  }
  pokeUi()
}
function toggleMenu(name) { openMenu.value = openMenu.value === name ? null : name; pokeUi() }

async function screenshot() {
  if (screenshotBusy.value) return
  screenshotBusy.value = true
  try {
    const res = await api.playerScreenshot()
    const path = typeof res === 'string' ? res : res?.path
    toast(path ? `截图已保存：${path}` : '截图已保存')
  } catch (e) {
    toast(e.message, 'error')
  } finally {
    screenshotBusy.value = false
    pokeUi()
  }
}

function toggleQueue() {
  queueOpen.value = !queueOpen.value
  // 队列收起/展开改变 video rect：RO 跟随动画上报，burst 补最终尺寸
  reportRectBurst()
  if (queueOpen.value) nextTick(scrollQueueToCurrent)
  pokeUi()
}
function scrollQueueToCurrent() {
  queueListEl.value?.querySelector('.queue-item.current')
    ?.scrollIntoView({ block: 'center', behavior: 'auto' })
}

async function toggleFullscreen() {
  try {
    if (document.fullscreenElement) await document.exitFullscreen()
    else await rootEl.value?.requestFullscreen()
    await cmd('fullscreen', !!document.fullscreenElement)
  } catch {
    await cmd('fullscreen', true) // let Rust/mpv handle it
  }
  reportRectBurst()
  pokeUi()
}

async function playAt(index) {
  const item = queueItems.value[index]
  if (!item) return
  currentIndex.value = index
  const resume = item.progress_pct != null && item.progress_pct < 95
  await start(item, { startTicks: resume ? (item.resume_ticks || 0) : 0 })
}
async function playNext() {
  if (!nextItem.value) return exit()
  toast('播放下一集')
  await playAt(currentIndex.value + 1)
}

async function exit() {
  if (leaving) return
  leaving = true // 主动退出：此后 player-error 不再 toast
  // 0.6.1：先返回再停播。stopPlayer 含 mpv quit 等待+进度上报，
  // sidecar 串行 dispatch 时 await 它会把人卡在播放页（真机卡死）。
  api.stopPlayer().catch(() => {})
  if (document.fullscreenElement) { document.exitFullscreen().catch(() => {}) }
  goBack()
}

function onKey(e) {
  if (e.target?.matches?.('input, select, textarea')) return
  // 焦点在按钮上时空格走原生激活，避免与全局空格暂停双触发
  if (e.key === ' ' && e.target?.closest?.('button')) return
  const k = e.key
  if (k === ' ' || k === 'k') { e.preventDefault(); togglePause() }
  else if (k === 'ArrowRight') { e.preventDefault(); seekBy(e.shiftKey ? 30 : 10) }
  else if (k === 'ArrowLeft') { e.preventDefault(); seekBy(e.shiftKey ? -30 : -10) }
  else if (k === 'ArrowUp') { e.preventDefault(); setVolume(volume.value + 5) }
  else if (k === 'ArrowDown') { e.preventDefault(); setVolume(volume.value - 5) }
  else if (k === 'f' || k === 'F') toggleFullscreen()
  else if (k === 'a' || k === 'A') cycleAnime4k()
  else if (k === 'n' || k === 'N') { if (nextItem.value) playNext() }
  else if (k === 'q' || k === 'Q') toggleQueue()
  else if (k === 's' || k === 'S') { if (showSkipIntro.value) skipIntro() }
  else if (k === 'p' || k === 'P') screenshot()
  else if (k === 'm' || k === 'M') setVolume(volume.value ? 0 : 80)
  else if (k === 'Escape') {
    if (openMenu.value) openMenu.value = null
    else if (!document.fullscreenElement) exit()
  }
}

// ---- 进度条：自定义（章节标记/片头段/时轴缩略图）----
const seekEl = ref(null)
const hoverTime = ref(null)
const hoverPct = ref(0)
let dragging = false

function seekRatio(e) {
  const r = seekEl.value.getBoundingClientRect()
  return Math.min(1, Math.max(0, (e.clientX - r.left) / r.width))
}
let thumbLastSent = 0
function sendThumb(e) {
  // thumbfast（0.5.5）：mpv 内 overlay 渲染预览图，坐标换算到
  // mpv 窗口物理像素；节流 80ms 防 IPC 刷屏。失败静默只剩时间气泡。
  if (api.isMock || !videoArea.value || hoverTime.value == null) return
  const now = performance.now()
  if (now - thumbLastSent < 80) return
  thumbLastSent = now
  const vr = videoArea.value.getBoundingClientRect()
  const dpr = window.devicePixelRatio || 1
  const thumbW = 320; const thumbH = 180
  const x = Math.round(Math.min(Math.max((e.clientX - vr.left) * dpr - thumbW / 2, 0),
    Math.max(vr.width * dpr - thumbW, 0)))
  const y = Math.round(Math.max(vr.height * dpr - thumbH - 12, 0))
  api.playerThumb(hoverTime.value, x, y)
}
function onSeekMove(e) {
  const ratio = seekRatio(e)
  hoverPct.value = ratio * 100
  hoverTime.value = ratio * (duration.value || 0)
  if (dragging) scrubbing.value = hoverTime.value
  sendThumb(e)
  pokeUi()
}
function onSeekDown(e) {
  dragging = true
  seekEl.value.setPointerCapture?.(e.pointerId)
  onSeekMove(e)
}
function onSeekUp(e) {
  if (!dragging) return
  dragging = false
  const v = seekRatio(e) * (duration.value || 0)
  position.value = v
  scrubbing.value = null
  resetDanmuClock(v)
  cmd('seek_to', v)
  pokeUi()
}
function onSeekLeave() {
  if (!dragging) hoverTime.value = null
  api.playerThumb(-1, 0, 0)
}
// 进度条键盘 seek：←/→ 10s（Shift 30s）、↑/↓ 音量、Home/End、PgUp/PgDn 60s
function onSeekKey(e) {
  const dur = duration.value || 0
  const cur = shownPosition.value
  let target = null
  if (e.key === 'ArrowRight') target = cur + (e.shiftKey ? 30 : 10)
  else if (e.key === 'ArrowLeft') target = cur - (e.shiftKey ? 30 : 10)
  else if (e.key === 'PageUp') target = cur + 60
  else if (e.key === 'PageDown') target = cur - 60
  else if (e.key === 'Home') target = 0
  else if (e.key === 'End') target = dur
  if (target == null) return
  e.preventDefault()
  e.stopPropagation()
  const v = Math.max(0, Math.min(target, dur || target))
  position.value = v
  resetDanmuClock(v)
  cmd('seek_to', v)
  pokeUi()
}
const previewVisible = computed(() =>
  hoverTime.value != null && duration.value > 0)
// 时轴图可用性：tiles 预加载首张瓦片验活（emos 无 Trickplay 时
// URL 404，旧版只剩黑框）；bif 解析成功才算有图。无图只显时间气泡。
// 逐张瓦片验活：emos 等服 tile URL 可能回 200 空图/占位图，
// 只认 naturalWidth/Height 达标的真图；未验活的 sheet 不渲染图片容器，
// 只留时间小气泡（杜绝黑框）。
const sheetState = ref({}) // sheetIndex -> true(真图) | false(坏图)
watch(trickplay, () => { sheetState.value = {} })
const currentSheet = computed(() => {
  const tp = trickplay.value
  if (!tp || tp.kind !== 'tiles' || hoverTime.value == null) return null
  const perSheet = (tp.tile_width || 1) * (tp.tile_height || 1)
  let idx = Math.floor((hoverTime.value * 1000) / (tp.interval_ms || 10_000))
  if (tp.thumbnail_count) idx = Math.min(idx, tp.thumbnail_count - 1)
  return Math.floor(Math.max(0, idx) / perSheet)
})
watch(currentSheet, (sheet) => {
  const tp = trickplay.value
  if (sheet == null || !tp?.tile_url_template) return
  if (sheet in sheetState.value) return
  const img = new Image()
  img.onload = () => {
    if (trickplay.value !== tp) return
    sheetState.value = { ...sheetState.value, [sheet]: img.naturalWidth >= 40 && img.naturalHeight >= 20 }
  }
  img.onerror = () => {
    if (trickplay.value !== tp) return
    sheetState.value = { ...sheetState.value, [sheet]: false }
  }
  img.src = tp.tile_url_template.replaceAll('{index}', String(sheet))
})
const previewHasImg = computed(() =>
  ((trickplay.value?.kind === 'tiles' && currentSheet.value != null &&
    sheetState.value[currentSheet.value] === true && !!tilePreviewStyle.value) ||
  (trickplay.value?.kind === 'bif' && !!bifPreviewUrl.value)))

// tiles 预览：按 interval 算帧号，background-position 切格
const tilePreviewStyle = computed(() => {
  const tp = trickplay.value
  if (!tp || tp.kind !== 'tiles' || hoverTime.value == null) return null
  const cols = tp.tile_width || 1
  const rows = tp.tile_height || 1
  const perSheet = cols * rows
  let idx = Math.floor((hoverTime.value * 1000) / (tp.interval_ms || 10_000))
  if (tp.thumbnail_count) idx = Math.min(idx, tp.thumbnail_count - 1)
  idx = Math.max(0, idx)
  const sheet = Math.floor(idx / perSheet)
  const inSheet = idx % perSheet
  const col = inSheet % cols
  const row = Math.floor(inSheet / cols)
  const url = (tp.tile_url_template || '').replaceAll('{index}', String(sheet))
  if (!url) return null
  return {
    backgroundImage: `url("${url}")`,
    backgroundSize: `${cols * 100}% ${rows * 100}%`,
    backgroundPosition: `${cols > 1 ? (col / (cols - 1)) * 100 : 0}% ${rows > 1 ? (row / (rows - 1)) * 100 : 0}%`,
    aspectRatio: tp.width && tp.height ? `${tp.width} / ${tp.height}` : '16 / 9',
  }
})

// bif 预览：fetch + 解析 BIF 索引，失败静默不显示
const bifState = ref(null) // {entries:[{t,offset}], buffer, multiplier}
const bifUrls = new Map()
let bifToken = 0
async function loadBif(tp) {
  const token = ++bifToken
  bifState.value = null
  bifUrls.forEach((u) => URL.revokeObjectURL(u))
  bifUrls.clear()
  if (!tp?.bif_url) return
  try {
    const res = await fetch(tp.bif_url)
    if (!res.ok) return
    const buffer = await res.arrayBuffer()
    if (token !== bifToken) return
    const view = new DataView(buffer)
    // BIF magic: 89 42 49 46 0d 0a 1a 0a
    const magic = [0x89, 0x42, 0x49, 0x46, 0x0d, 0x0a, 0x1a, 0x0a]
    for (let i = 0; i < 8; i++) if (view.getUint8(i) !== magic[i]) return
    const count = view.getUint32(12, true)
    const multiplier = view.getUint32(16, true) || 1000
    if (!count || count > 100_000) return
    const entries = []
    for (let i = 0; i <= count; i++) {
      const off = 64 + i * 8
      if (off + 8 > buffer.byteLength) break
      entries.push({ t: view.getUint32(off, true), offset: view.getUint32(off + 4, true) })
    }
    if (entries.length < 2) return
    bifState.value = { entries, buffer, multiplier }
  } catch { /* 静默：无预览 */ }
}
watch(trickplay, (tp) => {
  if (tp?.kind === 'bif') loadBif(tp)
  else { bifToken++; bifState.value = null }
})
const bifPreviewUrl = computed(() => {
  const st = bifState.value
  if (!st || hoverTime.value == null) return null
  // timestamp * multiplier = 毫秒
  const target = (hoverTime.value * 1000) / st.multiplier
  let idx = 0
  for (let i = 0; i < st.entries.length - 1; i++) {
    if (st.entries[i].t <= target) idx = i
    else break
  }
  if (bifUrls.has(idx)) return bifUrls.get(idx)
  const start = st.entries[idx].offset
  const end = st.entries[idx + 1]?.offset ?? st.buffer.byteLength
  if (end <= start || start >= st.buffer.byteLength) return null
  const url = URL.createObjectURL(
    new Blob([st.buffer.slice(start, end)], { type: 'image/jpeg' }))
  bifUrls.set(idx, url)
  while (bifUrls.size > 32) {
    const oldest = bifUrls.keys().next().value
    URL.revokeObjectURL(bifUrls.get(oldest)); bifUrls.delete(oldest)
  }
  return url
})
const previewAspect = computed(() => {
  const tp = trickplay.value
  return tp?.width && tp?.height ? `${tp.width} / ${tp.height}` : '16 / 9'
})

// ---- 弹幕层 ----
// settings: danmu_enabled / danmu_opacity / danmu_font_size / danmu_speed
// （缺失用默认：开 / 0.85 / 22px / 1×）。opacity 兼容 0-1 与 0-100 两种写法。
const clampNum = (v, lo, hi, dflt) => {
  const n = Number(v)
  return Number.isFinite(n) ? Math.min(hi, Math.max(lo, n)) : dflt
}
const danmuSettings = computed(() => {
  const s = store.settings || {}
  let opacity = s.danmu_opacity == null ? 0.85 : Number(s.danmu_opacity)
  if (opacity > 1) opacity /= 100
  return {
    enabled: s.danmu_enabled !== false,
    opacity: clampNum(opacity, 0.1, 1, 0.85),
    fontSize: clampNum(s.danmu_font_size, 12, 48, 22),
    speed: clampNum(s.danmu_speed, 0.5, 2.5, 1),
    style: ['scroll','top','bottom'].includes(s.danmu_style) ? s.danmu_style : 'scroll',
    font: s.danmu_font || 'Microsoft YaHei UI',
    color: /^#[0-9a-f]{6}$/i.test(s.danmu_color || '') ? s.danmu_color : '#FFFFFF',
    forceOverride: s.danmu_force_override === true,
    lineHeight: clampNum(s.danmu_line_height, 1, 2.5, 1.3),
  }
})
const danmuOn = ref(true)
let danmuOnTouched = false // 用户在播放页手动切换后，不再被 settings 迟到加载覆盖
const danmuStatus = ref('idle') // idle | loading | ok | none | error
const danmuCount = ref(0)
const danmuLayerEl = ref(null)
let danmuList = [] // 已排序 [{time_sec,text,color,mode}]，非响应式
let danmuClock = position.value // 媒体时钟（秒），rAF 推进、player-state 校准
let danmuSeq = 0
let danmuNoticeShown = false
let danmaku = null // weizhenye/Danmaku 实例（MIT，见 THIRD-PARTY.md）

// Danmaku 库的 media 模式需要 HTMLMediaElement；我们的画面在 mpv
// 子窗口里，没有 <video>。用假 media 垫片把 mpv 时钟喂给它：
// currentTime/paused/playbackRate getter + play/pause/seeking 事件，
// 轨道分配/防重叠/暂停/seek 重排全由库负责（替换 0.4.0 自研渲染）。
class FakeMedia extends EventTarget {
  get currentTime() { return danmuClock }
  get paused() { return !danmuOn.value || paused.value || buffering.value || !!error.value }
  get playbackRate() { return speed.value || 1 }
}
const fakeMedia = new FakeMedia()
function danmuSyncEvent() {
  fakeMedia.dispatchEvent(new Event(fakeMedia.paused ? 'pause' : 'play'))
}
watch([paused, buffering, error, danmuOn], danmuSyncEvent)
watch(() => store.settings?.danmu_enabled, (v) => {
  if (danmuOnTouched || v == null) return
  danmuOn.value = !!v
}, { immediate: true })

const danmuChipTitle = computed(() => {
  if (!danmuOn.value) return '弹幕已关，点击开启'
  return {
    loading: '弹幕匹配中…',
    ok: `弹幕已匹配 ${danmuCount.value} 条，点击关闭`,
    none: '未匹配到弹幕，点击关闭',
    error: '弹幕匹配失败，点击关闭',
    idle: '弹幕，点击关闭',
  }[danmuStatus.value]
})

function danmuColor(c) {
  if (typeof c === 'string' && /^#[0-9a-f]{6}$/i.test(c)) return c
  const n = Number(c)
  if (Number.isFinite(n) && n > 0) return `#${(n & 0xffffff).toString(16).padStart(6, '0')}`
  return '#ffffff'
}

function destroyDanmaku() {
  if (danmaku) { try { danmaku.destroy() } catch { /* noop */ } danmaku = null }
}

function buildDanmaku() {
  destroyDanmaku()
  if (!danmuLayerEl.value || !danmuList.length) return
  const { fontSize, speed: speedSetting, style: danmuStyle, font, color: danmuForceColor, forceOverride, lineHeight } = danmuSettings.value
  danmaku = new Danmaku({
    container: danmuLayerEl.value,
    media: fakeMedia,
    comments: danmuList.map((c) => ({
      text: String(c.text).replace(/\s+/g, ' ').slice(0, 120),
      mode: danmuStyle === 'top' ? 'top' : danmuStyle === 'bottom' ? 'bottom'
        : c.mode === 4 ? 'bottom' : c.mode === 5 ? 'top' : 'rtl',
      time: c.time_sec,
      style: {
        fontSize: `${fontSize}px`,
        fontFamily: font,
        lineHeight: String(lineHeight),
        color: forceOverride ? danmuForceColor : danmuColor(c.color),
        textShadow: '1px 0 2px rgba(0,0,0,.9),-1px 0 2px rgba(0,0,0,.9),0 1px 2px rgba(0,0,0,.9),0 -1px 2px rgba(0,0,0,.9)',
      },
    })),
    speed: 144 * speedSetting,
  })
  if (!danmuOn.value) danmaku.hide()
  danmuSyncEvent()
}
// 字号/速度设置变化时重建（播放中改设置即时生效）
watch(() => [danmuSettings.value.fontSize, danmuSettings.value.speed, danmuSettings.value.style, danmuSettings.value.font, danmuSettings.value.color, danmuSettings.value.forceOverride, danmuSettings.value.lineHeight], () => {
  if (danmuList.length) buildDanmaku()
})

function clearDanmu(atSec = 0) {
  danmuSeq++
  danmuList = []
  danmuCount.value = 0
  danmuStatus.value = 'idle'
  destroyDanmaku()
  danmuClock = atSec
}

// seek 后重排：时钟跳变 + seeking 事件，库自己清屏重排
function resetDanmuClock(t) {
  danmuClock = t
  fakeMedia.dispatchEvent(new Event('seeking'))
  danmuSyncEvent()
}

async function loadDanmu(item) {
  if (!item || typeof api.danmuMatch !== 'function') return
  const seq = ++danmuSeq
  danmuStatus.value = 'loading'
  // 剧集用剧名 + 集数匹配；电影用片名、集数 null
  const titleForMatch = item.type === 'Episode' ? (item.series_name || item.name) : item.name
  const episode = item.type === 'Episode' ? (item.episode_number ?? null) : null
  try {
    const match = await api.danmuMatch(titleForMatch, episode)
    if (seq !== danmuSeq || disposed) return // 切集/关闭后旧响应作废
    if (!match?.episode_id) { danmuStatus.value = 'none'; return }
    const comments = await api.danmuComments(match.episode_id)
    if (seq !== danmuSeq || disposed) return
    danmuList = (Array.isArray(comments) ? comments : [])
      .filter((c) => c && Number.isFinite(c.time_sec) && c.text)
      .sort((a, b) => a.time_sec - b.time_sec)
    danmuCount.value = danmuList.length
    danmuStatus.value = danmuList.length ? 'ok' : 'none'
    await nextTick()
    if (seq !== danmuSeq || disposed) return
    buildDanmaku()
  } catch (e) {
    if (seq !== danmuSeq || disposed) return
    // 匹配失败静默：只 console，整场最多一次小提示，不刷屏
    console.warn('[danmu] match failed', e)
    danmuStatus.value = 'error'
    if (!danmuNoticeShown) {
      danmuNoticeShown = true
      toast('弹幕匹配失败，已静默跳过')
    }
  }
}

function toggleDanmu() {
  danmuOnTouched = true
  danmuOn.value = !danmuOn.value
  if (!danmuOn.value) {
    danmaku?.hide()
  } else {
    danmaku?.show()
    if (danmuStatus.value !== 'ok' && danmuStatus.value !== 'loading') {
      loadDanmu(current.value)
    }
  }
  danmuSyncEvent()
  // 持久化到 settings（与设置页同一字段）；失败不打扰播放
  if (store.settings) {
    store.settings = { ...store.settings, danmu_enabled: danmuOn.value }
    api.setSettings(store.settings).catch(() => {})
  }
  pokeUi()
}

// rAF 推进媒体时钟（暂停/缓冲冻结，seek 由 resetDanmuClock 重排），
// Danmaku 库读 fakeMedia.currentTime 渲染，天然同步倍速。
let danmuRaf = 0
let danmuLastTs = 0
function danmuFrame(ts) {
  danmuRaf = requestAnimationFrame(danmuFrame)
  const dt = danmuLastTs ? Math.min(0.1, (ts - danmuLastTs) / 1000) : 0
  danmuLastTs = ts
  if (!danmuOn.value || paused.value || buffering.value || error.value) return
  danmuClock += dt * speed.value
}

const menuEl = ref(null)
const menuInset = ref(0)
watch(openMenu, async (m) => {
  if (!m) { menuInset.value = 0; reportRectBurst(); return }
  await nextTick()
  menuInset.value = (menuEl.value?.offsetHeight || 0) + 12
  reportRectBurst()
})
function onDocPointerDown(e) {
  if (!openMenu.value) return
  if (e.target?.closest?.('.menu-strip, .p-chip')) return
  openMenu.value = null
}

onMounted(async () => {
  api.setCaptionColor('player') // 播放页标题栏影院黑
  window.addEventListener('keydown', onKey)
  document.addEventListener('pointerdown', onDocPointerDown)
  window.addEventListener('resize', onWindowResize)
  document.addEventListener('fullscreenchange', reportRectBurst)
  if (videoArea.value && 'ResizeObserver' in window) {
    resizeObserver = new ResizeObserver(() => {
      reportRect()
      danmaku?.resize()
    })
    resizeObserver.observe(videoArea.value)
    danmaku?.resize()
  }
  danmuRaf = requestAnimationFrame(danmuFrame)
  unlisteners.push(await api.on('player-state', ({ payload }) => {
    if (disposed || !payload) return
    updateRate(payload)
    if (payload.position_sec != null && scrubbing.value == null) {
      // 弹幕时钟校准：大跳变（外部 seek/切集）重排，小漂移平滑靠拢
      const drift = payload.position_sec - danmuClock
      if (Math.abs(drift) > 2.5) resetDanmuClock(payload.position_sec)
      else danmuClock += drift * 0.5
    }
    if (scrubbing.value == null) position.value = payload.position_sec ?? position.value
    if (payload.duration_sec) duration.value = payload.duration_sec
    paused.value = !!payload.paused
    if (payload.volume != null) volume.value = payload.volume
    if (payload.speed != null) speed.value = payload.speed
    if (payload.audio_track != null) curAudio.value = payload.audio_track
    if (payload.subtitle_track != null) curSubtitle.value = payload.subtitle_track
    if (payload.secondary_subtitle_track != null) curSecondary.value = payload.secondary_subtitle_track
    buffering.value = !!payload.buffering
    if (payload.first_frame) firstFrameSeen = true
    if (payload.loaded && starting.value) {
      loaded.value = true
      starting.value = false
      buffering.value = false
      loadStuck.value = false; clearTimeout(loadStuckTimer)
      flushCmdQueue()
      armBlackWatchdog(current.value, Math.round(position.value * 10_000_000), null, playSeq)
    }
  }))
  unlisteners.push(await api.on('media-key', ({ payload }) => { if (disposed) return; if (payload?.action === 'toggle') togglePause(); else if (payload?.action === 'next' && nextItem.value) playNext() }))
  unlisteners.push(await api.on('player-escape', () => { if (disposed) return; if (openMenu.value) openMenu.value = null; else exit() }))
  unlisteners.push(await api.on('player-ended', () => {
    if (disposed) return
    if (nextItem.value) playNext()
    else exit()
  }))
  unlisteners.push(await api.on('player-error', ({ payload }) => {
    if (disposed || leaving) return
    error.value = payload?.message || '播放出错'
    toast(error.value, 'error')
    buffering.value = false
    starting.value = false
    cmdQueue = []
    showUi.value = true
  }))
  await start(props.item, { startTicks: props.startTicks, sourceId: props.mediaSourceId })
})

onBeforeUnmount(() => {
  disposed = true
  api.setCaptionColor(store.settings?.theme === 'dark' ? 'dark' : 'light')
  document.removeEventListener('pointerdown', onDocPointerDown)
  clearTimeout(hideTimer)
  clearTimeout(blackTimer)
  clearTimeout(resizeTrailTimer)
  cancelAnimationFrame(danmuRaf)
  destroyDanmaku()
  api.playerThumb(-1, 0, 0)
  window.removeEventListener('keydown', onKey)
  window.removeEventListener('resize', onWindowResize)
  document.removeEventListener('fullscreenchange', reportRectBurst)
  resizeObserver?.disconnect()
  unlisteners.forEach((fn) => { try { fn() } catch { /* noop */ } })
  bifUrls.forEach((u) => URL.revokeObjectURL(u))
  api.stopPlayer().catch(() => {})
})
</script>

<template>
  <div ref="rootEl" class="player" :class="{ 'show-ui': showUi }" @mousemove="pokeUi">
    <div class="p-top-hot" aria-hidden="true" @mouseenter="pokeUi" @mousemove="pokeUi" />
    <div class="p-bottom-hot" aria-hidden="true" @mouseenter="pokeUi" @mousemove="pokeUi" />
    <!-- 顶栏（布局空间，mpv 矩形之外） -->
    <header class="p-top" data-tauri-drag-region>
      <button class="p-capsule back" title="返回 (Esc)" aria-label="返回" @click="exit">‹ {{ title }}<template v-if="subtitle"> · {{ subtitle }}</template></button>
      <span class="p-spacer" data-tauri-drag-region />
      <span v-if="api.isMock" class="p-capsule static">演示播放</span>
      <!-- 加载/缓冲时速率只在中央加载层显示，顶栏徽标隐藏避免重复；无数据不渲染 -->
      <span v-if="rateLabel && !buffering && !error" class="p-capsule static rate-badge" title="实时下载速率 / 缓冲时长">{{ rateLabel }}</span>
      <WindowControls class="on-dark" />
    </header>

    <div class="p-middle">
      <div
        ref="videoArea" class="video-area"
        @click="togglePause" @dblclick="toggleFullscreen"
        @wheel.prevent="setVolume(volume + (Math.sign(-$event.deltaY) * 5))"
      >
        <div v-if="api.isMock" class="mock-stage">
          <img decoding="async"
            v-if="current.backdrop_url || current.poster_url" class="mock-bg"
            :src="current.backdrop_url || current.poster_url" alt=""
          />
          <div class="mock-shade" />
          <div class="mock-center">
            <div class="mt">{{ title }}</div>
            <div class="ms">{{ subtitle || '壹EMBY PLAYER' }}</div>
            <button v-if="paused" class="big-play" aria-label="播放" @click.stop="togglePause">▶</button>
          </div>
        </div>
        <!-- 弹幕层：Danmaku 库渲染进此容器，pointer-events none 不挡点击/滚轮 -->
        <div
          ref="danmuLayerEl" class="danmu-layer" aria-hidden="true"
          :style="{ opacity: danmuSettings.opacity }"
        />
        <div v-if="buffering && !error" class="buffering">
          <div class="load-brand" role="status" aria-label="正在加载影片">
            <div class="load-logo" aria-hidden="true">壹</div>
            <div class="load-bar" aria-hidden="true"><i /></div>
            <p class="load-meta">{{ starting ? '正在加载影片…' : '缓冲中…' }}<template v-if="rateLabel"> {{ rateLabel }}</template></p>
            <template v-if="loadStuck">
              <p class="load-meta">画面长时间未出现，可能是线路卡住或解码异常</p>
              <div style="display:flex;gap:12px">
                <button class="btn primary" @click="start(current, { startTicks: Math.round(position * 10_000_000) })">重试播放</button>
                <button class="btn" @click="exit">返回</button>
              </div>
            </template>
          </div>
        </div>
        <div v-if="error" class="p-error" @click.stop>
          <div class="box glass">
            <h2>播放失败</h2>
            <p>{{ error }}</p>
            <div style="display:flex;gap:12px;justify-content:center">
              <button class="btn primary" @click="start(current, { startTicks: Math.round(position * 10_000_000) })">重试</button>
              <button class="btn" @click="exit">返回</button>
            </div>
          </div>
        </div>
      </div>

      <!-- 右侧选集队列（独立列，不压 mpv 窗口；收起后 rect 变化上报） -->
      <aside v-if="queueItems.length > 1" class="p-queue" :class="{ closed: !queueOpen }">
        <div class="queue-inner">
          <div class="queue-head">
            <div>
              <b>选集队列</b>
              <small>{{ title }} · 共 {{ queueItems.length }} 集 · 自动下一集</small>
            </div>
            <button class="queue-close" title="收起队列 (Q)" aria-label="收起选集队列" @click="toggleQueue">收起 ›</button>
          </div>
          <div ref="queueListEl" class="queue-list">
            <button
              v-for="(ep, i) in queueItems" :key="ep.id" class="queue-item"
              :class="{ current: i === currentIndex }" :style="{ '--i': Math.min(i, 12) }"
              :title="epTitle(ep)" :aria-label="epTitle(ep)"
              :aria-current="i === currentIndex ? 'true' : undefined"
              @click="i !== currentIndex && playAt(i)"
            >
              <span class="q-thumb">
                <img decoding="async" v-if="ep.poster_url || ep.backdrop_url" :src="ep.poster_url || ep.backdrop_url" alt="" loading="lazy" />
                <span
                  v-else class="poster-empty"
                  :style="{ '--ph-hue': placeholderHue(ep.series_name || ep.name) }"
                ><span class="ph-title">{{ ep.series_name || ep.name }}</span></span>
                <i v-if="ep.progress_pct != null" class="q-progress">
                  <b :style="{ width: Math.min(100, ep.progress_pct) + '%' }" />
                </i>
              </span>
              <span class="q-info">
                <span class="q-t" :title="epTitle(ep)">{{ epTitle(ep) }}</span>
                <span class="q-s">
                  <template v-if="i === currentIndex">播放中</template>
                  <template v-else-if="ep.played">已看</template>
                  <template v-else-if="ep.runtime_min">{{ ep.runtime_min }} 分钟</template>
                </span>
              </span>
              <span v-if="ep.played && i !== currentIndex" class="q-check">✓</span>
            </button>
          </div>
        </div>
      </aside>
    </div>

    <!-- 底栏（布局空间，高度恒定）：进度 + 控件胶囊。
         时轴预览/菜单条/跳过片头都不占布局（见 scoped style）：
         预览与菜单是底栏内部的绝对定位覆盖层——不能浮到视频区上方，
         HTML 浮层会被 mpv 原生子窗口盖住（airspace）；也不能展开挤压
         p-middle，否则 video rect 跳变、视频被推上去。 -->
    <footer class="p-bottom" @click.stop>
      <div class="preview-zone" :class="{ open: previewVisible }">
        <div
          v-if="previewVisible" class="trick-preview"
          :class="{ 'time-only': !previewHasImg }"
          :style="{ left: `clamp(96px, ${hoverPct}%, calc(100% - 96px))` }"
        >
          <div
            v-if="previewHasImg && trickplay.kind === 'tiles'"
            class="trick-img" :style="tilePreviewStyle"
          />
          <img decoding="async"
            v-else-if="previewHasImg && trickplay.kind === 'bif'"
            class="trick-img" :src="bifPreviewUrl" alt=""
            :style="{ aspectRatio: previewAspect }"
          />
          <div class="trick-time">{{ fmtClock(hoverTime) }}</div>
        </div>
      </div>

      <div class="seek-row">
        <span class="p-time">{{ fmtClock(shownPosition) }}</span>
        <div
          ref="seekEl" class="seek-bar" role="slider" tabindex="0"
          aria-label="播放进度" aria-valuemin="0" :aria-valuenow="Math.round(shownPosition)"
          :aria-valuemax="Math.round(duration)"
          :aria-valuetext="`${fmtClock(shownPosition)} / ${fmtClock(duration)}`"
          @keydown="onSeekKey"
          @pointermove="onSeekMove" @pointerdown="onSeekDown"
          @pointerup="onSeekUp" @pointerleave="onSeekLeave"
        >
          <div class="seek-track">
            <div
              v-if="introRange && duration" class="seek-intro"
              :style="{
                left: (introRange.start / duration * 100) + '%',
                width: ((introRange.end - introRange.start) / duration * 100) + '%',
              }"
              title="片头"
            />
            <div class="seek-fill" :style="{ width: fillPct + '%' }" />
            <span
              v-for="(ch, i) in chapters" :key="i" class="seek-chapter"
              :style="{ left: duration ? (ch.start_sec / duration * 100) + '%' : '0%' }"
              :title="`${ch.name || '章节'} ${fmtClock(ch.start_sec || 0)}`"
            />
          </div>
          <div class="seek-thumb" :style="{ left: fillPct + '%' }" />
          <div v-if="hoverTime != null" class="seek-hover-dot" :style="{ left: hoverPct + '%' }" />
        </div>
        <span class="p-time dim">{{ fmtClock(duration) }}</span>
      </div>

      <div class="p-controls">
        <button class="p-btn" title="后退 10 秒 (←)" aria-label="后退 10 秒" @click="seekBy(-10)">↺<span class="lbl">10</span></button>
        <button class="p-btn play-main" :title="paused ? '播放 (空格)' : '暂停 (空格)'" :aria-label="paused ? '播放' : '暂停'" @click="togglePause">
          {{ paused ? '▶' : '❚❚' }}
        </button>
        <button class="p-btn" title="前进 10 秒 (→)" aria-label="前进 10 秒" @click="seekBy(10)">↻<span class="lbl">10</span></button>
        <button v-if="nextItem" class="p-btn" title="下一集 (N)" aria-label="下一集" @click="playNext">⏭</button>
        <!-- 跳过片头进控件行（原独立行会展开挤压视频）；电影不显示 p-now -->
        <button v-if="showSkipIntro" class="skip-intro" aria-label="跳过片头" @click="skipIntro">跳过片头 ⏭ <small>(S)</small></button>
        <span v-if="subtitle" class="p-now" :title="subtitle">{{ subtitle }}</span>

        <span class="p-spacer" />

        <button
          class="p-chip" :class="{ on: danmuOn }" :title="danmuChipTitle"
          aria-label="弹幕开关" :aria-pressed="danmuOn" @click="toggleDanmu"
        >弹幕 {{ danmuOn ? '开' : '关' }}</button>
        <button
          class="p-chip" :class="{ on: anime4kState !== 'off' && anime4kState !== 'auto' }"
          title="Anime4K (A 循环切换)" aria-label="Anime4K 档位" :aria-expanded="openMenu === 'anime4k'" @click="toggleMenu('anime4k')"
        >Anime4K · {{ anime4kLabel }}</button>
        <button class="p-chip" :class="{ on: curSubtitle !== -1 }" title="双字幕" aria-label="字幕与双字幕" :aria-expanded="openMenu === 'subtitle'" @click="toggleMenu('subtitle')">
          {{ subtitleLabel }}
        </button>
        <button class="p-chip" title="音轨" aria-label="音轨" :aria-expanded="openMenu === 'audio'" @click="toggleMenu('audio')">{{ audioLabel }}</button>
        <button class="p-chip" title="截图 (P)" aria-label="截图" :disabled="screenshotBusy" @click="screenshot">
          📷 {{ screenshotBusy ? '截图中…' : '截图' }}
        </button>
        <button class="p-chip" title="倍速" aria-label="播放速度" :aria-expanded="openMenu === 'speed'" @click="toggleMenu('speed')">{{ speed }}×</button>
        <div class="vol-wrap">
          <button class="p-btn" title="音量 (↑/↓，M 静音)" :aria-label="volume ? '静音' : '取消静音'" @click="setVolume(volume ? 0 : 80)">
            {{ volume === 0 ? '🔇' : volume < 50 ? '🔉' : '🔊' }}
          </button>
          <input
            type="range" min="0" max="100" :value="volume" aria-label="音量"
            @input="setVolume(Number($event.target.value))"
          />
        </div>
        <button
          v-if="queueItems.length > 1" class="p-chip" :class="{ on: queueOpen }"
          title="选集队列 (Q)" aria-label="选集队列" :aria-expanded="queueOpen" @click="toggleQueue"
        >队列</button>
        <button class="p-btn" title="全屏 (F)" aria-label="全屏" @click="toggleFullscreen">⛶</button>
      </div>

      <!-- 菜单条：底栏内部绝对定位覆盖层（scoped style），不占布局、
           不进 mpv 矩形；覆盖控件行，故自带关闭钮（Esc 亦可关） -->
      <div
        v-if="openMenu" ref="menuEl" class="menu-strip popover"
        :class="{ tuner: openMenu === 'speed' || openMenu === 'anime4k' }"
      >
        <template v-if="openMenu === 'anime4k'">
          <span class="ms-title">ANIME4K 超分</span>
          <Anime4kPicker
            :model-value="anime4kState" :restore="a4kRestore" :enhance="a4kEnhance"
            @update:model-value="setAnime4k"
            @update:restore="(v) => toggleA4kOpt('restore', v)"
            @update:enhance="(v) => toggleA4kOpt('enhance', v)"
          />
        </template>
        <template v-else-if="openMenu === 'speed'">
          <span class="ms-title">播放速度</span>
          <button v-for="s in SPEEDS" :key="s" :class="{ on: speed === s }" :aria-pressed="speed === s" :aria-label="`${s} 倍速`" @click="setSpeed(s)">{{ s }}×</button>
        </template>
        <template v-else-if="openMenu === 'audio'">
          <span class="ms-title">音轨</span>
          <span v-if="!mediaSource?.audio_tracks?.length" class="ms-empty">无可选音轨信息</span>
          <button
            v-for="tr in mediaSource?.audio_tracks || []" :key="tr.index"
            :class="{ on: curAudio === tr.index }" :aria-pressed="curAudio === tr.index"
            :title="trackLabel(tr, '音轨')" @click="setAudio(tr.index)"
          >{{ trackLabel(tr, '音轨') }}<small>{{ [tr.codec, tr.channels ? tr.channels + ' 声道' : ''].filter(Boolean).join(' · ') }}</small></button>
        </template>
        <template v-else-if="openMenu === 'subtitle'">
          <div class="ms-group">
            <span class="ms-title">主字幕</span>
            <div class="ms-chips">
              <button :class="{ on: curSubtitle === -1 }" :aria-pressed="curSubtitle === -1" @click="setSubtitle(-1)">关闭</button>
              <button
                v-for="tr in mediaSource?.subtitle_tracks || []" :key="tr.index"
                :class="{ on: curSubtitle === tr.index }" :aria-pressed="curSubtitle === tr.index"
                :title="trackLabel(tr, '字幕')" @click="setSubtitle(tr.index)"
              >{{ trackLabel(tr, '字幕') }}<small>{{ [tr.codec, tr.is_external ? '外挂' : ''].filter(Boolean).join(' · ') }}</small></button>
              <span v-if="!mediaSource?.subtitle_tracks?.length" class="ms-empty">无字幕轨</span>
            </div>
          </div>
          <div class="ms-divider" />
          <div class="ms-group">
            <span class="ms-title">副字幕</span>
            <div class="ms-chips">
              <button :class="{ on: curSecondary === -1 }" :aria-pressed="curSecondary === -1" @click="setSecondary(-1)">关闭</button>
              <button
                v-for="tr in mediaSource?.subtitle_tracks || []" :key="tr.index"
                :class="{ on: curSecondary === tr.index }" :aria-pressed="curSecondary === tr.index"
                :title="trackLabel(tr, '字幕')" @click="setSecondary(tr.index)"
              >{{ trackLabel(tr, '字幕') }}<small>{{ [tr.codec, tr.is_external ? '外挂' : ''].filter(Boolean).join(' · ') }}</small></button>
              <span v-if="!mediaSource?.subtitle_tracks?.length" class="ms-empty">无字幕轨</span>
            </div>
          </div>
          <button class="ms-done" @click="openMenu = null; pokeUi()">完成</button>
        </template>
        <button v-if="openMenu !== 'subtitle'" class="ms-done" aria-label="关闭菜单" @click="openMenu = null; pokeUi()">关闭 ✕</button>
      </div>
    </footer>
  </div>
</template>

<style scoped>
/* 0.4.0 播放页布局恒定化（不碰 styles.css，scoped 覆盖）：
   底栏高度恒定，预览/菜单/跳过片头一律不改变 p-middle 高度，
   video rect 不再因 UI 展开跳变（视频被推上去的根因之一）。
   airspace 权衡：浮层不能伸进视频区（mpv 原生子窗口会盖住 HTML），
   所以预览缩小后与菜单一起做底栏内部覆盖层，代价是展开时短暂
   遮住控件行——hover 预览/开菜单时本来就不点控件，可接受；
   换来的是零常驻高度预留（固定预留 118px 会永久吃掉视频高度）。 */
.p-bottom { position: relative; flex: 0 0 auto; }
.seek-row { height: 36px; }
.p-controls {
  height: 52px; flex-wrap: nowrap;
  overflow-x: auto; overflow-y: hidden; scrollbar-width: none;
}
.p-controls::-webkit-scrollbar { display: none; }
.p-controls .p-chip { min-width: 0; flex-shrink: 1; }
.p-controls .p-now { min-width: 0; flex-shrink: 1; }
.p-controls .skip-intro { min-height: 36px; padding: 7px 16px; white-space: nowrap; flex: 0 0 auto; }
.vol-wrap { flex: 0 1 auto; min-width: 0; }
.vol-wrap input[type="range"] { width: 64px; min-width: 36px; }

/* 时轴预览：底栏内覆盖（原 .preview-zone.open 展开 118px 挤视频） */
.preview-zone {
  position: absolute; left: 22px; right: 22px; top: 0; bottom: 0;
  height: auto; pointer-events: none; z-index: 9;
}
.preview-zone.open { height: auto; }
.trick-preview { width: 136px; bottom: 4px; }
.trick-time { padding: 3px 0 4px; font-size: 11px; }

/* 菜单条：底栏内覆盖（原在布局流里展开挤视频），内部滚动 */
.menu-strip.popover {
  position: absolute; right: 22px; left: auto;
  width: min(560px, calc(100% - 44px));
  bottom: calc(100% + 10px); /* 向上展开覆盖视频区下沿 */
  margin-top: 0; max-height: 46vh; padding: 12px 14px;
  align-content: flex-start; z-index: 20;
  box-shadow: 0 18px 48px rgba(0, 0, 0, 0.55);
}
.trick-preview.time-only { width: auto; min-width: 64px; }
.trick-preview.time-only .trick-time { padding: 5px 12px 6px; font-size: 12.5px; }
.loading-pill { display: inline-flex; align-items: center; gap: 8px; }
.spinner.small {
  width: 14px; height: 14px; border-width: 2px; margin: 0; flex: 0 0 auto;
}
.menu-strip button { min-height: 34px; padding: 5px 12px; }

.rate-badge { font-variant-numeric: tabular-nums; white-space: nowrap; }

/* 弹幕层 */
.danmu-layer {
  position: absolute; inset: 0; z-index: 3;
  overflow: hidden; pointer-events: none;
  font-weight: 600; line-height: 1.4;
}
.danmu-layer > div { font-weight: 600; line-height: 1.4; }
</style>

<style scoped>
/* 0.6.1 底部唤出热区：底栏隐藏时 pointer-events 关闭，视频区 mousemove
   被 mpv 子窗口吞掉，靠底部条接鼠标（与顶部热区对称） */
.p-bottom-hot {
  position: absolute; bottom: 0; left: 0; right: 0; height: 28px; z-index: 8;
}
.player.show-ui .p-bottom-hot { pointer-events: none; }
.menu-strip.popover .a4k-picker { width: 100%; }
</style>
