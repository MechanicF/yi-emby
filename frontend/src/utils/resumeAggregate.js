// 继续观看多服聚合纯逻辑（beta.4）：去重 + 跨服封面补齐 + 排序。
// 匹配键：电影/剧集 TMDB id 精确优先，无则规范化标题+类型+年份；
// 单集的 tmdb_id 是单集自身编号（非剧集），故单集按剧名+年份匹配，
// 避免同剧不同集在两台服上对不上、或不同剧误并。
// 去重保留最近播放一条（同刻比季集/进度靠前者）；保留条目缺
// cover/backdrop 时从被去重的同资源条目借图（只借 URL，条目所属
// 服务器不变，点击仍进保留条目所在服）。未去重的单条也用聚合
// 已拉到的全部条目互补找图，不额外发全服搜索。

export function normalizeResumeTitle(s) {
  return String(s || '')
    .normalize('NFKC')
    .toLowerCase()
    .replace(/[^\p{L}\p{N}]+/gu, '')
}

export function resumeKey(item) {
  if (!item) return ''
  const year = item.year ?? ''
  if (item.type === 'Episode') {
    // series_name 缺失时集名常是「第1集」类通用名，跨剧误并风险高
    // （Kimi 二审 P2）：宁可不去重，按本服条目独立保留。
    const title = normalizeResumeTitle(item.series_name)
    return title ? `ep:${title}:${year}` : `id:${item.server_id || ''}:${item.id}`
  }
  if (item.tmdb_id) return `tmdb:${item.type || ''}:${item.tmdb_id}`
  const title = normalizeResumeTitle(item.name)
  return title
    ? `title:${item.type || ''}:${title}:${year}`
    : `id:${item.server_id || ''}:${item.id}`
}

function recency(item) {
  const t = Date.parse(item?.last_played_date || '')
  return Number.isNaN(t) ? 0 : t
}

// 谁更值得保留：最近播放优先；同刻单集比季集靠后者，再比进度。
function better(a, b) {
  if (recency(a) !== recency(b)) return recency(a) > recency(b) ? a : b
  const ea = (a.season_number || 0) * 10000 + (a.episode_number || 0)
  const eb = (b.season_number || 0) * 10000 + (b.episode_number || 0)
  if (ea !== eb) return ea > eb ? a : b
  return (a.progress_pct || 0) >= (b.progress_pct || 0) ? a : b
}

// 从同资源候选里借缺失的 cover/backdrop（封面优先顺序不变，
// 剧照 poster 不借——借来的也必须是封面/背景）。
function borrowImages(kept, candidates) {
  const out = { ...kept }
  for (const c of candidates) {
    if (!out.cover_url && c.cover_url) out.cover_url = c.cover_url
    if (!out.backdrop_url && c.backdrop_url) out.backdrop_url = c.backdrop_url
    if (out.cover_url && out.backdrop_url) break
  }
  return out
}

function titleKeyOf(item) {
  const title = normalizeResumeTitle(item.name)
  return title ? `title:${item.type || ''}:${title}:${item.year ?? ''}` : ''
}

export function dedupeResume(items, cap = 60) {
  const list = (items || []).filter((it) => it?.id)
  // 一服有 TMDB、一服无 TMDB 的同电影也要并组（Kimi 二审 P2）：
  // 先登记 tmdb 条目的标题键，无 tmdb 条目命中标题键时并入 tmdb 组。
  const titleToTmdb = new Map()
  for (const it of list) {
    if (it.type !== 'Episode' && it.tmdb_id) {
      const tk = titleKeyOf(it)
      if (tk) titleToTmdb.set(tk, resumeKey(it))
    }
  }
  const groups = new Map()
  for (const it of list) {
    let key = resumeKey(it)
    if (it.type !== 'Episode' && !it.tmdb_id) {
      key = titleToTmdb.get(titleKeyOf(it)) || key
    }
    if (!groups.has(key)) groups.set(key, [])
    groups.get(key).push(it)
  }
  const out = []
  for (const group of groups.values()) {
    let kept = group[0]
    for (const it of group.slice(1)) kept = better(kept, it)
    // 借图候选按最近播放排，先借最新那台服的图
    const donors = group
      .filter((it) => it !== kept)
      .sort((a, b) => recency(b) - recency(a))
    out.push(borrowImages(kept, donors))
  }
  out.sort((a, b) => recency(b) - recency(a))
  return out.slice(0, cap)
}

// DuckLog 校准标注的键：聚合下同 id 跨服不串。
export function calibrationKey(serverId, itemId) {
  return `${serverId || ''}:${itemId || ''}`
}
