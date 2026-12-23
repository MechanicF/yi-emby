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
  minimize: () => ipcRenderer.invoke('yiemby:window:minimize'),
  toggleMaximize: () => ipcRenderer.invoke('yiemby:window:toggle-maximize'),
  close: () => ipcRenderer.invoke('yiemby:window:close'),
  isMaximized: () => ipcRenderer.invoke('yiemby:window:is-maximized'),
  /** -> { maximized, fullscreen, focused, bounds, scaleFactor } */
  getState: () => ipcRenderer.invoke('yiemby:window:get-state'),
  /** -> HWND as a decimal string (for mpv --wid in the sidecar), or null. */
  getNativeHandle: () => ipcRenderer.invoke('yiemby:window:get-native-handle'),
  /** cb(state) on maximize/fullscreen/focus/resize changes. */
  onStateChanged: (cb) => on('window-state', cb),
}

contextBridge.exposeInMainWorld('yiemby', {
  /**
   * Call a Rust sidecar command, e.g. invoke('get_home') or
   * invoke('get_items', { parentId, start: 0, limit: 60 }).
   * Resolves with the sidecar's `result`, rejects with Error(error).
   */
  invoke: (cmd, args) => ipcRenderer.invoke('yiemby:invoke', cmd, args ?? {}),
  pickDirectory: () => ipcRenderer.invoke('yiemby:pick-directory'),
  notify: (title, body) => ipcRenderer.invoke('yiemby:notify', title, body),
  // 播放菜单浮层窗口（覆盖 mpv，不挤压 video rect）
  menu: {
    show: (model) => ipcRenderer.invoke('yiemby:menu:show', model),
    hide: () => ipcRenderer.invoke('yiemby:menu:hide'),
  },
  on,
  window: windowControls,
  // Flat aliases for convenience.
  minimize: windowControls.minimize,
  toggleMaximize: windowControls.toggleMaximize,
  closeWindow: windowControls.close,
  isMaximized: windowControls.isMaximized,
  platform: process.platform,
  versions: {
    electron: process.versions.electron,
    chrome: process.versions.chrome,
    node: process.versions.node,
  },
})
