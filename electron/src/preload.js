'use strict'

// Preload bridge. The renderer gets exactly one global:
//
//   window.yiemby = {
//     invoke(cmd, args?) -> Promise<result>,   // forwarded to Rust sidecar
//     on(event, cb) -> unsubscribe(),          // cb(payload)
//     window: { minimize, toggleMaximize, close, isMaximized,
//               getState, getNativeHandle, onStateChanged },
//     minimize / toggleMaximize / closeWindow / isMaximized,  // aliases
//     platform, versions: { electron, chrome, node },
//   }
//
// contextIsolation is on and nodeIntegration is off in main.js, so this is
// the renderer's only way out. Event names are whatever the sidecar emits
// ({"event": "...", "payload": ...}) plus main-process events:
// 'window-state', 'sidecar-started', 'sidecar-exit'.

const { contextBridge, ipcRenderer, sharedTexture } = require('electron')

// 纹理引擎接收端（0.7.0-beta.1）：sharedTexture 帧 + 软件帧回退都画进
// PlayerView 的 #yiemby-texture-canvas（DOM 控件/弹幕叠在其上）。
// preload 与主世界共享 DOM，canvas 按 id 现查（切集/卸载后自动失效）。
const textureStats = { drawn: 0, sharedDrawn: 0, softwareDrawn: 0, drawErr: '', receiver: 'missing' }
let canvasCache = null
function textureCanvas() {
  if (canvasCache && canvasCache.isConnected) return canvasCache
  canvasCache = document.getElementById('yiemby-texture-canvas')
  return canvasCache
}
function drawVideoFrame(vf) {
  const canvas = textureCanvas()
  if (!canvas) return
  const ctx = canvas.getContext('2d')
  if (canvas.width !== vf.displayWidth || canvas.height !== vf.displayHeight) {
    canvas.width = vf.displayWidth; canvas.height = vf.displayHeight
  }
  ctx.drawImage(vf, 0, 0)
  textureStats.drawn++; textureStats.sharedDrawn++
}
try {
  if (sharedTexture && sharedTexture.setSharedTextureReceiver) {
    sharedTexture.setSharedTextureReceiver(async (data) => {
      const imp = data.importedSharedTexture
      try {
        const vf = imp.getVideoFrame()
        try { drawVideoFrame(vf) } finally { vf.close() }
      } catch (e) { textureStats.drawErr = String((e && e.message) || e) }
      try { imp.release() } catch {}
    })
    textureStats.receiver = 'set'
  }
} catch (e) {
  textureStats.receiver = 'error'
  textureStats.drawErr = String((e && e.message) || e)
}
ipcRenderer.send('yiemby:texture-receiver', textureStats.receiver === 'set')
ipcRenderer.on('yiemby:sw-frame', (_evt, buf, w, h, stride, fmt) => {
  try {
    if (fmt !== 'bgra' && fmt !== 'rgba') { textureStats.drawErr = `未知软件帧格式 ${fmt}`; return }
    const canvas = textureCanvas()
    if (!canvas) return
    const ctx = canvas.getContext('2d')
    const src = new Uint8Array(buf)
    const img = ctx.createImageData(w, h)
    const dst = img.data
    for (let y = 0; y < h; y++) {
      const ro = y * stride, doff = y * w * 4
      for (let x = 0; x < w; x++) {
        const si = ro + x * 4, di = doff + x * 4
        if (fmt === 'bgra') { dst[di] = src[si + 2]; dst[di + 1] = src[si + 1]; dst[di + 2] = src[si] }
        else { dst[di] = src[si]; dst[di + 1] = src[si + 1]; dst[di + 2] = src[si + 2] }
        dst[di + 3] = 255
      }
    }
    if (canvas.width !== w || canvas.height !== h) { canvas.width = w; canvas.height = h }
    ctx.putImageData(img, 0, 0)
    textureStats.drawn++; textureStats.softwareDrawn++
  } catch (e) { textureStats.drawErr = String((e && e.message) || e) }
})

// 错误提示净化：Electron 会给 invoke 失败加
// "Error invoking remote method '...': Error:" 前缀，渲染层只看人话。
function cleanIpcError(error) {
  let message = String(error?.message || error || '操作失败').trim()
  let strippedIpc = false
  for (let i = 0; i < 4; i++) {
    const next = message
      .replace(/^Error invoking remote method '[^']+':\s*/i, '')
      .replace(/^(?:\[?IPC\]?|invoke)\s*[:：-]\s*/i, '')
      .replace(strippedIpc ? /^Error:\s*/i : /^$/, '')
      .trim()
    if (next === message) break
    strippedIpc = true
    message = next
  }
  return new Error(message || '操作失败')
}
const invokeClean = (channel, ...args) =>
  ipcRenderer.invoke(channel, ...args).catch((e) => { throw cleanIpcError(e) })

const listeners = new Map() // event -> Set<cb>

// Single IPC channel for all pushed events; fan out locally by name.
ipcRenderer.on('yiemby:event', (_evt, message) => {
  if (!message || typeof message.event !== 'string') return
  const set = listeners.get(message.event)
  if (!set) return
  for (const cb of [...set]) {
    try {
      cb(message.payload ?? null)
    } catch (err) {
      console.error(`[yiemby] listener for "${message.event}" threw:`, err)
    }
  }
})

function on(event, cb) {
  if (typeof event !== 'string' || !event) throw new TypeError('yiemby.on: event must be a non-empty string')
  if (typeof cb !== 'function') throw new TypeError('yiemby.on: cb must be a function')
  let set = listeners.get(event)
  if (!set) {
    set = new Set()
    listeners.set(event, set)
  }
  set.add(cb)
  return () => {
    set.delete(cb)
    if (set.size === 0) listeners.delete(event)
  }
}

const windowControls = {
  minimize: () => invokeClean('yiemby:window:minimize'),
  toggleMaximize: () => invokeClean('yiemby:window:toggle-maximize'),
  toggleFullscreen: () => invokeClean('yiemby:window:toggle-fullscreen'),
  close: () => invokeClean('yiemby:window:close'),
  isMaximized: () => invokeClean('yiemby:window:is-maximized'),
  /** -> { maximized, fullscreen, focused, bounds, scaleFactor } */
  getState: () => invokeClean('yiemby:window:get-state'),
  /** -> HWND as a decimal string (for mpv --wid in the sidecar), or null. */
  getNativeHandle: () => invokeClean('yiemby:window:get-native-handle'),
  /** cb(state) on maximize/fullscreen/focus/resize changes. */
  onStateChanged: (cb) => on('window-state', cb),
}

contextBridge.exposeInMainWorld('yiemby', {
  /**
   * Call a Rust sidecar command, e.g. invoke('get_home') or
   * invoke('get_items', { parentId, start: 0, limit: 60 }).
   * Resolves with the sidecar's `result`, rejects with Error(error).
   */
  invoke: (cmd, args) => invokeClean('yiemby:invoke', cmd, args ?? {}),
  pickDirectory: () => invokeClean('yiemby:pick-directory'),
  notify: (title, body) => invokeClean('yiemby:notify', title, body),
  // 播放菜单浮层窗口（覆盖 mpv，不挤压 video rect）
  menu: {
    show: (model) => invokeClean('yiemby:menu:show', model),
    hide: () => invokeClean('yiemby:menu:hide'),
  },
  on,
  window: windowControls,
  // Flat aliases for convenience.
  minimize: windowControls.minimize,
  toggleMaximize: windowControls.toggleMaximize,
  closeWindow: windowControls.close,
  isMaximized: windowControls.isMaximized,
  platform: process.platform,
  textureStats: () => ({ ...textureStats }),
  // 主进程经 additionalArguments 注入的真实版本号（关于页/顶栏/标题同源）
  appVersion: (process.argv.find((a) => a.startsWith('--yiemby-version=')) || '')
    .slice('--yiemby-version='.length) || null,
  versions: {
    electron: process.versions.electron,
    chrome: process.versions.chrome,
    node: process.versions.node,
  },
})
