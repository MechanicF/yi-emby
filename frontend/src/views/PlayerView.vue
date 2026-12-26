<script setup>
import { ref, computed, watch, onMounted, onBeforeUnmount, nextTick } from 'vue'
import { storeToRefs } from 'pinia'
import { usePlaybackStore } from '../stores/playback.js'
import { api } from '../api/client.js'
import { useAppStore } from '../stores/app.js'
import { toast } from '../utils/toast.js'
const store = useAppStore()
const goBack = store.goBack
import WindowControls from '../components/WindowControls.vue'
import Anime4kPicker from '../components/Anime4kPicker.vue'
import FallbackImg from '../components/FallbackImg.vue'
import { buildDanmuAss } from '../utils/danmuAss.js'
import { danmuFrozen, thinDanmuForDom, danmuSafeInset } from '../utils/danmuGuard.js'
import Danmaku from 'danmaku/dist/esm/danmaku.dom.js'
import {
  fmtClock, episodeShort, epTitle, displayTitle,
  trackLabel, trackShort, ANIME4K_OPTIONS, anime4kLabelOf, normalizeAnime4k,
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

// 播放核心状态收进 Pinia playback store（0.6.15）；队列/菜单/弹幕
// 等页面临时状态仍留本地。storeToRefs 保持模板与逻辑写法不变。
const playback = usePlaybackStore()
playback.resetFor(props.item, { startTicks: props.startTicks, title: displayTitle(props.item) })
const { title, position, duration, paused, volume, speed, buffering, phase, error } = storeToRefs(playback)
const starting = ref(true) // start() 到 mpv file-loaded 之间
const loadStuck = ref(false) // mpv 长时间无画面（黑屏卡死）提示
let loadStuckTimer = null
function armLoadStuck() {
  clearTimeout(loadStuckTimer); loadStuck.value = false
  loadStuckTimer = setTimeout(() => { if (starting.value && !firstFrameSeen && textureDrawn.value <= drawnBaseline) loadStuck.value = true }, 25000)
}
const loaded = ref(false)
let cmdQueue = [] // 加载期操作排队，loaded 后顺序执行（seek 只留最新）
// beta.3：画面已出证据多路清加载层。真机日志：续播 seek 时
// file-loaded 16s 后才到，帧/字幕先出，单等 loaded 必误报。
// drawn 是 preload 累计计数，每次 start 记基线防上一集误清。
let drawnBaseline = 0
let lastSnapPos = null
let lastSnapAt = 0 // 最近 player-state 到达时刻（看门狗判快照链是否活着）
function clearStarting(armWatchdog = false) {
  if (!starting.value) return
  firstFrameSeen = true
  loaded.value = true
  starting.value = false
  buffering.value = false
  loadStuck.value = false; clearTimeout(loadStuckTimer)
  flushCmdQueue()
  if (armWatchdog) armBlackWatchdog(current.value, Math.round(position.value * 10_000_000), null, playSeq)
}
// 0.6.6 状态机快照：phase/seq/generation 来自 sidecar 单一事实源，
// 前端只读快照、不再散落事件推断；旧快照（同代 seq 不增/旧代）丢弃
let snapGen = -1
let snapSeq = -1
const pendingPause = ref(null) // 已发未确认的暂停意图（连点按意图取反；图标即时反馈，快照确认后清）
let pendingPauseTimer = 0
const showUi = ref(true)
const openMenu = ref(null) // speed | audio | subtitle | anime4k
const anime4kState = ref(props.anime4k)
const mediaSource = ref(null)
const chapters = ref([])
const scrubbing = ref(null)
const videoArea = ref(null)
const rootEl = ref(null)
const queueListEl = ref(null)
const screenshotBusy = ref(false)
// 播放引擎（0.7.0-beta.1）：texture=canvas 纹理层，wid=旧子窗口。
// 初值取设置，play 返回的 engine 为准；回退事件切 wid 并 toast。
const engine = ref(store.settings?.playback_engine === 'wid' ? 'wid' : 'texture')
const textureDiag = ref(null)
let diagGenFloor = -1 // 切集前诊断代次：旧代 diag 迟到不回填新集徽标
let lastDiagAt = 0
let diagWaitSince = 0 // 本集开始等 diag 的时刻：代次重置逃逸用
const diagStale = ref(false) // diag 断流 >3.5s 明示，不拿「-fps」装有数据（0.7.1）
const textureDrawn = ref(0)
let textureDrawnTimer = null
const engineLabel = computed(() => engine.value === 'texture' ? '纹理引擎' : '兼容引擎')
const engineBadgeText = computed(() => {
  if (engine.value !== 'texture') return engineLabel.value
  const d = textureDiag.value
  if (!d) return '纹理引擎 · 诊断中…'
  if (diagStale.value) return '纹理引擎 · 诊断中断'
  // 起播/缓冲期 diag 已到但属性还没落地（真机 main.log：前 30s
  // frames=0、fps 空、hwdec 只有请求值 auto-safe）：如实显示状态，
  // 不许拼出「auto-safe · -fps」这种占位样徽标（0.7.2）。
  if (!d.vfFps || !(d.frames > 0)) return starting.value || buffering.value ? '纹理引擎 · 缓冲中…' : '纹理引擎 · 诊断中…'
  const hw = d.hwdecActual && d.hwdecActual !== 'no' ? d.hwdecActual
    : d.hwdecActual === 'no' ? '软解' : ''
  const fps = Math.round(parseFloat(d.vfFps)) || d.vfFps
  return `纹理引擎${hw ? ' · ' + hw : ''} · ${fps}fps · 丢帧${d.frameDrop || 0}`
})
// 暂停图标即时反馈：意图先行显示，快照确认后 pendingPause 清空回事实源。
// 此前图标只等快照，快照迟到时点暂停看似无反应（beta.3 真机）。
const displayPaused = computed(() => pendingPause.value ?? paused.value)
const textureDiagTitle = computed(() => {
  const d = textureDiag.value
  if (!d) return engineLabel.value
  const init = d.init || {}
  return [
    `backend=${init.backend || '-'} sharedTexture=${init.sharedTexture} hdrSupported=${init.hdrSupported}`,
    `hwdec=${d.hwdecCurrent || '-'} codec=${d.videoCodec || '-'} vf-fps=${d.vfFps || '-'} display-fps=${d.displayFps || '-'}`,
    `dropped=${d.frameDrop || '-'} vo-dropped=${d.voDrop || '-'} frames=${d.frames} drawn=${textureDrawn.value}`,
    `候选 ${((d.candidateIndex || 0) + 1)}/${d.candidateCount || '-'} Anime4K=${d.glsl ? '开' : '关'}`,
    `aid=${d.aid ?? '-'} audio=${d.audioCodec || '-'} ${d.audioParams || ''} ao=${d.ao || '-'} vol=${d.volume ?? '-'} mute=${d.mute ?? '-'}`,
    `cache-speed=${Math.round(d.cacheSpeedBps || 0)}B/s buffer=${(d.bufferSec || 0).toFixed(1)}s`,
    d.videoParams ? `video-params=${d.videoParams}` : '',
    d.importErr ? `importErr=${d.importErr}` : '',
    d.sendErr ? `sendErr=${d.sendErr}` : '',
  ].filter(Boolean).join('\n')
})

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
// 预加载/缓冲段：buffer_sec 是当前位置前方已缓存秒数，此前只进速率徽标、
// 进度条没画缓冲段，用户看不到预加载到哪（beta.4 真机）。
const bufferedPct = computed(() => {
  if (!duration.value || bufferSec.value == null) return fillPct.value
  return Math.min(100, Math.max(fillPct.value, ((position.value + Math.max(0, bufferSec.value)) / duration.value) * 100))
})
const nextItem = computed(() => queueItems.value[currentIndex.value + 1] || null)
// 右上角实时速率徽标：player-state 的 cache_speed_bps / buffer_sec。
// EMA 平滑 + UI 最多约 1 秒刷新一次，防数字跳动；无数据「↓ --」。
const rateBps = ref(null)
const bufferSec = ref(null)
const cacheIdle = ref(false)
const cacheEof = ref(false)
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
  if ('cache_idle' in payload) cacheIdle.value = !!payload.cache_idle
  if ('cache_eof' in payload) cacheEof.value = !!payload.cache_eof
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
  cacheIdle.value = false
  cacheEof.value = false
  rateUiAt = 0
}
// 无速率数据时返回空串：不显示「↓ --」占位，徽标与加载文案都不渲染速率段
const rateLabel = computed(() => {
  const v = rateBps.value
  if (v == null) return ''
  // 缓冲已满/全片已缓存时下载速率本就为 0，如实标状态不装 0 B/s 故障
  if (v < 1024 && cacheEof.value) return `已全片缓存 · 缓冲 ${Math.round(bufferSec.value || 0)}s`
  if (v < 1024 && cacheIdle.value && (bufferSec.value || 0) >= 10) return `缓冲已满 ${Math.round(bufferSec.value)}s`
  if (v < 1024 && paused.value) return bufferSec.value != null ? `缓冲 ${Math.round(bufferSec.value)}s` : ''
  if (v < 1024) return '' // 起播首秒速率采样为 0 不是真网速，显示测速中不装 0 B/s（0.7.3）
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
const closing = ref(false) // 关闭瞬间清黑层（0.6.21），不等停播返回

// 切桌面/最小化/Alt-Tab 回来控制条消失（0.6.4/0.6.20）：失焦时隐藏
// 计时照常跑完，回来后 mousemove 被 mpv 子窗吞掉无法唤出。焦点/可见性
// 恢复一律重显控制条并给更长停留（6s，鼠标在视频区时 DOM 收不到
// mousemove，3s 太短没来得及移到热区就又消失）；失焦暂停计时。
// 0.6.20 根因补强：恢复时 mpv 子窗占焦点，主窗 focused=false，
// 旧 window-state 处理把 restore 当失焦只清计时不重显——见下方监听。
let restorePokeTimers = []
// 0.6.23 迟到 blur 守卫：恢复瞬间焦点常转到 mpv 子窗，主窗随后收到
// blur——这不是用户切走，不能清掉恢复补显/暂停计时把控件打回隐藏。
// 恢复后 2.5s 内的 blur 一律忽略（真 Alt-Tab 切走也只是让 6s 停留
// 计时在后台跑完，回来时 restore/focus 会重新补显，无副作用）。
// minimize/hide/visibility hidden 是确定的切走，不受守卫影响。
let restoreGuardUntil = 0
function onFocusRestore() {
  if (disposed || leaving) return
  restoreGuardUntil = Date.now() + 2500
  pokeUi(6000)
  reportRectBurst()
  // 焦点事件可能早于窗口真正可见/重绘，再补两次重显兜底；
  // 补显时一并强制重贴 rect（子窗可能在恢复动画后才被撑满）
  restorePokeTimers.forEach(clearTimeout)
  restorePokeTimers = [350, 1200].map((ms) => setTimeout(() => {
    if (!disposed && !leaving && !document.hidden) { pokeUi(6000); reportRect(true) }
  }, ms))
}
function onBlurPause(source = 'blur') {
  if (source === 'blur' && Date.now() < restoreGuardUntil) return
  clearTimeout(hideTimer)
  restorePokeTimers.forEach(clearTimeout)
  restorePokeTimers = []
}
function onWindowBlur() { onBlurPause('blur') }
function onVisibility() { if (document.hidden) onBlurPause('hide'); else onFocusRestore() }
function onPointerMove() { pokeUi() } // 不能直传 pokeUi：event 会被当 holdMs
function pokeUi(holdMs = 3000) {
  if (!Number.isFinite(holdMs)) holdMs = 3000
  showUi.value = true
  clearTimeout(hideTimer)
  clearTimeout(blackTimer)
  hideTimer = setTimeout(() => {
    if (!paused.value && !openMenu.value && !error.value) showUi.value = false
  }, holdMs)
}

// rect 上报：rAF 合并同帧多次调用（防抖）+ 变化才上报（去重）。
// 队列折叠动画期间 ResizeObserver 每帧触发，mpv 跟随动画平滑缩放；
// 静止时重复调用零 invoke。burst 在关键时机多点补报兜底
// （动画/全屏切换的最终尺寸可能晚于单次测量）。
// 0.6.23 切窗根因：切窗回来 DOM rect 没变，去重把 burst 全部挡掉，
// 后端收不到重贴指令，mpv 子窗被系统撑满客户区后盖住顶/底栏且
// 再也贴不回去。force=true 绕过去重强制上报（后端 set_video_rect
// 每次都 apply，changed 只管日志，无后端去重挡路；停播后后端
// rect_accepting/epoch 守卫拒绝，不会复活已关闭子窗）。
let lastRectKey = ''
let rectQueued = false
let rectForcePending = false
function reportRect(force = false) {
  if (disposed || leaving) return
  if (rectQueued) { if (force) rectForcePending = true; return }
  rectQueued = true
  requestAnimationFrame(() => {
    rectQueued = false
    const forced = force || rectForcePending
    rectForcePending = false
    if (disposed || leaving || !videoArea.value) return
    const r = videoArea.value.getBoundingClientRect()
    const rect = {
      x: Math.round(r.x), y: Math.round(r.y),
      width: Math.round(r.width),
      // 0.6.2：菜单走独立置顶浮层窗口覆盖视频，rect 恒定不收高
      height: Math.round(r.height),
    }
    if (rect.width <= 0 || rect.height <= 0) return
    const key = `${rect.x},${rect.y},${rect.width},${rect.height}`
    if (key === lastRectKey && !forced) return
    lastRectKey = key
    api.setVideoRect(rect).catch(() => { /* rect 上报绝不打断播放 UI */ })
  })
}
// burst 一律强制：关键时机（恢复/全屏/缩放收尾）DOM rect 往往没变，
// 强制上报才能把可能被撑满/移位的子窗重贴回视频区。
function reportRectBurst() {
  for (const ms of [0, 80, 200, 400, 900]) setTimeout(() => reportRect(true), ms)
}
let resizeTrailTimer = null
function onWindowResize() {
  if (openMenu.value) anchorMenu(openMenu.value, document.querySelector(MENU_CHIPS[openMenu.value]))
  reportRect()
  clearTimeout(resizeTrailTimer)
  resizeTrailTimer = setTimeout(() => {
    reportRectBurst()
    // wid 浮层菜单是原生窗，缩放后须重锚（DS P3），DOM 菜单已即时 anchor
    if (openMenu.value && useOverlayMenu.value) showOverlayMenu()
  }, 250)
}
// 0.6.23 周期兜底校正：播放页存活且页面可见时每 1.5s 强制重贴一次。
// 子窗被系统/驱动在任何未预见时机撑满或移位，最迟 1.5s 自愈；
// IPC 成本一次 invoke/1.5s 可忽略。leaving/disposed/页面隐藏时不发，
// 后端 rect_accepting 守卫兜底，停播后绝不复活子窗（0.6.21 黑层）。
let rectHealTimer = null
function startRectHeal() {
  stopRectHeal()
  rectHealTimer = setInterval(() => {
    if (disposed || leaving || document.hidden || error.value) return
    reportRect(true)
  }, 1500)
}
function stopRectHeal() {
  if (rectHealTimer) { clearInterval(rectHealTimer); rectHealTimer = null }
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
// Emby 轨道 Index 是绝对流序号，mpv aid/sid 是同类轨道序数（1 起）。
// 此前混用：音频不在流 1 的文件（如 video0/sub1/audio2）会把 aid 设到
// 不存在的轨道导致无声（beta.3 特定视频无声）；字幕同理。UI 状态仍存
// Emby Index，下发时翻译成序数，快照回报时反向翻译。
function mpvOrdinal(tracks, embyIndex) {
  if (embyIndex == null || embyIndex < 0) return -1
  const i = (tracks || []).findIndex((t) => t.index === embyIndex)
  return i >= 0 ? i + 1 : -1
}
function embyIndexFromOrdinal(tracks, ordinal) {
  if (ordinal == null || ordinal < 1) return -1
  return tracks?.[ordinal - 1]?.index ?? -1
}
async function applyTrackChoices() {
  const ms = mediaSource.value
  if (!ms) return
  // 显式下发最终选择（含默认值与副字幕关闭），UI 与 mpv 一致（DS P2-2）
  if (curAudio.value != null) await cmd('audio_track', mpvOrdinal(ms.audio_tracks, curAudio.value))
  await cmd('subtitle_track', mpvOrdinal(ms.subtitle_tracks, curSubtitle.value))
  await cmd('secondary_subtitle_track', mpvOrdinal(ms.subtitle_tracks, curSecondary.value))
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
  drawnBaseline = window.yiemby?.textureStats?.().drawn ?? textureDrawn.value
  lastSnapPos = null
  clearTimeout(blackTimer)
  const seq = ++playSeq
  buffering.value = true
  starting.value = true
  armLoadStuck()
  loaded.value = false
  cmdQueue = []
  error.value = ''
  current.value = item
  playback.itemId = item.id
  title.value = displayTitle(item)
  position.value = startTicks / 10_000_000
  duration.value = (item.runtime_min || 0) * 60
  paused.value = false
  phase.value = 'loading'
  snapGen = -1; snapSeq = -1; pendingPause.value = null
  chapters.value = []
  resetRate()
  // 切集诊断重置：旧集 hwdec/fps/丢帧/速率不残留到新集徽标
  diagGenFloor = textureDiag.value?.generation ?? diagGenFloor
  textureDiag.value = null
  lastDiagAt = 0; diagStale.value = false; diagWaitSince = Date.now()
  clearDanmu(startTicks / 10_000_000)
  // 0.3.0：播放页不取色（G 只进详情氛围）
  try {
    const res = await api.play({
      itemId: item.id, mediaSourceId: sourceId, startTicks, anime4k: anime4kState.value,
      voOverride, hwdecOverride,
    })
    if (seq !== playSeq || disposed || leaving) { api.stopPlayer().catch(() => {}); return } // 快速切集/已关闭：旧响应不覆盖、不复活子窗
    if (res?.engine) engine.value = res.engine
    applyMediaSource(res?.media_source)
    chapters.value = res?.chapters || []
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
    if (seq !== playSeq || disposed || leaving) return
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
  if (starting.value) {
    if (c === 'seek_to' || c === 'seek_by') {
      cmdQueue = cmdQueue.filter(([q]) => q !== 'seek_to' && q !== 'seek_by')
    }
    if (c === 'fullscreen') cmdQueue = cmdQueue.filter(([q]) => q !== 'fullscreen')
    cmdQueue.push([c, value])
    return
  }
  try { await api.playerCmd(c, value); return true } catch (e) {
    // 退出/销毁后排队命令的迟到失败不刷屏（0.6.24：停播关管道后
    // 排队 pause/seek 集体报错盖详情页）
    if (starting.value || leaving || disposed || /未运行|未加载|正在停止/.test(e.message)) return false
    toast(e.message, 'error')
    return false
  }
}
async function flushCmdQueue() {
  const q = cmdQueue
  cmdQueue = []
  for (const [c, v] of q) {
    try { await api.playerCmd(c, v) } catch { /* 加载后单条失败不刷屏 */ }
  }
}

// 暂停/恢复确认看门狗（0.6.24）：命令发出后 3 秒快照仍未翻转，
// 说明 mpv IPC 已卡死/断开（真机 resume 写管道阻塞、点播放毫无
// 反应），自动重建会话从当前位置续播，不让用户对着死画面连点。
// 15 秒内只自动恢复一次，防重建后仍卡时无限循环。
let pauseWatchdogTimer = 0
let lastIpcRecoverAt = 0
function armPauseWatchdog(target, resends = 0) {
  clearTimeout(pauseWatchdogTimer)
  pauseWatchdogTimer = setTimeout(() => {
    if (disposed || leaving || starting.value || error.value) return
    if (pendingPause.value !== target || paused.value === target) return
    // 快照链活着（2s 内有 player-state）只是暂停未翻转：先重发一次命令
    // 并再等一轮，不直接重建会话（pos=0 误判重建会丢位置，beta.3）。
    if (resends < 2 && Date.now() - lastSnapAt < 2000) {
      api.playerCmd('ui_log', `pause watchdog resend target=${target ? 'pause' : 'resume'} pos=${position.value.toFixed(1)}`).catch(() => {})
      cmd(target ? 'pause' : 'resume')
      armPauseWatchdog(target, resends + 1)
      return
    }
    if (Date.now() - lastIpcRecoverAt < 15000) {
      toast('播放器响应超时，请点重试播放或返回后重新进入', 'error')
      return
    }
    lastIpcRecoverAt = Date.now()
    api.playerCmd('ui_log', `pause watchdog recover target=${target ? 'pause' : 'resume'} pos=${position.value.toFixed(1)}`).catch(() => {})
    toast('播放器响应超时，正在自动恢复播放…')
    const rebuilding = start(current.value, { startTicks: Math.round(position.value * 10_000_000) })
    // 保留暂停意图（DS P2）：用户本想暂停，重建后补发 pause
    // （starting 期 cmd 自动排队，loaded 后落地），不擅自续播。
    if (target) rebuilding.then(() => { if (!disposed && !leaving) cmd('pause') })
  }, 3000)
}
const togglePause = () => {
  // 0.6.6：只发意图、不乐观翻转 UI；paused 以 sidecar 快照为准。
  // 连点时按已发意图取反，避免快照未回时两次都发同一方向。
  const target = !(pendingPause.value ?? paused.value)
  pendingPause.value = target
  api.playerCmd('ui_log', `togglePause -> ${target ? 'pause' : 'resume'} starting=${starting.value}`).catch(() => {})
  armPauseWatchdog(target)
  cmd(target ? 'pause' : 'resume').then((ok) => {
    // 命令失败且无快照确认：延迟清意图——快速连点仍按意图交替，
    // 停顿后重试则按快照事实重发同方向（0.6.7 验收实锤立即清会同向连发）
    if (ok === false && pendingPause.value === target && !starting.value) {
      clearTimeout(pendingPauseTimer)
      pendingPauseTimer = setTimeout(() => { if (pendingPause.value === target) pendingPause.value = null }, 800)
    }
  }); pokeUi()
}
const seekBy = (s) => {
  position.value = Math.max(0, Math.min(position.value + s, duration.value || position.value + s))
  resetDanmuClock(position.value)
  cmd('seek_by', s); pokeUi()
}
function setVolume(v) { volume.value = Math.max(0, Math.min(100, v)); cmd('volume', volume.value); pokeUi() }
function setSpeed(v) { speed.value = v; cmd('speed', v); openMenu.value = null; pokeUi() }
function setAudio(index) {
  curAudio.value = index; chosenAudio.value = index
  cmd('audio_track', mpvOrdinal(mediaSource.value?.audio_tracks, index)); openMenu.value = null; pokeUi()
}
function setSubtitle(index) {
  curSubtitle.value = index; chosenSubtitle.value = index
  cmd('subtitle_track', mpvOrdinal(mediaSource.value?.subtitle_tracks, index)); pokeUi() // 双字幕菜单保持打开，方便接着选副字幕
}
function setSecondary(index) {
  curSecondary.value = index; chosenSecondary.value = index
  cmd('secondary_subtitle_track', mpvOrdinal(mediaSource.value?.subtitle_tracks, index)); pokeUi()
  // 弹幕与副字幕共用 mpv 副字幕槽位（0.6.17 仲裁）：弹幕开着时副
  // 字幕选择先记下、暂不显示，关弹幕自动恢复，明示不让用户猜。
  if (danmuOn.value && index >= 0) toast('弹幕开启时副字幕暂不显示，关弹幕后自动恢复')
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
    toast(`Anime4K 线条修复：${a4kRestore.value ? '开' : '关'}`)
  } else {
    a4kEnhance.value = value ?? !a4kEnhance.value
    cmd('anime4k_enhance', a4kEnhance.value)
    toast(`Anime4K 线条增强：${a4kEnhance.value ? '开' : '关'}`)
  }
  pokeUi()
}
function toggleMenu(name, ev) {
  hideOverlayMenu()
  openMenu.value = openMenu.value === name ? null : name
  if (openMenu.value) { queueOpen.value = false; anchorMenu(name, ev?.currentTarget) }
  pokeUi()
}

async function screenshot() {
  openMenu.value = null; hideOverlayMenu()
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
  openMenu.value = null; hideOverlayMenu()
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
  openMenu.value = null; hideOverlayMenu()
  // Electron 走主进程窗口全屏（document.requestFullscreen 在无边框窗
  // + 纹理 canvas 下真机无效，beta.4）；mock/浏览器退回 DOM 全屏。
  try {
    if (typeof window.yiemby?.window?.toggleFullscreen === 'function') {
      await window.yiemby.window.toggleFullscreen()
    } else if (document.fullscreenElement) await document.exitFullscreen()
    else await rootEl.value?.requestFullscreen()
  } catch (e) {
    toast(`切换全屏失败：${e.message || e}`, 'error')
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
  // 0.6.21 关闭立即清黑层：先把播放页黑底/加载层/错误层全清掉
  // 并作废在途 start，再发停播。真机日志：未加载出画面时点叉，
  // 停播后 28 秒子窗才隐藏——等待期间不能让黑层盖着详情页。
  closing.value = true
  playSeq++
  starting.value = false
  buffering.value = false
  loadStuck.value = false
  clearTimeout(loadStuckTimer)
  clearTimeout(blackTimer)
  error.value = ''
  cmdQueue = []
  showUi.value = false
  openMenu.value = null
  lastRectKey = ''
  // 停播发出去后最多等 300ms 就返回详情（后端入口即异步藏窗+
  // kill，不再等 mpv 配合退出）；超时也返回，后端继续销毁。
  await Promise.race([
    api.stopPlayer().catch(() => {}),
    new Promise((r) => setTimeout(r, 300)),
  ])
  if (document.fullscreenElement) { document.exitFullscreen().catch(() => {}) }
  goBack()
}

function onKey(e) {
  if (e.target?.matches?.('input, select, textarea')) return
  if (e.repeat) return
  // 0.6.4：空格一律暂停/播放。旧版焦点在按钮上时让原生激活，
  // 焦点在弹幕/音轨等按钮上空格就重开菜单，看着像暂停失灵；
  // preventDefault 同时挡掉按钮的空格激活，杜绝双触发。
  if (e.key === ' ') { e.preventDefault(); togglePause(); return }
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
function onSeekMove(e) {
  const ratio = seekRatio(e)
  hoverPct.value = ratio * 100
  hoverTime.value = ratio * (duration.value || 0)
  if (dragging) scrubbing.value = hoverTime.value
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
    // 防遮挡/缓冲同步缺省开（纹理分支借鉴 NipaPlay 体验清单）
    antiOcclusion: s.danmu_anti_occlusion !== false,
    bufferSync: s.danmu_buffer_sync !== false,
  }
})
const danmuOn = ref(true)
let danmuOnTouched = false // 用户在播放页手动切换后，不再被 settings 迟到加载覆盖
const danmuStatus = ref('idle') // idle | loading | ok | none | error
const danmuCount = ref(0)
const danmuSource = ref('')
const danmuCandidates = ref([]) // 候选源列表（弹窗可看可手动换源）
const danmuCurrentId = ref(null)
const danmuTried = ref({}) // episode_id -> 条数（0=空源，弹窗标注）
const danmuLayerEl = ref(null)
let danmuList = [] // 已排序 [{time_sec,text,color,mode}]，非响应式
let assCache = { key: '', ass: '' } // 同集 ASS 缓存（0.6.4）
let danmuClock = position.value // 媒体时钟（秒），rAF 推进、player-state 校准
let danmuSeq = 0
let danmuNoticeShown = false
let danmaku = null // weizhenye/Danmaku 实例（MIT，见 THIRD-PARTY.md）

// Danmaku 库的 media 模式需要 HTMLMediaElement；我们的画面在 mpv
// 子窗口里，没有 <video>。用假 media 垫片把 mpv 时钟喂给它：
// currentTime/paused/playbackRate getter + play/pause/seeking 事件，
// 轨道分配/防重叠/暂停/seek 重排全由库负责（替换 0.4.0 自研渲染）。
// 缓冲同步：缓冲/加载/seek/结束时弹幕时钟冻结（danmuGuard），
// 与画面同停同走；恢复时清 rAF 时间戳防追赶爆发、时钟贴回进度。
const danmuIsFrozen = computed(() => danmuFrozen({
  on: danmuOn.value, paused: paused.value, buffering: buffering.value,
  error: !!error.value, phase: phase.value,
  bufferSync: danmuSettings.value.bufferSync,
  started: !starting.value && (loaded.value || position.value > 0 || textureDrawn.value > 0),
}))
class FakeMedia extends EventTarget {
  get currentTime() { return danmuClock }
  get paused() { return danmuIsFrozen.value }
  get playbackRate() { return speed.value || 1 }
}
const fakeMedia = new FakeMedia()
function danmuSyncEvent() {
  fakeMedia.dispatchEvent(new Event(fakeMedia.paused ? 'pause' : 'play'))
}
watch(danmuIsFrozen, (frozen, was) => {
  danmuSyncEvent()
  if (was && !frozen) {
    danmuLastTs = 0 // 恢复首帧 dt=0，不把缓冲时长一次补进时钟
    const drift = position.value - danmuClock
    if (Math.abs(drift) > 1) resetDanmuClock(position.value)
    else danmuClock = position.value
  }
})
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

// 防遮挡安全区（底部字幕/控制条）+ 菜单打开时变淡不抢读
const danmuLayerStyle = computed(() => {
  const inset = danmuSafeInset(danmuSettings.value.antiOcclusion)
  const dim = danmuSettings.value.antiOcclusion && !!openMenu.value // 队列是侧栏不压画面，不变淡
  return {
    opacity: danmuSettings.value.opacity * (dim ? 0.35 : 1),
    top: inset.top, bottom: inset.bottom,
  }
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
  if (!danmuList.length) return
  if (!api.isMock && engine.value !== 'texture') {
    // wid：ASS 注入 mpv secondary-sid（0.6.2），DOM 弹幕被子窗盖住。
    // texture：画面在 canvas，DOM 弹幕直接叠加（下方路径），不注 ASS 防双份。
    if (danmuOn.value) {
      // 同集缓存复用（0.6.4）：ASS 只在弹幕加载完成/设置变化/开关/
      // 重新匹配时生成；seek/暂停/恢复不重生成。key=集+设置+条数+
      // 首尾时间，同 key 直接复用上次 ASS 文本重新注入（切回同集）。
      const s = danmuSettings.value
      const key = [current.value?.server_id || '', current.value?.id || '', danmuList.length,
        danmuList[0]?.time_sec ?? '', danmuList[danmuList.length - 1]?.time_sec ?? '',
        // 内容指纹（DS P1）：首/中/尾文本，同集换源不误命中
        danmuList[0]?.text || '', danmuList[danmuList.length >> 1]?.text || '', danmuList[danmuList.length - 1]?.text || '',
        s.opacity, s.fontSize, s.speed, s.style, s.font, s.color, s.forceOverride, s.lineHeight, s.antiOcclusion].join('|')
      if (assCache.key === key && assCache.ass) {
        api.playerCmd('ui_log', `danmu ASS 缓存复用 key=${key.slice(0, 60)}`).catch(() => {})
        cmd('danmu_ass', assCache.ass)
      } else {
        const ass = buildDanmuAss(danmuList, s)
        assCache = { key, ass }
        // 密度治理后保留条数进日志，真机糊屏/太稀都能对账（0.6.17）
        const kept = (ass.match(/^Dialogue:/gm) || []).length
        api.playerCmd('ui_log', `danmu ASS 生成 保留 ${kept}/${danmuList.length} 条`).catch(() => {})
        cmd('danmu_ass', ass)
      }
    }
    return
  }
  // mock / 纹理引擎：DOM 弹幕叠在画面上
  if (!danmuLayerEl.value) return
  const { fontSize, speed: speedSetting, style: danmuStyle, font, color: danmuForceColor, forceOverride, lineHeight, antiOcclusion } = danmuSettings.value
  // 防遮挡：DOM 路径此前无密度治理，爆发糊墙；抽稀口径与 ASS 一致
  const domList = antiOcclusion
    ? thinDanmuForDom(danmuList, { speed: speedSetting, style: danmuStyle })
    : danmuList
  if (antiOcclusion && domList.length !== danmuList.length) {
    api.playerCmd('ui_log', `danmu DOM 防遮挡抽稀 保留 ${domList.length}/${danmuList.length} 条`).catch(() => {})
  }
  danmaku = new Danmaku({
    container: danmuLayerEl.value,
    media: fakeMedia,
    comments: domList.map((c) => ({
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
  // 防遮挡开关改变层 inset 后容器尺寸变，下一帧让库按新尺寸重排车道
  requestAnimationFrame(() => { try { danmaku?.resize() } catch { /* noop */ } })
  danmuSyncEvent()
  scheduleDanmuRenderCheck(domList.length)
}

// 弹幕渲染自检（beta.4）：匹配成功 1.5s 后数一遍层内可见条目，
// 诊断进日志（匹配/抽稀保留/已渲染/时钟/冻结/引擎）；时钟附近
// 本应有弹幕却渲染 0 条且未冻结时自愈重建一次，不静默看不见。
let danmuRenderCheckTimer = 0
let danmuHealTried = false
const danmuRendered = ref(-1)
function scheduleDanmuRenderCheck(keptCount) {
  clearTimeout(danmuRenderCheckTimer)
  danmuRenderCheckTimer = setTimeout(() => {
    if (disposed || !danmuOn.value || !danmuList.length) return
    const layer = danmuLayerEl.value
    const rendered = layer ? layer.querySelectorAll(':scope > div > div').length : 0
    danmuRendered.value = rendered
    const due = danmuList.filter((c) => Math.abs(c.time_sec - danmuClock) < 8).length
    api.playerCmd('ui_log',
      `danmu render check matched=${danmuList.length} kept=${keptCount} rendered=${rendered} due=${due} clock=${danmuClock.toFixed(1)} pos=${position.value.toFixed(1)} frozen=${danmuIsFrozen.value} phase=${phase.value} engine=${engine.value}`
    ).catch(() => {})
    if (rendered === 0 && due > 0 && !danmuIsFrozen.value && !danmuHealTried) {
      danmuHealTried = true
      api.playerCmd('ui_log', 'danmu render heal rebuild').catch(() => {})
      resetDanmuClock(position.value)
      buildDanmaku()
    }
  }, 1500)
}
// 字号/速度设置变化时重建（播放中改设置即时生效）
watch(() => [danmuSettings.value.opacity, danmuSettings.value.fontSize, danmuSettings.value.speed, danmuSettings.value.style, danmuSettings.value.font, danmuSettings.value.color, danmuSettings.value.forceOverride, danmuSettings.value.lineHeight, danmuSettings.value.antiOcclusion], () => {
  if (danmuList.length && danmuOn.value) buildDanmaku()
})

function clearDanmu(atSec = 0) {
  danmuHealTried = false
  danmuRendered.value = -1
  if (!api.isMock) cmd('danmu_clear')
  danmuSeq++
  danmuList = []
  danmuCount.value = 0
  danmuCandidates.value = []
  danmuCurrentId.value = null
  danmuTried.value = {}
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

async function loadDanmu(item, opts = {}) {
  // 开关关时播放路径零弹幕请求（Batch2 A/B 验收口径）
  if (!item || !danmuOn.value || typeof api.danmuMatch !== 'function') return
  const seq = ++danmuSeq
  danmuStatus.value = 'loading'
  const titleForMatch = item.type === 'Episode' ? (item.series_name || item.name) : item.name
  const episode = item.type === 'Episode' ? (item.episode_number ?? null) : null
  try {
    let candidates = opts.manualId != null ? danmuCandidates.value : []
    if (opts.manualId == null) {
      if (typeof api.danmuMatchCandidates === 'function') {
        candidates = await api.danmuMatchCandidates(titleForMatch, episode, !!opts.force).catch(() => [])
      }
      if (!candidates?.length) {
        const m = await api.danmuMatch(titleForMatch, episode)
        if (m?.episode_id) candidates = [m]
      }
      if (seq !== danmuSeq || disposed || !danmuOn.value) return
      danmuCandidates.value = candidates || []
      if (!opts.force) danmuTried.value = {}
    }
    if (!candidates.length) { danmuStatus.value = 'none'; danmuSource.value = ''; danmuCurrentId.value = null; return }
    // 手动换源只试所选；自动按评分依次试：0 条换下一个，
    // 稀疏源（<3 条，疑似错源）也继续找、保留最丰满的兜底。
    const pool = opts.manualId != null
      ? candidates.filter((c) => String(c.episode_id) === String(opts.manualId))
      : candidates.slice(0, 8)
    let best = null
    for (const cand of pool) {
      const comments = await api.danmuComments(cand.episode_id).catch(() => [])
      if (seq !== danmuSeq || disposed || !danmuOn.value) return
      const list = (Array.isArray(comments) ? comments : [])
        .filter((c) => c && Number.isFinite(c.time_sec) && c.text)
        .sort((a, b) => a.time_sec - b.time_sec)
      danmuTried.value = { ...danmuTried.value, [cand.episode_id]: list.length }
      if (!best || list.length > best.list.length) best = { cand, list }
      if (list.length >= 100) break // 丰满即停；稀疏/中等继续找更丰满的（DS P2）
    }
    danmuList = best?.list || []
    danmuCurrentId.value = best?.cand?.episode_id ?? null
    danmuSource.value = best?.cand?.anime_title || ''
    danmuCount.value = danmuList.length
    danmuStatus.value = danmuList.length ? 'ok' : 'none'
    await nextTick()
    if (seq !== danmuSeq || disposed || !danmuOn.value) return
    buildDanmaku()
  } catch (e) {
    if (seq !== danmuSeq || disposed) return
    console.warn('[danmu] match failed', e)
    danmuStatus.value = 'error'
    if (!danmuNoticeShown) {
      danmuNoticeShown = true
      toast('弹幕匹配失败，已静默跳过')
    }
  }
}

function switchDanmuCandidate(episodeId) {
  if (!danmuOn.value) { danmuOn.value = true; danmuOnTouched = true }
  return loadDanmu(current.value, { manualId: episodeId })
}

function toggleDanmu() {
  danmuOnTouched = true
  danmuOn.value = !danmuOn.value
  if (!danmuOn.value) {
    danmuSeq++ // 取消在途匹配/拉取，关后不再注入
    danmaku?.hide()
    if (!api.isMock) cmd('danmu_clear')
  } else {
    danmaku?.show()
    if (danmuStatus.value === 'ok' && danmuList.length) buildDanmaku()
    else if (danmuStatus.value !== 'loading') loadDanmu(current.value)
  }
  danmuSyncEvent()
  // 持久化到 settings（与设置页同一字段）；失败不打扰播放
  if (store.settings) {
    store.settings = { ...store.settings, danmu_enabled: danmuOn.value }
    api.setSettings(store.settings).catch(() => {})
  }
  pokeUi()
}

function adjustDanmu(kind) {
  if (!store.settings) return
  const s = { ...store.settings }
  const clamp = (v, lo, hi) => Math.min(hi, Math.max(lo, v))
  if (kind === 'danmu-opacity-down') s.danmu_opacity = clamp((s.danmu_opacity ?? 0.85) - 0.1, 0.1, 1)
  if (kind === 'danmu-opacity-up') s.danmu_opacity = clamp((s.danmu_opacity ?? 0.85) + 0.1, 0.1, 1)
  if (kind === 'danmu-font-down') s.danmu_font_size = clamp((s.danmu_font_size ?? 22) - 2, 12, 48)
  if (kind === 'danmu-font-up') s.danmu_font_size = clamp((s.danmu_font_size ?? 22) + 2, 12, 48)
  if (kind === 'danmu-speed-down') s.danmu_speed = clamp((s.danmu_speed ?? 1) - 0.25, 0.5, 2.5)
  if (kind === 'danmu-speed-up') s.danmu_speed = clamp((s.danmu_speed ?? 1) + 0.25, 0.5, 2.5)
  if (kind === 'danmu-anti-toggle') s.danmu_anti_occlusion = s.danmu_anti_occlusion === false
  if (kind === 'danmu-bufsync-toggle') s.danmu_buffer_sync = s.danmu_buffer_sync === false
  store.settings = s
  api.setSettings(s).catch(() => {})
  if (danmuList.length && danmuOn.value) buildDanmaku()
  pokeUi()
}

// rAF 推进媒体时钟（暂停/缓冲冻结，seek 由 resetDanmuClock 重排），
// Danmaku 库读 fakeMedia.currentTime 渲染，天然同步倍速。
let danmuRaf = 0
let danmuLastTs = 0
function startDanmuClock() {
  if (!danmuRaf && danmuOn.value) { danmuLastTs = 0; danmuRaf = requestAnimationFrame(danmuFrame) }
}
function stopDanmuClock() {
  if (danmuRaf) cancelAnimationFrame(danmuRaf)
  danmuRaf = 0
}
watch(danmuOn, (on) => { if (on) startDanmuClock(); else stopDanmuClock() })
function danmuFrame(ts) {
  danmuRaf = requestAnimationFrame(danmuFrame)
  const dt = danmuLastTs ? Math.min(0.1, (ts - danmuLastTs) / 1000) : 0
  danmuLastTs = ts
  if (danmuIsFrozen.value) return
  danmuClock += dt * speed.value
}

const menuEl = ref(null)
const bottomEl = ref(null)
// Electron 下菜单走独立置顶浮层窗口（覆盖 mpv，rect 零变化）；
// 浏览器 mock 无原生子窗口，保留 DOM popover。
// 兼容(wid)视频是原生子窗，DOM 菜单会被盖，必须走独立浮层窗；
// 纹理视频是 DOM canvas，菜单直接 DOM 叠加。beta.4 真机除音量外
// 控件全无效：浮层窗在纹理模式透明常驻右下、菜单不显形还吞点击。
const hasOverlayMenu = typeof window !== 'undefined' && !!window.yiemby?.menu
const useOverlayMenu = computed(() => hasOverlayMenu && engine.value === 'wid')
// 菜单锚定触发按钮（0.7.1 真机：五菜单写死右对齐，与按钮偏移
// 数百像素，Anime4K/字幕/弹幕各错各的）。中心对齐按钮、超屏收回。
const MENU_WIDTHS = { danmu: 520, anime4k: 560, subtitle: 560, audio: 400, speed: 400 }
const MENU_CHIPS = { danmu: '.chip-danmu', anime4k: '.chip-a4k', subtitle: '.chip-sub', audio: '.chip-audio', speed: '.chip-speed' }
const menuAnchor = ref({ left: 16, width: 520, cx: 0 })
function anchorMenu(name, el) {
  const width = Math.min(MENU_WIDTHS[name] || 520, Math.max(160, window.innerWidth - 32)) // 极窄窗也不许溢出右侧（DS P2）
  const r = el?.getBoundingClientRect?.()
  const cx = r ? r.x + r.width / 2 : window.innerWidth - 22 - width / 2
  const left = Math.min(Math.max(16, cx - width / 2), Math.max(16, window.innerWidth - width - 16))
  menuAnchor.value = { left: Math.round(left), width, cx: Math.round(cx) }
}
const menuStyle = computed(() => ({ left: menuAnchor.value.left + 'px', width: menuAnchor.value.width + 'px' }))
function hideOverlayMenu() { if (hasOverlayMenu) window.yiemby.menu.hide().catch(() => {}) }
function menuModel(name) {
  const sub = (tr, kind) => [tr.codec, tr.channels ? tr.channels + ' 声道' : '', tr.is_external ? '外挂' : ''].filter(Boolean).join(' · ')
  if (name === 'speed') return { title: '播放速度', width: 420, layout: 'chips', items: [
    ...SPEEDS.map((v) => ({ label: `${v}×`, value: ['speed', v], active: speed.value === v })),
  ] }
  if (name === 'audio') return { title: '音轨', width: 480, layout: 'list', items: [
    ...(mediaSource.value?.audio_tracks || []).map((tr) => ({
      label: trackLabel(tr, '音轨'), sub: sub(tr), value: ['audio', tr.index], active: curAudio.value === tr.index,
    })),
    ...(mediaSource.value?.audio_tracks?.length ? [] : [{ label: '无可选音轨信息', value: ['close'] }]),
  ] }
  if (name === 'subtitle') {
    const tracks = mediaSource.value?.subtitle_tracks || []
    const group = (kind, cur) => [
      { label: '关闭', value: [kind, -1], active: cur === -1, keepOpen: true },
      ...tracks.map((tr) => ({
        label: trackLabel(tr, '字幕'), sub: sub(tr), value: [kind, tr.index], active: cur === tr.index, keepOpen: true,
      })),
    ]
    return { title: '字幕', width: 480, layout: 'list', items: [
      { header: true, label: '主字幕' }, ...group('subtitle', curSubtitle.value),
      { header: true, label: '副字幕' }, ...group('secondary', curSecondary.value),
      { label: '完成', value: ['close'] },
    ] }
  }
  if (name === 'danmu') {
    const s = danmuSettings.value
    const status = !danmuOn.value ? '已关闭'
      : danmuStatus.value === 'loading' ? '匹配中…'
      : danmuStatus.value === 'ok' ? `已匹配 ${danmuCount.value} 条${danmuSource.value ? ' · ' + danmuSource.value : ''}`
      : danmuStatus.value === 'none' ? '未匹配到弹幕'
      : danmuStatus.value === 'error' ? '匹配失败' : '待匹配'
    const diag = danmuStatus.value === 'ok'
      ? `渲染 ${danmuRendered.value < 0 ? '检测中' : danmuRendered.value + ' 条'} · 时钟 ${danmuClock.toFixed(0)}s${danmuIsFrozen.value ? ' · 已冻结' : ''}`
      : ''
    const step = (label, val, kind) => ({ label, sub: val, value: [kind], keepOpen: true })
    return { title: '弹幕', width: 440, layout: 'list', items: [
      { header: true, label: '状态', sub: diag ? `${status} · ${diag}` : status },
      { label: danmuOn.value ? '关闭弹幕' : '开启弹幕', value: ['danmu-toggle'], active: danmuOn.value, keepOpen: true },
      { label: '重新匹配', sub: '绕过缓存重新搜索候选', value: ['danmu-rematch'], keepOpen: true },
      ...(danmuCandidates.value.length ? [{ header: true, label: '候选源（点选手动换源）' }] : []),
      ...danmuCandidates.value.slice(0, 8).map((c) => ({
        label: c.anime_title || '未命名源',
        sub: [c.episode_title, c.reason, danmuTried.value[c.episode_id] != null ? `${danmuTried.value[c.episode_id]} 条` : ''].filter(Boolean).join(' · '),
        value: ['danmu-candidate', c.episode_id],
        active: String(danmuCurrentId.value) === String(c.episode_id),
        keepOpen: true,
      })),
      { header: true, label: '样式（即时生效）' },
      step('透明度 −', `${Math.round(s.opacity * 100)}%`, 'danmu-opacity-down'),
      step('透明度 ＋', `${Math.round(s.opacity * 100)}%`, 'danmu-opacity-up'),
      step('字号 −', `${s.fontSize}px`, 'danmu-font-down'),
      step('字号 ＋', `${s.fontSize}px`, 'danmu-font-up'),
      step('速度 −', `${s.speed.toFixed(2)}×`, 'danmu-speed-down'),
      step('速度 ＋', `${s.speed.toFixed(2)}×`, 'danmu-speed-up'),
      { label: '防遮挡（不压字幕/控制条）', value: ['danmu-anti-toggle'], active: s.antiOcclusion, keepOpen: true },
      { label: '缓冲时弹幕同步暂停', value: ['danmu-bufsync-toggle'], active: s.bufferSync, keepOpen: true },
    ] }
  }
  // anime4k
  const cur = normalizeAnime4k(anime4kState.value)
  const groups = [
    ['通用修复', '多数动画通用 · A', ['a-fast', 'a-hq']],
    ['柔和修复', '柔和线条 / 720p · B', ['b-fast', 'b-hq']],
    ['降噪超分', '低清先降噪再超分 · C', ['c-fast', 'c-hq']],
    ['双段强修复', '双段修复，感知最强 · A+A', ['aa-fast', 'aa-hq']],
    ['双段柔和', '双段柔和修复 · B+B', ['bb-fast', 'bb-hq']],
    ['降噪修复', '降噪 + 修复 · C+A', ['ca-fast', 'ca-hq']],
  ]
  const byV = Object.fromEntries(ANIME4K_OPTIONS.map((a) => [a.v, a]))
  const items = [{ header: true, label: '基础' }, { label: '关闭', sub: '原始画面', span: 2, value: ['anime4k', 'off'], active: cur === 'off' }]
  for (const [label, hint, vs] of groups) {
    items.push({ header: true, label, sub: hint })
    for (const v of vs) items.push({ label: byV[v].label.split(' · ')[1] || byV[v].label, value: ['anime4k', v], active: cur === v })
  }
  items.push(
    { header: true, label: '选项' },
    { label: `线条修复：${a4kRestore.value ? '开' : '关'}`, value: ['a4k-restore'], active: a4kRestore.value, keepOpen: true },
    { label: `线条增强：${a4kEnhance.value ? '开' : '关'}`, value: ['a4k-enhance'], active: a4kEnhance.value, keepOpen: true },
    { note: true, label: '快速 = 性能优先，高质量 = 画质优先（更吃显卡）；双段连跑两遍最强也最吃性能。1080p 只修复不放大，4K 自动关闭。' },
  )
  return { title: 'ANIME4K 超分', width: 520, layout: 'a4k', items }
}
async function showOverlayMenu() {
  if (!useOverlayMenu.value || !openMenu.value) { hideOverlayMenu(); return }
  const bottomH = bottomEl.value?.offsetHeight || 120
  const model = menuModel(openMenu.value)
  // 与 DOM 菜单同一锚定：中心对齐触发按钮，右缘不超屏（0.7.1）
  const panelW = Math.min(560, window.innerWidth - 44, Math.max(240, Number(model.width) || 420))
  const menuRightX = Math.min(window.innerWidth - 16, Math.max(panelW + 16, menuAnchor.value.cx + panelW / 2))
  await window.yiemby.menu.show({
    ...model,
    anchor: { right: Math.round(window.innerWidth - menuRightX), bottom: bottomH + 10 },
  }).catch(() => {})
}
watch(openMenu, async (m) => {
  if (!useOverlayMenu.value) { hideOverlayMenu(); return }
  if (!m) { hideOverlayMenu(); return }
  await nextTick()
  showOverlayMenu()
})
function onMenuAction(payload) {
  const [kind, v] = payload?.value || []
  if (kind === 'speed') setSpeed(v)
  else if (kind === 'audio') setAudio(v)
  else if (kind === 'subtitle') { setSubtitle(v); showOverlayMenu() }
  else if (kind === 'secondary') { setSecondary(v); showOverlayMenu() }
  else if (kind === 'anime4k') setAnime4k(v)
  else if (kind === 'a4k-restore') { toggleA4kOpt('restore'); showOverlayMenu() }
  else if (kind === 'a4k-enhance') { toggleA4kOpt('enhance'); showOverlayMenu() }
  else if (kind === 'danmu-toggle') { toggleDanmu(); showOverlayMenu() }
  else if (kind === 'danmu-rematch') { danmuOn.value = true; loadDanmu(current.value, { force: true }).then(() => showOverlayMenu()); showOverlayMenu() }
  else if (kind === 'danmu-candidate') { switchDanmuCandidate(v).then(() => showOverlayMenu()); showOverlayMenu() }
  else if (kind?.startsWith('danmu-')) { adjustDanmu(kind); showOverlayMenu() }
  else if (kind === 'close') { openMenu.value = null; pokeUi() }
}
function onDocPointerDown(e) {
  if (!openMenu.value) return
  if (e.target?.closest?.('.menu-strip, .p-chip')) return
  openMenu.value = null
}

onMounted(async () => {
  leaving = false; closing.value = false // DS P3：防复用时 exit 被跳过
  api.setCaptionColor('player') // 播放页标题栏影院黑
  window.addEventListener('keydown', onKey)
  window.addEventListener('yiemby-player-exit', exit)
  document.addEventListener('pointerdown', onDocPointerDown)
  document.addEventListener('pointermove', onPointerMove, { passive: true })
  window.addEventListener('resize', onWindowResize)
  window.addEventListener('focus', onFocusRestore)
  window.addEventListener('blur', onWindowBlur)
  document.addEventListener('visibilitychange', onVisibility)
  document.addEventListener('fullscreenchange', reportRectBurst)
  if (videoArea.value && 'ResizeObserver' in window) {
    resizeObserver = new ResizeObserver(() => {
      reportRect()
      danmaku?.resize()
    })
    resizeObserver.observe(videoArea.value)
    danmaku?.resize()
  }
  startDanmuClock() // 关弹幕时不跑 rAF，播放路径零影响
  startRectHeal() // 0.6.23 子窗矩形周期兜底校正
  unlisteners.push(await api.on('player-state', ({ payload }) => {
    if (disposed || !payload) return
    // 快照守卫：旧代/同代旧 seq 是迟到事件，丢弃防状态回滚
    if (payload.generation != null && payload.seq != null) {
      if (payload.generation < snapGen) return
      if (payload.generation === snapGen && payload.seq <= snapSeq) return
      snapGen = payload.generation; snapSeq = payload.seq
    }
    lastSnapAt = Date.now()
    if (payload.phase) phase.value = payload.phase
    if (engine.value !== 'texture') updateRate(payload) // 纹理模式速率以 diag 为准：快照 cache_speed 恒 0 时会把 EMA 拉没（beta.7 第二集网速消失）
    if (danmuOn.value && payload.position_sec != null && scrubbing.value == null) {
      // 弹幕时钟校准：大跳变（外部 seek/切集）重排，小漂移平滑靠拢
      const drift = payload.position_sec - danmuClock
      if (Math.abs(drift) > 2.5) resetDanmuClock(payload.position_sec)
      // 缓冲同步冻结期间不漂移校准，防弹幕在缓冲中被进度快照拖着走
      else if (!danmuIsFrozen.value) danmuClock += drift * 0.5
    }
    if (scrubbing.value == null) position.value = payload.position_sec ?? position.value
    if (payload.duration_sec) duration.value = payload.duration_sec
    paused.value = !!payload.paused
    if (pendingPause.value != null && pendingPause.value === paused.value) pendingPause.value = null
    if (payload.volume != null) volume.value = payload.volume
    if (payload.speed != null) speed.value = payload.speed
    if (payload.audio_track != null && mediaSource.value?.audio_tracks?.length) {
      const v = embyIndexFromOrdinal(mediaSource.value.audio_tracks, payload.audio_track)
      if (v >= 0) curAudio.value = v
    }
    if (payload.subtitle_track != null && mediaSource.value?.subtitle_tracks?.length) {
      curSubtitle.value = embyIndexFromOrdinal(mediaSource.value.subtitle_tracks, payload.subtitle_track)
    }
    if (payload.secondary_subtitle_track != null && mediaSource.value?.subtitle_tracks?.length) {
      // 弹幕 ASS 轨不在字幕列表内，序数超界时不覆盖副字幕选择显示
      const v = embyIndexFromOrdinal(mediaSource.value.subtitle_tracks, payload.secondary_subtitle_track)
      if (v >= 0 || payload.secondary_subtitle_track < 1) curSecondary.value = v
    }
    buffering.value = !!payload.buffering
    if (payload.first_frame) firstFrameSeen = true
    // 首帧/playing 相位/进度推进即证明画面已出：loaded 事件迟到
    // （续播 seek 真机 16s）时也清加载层，防「画面已出仍报加载」。
    const posAdvancing = payload.position_sec != null && lastSnapPos != null
      && payload.position_sec > lastSnapPos + 0.5
    if (payload.position_sec != null) lastSnapPos = payload.position_sec
    if ((payload.loaded || payload.first_frame || payload.phase === 'playing' || payload.phase === 'paused' || posAdvancing) && starting.value) {
      clearStarting(true)
    }
  }))
  unlisteners.push(await api.on('window-state', ({ payload }) => {
    if (disposed || !payload) return
    // 按事件名区分：restore/show/focus 是回来（焦点常在 mpv 子窗上，
    // 主窗 focused=false 不等于用户没回来，0.6.20 根因）；blur 是切走，
    // 不能重显。无事件名时退回可见性判断。
    const evt = payload.event
    if (evt) {
      // enter-full-screen 与 leave 同等对待（0.6.23 补：进全屏同样
      // 要重显+强制重贴，此前漏了进全屏这一侧）
      if (['restore', 'show', 'focus', 'maximize', 'unmaximize', 'enter-full-screen', 'leave-full-screen'].includes(evt)) onFocusRestore()
      // resize 走 onWindowResize 的 trail 防抖（DS P2：交互缩放时
      // 主进程 resize 高频触发，直接 burst 会排一串定时器/IPC）
      else if (evt === 'resize') onWindowResize()
      else if (evt === 'blur') onBlurPause('blur')
      else if (['minimize', 'hide'].includes(evt)) onBlurPause(evt)
    } else if (payload.visible !== false && !payload.minimized) onFocusRestore()
    else onBlurPause('hide')
  }))
  // 0.6.23 视频区鼠标唤出：鼠标在 mpv 子窗上移动时 DOM 收不到
  // pointermove，靠 sidecar 的 mouse-pos 上报 + 主进程光标轮询
  // 双路发 player-pointer-activity（均已节流），这里只负责重显。
  unlisteners.push(await api.on('player-pointer-activity', () => {
    if (disposed || leaving || document.hidden) return
    pokeUi()
  }))
  unlisteners.push(await api.on('media-key', ({ payload }) => { if (disposed) return; if (payload?.action === 'toggle') togglePause(); else if (payload?.action === 'next' && nextItem.value) playNext() }))
  unlisteners.push(await api.on('menu-action', ({ payload }) => { if (!disposed) onMenuAction(payload) }))
  unlisteners.push(await api.on('texture-diag', ({ payload }) => {
    if (disposed || !payload) return
    if (payload.generation != null && payload.generation <= diagGenFloor) {
      // 旧集迟到 diag 不回填新集；但 sidecar 重启会让 generation 从头
      // 计数（DS P2）：本集等 diag 超 6s 还一条没收到，判定代次重置，
      // 放行并下调 floor，徽标不许永久卡在「诊断中…」。
      if (!textureDiag.value && diagWaitSince && Date.now() - diagWaitSince > 6000) diagGenFloor = payload.generation - 1
      else return
    }
    if (payload.generation != null && textureDiag.value && payload.generation < textureDiag.value.generation) return
    textureDiag.value = payload
    lastDiagAt = Date.now(); diagStale.value = false
    // 速率第二路：diag 直带主进程原始值，快照链万一断徽标仍有数
    if (payload.cacheSpeedBps != null || payload.bufferSec != null) {
      updateRate({ cache_speed_bps: payload.cacheSpeedBps ?? 0, buffer_sec: payload.bufferSec ?? 0, cache_idle: payload.cacheIdle, cache_eof: payload.cacheEof })
    }
    textureDrawn.value = window.yiemby?.textureStats?.().drawn ?? textureDrawn.value
    // 已有纹理帧画到 canvas = 画面确已出现，清加载误报（事件链兜底）
    if (starting.value && (textureDrawn.value > drawnBaseline || (payload.frames || 0) > 0)) {
      clearStarting()
    }
  }))
  unlisteners.push(await api.on('texture-fallback', ({ payload }) => {
    if (disposed) return
    engine.value = 'wid'
    destroyDanmaku()
    if (danmuOn.value && danmuList.length) buildDanmaku() // 切 ASS 弹幕
    reportRectBurst()
    if (payload?.message) toast(payload.message, 'error')
  }))
  unlisteners.push(await api.on('texture-notice', ({ payload }) => {
    if (!disposed && payload?.message) toast(payload.message)
  }))
  textureDrawnTimer = setInterval(() => {
    if (engine.value === 'texture' && lastDiagAt && Date.now() - lastDiagAt > 3500) diagStale.value = true
    textureDrawn.value = window.yiemby?.textureStats?.().drawn ?? textureDrawn.value
    // diag 事件万一断流，本地 drawn 计数独立兜底清加载层
    if (starting.value && textureDrawn.value > drawnBaseline) clearStarting()
  }, 500)
  unlisteners.push(await api.on('player-escape', () => { if (disposed) return; if (openMenu.value) openMenu.value = null; else exit() }))
  unlisteners.push(await api.on('player-ended', () => {
    if (disposed) return
    if (nextItem.value) playNext()
    else exit()
  }))
  unlisteners.push(await api.on('player-error', ({ payload }) => {
    if (disposed || leaving) return
    // 加载失败同步清理（0.6.21）：停加载层/看门狗/排队命令，
    // 错误层关闭走 exit 同一路径立即清黑层+停播。
    error.value = payload?.message || '播放出错'
    toast(error.value, 'error')
    buffering.value = false
    starting.value = false
    loadStuck.value = false
    clearTimeout(loadStuckTimer)
    clearTimeout(blackTimer)
    phase.value = 'error'
    cmdQueue = []
    showUi.value = true
    api.stopPlayer().catch(() => {})
  }))
  await start(props.item, { startTicks: props.startTicks, sourceId: props.mediaSourceId })
})

onBeforeUnmount(() => {
  disposed = true
  clearInterval(textureDrawnTimer)
  clearTimeout(pendingPauseTimer); clearTimeout(pauseWatchdogTimer); pendingPause.value = null
  hideOverlayMenu()
  api.setCaptionColor('light')
  document.removeEventListener('pointerdown', onDocPointerDown)
  document.removeEventListener('pointermove', onPointerMove)
  clearTimeout(hideTimer)
  restorePokeTimers.forEach(clearTimeout)
  clearTimeout(blackTimer)
  clearTimeout(resizeTrailTimer)
  stopRectHeal()
  stopDanmuClock()
  destroyDanmaku()
  window.removeEventListener('keydown', onKey)
  window.removeEventListener('yiemby-player-exit', exit)
  window.removeEventListener('resize', onWindowResize)
  window.removeEventListener('focus', onFocusRestore)
  window.removeEventListener('blur', onWindowBlur)
  document.removeEventListener('visibilitychange', onVisibility)
  document.removeEventListener('fullscreenchange', reportRectBurst)
  resizeObserver?.disconnect()
  unlisteners.forEach((fn) => { try { fn() } catch { /* noop */ } })
  api.stopPlayer().catch(() => {}) // Batch0：卸载必停播（幂等），杜绝残留子窗
  playback.clear() // 清中央播放状态，下次进入不闪现上一集进度
})
</script>

<template>
  <div ref="rootEl" class="player" :class="{ 'show-ui': showUi, closing }" @mousemove="pokeUi">
    <div class="p-top-hot" aria-hidden="true" @mouseenter="pokeUi" @mousemove="pokeUi" />
    <div class="p-bottom-hot" aria-hidden="true" @mouseenter="pokeUi" @mousemove="pokeUi" />
    <!-- 顶栏（布局空间，mpv 矩形之外） -->
    <header class="p-top" data-tauri-drag-region>
      <button class="p-capsule back" title="返回 (Esc)" aria-label="返回" @click="exit">‹ {{ title }}<template v-if="subtitle"> · {{ subtitle }}</template></button>
      <span class="p-spacer" data-tauri-drag-region />
      <span v-if="api.isMock" class="p-capsule static">演示播放</span>
      <span v-else class="p-capsule static engine-badge" :title="textureDiagTitle">{{ engineBadgeText }}</span>
      <!-- 速率徽标：有真实数据才显示数值；起播测速期明示状态，
           不再用「↓ -- · 缓冲 --s」占位装有数据（0.7.2 真机反馈） -->
      <span v-if="!error && (rateLabel || starting || buffering)" class="p-capsule static rate-badge" title="实时下载速率 / 缓冲时长">{{ rateLabel || '↓ 测速中…' }}</span>
      <WindowControls class="on-dark" />
    </header>

    <div class="p-middle">
      <div
        ref="videoArea" class="video-area"
        @click="togglePause" @dblclick="toggleFullscreen"
        @wheel.prevent="setVolume(volume + (Math.sign(-$event.deltaY) * 5))"
      >
        <canvas
          v-show="engine === 'texture' && !api.isMock"
          id="yiemby-texture-canvas" class="texture-canvas" aria-hidden="true"
        />
        <div v-if="api.isMock" class="mock-stage">
          <img decoding="async"
            v-if="current.backdrop_url || current.poster_url" class="mock-bg"
            :src="current.backdrop_url || current.poster_url" alt=""
          />
          <div class="mock-shade" />
          <div class="mock-center">
            <div class="mt">{{ title }}</div>
            <div class="ms">{{ subtitle || '壹EMBY PLAYER' }}</div>
            <button v-if="displayPaused" class="big-play" aria-label="播放" @click.stop="togglePause">▶</button>
          </div>
        </div>
        <!-- 弹幕层：Danmaku 库渲染进此容器，pointer-events none 不挡点击/滚轮 -->
        <div
          ref="danmuLayerEl" class="danmu-layer" aria-hidden="true"
          :style="danmuLayerStyle"
        />
        <div v-if="buffering && !error" class="buffering">
          <div class="load-brand" role="status" aria-label="正在加载影片">
            <img class="load-logo" src="../assets/logo.png" alt="" aria-hidden="true" />
            <div class="load-bar" aria-hidden="true"><i /></div>
            <p class="load-meta">{{ starting ? '正在加载影片…' : '缓冲中…' }}<template v-if="rateLabel"> {{ rateLabel }}</template></p>
            <template v-if="loadStuck">
              <p class="load-meta">画面长时间未出现，可能是线路卡住或解码异常</p>
              <div style="display:flex;gap:16px">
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
            <div style="display:flex;gap: 16px;justify-content:center">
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
                <FallbackImg v-if="ep.poster_url || ep.backdrop_url" :srcs="[ep.poster_url, ep.backdrop_url]" alt="" />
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
    <footer ref="bottomEl" class="p-bottom" @click.stop>
      <div class="preview-zone" :class="{ open: previewVisible }">
        <div
          v-if="previewVisible" class="trick-preview time-only"
          :style="{ left: `clamp(48px, ${hoverPct}%, calc(100% - 48px))` }"
        >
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
            <div class="seek-buffered" :style="{ width: bufferedPct + '%' }" title="已预加载" />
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
        <button class="p-btn play-main" :title="displayPaused ? '播放 (空格)' : '暂停 (空格)'" :aria-label="displayPaused ? '播放' : '暂停'" @click="togglePause">
          {{ displayPaused ? '▶' : '❚❚' }}
        </button>
        <button class="p-btn" title="前进 10 秒 (→)" aria-label="前进 10 秒" @click="seekBy(10)">↻<span class="lbl">10</span></button>
        <button v-if="nextItem" class="p-btn" title="下一集 (N)" aria-label="下一集" @click="playNext">⏭</button>
        <!-- 跳过片头进控件行（原独立行会展开挤压视频）；电影不显示 p-now -->
        <button v-if="showSkipIntro" class="skip-intro" aria-label="跳过片头" @click="skipIntro">跳过片头 ⏭ <small>(S)</small></button>
        <span v-if="subtitle" class="p-now" :title="subtitle">{{ subtitle }}</span>

        <span class="p-spacer" />

        <button
          class="p-chip chip-danmu" :class="{ on: danmuOn }" :title="danmuChipTitle"
          aria-label="弹幕开关" :aria-pressed="danmuOn" @click="toggleMenu('danmu', $event)"
        >弹幕 {{ danmuOn ? '开' : '关' }}</button>
        <button
          class="p-chip chip-a4k" :class="{ on: anime4kState !== 'off' && anime4kState !== 'auto' }"
          title="Anime4K (A 循环切换)" aria-label="Anime4K 档位" :aria-expanded="openMenu === 'anime4k'" @click="toggleMenu('anime4k', $event)"
        ><span class="a4k-prefix">Anime4K · </span>{{ anime4kLabel }}</button>
        <button class="p-chip chip-sub" :class="{ on: curSubtitle !== -1 }" title="双字幕" aria-label="字幕与双字幕" :aria-expanded="openMenu === 'subtitle'" @click="toggleMenu('subtitle', $event)">
          {{ subtitleLabel }}
        </button>
        <button class="p-chip chip-audio" title="音轨" aria-label="音轨" :aria-expanded="openMenu === 'audio'" @click="toggleMenu('audio', $event)">{{ audioLabel }}</button>
        <button class="p-chip chip-shot" title="截图 (P)" aria-label="截图" :disabled="screenshotBusy" @click="screenshot">
          📷<span class="shot-label"> {{ screenshotBusy ? '截图中…' : '截图' }}</span>
        </button>
        <button class="p-chip chip-speed" title="倍速" aria-label="播放速度" :aria-expanded="openMenu === 'speed'" @click="toggleMenu('speed', $event)">{{ speed }}×</button>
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
          v-if="queueItems.length > 1" class="p-chip chip-queue" :class="{ on: queueOpen }"
          title="选集队列 (Q)" aria-label="选集队列" :aria-expanded="queueOpen" @click="toggleQueue"
        >队列</button>
        <button class="p-btn" title="全屏 (F)" aria-label="全屏" @click="toggleFullscreen">⛶</button>
      </div>

      <!-- 菜单条：底栏内部绝对定位覆盖层（scoped style），不占布局、
           不进 mpv 矩形；覆盖控件行，故自带关闭钮（Esc 亦可关） -->
      <div
        v-if="openMenu && !useOverlayMenu" ref="menuEl" class="menu-strip popover"
        :style="menuStyle"
      >
        <div class="ms-head">
          <span class="ms-title">{{ { anime4k: 'ANIME4K 超分', danmu: '弹幕', speed: '播放速度', audio: '音轨', subtitle: '字幕' }[openMenu] }}<template v-if="openMenu === 'danmu'"> · {{ danmuStatus === 'loading' ? '匹配中…' : danmuStatus === 'ok' ? `已匹配 ${danmuCount} 条` : danmuStatus === 'none' ? '未匹配' : danmuStatus }}</template></span>
          <button class="ms-close" aria-label="关闭菜单" @click="openMenu = null; pokeUi()">
            <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.5" stroke-linecap="round" aria-hidden="true"><path d="M18 6 6 18M6 6l12 12"/></svg>
          </button>
        </div>
        <div class="ms-body">
        <template v-if="openMenu === 'anime4k'">
          <Anime4kPicker
            :model-value="anime4kState" :restore="a4kRestore" :enhance="a4kEnhance"
            @update:model-value="setAnime4k"
            @update:restore="(v) => toggleA4kOpt('restore', v)"
            @update:enhance="(v) => toggleA4kOpt('enhance', v)"
          />
        </template>
        <template v-else-if="openMenu === 'danmu'">
          <div class="ms-row ms-row-2">
            <button :class="{ on: danmuOn }" @click="toggleDanmu">{{ danmuOn ? '关闭弹幕' : '开启弹幕' }}</button>
            <button @click="loadDanmu(current, { force: true })">重新匹配</button>
          </div>
          <template v-if="danmuCandidates.length">
            <span class="ms-sub">匹配源</span>
            <div class="ms-chips">
              <button
                v-for="c in danmuCandidates.slice(0, 8)" :key="c.episode_id"
                :class="{ on: String(danmuCurrentId) === String(c.episode_id) }"
                :title="[c.episode_title, c.reason].filter(Boolean).join(' · ')"
                @click="switchDanmuCandidate(c.episode_id)"
              >{{ c.anime_title || '未命名源' }}{{ danmuTried[c.episode_id] != null ? ` · ${danmuTried[c.episode_id]}条` : '' }}</button>
            </div>
          </template>
          <div class="ms-adjust">
            <span class="ms-sub">透明度 {{ Math.round(danmuSettings.opacity * 100) }}%</span>
            <button aria-label="透明度减小" @click="adjustDanmu('danmu-opacity-down')">−</button>
            <button aria-label="透明度增大" @click="adjustDanmu('danmu-opacity-up')">＋</button>
            <span class="ms-sub">字号 {{ danmuSettings.fontSize }}px</span>
            <button aria-label="字号减小" @click="adjustDanmu('danmu-font-down')">−</button>
            <button aria-label="字号增大" @click="adjustDanmu('danmu-font-up')">＋</button>
            <span class="ms-sub">速度 {{ danmuSettings.speed.toFixed(2) }}×</span>
            <button aria-label="速度减小" @click="adjustDanmu('danmu-speed-down')">−</button>
            <button aria-label="速度增大" @click="adjustDanmu('danmu-speed-up')">＋</button>
          </div>
          <div class="ms-row ms-row-2">
            <button :class="{ on: danmuSettings.antiOcclusion }" :aria-pressed="danmuSettings.antiOcclusion" @click="adjustDanmu('danmu-anti-toggle')">防遮挡 {{ danmuSettings.antiOcclusion ? '开' : '关' }}</button>
            <button :class="{ on: danmuSettings.bufferSync }" :aria-pressed="danmuSettings.bufferSync" @click="adjustDanmu('danmu-bufsync-toggle')">缓冲同步 {{ danmuSettings.bufferSync ? '开' : '关' }}</button>
          </div>
        </template>
        <template v-else-if="openMenu === 'speed'">
          <div class="ms-chips ms-speeds">
            <button v-for="s in SPEEDS" :key="s" :class="{ on: speed === s }" :aria-pressed="speed === s" :aria-label="`${s} 倍速`" @click="setSpeed(s)">{{ s }}×</button>
          </div>
        </template>
        <template v-else-if="openMenu === 'audio'">
          <span v-if="!mediaSource?.audio_tracks?.length" class="ms-empty">无可选音轨信息</span>
          <div v-else class="ms-list">
            <button
              v-for="tr in mediaSource?.audio_tracks || []" :key="tr.index"
              :class="{ on: curAudio === tr.index }" :aria-pressed="curAudio === tr.index"
              :title="trackLabel(tr, '音轨')" @click="setAudio(tr.index)"
            >{{ trackLabel(tr, '音轨') }}<small>{{ [tr.codec, tr.channels ? tr.channels + ' 声道' : ''].filter(Boolean).join(' · ') }}</small></button>
          </div>
        </template>
        <template v-else-if="openMenu === 'subtitle'">
          <div class="ms-group">
            <span class="ms-sub">主字幕</span>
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
          <div class="ms-group">
            <span class="ms-sub">副字幕</span>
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
        </template>
        </div>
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
.p-bottom { position: relative; flex: 0 0 auto; padding: 2px 24px 8px; }
/* 进度条贴近控件行：此前 seek36+controls52+padding 约 112px，时间/
   进度条离按钮太远（beta.4 真机）。收紧 seek28 + controls46。 */
.seek-row { height: 28px; min-height: 28px; }
.seek-bar { height: 22px; }
.engine-badge { max-width: none; overflow: visible; text-overflow: clip; flex: 0 0 auto; font-variant-numeric: tabular-nums; }
.seek-buffered { position: absolute; left: 0; top: 0; bottom: 0; border-radius: 4px; background: rgba(255,255,255,.42); }
.p-controls {
  height: 46px; min-height: 46px; flex-wrap: nowrap;
  overflow-x: auto; overflow-y: hidden; scrollbar-width: none;
}
.p-controls::-webkit-scrollbar { display: none; }
.p-controls .p-chip { min-width: 0; flex-shrink: 1; }
.p-controls .p-now { min-width: 0; flex-shrink: 1; }
.p-controls .skip-intro { min-height: 36px; padding: 8px 16px; white-space: nowrap; flex: 0 0 auto; }
.vol-wrap { flex: 0 1 auto; min-width: 0; }
.vol-wrap input[type="range"] { width: 64px; min-width: 36px; }
/* 小屏底栏适配（beta.12 真机：窄窗控件挤爆截断）：
   控件总宽约 1100px+，此前 nowrap+横滚，右侧控件被截在屏外够不着。
   三档收纳、不藏功能：1180 藏集名+收紧，1020 缩长标签，
   880 起换两行全部露出（底栏变高、视频让位，好过截断）。 */
@media (max-width: 1180px) {
  .p-bottom { padding-left: 16px; padding-right: 16px; }
  .p-controls { gap: 6px; }
  .p-controls .p-now { display: none; }
  .p-controls .p-chip { padding: 8px 10px; }
  .vol-wrap input[type="range"] { width: 48px; }
}
@media (max-width: 1020px) {
  .a4k-prefix, .shot-label { display: none; }
  .p-controls .chip-sub, .p-controls .chip-audio { max-width: 104px; }
  .vol-wrap input[type="range"] { width: 40px; min-width: 32px; }
  .seek-row { gap: 8px; }
  .p-time { min-width: 40px; }
}
@media (max-width: 880px) {
  .p-controls {
    flex-wrap: wrap; height: auto; min-height: 46px;
    overflow: visible; row-gap: 2px; padding-bottom: 2px;
  }
  .p-controls .p-spacer { display: none; }
  .p-controls .p-btn:last-child { margin-left: auto; }
}
@media (max-width: 640px) {
  .p-bottom { padding-left: 8px; padding-right: 8px; }
  .p-controls .p-btn { width: 36px; height: 36px; flex-basis: 36px; }
  .p-controls .p-btn.play-main { width: 44px; height: 44px; flex-basis: 44px; }
  .p-controls .p-chip { padding: 6px 8px; font-size: 12px; min-height: 32px; }
  .p-controls .skip-intro { padding: 8px 10px; }
  .p-controls .chip-sub, .p-controls .chip-audio { max-width: 84px; }
}


/* 时轴预览：底栏内覆盖（原 .preview-zone.open 展开 118px 挤视频） */
.preview-zone {
  position: absolute; left: 22px; right: 22px; top: 0; bottom: 0;
  height: auto; pointer-events: none; z-index: 9;
}
.preview-zone.open { height: auto; }
.trick-preview { width: 136px; bottom: 4px; }
.trick-time { padding: 3px 0 4px; font-size: 11px; }

/* 菜单条（0.7.2 重做）：标题行固定 + 内容区独立滚动。
   根因：此前继承 .menu-strip 的 flex-wrap:wrap，菜单高度一受
   max-height 限制就把标题/内容折成左右两列，内容整列溢出
   右缘被截断（960 宽实测 22 个元素溢出、picker 超 148px）。 */
.menu-strip.popover {
  position: absolute; /* left/width 由 menuStyle 按触发按钮锚定（0.7.1） */
  bottom: calc(100% + 8px); /* 向上展开覆盖视频区下沿 */
  margin-top: 0; max-height: min(72vh, calc(100vh - 120px));
  overflow: hidden; padding: 0;
  display: flex; flex-direction: column; flex-wrap: nowrap; align-items: stretch;
  box-sizing: border-box;
  z-index: 20;
  box-shadow: 0 18px 48px rgba(0, 0, 0, 0.55);
}
.menu-strip.popover .ms-head {
  flex: 0 0 auto;
  display: grid; grid-template-columns: minmax(0, 1fr) 28px; align-items: center; gap: 16px;
  padding: 12px 16px 8px; border-bottom: 1px solid rgba(255,255,255,.09);
}
.menu-strip.popover .ms-title {
  margin-right: 0; min-width: 0;
  overflow: hidden; text-overflow: ellipsis; white-space: nowrap;
}
.menu-strip.popover .ms-close {
  min-height: 28px; height: 28px; width: 28px; padding: 0; flex: 0 0 auto;
  display: inline-flex; align-items: center; justify-content: center; text-align: center;
  line-height: 0;
}
.menu-strip.popover .ms-close svg { display: block; }
.menu-strip.popover .ms-body {
  flex: 1 1 auto; min-height: 0; min-width: 0;
  overflow-y: auto; overflow-x: hidden;
  padding: 12px 16px 16px;
  display: flex; flex-direction: column; flex-wrap: nowrap; align-items: stretch; gap: 12px;
  scrollbar-width: thin; scrollbar-gutter: stable;
}
.menu-strip.popover .ms-body > * { flex: 0 0 auto; min-width: 0; max-width: 100%; }
.menu-strip.popover .ms-sub {
  font-size: 11px; letter-spacing: 1px; color: var(--faint); font-weight: 600; white-space: nowrap;
}
.menu-strip.popover .ms-row { display: grid; gap: 8px; }
.menu-strip.popover .ms-row-2 { grid-template-columns: 1fr 1fr; }
.menu-strip.popover .ms-row button { text-align: center; }
.menu-strip.popover .ms-chips { display: flex; flex-wrap: wrap; gap: 8px; }
.menu-strip.popover .ms-speeds button { flex: 1 1 0; text-align: center; padding: 4px 8px; }
.menu-strip.popover .ms-list { display: grid; gap: 8px; }
.menu-strip.popover .ms-list button { width: 100%; }
.menu-strip.popover .ms-adjust {
  display: grid; grid-template-columns: 1fr 44px 44px; gap: 8px; align-items: center;
  padding-top: 12px; border-top: 1px solid rgba(255,255,255,.09);
}
.menu-strip.popover .ms-adjust button { text-align: center; padding: 4px 0; }
.menu-strip.popover .ms-group {
  display: grid; grid-template-columns: 56px 1fr; gap: 8px 16px; align-items: start;
}
.menu-strip.popover .ms-group + .ms-group {
  padding-top: 12px; border-top: 1px solid rgba(255,255,255,.09);
}
.menu-strip.popover .ms-group .ms-sub { padding-top: 10px; }
.menu-strip.popover .a4k-picker { width: 100%; }
.menu-strip.popover .a4k-btn { text-align: center; }
.trick-preview.time-only { width: auto; min-width: 64px; }
.trick-preview.time-only .trick-time { padding: 4px 16px 8px; font-size: 12.5px; }
.loading-pill { display: inline-flex; align-items: center; gap: 8px; }
.spinner.small {
  width: 14px; height: 14px; border-width: 2px; margin: 0; flex: 0 0 auto;
}
.menu-strip button { min-height: 34px; padding: 4px 16px; }

.rate-badge { font-variant-numeric: tabular-nums; white-space: nowrap; }

/* 弹幕层 */
.danmu-layer {
  position: absolute; inset: 0; z-index: 3;
  overflow: hidden; pointer-events: none;
  font-weight: 600; line-height: 1.4;
}
.danmu-layer > div { font-weight: 600; line-height: 1.4; }
/* 纹理 canvas：铺满视频区，DOM 控件/弹幕在其上（z-index 3+） */
.texture-canvas {
  position: absolute; inset: 0; z-index: 1;
  width: 100%; height: 100%; display: block;
  object-fit: contain; background: #000; pointer-events: none;
}
</style>

<style scoped>
/* 0.6.1 底部唤出热区：底栏隐藏时 pointer-events 关闭，视频区 mousemove
   被 mpv 子窗口吞掉，靠底部条接鼠标（与顶部热区对称） */
.p-bottom-hot {
  position: absolute; bottom: 0; left: 0; right: 0; height: 28px; z-index: 8;
}
.player.show-ui .p-bottom-hot { pointer-events: none; }
.menu-strip.popover .a4k-picker { width: 100%; }

/* 0.6.21 关闭瞬间清黑层：黑底与全部子层立即不可见、不挡点击，
   详情页在停播清理完成前就能露出来，不等 mpv 子窗销毁。 */
.player.closing { background: transparent !important; pointer-events: none; }
.player.closing > * { visibility: hidden !important; }
</style>
