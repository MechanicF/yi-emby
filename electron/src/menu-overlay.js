'use strict'

// 播放页菜单浮层（0.6.2 起，0.6.4 重写）：独立透明置顶子窗口覆盖
// mpv 原生子窗口，video rect 零变化。
// 0.6.4 修三件事：
//  1) 阴影怪：透明窗 body padding 只有 6px，box-shadow 被窗边界裁切。
//     改四周 28px 透明留白，阴影完整落在窗内，锚点按留白补偿。
//  2) 滚动条露馅：panel overflow-y:auto + thin 滚动条在 Windows 露出。
//     改隐藏滚动条（滚轮仍可滚），内容常规高度不溢出。
//  3) 弹出延迟：旧版每次 show 都 loadURL data: 整页重载 + 双 rAF 等
//     高度上报 + 250ms 竞速。改常驻页面预加载，模型经 IPC 下发、
//     DOM 原地更新、同步量高后立即 show；每次弹出打毫秒日志。

const path = require('node:path')
const { BrowserWindow, ipcMain } = require('electron')

const PAD = 28 // 透明留白，给阴影完整空间

let menuWindow = null
let menuBottom = 0
let menuRight = 0
let showToken = 0
const pendingShows = new Map()
let pageReady = null

const PAGE = `<!doctype html><html><head><meta charset="utf-8"><style>
  *{box-sizing:border-box;margin:0;padding:0}
  body{font-family:"Segoe UI","Microsoft YaHei",sans-serif;background:transparent;overflow:hidden;padding:${PAD}px}
  .panel{background:rgba(22,22,25,.94);border:1px solid rgba(255,255,255,.16);
    border-radius:14px;box-shadow:0 12px 32px rgba(0,0,0,.45),0 2px 8px rgba(0,0,0,.35);padding:14px;
    max-height:calc(100vh - ${PAD * 2}px);overflow:hidden;
    display:flex;flex-direction:column;flex-wrap:nowrap;
    animation:pop .16s cubic-bezier(.22,.9,.26,1);transform-origin:bottom right}
  @keyframes pop{from{opacity:0;transform:translateY(6px) scale(.98)}}
  .title{flex:0 0 auto;font-size:11px;letter-spacing:2px;color:rgba(255,255,255,.45);font-weight:600;margin:2px 2px 10px;
    overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
  .grid{flex:1 1 auto;min-height:0;min-width:0;overflow-y:auto;overflow-x:hidden;scrollbar-width:none}
  .grid::-webkit-scrollbar{display:none;width:0;height:0}
  .hd{font-size:11px;letter-spacing:1.6px;color:rgba(255,255,255,.45);font-weight:600;margin:12px 2px 6px}
  .hd:first-of-type{margin-top:0}
  .hd span{letter-spacing:0;font-weight:400;color:rgba(255,255,255,.38);margin-left:8px}
  .note{flex-basis:100%;font-size:11.5px;line-height:1.65;color:rgba(255,255,255,.45);margin-top:10px}
  .grid{display:flex;flex-wrap:wrap;gap:8px;align-content:flex-start}
  .grid.a4k{display:grid;grid-template-columns:104px minmax(0,1fr) minmax(0,1fr);gap:6px;align-items:stretch;align-content:start}
  .grid.a4k .hd{margin:0;align-self:center;line-height:1.35;min-width:0;overflow:hidden;text-overflow:ellipsis}
  .grid.a4k .hd span{display:block;margin:1px 0 0;font-size:10.5px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
  .grid.a4k button{text-align:center;min-height:34px;padding:6px 10px;min-width:0;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
  .grid.a4k .span2{grid-column:span 2}
  .grid.a4k .note{grid-column:1/-1;margin-top:4px}
  .grid.list{display:grid;grid-template-columns:1fr;gap:6px}
  .grid.list .hd{margin:8px 2px 2px}
  .grid.list button{width:100%}
  button{min-height:36px;padding:7px 14px;border-radius:9px;border:1px solid transparent;
    background:rgba(255,255,255,.06);color:rgba(255,255,255,.72);font-size:13px;font-weight:500;
    cursor:pointer;text-align:left;transition:background .14s,color .14s,transform .14s;max-width:100%}
  button small{display:block;font-size:11px;color:rgba(255,255,255,.42);margin-top:1px}
  button:hover{background:rgba(255,255,255,.12);color:#fff}
  button:active{transform:scale(.96)}
  button.on{color:#8fb0ff;border-color:rgba(77,125,255,.5);background:rgba(77,125,255,.14)}
  button.on small{color:rgba(143,176,255,.75)}
</style></head><body><div class="panel" id="panel"></div><script>
  const panel = document.getElementById('panel')
  function el(tag, cls, text) {
    const n = document.createElement(tag)
    if (cls) n.className = cls
    if (text != null) n.textContent = text
    return n
  }
  window.yiMenu.onModel(({ model, token }) => {
    panel.textContent = ''
    panel.style.animation = 'none'; void panel.offsetWidth; panel.style.animation = ''
    if (model.title) panel.appendChild(el('div', 'title', model.title))
    const grid = el('div', 'grid ' + (model.layout || ''))
    for (const it of model.items || []) {
      if (it.header) {
        const hd = el('div', 'hd', it.label)
        if (it.sub) hd.appendChild(el('span', '', it.sub))
        grid.appendChild(hd); continue
      }
      if (it.note) { grid.appendChild(el('div', 'note', it.label)); continue }
      const b = el('button', (it.active ? 'on' : '') + (it.span === 2 ? ' span2' : ''), it.label)
      if (it.sub) b.appendChild(el('small', '', it.sub))
      b.addEventListener('click', () => window.yiMenu.action({ value: it.value ?? '', keepOpen: !!it.keepOpen }))
      grid.appendChild(b)
    }
    panel.appendChild(grid)
    panel.scrollTop = 0
    window.yiMenu.height({ h: panel.offsetHeight + ${PAD * 2}, token })
  })
</script></body></html>`

function hideMenu() {
  showToken++
  for (const p of pendingShows.values()) p.resolve(); pendingShows.clear()
  if (menuWindow && !menuWindow.isDestroyed()) menuWindow.hide()
}

function ensureWindow(main) {
  if (menuWindow && !menuWindow.isDestroyed()) return menuWindow
  menuWindow = new BrowserWindow({
    parent: main, frame: false, transparent: true, resizable: false,
    movable: false, minimizable: false, maximizable: false,
    skipTaskbar: true, focusable: false, alwaysOnTop: true, show: false,
    width: 420 + PAD * 2, height: 200 + PAD * 2,
    webPreferences: {
      preload: path.join(__dirname, 'preload-menu.js'),
      contextIsolation: true, nodeIntegration: false, sandbox: true,
    },
  })
  menuWindow.setAlwaysOnTop(true, 'screen-saver')
  menuWindow.on('closed', () => { menuWindow = null; pageReady = null })
  pageReady = menuWindow.loadURL('data:text/html;charset=utf-8,' + encodeURIComponent(PAGE)).catch(() => {})
  return menuWindow
}

function registerMenuOverlay(getMainWindow, sendEvent) {
  const main0 = getMainWindow()
  if (main0) {
    ensureWindow(main0)
    for (const evt of ['move', 'resize', 'minimize', 'blur', 'hide']) main0.on(evt, hideMenu)
  }

  ipcMain.handle('yiemby:menu:show', async (_evt, model) => {
    const t0 = Date.now()
    const main = getMainWindow()
    if (!main || !model) return false
    const content = main.getContentBounds()
    const panelWidth = Math.min(560, content.width - 44, Math.max(240, Number(model.width) || 420))
    const width = panelWidth + PAD * 2
    const right = Number(model.anchor?.right) || 22
    const bottom = Number(model.anchor?.bottom) || 120
    menuRight = content.x + content.width - right + PAD
    menuBottom = content.y + content.height - bottom + PAD
    const rows = model.layout === 'a4k' ? 9 : model.layout === 'list' ? (model.items?.length || 4) : 2
    const avail = Math.max(160, menuBottom - content.y - 8)
    const estHeight = Math.min(avail, (model.layout === 'a4k' ? 452 : 76 + rows * (model.layout === 'list' ? 46 : 40)) + PAD * 2)
    const win = ensureWindow(main)
    const token = ++showToken
    const x = Math.max(content.x + 8 - PAD, Math.round(menuRight - width))
    win.hide()
    win.setBounds({ x, y: Math.round(menuBottom - estHeight), width: Math.round(width), height: Math.round(estHeight) })
    const shown = new Promise((resolve) => { pendingShows.set(token, { resolve, t0 }) })
    if (pageReady) await pageReady
    if (token !== showToken || win.isDestroyed()) return true
    win.webContents.send('yiemby:menu:model', { model, token })
    await Promise.race([shown, new Promise((r) => setTimeout(r, 120))])
    if (token !== showToken || win.isDestroyed()) return true
    win.showInactive()
    const ms = Date.now() - t0
    console.log(`[menu] ${model.title || model.layout || 'menu'} 弹出 ${ms}ms`)
    return { ok: true, ms }
  })

  ipcMain.handle('yiemby:menu:hide', () => { showToken++; hideMenu(); return true })

  ipcMain.on('yiemby:menu:height', (_evt, payload) => {
    if (!menuWindow || menuWindow.isDestroyed()) return
    const h = typeof payload === 'object' ? payload.h : payload
    const token = typeof payload === 'object' ? payload.token : null
    const height = Math.min(720 + PAD * 2, Math.max(80, Math.round(Number(h) || 0)))
    const b = menuWindow.getBounds()
    if (Math.abs(b.height - height) >= 2) {
      menuWindow.setBounds({ x: b.x, y: Math.round(menuBottom - height), width: b.width, height })
    }
    if (token != null && pendingShows.has(token)) { pendingShows.get(token).resolve(); pendingShows.delete(token) }
  })

  ipcMain.on('yiemby:menu:action', (_evt, payload) => {
    sendEvent('menu-action', payload)
    if (!payload?.keepOpen) {
      hideMenu()
      const main = getMainWindow()
      if (main && !main.isDestroyed()) main.focus()
    }
  })
}

module.exports = { registerMenuOverlay, hideMenu }
