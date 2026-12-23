// 热更新 helper（0.6.2）：主进程退出后原子替换文件，失败全量回滚，重启应用。
// 以 ELECTRON_RUN_AS_NODE 运行（Electron 二进制当 Node），无第三方依赖。
const fs = require('fs')
const crypto = require('crypto')
const { spawn } = require('child_process')

const plan = JSON.parse(fs.readFileSync(process.argv[2], 'utf8'))

function alive(pid) {
  try { process.kill(pid, 0); return true } catch { return false }
}
function sha256File(p) {
  return crypto.createHash('sha256').update(fs.readFileSync(p)).digest('hex')
}
const sleep = (ms) => new Promise((r) => setTimeout(r, ms))

async function main() {
  for (let i = 0; i < 300 && alive(plan.pid); i++) await sleep(200)
  await sleep(500) // 文件句柄释放
  const done = []
  try {
    for (const f of plan.files) {
      const bak = `${f.target}.bak`
      fs.rmSync(bak, { force: true })
      if (fs.existsSync(f.target)) fs.renameSync(f.target, bak)
      try {
        fs.renameSync(f.staged, f.target)
      } catch {
        fs.copyFileSync(f.staged, f.target) // 跨盘回退
      }
      if (sha256File(f.target) !== f.sha256) throw new Error(`verify ${f.target}`)
      done.push({ ...f, bak })
    }
    for (const d of done) fs.rmSync(d.bak, { force: true })
  } catch {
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
  }
  spawn(plan.exe, [], { detached: true, stdio: 'ignore' }).unref()
}

main()
