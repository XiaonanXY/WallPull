import { clearGalleryVideoPool } from './videoElementPool.js'
import { clearSceneFrameCache } from './sceneFrameCache.js'

const MAX_REVEALED = 400
const MAX_PRELOADED = 300
const MAX_SAVED_TIMES = 200

const revealedMediaIds = new Set()
const preloadedUrls = new Set()
const savedVideoTimes = new Map()

function trimSet(set, limit) {
  if (set.size <= limit) return
  const excess = set.size - limit
  let count = 0
  for (const key of set) {
    set.delete(key)
    if (++count >= excess) break
  }
}

export function isMediaRevealed(key) {
  return revealedMediaIds.has(key)
}

export function markMediaRevealed(key) {
  revealedMediaIds.add(key)
  trimSet(revealedMediaIds, MAX_REVEALED)
}

export function resetRevealedMedia() {
  revealedMediaIds.clear()
  preloadedUrls.clear()
  savedVideoTimes.clear()
  clearGalleryVideoPool()
  clearSceneFrameCache()
}

export function preloadImageUrl(url, revealKey = '') {
  if (!url) return
  if (preloadedUrls.has(url)) {
    if (revealKey) markMediaRevealed(revealKey)
    return
  }
  preloadedUrls.add(url)
  trimSet(preloadedUrls, MAX_PRELOADED)
  const img = new Image()
  img.decoding = 'async'
  const onDone = () => { if (revealKey) markMediaRevealed(revealKey) }
  img.onload = onDone
  img.src = url
  if (typeof img.decode === 'function') {
    img.decode().then(onDone, () => {})
  }
}

export function isLegacySquarePreviewUrl(url) {
  return typeof url === 'string' && /(?:-img-thumb-v2\.jpg|-square-v3\.jpg|-480p-v1\.mp4)(?:[?#]|$)/i.test(url)
}

function resolveCardImagePreload(item) {
  if (!item || item.type === 'video') return null
  const validPreview = item.previewUrl && !isLegacySquarePreviewUrl(item.previewUrl) ? item.previewUrl : ''
  const src = validPreview || item.mediaUrl
  if (!src) return null
  return { src, revealKey: `${item.id}:${src}` }
}

export function preloadWallpaperBatchNow(items, startIndex = 0, count = 12) {
  if (!Array.isArray(items) || items.length === 0 || startIndex < 0) return
  const slice = items.slice(startIndex, startIndex + count)
  for (const item of slice) {
    const info = resolveCardImagePreload(item)
    if (info) preloadImageUrl(info.src, info.revealKey)
  }
}

export function preloadWallpaperBatch(items, startIndex = 0, count = 12) {
  if (!Array.isArray(items) || items.length === 0 || startIndex < 0) return () => {}
  const slice = items.slice(startIndex, startIndex + count)
  let cancelled = false
  let idleId = 0
  const run = () => {
    if (cancelled) return
    for (const item of slice) {
      const info = resolveCardImagePreload(item)
      if (info) preloadImageUrl(info.src, info.revealKey)
    }
  }
  const timerId = globalThis.setTimeout(() => {
    if (cancelled) return
    if (typeof globalThis.requestIdleCallback === 'function') {
      idleId = globalThis.requestIdleCallback(run, { timeout: 500 })
    } else {
      run()
    }
  }, 120)
  return () => {
    cancelled = true
    globalThis.clearTimeout(timerId)
    if (idleId && typeof globalThis.cancelIdleCallback === 'function') {
      globalThis.cancelIdleCallback(idleId)
    }
  }
}

export function getSavedVideoTime(id) {
  return savedVideoTimes.get(id) ?? 0
}

export function saveVideoTime(id, time) {
  if (!id || !Number.isFinite(time) || time < 0) return
  if (savedVideoTimes.has(id)) savedVideoTimes.delete(id)
  savedVideoTimes.set(id, time)
  if (savedVideoTimes.size > MAX_SAVED_TIMES) {
    const oldest = savedVideoTimes.keys().next().value
    if (oldest !== undefined) savedVideoTimes.delete(oldest)
  }
}
