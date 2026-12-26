// 热更新文件替换（0.6.2 引导版）：签名清单 + 增量下载 + helper 原子替换回滚。
// 清单 manifest.json 随 GitHub Release 发布，Ed25519 签名（私钥只在构建机）。
// 只下载 sha256 变化的文件（app.asar / sidecar 等）；清单缺失/验签失败/
// 下载校验失败一律回退 electron-updater 全量安装包。
const fs = require('fs')
// Electron asar 集成会拦截 fs 读 resources/app.asar（当目录往里找，
// ENOENT，真机 0.7.1->0.7.2 增量在比对哈希一步崩）。读 resources
// 下真实文件必须用 original-fs 绕开；从 asar 内拷 helper 仍用 fs。
let ofs = fs
try { ofs = require('original-fs') } catch { /* 非 Electron 验收环境 */ }
const path = require('path')
const crypto = require('crypto')
const { spawn } = require('child_process')

// 环境变量仅供验收注入本地清单，正常运行走 GitHub latest
const MANIFEST_URL = process.env.YIEMBY_MANIFEST_URL || 'https://github.com/MechanicF/yi-emby/releases/latest/download/manifest.json'
const PUBLIC_KEY = `-----BEGIN PUBLIC KEY-----
MCowBQYDK2VwAyEAGcbfT+3GhnraZIakJ2JgQitqGOy7xb2dabx2OHrooVY=
-----END PUBLIC KEY-----`

function cmpVersion(a, b) {
  const pa = String(a).split('.').map(Number)
  const pb = String(b).split('.').map(Number)
  for (let i = 0; i < 3; i++) {
    if ((pa[i] || 0) !== (pb[i] || 0)) return (pa[i] || 0) - (pb[i] || 0)
  }
  return 0
}

function canonical(m) {
  // 0.7.0：requiresFull/minDeltaFrom/electron 纳入签名。旧版（0.6.x）
  // canonical 只含 version+files，对带标记的清单验签必然失败，
  // 于是自然回退完整安装包并常驻中文原因——绝不假增量只换
  // app.asar/sidecar，把旧 Electron 运行时装坏。无标记的旧清单
  // 字段为 undefined，JSON 自动省略，与旧口径完全一致。
  return JSON.stringify({
    version: m.version, files: m.files,
    requiresFull: m.requiresFull, // DS P2: 保留 false, 否则与签名端 canonical 不一致
    minDeltaFrom: m.minDeltaFrom || undefined,
    electron: m.electron || undefined,
  })
}

function verifyManifest(m) {
  if (!m || typeof m.version !== 'string' || !Array.isArray(m.files) || !m.signature) return false
  for (const f of m.files) {
    if (!f.path || !f.url || !/^[0-9a-f]{64}$/.test(f.sha256 || '')) return false
    if (!Number.isFinite(f.size) || f.size <= 0) return false // DS P2：进度真实性靠 size
    // 只允许替换 resources 下文件，防清单被篡改写任意路径
    if (f.path.includes('..') || path.isAbsolute(f.path)) return false
  }
  try {
    return crypto.verify(null, Buffer.from(canonical(m)),
      crypto.createPublicKey(PUBLIC_KEY), Buffer.from(m.signature, 'base64'))
  } catch { return false }
}

async function fetchManifest(fetchFn = fetch, signal, opts = {}) {
  // 0.6.24：清单头超时由调用方递增传入（20/25/30s，与全量检查 30s
  // 看门狗同量级）。此前写死 12s，经代理慢时三次全灭、而全量 30s 能通，
  // 增量被无谓跳过。isManifest 标记供主进程路由决策（清单不强制直连）。
  const res = await fetchFn(MANIFEST_URL, {
    redirect: 'follow', signal,
    timeoutMs: opts.timeoutMs || 25000,
    isManifest: true, forceDirect: !!opts.forceDirect,
  })
  if (!res.ok) throw new Error(`manifest ${res.status}`)
  const m = await res.json()
  if (!verifyManifest(m)) throw new Error('更新清单验签失败')
  return m
}

function sha256File(p) {
  return crypto.createHash('sha256').update(ofs.readFileSync(p)).digest('hex')
}

// 区分「清单可达且无新版」与「清单不可达」：前者调用方直接报已最新，
// 不再误走全量通道（0.6.11 真机 app-update.yml ENOENT 的触发路径）。
async function checkDeltaUpdateDetailed(app, fetchFn, signal, opts = {}) {
  const manifest = await fetchManifest(fetchFn, signal, opts)
  const current = app.getVersion()
  const hasUpdate = cmpVersion(manifest.version, current) > 0
  // 需完整安装判定（0.7.0）：清单标记 requiresFull 且当前版本低于
  // minDeltaFrom，或清单 Electron 大版本与当前运行时不一致时，
  // 增量替换文件不够（运行时/原生模块也要换），禁止假增量。
  let blockedReason = null
  if (hasUpdate && manifest.requiresFull &&
      cmpVersion(current, manifest.minDeltaFrom || manifest.version) < 0) {
    blockedReason = '本次更新升级了播放内核，需下载完整安装包（增量替换不够）'
  } else if (hasUpdate && manifest.electron &&
      String(manifest.electron).split('.')[0] !== String(process.versions.electron || '').split('.')[0]) {
    blockedReason = '本次更新升级了运行环境，需下载完整安装包（增量替换不够）'
  }
  return { manifest, hasUpdate, blockedReason }
}

async function checkDeltaUpdate(app, fetchFn) {
  const { manifest, hasUpdate } = await checkDeltaUpdateDetailed(app, fetchFn)
  return hasUpdate ? manifest : null
}

// 下载增量并启动 helper 替换；成功返回 true（随后应 quit），
// 任何失败抛错由调用方回退全量安装包。
async function installDeltaUpdate(app, manifest, onProgress, signal, opts = {}) {
  const resources = opts.resourcesPath || process.resourcesPath
  const stage = path.join(app.getPath('userData'), 'update-stage')
  fs.rmSync(stage, { recursive: true, force: true })
  fs.mkdirSync(stage, { recursive: true })
  // 预检安装目录可写（0.6.20）：不可写时增量注定在 helper 替换
  // 阶段静默失败，不如下载前就明确报错回退完整安装包并说明原因。
  try { fs.accessSync(resources, fs.constants.W_OK) } catch {
    throw new Error('安装目录不可写，增量更新无法替换文件')
  }
  const plan = []
  const todo = manifest.files.filter((f) => {
    const target = path.join(resources, f.path)
    // 本地文件读不了/不存在一律当需要更新，绝不在比对阶段崩掉增量
    try { return !(ofs.existsSync(target) && sha256File(target) === f.sha256) }
    catch { return true }
  })
  const total = todo.reduce((n, f) => n + (f.size || 0), 0)
  let transferred = 0
  const startedAt = Date.now()
  const emit = (stageText) => onProgress?.({
    stage: stageText, transferred, total,
    percent: total ? Math.min(100, (transferred / total) * 100) : 0,
    bytesPerSecond: transferred > 0
      ? Math.round(transferred / Math.max(0.1, (Date.now() - startedAt) / 1000))
      : 0,
  })
  // 重试等待可被取消立即打断（0.6.20），不等满 700/1400ms
  const sleep = (ms) => new Promise((resolve, reject) => {
    if (signal?.aborted) return reject(new Error('已取消更新'))
    const timer = setTimeout(() => { signal?.removeEventListener('abort', onAbort); resolve() }, ms)
    const onAbort = () => { clearTimeout(timer); reject(new Error('已取消更新')) }
    signal?.addEventListener('abort', onAbort, { once: true })
  })
  for (const f of todo) {
    const target = path.join(resources, f.path)
    const staged = path.join(stage, f.path)
    fs.mkdirSync(path.dirname(staged), { recursive: true })
    let lastError = null
    // 单文件最多 3 次：断流/截断/校验失败先重试增量本身，
    // 不再一次失败就静默回退完整安装包（真机弹 NSIS 根因之一）。
    for (let attempt = 1; attempt <= 3; attempt++) {
      if (signal?.aborted) throw new Error('已取消更新')
      const before = transferred
      opts.info?.(`[update] delta file download start path=${f.path} attempt=${attempt}/3 size=${f.size}`)
      try {
        emit(attempt === 1 ? '正在下载增量更新' : `增量下载中断，正在重试（${attempt}/3）`)
        const res = await (opts.fetchFn || fetch)(f.url, { redirect: 'follow', signal, timeoutMs: 25000 }) // 头超时显式给（update-net 另有停滞超时兜底）
        if (!res.ok) throw new Error(`下载更新文件失败（HTTP ${res.status}）`)
        const out = fs.createWriteStream(staged)
        let outError = null
        out.on('error', (e) => { outError = e }) // 无监听时磁盘错误会成未捕获异常打崩主进程
        let fileBytes = 0
        try {
          for await (const chunk of res.body) {
            if (outError) throw outError
            if (signal?.aborted) throw new Error('已取消更新')
            fileBytes += chunk.length
            transferred += chunk.length
            if (!out.write(chunk)) {
              await new Promise((resolve, reject) => {
                const cleanup = () => {
                  signal?.removeEventListener('abort', onAbort)
                  out.removeListener('drain', onDrain)
                  out.removeListener('error', onError)
                }
                const onAbort = () => { cleanup(); reject(new Error('已取消更新')) }
                const onDrain = () => { cleanup(); resolve() }
                const onError = (e) => { cleanup(); reject(e) } // DS P2：磁盘错误不得挂死等 drain
                signal?.addEventListener('abort', onAbort, { once: true })
                out.once('drain', onDrain)
                out.once('error', onError)
              })
            }
            emit('正在下载增量更新')
          }
        } catch (e) {
          out.destroy()
          throw e
        } finally {
          if (!out.destroyed && !out.writableEnded) {
            await new Promise((resolve) => { out.once('finish', resolve); out.once('error', resolve); out.end() })
          }
        }
        if (outError) throw outError
        if (fileBytes !== f.size) throw new Error(`更新文件不完整（${fileBytes}/${f.size} 字节）`)
        emit('正在校验增量更新')
        opts.info?.(`[update] delta file verify path=${f.path} attempt=${attempt}/3 bytes=${fileBytes}`)
        if (sha256File(staged) !== f.sha256) throw new Error('更新文件校验失败')
        opts.info?.(`[update] delta file ok path=${f.path} attempt=${attempt}/3`)
        lastError = null
        break
      } catch (e) {
        transferred = before
        lastError = e
        try { fs.rmSync(staged, { force: true }) } catch {}
        if (signal?.aborted || e?.message === '已取消更新') throw new Error('已取消更新')
        opts.log?.(`[update] delta file ${f.path} attempt ${attempt}/3 failed: ${e?.message || e}`)
        if (attempt < 3) await sleep(700 * attempt)
      }
    }
    if (lastError) throw lastError
    plan.push({ target, staged, sha256: f.sha256 })
  }
  emit('正在准备重启替换')
  opts.info?.(`[update] delta download done plan=${plan.length} transferred=${transferred} total=${total}`)
  if (!plan.length) return false
  const planPath = path.join(stage, 'plan.json')
  fs.writeFileSync(planPath, JSON.stringify({
    pid: opts.pid || process.pid, exe: opts.exe || process.execPath,
    version: manifest.version, files: plan,
  }))
  const helperDst = path.join(stage, 'update-helper.js')
  fs.copyFileSync(path.join(__dirname, 'update-helper.js'), helperDst)
  const child = spawn(process.execPath, [helperDst, planPath], {
    detached: true, stdio: 'ignore',
    env: { ...process.env, ELECTRON_RUN_AS_NODE: '1' },
  })
  // DS P2：helper 真启动才算成功，spawn 失败抛错走完整包回退并提示原因。
  await new Promise((resolve, reject) => {
    child.once('spawn', resolve)
    child.once('error', reject)
  })
  child.unref()
  return true
}

module.exports = { checkDeltaUpdate, checkDeltaUpdateDetailed, installDeltaUpdate, verifyManifest, cmpVersion }
