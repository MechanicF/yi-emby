'use strict'

// Minimal window-state persistence (bounds + maximized/fullscreen) in
// <userData>/window-state.json. No extra dependency.

const fs = require('node:fs')
const path = require('node:path')

const DEFAULTS = { width: 1280, height: 800, x: undefined, y: undefined, maximized: false, fullscreen: false }

function loadWindowState(userDataDir, screen) {
  const file = path.join(userDataDir, 'window-state.json')
  let state = { ...DEFAULTS }
  try {
    const parsed = JSON.parse(fs.readFileSync(file, 'utf8'))
    if (parsed && typeof parsed === 'object') state = { ...DEFAULTS, ...parsed }
  } catch {
    /* first run or corrupt file: defaults */
  }
  // Drop a saved position that no longer intersects any display
  // (monitor unplugged / resolution changed) so the window can't open
  // off-screen.
  if (typeof state.x === 'number' && typeof state.y === 'number' && screen) {
    const visible = screen.getAllDisplays().some(({ workArea }) => {
      const overlapX = Math.min(state.x + state.width, workArea.x + workArea.width) - Math.max(state.x, workArea.x)
      const overlapY = Math.min(state.y + state.height, workArea.y + workArea.height) - Math.max(state.y, workArea.y)
      return overlapX > 80 && overlapY > 40
    })
    if (!visible) {
      state.x = undefined
      state.y = undefined
    }
  }
  if (!(state.width >= 320)) state.width = DEFAULTS.width
  if (!(state.height >= 240)) state.height = DEFAULTS.height
  return state
}

function trackWindowState(win, userDataDir) {
  const file = path.join(userDataDir, 'window-state.json')
  let timer = null

  const save = () => {
    if (win.isDestroyed()) return
    // getNormalBounds: the un-maximized rect, so restoring from a
    // maximized close doesn't bake the full-screen size in as "normal".
    const bounds = win.getNormalBounds()
    const state = {
      ...bounds,
      maximized: win.isMaximized(),
      fullscreen: win.isFullScreen(),
    }
    try {
      fs.mkdirSync(userDataDir, { recursive: true })
      fs.writeFileSync(file, JSON.stringify(state))
    } catch (err) {
      console.error('[window-state] save failed:', err.message)
    }
  }
  const saveSoon = () => {
    if (timer) clearTimeout(timer)
    timer = setTimeout(save, 400)
    timer.unref?.()
  }

  win.on('resize', saveSoon)
  win.on('move', saveSoon)
  win.on('maximize', saveSoon)
  win.on('unmaximize', saveSoon)
  win.on('enter-full-screen', saveSoon)
  win.on('leave-full-screen', saveSoon)
  win.on('close', () => {
    if (timer) clearTimeout(timer)
    save()
  })
}

module.exports = { loadWindowState, trackWindowState }
