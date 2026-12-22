'use strict'
// 播放菜单浮层窗口 preload：动作回传 + 高度上报 + 模型下发（0.6.4 常驻页）。
const { contextBridge, ipcRenderer } = require('electron')
contextBridge.exposeInMainWorld('yiMenu', {
  action: (value) => ipcRenderer.send('yiemby:menu:action', value),
  height: (h) => ipcRenderer.send('yiemby:menu:height', h),
  onModel: (cb) => ipcRenderer.on('yiemby:menu:model', (_e, payload) => cb(payload)),
})
