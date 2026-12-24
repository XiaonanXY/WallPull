import { getSavedVideoTime, saveVideoTime } from './mediaRevealState.js'

const MAX_POOLED_VIDEOS = 36
const MAX_DETAIL_VIDEOS = 5
const DETAIL_IDLE_TTL_MS = 12_000
const COLD_INIT_BASE_MS = 60
const COLD_INIT_STEP_MS = 45
const videoPool = new Map()
const detailVideoPool = new Map()
const coldVideoQueue = []
let coldVideoTimer = 0
let detailSweepTimer = 0
let nextOwnerToken = 1

function scheduleDetailIdleSweep() {
  if (detailSweepTimer) return
  detailSweepTimer = globalThis.setTimeout(() => {
    detailSweepTimer = 0
    const now = Date.now()
    let hasIdle = false
    for (const [src, entry] of detailVideoPool.entries()) {
      if (entry.inUse) continue
      if (now - (entry.idleSince || 0) >= DETAIL_IDLE_TTL_MS) {
        cleanupVideoElement(entry.video)
        detailVideoPool.delete(src)
      } else {
        hasIdle = true
      }
    }
    if (hasIdle) scheduleDetailIdleSweep()
  }, DETAIL_IDLE_TTL_MS)
}

function pumpColdVideoQueue() {
  if (coldVideoTimer || !coldVideoQueue.length) return
  const delay = coldVideoQueue[0].first ? COLD_INIT_BASE_MS : COLD_INIT_STEP_MS
  coldVideoTimer = globalThis.setTimeout(() => {
    coldVideoTimer = 0
    const job = coldVideoQueue.shift()
    if (job && job.entry.inUse && job.entry.ownerToken === job.token && !job.entry.srcAssigned) {
      job.entry.srcAssigned = true
      job.entry.video.src = job.src
      job.entry.onSrcAssigned?.()
    }
    if (coldVideoQueue.length) {
      coldVideoQueue[0].first = false
      pumpColdVideoQueue()
    }
  }, delay)
}

function cancelColdVideoJob(entry) {
  for (let i = coldVideoQueue.length - 1; i >= 0; i -= 1) {
    if (coldVideoQueue[i].entry === entry) coldVideoQueue.splice(i, 1)
  }
}

function cleanupVideoElement(video) {
  try {
    video.pause()
    video.parentNode?.removeChild(video)
    video.removeAttribute('src')
    video.load()
  } catch { /* ignore */ }
}

function evictOverflow(pool, maxSize) {
  for (const [key, entry] of pool.entries()) {
    if (pool.size <= maxSize) break
    if (!entry.inUse) {
      cleanupVideoElement(entry.video)
      pool.delete(key)
    }
  }
}

function createBaseVideo(className, muted) {
  const v = document.createElement('video')
  Object.assign(v, {
    crossOrigin: 'anonymous',
    className,
    loop: true,
    playsInline: true,
    controls: false,
    disablePictureInPicture: true,
    disableRemotePlayback: true,
    preload: 'auto',
  })
  if (muted) {
    v.muted = true
    v.defaultMuted = true
  }
  v.setAttribute('controlsList', 'nodownload noplaybackrate noremoteplayback')
  return v
}

function syncPoster(v, poster) {
  if (poster) {
    if (v.getAttribute('poster') !== poster) v.poster = poster
  } else {
    v.removeAttribute('poster')
  }
}

export function acquireGalleryVideo({ key, itemId, src, poster = '', fit = 'cover', title = '' }) {
  const ownerToken = nextOwnerToken++
  let entry = videoPool.get(key)
  if (entry) {
    cancelColdVideoJob(entry)
    videoPool.delete(key)
    videoPool.set(key, entry)
    entry.inUse = true
    entry.itemId = itemId
    entry.ownerToken = ownerToken
    entry.onSrcAssigned = null
    entry.suspendedSrc = ''
    entry.wasPlayingOnSuspend = false
    const { video } = entry
    video.preload = 'auto'
    syncPoster(video, poster)
    video.style.objectFit = fit
    video.setAttribute('aria-label', title || '')
    if (!entry.srcAssigned) {
      if (!poster || (coldVideoQueue.length === 0 && !coldVideoTimer)) {
        entry.srcAssigned = true
        video.src = src
      } else {
        coldVideoQueue.push({ entry, src, token: ownerToken, first: false })
        pumpColdVideoQueue()
      }
    } else if (video.getAttribute('src') !== src) {
      video.src = src
      entry.restored = false
    }
    return { entry, wasWarm: entry.srcAssigned && video.readyState >= 2, ownerToken }
  }
  const video = createBaseVideo('fusion-image fusion-video', true)
  video.style.objectFit = fit
  syncPoster(video, poster)
  if (title) video.setAttribute('aria-label', title)
  const assignNow = !poster || (coldVideoQueue.length === 0 && !coldVideoTimer)
  if (assignNow) video.src = src
  entry = {
    key,
    itemId,
    video,
    inUse: true,
    srcAssigned: assignNow,
    suspendedSrc: '',
    wasPlayingOnSuspend: false,
    onSrcAssigned: null,
    ownerToken,
    restored: getSavedVideoTime(itemId) <= 0.18,
  }
  videoPool.set(key, entry)
  evictOverflow(videoPool, MAX_POOLED_VIDEOS)
  if (!assignNow) {
    coldVideoQueue.push({ entry, src, token: ownerToken, first: false })
    pumpColdVideoQueue()
  }
  return { entry, wasWarm: false, ownerToken }
}

export function releaseGalleryVideo(key, ownerToken = null) {
  const entry = videoPool.get(key)
  if (!entry) return
  if (ownerToken !== null && entry.ownerToken !== ownerToken) return
  cancelColdVideoJob(entry)
  entry.inUse = false
  entry.ownerToken = null
  entry.onSrcAssigned = null
  if (entry.suspendedSrc) {
    cleanupVideoElement(entry.video)
    videoPool.delete(key)
    return
  }
  const { video, itemId, restored } = entry
  try {
    if (restored && Number.isFinite(video.currentTime) && video.currentTime > 0.05) saveVideoTime(itemId, video.currentTime)
    video.pause()
    video.parentNode?.removeChild(video)
  } catch { /* ignore */ }
  evictOverflow(videoPool, MAX_POOLED_VIDEOS)
}

export function prewarmGalleryVideosIdle(items) {
  if (!Array.isArray(items) || !items.length) return () => {}
  let cancelled = false
  let idleId = 0
  const run = () => {
    if (cancelled) return
    let warmed = 0
    for (const item of items) {
      if (cancelled || warmed >= 4 || videoPool.size >= MAX_POOLED_VIDEOS) break
      if (!item || item.type !== 'video') continue
      const src = item.previewVideoUrl || item.mediaUrl
      if (!src) continue
      const key = `${item.id}:${src}`
      if (videoPool.has(key)) continue
      const video = createBaseVideo('fusion-image fusion-video', true)
      video.preload = 'metadata'
      syncPoster(video, item.previewUrl || '')
      video.src = src
      videoPool.set(key, {
        key,
        itemId: item.id,
        video,
        inUse: false,
        srcAssigned: true,
        suspendedSrc: '',
        wasPlayingOnSuspend: false,
        onSrcAssigned: null,
        ownerToken: null,
        restored: getSavedVideoTime(item.id) <= 0.18,
      })
      warmed += 1
    }
  }
  const timerId = globalThis.setTimeout(() => {
    if (cancelled) return
    if (typeof globalThis.requestIdleCallback === 'function') {
      idleId = globalThis.requestIdleCallback(run, { timeout: 600 })
    } else {
      run()
    }
  }, 180)
  return () => {
    cancelled = true
    globalThis.clearTimeout(timerId)
    if (idleId && typeof globalThis.cancelIdleCallback === 'function') globalThis.cancelIdleCallback(idleId)
  }
}

export function prewarmDetailVideo(src, poster = '', itemId = '') {
  if (!src) return
  const existing = detailVideoPool.get(src)
  if (existing) {
    if (itemId && !existing.itemId) existing.itemId = itemId
    if (!existing.inUse) existing.idleSince = Date.now()
    detailVideoPool.delete(src)
    detailVideoPool.set(src, existing)
    scheduleDetailIdleSweep()
    return
  }
  const video = createBaseVideo('fusion-image fusion-video relative z-[1]', true)
  syncPoster(video, poster)
  video.src = src
  try { video.load() } catch { /* ignore */ }
  detailVideoPool.set(src, { src, itemId, video, inUse: false, idleSince: Date.now() })
  evictOverflow(detailVideoPool, MAX_DETAIL_VIDEOS)
  scheduleDetailIdleSweep()
}

export function acquireDetailVideo({ src, poster = '', fit = 'cover', title = '', cursor = '', itemId = '' }) {
  const existing = detailVideoPool.get(src)
  let entry
  if (existing && !existing.inUse) {
    if (itemId) existing.itemId = itemId
    if (existing.suspendedSrc) {
      existing.video.src = src
      existing.suspendedSrc = ''
      existing.wasPlayingOnSuspend = false
    }
    detailVideoPool.delete(src)
    detailVideoPool.set(src, existing)
    existing.inUse = true
    entry = existing
  } else {
    const video = createBaseVideo('fusion-image fusion-video relative z-[1]', false)
    video.src = src
    const ephemeral = Boolean(existing?.inUse)
    entry = { src, itemId, video, inUse: true, ephemeral, suspendedSrc: '', wasPlayingOnSuspend: false }
    if (!ephemeral) {
      detailVideoPool.set(src, entry)
      evictOverflow(detailVideoPool, MAX_DETAIL_VIDEOS)
    }
  }
  const { video } = entry
  video.preload = 'auto'
  syncPoster(video, poster)
  video.style.objectFit = fit
  video.style.cursor = cursor || ''
  video.setAttribute('aria-label', title || '')
  return { entry, wasWarm: video.readyState >= 2 }
}

export function releaseDetailVideo(src, entryRef = null) {
  const entry = entryRef || detailVideoPool.get(src)
  if (!entry) return
  entry.inUse = false
  entry.idleSince = Date.now()
  if (entry.ephemeral || entry.suspendedSrc) {
    cleanupVideoElement(entry.video)
    if (!entry.ephemeral) detailVideoPool.delete(src)
    return
  }
  try {
    entry.video.pause()
    entry.video.muted = true
    entry.video.parentNode?.removeChild(entry.video)
  } catch { /* ignore */ }
  evictOverflow(detailVideoPool, MAX_DETAIL_VIDEOS)
  scheduleDetailIdleSweep()
}

export function evictIdleDetailVideos() {
  for (const [src, entry] of detailVideoPool.entries()) {
    if (!entry.inUse) {
      cleanupVideoElement(entry.video)
      detailVideoPool.delete(src)
    }
  }
}

export function releaseDetailVideoUrl(url) {
  if (!url) return
  const entry = detailVideoPool.get(url)
  if (entry && !entry.inUse) {
    cleanupVideoElement(entry.video)
    detailVideoPool.delete(url)
  }
}

export function suspendVideosForItems({ ids = [], urls = [] } = {}) {
  const idSet = new Set((ids || []).filter(Boolean))
  const urlSet = new Set((urls || []).filter(Boolean))
  if (!idSet.size && !urlSet.size) return
  for (let i = coldVideoQueue.length - 1; i >= 0; i -= 1) {
    const job = coldVideoQueue[i]
    if (idSet.has(job.entry?.itemId) || urlSet.has(job.src)) {
      if (job.entry?.inUse) {
        job.entry.suspendedSrc = job.src
        job.entry.wasPlayingOnSuspend = Boolean(job.entry.onSrcAssigned)
      }
      coldVideoQueue.splice(i, 1)
    }
  }
  for (const [key, entry] of videoPool.entries()) {
    const attrSrc = entry.video?.getAttribute?.('src') || ''
    const propSrc = entry.video?.currentSrc || entry.video?.src || ''
    if (idSet.has(entry.itemId) || (attrSrc && urlSet.has(attrSrc)) || (propSrc && urlSet.has(propSrc)) || (entry.suspendedSrc && urlSet.has(entry.suspendedSrc))) {
      cancelColdVideoJob(entry)
      if (!entry.inUse) {
        cleanupVideoElement(entry.video)
        videoPool.delete(key)
        continue
      }
      const fallbackSrc = key.startsWith(`${entry.itemId}:`) ? key.slice(String(entry.itemId).length + 1) : ''
      const targetSrc = attrSrc || entry.suspendedSrc || fallbackSrc || propSrc
      if (!targetSrc) continue
      try {
        if (entry.restored && Number.isFinite(entry.video.currentTime) && entry.video.currentTime > 0.05) {
          saveVideoTime(entry.itemId, entry.video.currentTime)
        }
        entry.wasPlayingOnSuspend = entry.wasPlayingOnSuspend || !entry.video.paused || Boolean(entry.onSrcAssigned)
        entry.suspendedSrc = targetSrc
        entry.srcAssigned = false
        entry.video.pause()
        entry.video.removeAttribute('src')
        entry.video.load()
      } catch { /* ignore */ }
    }
  }
  for (const [src, entry] of detailVideoPool.entries()) {
    if (urlSet.has(src) || (entry.itemId && idSet.has(entry.itemId))) {
      if (!entry.inUse) {
        cleanupVideoElement(entry.video)
        detailVideoPool.delete(src)
        continue
      }
      try {
        if (entry.itemId && Number.isFinite(entry.video.currentTime) && entry.video.currentTime > 0.08) {
          saveVideoTime(entry.itemId, entry.video.currentTime)
        }
        entry.wasPlayingOnSuspend = entry.wasPlayingOnSuspend || !entry.video.paused
        entry.suspendedSrc = entry.suspendedSrc || src
        entry.video.pause()
        entry.video.removeAttribute('src')
        entry.video.load()
      } catch { /* ignore */ }
    }
  }
}

export function restoreSuspendedVideos({ excludeIds = [] } = {}) {
  const excluded = new Set((excludeIds || []).filter(Boolean))
  const canAutoPlay = typeof document !== 'undefined' ? !document.hidden : true
  for (const [key, entry] of videoPool.entries()) {
    if (!entry.suspendedSrc) continue
    if (!entry.inUse || (entry.itemId && excluded.has(entry.itemId))) {
      cleanupVideoElement(entry.video)
      videoPool.delete(key)
      continue
    }
    const restoreSrc = entry.suspendedSrc
    const shouldPlay = entry.wasPlayingOnSuspend && canAutoPlay
    entry.suspendedSrc = ''
    entry.wasPlayingOnSuspend = false
    entry.srcAssigned = true
    entry.restored = getSavedVideoTime(entry.itemId) <= 0.18
    try {
      entry.video.src = restoreSrc
      entry.video.load()
      if (entry.onSrcAssigned) {
        const cb = entry.onSrcAssigned
        entry.onSrcAssigned = null
        cb()
      } else if (shouldPlay) {
        const p = entry.video.play()
        if (p && typeof p.catch === 'function') p.catch(() => {})
      }
    } catch { /* ignore */ }
  }
  for (const [src, entry] of detailVideoPool.entries()) {
    if (!entry.suspendedSrc) continue
    if (!entry.inUse || (entry.itemId && excluded.has(entry.itemId))) {
      cleanupVideoElement(entry.video)
      detailVideoPool.delete(src)
      continue
    }
    const restoreSrc = entry.suspendedSrc
    const shouldPlay = entry.wasPlayingOnSuspend && canAutoPlay
    entry.suspendedSrc = ''
    entry.wasPlayingOnSuspend = false
    try {
      entry.video.src = restoreSrc
      entry.video.load()
      if (shouldPlay) {
        const p = entry.video.play()
        if (p && typeof p.catch === 'function') p.catch(() => {})
      }
    } catch { /* ignore */ }
  }
}

export function releaseVideosForItems({ ids = [], urls = [] } = {}) {
  const idSet = new Set((ids || []).filter(Boolean))
  const urlSet = new Set((urls || []).filter(Boolean))
  if (!idSet.size && !urlSet.size) return
  for (let i = coldVideoQueue.length - 1; i >= 0; i -= 1) {
    const job = coldVideoQueue[i]
    if (idSet.has(job.entry?.itemId) || urlSet.has(job.src)) coldVideoQueue.splice(i, 1)
  }
  for (const [key, entry] of videoPool.entries()) {
    const attrSrc = entry.video?.getAttribute?.('src') || ''
    const propSrc = entry.video?.currentSrc || entry.video?.src || ''
    if (idSet.has(entry.itemId) || (attrSrc && urlSet.has(attrSrc)) || (propSrc && urlSet.has(propSrc))) {
      cancelColdVideoJob(entry)
      entry.inUse = false
      entry.ownerToken = null
      entry.onSrcAssigned = null
      cleanupVideoElement(entry.video)
      videoPool.delete(key)
    }
  }
  for (const [src, entry] of detailVideoPool.entries()) {
    if (urlSet.has(src) || (entry.itemId && idSet.has(entry.itemId))) {
      entry.inUse = false
      cleanupVideoElement(entry.video)
      detailVideoPool.delete(src)
    }
  }
}

export function clearDetailVideoPool() {
  if (detailSweepTimer) { globalThis.clearTimeout(detailSweepTimer); detailSweepTimer = 0 }
  detailVideoPool.forEach(e => cleanupVideoElement(e.video))
  detailVideoPool.clear()
}

export function clearGalleryVideoPool() {
  coldVideoQueue.length = 0
  if (coldVideoTimer) { globalThis.clearTimeout(coldVideoTimer); coldVideoTimer = 0 }
  videoPool.forEach(e => cleanupVideoElement(e.video))
  videoPool.clear()
  clearDetailVideoPool()
}
