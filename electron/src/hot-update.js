// 热更新文件替换（0.6.2 引导版）：签名清单 + 增量下载 + helper 原子替换回滚。
// 清单 manifest.json 随 GitHub Release 发布，Ed25519 签名（私钥只在构建机）。
// 只下载 sha256 变化的文件（app.asar / sidecar 等）；清单缺失/验签失败/
// 下载校验失败一律回退 electron-updater 全量安装包。
const fs = require('fs')
const path = require('path')
const crypto = require('crypto')
const { spawn } = require('child_process')

const MANIFEST_URL = 'https://github.com/MechanicF/yi-emby/releases/latest/download/manifest.json'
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
    // 只允许替换 resources 下文件，防清单被篡改写任意路径
    if (f.path.includes('..') || path.isAbsolute(f.path)) return false
  }
  try {
    return crypto.verify(null, Buffer.from(canonical(m)),
      crypto.createPublicKey(PUBLIC_KEY), Buffer.from(m.signature, 'base64'))
  } catch { return false }
}

async function fetchManifest() {
  const res = await fetch(MANIFEST_URL, { redirect: 'follow' })
  if (!res.ok) throw new Error(`manifest ${res.status}`)
  const m = await res.json()
  if (!verifyManifest(m)) throw new Error('更新清单验签失败')
  return m
}

function sha256File(p) {
  return crypto.createHash('sha256').update(fs.readFileSync(p)).digest('hex')
}

async function checkDeltaUpdate(app) {
  const m = await fetchManifest()
  return cmpVersion(m.version, app.getVersion()) > 0 ? m : null
}

// 下载增量并启动 helper 替换；成功返回 true（随后应 quit），
// 任何失败抛错由调用方回退全量安装包。
async function installDeltaUpdate(app, manifest) {
  const resources = process.resourcesPath
  const stage = path.join(app.getPath('userData'), 'update-stage')
  fs.rmSync(stage, { recursive: true, force: true })
  fs.mkdirSync(stage, { recursive: true })
  const plan = []
  for (const f of manifest.files) {
    const target = path.join(resources, f.path)
    if (fs.existsSync(target) && sha256File(target) === f.sha256) continue // 未变不下
    const staged = path.join(stage, f.path)
    fs.mkdirSync(path.dirname(staged), { recursive: true })
    const res = await fetch(f.url, { redirect: 'follow' })
    if (!res.ok) throw new Error(`下载 ${f.path} 失败 ${res.status}`)
    fs.writeFileSync(staged, Buffer.from(await res.arrayBuffer()))
    if (sha256File(staged) !== f.sha256) throw new Error(`${f.path} 校验失败`)
    plan.push({ target, staged, sha256: f.sha256 })
  }
  if (!plan.length) throw new Error('无增量文件')
  const planPath = path.join(stage, 'plan.json')
  fs.writeFileSync(planPath, JSON.stringify({
    pid: process.pid, exe: process.execPath, files: plan,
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

module.exports = { checkDeltaUpdate, installDeltaUpdate, verifyManifest, cmpVersion }
