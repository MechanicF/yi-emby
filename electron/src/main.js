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
const { app, BrowserWindow, ipcMain, screen, session, shell, globalShortcut, crashReporter, powerSaveBlocker, dialog, Notification } = require('electron')
const log = require('electron-log/main')
log.initialize()
log.transports.file.level = 'info'
log.transports.file.maxSize = 5 * 1024 * 1024
log.errorHandler.startCatching({ showDialog: false })
const { SidecarClient } = require('./sidecar')
const { loadWindowState, trackWindowState } = require('./window-state')
const { registerMenuOverlay, hideMenu } = require('./menu-overlay')

const APP_NAME = '壹Emby'
const isDev = !app.isPackaged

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
      sandbox: true,
      webSecurity: true,
      additionalArguments: [`--yiemby-version=${app.getVersion()}`],
    },
  })
  mainWindow = win
  trackWindowState(win, app.getPath('userData'))

  if (state.maximized) win.maximize()
  if (state.fullscreen) win.setFullScreen(true)
  win.once('ready-to-show', () => win.show())

  const pushState = () => sendEvent('window-state', windowStatePayload(win))
  for (const evt of ['maximize', 'unmaximize', 'enter-full-screen', 'leave-full-screen', 'focus', 'blur', 'resize', 'minimize', 'restore', 'show', 'hide']) {
    win.on(evt, pushState)
  }
  win.on('closed', () => {
    if (mainWindow === win) mainWindow = null
  })

  // External links open in the system browser, never in-app.
  for (const [key, action] of [['MediaPlayPause','toggle'],['MediaNextTrack','next'],['MediaPreviousTrack','prev']]) {
    try { globalShortcut.register(key, () => sendEvent('media-key', { action })) } catch {}
  }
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
  ipcMain.handle('yiemby:invoke', async (_evt, cmd, args) => {
    if (typeof cmd !== 'string' || !cmd) throw new Error('invoke: cmd must be a non-empty string')
    if (args !== undefined && (args === null || typeof args !== 'object' || Array.isArray(args))) {
      throw new Error('invoke: args must be a plain object')
    }
    if (!sidecar) throw new Error('sidecar not initialised')
    // 热更新走 electron-updater（GitHub Releases），不进 sidecar
    if (cmd === 'cancel_update') {
      updateAbort?.abort()
      updateCancelToken?.cancel()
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
      const opId = typeof args?.op_id === 'string' ? args.op_id : ''
      // 0.6.18：更新每个环节都进日志（阶段变化/整数百分比），
      // 增量失败回退完整包时日志与界面同时写明原因，禁止静默回退。
      let lastLoggedStage = ''
      let lastLoggedPercent = -1
      const emitUpdate = (payload) => {
        const stage = payload.stage || ''
        const percent = Math.floor(payload.percent || 0)
        if (stage !== lastLoggedStage || (payload.total > 0 && percent !== lastLoggedPercent)) {
          log.info(`[update] stage=${stage} transferred=${payload.transferred || 0} total=${payload.total || 0} percent=${percent}`)
          lastLoggedStage = stage
          lastLoggedPercent = percent
        }
        sendEvent('update-progress', { ...payload, op_id: opId })
      }
      try { emitUpdate({ stage: cmd === 'install_update' ? '正在准备下载更新' : '正在检查更新', transferred: 0, total: 0, percent: 0 }) } catch {}
      try {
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
        autoUpdater.setFeedURL({ provider: 'github', owner: 'MechanicF', repo: 'yi-emby' })
        return { autoUpdater, CancellationToken }
      }
      // 0.6.13：更新清单/下载按设置代理走（Electron net + session），
      // 代理失效回退直连一次并中文提示。设置经 sidecar 取（代理地址
      // 落盘已加密，主进程不读 config 明文）。
      const { proxyConfigFromSettings, createUpdateFetch, applyProxyToSession } = require('./update-net')
      let settings = null
      try { settings = await Promise.race([sidecar.invoke('get_settings', {}), new Promise((_, rej) => setTimeout(() => rej(new Error('get_settings timeout')), 5000))]) } catch (e) { log.error('[update] get_settings failed, use system proxy:', e) }
      const proxyCfg = proxyConfigFromSettings(settings)
      let updateNotice = null
      let updateFetch = null
      try {
        await applyProxyToSession(session.defaultSession, proxyCfg, (m) => log.info(m))
        const directSession = session.fromPartition('yiemby-update-direct')
        await directSession.setProxy({ mode: 'direct' })
        updateFetch = createUpdateFetch({
          session: session.defaultSession, directSession, proxyCfg,
          log: (m) => log.error(m),
          onNotice: (m) => { updateNotice = m; emitUpdate( { stage: m, transferred: 0, total: 0, percent: 0 }) },
        })
      } catch (e) {
        log.error('[update] apply proxy failed, fallback to direct fetch:', e)
        updateFetch = null
      }
      // 全量通道同理：代理网络失败时切直连重试一次，事后恢复设置代理
      // 0.6.19：全量检查看门狗，electron-updater 无内置超时，
      // 代理挂住时 checkForUpdates 永不 settle 会锁死 updateBusy。
      const checkFullWithTimeout = async (autoUpdater) => {
        let timer
        try {
          return await Promise.race([
            withDirectFallback(() => autoUpdater.checkForUpdates(updateCancelToken)),
            new Promise((_, rej) => { timer = setTimeout(() => {
              try { updateCancelToken?.cancel() } catch {}
              const e = new Error('连接更新服务器超时（30 秒无响应），请检查代理后重试'); e.code = 'UPDATE_TIMEOUT'; rej(e)
            }, 30000) }),
          ])
        } finally { clearTimeout(timer) }
      }
      const withDirectFallback = async (fn) => {
        try { return await fn() } catch (e) {
          const cancelled = !!updateCancelToken?.cancelled
          if (cancelled || !proxyCfg || proxyCfg.mode === 'direct') throw e
          log.error('[update] full channel via proxy failed, retry direct once:', e)
          if (!updateNotice) {
            updateNotice = '代理连接更新服务器失败，已改用直连重试'
            emitUpdate( { stage: updateNotice, transferred: 0, total: 0, percent: 0 })
          }
          await session.defaultSession.setProxy({ mode: 'direct' })
          try { return await fn() } finally {
            try { await applyProxyToSession(session.defaultSession, proxyCfg, null) } catch {}
          }
        }
      }
      let delta = null
      let deltaCheckError = null
      for (let attempt = 1; attempt <= 3 && !delta; attempt++) {
        if (updateAbort.signal.aborted) throw new Error('已取消更新')
        try {
          emitUpdate( { stage: attempt === 1 ? '正在检查增量更新' : `增量清单拉取失败，正在重试（${attempt}/3）`, transferred: 0, total: 0, percent: 0 })
          delta = await hot.checkDeltaUpdateDetailed(app, updateFetch || undefined, updateAbort.signal)
        } catch (e) {
          deltaCheckError = e
          log.error(`[update] manifest check attempt ${attempt}/3 failed:`, e)
          if (updateAbort.signal.aborted) throw new Error('已取消更新')
          if (attempt < 3) await new Promise((r) => {
            const timer = setTimeout(r, 700 * attempt)
            updateAbort.signal.addEventListener('abort', () => { clearTimeout(timer); r() }, { once: true })
          })
        }
      }
      if (!delta) {
        // DS P2：check_update 同样禁止静默回退，检查阶段就写明原因。
        updateNotice = `增量清单拉取失败（${friendlyUpdateError(deltaCheckError, 'check')}），改用完整安装包`
        log.error('[update] delta manifest unavailable after retries, fallback to full:', deltaCheckError)
        emitUpdate( { stage: updateNotice, transferred: 0, total: 0, percent: 0 })
      }
      if (cmd === 'check_update') {
        if (delta?.hasUpdate) return { version: delta.manifest.version, notes: '增量更新', notice: updateNotice }
        if (delta) return updateNotice ? { version: null, notice: updateNotice } : null // 清单可达且已是最新，不碰全量通道
        try {
          emitUpdate( { stage: '正在检查完整更新包', transferred: 0, total: 0, percent: 0 })
          const { autoUpdater, CancellationToken } = getAutoUpdater()
          updateCancelToken = new CancellationToken()
          let r
          try { r = await checkFullWithTimeout(autoUpdater) }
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
      if (delta?.hasUpdate) {
        try {
          emitUpdate( { stage: '正在下载增量更新', transferred: 0, total: 0, percent: 0 })
          const deltaDone = await hot.installDeltaUpdate(app, delta.manifest,
            (pr) => emitUpdate( pr), updateAbort.signal,
            { fetchFn: updateFetch || undefined, log: (m) => log.error(m) })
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
          if (updateAbort.signal.aborted || isCancelled(e)) {
            emitUpdate( { stage: '已取消更新', transferred: 0, total: 0, percent: 0, cancelled: true })
            throw new Error('已取消更新')
          }
          deltaFailed = true
          log.error('[update] delta install failed after retries, fallback to full:', e)
          emitUpdate( {
            stage: `增量更新未完成（${friendlyUpdateError(e, 'install')}），改用完整安装包`,
            transferred: 0, total: 0, percent: 0,
          })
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
        const r = await checkFullWithTimeout(autoUpdater)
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
          await withDirectFallback(() => autoUpdater.downloadUpdate(updateCancelToken))
        } finally {
          autoUpdater.removeListener('download-progress', onProgress)
        }
      } catch (e) {
        if (updateCancelToken?.cancelled || isCancelled(e)) {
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
      } finally {
        updateBusy = false
        updateAbort = null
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
    new Notification({ title: String(title || '壹Emby'), body: String(body || '') }).show()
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
      mainWindow.focus()
    }
  })

  app.whenReady().then(async () => {
    app.setName(APP_NAME)

    // Follow the OS proxy settings for all renderer traffic (posters,
    // danmu API, update checks). Explicit even though it is Chromium's
    // default, so a future partition/session change can't silently lose it.
    try {
      await session.defaultSession.setProxy({ mode: 'system' })
    } catch (err) {
      log.error('[main] setProxy(system) failed:', err.message)
    }
    // Deny device permissions by default; notifications are the only one
    // the frontend has any use for.
    session.defaultSession.setPermissionRequestHandler((_wc, permission, callback) => {
      callback(permission === 'notifications')
    })

    registerIpc()
    const win = createWindow()
    registerMenuOverlay(() => (mainWindow && !mainWindow.isDestroyed() ? mainWindow : null), sendEvent)
    sidecar = createSidecar(win)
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
    if (quitting || !sidecar?.running) return
    quitting = true
    event.preventDefault()
    sidecar.stop().finally(() => app.quit())
  })
}
