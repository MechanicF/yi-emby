// 弹幕 ASS 生成（0.6.2）：DOM 弹幕被 mpv 原生子窗口盖住（airspace），
// 改生成 ASS 字幕轨注入 mpv secondary-sid，画面内渲染，设置真生效。
// 轨道分配：滚动弹幕按车道空闲时间排，顶/底固定 4 秒。

const W = 1920
const H = 1080

function assTime(sec) {
  sec = Math.max(0, sec)
  const h = Math.floor(sec / 3600)
  const m = Math.floor((sec % 3600) / 60)
  const s = Math.floor(sec % 60)
  const cs = Math.floor((sec - Math.floor(sec)) * 100)
  return `${h}:${String(m).padStart(2, '0')}:${String(s).padStart(2, '0')}.${String(cs).padStart(2, '0')}`
}

function assColor(hex, opacity) {
  const m = /^#?([0-9a-f]{6})$/i.exec(String(hex || ''))
  const n = m ? parseInt(m[1], 16) : 0xffffff
  const r = (n >> 16) & 255
  const g = (n >> 8) & 255
  const b = n & 255
  const a = Math.round((1 - Math.min(1, Math.max(0, opacity))) * 255)
  const h2 = (v) => v.toString(16).padStart(2, '0').toUpperCase()
  return `&H${h2(a)}${h2(b)}${h2(g)}${h2(r)}`
}

const escText = (t) => String(t || '')
  .replace(/\s+/g, ' ')
  .replace(/\\/g, '＼')
  .replace(/\{/g, '｛').replace(/\}/g, '｝')
  .slice(0, 120)

// 粗估文本宽：全角≈字号，半角≈字号*0.55
function textWidth(text, fontSize) {
  let w = 0
  for (const ch of text) w += ch.charCodeAt(0) > 0x2e7f ? fontSize : fontSize * 0.55
  return Math.max(fontSize, w)
}

export function buildDanmuAss(comments, settings) {
  const fontSize = Math.round((settings.fontSize || 22) * 1.7)
  const lineH = Math.round(fontSize * (settings.lineHeight || 1.3))
  // 0.6.4 密度收敛：车道上限 18->12、覆盖高度 85%->60%，
  // 高密度集不再糊满屏；字号 22*1.7=37px@1080 与主流弹幕占比一致，维持。
  const lanes = Math.max(4, Math.min(12, Math.floor((H * 0.6) / lineH)))
  const speed = settings.speed || 1
  const laneFree = new Array(lanes).fill(0) // 滚动车道可进时间
  const topFree = new Array(Math.min(6, lanes)).fill(0)
  const bottomFree = new Array(Math.min(6, lanes)).fill(0)
  const lines = []

  const pickLane = (free, t, occupyUntil) => {
    let best = 0
    for (let i = 0; i < free.length; i++) if (free[i] < free[best]) best = i
    if (free[best] > t + 0.5) return -1 // 全满且要等太久，丢弃防堆叠
    free[best] = occupyUntil
    return best
  }

  // 去重（0.6.7）：关联源同文本近时间重复只留一条，防堆墙
  const seen = new Set()
  const sorted = [...comments].sort((a, b) => a.time_sec - b.time_sec)
  for (const c of sorted) {
    const key = `${Math.floor(c.time_sec / 1.5)}|${String(c.text || '').replace(/\s+/g, '')}`
    if (seen.has(key)) continue
    seen.add(key)
    const text = escText(c.text)
    if (!text) continue
    const t = c.time_sec
    const color = assColor(
      settings.forceOverride ? settings.color : (typeof c.color === 'string' ? c.color : `#${(Number(c.color) & 0xffffff).toString(16).padStart(6, '0')}`),
      settings.opacity ?? 0.85,
    )
    const mode = settings.style === 'top' ? 5 : settings.style === 'bottom' ? 4 : c.mode
    if (mode === 5 || mode === 4) {
      const dur = 4
      const free = mode === 5 ? topFree : bottomFree
      const lane = pickLane(free, t, t + dur)
      if (lane < 0) continue
      const y = mode === 5 ? 12 + lane * lineH : H - 12 - (lane + 1) * lineH
      lines.push(`Dialogue: 0,${assTime(t)},${assTime(t + dur)},Danmu,,0,0,0,,{\\an8\\pos(${W / 2},${y})\\c${color}}${text}`)
    } else {
      const tw = textWidth(text, fontSize)
      const dur = Math.max(4, Math.min(16, (W + tw) / (260 * speed)))
      // 车道占用到弹幕尾部完全进入画面
      const lane = pickLane(laneFree, t, t + dur * (tw / (W + tw)) + 0.15)
      if (lane < 0) continue
      const y = 12 + lane * lineH
      lines.push(`Dialogue: 0,${assTime(t)},${assTime(t + dur)},Danmu,,0,0,0,,{\\an7\\move(${W},${y},${-Math.round(tw)},${y})\\c${color}}${text}`)
    }
  }

  return `[Script Info]
Title: YiEmby Danmu
ScriptType: v4.00+
PlayResX: ${W}
PlayResY: ${H}
WrapStyle: 2
ScaledBorderAndShadow: yes

[V4+ Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding
Style: Danmu,${settings.font || 'Microsoft YaHei UI'},${fontSize},&H00FFFFFF,&H00FFFFFF,&H90000000,&H00000000,-1,0,0,0,100,100,0,0,1,2,0,7,0,0,0,1

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
${lines.join('\n')}
`
}
