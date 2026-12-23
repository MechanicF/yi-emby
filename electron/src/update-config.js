'use strict'

// 更新配置自愈（0.6.16）：electron-updater 即使 setFeedURL 写死源，
// 全量下载时 getOrCreateDownloadHelper 仍会读 app-update.yml 取
// updaterCacheDirName（configOnDisk）。旧包（≤0.6.11）手动 NSIS 打包
// 漏了该文件，增量清单拉不到回退全量时 ENOENT 裸报错。
// 这里在主进程生成一份配置到 userData 并让 updater 读它，
// 安装目录缺文件/只读都不再影响更新；同时尽量回填 resources 副本。
// DS P2：全程尽力而为、绝不抛普通 I/O 异常——userData 不可写时
// 依次降级 resources 现有副本、临时目录，都失败返回 null 让上层
// 不设 updateConfigPath（setFeedURL 写死源仍可检查），不阻断更新。

const fs = require('node:fs')
const path = require('node:path')

const UPDATE_CONFIG_YAML = [
  'provider: github',
  'owner: MechanicF',
  'repo: yi-emby',
  'updaterCacheDirName: yi-emby-updater',
  '',
].join('\n')

function tryWriteCopy(dir, fileName, log) {
  const copy = path.join(dir, fileName)
  let current = null
  try { current = fs.readFileSync(copy, 'utf8') } catch { /* 不存在则写 */ }
  if (current !== UPDATE_CONFIG_YAML) {
    fs.writeFileSync(copy, UPDATE_CONFIG_YAML, 'utf8')
    log?.(`[update] wrote update config: ${copy}`)
  }
  return copy
}

// 安装目录缺文件时尽量回填（便携/增量替换后的旧目录），失败不阻断：
// updater 实际读 userData 副本，resources 只是锦上添花。
function backfillResources(resourcesPath, log) {
  if (!resourcesPath) return
  const resCopy = path.join(resourcesPath, 'app-update.yml')
  try {
    if (!fs.existsSync(resCopy)) {
      fs.writeFileSync(resCopy, UPDATE_CONFIG_YAML, 'utf8')
      log?.(`[update] backfilled missing update config: ${resCopy}`)
    }
  } catch (e) {
    log?.(`[update] resources update config backfill skipped: ${e.message}`)
  }
}

/**
 * @param {{resourcesPath?: string|null, userDataPath?: string|null,
 *          tempPath?: string|null, log?: (msg: string) => void}} opts
 * @returns {string|null} updater 应读取的 app-update.yml 路径；
 *          全部降级失败返回 null（上层不设 updateConfigPath）
 */
function ensureUpdateConfig({ resourcesPath, userDataPath, tempPath, log } = {}) {
  // 1) userData 副本（首选：安装目录缺文件/只读都不影响）
  if (userDataPath) {
    try {
      fs.mkdirSync(userDataPath, { recursive: true })
      const userCopy = tryWriteCopy(userDataPath, 'app-update.yml', log)
      backfillResources(resourcesPath, log)
      return userCopy
    } catch (e) {
      log?.(`[update] userData update config unavailable, fallback: ${e.message}`)
    }
  }
  // 2) resources 现有副本可用则直接用；缺失时尝试回填后用
  if (resourcesPath) {
    const resCopy = path.join(resourcesPath, 'app-update.yml')
    try {
      if (fs.existsSync(resCopy)) return resCopy
      fs.writeFileSync(resCopy, UPDATE_CONFIG_YAML, 'utf8')
      log?.(`[update] backfilled missing update config: ${resCopy}`)
      return resCopy
    } catch (e) {
      log?.(`[update] resources update config unavailable, fallback: ${e.message}`)
    }
  }
  // 3) 临时目录副本
  if (tempPath) {
    try {
      fs.mkdirSync(tempPath, { recursive: true })
      return tryWriteCopy(tempPath, 'yi-emby-app-update.yml', log)
    } catch (e) {
      log?.(`[update] temp update config unavailable: ${e.message}`)
    }
  }
  return null
}

module.exports = { ensureUpdateConfig, UPDATE_CONFIG_YAML }
