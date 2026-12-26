'use strict'

// 纹理引擎主进程执行器（0.7.0-beta.1 electron-libmpv）。
// Rust sidecar 是状态/上报权威：本模块只执行内部计划（候选链/属性）
// 与 player_cmd 动作队列，并把 libmpv 属性/事件节流转发 texture_event。
// 计划含 api_key URL / 代理地址：只在本进程内存，日志一律脱敏/不记值。

const path = require('node:path')
const fs = require('node:fs')

let Mpv = null
let loadErr = ''
try { Mpv = require('electron-libmpv') } catch (e) { loadErr = String((e && e.stack) || e) }

function redact(s) {
  return String(s || '')
    .replace(/([?&](?:api_key|token|password)=)[^&\s"']+/gi, '$1<redacted>')
    .replace(/(\/\/[^/@\s"']+):[^/@\s"']+@/g, '$1:<redacted>@')
    .slice(0, 400)
}

function fmtProp(v) {
  if (v == null) return ''
  return typeof v === 'object' ? JSON.stringify(v) : String(v)
}

// mpv 字符串格式属性是人读格式：cache-speed="1.494 MiB/s"、
// demuxer-cache-duration 可能带单位/时间格式。parseFloat 只取到
// 1.494，徽标恒显 ~0 B/s（beta.5 真机，NC mpv 0.40 实测坐实）。
// 数值属性一律走 node 格式取原始值；字符串只作兜底并认单位。
function parseMpvNumber(v) {
  if (typeof v === 'number') return Number.isFinite(v) ? v : null
  if (typeof v === 'boolean' || v == null) return null
  const s = String(v).trim()
  if (!s || s === 'no' || s === 'unavailable') return null
  const time = s.match(/^(?:(\d+):)?([0-5]?\d):([0-5]?\d(?:\.\d+)?)$/)
  if (time) return Number(time[1] || 0) * 3600 + Number(time[2]) * 60 + Number(time[3])
  const m = s.match(/^(-?[\d.]+)\s*([KMGT]?i?B(?:\/s)?|s|ms)?$/i)
  if (!m) { const n = parseFloat(s); return Number.isFinite(n) ? n : null }
  const mult = { b: 1, kb: 1e3, kib: 1024, mb: 1e6, mib: 1048576, gb: 1e9, gib: 1073741824, tb: 1e12, tib: 1099511627776, s: 1, ms: 0.001 }
  const unit = (m[2] || '').toLowerCase().replace(/\/s$/, '')
  return Number(m[1]) * (mult[unit] ?? 1)
}

class TexturePlayer {
  constructor({ getWindow, resourcesDir, log, sendEvent, invokeSidecar, sharedTexture }) {
    this.getWindow = getWindow
    this.resourcesDir = resourcesDir
    this.log = log
    this.sendEvent = sendEvent
    this.invokeSidecar = invokeSidecar
    this.sharedTexture = sharedTexture || null
    this.player = null
    this.plan = null
    this.generation = 0
    this.candidateIndex = 0
    this.pendingStartSec = 0
    this.sending = false
    this.pollTimer = null
    this.diagTimer = null
    this.lastProps = {}
    this.diag = { frames: 0, sharedFrames: 0, softwareFrames: 0, skipped: 0, importErr: '', sendErr: '', init: null, backendInfo: null }
    this.receiverReady = null // preload 上报: true/false/null(未知)
    this.eventChain = Promise.resolve()
    this.actionChain = Promise.resolve()
    this.stopped = true
    this.lastHttpCode = 0
    this.forwardedLoaded = false // file-loaded 补发兜底（每 loadfile 一次）
  }

  get active() { return !!this.player && !this.stopped }

  findLibmpv() {
    const names = process.platform === 'win32' ? ['libmpv-2.dll']
      : process.platform === 'darwin' ? ['libmpv.dylib', 'libmpv.2.dylib']
      : ['libmpv.so', 'libmpv.so.2']
    const dirs = [
      path.dirname(process.execPath),
      process.resourcesPath || '',
      this.resourcesDir || '',
      path.join(__dirname, '..', 'resources'),
      path.join(__dirname, '..'),
      process.cwd(),
    ]
    for (const d of dirs) {
      if (!d) continue
      for (const n of names) {
        const c = path.join(d, n)
        try { if (fs.existsSync(c)) return c } catch {}
      }
    }
    return '' // 空 = 让原生模块走系统库搜索（Linux NC 验收）
  }

  prop(name) {
    try { return this.player ? this.player.getRawProperty(name) : '' } catch { return '' }
  }
  // 原始数值（node 格式）：字符串格式是人读值，数值解析会失真（见上）
  propNum(name) {
    if (!this.player) return null
    try {
      const v = this.player.getRawProperty(name, 'node')
      const n = parseMpvNumber(v)
      if (n != null) return n
    } catch {}
    return parseMpvNumber(this.prop(name))
  }
  propNode(name) {
    if (!this.player) return null
    try { return this.player.getRawProperty(name, 'node') } catch { return null }
  }
  setProp(name, value) {
    if (!this.player) return false
    try { this.player.property(name, String(value)); return true } catch (e) {
      this.log(`[texture] property ${name} 设置失败: ${redact(e && e.message)}`)
      return false
    }
  }
  command(...args) {
    if (!this.player) return false
    try { this.player.command(...args.map(String)); return true } catch (e) {
      this.log(`[texture] command ${args[0]} 失败: ${redact(e && e.message)}`)
      return false
    }
  }

  // 控制直达（0.7.4-beta.1）：pause/seek/volume/speed 在主进程先执行，
  // sidecar 异步对账记意图/上报。generation 守卫防切集串集；失败抛
  // 中文错误，调用方回退原 sidecar 路径并提示，禁静默。
  // 返回对账用的有效命令（seek_by 换算成绝对 seek_to，与已执行一致）。
  directControl(cmd, value, generation) {
    if (!this.active) throw new Error('纹理播放器未运行')
    if (generation !== this.generation) {
      throw new Error(`控制命令已过期（集数已切换 gen=${generation}->${this.generation}）`)
    }
    const num = Number(value)
    switch (cmd) {
      case 'pause':
      case 'resume': {
        const target = cmd === 'pause'
        if (!this.setProp('pause', target ? 'yes' : 'no')) throw new Error('暂停控制执行失败')
        // 立即更新本地属性缓存，轮询/property-change 对账不回滚
        this.lastProps.pause = target
        return { cmd, value: null }
      }
      case 'seek_to': {
        if (!Number.isFinite(num)) throw new Error('seek 需要秒数')
        const target = Math.max(0, num)
        if (!this.command('seek', String(target), 'absolute')) throw new Error('seek 执行失败')
        return { cmd: 'seek_to', value: target }
      }
      case 'seek_by': {
        if (!Number.isFinite(num)) throw new Error('seek 需要秒数')
        const pos = this.propNum('time-pos')
        if (pos == null) throw new Error('当前播放位置未知，seek 未执行')
        const target = Math.max(0, pos + num)
        if (!this.command('seek', String(target), 'absolute')) throw new Error('seek 执行失败')
        return { cmd: 'seek_to', value: target }
      }
      case 'volume': {
        if (!Number.isFinite(num)) throw new Error('音量需要 0-100')
        const vol = Math.max(0, Math.min(100, num))
        if (!this.setProp('volume', String(vol))) throw new Error('音量控制执行失败')
        this.lastProps.volume = vol
        return { cmd, value: vol }
      }
      case 'speed': {
        if (!Number.isFinite(num)) throw new Error('倍速需要数值')
        const speed = Math.max(0.25, Math.min(4, num))
        if (!this.setProp('speed', String(speed))) throw new Error('倍速控制执行失败')
        this.lastProps.speed = speed
        return { cmd, value: speed }
      }
      default:
        throw new Error(`不支持直达的控制命令: ${cmd}`)
    }
  }

  shaderPaths(plan) {
    const sep = process.platform === 'win32' ? ';' : ':'
    const out = []
    for (const p of plan.glsl_paths || []) {
      if (fs.existsSync(p)) { out.push(p); continue }
      const alt = path.join(this.resourcesDir || '', 'shaders', path.basename(p))
      if (fs.existsSync(alt)) out.push(alt)
      else this.log(`[texture] Anime4K 着色器不存在，跳过: ${path.basename(p)}`)
    }
    return out.join(sep)
  }

  applyPlanProps(plan) {
    const hwdec = process.platform !== 'win32' && /^d3d11/.test(plan.hwdec || '')
      ? 'auto-safe' : (plan.hwdec || 'auto-safe')
    this.setProp('hwdec', hwdec)
    if (plan.gpu_adapter) this.setProp('d3d11-adapter', plan.gpu_adapter)
    if (plan.proxy) this.setProp('http-proxy', plan.proxy) // 值不进日志
    this.setProp('cache', 'yes')
    this.setProp('demuxer-max-bytes', String(Math.max(64, plan.cache_mb || 1024) * 1024 * 1024))
    this.setProp('demuxer-max-back-bytes', String(Math.max(32, Math.floor((plan.cache_mb || 1024) / 4)) * 1024 * 1024))
    this.setProp('cache-secs', '120')
    this.setProp('demuxer-readahead-secs', '30')
    this.setProp('audio-buffer', '1')
    // 音频兼容默认（beta.4）：不直通（spdif 空）、解码后按设备声道
    // downmix（TrueHD/DTS-HD/E-AC-3 多声道到立体声设备不静默无声）、
    // 音量/mute 显式初值。wid 子进程同为 mpv 默认，此前纹理路径未显式
    // 设置，libmpv 宿主默认值差异无法从日志判断，现钉死并进诊断。
    this.setProp('audio-spdif', '')
    this.setProp('audio-channels', 'auto-safe')
    this.setProp('audio-normalize-downmix', 'yes')
    this.setProp('volume', '100')
    this.setProp('mute', 'no')
    this.setProp('video-sync', 'display-resample')
    this.setProp('framedrop', 'vo')
    this.setProp('cache-pause-initial', 'no')
    this.setProp('keep-open', 'yes')
    this.setProp('ytdl', 'no')
    this.setProp('osc', 'no')
    this.setProp('osd-level', '0')
    this.setProp('secondary-sub-ass-override', 'no')
    if (plan.sdr_to_hdr) {
      this.setProp('inverse-tone-mapping', 'yes')
      this.setProp('target-peak', '1000')
    }
    const sub = plan.sub || {}
    if (sub.font) this.setProp('sub-font', sub.font)
    if (sub.color) this.setProp('sub-color', sub.color)
    if (sub.style === 'box') {
      this.setProp('sub-border-style', 'background-box')
      this.setProp('sub-back-color', '#99000000')
      this.setProp('sub-ass-override', 'force')
    } else if (sub.style === 'outline') {
      this.setProp('sub-border-style', 'outline-and-shadow')
      this.setProp('sub-border-size', '2')
      this.setProp('sub-shadow-offset', '1')
      this.setProp('sub-ass-override', 'force')
    }
    // 副字幕独立样式：mpv 无完整 secondary-sub-* 样式集，尽力设置，
    // 不支持的属性 libmpv 会报错被 setProp 吞掉并记日志（不如实假装）。
    const sub2 = plan.sub2 || {}
    if (sub2.font) this.setProp('secondary-sub-font', sub2.font)
    if (sub2.color) this.setProp('secondary-sub-color', sub2.color)
    const glsl = this.shaderPaths(plan)
    this.setProp('glsl-shaders', glsl)
    this.log(`[texture] 属性已应用 hwdec=${hwdec} anime4k=${plan.anime4k_mode} glsl=${glsl ? glsl.split(process.platform === 'win32' ? ';' : ':').length + '个' : '关'} proxy=${plan.proxy ? '有' : '直连'} hdr_output=${!!plan.hdr_output} sdr_to_hdr=${!!plan.sdr_to_hdr}`)
  }

  makePlayer(width, height) {
    const libmpvPath = this.findLibmpv()
    this.log(`[texture] libmpv 路径: ${libmpvPath || '(系统库搜索)'}`)
    return new Mpv({
      libmpvPath,
      width, height,
      onEvent: (evt) => this.onLibmpvEvent(evt),
      onFrame: (frame) => this.onFrame(frame),
    })
  }

  onFrame(frame) {
    this.diag.frames++
    // 首帧立即推 diag：前端据 frames>0 清加载层，不等 1s 轮询
    if (this.diag.frames === 1) { try { this.pushDiag() } catch {} }
    const win = this.getWindow()
    try {
      if (frame.kind === 'sharedTexture' && frame.handle && this.sharedTexture && win && !win.isDestroyed()) {
        this.diag.sharedFrames++
        if (this.sending) { this.diag.skipped++; return }
        this.sending = true
        let imported
        try {
          imported = this.sharedTexture.importSharedTexture({
            textureInfo: {
              pixelFormat: frame.pixelFormat,
              codedSize: { width: frame.width, height: frame.height },
              handle: frame.handle,
            },
            allReferencesReleased: () => { try { imported.release() } catch {} },
          })
        } catch (e) {
          this.diag.importErr = redact(e && e.message)
          this.sending = false
          return
        }
        this.sharedTexture.sendSharedTexture({ frame: win.webContents.mainFrame, importedSharedTexture: imported })
          .catch((e) => {
            this.diag.sendErr = redact(e && e.message)
            try { imported.release() } catch {} // 发送失败渲染端不会释放，主进程兜底防纹理泄漏
          })
          .finally(() => { this.sending = false })
      } else if (frame.kind === 'software' && frame.buffer && win && !win.isDestroyed()) {
        this.diag.softwareFrames++
        if (!this.sending) {
          this.sending = true
          win.webContents.send('yiemby:sw-frame', frame.buffer, frame.width, frame.height,
            frame.stride || frame.width * 4, frame.pixelFormat)
          setTimeout(() => { this.sending = false }, 30)
        } else this.diag.skipped++
      }
    } catch (e) {
      this.diag.importErr = redact(e && e.message)
    } finally {
      try { this.player && this.player.releaseFrame(frame.slotId, frame.generation) } catch {}
    }
  }

  onLibmpvEvent(evt) {
    if (!evt || this.stopped) return
    const type = String(evt.type || '')
    // 日志事件里抠 HTTP 码供候选换链（不记原文，防 URL 泄漏）
    const text = `${evt.name || ''} ${evt.value || ''} ${evt.text || ''} ${evt.message || ''}`
    const m = text.match(/http(?: error| status|\/|\s)[^\d]{0,12}(403|404)\b/i)
      || text.match(/returned\s+(403|404)\b/i)
    if (m) this.lastHttpCode = Number(m[1])
    // property-change 直转（observe 的 pause/time-pos 等）：不只靠轮询，
    // 轮询万一堵住状态机仍有进度。time-pos 节流靠 sidecar 快照节流。
    if (type === 'property-change' && evt.name) {
      const name = String(evt.name)
      if (['pause', 'time-pos', 'duration', 'paused-for-cache'].includes(name)) {
        let value = evt.value
        if (name === 'pause' || name === 'paused-for-cache') {
          value = value === true || value === 'yes' || value === 'true'
        } else {
          value = parseFloat(value)
          if (!Number.isFinite(value)) return
          if (name === 'time-pos') {
            const prev = this.lastProps[name]
            if (prev != null && Math.abs(value - prev) < 0.2) return
          }
        }
        if (this.lastProps[name] !== value) {
          this.lastProps[name] = value
          this.forwardEvent({ type: 'property', name, value })
        }
      }
      return
    }
    if (type === 'file-loaded') this.forwardedLoaded = true
    if (type === 'file-loaded' || type === 'playback-restart') {
      if (type === 'file-loaded' && this.pendingStartSec > 1) {
        const t = this.pendingStartSec
        this.pendingStartSec = 0
        this.command('seek', String(t), 'absolute')
      }
      this.forwardEvent({ type })
    } else if (type === 'end-file') {
      this.forwardEvent({
        type, reason: String(evt.reason || evt.value || ''),
        http_code: this.lastHttpCode || undefined,
        file_error: redact(evt.error || evt.file_error || evt.text || evt.message || ''),
      })
      this.lastHttpCode = 0
    }
  }

  forwardEvent(payload) {
    const gen = this.generation
    this.eventChain = this.eventChain.then(async () => {
      try {
        const res = await this.invokeSidecar('texture_event', { generation: gen, ...payload })
        if (res && Array.isArray(res.actions)) await this.executeActions(res.actions)
      } catch (e) {
        this.log(`[texture] texture_event 转发失败 type=${payload.type}: ${redact(e && e.message)}`)
      }
    })
    return this.eventChain
  }

  parseTrackList(raw) {
    if (!raw) return null
    try {
      const v = JSON.parse(raw)
      if (Array.isArray(v)) return v
    } catch {}
    return null
  }

  startPolling() {
    this.stopPolling()
    let tick = 0
    // diag 独立定时：属性轮询万一异常/堵住，诊断与清加载证据不断流
    this.diagTimer = setInterval(() => {
      if (!this.active) return
      try { this.pushDiag() } catch (e) { this.log(`[texture] pushDiag 失败: ${redact(e && e.message)}`) }
    }, 1000)
    this.diagTimer.unref?.()
    this.pollTimer = setInterval(() => {
      if (!this.active) return
      try { this.pollOnce(++tick) } catch (e) {
        this.log(`[texture] 属性轮询异常（继续）: ${redact(e && e.message)}`)
      }
    }, 250)
    this.pollTimer.unref?.()
  }
  pollOnce(tick) {
      const num = (n) => this.propNum(n)
      const flag = (n) => {
        const v = this.propNode(n)
        if (typeof v === 'boolean') return v
        const s = String(this.prop(n)).toLowerCase()
        return s === 'yes' || s === 'true' ? true : s === 'no' || s === 'false' ? false : null
      }
      const track = (n) => { const i = this.propNum(n); return i == null ? -1 : Math.trunc(i) }
      const timePos = num('time-pos')
      // 速率/缓冲多路兜底：原始属性优先；缓冲退 cache-time-pos，
      // 速度退 demuxer-cache-state.total-bytes 差分（1s 采样）。
      let cacheSpeed = num('cache-speed')
      let bufferSec = num('demuxer-cache-duration')
      const cacheTime = num('demuxer-cache-time')
      if ((bufferSec == null || bufferSec <= 0) && cacheTime != null && timePos != null) {
        bufferSec = Math.max(0, cacheTime - timePos)
      }
      if (tick % 4 === 0) {
        const cs = this.propNode('cache-state') // beta.7 Kimi 深研：total-bytes/speed/idle/eof-cached 在 cache-state，demuxer-cache-state 只有 seekable-ranges，差分恒 null
        const total = cs && typeof cs === 'object' ? parseMpvNumber(cs['total-bytes']) : null
        const now = Date.now()
        if (total != null && this._rateSample && total >= this._rateSample.total) {
          const dt = (now - this._rateSample.at) / 1000
          if (dt >= 0.5) this._derivedSpeed = (total - this._rateSample.total) / dt
        }
        if (total != null) this._rateSample = { total, at: now }
        this._cacheIdle = !!(cs && cs.idle)
        this._cacheEof = !!(cs && cs['eof-cached'])
        const csSpeed = cs && typeof cs === 'object' ? parseMpvNumber(cs.speed) : null
        if (csSpeed != null && csSpeed > 0) this._derivedSpeed = csSpeed
      }
      if ((cacheSpeed == null || cacheSpeed <= 0) && this._derivedSpeed > 0 && !this._cacheIdle) {
        cacheSpeed = this._derivedSpeed
      }
      this._lastRate = { cacheSpeed: cacheSpeed ?? 0, bufferSec: bufferSec ?? 0 }
      // 速率证据进日志（10s 一行）：真机再报 0 可直接判哪一环
      if (tick % 40 === 0) {
        this.log(`[texture] rate cache-speed=${Math.round(cacheSpeed ?? 0)}B/s buffer=${(bufferSec ?? 0).toFixed(1)}s cache-time=${cacheTime ?? '-'} pos=${timePos ?? '-'} idle=${!!this._cacheIdle} eof=${!!this._cacheEof}`)
      }
      const props = {
        'time-pos': timePos,
        duration: num('duration'),
        pause: flag('pause'),
        'paused-for-cache': flag('paused-for-cache'),
        volume: num('volume'),
        speed: num('speed'),
        aid: track('aid'),
        sid: track('sid'),
        'secondary-sid': track('secondary-sid'),
        'cache-speed': cacheSpeed,
        'demuxer-cache-duration': bufferSec,
      }
      for (const [name, value] of Object.entries(props)) {
        if (value == null) continue
        const prev = this.lastProps[name]
        const changed = name === 'time-pos'
          ? prev == null || Math.abs(value - prev) >= 0.2
          : prev !== value
        if (changed) {
          this.lastProps[name] = value
          this.forwardEvent({ type: 'property', name, value })
        }
      }
      // aid/编码落地确认进日志：选轨后读回，查无声一眼可判
      // （aid=-1/no、codec 空、ao 空分别指向选轨/解码/输出问题）
      const aidNow = props.aid
      const codecNow = String(this.prop('audio-codec') || '')
      if (aidNow !== this._loggedAid || (codecNow && codecNow !== this._loggedCodec)) {
        this._loggedAid = aidNow; this._loggedCodec = codecNow
        this.log(`[texture] audio aid=${aidNow} codec=${codecNow || '-'} params=${fmtProp(this.prop('audio-params')) || '-'} ao=${String(this.prop('current-ao') || '-')} vol=${props.volume ?? '-'} mute=${String(this.prop('mute') || '-')}`)
      }
      // file-loaded 事件丢失兜底：已有时长+位置即证明加载完成，
      // 补发一次（真机实证画面已出仍报加载）。seek 续播位置同样成立。
      if (!this.forwardedLoaded && props.duration > 0 && props['time-pos'] != null) {
        this.forwardedLoaded = true
        this.log('[texture] file-loaded 事件未达，按 duration/time-pos 补发')
        this.forwardEvent({ type: 'file-loaded' })
        this.forwardEvent({ type: 'playback-restart' })
      }
      // track-list 1s 一查：弹幕 ASS 轨认领
      if (tick % 4 === 0) {
        let tracks = null
        try {
          const node = this.player.getRawProperty('track-list', 'node')
          if (Array.isArray(node)) tracks = node
        } catch {}
        if (!tracks) tracks = this.parseTrackList(this.prop('track-list'))
        if (tracks) this.forwardEvent({ type: 'track-list', tracks })
      }
  }
  stopPolling() {
    if (this.pollTimer) clearInterval(this.pollTimer)
    this.pollTimer = null
    if (this.diagTimer) clearInterval(this.diagTimer)
    this.diagTimer = null
  }

  pushDiag() {
    const p = (n) => { const v = this.prop(n); return v == null ? '' : String(v) }
    const num = (n) => this.propNum(n)
    // render API 下 hwdec-current/estimated-vf-fps 可能为空（真机徽标
    // hwdec?/-fps）：退到请求 hwdec 与 container/display fps，不装无数据。
    // 实测绘制帧率兜底：属性 fps 全空时用 diag.frames 差分，不显 -fps
    const nowMs = Date.now()
    let drawnFps = null
    if (this._fpsSample && nowMs > this._fpsSample.at) {
      drawnFps = (this.diag.frames - this._fpsSample.frames) * 1000 / (nowMs - this._fpsSample.at)
      if (!(drawnFps > 0)) drawnFps = null
    }
    this._fpsSample = { frames: this.diag.frames, at: nowMs }
    const fps = num('estimated-vf-fps') ?? num('container-fps') ?? drawnFps ?? num('estimated-display-fps') ?? num('display-fps')
    const hwdecCur = p('hwdec-current')
    const hwdecShow = hwdecCur && hwdecCur !== 'no' ? hwdecCur : (this.plan?.hwdec || hwdecCur || '')
    // diag 摘要进 main.log（10s 一行，0.7.1）：徽标再不对，
    // 发 main.log 即可判 diag 是没生成、属性为空还是前端没收到。
    this._diagLogTick = (this._diagLogTick || 0) + 1
    if (this._diagLogTick % 10 === 1) {
      this.log(`[texture] diag gen=${this.generation} hwdec=${hwdecShow || '-'} fps=${fps == null ? '-' : Math.round(fps * 10) / 10} drop=${num('frame-drop-count') ?? '-'} frames=${this.diag.frames} rate=${Math.round(this._lastRate?.cacheSpeed ?? 0)}B/s buffer=${(this._lastRate?.bufferSec ?? 0).toFixed(1)}s`)
    }
    this.sendEvent('texture-diag', {
      engine: 'texture',
      generation: this.generation,
      init: this.diag.init,
      backendInfo: this.diag.backendInfo,
      receiverReady: this.receiverReady,
      frames: this.diag.frames,
      sharedFrames: this.diag.sharedFrames,
      softwareFrames: this.diag.softwareFrames,
      skipped: this.diag.skipped,
      importErr: this.diag.importErr,
      sendErr: this.diag.sendErr,
      hwdecCurrent: hwdecShow,
      // 真实 hwdec 与请求值分开（0.7.2）：徽标只显示真实值，
      // 请求值 auto-safe 不许冒充已生效的硬解方式。
      hwdecActual: hwdecCur || '',
      hwdecRequested: this.plan?.hwdec || '',
      videoCodec: p('video-codec'),
      vfFps: fps == null ? '' : String(Math.round(fps * 10) / 10),
      displayFps: p('estimated-display-fps') || p('display-fps'),
      frameDrop: num('frame-drop-count') ?? 0,
      voDrop: num('vo-drop-frame-count') ?? 0,
      videoParams: p('video-params'),
      aid: num('aid'),
      audioCodec: p('audio-codec'),
      audioParams: fmtProp(this.prop('audio-params')),
      ao: p('current-ao') || p('ao'),
      volume: num('volume'),
      mute: p('mute'),
      glsl: !!p('glsl-shaders'),
      cacheSpeedBps: this._lastRate?.cacheSpeed ?? num('cache-speed') ?? 0,
      bufferSec: this._lastRate?.bufferSec ?? num('demuxer-cache-duration') ?? 0,
      cacheIdle: !!this._cacheIdle,
      cacheEof: !!this._cacheEof,
      candidateIndex: this.candidateIndex,
      candidateCount: this.plan?.candidates?.length || 0,
    })
  }

  // 启动纹理播放。失败抛中文 Error，调用方走 texture_fallback 回 wid。
  async start(plan, rect) {
    if (!Mpv) throw new Error(`纹理引擎原生模块加载失败：${redact(loadErr.split('\n')[0])}`)
    // receiverReady 可能为 null（preload 上报早于执行器创建/尚未上报）：
    // 等最多 2s，仍非 true 就抛错回退 wid，绝不黑屏无回退。
    for (let i = 0; i < 20 && this.receiverReady !== true; i++) {
      if (this.receiverReady === false) break
      await new Promise((r) => setTimeout(r, 100))
    }
    if (this.receiverReady !== true) {
      throw new Error('纹理接收端不可用（sharedTexture receiver 未就绪）')
    }
    this.stop()
    this.plan = plan
    this.generation = plan.generation
    this.candidateIndex = 0
    this.forwardedLoaded = false
    this.lastProps = {}
    // 切集诊断重置：速率采样/派生值/日志标记不带到下一集
    this._rateSample = null
    this._derivedSpeed = 0
    this._lastRate = null
    this._cacheIdle = false
    this._cacheEof = false
    this._fpsSample = null
    this._loggedAid = undefined
    this._loggedCodec = undefined
    this.diag = { frames: 0, sharedFrames: 0, softwareFrames: 0, skipped: 0, importErr: '', sendErr: '', init: null, backendInfo: null }
    const width = Math.max(320, Math.round(rect?.width || 1280))
    const height = Math.max(180, Math.round(rect?.height || 720))
    let hdr = !!plan.hdr_output
    let init = null
    let lastErr = null
    for (const tryHdr of hdr ? [true, false] : [false]) {
      try {
        this.player = this.makePlayer(width, height)
        init = this.player.initialize({ width, height, preferGpu: true, hdr: tryHdr })
        this.diag.init = init
        if (init && init.ok === false) throw new Error(init.error || init.gpuError || 'initialize 返回失败')
        if (tryHdr !== hdr) {
          this.log('[texture] HDR 初始化失败，已降级 SDR 纹理继续（非静默，界面提示）')
          this.sendEvent('texture-notice', { message: 'HDR 纹理初始化失败，已降级为 SDR 纹理播放' })
        }
        hdr = tryHdr
        break
      } catch (e) {
        lastErr = e
        this.log(`[texture] initialize hdr=${tryHdr} 失败: ${redact(e && e.message)}`)
        try { this.player && this.player.destroy() } catch {}
        this.player = null
      }
    }
    if (!this.player) {
      throw new Error(`纹理引擎初始化失败：${redact(lastErr && lastErr.message)}`)
    }
    try { this.diag.backendInfo = this.player.getBackendInfo() } catch {}
    this.stopped = false
    this.log(`[texture] init ok backend=${init?.backend} sharedTexture=${init?.sharedTexture} hdrSupported=${init?.hdrSupported} hdr=${hdr}`)
    try {
      this.player.observeProperty('pause', 'flag')
      this.player.observeProperty('time-pos', 'double')
      this.player.observeProperty('duration', 'double')
      this.player.observeProperty('paused-for-cache', 'flag')
    } catch {}
    this.applyPlanProps(plan)
    const cand = plan.candidates[0]
    this.pendingStartSec = plan.start_sec || 0
    this.log(`[texture] loadfile 形态=${cand.kind} (1/${plan.candidates.length}) start=${(plan.start_sec || 0).toFixed(1)}s`)
    this.command('loadfile', cand.url, 'replace')
    this.setProp('pause', 'no')
    this.startPolling()
    this.pushDiag()
  }

  // 执行 Rust 返回的动作队列：命令数组 / texture_loadfile 换链
  async executeActions(actions) {
    // 串行化：并发 player_cmd 的动作队列不交错（DS P1）
    const run = () => this.executeActionsNow(actions)
    const p = this.actionChain.then(run, run)
    this.actionChain = p.catch(() => {})
    return p
  }

  async executeActionsNow(actions) {
    for (const a of actions || []) {
      if (!a) continue
      if (a.texture_loadfile) {
        const lf = a.texture_loadfile
        this.candidateIndex = lf.index || this.candidateIndex + 1
        this.forwardedLoaded = false
        this._rateSample = null; this._derivedSpeed = 0; this._lastRate = null
        this.pendingStartSec = lf.start_sec || 0
        this.log(`[texture] 换候选形态=${lf.kind} start=${(lf.start_sec || 0).toFixed(1)}s`)
        this.command('loadfile', lf.url, 'replace')
        this.setProp('pause', 'no')
        continue
      }
      if (!Array.isArray(a) || !a.length) continue
      const [cmd, ...rest] = a
      if (cmd === 'set_property') {
        const [name, value] = rest
        this.setProp(name, typeof value === 'boolean' ? (value ? 'yes' : 'no') : value)
      } else if (cmd === 'seek') {
        this.command('seek', String(rest[0]), String(rest[1] || 'absolute'))
      } else if (cmd === 'sub-add') {
        this.command('sub-add', String(rest[0]), String(rest[1] || 'auto'), String(rest[2] || ''))
      } else if (cmd === 'sub-remove') {
        this.command('sub-remove', String(rest[0]))
      } else if (cmd === 'screenshot-to-file') {
        this.command('screenshot-to-file', String(rest[0]), String(rest[1] || 'subtitles'))
      } else if (cmd === 'quit') {
        this.stop()
      } else if (cmd === 'script-message-to') {
        // thumbfast 未在纹理模式加载，忽略（时轴预览走 Trickplay）
      } else {
        this.command(cmd, ...rest.map(String))
      }
    }
  }

  resize(width, height) {
    if (!this.active) return
    const w = Math.max(16, Math.round(width))
    const h = Math.max(16, Math.round(height))
    try { this.player.resize(w, h) } catch (e) {
      this.log(`[texture] resize ${w}x${h} 失败: ${redact(e && e.message)}`)
    }
  }

  stop() {
    this.stopPolling()
    this.stopped = true
    if (this.player) {
      try { this.player.destroy() } catch {}
      this.player = null
    }
    this.plan = null
    this.sending = false
  }
}

module.exports = { TexturePlayer, redact, parseMpvNumber }
