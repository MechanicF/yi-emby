// DuckLog 续播校准（0.6.19）：DuckLog 已看记录为校准源。
// 规则：不回退已看、不覆盖 Emby 服务端进度，只校准本地续播
// 定位与显示；无记录时完全沿用 Emby 的目标集。

export function watchedKey(season, episode) {
  return `${season}:${episode}`
}

export function watchedSet(watched) {
  const set = new Set()
  for (const pair of watched || []) {
    if (Array.isArray(pair) && pair.length >= 2) set.add(watchedKey(pair[0], pair[1]))
  }
  return set
}

export function isDuckWatched(ep, set) {
  if (!ep || !set?.size) return false
  return set.has(watchedKey(ep.season_number, ep.episode_number))
}

export function fmtSeasonEpisode(season, episode) {
  const s = String(season ?? 0).padStart(2, '0')
  const e = String(episode ?? 0).padStart(2, '0')
  return `S${s}E${e}`
}

// episodes: 当前季集列表（顺序即播放顺序）；watched: [[season,episode],...]
// 返回 { target, embyTarget, duckNext, ahead, allWatched, lastWatched }
export function calibrateMainTarget(episodes, watched) {
  const eps = episodes || []
  const set = watchedSet(watched)
  const embyTarget =
    eps.find((e) => e.progress_pct != null && e.progress_pct < 95) ||
    eps.find((e) => !e.played) ||
    eps[0] ||
    null
  if (!eps.length || !set.size) {
    return { target: embyTarget, embyTarget, duckNext: null, ahead: false, allWatched: false, lastWatched: null }
  }
  const seasonWatched = eps.filter((e) => isDuckWatched(e, set))
  const lastWatched = [...(watched || [])]
    .filter((p) => Array.isArray(p))
    .sort((a, b) => a[0] - b[0] || a[1] - b[1])
    .at(-1) || null
  if (!seasonWatched.length) {
    return { target: embyTarget, embyTarget, duckNext: null, ahead: false, allWatched: false, lastWatched }
  }
  // 下一集从本季已看最后一集之后找，记录有空洞时不倒退回未看的旧集（DS P2）
  const lastInSeason = seasonWatched.at(-1)
  const duckNext = lastInSeason
    ? eps.slice(eps.indexOf(lastInSeason) + 1).find((e) => !isDuckWatched(e, set)) || null
    : eps.find((e) => !isDuckWatched(e, set)) || null
  const embyIdx = embyTarget ? eps.indexOf(embyTarget) : -1
  if (!duckNext) {
    // 本季 DuckLog 已看完：Emby 还停在本季就是不一致。
    // 目标退回第一集供重看（文案明示已看完），不假装续播中间集。
    const ahead = !!embyTarget && isDuckWatched(embyTarget, set)
    return {
      target: ahead ? eps[0] : embyTarget,
      embyTarget, duckNext: null, ahead, allWatched: true, lastWatched,
    }
  }
  const duckIdx = eps.indexOf(duckNext)
  // DuckLog 领先：Emby 目标集已被 DuckLog 标记看完，或下一集在 Emby 目标之后。
  // Emby 更靠前（目标集未被 DuckLog 看完且在 duckNext 之后）则不回退。
  const ahead = duckIdx > embyIdx || (embyTarget != null && isDuckWatched(embyTarget, set))
  return {
    target: ahead ? duckNext : embyTarget,
    embyTarget, duckNext, ahead, allWatched: false, lastWatched,
  }
}

export function calibrationNote(cal) {
  if (!cal?.ahead || !cal.lastWatched) return ''
  const [s, e] = cal.lastWatched
  const seen = `DuckLog 已看到 ${fmtSeasonEpisode(s, e)}`
  if (cal.allWatched) return `${seen}，本季已看完`
  if (cal.duckNext) {
    return `${seen}，已定位到下一集 ${fmtSeasonEpisode(cal.duckNext.season_number, cal.duckNext.episode_number)}`
  }
  return seen
}

export function resumeCalibrationNote(c) {
  if (!c?.ahead) return ''
  const seen = `DuckLog 已看到 ${fmtSeasonEpisode(c.watched_season, c.watched_episode)}`
  if (c.next_season != null && c.next_episode != null) {
    return `${seen} · 下一集 ${fmtSeasonEpisode(c.next_season, c.next_episode)}`
  }
  return `${seen} · 点开定位下一集`
}
