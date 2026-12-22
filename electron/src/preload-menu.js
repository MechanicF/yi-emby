'use strict'
// 播放菜单浮层窗口 preload：只暴露动作回传 + 高度上报。
const { contextBridge, ipcRenderer } = require('electron')
contextBridge.exposeInMainWorld('yiMenu', {
  action: (value) => ipcRenderer.send('yiemby:menu:action', value),
  height: (h) => ipcRenderer.send('yiemby:menu:height', h),
})
