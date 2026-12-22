// 图片 LRU 缓存（0.5.5，lru-cache BlueOak-1.0.0，见 THIRD-PARTY.md）。
// 海报/backdrop URL -> 已预载的 Image 对象。命中时浏览器 HTTP 缓存
// 必有图，PosterCard 可跳过骨架直接显示；容量 300 张，淘汰最久未用。
// 只缓存预载对象不 fetch blob：图片直连加载、不走代理的既有口径不变，
// 也避开跨域 fetch 的 CORS 问题。
import { LRUCache } from 'lru-cache'

const cache = new LRUCache({ max: 300 })

export function imageCached(url) {
  if (!url) return false
  const img = cache.get(url)
  return !!img && img.complete && img.naturalWidth > 0
}

export function rememberImage(url) {
  if (!url || cache.has(url)) return
  const img = new Image()
  img.decoding = 'async'
  img.src = url
  cache.set(url, img)
}

export function imageCacheSize() {
  return cache.size
}
