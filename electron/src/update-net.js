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
      return await netFetch(url, primary)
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
    const { session: _ignored, ...rest } = opts || {}
    return fetch(url, rest)
  }
}

// net.fetch 不认 session 选项（0.6.13 验收实锤：回退直连仍走坏代理），
// 改 net.request 显式绑 session，拼 Response 形状（ok/status/json/body）。
function electronNetRequest(net, url, opts = {}) {
  return new Promise((resolve, reject) => {
    if (opts.signal?.aborted) return reject(new Error('已取消更新'))
    const req = net.request({ url, session: opts.session, redirect: 'follow' })
    const onAbort = () => { try { req.abort() } catch {} reject(new Error('已取消更新')) }
    opts.signal?.addEventListener('abort', onAbort, { once: true })
    req.on('error', (e) => { opts.signal?.removeEventListener('abort', onAbort); reject(e) })
    req.on('response', (res) => {
      opts.signal?.removeEventListener('abort', onAbort)
      const chunks = []
      let ended = false
      let waiter = null
      const queue = []
      res.pause() // 背压：有消费者拉取才流动，未消费不无界堆 queue
      res.on('data', (c) => { queue.push(c); if (queue.length >= 4) res.pause(); waiter?.() })
      res.on('end', () => { ended = true; waiter?.() })
      res.on('error', (e) => { ended = true; waiter?.(e) })
      const body = {
        [Symbol.asyncIterator]() {
          return {
            async next() {
              if (opts.signal?.aborted) throw new Error('已取消更新')
              res.resume()
              while (!queue.length && !ended) {
                await new Promise((r, j) => { waiter = (e) => (e ? j(e) : r()) })
              }
              if (queue.length) {
                const c = queue.shift()
                chunks.push(c)
                return { value: c, done: false }
              }
              return { value: undefined, done: true }
            },
          }
        },
      }
      const collect = async () => {
        for await (const _c of body) { /* drain into chunks */ }
        return Buffer.concat(chunks)
      }
      resolve({
        ok: res.statusCode >= 200 && res.statusCode < 300,
        status: res.statusCode,
        body,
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

module.exports = { proxyConfigFromSettings, describeProxy, createUpdateFetch, applyProxyToSession }
