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

const { contextBridge, ipcRenderer } = require('electron')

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
  // 主进程经 additionalArguments 注入的真实版本号（关于页/顶栏/标题同源）
  appVersion: (process.argv.find((a) => a.startsWith('--yiemby-version=')) || '')
    .slice('--yiemby-version='.length) || null,
  versions: {
    electron: process.versions.electron,
    chrome: process.versions.chrome,
    node: process.versions.node,
  },
})
