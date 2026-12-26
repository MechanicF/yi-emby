'use strict'

// 壹Emby Electron main process.
//
//   renderer (frontend/dist, Vue) -- window.yiemby (preload.js)
//     -> IPC 'yiemby:invoke' -> SidecarClient (sidecar.js)
//     -> Rust sidecar child process, JSON Lines on stdin/stdout
//
// Env knobs (development):
//   YIEMBY_DEV_SERVER_URL   e.g. http://127.0.0.1:5173  (Vite dev server;
//                           also honoured: VITE_DEV_SERVER_URL,
//                           ELECTRON_RENDERER_URL)
//   YIEMBY_FRONTEND_DIST    dir containing index.html (overrides lookup)
//   YIEMBY_SIDECAR_PATH     path to yiemby-sidecar.exe
//                           (default: <resources>/yiemby-sidecar.exe,
//                            dev: electron/resources/yiemby-sidecar.exe)
//   YIEMBY_SIDECAR_ARGS     JSON array of extra sidecar CLI args
//   YIEMBY_SIDECAR_TIMEOUT_MS  per-invoke timeout, 0/unset = none

const path = require('node:path')
const fs = require('node:fs')
const { app, BrowserWindow, ipcMain, screen, session, shell, globalShortcut, crashReporter, powerSaveBlocker, dialog, Notification, sharedTexture, protocol, net } = require('electron')
const log = require('electron-log/main')
// main.log 路径显式固定（0.7.1）：此前靠 electron-log 默认解析，
// app 名在 ready 后才设置，日志目录随包名漂移，用户找不到。
// 只固定日志文件路径，不动 app 名设置时机（DS P1：提前 setName
// 会改 userData 目录，旧窗口状态/更新暂存像凭空消失）。
// 固定为 %APPDATA%\壹Emby\logs\main.log，设置→关于同步明示。
log.initialize()
log.transports.file.level = 'info'
log.transports.file.maxSize = 5 * 1024 * 1024
try {
  const logDir = path.join(app.getPath('appData'), '壹Emby', 'logs')
  fs.mkdirSync(logDir, { recursive: true })
  log.transports.file.resolvePathFn = () => path.join(logDir, 'main.log')
  log.info(`[main] 日志文件 ${path.join(logDir, 'main.log')}`)
} catch (e) { try { log.error('[main] 固定日志路径失败:', e.message) } catch {} }
log.errorHandler.startCatching({ showDialog: false })
const { SidecarClient } = require('./sidecar')
const { loadWindowState, trackWindowState } = require('./window-state')
const { registerMenuOverlay, hideMenu } = require('./menu-overlay')
const { startPointerActivityPoller } = require('./pointer-activity')
const { TexturePlayer } = require('./texture-player')

const APP_NAME = '壹Emby'
const isDev = !app.isPackaged

// 0.6.20 最小化恢复白屏：Chromium 原生窗口遮挡检测在 Windows 上会把
// 最小化/被遮挡的窗口标记为 occluded 并停绘，恢复时偶发只剩底色
// （真机实锤：最小化期间弹更新提示，恢复后整屏底色+弹窗）。
// 关掉该检测（Electron 社区对白屏的通行修法），配合 restore/show
// 时 invalidate 强制重绘双保险。必须在 app ready 前设置。
try { app.commandLine.appendSwitch('disable-features', 'CalculateNativeWinOcclusion') } catch {}
try { app.commandLine.appendSwitch('ignore-gpu-blocklist') } catch {} // 纹理引擎 GPU 路径（原型同款）
// beta.8 封面链：图片改走 yiemby-img:// 自定义协议，主进程转发到
// sidecar 本地图片代理。渲染层直连 http://127.0.0.1:<随机端口> 在
// Electron45/Chromium156 下会被系统代理/LNA/混合内容任一环吞掉，
// 真机表现为代理日志几乎无请求、封面整排空白（beta.7 日志实证）。
try {
  protocol.registerSchemesAsPrivileged([
    { scheme: 'yiemby-img', privileges: { standard: true, secure: true, supportFetchAPI: true, corsEnabled: true, stream: true } },
  ])
} catch (e) { try { log.error('[imgproto] registerSchemesAsPrivileged failed:', e.message) } catch {} }
let imgProtoOk = 0
let imgProtoFail = 0
function registerImgProtocol() {
  try {
    protocol.handle('yiemby-img', async (request) => {
      try {
        const u = new URL(request.url)
        // beta.9：端口在路径里 yiemby-img://img/<port>/img?u=...
        // Chromium 规范化自定义协议 URL 时会丢掉端口（beta.8 封面
        // 零请求根因，NC Electron45 复现：handler 收到无端口 URL）。
        // 只允许转发到本机图片代理，防协议被当 SSRF 跳板。
        const m = u.pathname.match(/^\/(\d{2,5})\/img$/)
        if (!m) {
          if (imgProtoFail < 5) log.info(`[imgproto] 拒绝非法图片 URL host=${u.hostname} path=${u.pathname}`)
          return new Response(null, { status: 400 })
        }
        const target = `http://127.0.0.1:${m[1]}/img${u.search}`
        const resp = await net.fetch(target, { bypassCustomProtocolHandlers: true })
        if (resp.ok) {
          imgProtoOk++
          if (imgProtoOk % 50 === 0) log.info(`[imgproto] 转发成功累计 ${imgProtoOk} 张，失败 ${imgProtoFail}`)
        } else {
          imgProtoFail++
          if (imgProtoFail <= 5 || imgProtoFail % 50 === 0) log.info(`[imgproto] 上游 ${resp.status} 累计失败 ${imgProtoFail}`)
        }
        const headers = new Headers()
        const ct = resp.headers.get('content-type')
        if (ct) headers.set('content-type', ct)
        headers.set('cache-control', 'private, max-age=3600')
        return new Response(resp.body, { status: resp.status, headers })
      } catch (e) {
        imgProtoFail++
        if (imgProtoFail <= 5 || imgProtoFail % 50 === 0) log.error('[imgproto] 转发失败:', e && e.message)
        return new Response(null, { status: 502 })
      }
    })
    log.info('[imgproto] yiemby-img:// 已注册')
  } catch (e) { log.error('[imgproto] protocol.handle failed:', e && e.message) }
}

// ---------------------------------------------------------------- paths

/** Dir that holds sidecar/mpv/shaders/mpv-scripts at runtime. */
function resourcesDir() {
  // Packaged: electron-builder extraResources land in process.resourcesPath.
  // Dev: electron/resources/ (sidecar exe dropped there by hand / build).
  return app.isPackaged ? process.resourcesPath : path.join(__dirname, '..', 'resources')
}

function sidecarPath() {
  if (process.env.YIEMBY_SIDECAR_PATH) return path.resolve(process.env.YIEMBY_SIDECAR_PATH)
  const exe = process.platform === 'win32' ? 'yiemby-sidecar.exe' : 'yiemby-sidecar'
  return path.join(resourcesDir(), exe)
}

function devServerUrl() {
  return (
    process.env.YIEMBY_DEV_SERVER_URL ||
    process.env.VITE_DEV_SERVER_URL ||
    process.env.ELECTRON_RENDERER_URL ||
    null
  )
}

function frontendIndexHtml() {
  const candidates = []
  if (process.env.YIEMBY_FRONTEND_DIST) {
    candidates.push(path.join(path.resolve(process.env.YIEMBY_FRONTEND_DIST), 'index.html'))
  }
  // Packaged: package.json "files" maps ../frontend/dist -> frontend/dist
  // inside the asar, i.e. next to src/. Dev: ../../frontend/dist.
  candidates.push(path.join(__dirname, '..', 'frontend', 'dist', 'index.html'))
  candidates.push(path.join(__dirname, '..', '..', 'frontend', 'dist', 'index.html'))
  return candidates.find((p) => fs.existsSync(p)) || candidates[candidates.length - 1]
}

function windowIcon() {
  const candidates = [
    // 打包后 icon.ico 在 resources/（asar 外，nativeImage 可直读）
    ...(process.resourcesPath ? [path.join(process.resourcesPath, 'icon.ico')] : []),
    path.join(__dirname, '..', 'build', 'icon.ico'),
    path.join(__dirname, '..', '..', 'src-tauri', 'icons', 'icon.ico'),
  ]
  return candidates.find((p) => fs.existsSync(p))
}

// ---------------------------------------------------------------- state

let mainWindow = null
let sidecar = null
let quitting = false
let texturePlayer = null
let textureReceiverReady = null // preload 上报可能早于执行器创建，先存模块级
let lastVideoRect = null
const isTestBuild = app.getVersion().includes('-') || process.env.YIEMBY_DISABLE_UPDATE === '1'

// 控制直达（0.7.4-beta.1）：纹理模式 pause/seek/volume/speed 主进程
// 先执行 libmpv，再异步通知 sidecar 对账（状态机/上报仍以 sidecar
// 为事实源）。对账带单调 seq 可重放（sidecar 按 seq 去重）；seek
// 待对账只留最新；切集/停播过渡期 directSuspended 期间走原路径，
// 防旧代命令串到新集。直达失败回退原路径并中文提示，禁静默。
const DIRECT_CMDS = new Set(['pause', 'resume', 'seek_to', 'seek_by', 'volume', 'speed'])
let directSeq = 0
let directSuspendCount = 0 // 计数器防并发 play/stop 过早解除挂起（DS P1）
const directSuspended = () => directSuspendCount > 0
const reconcileQueue = []
let reconcileRunning = false
function queueDirectReconcile(item) {
  if (item.cmd === 'seek_to') {
    for (let i = reconcileQueue.length - 1; i >= 0; i--) {
      const q = reconcileQueue[i]
      if (q.cmd === 'seek_to' && q.generation === item.generation) {
        log.info(`[direct] seek 对账合并 seq=${q.seq} 被 seq=${item.seq} 取代（只留最新）`)
        reconcileQueue.splice(i, 1)
      }
    }
  }
  reconcileQueue.push(item)
  pumpDirectReconcile()
}
async function pumpDirectReconcile() {
  if (reconcileRunning) return
  reconcileRunning = true
  try {
    while (reconcileQueue.length) {
      const item = reconcileQueue.shift()
      let lastErr = null
      for (let attempt = 0; attempt < 3; attempt++) {
        try {
          const result = await sidecar.invoke('player_cmd', {
            cmd: item.cmd, value: item.value,
            direct: { seq: item.seq, generation: item.generation, applied: true },
          })
          if (result?.__texture_actions) await texturePlayer?.executeActions(result.__texture_actions)
          log.info(`[direct] 对账完成 seq=${item.seq} cmd=${item.cmd} gen=${item.generation}${attempt ? ` attempt=${attempt + 1}` : ''}`)
          lastErr = null
          break
        } catch (e) {
          lastErr = e
          if (attempt < 2) await new Promise((r) => setTimeout(r, 300 * (attempt + 1)))
        }
      }
      if (lastErr) {
        const msg = String((lastErr && lastErr.message) || lastErr)
        log.error(`[direct] 对账失败 seq=${item.seq} cmd=${item.cmd} gen=${item.generation}: ${msg}`)
        if (!item.requeued) {
          // 延迟同 seq 重放一次：若其实已对账成功只是响应丢失，
          // sidecar 按 seq 去重，不会双记意图（DS P2 自愈）
          item.requeued = true
          setTimeout(() => queueDirectReconcile(item), 2000).unref?.()
          log.info(`[direct] 对账将延迟重放 seq=${item.seq} cmd=${item.cmd}`)
        } else {
          sendEvent('texture-notice', { message: '控制已生效，但播放状态同步失败，进度上报可能延迟；仍异常请重新进入播放' })
        }
      }
    }
  } finally {
    reconcileRunning = false
  }
}

function sendEvent(event, payload) {
  if (mainWindow && !mainWindow.isDestroyed()) {
    mainWindow.webContents.send('yiemby:event', { event, payload })
  }
}

function nativeHandleString(win) {
  try {
    const buf = win.getNativeWindowHandle() // HWND on Windows
    // 64-bit handle on x64 Windows; return as decimal string (JSON-safe).
    return buf.length >= 8 ? buf.readBigUInt64LE(0).toString() : String(buf.readUInt32LE(0))
  } catch {
    return null
  }
}

function windowStatePayload(win) {
  return {
    maximized: win.isMaximized(),
    fullscreen: win.isFullScreen(),
    focused: win.isFocused(),
    minimized: win.isMinimized(),
    visible: win.isVisible(),
    bounds: win.getBounds(),
    scaleFactor: screen.getDisplayMatching(win.getBounds()).scaleFactor,
  }
}

// ---------------------------------------------------------------- sidecar

function createSidecar(win) {
  let extraArgs = []
  if (process.env.YIEMBY_SIDECAR_ARGS) {
    try {
      const parsed = JSON.parse(process.env.YIEMBY_SIDECAR_ARGS)
      if (Array.isArray(parsed)) extraArgs = parsed.map(String)
    } catch {
      log.error('[main] YIEMBY_SIDECAR_ARGS is not a JSON array, ignoring')
    }
  }
  const timeoutMs = Number(process.env.YIEMBY_SIDECAR_TIMEOUT_MS || 0) || 0

  const client = new SidecarClient({
    command: sidecarPath(),
    args: extraArgs,
    cwd: resourcesDir(),
    timeoutMs,
    env: {
      // The sidecar needs these to find mpv/shaders/thumbfast, persist
      // config next to the Electron profile, and embed mpv (--wid=HWND).
      YIEMBY_RESOURCES_DIR: resourcesDir(),
      YIEMBY_USER_DATA_DIR: app.getPath('userData'),
      YIEMBY_APP_VERSION: app.getVersion(),
      YIEMBY_RESOURCE_DIR: resourcesDir(),
      YIEMBY_CONFIG_DIR: path.join(app.getPath('appData'), 'lol.1e.nepemby'),
      YIEMBY_CACHE_DIR: path.join(process.env.LOCALAPPDATA || app.getPath('appData'), 'lol.1e.nepemby'),
      YIEMBY_WINDOW_HANDLE: nativeHandleString(win) || '',
      YIEMBY_HWND: nativeHandleString(win) || '',
    },
  })
  client.on('event', (event, payload) => {
    if (event === 'player-ended' || event === 'player-error') {
      try { texturePlayer?.stop() } catch {}
    }
    if (event === '__window_fullscreen') { if (mainWindow) mainWindow.setFullScreen(!!payload?.fullscreen); return }
    if (event === '__ready') {
      const st = windowStatePayload(win)
      client.invoke('__set_window', { hwnd: Number(nativeHandleString(win) || 0), scaleFactor: st.scaleFactor }).catch(() => {})
      return
    }
    sendEvent(event, payload)
  })
  client.on('started', (info) => sendEvent('sidecar-started', info))
  client.on('exit', (info) => {
    sendEvent('sidecar-exit', info)
    if (!info.expected && !quitting) {
      log.error(`[main] sidecar exited unexpectedly code=${info.code} signal=${info.signal}; will restart on next invoke`)
    }
  })
  return client
}

// ---------------------------------------------------------------- window

crashReporter.start({ uploadToServer: false, compress: true })
let powerBlockerId = null
let updateAbort = null
let updateCancelToken = null
let updateBusy = false // DS P2：check/install 全局互斥，防取消令牌被覆盖、updater 单例被并发重设
let updateOpId = '' // 当前更新操作 id，取消时广播「取消中」给前端即时反馈
let updateBackground = null // 取消竞速后仍在后台 settle 的全量操作，下次更新前必须等它停
function createWindow() {
  const state = loadWindowState(app.getPath('userData'), screen)
  const win = new BrowserWindow({
    x: state.x,
    y: state.y,
    width: state.width,
    height: state.height,
    minWidth: 960,
    minHeight: 600,
    title: `${APP_NAME} v${app.getVersion()}`,
    icon: windowIcon(),
    frame: false, // self-drawn titlebar/window controls in the frontend
    backgroundColor: '#eef1f5', // matches Tauri build, avoids white flash
    show: false,
    autoHideMenuBar: true,
    webPreferences: {
      preload: path.join(__dirname, 'preload.js'),
      contextIsolation: true,
      nodeIntegration: false,
      // 纹理支线：preload 需要 electron sharedTexture 接收端，
      // sandbox preload 拿不到该模块。contextIsolation 仍开、
      // renderer 仍无 Node，preload 是唯一桥（DS review 复核项）。
      sandbox: false,
      webSecurity: true,
      additionalArguments: [`--yiemby-version=${app.getVersion()}`],
    },
  })
  mainWindow = win
  trackWindowState(win, app.getPath('userData'))

  if (state.maximized) win.maximize()
  if (state.fullscreen) win.setFullScreen(true)
  win.once('ready-to-show', () => win.show())

  for (const evt of ['maximize', 'unmaximize', 'enter-full-screen', 'leave-full-screen', 'focus', 'blur', 'resize', 'minimize', 'restore', 'show', 'hide']) {
    // 带事件名：前端区分 blur（切走）与 restore/show（回来），
    // 两者 payload 都可能 visible=true focused=false。
    win.on(evt, () => sendEvent('window-state', { ...windowStatePayload(win), event: evt }))
  }
  // 恢复可见时强制重绘（0.6.20）：最小化/遮挡期间合成器停绘，
  // 恢复瞬间可能只剩 backgroundColor 底色。invalidate 让渲染进程
  // 整窗重绘；下一帧再补一次，覆盖恢复动画期间的尺寸变化。
  const repaint = () => {
    if (win.isDestroyed() || win.isMinimized()) return
    try { win.webContents.invalidate() } catch {}
    setTimeout(() => {
      if (!win.isDestroyed() && !win.isMinimized()) {
        try { win.webContents.invalidate() } catch {}
      }
    }, 120)
  }
  for (const evt of ['restore', 'show', 'focus', 'maximize', 'unmaximize', 'enter-full-screen', 'leave-full-screen']) {
    win.on(evt, repaint)
  }
  win.on('closed', () => {
    if (mainWindow === win) mainWindow = null
  })

  // External links open in the system browser, never in-app.
  for (const [key, action] of [['MediaPlayPause','toggle'],['MediaNextTrack','next'],['MediaPreviousTrack','prev']]) {
    try { globalShortcut.register(key, () => sendEvent('media-key', { action })) } catch {}
  }
  win.webContents.on('console-message', (_e, _l, message) => {
    if (typeof message === 'string' && message.startsWith('[imgdiag]')) log.info(message)
  })
  win.webContents.on('before-input-event', (event, input) => {
    // mpv 子窗口抢焦点时 DOM 收不到 Esc，主进程转发返回意图
    if (input.type === 'keyDown' && input.key === 'Escape') sendEvent('player-escape', {})
  })
  win.webContents.setWindowOpenHandler(({ url }) => {
    if (/^https?:\/\//i.test(url)) shell.openExternal(url)
    return { action: 'deny' }
  })
  win.webContents.on('will-navigate', (event, url) => {
    const dev = devServerUrl()
    const allowed =
      url.startsWith('file://') || (dev && url.startsWith(new URL(dev).origin))
    if (!allowed) {
      event.preventDefault()
      if (/^https?:\/\//i.test(url)) shell.openExternal(url)
    }
  })

  const dev = devServerUrl()
  if (dev) {
    log.info(`[main] loading dev server ${dev}`)
    win.loadURL(dev)
    if (isDev) win.webContents.openDevTools({ mode: 'detach' })
  } else {
    const indexHtml = frontendIndexHtml()
    log.info(`[main] loading ${indexHtml}`)
    win.loadFile(indexHtml)
  }
  return win
}

// ---------------------------------------------------------------- IPC

function registerIpc() {
  ipcMain.on('yiemby:texture-receiver', (_evt, ready) => {
    textureReceiverReady = !!ready
    if (texturePlayer) texturePlayer.receiverReady = !!ready
    log.info(`[texture] receiver ready=${!!ready}`)
  })
  ipcMain.handle('yiemby:invoke', async (_evt, cmd, args) => {
    if (typeof cmd !== 'string' || !cmd) throw new Error('invoke: cmd must be a non-empty string')
    if (args !== undefined && (args === null || typeof args !== 'object' || Array.isArray(args))) {
      throw new Error('invoke: args must be a plain object')
    }
    if (!sidecar) throw new Error('sidecar not initialised')
    // 测试版更新通道禁用（0.7.0-beta.1）：不污染生产更新，禁静默明示
    if (isTestBuild && (cmd === 'check_update' || cmd === 'install_update' || cmd === 'cancel_update')) {
      log.info(`[update] 测试版禁用更新通道 cmd=${cmd} version=${app.getVersion()}`)
      if (cmd === 'check_update') return { version: null, notice: '测试版已禁用自动更新（不影响正式版），新测试包请手动下载' }
      if (cmd === 'cancel_update') return null
      throw new Error('测试版已禁用自动更新，请手动下载新测试包安装')
    }
    // 热更新走 electron-updater（GitHub Releases），不进 sidecar
    if (cmd === 'cancel_update') {
      // 0.6.20 取消响应：先广播「取消中」让界面立即锁定反馈，
      // 再 abort 增量链 + cancel 全量令牌；各等待点均可被 abort
      // 打断（清单/下载/重试等待/全量检查与下载竞速），锁在
      // finally 释放回 idle，不等网络自然超时。
      log.info('[update] cancel requested by user')
      try {
        sendEvent('update-progress', { stage: '正在取消更新…', transferred: 0, total: 0, percent: 0, cancelling: true, op_id: updateOpId })
        updateAbort?.abort()
        try { updateCancelToken?.cancel() } catch {}
      } catch (e) {
        // DS P2：cancel 分支同样净化，原始错误只进日志
        const { friendlyUpdateError } = require('./update-error')
        log.error('[update] cancel_update failed:', e)
        throw new Error(friendlyUpdateError(e, 'check'))
      }
      return null
    }
    if (cmd === 'check_update' || cmd === 'install_update') {
      // 0.6.2 起先签名清单增量（文件替换），失败回退全量安装包。
      // 0.6.12：清单可达且无新版时直接返回，不再误走全量检查；
      // 全量通道显式 setFeedURL，不依赖 resources/app-update.yml 是否存在
      // （手动 NSIS 打包曾漏掉该文件，真机 ENOENT）；原始错误只进日志。
      if (updateBusy) throw new Error('更新正在进行中，请稍候')
      updateBusy = true
      updateAbort = new AbortController() // DS P1：取消覆盖检查/清单重试/增量下载全程
      const abortSignal = updateAbort.signal // 0.6.22：此前漏定义，0.6.20 起检查/安装更新必抛 ReferenceError
      const opId = typeof args?.op_id === 'string' ? args.op_id : ''
      updateOpId = opId
      // 0.6.18：更新每个环节都进日志（阶段变化/整数百分比），
      // 增量失败回退完整包时日志与界面同时写明原因，禁止静默回退。
      let lastLoggedStage = ''
      let lastLoggedPercent = -1
      let lastEmitAt = 0
      // 0.6.24 回退原因常驻：此前原因只写进 stage，随后被「正在检查/
      // 下载完整安装包」逐个覆盖，前端只留最新一条，下载全程看不到
      // 为什么走全量（真机截图实锤，违反禁静默定版）。现 notice 独立
      // 字段随后续每个 stage 事件全程带上，前端常驻区不被覆盖。
      let updateNotice = null
      const setUpdateNotice = (m) => {
        if (!m) return
        if (!updateNotice) updateNotice = m
        else if (!updateNotice.includes(m)) updateNotice = `${updateNotice}；${m}`
      }
      const emitUpdate = (payload) => {
        if (payload.notice) setUpdateNotice(payload.notice)
        const stage = payload.stage || ''
        const percent = Math.floor(payload.percent || 0)
        const stageChanged = stage !== lastLoggedStage
        if (stageChanged || (payload.total > 0 && percent !== lastLoggedPercent)) {
          log.info(`[update] stage=${stage} transferred=${payload.transferred || 0} total=${payload.total || 0} percent=${percent}${updateNotice ? ` notice=${updateNotice}` : ''}`)
          lastLoggedStage = stage
          lastLoggedPercent = percent
        }
        // 同阶段字节进度节流 120ms：逐 chunk 发 IPC 会淹没渲染进程，
        // 取消点击与反馈都被排队（取消慢的体感来源之一）。
        const now = Date.now()
        if (!stageChanged && !payload.cancelled && percent < 100 && now - lastEmitAt < 120) return
        lastEmitAt = now
        sendEvent('update-progress', { ...payload, notice: updateNotice || undefined, op_id: opId })
      }
      try { emitUpdate({ stage: cmd === 'install_update' ? '正在准备下载更新' : '正在检查更新', transferred: 0, total: 0, percent: 0 }) } catch {}
      try {
      if (updateBackground) {
        emitUpdate({ stage: '正在等待上次更新停止…', transferred: 0, total: 0, percent: 0 })
        const settled = await Promise.race([
          updateBackground.then(() => true),
          new Promise((r) => setTimeout(() => r(false), 15000)),
          // DS P2：等待期间取消立即收口，不等满 15 秒
          new Promise((_, rej) => abortSignal.addEventListener('abort', () => rej(new Error('已取消更新')), { once: true })),
        ])
        if (!settled) throw new Error('上次更新尚未完全停止，请稍候再重试')
        if (abortSignal.aborted) throw new Error('已取消更新')
      }
      const hot = require('./hot-update')
      const { friendlyUpdateError, isCancelled } = require('./update-error')
      const getAutoUpdater = () => {
        const { autoUpdater, CancellationToken } = require('electron-updater')
        autoUpdater.autoDownload = false
        // 0.6.16 自愈：全量下载时 updater 仍读 app-update.yml 取缓存目录名，
        // 旧包缺文件会 ENOENT。先生成 userData 副本并指向它，再写死源，
        // 安装目录缺文件/只读都不再影响更新（顺序不可换：updateConfigPath
        // setter 会重置 clientPromise，setFeedURL 必须在其后）。
        const { ensureUpdateConfig } = require('./update-config')
        const configPath = ensureUpdateConfig({
          resourcesPath: process.resourcesPath,
          userDataPath: app.getPath('userData'),
          tempPath: app.getPath('temp'),
          log: (m) => log.info(m),
        })
        if (configPath) autoUpdater.updateConfigPath = configPath
        else log.error('[update] update config unavailable everywhere, full download may fail')
        // 验收注入本地全量源（与 YIEMBY_MANIFEST_URL 同级，仅本机环境
        // 变量，正常运行不设）：Linux dev 未打包时 electron-updater
        // 默认禁用全量通道，不注入就验不了「回退全量下载阶段」。
        const feedUrlRaw = process.env.YIEMBY_UPDATE_FEED_URL
        let feedUrl = null
        if (feedUrlRaw && !app.isPackaged) {
          try {
            const u = new URL(feedUrlRaw)
            if (['127.0.0.1', 'localhost'].includes(u.hostname)) feedUrl = feedUrlRaw
            else log.error('[update] YIEMBY_UPDATE_FEED_URL non-local ignored')
          } catch { log.error('[update] YIEMBY_UPDATE_FEED_URL invalid ignored') }
        }
        if (feedUrl) {
          autoUpdater.forceDevUpdateConfig = true
          autoUpdater.disableDifferentialDownload = true
          autoUpdater.setFeedURL({ provider: 'generic', url: feedUrl })
        } else {
          autoUpdater.setFeedURL({ provider: 'github', owner: 'MechanicF', repo: 'yi-emby' })
        }
        return { autoUpdater, CancellationToken }
      }
      // 0.6.13：更新清单/下载按设置代理走（Electron net + session），
      // 代理失效回退直连一次并中文提示。设置经 sidecar 取（代理地址
      // 落盘已加密，主进程不读 config 明文）。
      const { proxyConfigFromSettings, createUpdateFetch, applyProxyToSession } = require('./update-net')
      let settings = null
      try {
        settings = await Promise.race([
          sidecar.invoke('get_settings', {}),
          new Promise((_, rej) => setTimeout(() => rej(new Error('get_settings timeout')), 5000)),
          new Promise((_, rej) => abortSignal.addEventListener('abort', () => rej(new Error('已取消更新')), { once: true })),
        ])
      } catch (e) {
        if (abortSignal.aborted) throw new Error('已取消更新')
        log.error('[update] get_settings failed, use system proxy:', e)
      }
      if (abortSignal.aborted) throw new Error('已取消更新')
      const proxyCfg = proxyConfigFromSettings(settings)
      let updateFetch = null
      try {
        await applyProxyToSession(session.defaultSession, proxyCfg, (m) => log.info(m))
        const directSession = session.fromPartition('yiemby-update-direct')
        await directSession.setProxy({ mode: 'direct' })
        const primaryFetch = createUpdateFetch({
          session: session.defaultSession, directSession, proxyCfg,
          log: (m) => log.error(m),
          onNotice: (m) => { setUpdateNotice(m); emitUpdate( { stage: m, transferred: 0, total: 0, percent: 0 }) },
        })
        const directFetch = createUpdateFetch({
          session: directSession, directSession: null, proxyCfg: { mode: 'direct' },
          log: (m) => log.error(m),
        })
        // 增量路由（0.6.24 修订 0.6.20 的「第 3 次强制直连」）：
        // 清单不再第 3 次强制直连——直连 GitHub 不通的环境里那等于
        // 白白浪费最后一次机会（代理慢+12s 超时时实际只有两次代理
        // 机会），且 primaryFetch 网络/HTTP 失败本就会自动回退直连
        // 一次。清单第 3 次仍走代理、超时递增到 30s；仅当前两次是
        // 验签失败（代理回假内容、直连才可能拿到真清单）时，调用方
        // 传 forceDirect 才直连。增量文件保留第 3 次直连：文件已在
        // 代理下坏两次（截断/校验失败），再走同一代理大概率同坏，
        // 直连是合理一搏，失败原因常驻提示。
        const urlRequests = new Map()
        updateFetch = async (url, opts = {}) => {
          const n = (urlRequests.get(url) || 0) + 1
          urlRequests.set(url, n)
          const route = opts.forceDirect ? 'direct(force)'
            : (!opts.isManifest && n >= 3 && proxyCfg.mode !== 'direct') ? 'direct(3rd-file)'
            : (proxyCfg.mode === 'direct' ? 'direct' : 'proxy')
          log.info(`[update] delta fetch #${n} route=${route} timeoutMs=${opts.timeoutMs || '-'} url=${url}`)
          if ((opts.forceDirect || (!opts.isManifest && n >= 3)) &&
              proxyCfg.mode !== 'direct' && !opts.signal?.aborted) {
            return directFetch(url, opts)
          }
          return primaryFetch(url, opts)
        }
      } catch (e) {
        log.error('[update] apply proxy failed, fallback to direct fetch:', e)
        updateFetch = null
      }
      // 全量通道同理：代理网络失败时切直连重试一次，事后恢复设置代理
      // 0.6.19：全量检查看门狗，electron-updater 无内置超时，
      // 代理挂住时 checkForUpdates 永不 settle 会锁死 updateBusy。
      // 取消竞速（0.6.20）：electron-updater 的 check/download 在
      // token cancel 后可能迟迟不 settle。abort 后给 5 秒宽限等它
      // 真停，仍不 settle 就按已取消收口释放互斥锁——下载令牌已
      // 取消，后台不会继续装；用户可立即重试，不再干等 30 秒。
      const raceCancel = (promise) => {
        if (abortSignal.aborted) return Promise.reject(new Error('已取消更新'))
        let graceTimer = null
        const cancelPromise = new Promise((_, rej) => {
          abortSignal.addEventListener('abort', () => {
            graceTimer = setTimeout(() => rej(new Error('已取消更新')), 5000)
          }, { once: true })
        })
        return Promise.race([promise, cancelPromise]).catch((e) => {
          if (e?.message === '已取消更新') {
            // 后台全量操作可能还在跑：登记之，下次更新前等待其 settle，
            // 防 electron-updater 单例被新旧操作同时驱动。
            updateBackground = Promise.resolve(promise).catch(() => {})
            updateBackground.finally(() => { updateBackground = null })
          }
          throw e
        }).finally(() => clearTimeout(graceTimer))
      }
      // DS P2：每次全量尝试独立 token+独立 30s 计时。旧实现超时
      // 定时器先 cancel 共用 token，withDirectFallback 把它误判用户
      // 取消、直连回退永远进不去；且超时后底层 check 未 settle 时
      // updateBusy 已释放，新旧操作并发驱动 updater 单例。
      let fullUnderlying = null
      const withDirectFallback = async (fn, makeToken) => {
        const attempt = async () => {
          const token = makeToken ? makeToken() : updateCancelToken
          if (makeToken) updateCancelToken = token
          return fn(token)
        }
        try { return await attempt() } catch (e) {
          const userCancelled = abortSignal.aborted ||
            (!!updateCancelToken?.cancelled && e?.code !== 'UPDATE_TIMEOUT')
          if (userCancelled || !proxyCfg || proxyCfg.mode === 'direct') throw e
          log.error('[update] full channel via proxy failed, retry direct once:', e)
          // 代理原因与已有回退原因累积常驻，不互相抑制（DS P2）
          setUpdateNotice('代理连接更新服务器失败，已改用直连重试')
          emitUpdate({ stage: lastLoggedStage || '正在处理更新', transferred: 0, total: 0, percent: 0 })
          await session.defaultSession.setProxy({ mode: 'direct' })
          try { return await attempt() } finally {
            try { await applyProxyToSession(session.defaultSession, proxyCfg, null) } catch {}
          }
        }
      }
      const checkFullWithTimeout = async (autoUpdater, CancellationToken) => {
        const attemptCheck = (token) => {
          let timer
          const underlying = autoUpdater.checkForUpdates(token)
          fullUnderlying = underlying
          return Promise.race([
            underlying,
            new Promise((_, rej) => { timer = setTimeout(() => {
              try { token?.cancel() } catch {}
              const e = new Error('连接更新服务器超时（30 秒无响应），请检查代理后重试'); e.code = 'UPDATE_TIMEOUT'; rej(e)
            }, 30000) }),
          ]).finally(() => clearTimeout(timer))
        }
        try {
          return await raceCancel(withDirectFallback(attemptCheck,
            CancellationToken ? () => new CancellationToken() : null))
        } catch (e) {
          if (e?.code === 'UPDATE_TIMEOUT' && fullUnderlying) {
            // 底层 check 可能未 settle：登记后台，下次更新前等待
            const bg = Promise.resolve(fullUnderlying).catch(() => {})
            updateBackground = bg
            bg.finally(() => { if (updateBackground === bg) updateBackground = null })
          }
          throw e
        }
      }
      let delta = null
      let deltaCheckError = null
      const manifestTimeouts = [20000, 25000, 30000] // 递增，与全量 30s 同量级
      for (let attempt = 1; attempt <= 3 && !delta; attempt++) {
        if (abortSignal.aborted) throw new Error('已取消更新')
        // 仅验签失败（代理假内容）才第 3 次直连；超时/网络失败直连
        // 大概率同样不通，留在代理给更长超时（见上方路由注释）。
        const forceDirect = attempt === 3 && /验签/.test(deltaCheckError?.message || '')
        const timeoutMs = manifestTimeouts[attempt - 1]
        const routeDesc = forceDirect ? '直连(验签失败后)' : (proxyCfg.mode === 'direct' ? '直连' : '代理')
        const attemptStartedAt = Date.now()
        try {
          emitUpdate( { stage: attempt === 1 ? '正在检查增量更新' : `增量清单拉取失败，正在重试（${attempt}/3）`, transferred: 0, total: 0, percent: 0 })
          log.info(`[update] manifest attempt ${attempt}/3 route=${routeDesc} timeoutMs=${timeoutMs}`)
          delta = await hot.checkDeltaUpdateDetailed(app, updateFetch || undefined, abortSignal, { timeoutMs, forceDirect })
          log.info(`[update] manifest attempt ${attempt}/3 ok elapsedMs=${Date.now() - attemptStartedAt} route=${routeDesc}`)
        } catch (e) {
          deltaCheckError = e
          log.error(`[update] manifest check attempt ${attempt}/3 failed elapsedMs=${Date.now() - attemptStartedAt} route=${routeDesc} timeoutMs=${timeoutMs}:`, e)
          if (abortSignal.aborted) throw new Error('已取消更新')
          if (attempt < 3) await new Promise((r) => {
            const timer = setTimeout(r, 700 * attempt)
            abortSignal.addEventListener('abort', () => { clearTimeout(timer); r() }, { once: true })
          })
        }
      }
      if (delta) log.info(`[update] delta manifest ok version=${delta.manifest.version} current=${app.getVersion()} hasUpdate=${delta.hasUpdate}${delta.blockedReason ? ` blocked=${delta.blockedReason}` : ''}`)
      if (delta?.blockedReason) {
        // 0.7.0 防假增量：原因常驻 notice，跳过增量直接完整包，禁静默
        setUpdateNotice(delta.blockedReason)
        emitUpdate({ stage: delta.blockedReason, transferred: 0, total: 0, percent: 0 })
      }
      if (!delta) {
        // DS P2：check_update 同样禁止静默回退，检查阶段就写明原因。
        setUpdateNotice(`增量清单拉取失败（${friendlyUpdateError(deltaCheckError, 'check')}），改用完整安装包`)
        log.error('[update] delta manifest unavailable after retries, fallback to full:', deltaCheckError)
        emitUpdate( { stage: updateNotice, transferred: 0, total: 0, percent: 0 })
      }
      if (cmd === 'check_update') {
        if (delta?.hasUpdate) return { version: delta.manifest.version, notes: delta.blockedReason ? '完整安装包' : '增量更新', notice: updateNotice }
        if (delta) return updateNotice ? { version: null, notice: updateNotice } : null // 清单可达且已是最新，不碰全量通道
        try {
          emitUpdate( { stage: '正在检查完整更新包', transferred: 0, total: 0, percent: 0 })
          const { autoUpdater, CancellationToken } = getAutoUpdater()
          updateCancelToken = new CancellationToken()
          let r
          try { r = await checkFullWithTimeout(autoUpdater, CancellationToken) }
          finally { updateCancelToken = null }
          const v = r?.updateInfo?.version
          return v && v !== app.getVersion() ? { version: v, notes: null, notice: updateNotice } : (updateNotice ? { version: null, notice: updateNotice } : null)
        } catch (e) {
          log.error('[update] full check failed:', e)
          throw new Error(friendlyUpdateError(e, 'check'))
        }
      }
      if (delta && !delta.hasUpdate) throw new Error('已是最新版本')
      let deltaFailed = false
      if (delta?.hasUpdate && !delta.blockedReason) {
        try {
          emitUpdate( { stage: '正在下载增量更新', transferred: 0, total: 0, percent: 0 })
          log.info(`[update] delta install start version=${delta.manifest.version} files=${delta.manifest.files.length}`)
          const deltaDone = await hot.installDeltaUpdate(app, delta.manifest,
            (pr) => emitUpdate( pr), abortSignal,
            { fetchFn: updateFetch || undefined, log: (m) => log.error(m), info: (m) => log.info(m) })
          if (!deltaDone) {
            // 清单版本更新但文件已全部一致：无需再弹完整安装包。
            log.info('[update] delta files already current, skip full installer')
            emitUpdate( { stage: '更新文件已是最新，无需安装', transferred: 0, total: 0, percent: 100 })
            return null
          }
          emitUpdate( { stage: '下载完成，正在重启', transferred: 0, total: 0, percent: 100 })
          setTimeout(() => app.quit(), 300)
          return null
        } catch (e) {
          if (abortSignal.aborted || isCancelled(e)) {
            emitUpdate( { stage: '已取消更新', transferred: 0, total: 0, percent: 0, cancelled: true })
            throw new Error('已取消更新')
          }
          deltaFailed = true
          log.error('[update] delta install failed after retries, fallback to full:', e)
          // 0.6.24：原因进常驻 notice，不再只写 stage 被后续覆盖
          setUpdateNotice(`增量更新未完成（${friendlyUpdateError(e, 'install')}），改用完整安装包`)
          emitUpdate( { stage: updateNotice, transferred: 0, total: 0, percent: 0 })
        }
      }
      let autoUpdater
      try {
        // DS P2：getAutoUpdater 也进 try，配置自愈等异常走 friendly 净化
        const got = getAutoUpdater()
        autoUpdater = got.autoUpdater
        // 关 autoDownload，token 先建再下载，取消全程有效
        updateCancelToken = new got.CancellationToken()
        emitUpdate( { stage: '正在检查完整更新包', transferred: 0, total: 0, percent: 0 })
        const r = await checkFullWithTimeout(autoUpdater, got.CancellationToken)
        const v = r?.updateInfo?.version
        // DS P2：增量已失败时不能误报已最新，掩盖真实失败
        if (!v || v === app.getVersion()) throw new Error(deltaFailed ? '更新失败，请重试；仍失败请手动下载最新版安装' : '已是最新版本')
        emitUpdate( { stage: '正在下载完整安装包', transferred: 0, total: 0, percent: 0 })
        const onProgress = (pr) => emitUpdate( {
          stage: '正在下载完整安装包',
          transferred: pr.transferred || 0, total: pr.total || 0,
          percent: pr.percent || 0, bytesPerSecond: pr.bytesPerSecond || 0,
        })
        autoUpdater.on('download-progress', onProgress)
        try {
          await raceCancel(withDirectFallback((token) => autoUpdater.downloadUpdate(token), () => new got.CancellationToken()))
        } finally {
          autoUpdater.removeListener('download-progress', onProgress)
        }
      } catch (e) {
        if (updateCancelToken?.cancelled || abortSignal.aborted || isCancelled(e)) {
          emitUpdate( { stage: '已取消更新', transferred: 0, total: 0, percent: 0, cancelled: true })
          throw new Error('已取消更新')
        }
        if (e?.message === '已是最新版本') throw e
        log.error('[update] full install failed:', e)
        throw new Error(friendlyUpdateError(e, 'install'))
      } finally {
        updateCancelToken = null
      }
      emitUpdate( { stage: '下载完成，正在重启安装', transferred: 0, total: 0, percent: 100 })
      autoUpdater.quitAndInstall()
      return null
      } catch (e) {
        // 0.6.22 外层兜底：更新 handler 内任何意外错误（ReferenceError 等
        // 内部错误）原始信息只进日志（含当前 stage），前端只收中文人话；
        // 已取消/已是最新等既有中文文案由 friendlyUpdateError 原样保留。
        const { friendlyUpdateError } = require('./update-error')
        log.error(`[update] ${cmd} failed stage=${lastLoggedStage || '(start)'}:`, e)
        throw new Error(friendlyUpdateError(e, cmd === 'install_update' ? 'install' : 'check'))
      } finally {
        updateBusy = false
        updateAbort = null
        updateOpId = ''
      }
    }
    // powerSaveBlocker：播放中防息屏，暂停/停播释放
    if (cmd === 'play' || (cmd === 'player_cmd' && args?.cmd === 'resume')) {
      if (powerBlockerId == null || !powerSaveBlocker.isStarted(powerBlockerId)) {
        powerBlockerId = powerSaveBlocker.start('prevent-display-sleep')
      }
    } else if (cmd === 'stop_player' || (cmd === 'player_cmd' && args?.cmd === 'pause')) {
      if (powerBlockerId != null && powerSaveBlocker.isStarted(powerBlockerId)) {
        powerSaveBlocker.stop(powerBlockerId)
      }
      powerBlockerId = null
    }
    // ---- 纹理引擎拦截层（0.7.0-beta.1）----
    if (cmd === 'set_video_rect' && args) {
      lastVideoRect = { x: args.x, y: args.y, width: args.width, height: args.height }
      if (texturePlayer?.active && mainWindow && !mainWindow.isDestroyed()) {
        const scale = windowStatePayload(mainWindow).scaleFactor || 1
        texturePlayer.resize(args.width * scale, args.height * scale)
      }
      return sidecar.invoke(cmd, args)
    }
    if (cmd === 'play') {
      // 切集过渡期挂起直达：sidecar 已建新代会话而纹理执行器还是
      // 旧代时，直达命令会串集；过渡期命令走原 sidecar 路径排队。
      directSuspendCount++
      try {
      const result = await sidecar.invoke(cmd, args ?? {})
      const plan = result?.__texture_plan
      if (plan) {
        delete result.__texture_plan // 候选 URL/代理绝不下发渲染层
        try {
          if (!texturePlayer) throw new Error('纹理执行器未初始化')
          const scale = mainWindow && !mainWindow.isDestroyed()
            ? (windowStatePayload(mainWindow).scaleFactor || 1) : 1
          const rect = lastVideoRect
            ? { width: lastVideoRect.width * scale, height: lastVideoRect.height * scale }
            : null
          await texturePlayer.start(plan, rect)
          result.engine = 'texture'
          log.info(`[texture] 纹理播放已启动 gen=${plan.generation}`)
        } catch (e) {
          const reason = String((e && e.message) || e)
          log.error(`[texture] 纹理启动失败，回退 wid: ${reason}`)
          try { texturePlayer?.stop() } catch {}
          try {
            const fb = await sidecar.invoke('texture_fallback', { generation: plan.generation, reason })
            result.engine = 'wid'
            const msg = `纹理引擎启动失败（${reason}），已自动回退到兼容播放引擎`
            result.notice = result.notice ? `${msg}；${result.notice}` : msg
            if (fb?.notice) result.notice += `；${fb.notice}`
            sendEvent('texture-fallback', { message: msg, engine: 'wid' })
          } catch (fbErr) {
            const fbMsg = String((fbErr && fbErr.message) || fbErr)
            log.error(`[texture] 回退 wid 也失败: ${fbMsg}`)
            await sidecar.invoke('stop_player', {}).catch(() => {})
            throw new Error(`纹理引擎启动失败（${reason}），回退兼容引擎也失败：${fbMsg}`)
          }
        }
      } else if (texturePlayer?.active) {
        texturePlayer.stop() // wid 播放前停掉旧纹理会话
      }
      return result
      } finally { directSuspendCount = Math.max(0, directSuspendCount - 1) }
    }
    if (cmd === 'player_cmd') {
      // 控制直达：纹理模式先执行、异步对账；失败回退原路径+中文提示
      if (texturePlayer?.active && !directSuspended() && DIRECT_CMDS.has(args?.cmd)) {
        const generation = texturePlayer.generation
        const seq = ++directSeq
        try {
          const effective = texturePlayer.directControl(args.cmd, args.value, generation)
          log.info(`[direct] 已执行 seq=${seq} cmd=${args.cmd} gen=${generation}`)
          queueDirectReconcile({ seq, generation, cmd: effective.cmd, value: effective.value })
          return null
        } catch (e) {
          const reason = String((e && e.message) || e)
          log.error(`[direct] 直达失败 seq=${seq} cmd=${args.cmd} gen=${generation}，回退原控制路径: ${reason}`)
          sendEvent('texture-notice', { message: `控制直达失败（${reason}），已改走原控制路径` })
        }
      }
      const result = await sidecar.invoke(cmd, args ?? {})
      if (result?.__texture_actions) {
        await texturePlayer?.executeActions(result.__texture_actions)
        return null
      }
      return result
    }
    if (cmd === 'player_screenshot') {
      const result = await sidecar.invoke(cmd, args ?? {})
      if (result?.__texture_actions) {
        await texturePlayer?.executeActions(result.__texture_actions)
        const filePath = result.path
        let lastLen = 0
        for (let i = 0; i < 100; i++) {
          try {
            const st = fs.statSync(filePath)
            if (st.isFile() && st.size > 0) {
              if (st.size === lastLen) return filePath
              lastLen = st.size
            }
          } catch {}
          await new Promise((r) => setTimeout(r, 100))
        }
        throw new Error('截图失败：播放器未生成图片文件，请重试')
      }
      return result
    }
    if (cmd === 'stop_player') {
      directSuspendCount++
      try { return await sidecar.invoke(cmd, args ?? {}) }
      finally { directSuspendCount = Math.max(0, directSuspendCount - 1); try { texturePlayer?.stop() } catch {} }
    }
    return sidecar.invoke(cmd, args ?? {})
  })

  const win = () => (mainWindow && !mainWindow.isDestroyed() ? mainWindow : null)
  ipcMain.handle('yiemby:window:minimize', () => win()?.minimize())
  ipcMain.handle('yiemby:window:toggle-maximize', () => {
    const w = win()
    if (!w) return false
    if (w.isMaximized()) w.unmaximize()
    else w.maximize()
    return w.isMaximized()
  })
  ipcMain.handle('yiemby:window:toggle-fullscreen', () => {
    const w = win(); if (!w) return false
    hideMenu()
    w.setFullScreen(!w.isFullScreen())
    return w.isFullScreen()
  })
  ipcMain.handle('yiemby:window:close', () => win()?.close())
  ipcMain.handle('yiemby:window:is-maximized', () => !!win()?.isMaximized())
  ipcMain.handle('yiemby:window:get-state', () => (win() ? windowStatePayload(win()) : null))
  ipcMain.handle('yiemby:window:get-native-handle', () => (win() ? nativeHandleString(win()) : null))
  // 设置页截图目录选择（0.6.10 前走 Tauri dialog 插件，Electron 下是摆设）
  ipcMain.handle('yiemby:pick-directory', async () => {
    const opts = { properties: ['openDirectory'], title: '选择截图保存目录' }
    const r = win() ? await dialog.showOpenDialog(win(), opts) : await dialog.showOpenDialog(opts)
    return r.canceled || !r.filePaths.length ? null : r.filePaths[0]
  })
  // 系统通知（更新提醒；0.6.10 前走 Tauri notification 插件，Electron 下静默失效）
  ipcMain.handle('yiemby:notify', (_evt, title, body) => {
    if (!Notification.isSupported()) return false
    const n = new Notification({ title: String(title || '壹Emby'), body: String(body || '') })
    // 点通知恢复主窗口并重绘（0.6.20）：最小化时收到更新通知，
    // 点击应回到完整界面，而不是白屏+弹窗。
    n.on('click', () => {
      const w = win()
      if (!w) return
      if (w.isMinimized()) w.restore()
      w.show()
      w.focus()
      try { w.webContents.invalidate() } catch {}
    })
    n.show()
    return true
  })
}

// ---------------------------------------------------------------- app

// Single instance: a second launch focuses the existing window.
if (!app.requestSingleInstanceLock()) {
  app.quit()
} else {
  app.on('second-instance', () => {
    if (mainWindow && !mainWindow.isDestroyed()) {
      if (mainWindow.isMinimized()) mainWindow.restore()
      mainWindow.show()
      mainWindow.focus()
      try { mainWindow.webContents.invalidate() } catch {}
    }
  })

  app.whenReady().then(async () => {
    app.setName(APP_NAME)

    // Follow the OS proxy settings for all renderer traffic (posters,
    // danmu API, update checks). Explicit even though it is Chromium's
    // default, so a future partition/session change can't silently lose it.
    try {
      await session.defaultSession.setProxy({ mode: 'system', proxyBypassRules: '<local>;127.0.0.1;localhost' }) // 本地图片代理/回环绝不走系统代理（beta.8 封面空白根因之一）
    } catch (err) {
      log.error('[main] setProxy(system) failed:', err.message)
    }
    // Deny device permissions by default; notifications are the only one
    // the frontend has any use for.
    session.defaultSession.setPermissionRequestHandler((_wc, permission, callback) => {
      callback(permission === 'notifications')
    })

    registerImgProtocol()
    registerIpc()
    const win = createWindow()
    // 增量 helper 结果标记（0.6.20）：替换失败回滚不再静默，
    // 下次启动读标记提示用户（成功静默，版本号已可见）。
    try {
      const resultPath = path.join(app.getPath('userData'), 'update-stage', 'update-result.json')
      if (fs.existsSync(resultPath)) {
        const r = JSON.parse(fs.readFileSync(resultPath, 'utf8'))
        log.info(`[update] helper result ok=${r.ok} version=${r.version} error=${r.error || ''}`)
        fs.rmSync(resultPath, { force: true })
        if (!r.ok) {
          win.webContents.once('did-finish-load', () => {
            setTimeout(() => sendEvent('update-helper-failed', { version: r.version || '' }), 1500)
          })
        }
      }
    } catch (e) { log.error('[update] read helper result failed:', e) }
    registerMenuOverlay(() => (mainWindow && !mainWindow.isDestroyed() ? mainWindow : null), sendEvent)
    // 0.6.23 视频区鼠标唤出兜底：光标在窗口内移动即发
    // player-pointer-activity（mpv 子窗吞 DOM mousemove 时靠它；
    // sidecar mouse-pos 为主路，两路节流、前端去重无副作用）
    startPointerActivityPoller({
      getWindow: () => (mainWindow && !mainWindow.isDestroyed() ? mainWindow : null),
      screen,
      send: sendEvent,
    })
    sidecar = createSidecar(win)
    texturePlayer = new TexturePlayer({
      getWindow: () => (mainWindow && !mainWindow.isDestroyed() ? mainWindow : null),
      resourcesDir: resourcesDir(),
      log: (m) => log.info(m),
      sendEvent,
      invokeSidecar: (c, a) => sidecar.invoke(c, a),
      sharedTexture,
    })
    texturePlayer.receiverReady = textureReceiverReady
    try {
      sidecar.start() // eager: surface a missing binary immediately in logs
    } catch (err) {
      // Keep the UI up so the failure is visible instead of a dead app;
      // invoke() will retry (and re-report) on each call.
      console.error('[main]', err.message)
      win.webContents.once('did-finish-load', () =>
        sendEvent('sidecar-exit', { code: null, signal: null, expected: false, error: err.message })
      )
    }

    app.on('activate', () => {
      if (BrowserWindow.getAllWindows().length === 0) {
        const w = createWindow()
        // New window = new HWND; restart sidecar so YIEMBY_WINDOW_HANDLE
        // (mpv --wid) points at the live window.
        sidecar?.stop().finally(() => {
          sidecar = createSidecar(w)
          try { sidecar.start() } catch (err) { console.error('[main]', err.message) }
        })
      }
    })
  })

  app.on('window-all-closed', () => {
    hideMenu()
    if (process.platform !== 'darwin') app.quit()
  })

  app.on('before-quit', (event) => {
    try { texturePlayer?.stop() } catch {}
    if (quitting || !sidecar?.running) return
    quitting = true
    event.preventDefault()
    sidecar.stop().finally(() => app.quit())
  })
}
