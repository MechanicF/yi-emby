export function fmtClock(sec) {
  if (!Number.isFinite(sec) || sec < 0) sec = 0
  sec = Math.floor(sec)
  const h = Math.floor(sec / 3600)
  const m = Math.floor((sec % 3600) / 60)
  const s = sec % 60
  const mm = h ? String(m).padStart(2, '0') : String(m)
  return `${h ? h + ':' : ''}${mm}:${String(s).padStart(2, '0')}`
}

export function fmtRuntime(min) {
  if (!min) return ''
  if (min < 60) return `${min} 分钟`
  const h = Math.floor(min / 60)
  const m = min % 60
  return m ? `${h} 小时 ${m} 分` : `${h} 小时`
}

// Emby ticks: 10,000,000 per second.
export const ticksToSec = (t) => (t ? t / 10_000_000 : 0)
export const secToTicks = (s) => Math.round((s || 0) * 10_000_000)

export function episodeLabel(item) {
  if (item?.type !== 'Episode') return ''
  const s = item.season_number != null ? `S${String(item.season_number).padStart(2, '0')}` : ''
  const e = item.episode_number != null ? `E${String(item.episode_number).padStart(2, '0')}` : ''
  return [s, e].filter(Boolean).join('')
}

export function episodeShort(item) {
  if (item?.episode_number != null) return `第 ${item.episode_number} 集`
  return episodeLabel(item)
}

// 「第 18 集 · 一级魔法使考试」；集名本身就是「第 9 集」时不重复
export function epTitle(item) {
  if (!item) return ''
  const short = episodeShort(item)
  if (!short || !item.name || item.name === short) return item.name || short
  return `${short} · ${item.name}`
}

export function displayTitle(item) {
  if (!item) return ''
  if (item.type === 'Episode' && item.series_name) return item.series_name
  return item.name || ''
}

export function displaySubtitle(item) {
  if (!item) return ''
  if (item.type === 'Episode') {
    const ep = episodeLabel(item)
    return [ep, item.name].filter(Boolean).join(' · ')
  }
  const parts = item.matched_episode_count > 0 ? [item.year] : [item.year, item.genres?.[0]]
  if (item.matched_episode_count > 0) parts.push(`命中 ${item.matched_episode_count} 集`)
  if (item.episode_count != null && item.type === 'Series') parts.push(`全 ${item.episode_count} 集`)
  else if (item.child_count != null && item.type === 'CollectionFolder') parts.push(`${item.child_count} 部`)
  return parts.filter(Boolean).join(' · ')
}

// ---- D 版徽标系统：只用真实字段，有才显示，绝不编造 ----
export function resolutionLabel(width, height) {
  const w = width || 0
  const h = height || 0
  if (w >= 3800 || h >= 2000) return '4K'
  if (w >= 2500 || h >= 1400) return '1440P'
  if (w >= 1900 || h >= 1000) return '1080P'
  if (w >= 1200 || h >= 700) return '720P'
  if (w >= 700 || h >= 400) return '480P'
  return ''
}

export function fmtBytes(bytes) {
  if (!bytes || !Number.isFinite(bytes)) return ''
  const gb = bytes / 1024 ** 3
  if (gb >= 1) return `${gb >= 10 ? gb.toFixed(1) : gb.toFixed(2)} GB`
  const mb = bytes / 1024 ** 2
  if (mb >= 1) return `${Math.round(mb)} MB`
  return `${Math.round(bytes / 1024)} KB`
}

// bitrate 契约未注明单位：Emby 原生是 bps；若数值落在 kbps 量级
// （< 200000 且 > 0，例如 38000）按 kbps 解读，避免显示成 0 Mbps。
export function fmtBitrate(bitrate) {
  if (!bitrate || !Number.isFinite(bitrate)) return ''
  const bps = bitrate // Rust DTO 明确输出 bps，不猜 kbps（DS P3-2）
  const mbps = bps / 1_000_000
  if (mbps >= 1) return `${mbps >= 10 ? Math.round(mbps) : mbps.toFixed(1)} Mbps`
  return `${Math.round(bps / 1000)} Kbps`
}

const CODEC_LABELS = {
  hevc: 'HEVC', h265: 'HEVC', h264: 'H.264', avc: 'H.264', av1: 'AV1',
  vp9: 'VP9', mpeg4: 'MPEG-4', vc1: 'VC-1',
}
export const codecLabel = (c) => (c ? CODEC_LABELS[String(c).toLowerCase()] || String(c).toUpperCase() : '')

// MediaSource -> badge list [{label, kind}] kind: res|hdr|codec|plain|accent|gold
// 哈希/随机串文件名没有信息量，详情页不显示；正常片名、发布名保留。
export function isHashFileName(name) {
  const base = String(name || '').trim().split(/[\\/]/).pop() || ''
  const stem = base.replace(/\.[a-z0-9]{2,5}$/i, '')
  if (/^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i.test(stem)) return true
  if (/^[0-9a-f]{16,}$/i.test(stem)) return true
  // 无分隔符的长字母数字混合串（如 9mnkqg5kmn2r）按随机名处理；
  // 带点/空格/中文/连字符的正常发布名不误杀。
  if (stem.length < 12 || !/^[a-z0-9]+$/i.test(stem)) return false
  const digitGroups = (stem.match(/\d+/g) || []).length
  const digitCount = (stem.match(/\d/g) || []).length
  return digitGroups >= 3 || (digitGroups >= 2 && digitCount >= 3 && !/[A-Z]/.test(stem))
}
export const displayFileName = (name) => (name && !isHashFileName(name) ? name : '')

export function sourceBadges(s, { anime4k = '' } = {}) {
  if (!s) return []
  const out = []
  const res = resolutionLabel(s.width, s.height)
  if (res) out.push({ label: s.width && s.height ? `${res} ${s.width}×${s.height}` : res, kind: 'res' })
  if (s.hdr) out.push({ label: s.hdr, kind: 'gold' })
  if (s.video_codec) out.push({ label: codecLabel(s.video_codec), kind: 'codec' })
  if (s.container) out.push({ label: String(s.container).toUpperCase(), kind: 'plain' })
  const br = fmtBitrate(s.bitrate)
  if (br) out.push({ label: br, kind: 'plain' })
  const sz = fmtBytes(s.size_bytes)
  if (sz) out.push({ label: sz, kind: 'plain' })
  if (anime4k) out.push({ label: `Anime4K · ${anime4k}`, kind: 'accent' })
  return out
}

// Item -> badge list（评分/分级/已看/收藏等真实字段）
export function itemBadges(item, { anime4k = '', compact = false } = {}) {
  if (!item) return []
  const out = []
  if (item.rating) out.push({ label: `★ ${Number(item.rating).toFixed(1)}`, kind: 'gold' })
  if (item.official_rating && !compact) out.push({ label: item.official_rating, kind: 'plain' })
  if (item.width || item.height) {
    const res = resolutionLabel(item.width, item.height)
    if (res) out.push({ label: res, kind: 'res' })
  }
  if (anime4k) out.push({ label: `Anime4K · ${anime4k}`, kind: 'accent' })
  return out
}

export function trackLabel(tr, fallback = '轨道') {
  if (!tr) return fallback
  return tr.title || tr.language || `${fallback} ${tr.index}`
}

// ---- 轨道名拆解（详情页资源面板）：名称 + 徽标 ----
// 真实库里音轨名常是超长串（"Original Cantonese DVD NTSC flac stereo"、
// "Commentary by Hong Kong cinema expert … ac3 stereo"），直接当 chip
// 会撑乱面板。拆法：DTO 字段（language/codec/channels/is_external）优先
// 做徽标；名称尾部的编码/声道/制式词也解析成徽标并从名称剥掉，剩余
// 作名称（单行截断 + title tooltip 显示 full 原文）。
const LANG_LABELS = {
  chi: '中文', zho: '中文', cmn: '国语', yue: '粤语', eng: '英语',
  jpn: '日语', kor: '韩语', fre: '法语', fra: '法语', ger: '德语',
  deu: '德语', spa: '西班牙语', rus: '俄语', ita: '意大利语',
  por: '葡萄牙语', tha: '泰语', vie: '越南语', ind: '印尼语',
  ara: '阿拉伯语', hin: '印地语', und: '',
}
export const languageLabel = (code) =>
  (code ? LANG_LABELS[String(code).toLowerCase()] ?? String(code).toUpperCase() : '')

const TRACK_CODEC_LABELS = {
  ac3: 'AC3', eac3: 'E-AC3', 'e-ac3': 'E-AC3', dts: 'DTS',
  'dts-hd': 'DTS-HD', dtshd: 'DTS-HD', truehd: 'TrueHD', atmos: 'Atmos',
  flac: 'FLAC', aac: 'AAC', mp3: 'MP3', opus: 'Opus', pcm: 'PCM',
  vorbis: 'Vorbis', alac: 'ALAC', wav: 'WAV', wma: 'WMA',
  ass: 'ASS', ssa: 'SSA', srt: 'SRT', subrip: 'SRT', vtt: 'VTT',
  pgs: 'PGS', pgssub: 'PGS', hdmv_pgs_subtitle: 'PGS', sup: 'SUP',
  mov_text: 'MOV', dvb_subtitle: 'DVB',
}
export const trackCodecLabel = (c) =>
  (c ? TRACK_CODEC_LABELS[String(c).toLowerCase()] || String(c).toUpperCase() : '')

export function channelsLabel(n) {
  if (!n) return ''
  return { 1: '单声道', 2: '立体声', 6: '5.1', 8: '7.1' }[n] || `${n} 声道`
}

// 名称尾部可剥 token（小写）-> 徽标；null = 只剥不做徽标（来源词等）
const TAIL_TOKENS = {
  ...Object.fromEntries(Object.entries(TRACK_CODEC_LABELS).map(([k, v]) => [k, v])),
  stereo: '立体声', mono: '单声道',
  '5.1': '5.1', '7.1': '7.1', '2.1': '2.1', '2.0': '2.0', '1.0': '1.0',
  ntsc: 'NTSC', pal: 'PAL',
  dvd: null, bluray: null, 'blu-ray': null, bd: null, ma: null,
  web: null, 'web-dl': null, hdtv: null, remux: null,
}
const TAIL_SEPARATORS = new Set(['-', '·', '|', '/', ',', '–', '—'])

function splitTrackTitle(title) {
  const tokens = String(title || '').trim().split(/\s+/).filter(Boolean)
  const badges = []
  while (tokens.length > 1) {
    const raw = tokens[tokens.length - 1]
    if (TAIL_SEPARATORS.has(raw)) { tokens.pop(); continue }
    const key = raw.replace(/^[([【]/, '').replace(/[)\]】]$/, '').toLowerCase()
    if (!(key in TAIL_TOKENS)) break
    tokens.pop()
    const badge = TAIL_TOKENS[key]
    if (badge) badges.unshift(badge)
  }
  const name = tokens.join(' ').replace(/[\s\-·|/]+$/, '').trim()
  return { name, badges }
}

// -> { name, badges:[..最多3], full } full 为原始全名（tooltip 用）
export function trackParts(tr, fallback = '轨道') {
  if (!tr) return { name: fallback, badges: [], full: fallback }
  const rawTitle = (tr.title || '').trim()
  const { name: stripped, badges } = splitTrackTitle(rawTitle)
  const out = []
  const push = (b) => {
    if (!b) return
    const dup = out.some((x) =>
      x.toLowerCase() === b.toLowerCase() ||
      x.toLowerCase().includes(b.toLowerCase()) ||
      b.toLowerCase().includes(x.toLowerCase()))
    if (!dup && out.length < 3) out.push(b)
  }
  badges.forEach(push)
  push(trackCodecLabel(tr.codec))
  push(channelsLabel(tr.channels))
  if (tr.is_external) push('外挂')
  push(languageLabel(tr.language))
  const name = stripped || languageLabel(tr.language) || `${fallback} ${tr.index}`
  return { name, badges: out, full: rawTitle || name }
}

export function trackShort(tr, fallback = '') {
  if (!tr) return fallback
  const t = tr.title || tr.language || ''
  // 「简体中文 ASS」-> 简中；「日语 5.1」-> 日语；English -> EN（仅缩写已知词）
  if (/简/.test(t)) return '简中'
  if (/繁/.test(t)) return '繁中'
  if (/日/.test(t)) return '日语'
  if (/国语|普通话|华语/.test(t)) return '国语'
  if (/english/i.test(t)) return 'EN'
  return t.split(/[\s·]/)[0] || fallback
}

// premiere_date / upcoming 时间标签（真实日期计算）
export function fmtPremiere(iso) {
  if (!iso) return ''
  const d = new Date(iso)
  if (Number.isNaN(d.getTime())) return ''
  return `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, '0')}-${String(d.getDate()).padStart(2, '0')}`
}

export function fmtUpcoming(iso) {
  if (!iso) return ''
  const d = new Date(iso)
  if (Number.isNaN(d.getTime())) return ''
  const now = new Date()
  const day = (x) => new Date(x.getFullYear(), x.getMonth(), x.getDate()).getTime()
  const diff = Math.round((day(d) - day(now)) / 86_400_000)
  const hm = `${String(d.getHours()).padStart(2, '0')}:${String(d.getMinutes()).padStart(2, '0')}`
  const hasTime = d.getHours() || d.getMinutes()
  if (diff === 0) return hasTime ? `今晚 ${hm}` : '今天'
  if (diff === 1) return hasTime ? `明天 ${hm}` : '明天'
  if (diff === 2) return hasTime ? `后天 ${hm}` : '后天'
  if (diff > 2 && diff < 7) return `周${'日一二三四五六'[d.getDay()]}${hasTime ? ' ' + hm : ''}`
  return `${d.getMonth() + 1}月${d.getDate()}日${hasTime ? ' ' + hm : ''}`
}

export function remainingLabel(item) {
  if (!item?.runtime_min || item.progress_pct == null) return ''
  const left = Math.round(item.runtime_min * (1 - Math.min(100, item.progress_pct) / 100))
  return left > 0 ? `剩余 ${left} 分钟` : ''
}

// 官方 v4 预设：模式 A/B/C、二级 A+A/B+B/C+A × Fast/HQ（0.5.5）
// 界面全中文（0.6.2）：字母仅作小字辅助，内部 id 不变
export const ANIME4K_OPTIONS = [
  { v: 'off', label: '关闭', desc: '原始画面' },
  { v: 'a-fast', label: '通用修复 · 快速', desc: '多数动画，性能优先（A）' },
  { v: 'a-hq', label: '通用修复 · 高质量', desc: '多数动画，画质优先（A）' },
  { v: 'b-fast', label: '柔和修复 · 快速', desc: '720p / 柔和线条（B）' },
  { v: 'b-hq', label: '柔和修复 · 高质量', desc: '720p / 柔和线条，高画质（B）' },
  { v: 'c-fast', label: '降噪超分 · 快速', desc: '低清先降噪再超分（C）' },
  { v: 'c-hq', label: '降噪超分 · 高质量', desc: '低清降噪超分，高画质（C）' },
  { v: 'aa-fast', label: '双段强修复 · 快速', desc: '连跑两遍，感知最强（A+A）' },
  { v: 'aa-hq', label: '双段强修复 · 高质量', desc: '连跑两遍，极吃显卡（A+A）' },
  { v: 'bb-fast', label: '双段柔和 · 快速', desc: '双段柔和修复（B+B）' },
  { v: 'bb-hq', label: '双段柔和 · 高质量', desc: '双段柔和修复，极吃显卡（B+B）' },
  { v: 'ca-fast', label: '降噪修复 · 快速', desc: '先降噪再修复（C+A）' },
  { v: 'ca-hq', label: '降噪修复 · 高质量', desc: '降噪 + 修复，高画质（C+A）' },
]
export const normalizeAnime4k = (v) =>
  v === 'fast' ? 'a-fast' : v === 'hq' ? 'a-hq' : v
export const anime4kLabelOf = (v) =>
  v === 'auto' ? '自动'
    : ANIME4K_OPTIONS.find((a) => a.v === normalizeAnime4k(v))?.label || v || ''


// ---- 0.3.0：简介垃圾前缀清洗 + 缺图占位色相 ----
// 真实库简介常带采集站前缀（"vl-152689 # 感谢 Zn存档服 提供存储。…"、
// "感谢XXX提供…"、纯编号/链接行）。只剥开头一段，不动正文。
export function cleanOverview(text) {
  if (!text) return ''
  let s = String(text).trim()
  // 编号 + # + 致谢句（到第一个句号）
  s = s.replace(/^[A-Za-z]{1,6}[-_]?\d{3,}\s*[#＃:：]?\s*[^。！？\n]{0,60}?(?:感谢|提供|存档|来源|转自|转载)[^。！？\n]{0,40}?[。！？]\s*/, '')
  // 纯致谢/来源前缀句
  s = s.replace(/^(?:感谢|鸣谢|来源|转自|转载自|提供者?)[^。！？\n]{0,50}?[。！？]\s*/, '')
  // 开头编号/代码行
  s = s.replace(/^[A-Za-z]{1,6}[-_]?\d{3,}\s*[#＃:：|｜]\s*/, '')
  return s.trim()
}

// 缺图占位低饱和渐变色相：片名哈希确定性取值，同一部片颜色稳定。
// 色相避开高饱和荧光区，CSS 里再压饱和/明度。
export function placeholderHue(title) {
  const s = String(title || '壹Emby')
  let h = 0
  for (let i = 0; i < s.length; i++) h = (h * 31 + s.charCodeAt(i)) >>> 0
  return h % 360
}
