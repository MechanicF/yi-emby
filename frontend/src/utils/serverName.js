// 服务器显示名全站统一：自定义名 > Emby ServerName > 纯主机名，
// 永不显示完整 URL。display_name 是后端解析结果；其余分支兼容
// 旧 DTO/mock 与存量 URL name。
const isUrlLikeName = (v) => /^(https?:\/\/|www\.)/i.test(String(v || '').trim()) || String(v || '').includes('://')
const cleanServerName = (v) => {
  const name = String(v || '').trim()
  return name && !isUrlLikeName(name) ? name : ''
}
export const serverHostname = (address) => {
  try { return new URL(address).hostname } catch {
    return String(address || '').replace(/^[^/]+:\/\//, '').split(/[/:?#]/)[0].split('@').pop() || ''
  }
}
export const serverDisplayName = (s) => {
  if (!s) return ''
  return cleanServerName(s.display_name)
    || cleanServerName(s.custom_name)
    || cleanServerName(s.server_name)
    || cleanServerName(s.name)
    || serverHostname(s.address)
    || 'Emby 服务器'
}
