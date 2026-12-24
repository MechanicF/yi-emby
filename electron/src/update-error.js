'use strict'

// 更新错误净化（0.6.12）：原始错误（ENOENT 路径、英文堆栈、IPC 前缀）
// 只进日志，用户只看中文人话 + 下一步。纯函数，可单测。

function rawMessage(error) {
  return String(error?.message || error || '').trim()
}

function isCancelled(error) {
  const m = rawMessage(error)
  // 注意不能用 /abort/ 子串匹配：ReferenceError「abortSignal is not
  // defined」含 abort 字样，会被误判成用户取消（0.6.22 修）。
  return m === '已取消更新' || error?.name === 'AbortError'
    || /\bcancelled\b|\bcanceled\b|operation was aborted|user aborted|request aborted/i.test(m)
}

/**
 * @param {unknown} error 原始错误
 * @param {'check'|'install'} phase 阶段
 * @returns {string} 给用户看的中文文案
 */
function friendlyUpdateError(error, phase = 'check') {
  const m = rawMessage(error)
  // 内部意外错误（0.6.20 未定义变量 ReferenceError 真机实锤）：原始英文
  // 只进日志，用户只看中文原因 + 手动下载出路，禁止裸露变量名/堆栈。
  if (error?.name === 'ReferenceError' || error?.name === 'TypeError'
      || /is not defined|Cannot read propert|Cannot access|is not a function|not iterable/i.test(m)) {
    return phase === 'install'
      ? '更新失败（内部错误），请重试；仍失败请手动下载最新版安装'
      : '检查更新失败（内部错误），请重试；仍失败请手动下载最新版'
  }
  if (isCancelled(error)) return '已取消更新'
  if (m === '已是最新版本') return m
  // 我们自己抛的中文具体原因原样保留（如超时秒数、安装目录不可写、
  // 下载 HTTP 状态），不被下面的通用分类吞掉具体环节。
  if (/^[\u4e00-\u9fff]/.test(m) && !/Error|ENOENT|invoke|app-update|\.yml|[A-Za-z]:\\/i.test(m)) return m
  // 更新配置缺失（app-update.yml 未打包的旧版真机报错）：不露路径
  if (/app-update\.yml|ENOENT/i.test(m)) {
    return '更新配置不完整，自动更新暂时不可用，请手动下载最新版安装'
  }
  if (/验签|签名|校验失败|checksum|sha(256|512)|signature/i.test(m)) {
    return '更新文件校验失败，请重试；仍失败请手动下载最新版安装'
  }
  if (/ENOTFOUND|ECONNRESET|ECONNREFUSED|ETIMEDOUT|EAI_AGAIN|fetch failed|network|socket|timed?\s?out|超时|429|rate limit/i.test(m)) {
    return '连接更新服务器失败，请检查网络或代理后重试'
  }
  if (/403|404|manifest \d|下载 .* 失败 \d/i.test(m)) {
    return '更新服务器暂时不可用，请稍后重试或手动下载最新版'
  }
  // 已经是中文人话（我们自己抛的）直接用，不二次包装
  if (/^[\u4e00-\u9fff]/.test(m) && !/Error|ENOENT|invoke/i.test(m)) return m
  return phase === 'install'
    ? '更新失败，请重试；仍失败请手动下载最新版安装'
    : '检查更新失败，请稍后重试或手动下载最新版'
}

module.exports = { friendlyUpdateError, isCancelled }
