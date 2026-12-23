// 搜索结果聚合（0.6.18）：单集按所属剧集折叠成一张剧集卡。
// 同服同时命中 Series 与多集 Episode 时只留 Series；只有单集命中时
// 用 series_id 合成剧集卡（点开进剧集详情），无 series_id 才退回单集详情。
const norm = (s) => String(s || '').trim().toLowerCase().replace(/[\s·・:：\-_/]+/g, '')

export function seriesKey(item) {
  if (!item) return ''
  if (item.type === 'Series') return item.id ? `id:${item.id}` : `name:${norm(item.name)}`
  if (item.type === 'Episode') {
    if (item.series_id) return `id:${item.series_id}`
    if (item.series_name) return `name:${norm(item.series_name)}`
  }
  return ''
}

function nameKey(item) {
  const name = item?.type === 'Episode' ? item.series_name : item?.name
  return name ? `name:${norm(name)}` : ''
}

export function aggregateSearchItems(items = []) {
  const out = []
  const byKey = new Map()
  const remember = (key, card) => { if (key) byKey.set(key, card) }

  for (const item of items || []) {
    if (!item) continue
    if (item.type === 'Series') {
      const existing = byKey.get(seriesKey(item)) || byKey.get(nameKey(item))
      if (existing) {
        // 单集先到合成卡、真实剧集后到：原位替换，保留命中集数。
        const matched = existing.matched_episode_count || 0
        Object.assign(existing, item, {
          matched_episode_count: matched,
          aggregated_episode: matched > 0,
        })
        remember(seriesKey(item), existing)
        remember(nameKey(item), existing)
        continue
      }
      const card = { ...item, matched_episode_count: 0 }
      out.push(card)
      remember(seriesKey(item), card)
      remember(nameKey(item), card)
      continue
    }
    if (item.type === 'Episode') {
      if (!item.series_id && !item.series_name) { out.push(item); continue }
      const existing = byKey.get(seriesKey(item)) || byKey.get(nameKey(item))
      if (existing) {
        existing.matched_episode_count = (existing.matched_episode_count || 0) + 1
        existing.aggregated_episode = true
        if (item.is_favorite) existing.is_favorite = true
        continue
      }
      const card = {
        ...item,
        id: item.series_id || item.id,
        name: item.series_name || item.name,
        type: 'Series',
        season_number: null,
        episode_number: null,
        episode_count: null,
        progress_pct: null,
        resume_ticks: 0,
        played: false,
        matched_episode_count: 1,
        aggregated_episode: true,
      }
      out.push(card)
      remember(seriesKey(item), card)
      remember(nameKey(item), card)
      continue
    }
    out.push(item)
  }
  return out
}

export function searchDedupeKey(item) {
  if (item?.tmdb_id && item.type !== 'Episode') return `tmdb:${item.tmdb_id}:${item.type || ''}`
  const name = norm(item?.type === 'Episode' ? (item.series_name || item.name) : item?.name)
  const type = item?.type === 'Episode' ? 'Series' : (item?.type || '')
  return `name:${name}:${item?.year || ''}:${type}`
}
