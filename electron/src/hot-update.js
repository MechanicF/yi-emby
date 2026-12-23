// 热更新文件替换（0.6.2 引导版）：签名清单 + 增量下载 + helper 原子替换回滚。
// 清单 manifest.json 随 GitHub Release 发布，Ed25519 签名（私钥只在构建机）。
// 只下载 sha256 变化的文件（app.asar / sidecar 等）；清单缺失/验签失败/
// 下载校验失败一律回退 electron-updater 全量安装包。
const fs = require('fs')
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
  return JSON.stringify({ version: m.version, files: m.files })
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

async function fetchManifest(fetchFn = fetch) {
  const res = await fetchFn(MANIFEST_URL, { redirect: 'follow' })
  if (!res.ok) throw new Error(`manifest ${res.status}`)
  const m = await res.json()
  if (!verifyManifest(m)) throw new Error('更新清单验签失败')
  return m
}

function sha256File(p) {
  return crypto.createHash('sha256').update(fs.readFileSync(p)).digest('hex')
}

// 区分「清单可达且无新版」与「清单不可达」：前者调用方直接报已最新，
// 不再误走全量通道（0.6.11 真机 app-update.yml ENOENT 的触发路径）。
async function checkDeltaUpdateDetailed(app, fetchFn) {
  const manifest = await fetchManifest(fetchFn)
  return { manifest, hasUpdate: cmpVersion(manifest.version, app.getVersion()) > 0 }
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
  const plan = []
  const todo = manifest.files.filter((f) => {
    const target = path.join(resources, f.path)
    return !(fs.existsSync(target) && sha256File(target) === f.sha256)
  })
  const total = todo.reduce((n, f) => n + (f.size || 0), 0)
  let transferred = 0
  const emit = (stageText) => onProgress?.({
    stage: stageText, transferred, total,
    percent: total ? Math.min(100, (transferred / total) * 100) : 0,
  })
  for (const f of todo) {
    if (signal?.aborted) throw new Error('已取消更新')
    const target = path.join(resources, f.path)
    const staged = path.join(stage, f.path)
    fs.mkdirSync(path.dirname(staged), { recursive: true })
    emit(`正在下载 ${f.path}`)
    const res = await (opts.fetchFn || fetch)(f.url, { redirect: 'follow', signal })
    if (!res.ok) throw new Error(`下载 ${f.path} 失败 ${res.status}`)
    // 流式落盘报真实字节进度（此前 arrayBuffer 一把梭、无进度）
    const out = fs.createWriteStream(staged)
    try {
      for await (const chunk of res.body) {
        if (signal?.aborted) throw new Error('已取消更新')
        transferred += chunk.length
        if (!out.write(chunk)) {
          // DS P2：drain 等待也要响应取消，否则取消后永久挂起
          await new Promise((resolve, reject) => {
            const onAbort = () => reject(new Error('已取消更新'))
            signal?.addEventListener('abort', onAbort, { once: true })
            out.once('drain', () => { signal?.removeEventListener('abort', onAbort); resolve() })
          })
        }
        emit(`正在下载 ${f.path}`)
      }
    } finally {
      // DS P2：等 finish 落盘再校验 sha256，防读到半截文件
      await new Promise((resolve) => { out.once('finish', resolve); out.once('error', resolve); out.end() })
    }
    emit(`正在校验 ${f.path}`)
    if (sha256File(staged) !== f.sha256) throw new Error(`${f.path} 校验失败`)
    plan.push({ target, staged, sha256: f.sha256 })
  }
  emit('正在准备重启替换')
  if (!plan.length) return false // DS P3：无差异=已最新，不回退全量
  const planPath = path.join(stage, 'plan.json')
  fs.writeFileSync(planPath, JSON.stringify({
    pid: opts.pid || process.pid, exe: opts.exe || process.execPath, files: plan,
  }))
  const helperDst = path.join(stage, 'update-helper.js')
  fs.copyFileSync(path.join(__dirname, 'update-helper.js'), helperDst)
  const child = spawn(process.execPath, [helperDst, planPath], {
    detached: true, stdio: 'ignore',
    env: { ...process.env, ELECTRON_RUN_AS_NODE: '1' },
  })
  child.unref()
  return true
}

module.exports = { checkDeltaUpdate, checkDeltaUpdateDetailed, installDeltaUpdate, verifyManifest, cmpVersion }
