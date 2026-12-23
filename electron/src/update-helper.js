// 热更新 helper（0.6.2）：主进程退出后原子替换文件，失败全量回滚，重启应用。
// 以 ELECTRON_RUN_AS_NODE 运行（Electron 二进制当 Node），无第三方依赖。
// 0.6.20：全程写 helper.log + update-result.json 结果标记（主进程下次
// 启动读取，失败时提示用户，不再静默回滚装作没事）；文件被占用时
// 替换重试约 10 秒（杀毒/句柄释放慢），等主进程退出上限放宽到 120 秒。
const fs = require('fs')
const path = require('path')
const crypto = require('crypto')
const { spawn } = require('child_process')

const planPath = process.argv[2]
const plan = JSON.parse(fs.readFileSync(planPath, 'utf8'))
const stageDir = path.dirname(planPath)
const logPath = path.join(stageDir, 'helper.log')
const resultPath = path.join(stageDir, 'update-result.json')
function log(msg) {
  try { fs.appendFileSync(logPath, `${new Date().toISOString()} ${msg}\n`) } catch { /* 日志失败不阻断替换 */ }
}
function writeResult(ok, error) {
  try {
    fs.writeFileSync(resultPath, JSON.stringify({
      ok, version: plan.version || '', error: error || '', at: new Date().toISOString(),
    }))
  } catch { /* 尽力 */ }
}

function alive(pid) {
  try { process.kill(pid, 0); return true } catch { return false }
}
function sha256File(p) {
  return crypto.createHash('sha256').update(fs.readFileSync(p)).digest('hex')
}
const sleep = (ms) => new Promise((r) => setTimeout(r, ms))

// 替换单文件：rename 优先，跨盘/占用时 copy；占用类错误重试约 10 秒
async function replaceFile(staged, target) {
  let lastError = null
  for (let i = 0; i < 50; i++) {
    try {
      try { fs.renameSync(staged, target) } catch { fs.copyFileSync(staged, target) }
      return
    } catch (e) {
      lastError = e
      await sleep(200)
    }
  }
  throw lastError || new Error(`replace ${target} failed`)
}

async function main() {
  // 单例锁：stage 目录每次增量重建，锁不会跨版本残留；双跑时后到者退出，
  // 防 staged 已被先到者移走、后到者误判失败回滚（验收实锤）。
  try { fs.mkdirSync(path.join(stageDir, 'helper.lock')) } catch {
    log('another helper already running, exiting')
    return
  }
  log(`helper start pid=${plan.pid} version=${plan.version || '?'} files=${plan.files.length}`)
  let waited = 0
  while (alive(plan.pid) && waited < 120000) { await sleep(200); waited += 200 }
  if (alive(plan.pid)) log(`main pid still alive after ${waited}ms, proceeding with replace retries`)
  else log(`main exited after ${waited}ms`)
  await sleep(500) // 文件句柄释放
  const done = [] // {target, bak, oldSha}
  let failure = null
  try {
    for (const f of plan.files) {
      const bak = `${f.target}.bak`
      fs.rmSync(bak, { force: true })
      if (fs.existsSync(f.target)) {
        // 备份完整性：rename 原子优先；copy 兜底先写临时名并校验
        // sha 与原文件一致才改名为 .bak，半截备份绝不进回滚路径。
        const targetSha = sha256File(f.target)
        try {
          fs.renameSync(f.target, bak)
        } catch {
          const bakTmp = `${bak}.tmp`
          fs.rmSync(bakTmp, { force: true })
          await replaceFile(f.target, bakTmp)
          const fd = fs.openSync(bakTmp, 'r'); try { fs.fsyncSync(fd) } finally { fs.closeSync(fd) }
          if (sha256File(bakTmp) !== targetSha) {
            fs.rmSync(bakTmp, { force: true })
            throw new Error(`backup verify ${f.target}`)
          }
          fs.renameSync(bakTmp, bak)
          fs.rmSync(f.target, { force: true })
        }
      }
      await replaceFile(f.staged, f.target)
      if (sha256File(f.target) !== f.sha256) throw new Error(`verify ${f.target}`)
      done.push({ ...f, bak })
      log(`replaced ${f.target}`)
    }
    for (const d of done) fs.rmSync(d.bak, { force: true })
    log('all files replaced ok')
    writeResult(true, '')
  } catch (e) {
    failure = e
    log(`replace failed, rolling back: ${e?.message || e}`)
    // 回滚：已替换的全部还原
    for (const d of done) {
      try {
        fs.rmSync(d.target, { force: true })
        if (fs.existsSync(d.bak)) fs.renameSync(d.bak, d.target)
      } catch { /* 尽力 */ }
    }
    // 未完成项的备份也还原
    for (const f of plan.files) {
      const bak = `${f.target}.bak`
      if (!done.find((d) => d.target === f.target) && fs.existsSync(bak)) {
        try { fs.rmSync(f.target, { force: true }); fs.renameSync(bak, f.target) } catch { /* 尽力 */ }
      }
    }
    writeResult(false, String(e?.message || e))
  }
  log(`relaunch ${plan.exe} failure=${!!failure}`)
  spawn(plan.exe, [], { detached: true, stdio: 'ignore' }).unref()
}

main().catch((e) => {
  log(`helper crashed: ${e?.stack || e}`)
  writeResult(false, String(e?.message || e))
  try { spawn(plan.exe, [], { detached: true, stdio: 'ignore' }).unref() } catch { /* 尽力 */ }
})
