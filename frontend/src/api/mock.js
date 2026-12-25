// Browser/mock backend: same shapes as CONTRACT.md + 0.2.0 补充契约,
// fully offline. 0.3.0 起按真数据形态 mock（E/F/G 原型同批）：
// emos-NEPNEP、默认/电影/电视分类、继续观看 30 部、大量缺图卡、
// 长标题、种鬼长音轨名与垃圾简介前缀。海报为本地低饱和 SVG。

const delay = (ms = 120) => new Promise((r) => setTimeout(r, ms))
const clone = (v) => JSON.parse(JSON.stringify(v))

function svgURI(w, h, hue, hue2, title, sub, { showTitle = true } = {}) {
  const esc = (s) => String(s).replace(/&/g, '&amp;').replace(/</g, '&lt;')
  const wide = w > h
  // Deterministic pseudo-stars from hue so each cover differs a little.
  let seed = hue * 7 + hue2 * 13 + w
  const rnd = () => { seed = (seed * 9301 + 49297) % 233280; return seed / 233280 }
  const stars = Array.from({ length: 26 }, () =>
    `<circle cx="${(rnd() * w).toFixed(0)}" cy="${(rnd() * h * 0.55).toFixed(0)}" r="${(1 + rnd() * 1.8).toFixed(1)}" fill="rgba(255,255,255,${(0.25 + rnd() * 0.6).toFixed(2)})"/>`).join('')
  const moonR = Math.min(w, h) * 0.17
  const titleFs = wide ? 44 : 40
  const text = showTitle ? `
<text x="${wide ? 44 : 30}" y="${h - (sub ? 74 : 40)}" font-size="${titleFs}" font-weight="800" fill="rgba(255,255,255,.96)" font-family="sans-serif" letter-spacing="2">${esc(title)}</text>
${sub ? `<text x="${wide ? 46 : 32}" y="${h - 36}" font-size="21" fill="rgba(255,255,255,.68)" font-family="sans-serif" letter-spacing="4">${esc(sub)}</text>` : ''}` : ''
  const svg = `<svg xmlns="http://www.w3.org/2000/svg" width="${w}" height="${h}" viewBox="0 0 ${w} ${h}">
<defs><linearGradient id="g" x1="0" y1="0" x2="0" y2="1">
<stop offset="0" stop-color="hsl(${hue},26%,30%)"/><stop offset=".55" stop-color="hsl(${hue2},24%,19%)"/><stop offset="1" stop-color="hsl(${hue2},22%,10%)"/>
</linearGradient><radialGradient id="r" cx=".78" cy=".18" r=".9">
<stop offset="0" stop-color="hsla(${hue},40%,62%,.45)"/><stop offset="1" stop-color="hsla(${hue},92%,76%,0)"/>
</radialGradient><linearGradient id="shade" x1="0" y1="0" x2="0" y2="1">
<stop offset=".55" stop-color="rgba(0,0,0,0)"/><stop offset="1" stop-color="rgba(0,0,0,.55)"/>
</linearGradient></defs>
<rect width="100%" height="100%" fill="url(#g)"/><rect width="100%" height="100%" fill="url(#r)"/>
${stars}
<circle cx="${w * 0.8}" cy="${h * 0.24}" r="${moonR * 1.55}" fill="none" stroke="rgba(255,255,255,.22)" stroke-width="2"/>
<circle cx="${w * 0.8}" cy="${h * 0.24}" r="${moonR}" fill="hsla(${hue},34%,80%,.9)"/>
<polygon points="0,${h} ${w * 0.34},${h * 0.42} ${w * 0.62},${h}" fill="hsla(${hue2},24%,14%,.9)"/>
<polygon points="${w * 0.3},${h} ${w * 0.68},${h * 0.34} ${w},${h * 0.78} ${w},${h}" fill="hsla(${hue2},22%,9%,.95)"/>
<rect width="100%" height="100%" fill="url(#shade)"/>
${text}
</svg>`
  return `data:image/svg+xml;charset=utf-8,${encodeURIComponent(svg)}`
}

// [name, type, year, genres, rating, runtime, isAnime, childCount, critic(0-100), official]
const NAMES = [
  ['葬送的芙莉莲', 'Series', 2023, ['动画', '奇幻'], 9.1, 24, true, 28, 91, 'TV-14'],
  ['沙丘2', 'Movie', 2024, ['科幻', '冒险'], 8.6, 166, false, null, 79, 'PG-13'],
  ['繁花', 'Series', 2023, ['剧情'], 8.7, 45, false, 30, 88, 'TV-14'],
  ['咒术回战', 'Series', 2023, ['动画', '动作'], 8.8, 23, true, 47, 86, 'TV-MA'],
  ['奥本海默', 'Movie', 2023, ['剧情', '历史'], 8.4, 180, false, null, 88, 'R'],
  ['三体', 'Series', 2023, ['科幻', '剧情'], 8.5, 45, false, 30, 84, 'TV-14'],
  ['铃芽之旅', 'Movie', 2022, ['动画', '奇幻'], 7.9, 122, true, null, 77, 'PG'],
  ['漫长的季节', 'Series', 2023, ['悬疑', '剧情'], 9.0, 50, false, 12, 93, 'TV-MA'],
  ['蜘蛛侠：纵横宇宙', 'Movie', 2023, ['动画', '动作'], 8.7, 140, true, null, 86, 'PG'],
  ['狂飙', 'Series', 2023, ['犯罪', '剧情'], 8.6, 46, false, 39, 85, 'TV-MA'],
  ['银河护卫队3', 'Movie', 2023, ['科幻', '喜剧'], 8.2, 150, false, null, 64, 'PG-13'],
  ['间谍过家家', 'Series', 2022, ['动画', '喜剧'], 8.6, 24, true, 37, 82, 'TV-PG'],
  ['流浪地球2', 'Movie', 2023, ['科幻', '灾难'], 8.3, 173, false, null, 81, 'PG-13'],
  ['黑暗荣耀', 'Series', 2022, ['剧情', '悬疑'], 8.5, 55, false, 16, 80, 'TV-MA'],
  ['灌篮高手', 'Movie', 2022, ['动画', '运动'], 8.9, 124, true, null, 89, 'PG'],
  ['山海情', 'Series', 2021, ['剧情'], 9.2, 45, false, 23, 92, 'TV-PG'],
  ['阿凡达：水之道', 'Movie', 2022, ['科幻', '冒险'], 7.6, 192, false, null, 67, 'PG-13'],
  ['鬼灭之刃 锻刀村篇', 'Series', 2023, ['动画', '动作'], 8.4, 24, true, 11, 83, 'TV-MA'],
  ['消失的她', 'Movie', 2023, ['悬疑', '犯罪'], 7.2, 122, false, null, 58, 'PG-13'],
  ['人世间', 'Series', 2022, ['剧情', '家庭'], 8.8, 50, false, 58, 87, 'TV-PG'],
  ['封神第一部', 'Movie', 2023, ['奇幻', '动作'], 7.8, 148, false, null, 74, 'PG-13'],
  ['进击的巨人 最终季', 'Series', 2023, ['动画', '剧情'], 9.3, 24, true, 30, 94, 'TV-MA'],
  ['长安三万里', 'Movie', 2023, ['动画', '历史'], 8.0, 168, true, null, 78, 'PG'],
  ['隐秘的角落', 'Series', 2020, ['悬疑', '犯罪'], 8.9, 45, false, 12, 90, 'TV-MA'],
  ['星际穿越', 'Movie', 2014, ['科幻', '剧情'], 9.4, 169, false, null, 74, 'PG-13'],
  ['药屋少女的呢喃', 'Series', 2023, ['动画', '悬疑'], 8.7, 23, true, 24, 85, 'TV-14'],
  ['东邪西毒', 'Movie', 1994, ['剧情', '武侠'], 8.6, 93, false, null, 82, 'R'],
  // ---- 0.3.0 真数据形态（E 原型同批）----
  ['种鬼', 'Movie', 1983, ['恐怖'], null, 89, false, null, null, null],
  ['火场追凶', 'Series', 2025, ['悬疑', '犯罪'], 7.8, 45, false, 24, null, null],
  ['哈利·波特与魔法石', 'Movie', 2001, ['奇幻', '冒险'], 8.2, 152, false, null, 64, 'PG'],
  ['维多利亚的秘密2026时装秀特别节目', 'Series', 2026, ['综艺'], null, 58, false, 1, null, null],
  ['聊斋艳谭之五通神', 'Movie', 1990, ['恐怖', '奇幻'], 7.4, 92, false, null, null, null],
  ['邪', 'Movie', 1980, ['恐怖'], 7.9, 95, false, null, null, null],
  ['一个非常非常长的电影标题用来验证卡片两行截断与悬停提示是否正常工作', 'Movie', 2024, ['剧情'], 6.9, 118, false, null, null, null],
  ['无海报的纪录片', 'Movie', 2022, ['纪录'], 8.1, 76, false, null, null, null],
  ['深夜食堂：东京故事', 'Series', 2016, ['剧情'], 8.4, 25, false, 10, null, null],
]
const FAVORITE_IDX = new Set([0, 14, 21, 7, 1, 11])
const PLAYED_IDX = new Set([6, 10, 18, 24])

const NO_IMAGE = new Set(['种鬼', '哈利·波特与魔法石', '聊斋艳谭之五通神', '无海报的纪录片', '维多利亚的秘密2026时装秀特别节目'])
const NO_BACKDROP = new Set([...NO_IMAGE, '火场追凶', '邪'])
const items = NAMES.map(([name, type, year, genres, rating, runtime, isAnime, childCount, critic, official], i) => {
  const hue = i === 0 ? 172 : (i * 47 + 18) % 360
  const hue2 = (hue + 26) % 360
  // 继续观看凑满 30 部真形态：绝大多数条目带进度
  const progress = name === '种鬼' ? 52 : (i % 7 === 6 ? null : 9 + (i * 13) % 82)
  return {
    id: name === '种鬼' ? 'mock-zhonggui' : `mock-${i + 1}`, name, type, year, genres, rating,
    runtime_min: runtime, is_anime: isAnime, tmdb_id: name === '种鬼' ? 40070 : 100000 + i,
    overview: name === '种鬼'
      ? 'vl-152689 # 感谢 Zn存档服 提供存储。周通（高飞饰）是一名出租车司机，整日开着的士游荡在城市的大街小巷之中。周通和妻子朱爱玲（玄智慧饰）结婚多年，然而朱爱玲却背叛了周通，有了新欢……'
      : i === 0
        ? '勇者一行人击败魔王之后，精灵魔法使芙莉莲踏上漫长的旅途。在与人类短暂相遇的岁月里，她开始理解「心」与告别的意义。'
        : `《${name}》的简介（演示数据）：一段关于命运、选择与成长的故事，在光影之间缓缓展开。人物在时代的洪流里寻找自己的位置，每一次抉择都通向未知的远方。`,
    poster_url: NO_IMAGE.has(name) ? null : svgURI(400, 600, hue, hue2, name, `${year} · ${genres[0]}`),
    cover_url: NO_IMAGE.has(name) ? null : svgURI(400, 600, hue, hue2, name, `${year} · ${genres[0]}`),
    backdrop_url: NO_BACKDROP.has(name) ? null : svgURI(1280, 720, hue, hue2, name, '', { showTitle: false }),
    logo_url: null,
    progress_pct: progress,
    resume_ticks: progress != null ? Math.round(runtime * 60 * (progress / 100)) * 10_000_000 : 0,
    series_name: null, season_number: null, episode_number: null,
    // 0.2.0 ItemDto 新增
    is_favorite: FAVORITE_IDX.has(i),
    played: PLAYED_IDX.has(i),
    child_count: type === 'Series' ? 1 : childCount,
    episode_count: type === 'Series' ? childCount : null,
    critic_rating: critic,
    official_rating: official,
    collection_type: null,
    premiere_date: `${year}-${String((i % 12) + 1).padStart(2, '0')}-${String((i % 27) + 1).padStart(2, '0')}T00:00:00.0000000Z`,
    _hue: hue,
  }
})

const views = [
  { id: 'view-default', name: '默认', collection_type: null, child_count: 128 },
  { id: 'view-movie', name: '电影', collection_type: 'movies', child_count: 86 },
  { id: 'view-tv', name: '电视', collection_type: 'tvshows', child_count: 42 },
  { id: 'view-playlist', name: '播放列表', collection_type: 'playlists', child_count: 12 },
  { id: 'view-anime', name: '动漫', collection_type: 'tvshows', child_count: 2317 },
  { id: 'view-4k', name: '4K 专区', collection_type: 'movies', child_count: 1068 },
].map((v, i) => ({
  ...v, type: 'CollectionFolder', year: null, overview: '', rating: null, runtime_min: null,
  poster_url: svgURI(640, 360, (i * 61 + 160) % 360, (i * 61 + 205) % 360, v.name, '', { showTitle: false }),
  cover_url: svgURI(640, 360, (i * 61 + 160) % 360, (i * 61 + 205) % 360, v.name, '', { showTitle: false }),
  backdrop_url: null, logo_url: null, progress_pct: null, resume_ticks: 0,
  series_name: null, season_number: null, episode_number: null, tmdb_id: null,
  genres: [], is_anime: false,
  is_favorite: false, played: false, critic_rating: null, official_rating: null,
  premiere_date: null,
}))

let servers = [
  { id: 'srv-1', name: 'emos-NEPNEP', custom_name: null, display_name: 'emos-NEPNEP', server_name: 'emos-NEPNEP', address: 'https://video.1e.lol', username: 'nepnep', active: true },
  { id: 'srv-2', name: '家里 NAS', custom_name: '家里 NAS', display_name: '家里 NAS', server_name: 'SimonNAS', address: 'http://192.168.1.10:8096', username: 'simon', active: false },
]
const mockDisplayName = (srv) => srv?.custom_name || srv?.server_name || (() => { try { return new URL(srv.address).hostname } catch { return 'Emby 服务器' } })()
export const DEFAULT_HOME_LAYOUT = JSON.stringify([
  { id: 'resume', visible: true },
  { id: 'favorites', visible: true },
  { id: 'bento', visible: true },
  { id: 'latest', visible: true },
  { id: 'libraries', visible: true },
])
let settings = {
  anime4k_default: 'fast',
  cache_mb: 512,
  ducklog_client_id: '1b8d2b871123b5fbdf2bfea3003bb42ff9f7de36e0d3dc13',
  ducklog_logged_in: true,
  ducklog_username: 'Simon',
  home_layout: DEFAULT_HOME_LAYOUT,
  danmu_enabled: true,
  danmu_api_url: '',
  danmu_opacity: 0.85,
  danmu_font_size: 22,
  danmu_speed: 1,
  proxy_enabled: false,
  proxy_url: '',
  screenshot_dir: '',
  anime4k_restore: true,
  anime4k_enhance: false,
  proxy_mode: 'system', ignore_ssl: false,
  hwdec: 'auto', gpu_adapter: '', sdr_to_hdr: false, playback_engine: 'texture', hdr_output: true,
  sub_style: 'outline', sub_font: 'Microsoft YaHei UI', sub_color: '#FFFFFF',
  sub2_style: 'outline', sub2_font: 'Microsoft YaHei UI', sub2_color: '#FFE9A8',
  danmu_style: 'scroll', danmu_font: 'Microsoft YaHei UI', danmu_color: '#FFFFFF',
  danmu_force_override: false, danmu_line_height: 1.3,
  danmu_anti_occlusion: true, danmu_buffer_sync: true,
  image_cache_mb: 512, image_cache_refresh_days: 7,
  play_cache_keep: false, play_cache_dir: '', tmdb_api_key: '',
  library_virtual: true, list_animation: true,
}

function pub(item) { const { _hue, ...rest } = item; return clone(rest) }

const FRIEREN_EP_NAMES = {
  16: '长寿的友人', 17: '现在才开始了解', 18: '一级魔法使考试',
  19: '认真思考的理由', 20: '必要的杀戮', 21: '魔法的日常',
}

function episodesFor(series, seasonNum) {
  const total = seasonNum === 1 && series.episode_count ? series.episode_count : 8 + (seasonNum * 3) % 6
  const count = Math.min(total, 30)
  const isFrieren = series.id === 'mock-1' && seasonNum === 1
  return Array.from({ length: count }, (_, i) => {
    const epNo = i + 1
    // 芙莉莲：前 17 集已看，第 18 集看到 62%（D 版示意）；其余剧：第 3 集在看
    const played = isFrieren ? epNo <= 17 : i < 2
    const progress = isFrieren ? (epNo === 18 ? 62 : null) : (i === 2 ? 46 : null)
    return {
      id: `${series.id}-s${seasonNum}e${epNo}`,
      name: (isFrieren && FRIEREN_EP_NAMES[epNo]) || `第 ${epNo} 集`,
      type: 'Episode', year: series.year,
      overview: `${series.name} 第 ${seasonNum} 季第 ${epNo} 集（演示数据）。故事继续推进，新的线索浮出水面。`,
      poster_url: i % 4 === 2 ? null : svgURI(640, 360, (series._hue + i * 11) % 360, (series._hue + 48) % 360, series.name, '', { showTitle: false }),
      cover_url: series.poster_url,
      backdrop_url: i % 4 === 2 ? null : series.backdrop_url, logo_url: null,
      rating: series.rating, runtime_min: series.runtime_min,
      progress_pct: progress,
      resume_ticks: progress != null ? Math.round(series.runtime_min * 60 * (progress / 100)) * 10_000_000 : 0,
      series_name: series.name, series_id: series.id, season_number: seasonNum, episode_number: epNo,
      tmdb_id: series.tmdb_id, genres: series.genres, is_anime: series.is_anime,
      is_favorite: false, played, child_count: null, episode_count: null,
      critic_rating: series.critic_rating, official_rating: series.official_rating,
      collection_type: null,
      premiere_date: new Date(Date.now() - (count - epNo) * 7 * 86_400_000).toISOString(),
    }
  })
}

function mediaSources(item) {
  const epTag = item.type === 'Episode'
    ? `.S${String(item.season_number).padStart(2, '0')}E${String(item.episode_number).padStart(2, '0')}` : ''
  const slug = item.type === 'Episode' && item.series_name === '葬送的芙莉莲' ? 'Frieren' : 'YiEmby.Demo'
  // 真人电影用真实库常见的超长轨道名（港片原盘风），验证资源面板截断/徽标
  const animeTracks = {
    audio_tracks: [
      { index: 1, language: 'jpn', title: '日语 5.1', codec: 'aac', channels: 6 },
      { index: 2, language: 'chi', title: '国语配音', codec: 'aac', channels: 2 },
      { index: 3, language: 'eng', title: 'English', codec: 'ac3', channels: 6 },
    ],
    subtitle_tracks: [
      { index: 4, language: 'chi', title: '简体中文 ASS', codec: 'ass', is_external: true },
      { index: 5, language: 'eng', title: 'English', codec: 'srt', is_external: false },
      { index: 6, language: 'chi', title: '繁体中文', codec: 'ass', is_external: true },
    ],
  }
  const liveTracks = {
    audio_tracks: [
      { index: 1, language: 'yue', title: 'Original Cantonese DVD NTSC flac stereo', codec: 'flac', channels: 2 },
      { index: 2, language: 'eng', title: 'VO den904 ac3 stereo', codec: 'ac3', channels: 2 },
      { index: 3, language: 'eng', title: 'Commentary by Hong Kong cinema expert Frank Djeng ac3 stereo', codec: 'ac3', channels: 2 },
      { index: 4, language: 'cmn', title: '国语配音 Mandarin Dub DTS-HD MA 5.1', codec: 'dts', channels: 6 },
      { index: 5, language: 'eng', title: 'English Dubbed Version for International Release eac3 5.1', codec: 'eac3', channels: 6 },
    ],
    subtitle_tracks: [
      { index: 6, language: 'chi', title: '简体中文 Simplified Chinese ASS', codec: 'ass', is_external: true },
      { index: 7, language: 'chi', title: '繁體中文 Traditional Chinese (Hong Kong) SRT', codec: 'srt', is_external: true },
      { index: 8, language: 'eng', title: 'English Subtitles Translated from Cantonese Dialogue srt', codec: 'srt', is_external: false },
      { index: 9, language: 'chi', title: '简英双语 Bilingual Chinese English Commentary Subtitles ass', codec: 'ass', is_external: true },
    ],
  }
  const mk = (id, name, w, h, hdr, codec, container, sizeGb, mbps) => ({
    id, name, container, video_codec: codec, width: w, height: h, hdr,
    file_name: item.is_anime
      ? `${slug}${epTag}.${h}p.WEB-DL.${codec.toUpperCase()}${hdr ? '.' + hdr.replace(/\s/g, '') : ''}.${container}`
      : `Ashes.of.Time.1994.${h}p.BluRay.REMUX.${codec.toUpperCase()}.DTS-HD.MA.5.1-OurBits.${container}`,
    size_bytes: Math.round(sizeGb * 1024 ** 3),
    bitrate: Math.round(mbps * 1_000_000),
    ...(item.is_anime ? animeTracks : liveTracks),
  })
  if (item.name === '种鬼') {
    return [{
      id: 'ms-zhonggui', name: '默认版本', container: 'mkv', video_codec: 'hevc',
      width: 1920, height: 1080, hdr: null, file_name: '9mnkqg5kmn2r.mkv',
      size_bytes: Math.round(6.32 * 1024 ** 3), bitrate: 10_000_000,
      audio_tracks: [
        { index: 1, language: 'eng', title: 'VO den904 ac3 stereo', codec: 'ac3', channels: 2 },
        { index: 2, language: 'yue', title: 'Original Cantonese DVD NTSC flac stereo', codec: 'flac', channels: 2 },
        { index: 3, language: 'eng', title: 'Commentary by Hong Kong cinema expert Frank Djeng ac3 stereo', codec: 'ac3', channels: 2 },
      ],
      subtitle_tracks: [
        { index: 4, language: 'rus', title: 'Russian by E-Ball (subrip)', codec: 'srt', is_external: true },
        { index: 5, language: 'eng', title: 'English Full (subrip)', codec: 'srt', is_external: true },
        { index: 6, language: 'chi', title: '简体中文 Simplified Chinese ASS', codec: 'ass', is_external: true },
      ],
    }]
  }
  return item.is_anime
    ? [mk('ms-1', '2160p HEVC HDR10', 3840, 2160, 'HDR10', 'hevc', 'mkv', 12.4, 38),
       mk('ms-2', '1080p HEVC 10bit', 1920, 1080, null, 'hevc', 'mkv', 3.1, 12)]
    : [mk('ms-1', '4K HDR10 杜比视界', 3840, 2160, 'HDR10', 'hevc', 'mkv', 48.6, 62),
       mk('ms-2', '1080p 蓝光原盘', 1920, 1080, null, 'h264', 'mkv', 18.2, 24)]
}

function chaptersFor(item) {
  if (item.name === '种鬼') {
    return [
      { name: '开场 · 出租车夜话', start_sec: 0, marker_type: null, image_url: null },
      { name: '妻子出轨', start_sec: 1122, marker_type: null, image_url: null },
      { name: '降头仪式', start_sec: 2783, marker_type: null, image_url: null },
      { name: '反噬', start_sec: 4325, marker_type: null, image_url: null },
    ]
  }
  const dur = (item.runtime_min || 24) * 60
  const hue = item._hue ?? 172
  const img = (label, off) => svgURI(640, 360, (hue + off) % 360, (hue + 48 + off) % 360, label, '', { showTitle: false })
  return [
    { name: '片头', start_sec: 32, marker_type: 'IntroStart', image_url: img('片头', 0) },
    { name: '正片开始', start_sec: 107, marker_type: 'IntroEnd', image_url: img('正片', 30) },
    { name: '中段', start_sec: Math.round(dur * 0.45), marker_type: null, image_url: img('中段', 70) },
    { name: '高潮', start_sec: Math.round(dur * 0.78), marker_type: null, image_url: img('高潮', 120) },
    { name: '片尾', start_sec: Math.max(0, dur - 92), marker_type: 'CreditsStart', image_url: img('片尾', 170) },
  ]
}

// Trickplay tiles 演示：5×2 网格图，模板含字面 {index}，替换后仍是合法
// data URI（{index} 出现在 SVG 文本里），前端 background-position 切格。
function trickplayFor(item) {
  const hue = item._hue ?? 172
  const cellW = 320, cellH = 180, cols = 5, rows = 2
  const cells = Array.from({ length: cols * rows }, (_, i) => {
    const x = (i % cols) * cellW, y = Math.floor(i / cols) * cellH
    const hh = (hue + i * 14) % 360
    return `<g transform="translate(${x},${y})"><rect width="${cellW}" height="${cellH}" fill="hsl(${hh},55%,26%)"/>` +
      `<circle cx="${cellW * 0.8}" cy="${cellH * 0.26}" r="26" fill="hsla(${hh},85%,86%,.9)"/>` +
      `<polygon points="0,${cellH} ${cellW * 0.4},${cellH * 0.45} ${cellW * 0.7},${cellH}" fill="hsla(${hh},55%,13%,.9)"/>` +
      `<polygon points="${cellW * 0.35},${cellH} ${cellW * 0.72},${cellH * 0.38} ${cellW},${cellH}" fill="hsla(${hh},60%,9%,.95)"/></g>`
  }).join('')
  const svg = `<svg xmlns="http://www.w3.org/2000/svg" width="${cellW * cols}" height="${cellH * rows}">${cells}` +
    `<text x="18" y="34" font-size="24" fill="rgba(255,255,255,.85)" font-family="sans-serif">sheet {index}</text></svg>`
  const template = `data:image/svg+xml;charset=utf-8,${encodeURIComponent(svg).replace('%7Bindex%7D', '{index}')}`
  const dur = (item.runtime_min || 24) * 60
  return {
    kind: 'tiles', width: cellW, height: cellH,
    tile_width: cols, tile_height: rows,
    thumbnail_count: Math.max(10, Math.floor(dur / 10)),
    interval_ms: 10_000,
    tile_url_template: template,
    bif_url: null,
  }
}

function upcomingList() {
  const mk = (seriesIdx, epNo, hoursFromNow, epName) => {
    const s = items[seriesIdx]
    const d = new Date(Date.now() + hoursFromNow * 3600_000)
    return {
      id: `${s.id}-s1e${epNo}`, name: epName || `第 ${epNo} 集`, type: 'Episode',
      year: s.year, overview: '', poster_url: svgURI(640, 360, s._hue, (s._hue + 48) % 360, s.name, '', { showTitle: false }),
      backdrop_url: s.backdrop_url, logo_url: null, rating: s.rating,
      runtime_min: s.runtime_min, progress_pct: null, resume_ticks: 0,
      series_name: s.name, series_id: s.id, season_number: 1, episode_number: epNo,
      tmdb_id: s.tmdb_id, genres: s.genres, is_anime: s.is_anime,
      is_favorite: s.is_favorite, played: false, child_count: null, episode_count: null,
      critic_rating: s.critic_rating, official_rating: s.official_rating,
      collection_type: null, premiere_date: d.toISOString(),
    }
  }
  const tonight = new Date(); tonight.setHours(23, 0, 0, 0)
  const toTonight = Math.max(1, (tonight - Date.now()) / 3600_000)
  return [
    mk(0, 19, toTonight, '认真思考的理由'),
    mk(3, 10, toTonight + 26),
    mk(11, 13, toTonight + 50),
    mk(25, 9, toTonight + 74),
  ]
}

function findItem(id) {
  const direct = items.find((i) => i.id === id) || views.find((i) => i.id === id)
  if (direct) return direct
  const m = /^(.+)-s(\d+)e(\d+)$/.exec(id || '')
  if (m) {
    const series = items.find((i) => i.id === m[1])
    if (series) return episodesFor(series, Number(m[2]))[Number(m[3]) - 1]
  }
  return null
}

// ---- mock player: fake progress so the player UI is demoable ----
const listeners = { 'player-state': new Set(), 'player-ended': new Set(), 'player-error': new Set(), 'update-progress': new Set(), 'window-state': new Set(), 'player-pointer-activity': new Set() }
let player = null
let timer = null
let mockGen = 0
let mockUpdateCancelled = false
let mockSeq = 0

function emit(name, payload) { listeners[name]?.forEach((fn) => fn({ payload })) }
const mockRectCalls = []
// QA 注入钩子（仅 mock 模式存在，Electron/Tauri 不走 mock）：
// 验收脚本借此注入 window-state / player-pointer-activity 事件并
// 读取 set_video_rect 调用计数，证明强制重贴绕过去重。
let mockIpcStuck = false
if (typeof window !== 'undefined') {
  window.__yiMock = {
    emit, rectCalls: mockRectCalls,
    // 0.6.24 QA：模拟 mpv IPC 卡死（命令接受但状态永不翻转），
    // 验暂停看门狗自动重建；play() 时自动解除（新会话）。
    setIpcStuck: (v) => { mockIpcStuck = !!v },
    killPlayer: () => { stopMockPlayer(); emit('player-error', { message: '播放内核异常退出，已停止播放（日志见数据目录 yiemby.log）' }) },
  }
}
function emitState() {
  if (!player) return
  // 0.4.0 速率徽标演示数据：2-3 MB/s 波动 + 30-60s 缓冲
  const t = Date.now() / 1000
  emit('player-state', {
    position_sec: player.position, duration_sec: player.duration,
    paused: player.paused, volume: player.volume, speed: player.speed,
    audio_track: player.audio, subtitle_track: player.subtitle,
    secondary_subtitle_track: player.secondary, buffering: false, loaded: true,
    phase: player.paused ? 'paused' : 'playing', seq: ++mockSeq,
    generation: mockGen, eof: false, seeking: false, start_sec: 0,
    cache_speed_bps: Math.round((2.4 + Math.sin(t / 3) * 0.7 + Math.random() * 0.3) * 1048576),
    buffer_sec: Math.round(45 + Math.sin(t / 7) * 12),
  })
}
function startTimer() {
  stopTimer()
  timer = setInterval(() => {
    if (!player || player.paused) return
    player.position += player.speed
    if (player.position >= player.duration) {
      player.position = player.duration
      emitState()
      const id = player.itemId
      stopMockPlayer()
      emit('player-ended', { item_id: id })
      return
    }
    emitState()
  }, 1000)
}
function stopTimer() { if (timer) { clearInterval(timer); timer = null } }
function stopMockPlayer() { stopTimer(); player = null }

export const mock = {
  isMock: true,
  async on(name, handler) {
    listeners[name]?.add(handler)
    return () => listeners[name]?.delete(handler)
  },
  async list_servers() { await delay(); return clone(servers) },
  async add_server({ name, address, username }) {
    await delay(350)
    if (!/^https?:\/\//i.test(address || '')) throw new Error('服务器地址需以 http:// 或 https:// 开头')
    const host = (() => { try { return new URL(address).hostname } catch { return 'Emby 服务器' } })()
    const custom = String(name || '').trim() && !/^https?:\/\//i.test(name.trim()) ? name.trim() : null
    const srv = { id: `srv-${Date.now()}`, name: custom || host, custom_name: custom, display_name: custom || host, server_name: host, address, username, active: servers.length === 0 }
    servers.push(srv)
    return clone(srv)
  },
  async remove_server({ id }) {
    await delay()
    const wasActive = servers.find((s) => s.id === id)?.active
    servers = servers.filter((s) => s.id !== id)
    if (wasActive && servers[0]) servers[0].active = true
  },
  async set_active_server({ id }) {
    await delay()
    servers.forEach((s) => { s.active = s.id === id })
  },
  async rename_server({ id, name }) {
    await delay()
    const srv = servers.find((s) => s.id === id)
    if (!srv) throw new Error('服务器不存在')
    const trimmed = String(name || '').trim()
    if (/^https?:\/\//i.test(trimmed)) throw new Error('显示名不能填网址，填个好认的名字就行')
    srv.custom_name = trimmed || null
    srv.display_name = mockDisplayName(srv)
    srv.name = srv.display_name
    return clone(srv)
  },
  async get_home() {
    await delay(180)
    const zhonggui = items.find((i) => i.id === 'mock-zhonggui')
    const resumePool = items.filter((i) => i.progress_pct != null && !['mock-1', 'mock-4', 'mock-zhonggui'].includes(i.id))
    const ep = episodesFor(items[0], 1)[17] // 芙莉莲 E18 在看
    const jjk = episodesFor(items[3], 1)[2]
    const latestNames = ['种鬼', '火场追凶', '哈利·波特与魔法石', '维多利亚的秘密2026时装秀特别节目',
      '葬送的芙莉莲', '聊斋艳谭之五通神', '邪', '星际穿越', '沙丘2', '繁花',
      '一个非常非常长的电影标题用来验证卡片两行截断与悬停提示是否正常工作', '无海报的纪录片', '咒术回战', '奥本海默']
    const latest = latestNames.map((n) => items.find((i) => i.name === n)).filter(Boolean)
    // 双服切服验收：第二台服内容顺序/来源不同，同 id 跨服复用场景
    const act = servers.find((s) => s.active)
    const tag = (list) => list.map((i) => ({ ...i, server_id: act?.id }))
    if (act?.id === 'srv-2') latest.reverse()
    return {
      views: views.map((v) => ({ ...pub(v), server_id: act?.id })),
      // 真形态：继续观看 30 部（种鬼打头，含缺图/长标题）
      resume: tag([pub(zhonggui), ep, jjk, ...resumePool.map(pub)].slice(0, 30)),
      latest: tag(latest.map(pub)),
      favorites: tag(items.filter((i) => i.is_favorite).map(pub)),
      upcoming: upcomingList(),
      warnings: [],
    }
  },
  async get_items({ parent_id, start = 0, limit = 60, sort = 'name' }) {
    await delay(160)
    let pool = items
    if (parent_id === 'view-movie') pool = items.filter((i) => i.type === 'Movie')
    else if (parent_id === 'view-tv') pool = items.filter((i) => i.type === 'Series')
    else if (parent_id === 'view-default') pool = items
    pool = [...pool]
    if (sort === 'year') pool.sort((a, b) => b.year - a.year)
    else if (sort === 'rating') pool.sort((a, b) => b.rating - a.rating)
    else if (sort === 'date') pool.reverse()
    else pool.sort((a, b) => a.name.localeCompare(b.name, 'zh'))
    return { items: pool.slice(start, start + limit).map(pub), total: pool.length }
  },
  async search_items({ query }) {
    await delay(160)
    const q = (query || '').trim().toLowerCase()
    if (!q) return []
    return items.filter((i) => i.name.toLowerCase().includes(q) || i.genres.join('').includes(q)).map(pub)
  },
  async search_server({ server_id, query }) {
    await delay(server_id === 'srv-emos' ? 160 : 420)
    const q = (query || '').trim().toLowerCase()
    if (!q) return []
    const srv = servers.find((x) => x.id === server_id)
    const matched = items.filter((i) => i.name.toLowerCase().includes(q))
    const out = matched.map((i) => ({ ...pub(i), server_id, server_name: mockDisplayName(srv) }))
    // 验收单集折叠：剧集命中时同服再回 3 集单集，前端应只留一张剧集卡。
    for (const s of matched.filter((i) => i.type === 'Series')) {
      for (let ep = 1; ep <= 3; ep++) out.push({
        ...pub(s), id: `${s.id}-search-e${ep}`, name: `第 ${ep} 集`, type: 'Episode',
        series_name: s.name, series_id: s.id, season_number: 1, episode_number: ep,
        episode_count: null, server_id, server_name: mockDisplayName(srv),
      })
    }
    return out
  },
  async get_home_all() {
    const h = await this.get_home()
    const tag = (list) => list.map((i, idx) => ({ ...i,
      server_id: servers[idx % servers.length]?.id,
      server_name: mockDisplayName(servers[idx % servers.length]) }))
    return { ...h, views: tag(h.views), active_views: h.views,
      resume: tag(h.resume), latest: tag(h.latest),
      favorites: tag(h.favorites), upcoming: tag(h.upcoming) }
  },
  async get_resume_all() {
    await delay(200)
    // beta.4 聚合验收样本：双服同剧/同电影去重、缺图跨服借封面、
    // 三类封面形态（有 backdrop / 有剧照无 backdrop / 无剧照）。
    const [s1, s2] = servers
    const frieren = items[0]; const jjk = items[3]
    const dune = items.find((i) => i.name === '沙丘2')
    const fanhua = items.find((i) => i.name === '繁花')
    const manchang = items.find((i) => i.name === '漫长的季节')
    const zhonggui = items.find((i) => i.id === 'mock-zhonggui')
    const now = Date.now()
    const at = (h) => new Date(now - h * 3600e3).toISOString()
    const tag = (it, srv, h, extra = {}) => ({
      ...it, server_id: srv.id, server_name: mockDisplayName(srv),
      last_played_date: at(h), ...extra,
    })
    const epFrieren18 = episodesFor(frieren, 1)[17] // 有剧照+backdrop+封面
    const epFrieren17 = episodesFor(frieren, 1)[16]
    const epJjk = episodesFor(jjk, 1)[2] // i%4==2：无剧照无 backdrop，只有封面
    const epFanhua = { ...episodesFor(fanhua, 1)[2], backdrop_url: null,
      poster_url: svgURI(640, 360, 20, 68, fanhua.name, '', { showTitle: false }) } // 有剧照无 backdrop
    const epManchang = { ...episodesFor(manchang, 1)[2], poster_url: null, backdrop_url: null } // 无剧照
    const pool = items.filter((i) => i.progress_pct != null &&
      !['mock-1', 'mock-4', 'mock-zhonggui', dune.id, fanhua.id, manchang.id].includes(i.id))
    return {
      items: [
        tag(epFrieren18, s1, 1),
        // 同剧另一服更旧进度：应被去重掉
        tag(epFrieren17, s2, 30, { cover_url: null, backdrop_url: null }),
        tag(epFanhua, s1, 2),
        // 同电影另一服更新但缺图：保留它并从旧条目借封面/backdrop
        tag(pub(dune), s2, 3, { cover_url: null, backdrop_url: null, poster_url: null }),
        tag(pub(dune), s1, 40),
        tag(epJjk, s2, 4),
        tag(epManchang, s2, 5),
        tag(pub(zhonggui), s1, 6),
        ...pool.slice(0, 14).map((i, idx) => tag(pub(i), idx % 3 === 2 ? s2 : s1, 7 + idx)),
      ],
      warnings: ['旧 NAS 加载失败，已跳过'],
    }
  },
  async tmdb_trending() { return [] },
  async cache_stats() { return { metadata_bytes: 184320, image_bytes: 52428800, danmu_bytes: 2097152, play_bytes: 314572800, screenshot_bytes: 7340032 } },
  async clear_cache() { await delay(120); return 1048576 },
  async get_detail({ item_id }) {
    await delay(180)
    const item = findItem(item_id)
    if (!item) throw new Error('条目不存在')
    const base = item._hue != null ? pub(item) : clone(item)
    const isZhonggui = item.name === '种鬼'
    const castNames = isZhonggui
      ? ['高飞', '玄智慧', '王莱', '桂治洪']
      : ['种崎敦美', '市之濑加那', '小林千晃', '冈本信彦', '东地宏树', '上田燿司', '胡歌', '马伊琍']
    const roles = isZhonggui
      ? ['周通', '朱爱玲', '主演', '导演']
      : ['芙莉莲', '菲伦', '修塔尔克', '辛美尔', '海塔', '艾泽', '主演', '主演']
    return {
      ...base,
      cast: castNames.map((name, i) => ({
        name, role: roles[i],
        poster_url: isZhonggui ? null : svgURI(300, 300, ((item._hue ?? 172) + i * 36) % 360, ((item._hue ?? 172) + 60 + i * 36) % 360, name.slice(0, 2), ''),
      })),
      head_poster_url: base.poster_url || base.backdrop_url,
      media_sources: item.type === 'Series' ? [] : mediaSources(base),
      chapters: chaptersFor(base),
      trickplay: trickplayFor(base),
    }
  },
  async get_other_versions({ name, series_name, item_type, year, tmdb_id, season_number, episode_number }) {
    await delay(500)
    // 空壳过滤演示：对方服只有空壳条目时后端已过滤，前端不显示版本行
    if (location.hash.includes('empty-shell')) return { versions: [], failed: [] }
    const act = servers.find((s) => s.active)
    const other = servers.find((s) => !s.active)
    if (!other) return { versions: [], failed: [] }
    const item = items.find((i) => i.name === (item_type === 'Episode' ? series_name : name))
    if (!item) return { versions: [], failed: [] }
    const srcItem = item_type === 'Movie' ? item : { ...item, type: 'Episode', series_name: item.name, season_number: season_number ?? 1, episode_number: episode_number ?? 1 }
    return {
      versions: [{
        server_id: other.id, server_name: mockDisplayName(other),
        item_id: item.id, name: item.name, type: item.type, year: item.year,
        match_kind: tmdb_id && item.tmdb_id === tmdb_id ? 'tmdb' : 'title',
        season_number: season_number ?? null, episode_number: episode_number ?? null,
        resume_ticks: Math.round(1800 * 10_000_000), progress_pct: 42, played: false, sync_item_id: item.id,
        sources: mediaSources(srcItem).slice(0, 1).map((s) => ({ ...s, id: 'ms-other', width: 1920, height: 1080, hdr: null, size_bytes: Math.round(8.4 * 1024 ** 3), bitrate: 16_000_000 })),
        source_error: false,
      }],
      failed: [],
    }
  },
  async get_ducklog_watched({ tmdb_id, item_id }) {
    await delay(120)
    // 演示不一致场景：芙莉莲 Emby 停在 S01E18，DuckLog 已看到 S01E20
    const frieren = items.find((i) => i.id === 'mock-1')
    if (frieren && (tmdb_id === frieren.tmdb_id || String(item_id || '').startsWith('mock-1'))) {
      const watched = Array.from({ length: 20 }, (_, i) => [1, i + 1])
      return { tmdb_id: frieren.tmdb_id, watched, watched_count: 20, last_season: 1, last_episode: 20 }
    }
    return null
  },
  async calibrate_resume({ items: list }) {
    await delay(120)
    return (list || [])
      .filter((it) => it.season_number === 1 && it.episode_number === 18)
      .map((it) => ({
        item_id: it.id, server_id: it.server_id || null, watched_season: 1, watched_episode: 20,
        next_season: 1, next_episode: 21, ahead: true,
      }))
  },
  async sync_version_progress() {
    await delay(300)
    return { status: 'synced', message: '播放进度已同步' }
  },
  async get_seasons({ series_id }) {
    await delay()
    const series = findItem(series_id)
    if (!series) return []
    return [1, 2].map((n) => ({
      id: `${series_id}-season-${n}`, name: `第 ${n} 季`, type: 'Season', year: series.year,
      overview: '', poster_url: series.poster_url, cover_url: series.poster_url, backdrop_url: series.backdrop_url, logo_url: null,
      rating: null, runtime_min: null, progress_pct: null, resume_ticks: 0,
      series_name: series.name, season_number: n, episode_number: null,
      tmdb_id: series.tmdb_id, genres: series.genres, is_anime: series.is_anime,
      is_favorite: false, played: false, child_count: n === 1 ? series.episode_count : 12, episode_count: null,
      critic_rating: null, official_rating: null, collection_type: null, premiere_date: null,
    }))
  },
  async get_episodes({ series_id, season_id }) {
    await delay()
    const series = findItem(series_id)
    if (!series) return []
    const n = Number(/season-(\d+)$/.exec(season_id || '')?.[1] || 1)
    return episodesFor(series, n)
  },
  async set_favorite({ item_id, favorite }) {
    await delay(90)
    const item = items.find((i) => i.id === item_id)
    if (item) item.is_favorite = !!favorite
    return { item_id, is_favorite: !!favorite, ducklog_status: 'synced', ducklog_message: '已同步 DuckLog 收藏' }
  },
  async cancel_update() { mockUpdateCancelled = true; return null },
  async check_update({ op_id } = {}) {
    mockUpdateCancelled = false
    await delay(350)
    return location.hash === '#update-progress' ? { version: '0.6.20', notes: '增量更新' } : null
  },
  async install_update({ op_id } = {}) {
    if (location.hash !== '#update-progress') { await delay(200); return }
    const total = 12 * 1048576
    emit('update-progress', { op_id, stage: '正在检查增量更新', transferred: 0, total: 0, percent: 0 })
    await delay(450)
    for (let i = 1; i <= 10; i++) {
      if (mockUpdateCancelled) throw new Error('已取消更新')
      const transferred = Math.round(total * i / 10)
      emit('update-progress', {
        op_id,
        stage: i === 5 ? '增量下载中断，正在重试（2/3）' : '正在下载增量更新',
        transferred, total, percent: i * 10, bytesPerSecond: 2.4 * 1048576,
      })
      await delay(i === 5 ? 1700 : 420)
    }
    emit('update-progress', { op_id, stage: '正在校验增量更新', transferred: total, total, percent: 100, bytesPerSecond: 0 })
    await delay(500)
  },
  async get_resume() {
    await delay(140)
    const frieren = items.find((i) => i.id === 'mock-1')
    const ep18 = frieren ? episodesFor(frieren, 1)[17] : null
    const rest = items.filter((i) => i.progress_pct != null && i.id !== 'mock-1').map(pub)
    return ep18 ? [ep18, ...rest] : rest
  },
  async remove_resume({ item_id }) {
    await delay(80)
    const it = items.find((i) => i.id === item_id)
    if (it) it.progress_pct = null
  },
  async get_favorites() {
    await delay(140)
    return items.filter((i) => i.is_favorite).map(pub)
  },
  async play({ item_id, media_source_id = null, start_ticks = 0 }) {
    await delay(250)
    const item = findItem(item_id)
    if (!item) throw new Error('无法播放：条目不存在')
    const base = item._hue != null ? pub(item) : clone(item)
    const duration = (item.runtime_min || 45) * 60
    mockGen += 1
    mockIpcStuck = false // 新会话 IPC 恢复
    player = {
      itemId: item_id, position: Math.min(start_ticks / 10_000_000, duration - 1),
      duration, paused: false, volume: 80, speed: 1, audio: 1, subtitle: 4, secondary: -1,
    }
    startTimer()
    setTimeout(emitState, 30)
    const sources = mediaSources(base)
    return {
      title: item.series_name ? `${item.series_name} · 第 ${item.episode_number} 集 · ${item.name}` : item.name,
      duration_sec: duration,
      media_source: sources.find((s) => s.id === media_source_id) || sources[0],
      chapters: chaptersFor(base),
      trickplay: trickplayFor(base),
      play_method: 'DirectPlay',
      notice: null,
    }
  },
  async player_cmd({ cmd, value }) {
    if (!player) return
    if (mockIpcStuck && ['pause', 'resume', 'toggle', 'seek_to', 'seek_by'].includes(cmd)) return // 卡死：不落地不回状态
    if (cmd === 'pause') player.paused = true
    else if (cmd === 'resume') player.paused = false
    else if (cmd === 'toggle') player.paused = !player.paused
    else if (cmd === 'seek_to') player.position = Math.max(0, Math.min(value, player.duration))
    else if (cmd === 'seek_by') player.position = Math.max(0, Math.min(player.position + value, player.duration))
    else if (cmd === 'volume') player.volume = Math.max(0, Math.min(100, value))
    else if (cmd === 'speed') player.speed = value
    else if (cmd === 'audio_track') player.audio = value
    else if (cmd === 'subtitle_track') player.subtitle = value
    else if (cmd === 'secondary_subtitle_track') player.secondary = value
    // anime4k / fullscreen: accepted, no visual effect in mock
    emitState()
  },
  async player_thumb() {},
  async request_close() { return null },
  async player_screenshot() {
    await delay(160)
    const stamp = new Date().toISOString().replace(/[:.]/g, '-').slice(0, 19)
    return { path: `Pictures/壹Emby/截图-${stamp}.png（演示）` }
  },
  // 0.4.0 弹幕演示数据：恒匹配成功，方便截图 QA（滚动/顶/底/彩色都有）
  async danmu_match({ title, episode = null }) {
    await delay(200)
    return {
      episode_id: `mock-danmu-${episode ?? 'movie'}`,
      anime_title: title, episode_title: episode != null ? `第 ${episode} 集` : title,
    }
  },
  async danmu_match_candidates({ title, episode = null }) {
    await delay(200)
    // 首候选 0 条，验收自动换源
    return [
      { episode_id: 'mock-danmu-empty', anime_title: title, episode_title: '空源', score: 150, reason: '标题完全匹配 · 集号对上' },
      { episode_id: `mock-danmu-${episode ?? 'movie'}`, anime_title: title, episode_title: episode != null ? `第 ${episode} 集` : title, score: 142, reason: '别名匹配 · 集号对上' },
      { episode_id: 'mock-danmu-alt', anime_title: `${title}（备选源）`, episode_title: episode != null ? `第 ${episode} 集` : title, score: 118, reason: '标题包含匹配' },
    ]
  },
  async danmu_comments({ episode_id } = {}) {
    await delay(200)
    if (episode_id === 'mock-danmu-empty') return []
    if (episode_id === 'mock-danmu-alt') return [{ time_sec: 1, text: '备选源弹幕', color: 16777215, mode: 1 }, { time_sec: 3, text: '手动换源成功', color: 16776960, mode: 5 }]
    const texts = [
      '前方高能', '名场面来了', '这段绝了', '哈哈哈哈哈', '爷青回', '泪目',
      '作画好强', 'BGM 起！', '经典永流传', '弹幕护体', '这谁顶得住啊',
      '细节拉满', '燃起来了', '好甜好甜', '名台词预警', '二刷打卡',
      '这转场绝了', '演技炸裂', '前方名场面，非战斗人员撤离', '来了来了',
      '这段我能看一百遍', '配音绝了', '镜头语言满分', '爷爷你追的番更新了',
    ]
    const colors = [16777215, 16777215, 16777215, 16753920, 65280, 65535, 16711935, 16776960]
    let seed = 42
    const rnd = () => { seed = (seed * 1103515245 + 12345) % 2147483648; return seed / 2147483648 }
    const out = []
    let t = 0.5
    while (t < 5400) {
      const r = rnd()
      out.push({
        time_sec: Math.round(t * 10) / 10,
        text: texts[Math.floor(rnd() * texts.length)],
        color: colors[Math.floor(rnd() * colors.length)],
        mode: r < 0.06 ? 5 : r < 0.12 ? 4 : 1,
      })
      t += 0.35 + rnd() * 0.9
    }
    return out
  },
  async stop_player() { stopMockPlayer() },
  async set_video_rect(rect) {
    // mock 无子窗可定位；计数供验收断言强制重贴确实发出（QA only）
    mockRectCalls.push(rect)
  },
  async get_settings() { await delay(60); return clone(settings) },
  async set_caption_color() { return null },
  async test_proxy({ proxyUrl }) { return proxyUrl ? '代理可用，42ms（mock）' : '请先填写代理地址' },
  async set_settings({ settings: next }) {
    await delay(80)
    settings = { ...settings, ...next }
    return clone(settings)
  },
  async ducklog_login() {
    await delay(400)
    if (!settings.ducklog_client_id) throw new Error('DuckLog 登录失败，请重试')
    settings.ducklog_logged_in = true
    settings.ducklog_username = 'Simon'
    return { username: 'Simon' }
  },
  async ducklog_logout() {
    await delay(80)
    settings.ducklog_logged_in = false
    settings.ducklog_username = null
  },
}
