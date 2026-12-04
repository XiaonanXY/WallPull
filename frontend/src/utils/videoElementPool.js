import { getSavedVideoTime, saveVideoTime } from './mediaRevealState.js'

const MAX_POOLED_VIDEOS = 36
const MAX_DETAIL_VIDEOS = 4
const videoPool = new Map()
const detailVideoPool = new Map()

function cleanupVideoElement(video) {
  try { video.pause(); video.parentNode?.removeChild(video); video.removeAttribute('src'); video.load() } catch { /* ignore */ }
}

function evictOverflow(pool, maxSize) {
  for (const [key, entry] of pool.entries()) {
    if (pool.size <= maxSize) break
    if (!entry.inUse) { cleanupVideoElement(entry.video); pool.delete(key) }
  }
}

function createBaseVideo(className, muted) {
  const v = document.createElement('video')
  Object.assign(v, { crossOrigin: 'anonymous', className, loop: true, playsInline: true, controls: false, disablePictureInPicture: true, disableRemotePlayback: true, preload: 'auto' })
  if (muted) { v.muted = true; v.defaultMuted = true }
  v.setAttribute('controlsList', 'nodownload noplaybackrate noremoteplayback')
  return v
}

function syncPoster(v, poster) {
  if (poster) { if (v.getAttribute('poster') !== poster) v.poster = poster }
  else v.removeAttribute('poster')
}

export function acquireGalleryVideo({ key, itemId, src, poster = '', fit = 'cover', title = '' }) {
  let entry = videoPool.get(key)
  if (entry) {
    videoPool.delete(key); videoPool.set(key, entry)
    entry.inUse = true; entry.itemId = itemId
    const { video } = entry
    video.preload = 'auto'
    if (video.getAttribute('src') !== src) { video.src = src; entry.restored = false }
    syncPoster(video, poster); video.style.objectFit = fit; video.setAttribute('aria-label', title || '')
    return { entry, wasWarm: video.readyState >= 2 }
  }
  const video = createBaseVideo('fusion-image fusion-video', true)
  video.style.objectFit = fit; syncPoster(video, poster)
  if (title) video.setAttribute('aria-label', title)
  video.src = src
  entry = { key, itemId, video, inUse: true, restored: getSavedVideoTime(itemId) <= 0.18 }
  videoPool.set(key, entry)
  evictOverflow(videoPool, MAX_POOLED_VIDEOS)
  return { entry, wasWarm: false }
}

export function releaseGalleryVideo(key) {
  const entry = videoPool.get(key)
  if (!entry) return
  entry.inUse = false
  const { video, itemId, restored } = entry
  try {
    if (restored && Number.isFinite(video.currentTime) && video.currentTime > 0.05) saveVideoTime(itemId, video.currentTime)
    video.pause(); video.parentNode?.removeChild(video)
  } catch { /* ignore */ }
  evictOverflow(videoPool, MAX_POOLED_VIDEOS)
}

export function prewarmDetailVideo(src, poster = '') {
  if (!src) return
  const existing = detailVideoPool.get(src)
  if (existing) { detailVideoPool.delete(src); detailVideoPool.set(src, existing); return }
  const video = createBaseVideo('fusion-image fusion-video relative z-[1]', true)
  syncPoster(video, poster); video.src = src
  try { video.load() } catch { /* ignore */ }
  detailVideoPool.set(src, { src, video, inUse: false })
  evictOverflow(detailVideoPool, MAX_DETAIL_VIDEOS)
}

export function acquireDetailVideo({ src, poster = '', fit = 'cover', title = '', cursor = '' }) {
  const existing = detailVideoPool.get(src)
  let entry
  if (existing && !existing.inUse) {
    detailVideoPool.delete(src); detailVideoPool.set(src, existing); existing.inUse = true; entry = existing
  } else {
    const video = createBaseVideo('fusion-image fusion-video relative z-[1]', false)
    video.src = src
    const ephemeral = Boolean(existing?.inUse)
    entry = { src, video, inUse: true, ephemeral }
    if (!ephemeral) { detailVideoPool.set(src, entry); evictOverflow(detailVideoPool, MAX_DETAIL_VIDEOS) }
  }
  const { video } = entry
  video.preload = 'auto'; syncPoster(video, poster); video.style.objectFit = fit; video.style.cursor = cursor || ''
  video.setAttribute('aria-label', title || '')
  return { entry, wasWarm: video.readyState >= 2 }
}

export function releaseDetailVideo(src, entryRef = null) {
  const entry = entryRef || detailVideoPool.get(src)
  if (!entry) return
  entry.inUse = false
  if (entry.ephemeral) { cleanupVideoElement(entry.video); return }
  try {
    entry.video.pause(); entry.video.muted = true; entry.video.parentNode?.removeChild(entry.video)
    if (entry.video.readyState >= 1 && entry.video.currentTime > 0.05) entry.video.currentTime = 0
  } catch { /* ignore */ }
  evictOverflow(detailVideoPool, MAX_DETAIL_VIDEOS)
}

export function clearDetailVideoPool() {
  detailVideoPool.forEach(e => cleanupVideoElement(e.video))
  detailVideoPool.clear()
}

export function clearGalleryVideoPool() {
  videoPool.forEach(e => cleanupVideoElement(e.video))
  videoPool.clear()
  clearDetailVideoPool()
}
