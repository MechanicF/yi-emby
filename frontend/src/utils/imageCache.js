// 图片 LRU 缓存（0.5.5，lru-cache BlueOak-1.0.0，见 THIRD-PARTY.md）。
// 海报/backdrop URL -> 已预载的 Image 对象。命中时浏览器 HTTP 缓存
// 必有图，PosterCard 可跳过骨架直接显示；容量 300 张，淘汰最久未用。
// 只缓存预载对象不 fetch blob：图片经 WebView 全局代理加载（0.5.10），
// 也避开跨域 fetch 的 CORS 问题。
import { LRUCache } from 'lru-cache'

const cache = new LRUCache({ max: 300 })
// 图片缓存上限设置接通（0.5.10）：按约 0.5MB/张换算条目数
export function setImageCacheMb(mb) {
  const n = Math.round(Number(mb) * 2)
  if (Number.isFinite(n)) cache.max = Math.min(4000, Math.max(50, n))
}

export function imageCached(url) {
  if (!url) return false
  const img = cache.get(url)
  return !!img && img.complete && img.naturalWidth > 0
}

export function rememberImage(url) {
  if (!url || cache.has(url)) return
  const img = new Image()
  img.decoding = 'async'
  img.onerror = () => cache.delete(url)
  img.src = url
  cache.set(url, img)
}

export function imageCacheSize() {
  return cache.size
}
