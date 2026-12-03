import { getSavedVideoTime, saveVideoTime } from './mediaRevealState.js'

const MAX_POOLED_VIDEOS = 36
const MAX_DETAIL_VIDEOS = 4
const videoPool = new Map()
const detailVideoPool = new Map()

function cleanupVideoElement(video) {
  try {
    video.pause()
    if (video.parentNode) {
      video.parentNode.removeChild(video)
    }
    video.removeAttribute('src')
    video.load()
  } catch {
    // ignore detach cleanup errors
  }
}

function evictOverflowIfNeeded() {
  if (videoPool.size <= MAX_POOLED_VIDEOS) return
  for (const [key, entry] of videoPool.entries()) {
    if (videoPool.size <= MAX_POOLED_VIDEOS) break
    if (entry.inUse) continue
    cleanupVideoElement(entry.video)
    videoPool.delete(key)
  }
}

function evictDetailOverflowIfNeeded() {
  if (detailVideoPool.size <= MAX_DETAIL_VIDEOS) return
  for (const [src, entry] of detailVideoPool.entries()) {
    if (detailVideoPool.size <= MAX_DETAIL_VIDEOS) break
    if (entry.inUse) continue
    cleanupVideoElement(entry.video)
    detailVideoPool.delete(src)
  }
}

/**
 * Acquire a persistent off-DOM-reusable <video> element for gallery cards so page turns
 * and category filter switches ("全部 / 图片 / 视频") keep decoded frames & exact playback progress.
 */
export function acquireGalleryVideo({ key, itemId, src, poster = '', fit = 'cover', title = '' }) {
  let entry = videoPool.get(key)
  if (entry) {
    videoPool.delete(key)
    videoPool.set(key, entry)
    entry.inUse = true
    entry.itemId = itemId
    const { video } = entry
    if (video.getAttribute('src') !== src) {
      video.src = src
      entry.restored = false
    }
    if (poster) {
      if (video.getAttribute('poster') !== poster) video.poster = poster
    } else {
      video.removeAttribute('poster')
    }
    video.style.objectFit = fit
    video.setAttribute('aria-label', title || '')
    return { entry, wasWarm: video.readyState >= 2 }
  }

  const video = document.createElement('video')
  video.crossOrigin = 'anonymous'
  video.className = 'fusion-image fusion-video'
  video.muted = true
  video.defaultMuted = true
  video.loop = true
  video.playsInline = true
  video.controls = false
  video.disablePictureInPicture = true
  video.disableRemotePlayback = true
  video.setAttribute('controlsList', 'nodownload noplaybackrate noremoteplayback')
  video.preload = 'auto'
  video.style.objectFit = fit
  if (poster) video.poster = poster
  if (title) video.setAttribute('aria-label', title)
  video.src = src

  entry = {
    key,
    itemId,
    video,
    inUse: true,
    restored: getSavedVideoTime(itemId) <= 0.18,
  }
  videoPool.set(key, entry)
  evictOverflowIfNeeded()
  return { entry, wasWarm: false }
}

export function releaseGalleryVideo(key) {
  const entry = videoPool.get(key)
  if (!entry) return
  entry.inUse = false
  const { video, itemId, restored } = entry
  try {
    if (restored && Number.isFinite(video.currentTime) && video.currentTime > 0.05) {
      saveVideoTime(itemId, video.currentTime)
    }
    video.pause()
    if (video.parentNode) {
      video.parentNode.removeChild(video)
    }
  } catch {
    // ignore detach errors
  }
}

/**
 * Pre-create and decode the initial GOP of adjacent full-res videos in the background
 * while WallpaperDetailDialog is open so pressing Left/Right arrow switches with 0ms decoder cold-start.
 */
export function prewarmDetailVideo(src, poster = '') {
  if (!src) return
  const existing = detailVideoPool.get(src)
  if (existing) {
    detailVideoPool.delete(src)
    detailVideoPool.set(src, existing)
    return
  }
  const video = document.createElement('video')
  video.crossOrigin = 'anonymous'
  video.className = 'fusion-image fusion-video relative z-[1]'
  video.muted = true
  video.defaultMuted = true
  video.loop = true
  video.playsInline = true
  video.controls = false
  video.disablePictureInPicture = true
  video.disableRemotePlayback = true
  video.setAttribute('controlsList', 'nodownload noplaybackrate noremoteplayback')
  video.preload = 'auto'
  if (poster) video.poster = poster
  video.src = src
  try {
    video.load()
  } catch {
    // ignore
  }
  detailVideoPool.set(src, { src, video, inUse: false })
  evictDetailOverflowIfNeeded()
}

export function acquireDetailVideo({ src, poster = '', fit = 'cover', title = '', cursor = '' }) {
  const existing = detailVideoPool.get(src)
  let entry
  if (existing && !existing.inUse) {
    detailVideoPool.delete(src)
    detailVideoPool.set(src, existing)
    existing.inUse = true
    entry = existing
  } else {
    const video = document.createElement('video')
    video.crossOrigin = 'anonymous'
    video.className = 'fusion-image fusion-video relative z-[1]'
    video.loop = true
    video.playsInline = true
    video.controls = false
    video.disablePictureInPicture = true
    video.disableRemotePlayback = true
    video.setAttribute('controlsList', 'nodownload noplaybackrate noremoteplayback')
    video.preload = 'auto'
    video.src = src
    // Keep detached entry unpooled if another live holder owns `src` (e.g. StrictMode double-mount)
    const ephemeral = Boolean(existing?.inUse)
    entry = { src, video, inUse: true, ephemeral }
    if (!ephemeral) {
      detailVideoPool.set(src, entry)
      evictDetailOverflowIfNeeded()
    }
  }

  const { video } = entry
  if (poster) {
    if (video.getAttribute('poster') !== poster) video.poster = poster
  } else {
    video.removeAttribute('poster')
  }
  video.style.objectFit = fit
  video.style.cursor = cursor || ''
  video.setAttribute('aria-label', title || '')
  return { entry, wasWarm: video.readyState >= 2 }
}

export function releaseDetailVideo(src, entryRef = null) {
  const entry = entryRef || detailVideoPool.get(src)
  if (!entry) return
  entry.inUse = false
  if (entry.ephemeral) {
    cleanupVideoElement(entry.video)
    return
  }
  try {
    entry.video.pause()
    entry.video.muted = true
    if (entry.video.parentNode) {
      entry.video.parentNode.removeChild(entry.video)
    }
    if (entry.video.readyState >= 1 && entry.video.currentTime > 0.05) {
      entry.video.currentTime = 0
    }
  } catch {
    // ignore
  }
}

export function clearDetailVideoPool() {
  for (const entry of detailVideoPool.values()) {
    cleanupVideoElement(entry.video)
  }
  detailVideoPool.clear()
}

export function clearGalleryVideoPool() {
  for (const entry of videoPool.values()) {
    cleanupVideoElement(entry.video)
  }
  videoPool.clear()
  clearDetailVideoPool()
}
