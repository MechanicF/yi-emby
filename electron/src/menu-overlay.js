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

function menuHtml(model, token) {
  const items = (model.items || []).map((it) => {
    if (it.header) return `<div class="hd">${esc(it.label)}${it.sub ? `<span>${esc(it.sub)}</span>` : ''}</div>`
    if (it.note) return `<div class="note">${esc(it.label)}</div>`
    const sub = it.sub ? `<small>${esc(it.sub)}</small>` : ''
    return `<button class="${it.active ? 'on' : ''}${it.span === 2 ? ' span2' : ''}" data-v="${esc(JSON.stringify(it.value ?? ''))}" data-k="${it.keepOpen ? 1 : 0}">${esc(it.label)}${sub}</button>`
  }).join('')
  return `<!doctype html><html><head><meta charset="utf-8"><style>
    *{box-sizing:border-box;margin:0;padding:0}
    body{font-family:"Segoe UI","Microsoft YaHei",sans-serif;background:transparent;overflow:hidden;padding:6px}
    .panel{background:rgba(22,22,25,.94);border:1px solid rgba(255,255,255,.16);
      border-radius:14px;box-shadow:0 18px 48px rgba(0,0,0,.55);padding:14px;
      max-height:calc(100vh - 12px);overflow-y:auto;scrollbar-width:thin;
      animation:pop .18s cubic-bezier(.22,.9,.26,1);transform-origin:bottom right}
    .panel::-webkit-scrollbar{width:6px}
    .panel::-webkit-scrollbar-track{background:transparent}
    .panel::-webkit-scrollbar-thumb{background:rgba(255,255,255,.18);border-radius:3px}
    @keyframes pop{from{opacity:0;transform:translateY(6px)}}
    .title{font-size:11px;letter-spacing:2px;color:rgba(255,255,255,.45);
      font-weight:600;margin:2px 2px 10px}
    .hd{font-size:11px;letter-spacing:1.6px;color:rgba(255,255,255,.45);
      font-weight:600;margin:12px 2px 6px}
    .hd:first-of-type{margin-top:0}
    .hd span{letter-spacing:0;font-weight:400;color:rgba(255,255,255,.38);margin-left:8px}
    .note{flex-basis:100%;font-size:11.5px;line-height:1.65;color:rgba(255,255,255,.45);margin-top:10px}
    .grid{display:flex;flex-wrap:wrap;gap:8px}
    /* 0.6.3 紧凑布局：a4k 三列（组名|快速|高质量）一行一组；
       list 单列全宽；chips 横排。150% DPI 下不溢出不滚动。 */
    .grid.a4k{display:grid;grid-template-columns:104px 1fr 1fr;gap:6px;align-items:stretch}
    .grid.a4k .hd{margin:0;align-self:center;line-height:1.35}
    .grid.a4k .hd span{display:block;margin:1px 0 0;font-size:10.5px}
    .grid.a4k button{text-align:center;min-height:34px;padding:6px 10px}
    .grid.a4k .span2{grid-column:span 2}
    .grid.a4k .note{grid-column:1/-1;margin-top:4px}
    .grid.list{display:grid;grid-template-columns:1fr;gap:6px}
    .grid.list .hd{margin:8px 2px 2px}
    .grid.list button{width:100%}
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
    <div class="grid ${esc(model.layout || '')}">${items}</div>
  </div><script>
    document.querySelectorAll('button').forEach((b) => {
      b.addEventListener('click', () => {
        window.yiMenu.action({ value: JSON.parse(b.dataset.v), keepOpen: b.dataset.k === '1' })
      })
    })
    const report = () => window.yiMenu.height({ h: document.getElementById('panel').offsetHeight + 12, token: ${Number(token) || 0} })
    requestAnimationFrame(() => requestAnimationFrame(report))
  </script></body></html>`
}

function hideMenu() {
  showToken++
  if (pendingShow) { pendingShow.resolve(); pendingShow = null }
  if (menuWindow && !menuWindow.isDestroyed()) menuWindow.hide()
}

let showToken = 0
let pendingShow = null // { token, resolve } 渲染+高度上报后才 show，防闪烁

function ensureWindow(main) {
  if (menuWindow && !menuWindow.isDestroyed()) return menuWindow
  menuWindow = new BrowserWindow({
    parent: main,
    frame: false,
    transparent: true,
    resizable: false,
    movable: false,
    minimizable: false,
    maximizable: false,
    skipTaskbar: true,
    focusable: false,
    alwaysOnTop: true,
    show: false,
    width: 420,
    height: 200,
    webPreferences: {
      preload: path.join(__dirname, 'preload-menu.js'),
      contextIsolation: true,
      nodeIntegration: false,
      sandbox: true,
    },
  })
  menuWindow.setAlwaysOnTop(true, 'screen-saver')
  menuWindow.on('closed', () => { menuWindow = null })
  // 预热渲染进程，首次点开不现建窗口
  menuWindow.loadURL('data:text/html;charset=utf-8,' + encodeURIComponent(menuHtml({ items: [] }, 0))).catch(() => {})
  return menuWindow
}

function registerMenuOverlay(getMainWindow, sendEvent) {
  // 预创建复用（0.6.3 防闪烁）：主窗口就绪即建好隐藏浮层
  const main0 = getMainWindow()
  if (main0) {
    ensureWindow(main0)
    for (const evt of ['move', 'resize', 'minimize', 'blur', 'hide']) {
      main0.on(evt, hideMenu)
    }
  }

  ipcMain.handle('yiemby:menu:show', async (_evt, model) => {
    const main = getMainWindow()
    if (!main || !model) return false
    const content = main.getContentBounds()
    const width = Math.min(560, content.width - 44, Math.max(240, Number(model.width) || 420))
    const right = Number(model.anchor?.right) || 22
    const bottom = Number(model.anchor?.bottom) || 120
    menuRight = content.x + content.width - right
    menuBottom = content.y + content.height - bottom
    const rows = model.layout === 'a4k' ? 9
      : model.layout === 'list' ? (model.items?.length || 4) : 2
    const avail = Math.max(160, menuBottom - content.y - 8)
    const estHeight = Math.min(avail, model.layout === 'a4k' ? 452
      : 76 + rows * (model.layout === 'list' ? 46 : 40))
    const win = ensureWindow(main)
    const token = ++showToken
    const x = Math.max(content.x + 8, Math.round(menuRight - width))
    // 先隐藏定位+渲染，高度上报（双 rAF 后）再 show，杜绝白闪/跳位
    win.hide()
    win.setBounds({ x, y: Math.round(menuBottom - estHeight), width: Math.round(width), height: Math.round(estHeight) })
    const shown = new Promise((resolve) => { pendingShow = { token, resolve } })
    try {
      await win.loadURL('data:text/html;charset=utf-8,' + encodeURIComponent(menuHtml(model, token)))
    } catch { /* 加载失败也走超时兜底 */ }
    // 高度上报通常紧随 load；最多等 250ms 兜底显示
    await Promise.race([shown, new Promise((r) => setTimeout(r, 250))])
    if (token !== showToken || win.isDestroyed()) return true
    win.showInactive()
    return true
  })

  ipcMain.handle('yiemby:menu:hide', () => { showToken++; hideMenu(); return true })

  ipcMain.on('yiemby:menu:height', (_evt, payload) => {
    if (!menuWindow || menuWindow.isDestroyed()) return
    const h = typeof payload === 'object' ? payload.h : payload
    const token = typeof payload === 'object' ? payload.token : null
    const height = Math.min(720, Math.max(80, Math.round(Number(h) || 0)))
    const b = menuWindow.getBounds()
    if (Math.abs(b.height - height) >= 2) {
      menuWindow.setBounds({ x: b.x, y: Math.round(menuBottom - height), width: b.width, height })
    }
    if (pendingShow && token === pendingShow.token) {
      pendingShow.resolve()
      pendingShow = null
    }
  })

  ipcMain.on('yiemby:menu:action', (_evt, payload) => {
    sendEvent('menu-action', payload)
    if (!payload?.keepOpen) {
      hideMenu()
      // 焦点还给主窗口，空格/快捷键继续生效（切界面回来卡死感）
      const main = getMainWindow()
      if (main && !main.isDestroyed()) main.focus()
    }
  })
}

module.exports = { registerMenuOverlay, hideMenu }
