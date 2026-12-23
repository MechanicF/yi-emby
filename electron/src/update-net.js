'use strict'

// 更新网络层（0.6.13）：增量清单/增量下载/全量通道统一按设置代理走。
// 此前主进程 Node fetch 直连 GitHub，不走系统/自定义代理，直连不通时
// 增量路是死的（0.6.11 自举失败根因之一）。改走 Electron net（Chromium
// 网络栈 + session 代理）：
//   direct -> 直连；system -> 系统代理；custom -> 设置里的代理地址。
// 代理失效（网络层抛错）时回退直连重试一次并中文提示；HTTP 状态码
// 错误不回退（那是服务器问题，换路也没用）；用户取消不回退。

/** 设置 -> Electron session.setProxy 配置。纯函数，可单测。 */
function proxyConfigFromSettings(settings) {
  const mode = ['direct', 'system', 'custom'].includes(settings?.proxy_mode)
    ? settings.proxy_mode
    : 'system'
  if (mode === 'direct') return { mode: 'direct' }
  if (mode === 'system') return { mode: 'system' }
  const raw = String(settings?.proxy_url || '').trim()
  if (!raw) return { mode: 'system' } // 自定义没填地址：退系统代理，不静默直连
  const withScheme = raw.includes('://') ? raw : `http://${raw}`
  let url
  try { url = new URL(withScheme) } catch { return { mode: 'system' } }
  if (!['http:', 'https:', 'socks5:', 'socks4:'].includes(url.protocol) || !url.port) {
    return { mode: 'system' }
  }
  let auth = null
  if (url.username) {
    try {
      auth = { username: decodeURIComponent(url.username), password: decodeURIComponent(url.password || '') }
    } catch { return { mode: 'system' } }
  }
  // Chromium proxyRules 不带 userinfo，认证走 session login 事件
  const rules = `${url.protocol}//${url.hostname}:${url.port}`
  return { mode: 'fixed_servers', proxyRules: rules, proxyBypassRules: '<local>', auth }
}

function describeProxy(cfg) {
  if (!cfg || cfg.mode === 'direct') return '直连'
  if (cfg.mode === 'system') return '系统代理'
  return `代理 ${cfg.proxyRules}` // rules 已剥 userinfo，不泄密码
}

/**
 * 创建更新用 fetch：优先 Electron net.fetch（吃 session 代理），
 * 非 Electron 环境（验收脚本）退回全局 fetch。
 * @param {object} deps { session, directSession, proxyCfg, onNotice, log, netFetch }
 * @returns {(url:string, opts?:object)=>Promise<Response>} 带一次直连回退
 */
function createUpdateFetch(deps = {}) {
  const { session, directSession, proxyCfg, onNotice, log } = deps
  const netFetch = deps.netFetch || defaultNetFetch()
  let noticed = false
  const noticeOnce = () => {
    if (noticed) return
    noticed = true
    onNotice?.('代理连接更新服务器失败，已改用直连重试')
  }
  return async function updateFetch(url, opts = {}) {
    const primary = session ? { ...opts, session } : opts
    try {
      const res = await netFetch(url, primary)
      // 代理对 GitHub 资产域名回 403/407/429/5xx 时，换直连可能通；
      // 此前只对网络抛错回退，HTTP 错误直接让增量失败落 NSIS。
      const proxyOn = proxyCfg && proxyCfg.mode !== 'direct'
      if (proxyOn && directSession && !opts.signal?.aborted &&
          [403, 407, 408, 429, 500, 502, 503, 504].includes(res.status)) {
        log?.(`[update] ${describeProxy(proxyCfg)} 拉取 HTTP ${res.status}，回退直连重试一次`)
        noticeOnce()
        try { res.destroy?.() } catch {}
        return netFetch(url, { ...opts, session: directSession })
      }
      return res
    } catch (e) {
      const aborted = !!opts.signal?.aborted // DS P2: ERR_ABORTED 不等于用户取消
      const proxyOn = proxyCfg && proxyCfg.mode !== 'direct'
      if (aborted || !proxyOn || !directSession) throw e
      log?.(`[update] ${describeProxy(proxyCfg)} 拉取失败，回退直连重试一次: ${e?.message || e}`)
      noticeOnce()
      return netFetch(url, { ...opts, session: directSession })
    }
  }
}

function defaultNetFetch() {
  try {
    const { net } = require('electron')
    if (net?.request) return (url, opts) => electronNetRequest(net, url, opts)
  } catch { /* 非 Electron 环境 */ }
  return (url, opts) => {
    const { session: _ignored, timeoutMs = 20000, ...rest } = opts || {}
    // 非 Electron 回退同样必须有超时，挂死连接不能锁死更新互斥
    const signals = [rest.signal, AbortSignal.timeout(timeoutMs)].filter(Boolean)
    return fetch(url, { ...rest, signal: signals.length > 1 ? AbortSignal.any(signals) : signals[0] })
  }
}

// net.fetch 不认 session 选项（0.6.13 验收实锤：回退直连仍走坏代理），
// 改 net.request 显式绑 session，拼 Response 形状（ok/status/json/body）。
function electronNetRequest(net, url, opts = {}) {
  return new Promise((resolve, reject) => {
    if (opts.signal?.aborted) return reject(new Error('已取消更新'))
    const req = net.request({ url, session: opts.session, redirect: 'follow' })
    let settled = false
    // 0.6.19：连接/响应头超时 + 下载停滞超时。0.6.17 真机卡死根因：
    // 代理挂住连接时请求永不 settle，updateBusy 互斥永不释放，
    // 后续点击全报「更新正在进行中」，重试按钮也救不回来。
    const headerTimeoutMs = opts.timeoutMs || 20000
    const stallTimeoutMs = opts.stallTimeoutMs || 30000
    let stallTimer = null
    const armStall = (ms, phase) => {
      clearTimeout(stallTimer)
      stallTimer = setTimeout(() => {
        try { req.abort() } catch {}
        const e = new Error(`连接更新服务器超时（${phase} ${Math.max(1,Math.round(ms/1000))} 秒无响应），请检查代理后重试`)
        e.code = 'UPDATE_TIMEOUT'
        if (!settled) { settled = true; reject(e) }
        else if (typeof onStall === 'function') onStall(e)
      }, ms)
    }
    let onStall = null
    armStall(headerTimeoutMs, '等待响应')
    const onAbort = () => { try { req.abort() } catch {} if (!settled) { settled = true; reject(new Error('已取消更新')) } }
    opts.signal?.addEventListener('abort', onAbort, { once: true })
    req.on('error', (e) => {
      clearTimeout(stallTimer)
      opts.signal?.removeEventListener('abort', onAbort)
      if (!settled) { settled = true; reject(e) }
      // 已收到响应头后请求级错误也要转给 body，否则迭代可能永挂（DS P2）
      else if (typeof onStall === 'function') onStall(e)
    })
    req.on('response', (res) => {
      settled = true
      armStall(stallTimeoutMs, '下载停滞')
      let ended = false
      let streamError = null
      let waiter = null
      const queue = []
      const wake = () => { const w = waiter; waiter = null; w?.() }
      const onBodyAbort = () => {
        streamError = new Error('已取消更新')
        try { req.abort() } catch {}
        wake()
      }
      if (opts.signal?.aborted) onBodyAbort()
      else opts.signal?.addEventListener('abort', onBodyAbort, { once: true })
      onStall = (e) => { streamError = e; ended = true; wake() }
      res.pause() // 背压：有消费者拉取才流动，未消费不无界堆 queue
      res.on('data', (c) => { armStall(stallTimeoutMs, '下载停滞'); queue.push(c); if (queue.length >= 4) res.pause(); wake() })
      res.on('end', () => { clearTimeout(stallTimer); ended = true; opts.signal?.removeEventListener('abort', onBodyAbort); wake() })
      res.on('error', (e) => {
        // 0.6.18：中途断流必须在队列排空后抛出。此前只置 ended，
        // 队列非空时错误被吞成截断文件，校验失败后静默回退 NSIS。
        clearTimeout(stallTimer)
        if (!streamError) streamError = e
        ended = true
        opts.signal?.removeEventListener('abort', onBodyAbort)
        wake()
      })
      const body = {
        [Symbol.asyncIterator]() {
          return {
            async next() {
              if (opts.signal?.aborted && !queue.length) throw new Error('已取消更新')
              res.resume()
              while (!queue.length && !ended) {
                await new Promise((r) => { waiter = r })
                if (opts.signal?.aborted && !queue.length) throw new Error('已取消更新')
              }
              if (queue.length) {
                return { value: queue.shift(), done: false }
              }
              if (streamError) throw streamError
              return { value: undefined, done: true }
            },
          }
        },
      }
      const collect = async () => {
        const chunks = []
        for await (const c of body) chunks.push(c)
        return Buffer.concat(chunks)
      }
      resolve({
        ok: res.statusCode >= 200 && res.statusCode < 300,
        status: res.statusCode,
        body,
        destroy: () => { try { req.abort() } catch {} },
        json: async () => JSON.parse((await collect()).toString('utf8')),
        text: async () => (await collect()).toString('utf8'),
      })
    })
    req.end()
  })
}

/**
 * 把设置代理应用到 session（默认 session 同时覆盖 electron-updater
 * 全量通道与渲染进程）。代理认证：fixed_servers 带 auth 时挂 login
 * 处理（只应答代理认证，不碰服务器 401）。
 */
async function applyProxyToSession(sess, proxyCfg, log) {
  if (!sess) return
  const { auth, ...cfg } = proxyCfg || { mode: 'system' }
  await sess.setProxy(cfg)
  if (auth && !sess.__yiembyProxyAuthHooked) {
    sess.__yiembyProxyAuthHooked = true
    sess.on('login', (event, _details, authInfo, callback) => {
      const cur = sess.__yiembyProxyAuth
      if (authInfo?.isProxy && cur) {
        event.preventDefault()
        callback(cur.username, cur.password)
      }
    })
  }
  sess.__yiembyProxyAuth = auth || null
  log?.(`[update] 更新通道代理: ${describeProxy(proxyCfg)}`)
}

module.exports = { proxyConfigFromSettings, describeProxy, createUpdateFetch, applyProxyToSession, electronNetRequest }
