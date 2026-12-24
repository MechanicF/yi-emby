'use strict'

// 0.6.23 视频区鼠标唤出（主进程兜底路）：播放时鼠标在 mpv 原生子窗
// 上移动，DOM 收不到 pointermove，控件唤不回来。sidecar 的 mpv
// mouse-pos 上报是主路；这一路用 screen.getCursorScreenPoint 轮询
// 兜底——不依赖 mpv 是否把鼠标事件喂给 IPC（嵌入子窗形态下
// mouse-pos 的 hover 语义未经真机验证，合成 mouse 命令实测
// hover=false）。两路都节流后发 player-pointer-activity，前端
// 只做 pokeUi，重复触发无副作用。
//
// 纯逻辑（shouldEmitPointerActivity）可单测；轮询器只在窗口可见、
// 未最小化、光标在窗口范围内且确实移动时才发事件。窗口被别的
// 应用遮挡时光标扫过其范围也会发——前端 poke 一次、3 秒后照常
// 隐藏，无可见副作用，不值得为此引入遮挡检测。

const POLL_MS = 200
const MIN_DELTA_PX = 2

/**
 * @param {{x:number,y:number}|null} last 上次已上报（或已采样）坐标
 * @param {{x:number,y:number}} point 当前光标屏幕坐标
 * @param {{x:number,y:number,width:number,height:number}} bounds 窗口 bounds
 * @param {{visible:boolean,minimized:boolean,destroyed:boolean}} winState
 * @returns {boolean} 是否应发 player-pointer-activity
 */
function shouldEmitPointerActivity(last, point, bounds, winState) {
  if (!point || !bounds || !winState) return false
  if (winState.destroyed || !winState.visible || winState.minimized) return false
  const inside =
    point.x >= bounds.x && point.x < bounds.x + bounds.width &&
    point.y >= bounds.y && point.y < bounds.y + bounds.height
  if (!inside) return false
  if (!last) return false // 首次采样只建基线，不误唤
  return Math.abs(point.x - last.x) >= MIN_DELTA_PX ||
    Math.abs(point.y - last.y) >= MIN_DELTA_PX
}

/**
 * 启动光标轮询。getWindow() 返回当前主窗口或 null；
 * screen 为 Electron screen 模块；send(event, payload) 发往渲染进程。
 * 返回 stop()。
 */
function startPointerActivityPoller({ getWindow, screen, send }) {
  let last = null
  const timer = setInterval(() => {
    try {
      const win = getWindow()
      if (!win || win.isDestroyed()) { last = null; return }
      const point = screen.getCursorScreenPoint()
      const bounds = win.getBounds()
      const visible = win.isVisible()
      const minimized = win.isMinimized()
      const emit = shouldEmitPointerActivity(last, point, bounds, {
        visible, minimized, destroyed: win.isDestroyed(),
      })
      // DS P3：离窗/隐藏/最小化时基线清零，恢复或重新入窗的首个
      // 样本只建基线，不因边界 delta 误唤；窗内基线跟随最新采样
      const inside = point.x >= bounds.x && point.x < bounds.x + bounds.width &&
        point.y >= bounds.y && point.y < bounds.y + bounds.height
      last = inside && visible && !minimized ? point : null
      if (emit) send('player-pointer-activity', { x: point.x, y: point.y, source: 'cursor' })
    } catch { /* 轮询绝不打断主进程 */ }
  }, POLL_MS)
  timer.unref?.()
  return () => clearInterval(timer)
}

module.exports = { shouldEmitPointerActivity, startPointerActivityPoller, POLL_MS, MIN_DELTA_PX }
