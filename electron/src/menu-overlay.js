'use strict'

// 播放页菜单浮层（0.6.2）：独立透明置顶子窗口覆盖在 mpv 原生
// 子窗口之上。旧方案开菜单时临时收高 video rect 给 DOM 浮层让位
// （airspace），画面被挤压跳变；浮层窗口覆盖则 rect 零变化。
// 渲染层传模型 { title, width, anchor:{right,bottom}, items[] }，
// item: { label, sub?, value, active?, header?, keepOpen? }
// 点击经 'menu-action' 事件回主渲染层 { value, keepOpen }。

const path = require('node:path')
const { BrowserWindow, ipcMain } = require('electron')

let menuWindow = null
let menuBottom = 0 // 底边在屏幕坐标（DIP），高度上报后保持底边不动
let menuRight = 0

const esc = (s) => String(s ?? '').replace(/[&<>"']/g, (c) => (
  { '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c]
))

function menuHtml(model) {
  const items = (model.items || []).map((it) => {
    if (it.header) return `<div class="hd">${esc(it.label)}${it.sub ? `<span>${esc(it.sub)}</span>` : ''}</div>`
    if (it.note) return `<div class="note">${esc(it.label)}</div>`
    const sub = it.sub ? `<small>${esc(it.sub)}</small>` : ''
    return `<button class="${it.active ? 'on' : ''}" data-v="${esc(JSON.stringify(it.value ?? ''))}" data-k="${it.keepOpen ? 1 : 0}">${esc(it.label)}${sub}</button>`
  }).join('')
  return `<!doctype html><html><head><meta charset="utf-8"><style>
    *{box-sizing:border-box;margin:0;padding:0}
    body{font-family:"Segoe UI","Microsoft YaHei",sans-serif;background:transparent;overflow:hidden;padding:6px}
    .panel{background:rgba(22,22,25,.94);border:1px solid rgba(255,255,255,.16);
      border-radius:14px;box-shadow:0 18px 48px rgba(0,0,0,.55);padding:14px;
      max-height:calc(100vh - 12px);overflow-y:auto;scrollbar-width:thin;
      animation:pop .28s cubic-bezier(.34,1.4,.4,1);transform-origin:bottom right}
    @keyframes pop{from{opacity:0;transform:translateY(10px) scale(.96)}}
    .title{font-size:11px;letter-spacing:2px;color:rgba(255,255,255,.45);
      font-weight:600;margin:2px 2px 10px}
    .hd{font-size:11px;letter-spacing:1.6px;color:rgba(255,255,255,.45);
      font-weight:600;margin:12px 2px 6px}
    .hd:first-of-type{margin-top:0}
    .hd span{letter-spacing:0;font-weight:400;color:rgba(255,255,255,.38);margin-left:8px}
    .note{flex-basis:100%;font-size:11.5px;line-height:1.65;color:rgba(255,255,255,.45);margin-top:10px}
    .grid{display:flex;flex-wrap:wrap;gap:8px}
    button{min-height:36px;padding:7px 14px;border-radius:9px;border:1px solid transparent;
      background:rgba(255,255,255,.06);color:rgba(255,255,255,.72);
      font-size:13px;font-weight:500;cursor:pointer;text-align:left;
      transition:background .14s,color .14s,transform .14s;max-width:100%}
    button small{display:block;font-size:11px;color:rgba(255,255,255,.42);margin-top:1px}
    button:hover{background:rgba(255,255,255,.12);color:#fff}
    button:active{transform:scale(.96)}
    button.on{color:#e8c87a;border-color:rgba(232,200,122,.45);background:rgba(232,200,122,.12)}
    button.on small{color:rgba(232,200,122,.65)}
  </style></head><body><div class="panel" id="panel">
    ${model.title ? `<div class="title">${esc(model.title)}</div>` : ''}
    <div class="grid">${items}</div>
  </div><script>
    document.querySelectorAll('button').forEach((b) => {
      b.addEventListener('click', () => {
        window.yiMenu.action({ value: JSON.parse(b.dataset.v), keepOpen: b.dataset.k === '1' })
      })
    })
    const report = () => window.yiMenu.height(document.getElementById('panel').offsetHeight + 12)
    report(); requestAnimationFrame(report)
  </script></body></html>`
}

function hideMenu() {
  if (menuWindow && !menuWindow.isDestroyed()) menuWindow.hide()
}

function registerMenuOverlay(getMainWindow, sendEvent) {
  ipcMain.handle('yiemby:menu:show', (_evt, model) => {
    const main = getMainWindow()
    if (!main || !model) return false
    const width = Math.min(560, Math.max(240, Number(model.width) || 420))
    const content = main.getContentBounds()
    const right = Number(model.anchor?.right) || 22
    const bottom = Number(model.anchor?.bottom) || 120
    menuRight = content.x + content.width - right
    menuBottom = content.y + content.height - bottom
    const estHeight = Math.min(520, 90 + (model.items?.length || 4) * 34)
    if (!menuWindow || menuWindow.isDestroyed()) {
      menuWindow = new BrowserWindow({
        parent: main,
        frame: false,
        transparent: true,
        resizable: false,
        movable: false,
        minimizable: false,
        maximizable: false,
        skipTaskbar: true,
        focusable: false, // 不抢键盘焦点，Esc/快捷键仍归主窗口
        alwaysOnTop: true,
        show: false,
        webPreferences: {
          preload: path.join(__dirname, 'preload-menu.js'),
          contextIsolation: true,
          nodeIntegration: false,
          sandbox: true,
        },
      })
      menuWindow.setAlwaysOnTop(true, 'screen-saver')
      menuWindow.on('closed', () => { menuWindow = null })
    }
    menuWindow.setBounds({
      x: Math.round(menuRight - width),
      y: Math.round(menuBottom - estHeight),
      width: Math.round(width),
      height: Math.round(estHeight),
    })
    menuWindow.loadURL('data:text/html;charset=utf-8,' + encodeURIComponent(menuHtml(model))).catch(() => {})
    menuWindow.showInactive()
    return true
  })

  ipcMain.handle('yiemby:menu:hide', () => { hideMenu(); return true })

  ipcMain.on('yiemby:menu:height', (_evt, h) => {
    if (!menuWindow || menuWindow.isDestroyed() || !menuWindow.isVisible()) return
    const height = Math.min(560, Math.max(80, Math.round(Number(h) || 0)))
    const b = menuWindow.getBounds()
    if (Math.abs(b.height - height) < 2) return
    menuWindow.setBounds({ x: b.x, y: Math.round(menuBottom - height), width: b.width, height })
  })

  ipcMain.on('yiemby:menu:action', (_evt, payload) => {
    sendEvent('menu-action', payload)
    if (!payload?.keepOpen) hideMenu()
  })

  // 主窗口移动/缩放/失焦/最小化时浮层跟随关闭，避免悬空
  const main = getMainWindow()
  if (main) {
    for (const evt of ['move', 'resize', 'minimize', 'blur', 'hide']) {
      main.on(evt, hideMenu)
    }
  }
}

module.exports = { registerMenuOverlay, hideMenu }
