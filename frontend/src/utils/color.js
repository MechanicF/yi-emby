// G 降饱和动态取色（0.3.0 融合版）：只进详情页氛围层
// （--detail-tint / --detail-glow），不进首页、不进侧栏、不改 accent。
// 采样 backdrop/poster 的主色相，饱和度砍到 ≤0.32、明度压暗，
// 只作背景晕染；任何失败（CORS/解码/单色图）静默保持中性暖灰。

const DEFAULTS = {
  '--detail-tint': 'rgba(120, 110, 92, 0.22)',
  '--detail-glow': 'rgba(120, 110, 92, 0.16)',
}

let token = 0

export const prefersReducedMotion = () =>
  typeof window !== 'undefined' &&
  window.matchMedia?.('(prefers-reduced-motion: reduce)').matches

export function resetAccent() {
  token++
  const root = document.documentElement
  for (const [k, v] of Object.entries(DEFAULTS)) root.style.setProperty(k, v)
}

function rgbToHsl(r, g, b) {
  r /= 255; g /= 255; b /= 255
  const max = Math.max(r, g, b), min = Math.min(r, g, b)
  const l = (max + min) / 2
  if (max === min) return [0, 0, l]
  const d = max - min
  const s = l > 0.5 ? d / (2 - max - min) : d / (max + min)
  let h
  if (max === r) h = ((g - b) / d + (g < b ? 6 : 0))
  else if (max === g) h = (b - r) / d + 2
  else h = (r - g) / d + 4
  return [h * 60, s, l]
}

function hslToRgb(h, s, l) {
  h = ((h % 360) + 360) % 360 / 360
  const q = l < 0.5 ? l * (1 + s) : l + s - l * s
  const p = 2 * l - q
  const f = (t) => {
    if (t < 0) t += 1
    if (t > 1) t -= 1
    if (t < 1 / 6) return p + (q - p) * 6 * t
    if (t < 1 / 2) return q
    if (t < 2 / 3) return p + (q - p) * (2 / 3 - t) * 6
    return p
  }
  return [Math.round(f(h + 1 / 3) * 255), Math.round(f(h) * 255), Math.round(f(h - 1 / 3) * 255)]
}

// 名称保留 applyAccentFromImage 以免动调用方签名；语义已改为详情氛围。
export function applyAccentFromImage(url) {
  if (!url) { resetAccent(); return }
  const mine = ++token
  const img = new Image()
  img.crossOrigin = 'anonymous'
  img.onload = () => {
    if (mine !== token) return
    try {
      const W = 48, H = 48
      const canvas = document.createElement('canvas')
      canvas.width = W; canvas.height = H
      const ctx = canvas.getContext('2d', { willReadFrequently: true })
      ctx.drawImage(img, 0, 0, W, H)
      const data = ctx.getImageData(0, 0, W, H).data
      let r = 0, g = 0, b = 0, wSum = 0
      for (let i = 0; i < data.length; i += 4) {
        const [, s, l] = rgbToHsl(data[i], data[i + 1], data[i + 2])
        if (s < 0.18 || l < 0.1 || l > 0.88) continue
        const w = s * (1 - Math.abs(l - 0.5)) * (0.45 + l)
        r += data[i] * w; g += data[i + 1] * w; b += data[i + 2] * w; wSum += w
      }
      if (!wSum) { if (mine === token) resetAccent(); return }
      r = Math.round(r / wSum); g = Math.round(g / wSum); b = Math.round(b / wSum)
      const [h, s] = rgbToHsl(r, g, b)
      // 降饱和：饱和度封顶 0.32、明度 0.42，只作氛围晕染不抢文字对比
      const sat = Math.min(Math.max(s * 0.55, 0.14), 0.32)
      const [ar, ag, ab] = hslToRgb(h, sat, 0.42)
      const root = document.documentElement
      root.style.setProperty('--detail-tint', `rgba(${ar}, ${ag}, ${ab}, 0.20)`)
      root.style.setProperty('--detail-glow', `rgba(${ar}, ${ag}, ${ab}, 0.13)`)
    } catch {
      if (mine === token) resetAccent()
    }
  }
  img.onerror = () => { if (mine === token) resetAccent() }
  img.src = url
}
