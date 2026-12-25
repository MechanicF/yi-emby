// 弹幕防遮挡 + 缓冲同步（纹理分支，借鉴 NipaPlay 的体验清单，
// 实现为自研）：
//  防遮挡：DOM 弹幕此前无密度治理，爆发时整屏糊墙且车道占满
//    全高、压字幕与控制条。开启后：令牌桶均匀抽稀 + 同屏并发
//    硬上限（与 ASS 路径 0.6.17 同口径）+ 底部字幕安全区 +
//    菜单/队列打开时变淡。wid/ASS 路径底部弹幕抬到字幕区之上。
//  缓冲同步：缓冲/加载/seek/结束时弹幕时钟冻结，恢复时不追赶
//    爆发、不跳变；关掉则只随暂停冻结（旧行为）。

// 是否冻结弹幕时钟。bufferSync 关时 buffering/loading/seeking
// 不冻结；暂停/错误/结束恒冻结（画面不动弹幕还跑必错位）。
export function danmuFrozen({ on, paused, buffering, error, phase, bufferSync, started }) {
  if (!on || paused || error) return true
  if (phase === 'ended' || phase === 'stopping' || phase === 'error') return true
  if (bufferSync === false) return false
  if (buffering) return true
  // 已出首帧/已加载后，phase 迟到停在 loading/idle 不再冻结：
  // 快照链迟到时 phase 可能长时间不翻，弹幕时钟被误冻成
  // 「匹配了但看不见」（beta.3）。真缓冲由 buffering 标志判定。
  if (started && (phase === 'loading' || phase === 'idle')) return false
  return phase === 'buffering' || phase === 'loading' || phase === 'seeking' || phase === 'idle'
}

// 令牌桶（与 danmuAss 同法）：爆发摊匀、稀疏不误杀。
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

// DOM 弹幕抽稀：滚动同屏 <=24、顶/底各 <=6、全局 <=36，
// 同文本近时间去重。style=top/bottom 时全员按固定位计。
// 返回保留列表（不改原数组顺序之外的字段）。
export function thinDanmuForDom(comments, { speed = 1, style = 'scroll' } = {}) {
  const velocity = 144 * Math.min(2.5, Math.max(0.5, Number(speed) || 1)) // px/s，与 PlayerView speed 参数一致
  const scrollDur = 1920 / velocity + 2 // 横穿 + 文本尾巴的粗估停留
  const maxScroll = 24
  const maxFixedEach = 6
  const scrollBucket = tokenBucket(6, maxScroll / scrollDur)
  const topBucket = tokenBucket(3, maxFixedEach / 4)
  const bottomBucket = tokenBucket(3, maxFixedEach / 4)
  let scrollEnds = []
  let topEnds = []
  let bottomEnds = []
  const seen = new Set()
  const kept = []
  const sorted = [...comments].sort((a, b) => a.time_sec - b.time_sec)
  for (const c of sorted) {
    if (!Number.isFinite(c.time_sec) || !c.text) continue
    const key = `${Math.floor(c.time_sec / 1.5)}|${String(c.text).replace(/\s+/g, '')}`
    if (seen.has(key)) continue
    seen.add(key)
    const t = Math.max(0, c.time_sec)
    scrollEnds = scrollEnds.filter((e) => e > t)
    topEnds = topEnds.filter((e) => e > t)
    bottomEnds = bottomEnds.filter((e) => e > t)
    const mode = style === 'top' ? 5 : style === 'bottom' ? 4 : c.mode
    if (mode === 5 || mode === 4) {
      const ends = mode === 5 ? topEnds : bottomEnds
      const bucket = mode === 5 ? topBucket : bottomBucket
      if (ends.length >= maxFixedEach) continue
      if (scrollEnds.length + topEnds.length + bottomEnds.length >= maxScroll + maxFixedEach * 2) continue
      if (!bucket.tryTake(t)) continue
      ends.push(t + 4)
    } else {
      if (scrollEnds.length >= maxScroll) continue
      if (scrollEnds.length + topEnds.length + bottomEnds.length >= maxScroll + maxFixedEach * 2) continue
      if (!scrollBucket.tryTake(t)) continue
      scrollEnds.push(t + scrollDur)
    }
    kept.push(c)
  }
  return kept
}

// 防遮挡时弹幕层安全区：底部留 14% 给字幕+控制条，顶部留 2%
// 给顶栏；关则全屏。返回 CSS inset 分量（百分比字符串）。
export function danmuSafeInset(antiOcclusion) {
  return antiOcclusion
    ? { top: '2%', bottom: '14%' }
    : { top: '0', bottom: '0' }
}
