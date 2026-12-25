// Single entry point for the backend. In Tauri: invoke + listen.
// In a plain browser: the offline mock, with identical shapes.
// NOTE on argument names: Tauri v2 expects camelCase keys in JS and maps
// them to the Rust snake_case parameter names in CONTRACT.md
// (parent_id -> parentId, item_id -> itemId, ...). Nested structs
// (settings) keep their serde snake_case field names.
import { mock } from './mock.js'
import { parseDanmuCandidates, parseDanmuComments } from '../utils/schemas.js'

// 错误提示净化：剥掉 Electron IPC / invoke 包装前缀，只给用户看人话。
export function cleanErrorMessage(error) {
  let message = typeof error === 'string' ? error : error?.message || '操作失败'
  message = String(message).trim()
  let strippedIpc = false
  for (let i = 0; i < 4; i++) {
    const next = message
      .replace(/^Error invoking remote method '[^']+':\s*/i, '')
      .replace(/^Error invoking remote method "[^"]+":\s*/i, '')
      .replace(/^(?:\[?IPC\]?|invoke|sidecar invoke)\s*[:：-]\s*/i, '')
      .replace(strippedIpc ? /^Error:\s*/i : /^$/, '')
      .trim()
    if (next === message) break
    strippedIpc = true
    message = next
  }
  // 更新类原始错误不许裸露（0.6.11 设置页 ENOENT 路径真机实锤）
  if (/app-update\.yml|ENOENT/i.test(message)) return '更新配置不完整，自动更新暂时不可用，请手动下载最新版安装'
  // 播放器 IPC 原始错误不裸报（0.6.24 真机「管道正在被关闭 (os error 232)」）
  if (/os error (232|109|233)|broken pipe|管道/.test(message)) return '播放器连接已断开，请重试播放'
  if (/is not defined|ReferenceError|Cannot read propert|Cannot access/i.test(message)) return '操作失败（内部错误），请重试；仍失败请手动下载最新版安装'
  if (/ENOTFOUND|ECONNRESET|ECONNREFUSED|ETIMEDOUT|fetch failed/i.test(message)) return '连接服务器失败，请检查网络或代理后重试'
  if (/sidecar invoke timed out|invoke timed out/i.test(message)) return '操作超时，请重试'
  if (/sidecar exited|sidecar.*not running/i.test(message)) return '后台服务已退出，请重试'
  if (/cmd must be a non-empty string|args must be a plain object/i.test(message)) return '操作失败，请重试'
  message = message.replace(/^Error:\s*/i, '').trim() // DS P3：无 IPC 包装时也剥 Error: 前缀
  if (/[A-Za-z]:\\|\/(?:home|root|Users)\//.test(message)) return '操作失败，请重试' // DS P3：中英混合带本地路径不裸露
  if (message && !/[\u4e00-\u9fff]/.test(message) && /Error|ENOENT|EACCES|EPERM|\\|\/[a-z]+\//i.test(message)) return '操作失败，请重试'
  return message || '操作失败'
}

export const isTauri = typeof window !== 'undefined' && '__TAURI_INTERNALS__' in window
export const isElectron = typeof window !== 'undefined' && !!window.yiemby?.invoke

let invokeFn = null
let listenFn = null
async function tauri() {
  if (!invokeFn) {
    const core = await import('@tauri-apps/api/core')
    const event = await import('@tauri-apps/api/event')
    invokeFn = core.invoke
    listenFn = event.listen
  }
  return { invoke: invokeFn, listen: listenFn }
}

async function call(cmd, args, mockArgs) {
  if (isElectron) {
    try { return await window.yiemby.invoke(cmd, args ?? {}) }
    catch (e) { throw new Error(cleanErrorMessage(e)) }
  }
  if (!isTauri) return mock[cmd](mockArgs ?? args ?? {})
  const { invoke } = await tauri()
  try {
    return await invoke(cmd, args)
  } catch (e) {
    throw new Error(cleanErrorMessage(e))
  }
}

export const api = {
  isMock: !isTauri && !isElectron,
  // 真实版本号（Electron 主进程注入）；浏览器演示模式无版本号
  appVersion: (typeof window !== 'undefined' && window.yiemby?.appVersion) || null,
  listServers: () => call('list_servers'),
  addServer: ({ name, address, username, password }) =>
    call('add_server', { name, address, username, password }),
  removeServer: (id) => call('remove_server', { id }),
  setActiveServer: (id) => call('set_active_server', { id }),
  renameServer: (id, name) => call('rename_server', { id, name }),
  getHome: () => call('get_home'),
  getHomeAll: () => call('get_home_all'),
  getItems: ({ parentId, start = 0, limit = 60, sort = 'name', collectionType = null }) =>
    call('get_items', { parentId, start, limit, sort, collectionType }, { parent_id: parentId, start, limit, sort }),
  searchItems: (query) => call('search_items', { query }),
  searchServer: (serverId, query) => call('search_server', { serverId, query }, { server_id: serverId, query }),
  getResumeAll: () => call('get_resume_all'),
  tmdbTrending: () => call('tmdb_trending'),
  cacheStats: () => call('cache_stats'),
  clearCache: (kind) => call('clear_cache', { kind }),
  getDetail: (itemId) => call('get_detail', { itemId }, { item_id: itemId }),
  // 其他服务器版本（0.6.10）：跨已添加服务器找同一资源，异步不阻塞详情
  otherVersions: (identity) => call('get_other_versions', identity, identity),
  // 切服版本同步进度/已看标记（0.6.17）：失败回 status 不抛错，不阻塞切换
  syncVersionProgress: ({ fromServerId, fromItemId, toServerId, toItemId }) =>
    call('sync_version_progress', { fromServerId, fromItemId, toServerId, toItemId },
      { from_server_id: fromServerId, from_item_id: fromItemId, to_server_id: toServerId, to_item_id: toItemId }),
  getSeasons: (seriesId) => call('get_seasons', { seriesId }, { series_id: seriesId }),
  getEpisodes: (seriesId, seasonId) =>
    call('get_episodes', { seriesId, seasonId }, { series_id: seriesId, season_id: seasonId }),
  // 0.2.0 新增：收藏
  setFavorite: (itemId, favorite) =>
    call('set_favorite', { itemId, favorite }, { item_id: itemId, favorite }),
  getFavorites: () => call('get_favorites'),
  getResume: () => call('get_resume'),
  removeResume: (itemId, serverId = null) => call('remove_resume', { itemId, serverId }, { item_id: itemId, server_id: serverId }),
  play: ({ itemId, mediaSourceId = null, startTicks = 0, anime4k = 'auto', voOverride = null, hwdecOverride = null }) =>
    call('play', { itemId, mediaSourceId, startTicks, anime4k, voOverride, hwdecOverride },
      { item_id: itemId, media_source_id: mediaSourceId, start_ticks: startTicks, anime4k }),
  // cmd 含 secondary_subtitle_track（副字幕，-1=关）
  playerCmd: (cmd, value = null) => call('player_cmd', { cmd, value }),
  // 0.2.0 新增：播放截图，返回路径字符串或 { path }
  playerScreenshot: () => call('player_screenshot'),
  requestClose: () => call('request_close'),
  // 0.5.5 thumbfast 时轴预览：time<0 清除，坐标 mpv 窗口物理像素
  playerThumb: (timeSec, x, y) => call('player_thumb', { timeSec, x, y }).catch(() => {}),
  stopPlayer: () => call('stop_player'),
  // 0.4.0 弹幕：按片名（剧集传剧名）+ 集数匹配 -> { episode_id, ... } | null；
  // 再按 episode_id 取 [{ time_sec, text, color, mode }]
  danmuMatch: (title, episode = null) => call('danmu_match', { title, episode }),
  danmuMatchCandidates: async (title, episode = null, force = false) => parseDanmuCandidates(await call('danmu_match_candidates', { title, episode, force })),
  danmuComments: async (episodeId) => parseDanmuComments(await call('danmu_comments', { episodeId }, { episode_id: episodeId })),
  setVideoRect: ({ x, y, width, height }) => call('set_video_rect', { x, y, width, height }),
  getSettings: () => call('get_settings'),
  setSettings: (settings) => call('set_settings', { settings }),
  // 标题栏颜色（light|player，唯一浅色主题），失败静默
  setCaptionColor: (mode) => call('set_caption_color', { mode }).catch(() => {}),
  checkUpdate: (opId) => call('check_update', { op_id: opId || '' }),
  installUpdate: (opId) => call('install_update', { op_id: opId || '' }),
  cancelUpdate: () => call('cancel_update').catch(() => {}),
  // 主进程窗口状态（minimized/visible/focused），更新提示延后判断用
  getWindowState: async () => {
    if (isElectron) return window.yiemby?.window?.getState?.() ?? null
    return null
  },
  testProxy: (proxyUrl) => call('test_proxy', { proxyUrl: proxyUrl || null }),
  pickDirectory: async () => {
    if (isElectron) return window.yiemby?.pickDirectory?.() ?? null
    if (!isTauri) return null
    const { open } = await import('@tauri-apps/plugin-dialog')
    const dir = await open({ directory: true, multiple: false, title: '选择截图保存目录' })
    return typeof dir === 'string' && dir ? dir : null
  },
  notify: async (title, body) => {
    if (isElectron) return window.yiemby.notify(title, body)
    if (!isTauri) return false
    const n = await import('@tauri-apps/plugin-notification')
    if (!(await n.isPermissionGranted())) await n.requestPermission()
    n.sendNotification({ title, body })
    return true
  },
  // DuckLog 续播校准（0.6.19）：未登录/无记录回 null/[]，静默用 Emby
  ducklogWatched: ({ tmdbId = 0, itemId = null } = {}) =>
    call('get_ducklog_watched', { tmdbId, itemId }, { tmdb_id: tmdbId, item_id: itemId }),
  calibrateResume: (items) => call('calibrate_resume', { items }, { items }),
  ducklogLogin: () => call('ducklog_login'),
  ducklogLogout: () => call('ducklog_logout'),

  // Subscribe to a Rust event; returns an unlisten function.
  async on(eventName, handler) {
    if (isElectron) return window.yiemby.on(eventName, (payload) => handler({ payload }))
    if (!isTauri) return mock.on(eventName, handler)
    try {
      const { listen } = await tauri()
      return await listen(eventName, handler)
    } catch (e) {
      console.warn('event listen failed', eventName, e)
      return () => {}
    }
  },
}
