// 弹幕 ASS 生成（0.6.2 起，0.6.17 密度治理）：DOM 弹幕被 mpv 原生
// 子窗口盖住（airspace），改生成 ASS 字幕轨注入 mpv secondary-sid，
// 画面内渲染，设置真生效。
//
// 0.6.17 密度治理（真机开场打卡爆发糊满上半屏）：
// 旧版 12 车道覆盖 60% 高、车道尾部一进画面就复用（吞吐约 10 条/秒、
// 每条停留 8 秒多），爆发时同屏可堆到几十上百条；pickLane 还允许
// free<=t+0.5 时提前分配但不延迟 start，同车道尾部重叠。
// 新版四道闸：
//  1) 车道上限 8、覆盖高度 <=42%，不再糊满上半屏；
//  2) 同屏并发硬上限（滚动 = 车道数*3，默认 24；顶/底各 <=6）；
//  3) 令牌桶均匀抽稀：爆发时按固定速率放行，保留下来的弹幕在时间上
//     均匀分布（不是只留开头一坨、后面全空），稀疏时段不误杀；
//  4) 车道严格复用：上一条尾部进画面且留出间距后才进下一条，
//     恒定速度保证同车道永不追尾重叠；稀疏时轮换车道不全挤顶行。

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

const escText = (t) => [...String(t || '')
  .replace(/\s+/g, ' ')
  .replace(/\\/g, '＼')
  .replace(/\{/g, '｛').replace(/\}/g, '｝')]
  .slice(0, 120).join('') // 按码点截断，不拆 emoji 代理对

// 粗估文本宽：全角≈字号，半角≈字号*0.55，再乘 1.1 安全系数——
// ASS 粗体实际渲染比估算宽，不留余量同车道尾部会视觉重叠
// （0.6.17 NC 真 mpv 截图实锤一处）。
function textWidth(text, fontSize) {
  let w = 0
  for (const ch of text) w += ch.codePointAt(0) > 0x2e7f ? fontSize : fontSize * 0.55
  return Math.max(fontSize, w * 1.1)
}

// 令牌桶：capacity 允许的瞬时小爆发，refill 每秒放行数。
// 爆发输入下放行时刻被摊匀到整个爆发时段，保留时间分布。
function tokenBucket(capacity, refillPerSec) {
  let tokens = capacity
  let last = null
  return {
    tryTake(t) {
      if (last == null) last = t
      tokens = Math.min(capacity, tokens + Math.max(0, t - last) * refillPerSec)
      last = Math.max(last, t)
      if (tokens < 1) return false
      tokens -= 1
      return true
    },
  }
}

export function buildDanmuAss(comments, settings) {
  // 设置值防御钳制（DS P2/P3）：UI 已钳 12-48/0.5-2.5，这里再兜底，
  // 非法值不生成负时长/NaN 车道的坏 ASS
  const rawFont = Number(settings.fontSize)
  const fontSize = Math.round(Math.min(64, Math.max(8, Number.isFinite(rawFont) && rawFont > 0 ? rawFont : 22)) * 1.7)
  const rawLineH = Number(settings.lineHeight)
  const lineH = Math.round(fontSize * Math.min(2.5, Math.max(1, Number.isFinite(rawLineH) && rawLineH > 0 ? rawLineH : 1.3)))
  // 车道：上限 8、覆盖 <=42% 高（默认字号 37px/行高 48px -> 8 车道
  // 占 384px≈36%）；字号调大时车道自动减少，覆盖不超标。
  const lanes = Math.max(1, Math.min(8, Math.floor((H * 0.42) / lineH)))
  const fixedLanes = Math.max(1, Math.min(6, lanes))
  const rawSpeed = Number(settings.speed)
  const speed = Math.min(4, Math.max(0.25, Number.isFinite(rawSpeed) && rawSpeed > 0 ? rawSpeed : 1))
  const velocity = 260 * speed // px/s，恒定速度：同车道永不追尾
  const gapPx = Math.max(60, fontSize * 2) // 同车道前后间距
  // 同屏并发硬上限：滚动默认 24（8 车道*3），顶/底各 = fixedLanes
  const maxScroll = Math.max(12, Math.min(24, lanes * 3))
  const maxGlobal = maxScroll + fixedLanes * 2
  // 放行速率与停留时长匹配：典型弹幕停留 (W+520)/velocity 秒，
  // refill = 上限/停留，保证稳态同屏贴着上限但不超。
  const scrollBucket = tokenBucket(6, (maxScroll * velocity) / (W + 520))
  const fixedDur = 4
  const topBucket = tokenBucket(3, fixedLanes / fixedDur)
  const bottomBucket = tokenBucket(3, fixedLanes / fixedDur)

  // 车道状态：free=可进下一条的时刻（尾部进画面+间距），lastStart 轮换用
  const scrollLanes = Array.from({ length: lanes }, () => ({ free: 0, lastStart: -Infinity }))
  const topLanes = Array.from({ length: fixedLanes }, () => ({ free: 0, lastStart: -Infinity }))
  const bottomLanes = Array.from({ length: fixedLanes }, () => ({ free: 0, lastStart: -Infinity }))
  // 在屏结束时刻表（并发计数；输入已按时间排序，表长 <= 上限量级）
  let scrollEnds = []
  let fixedEnds = []
  const lines = []

  // 严格选道：free<=t 才可用（旧版 free<=t+0.5 提前分配致尾部重叠）；
  // 可用车道里挑最久没用的，稀疏时弹幕均匀分布各行不全挤第一行。
  const pickLane = (laneArr, t) => {
    let best = -1
    for (let i = 0; i < laneArr.length; i++) {
      if (laneArr[i].free > t) continue
      if (best < 0 || laneArr[i].lastStart < laneArr[best].lastStart) best = i
    }
    return best
  }

  // 去重（0.6.7）：关联源同文本近时间重复只留一条，防堆墙
  const seen = new Set()
  const sorted = [...comments].sort((a, b) => a.time_sec - b.time_sec)
  for (const c of sorted) {
    if (!Number.isFinite(c.time_sec)) continue
    const key = `${Math.floor(c.time_sec / 1.5)}|${String(c.text || '').replace(/\s+/g, '')}`
    if (seen.has(key)) continue
    seen.add(key)
    const text = escText(c.text)
    if (!text) continue
    const t = Math.max(0, c.time_sec)
    const color = assColor(
      settings.forceOverride ? settings.color : (typeof c.color === 'string' ? c.color : `#${(Number(c.color) & 0xffffff).toString(16).padStart(6, '0')}`),
      settings.opacity ?? 0.85,
    )
    const mode = settings.style === 'top' ? 5 : settings.style === 'bottom' ? 4 : c.mode
    scrollEnds = scrollEnds.filter((e) => e > t)
    fixedEnds = fixedEnds.filter((e) => e > t)
    if (mode === 5 || mode === 4) {
      const laneArr = mode === 5 ? topLanes : bottomLanes
      const bucket = mode === 5 ? topBucket : bottomBucket
      if (fixedEnds.length >= fixedLanes * 2) continue
      if (scrollEnds.length + fixedEnds.length >= maxGlobal) continue
      const lane = pickLane(laneArr, t)
      if (lane < 0) continue
      if (!bucket.tryTake(t)) continue
      laneArr[lane].free = t + fixedDur
      laneArr[lane].lastStart = t
      fixedEnds.push(t + fixedDur)
      // 防遮挡：底部弹幕抬到字幕安全区（底部 14%）之上，不压字幕
      const bottomBase = settings.antiOcclusion === false ? H - 12 : Math.round(H * 0.86)
      const y = Math.max(0, Math.min(H - lineH, mode === 5 ? 12 + lane * lineH : bottomBase - (lane + 1) * lineH))
      lines.push(`Dialogue: 0,${assTime(t)},${assTime(t + fixedDur)},Danmu,,0,0,0,,{\\an8\\pos(${W / 2},${y})\\c${color}}${text}`)
    } else {
      if (scrollEnds.length >= maxScroll) continue
      if (scrollEnds.length + fixedEnds.length >= maxGlobal) continue
      const lane = pickLane(scrollLanes, t)
      if (lane < 0) continue
      if (!scrollBucket.tryTake(t)) continue
      const tw = textWidth(text, fontSize)
      const dur = (W + tw) / velocity
      // 车道占用到尾部完全进画面再加间距；恒速下之后永不重叠
      scrollLanes[lane].free = t + (tw + gapPx) / velocity
      scrollLanes[lane].lastStart = t
      scrollEnds.push(t + dur)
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
