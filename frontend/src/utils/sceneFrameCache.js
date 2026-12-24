const MAX_CACHED_FRAMES = 12
const MAX_SNAPSHOT_EDGE = 640
const POSTER_MAX_AGE_MS = 1500
const lastFrameCache = new Map()
const posterUrlCache = new Map()
let scratchCanvas = null
let tempSourceCanvas = null
let workerCacheSync = null

export function setSceneWorkerCacheSync(fn) {
  workerCacheSync = fn
}

function closeEntryBitmap(entry) {
  if (entry?.bitmap) try { entry.bitmap.close?.() } catch { /* ignore */ }
}

function getScratchCanvas(w, h) {
  if (typeof document === 'undefined') return null
  if (!scratchCanvas) scratchCanvas = document.createElement('canvas')
  if (scratchCanvas.width !== w) scratchCanvas.width = w
  if (scratchCanvas.height !== h) scratchCanvas.height = h
  return scratchCanvas
}

function getTempSourceCanvas(w, h) {
  if (typeof document === 'undefined') return null
  if (!tempSourceCanvas) tempSourceCanvas = document.createElement('canvas')
  if (tempSourceCanvas.width !== w) tempSourceCanvas.width = w
  if (tempSourceCanvas.height !== h) tempSourceCanvas.height = h
  return tempSourceCanvas
}

function putCachedEntry(id, entry) {
  const prev = lastFrameCache.get(id)
  if (prev && prev.bitmap !== entry.bitmap) closeEntryBitmap(prev)
  lastFrameCache.delete(id)
  lastFrameCache.set(id, entry)
  if (lastFrameCache.size > MAX_CACHED_FRAMES) {
    const oldest = lastFrameCache.keys().next().value
    if (oldest !== undefined) {
      closeEntryBitmap(lastFrameCache.get(oldest))
      lastFrameCache.delete(oldest)
      posterUrlCache.delete(oldest)
    }
  }
}

export function rememberSceneFrameBitmap(id, bitmap, width, height) {
  if (!id || !bitmap || width <= 0 || height <= 0 || Math.max(width, height) > 960) {
    try { bitmap?.close?.() } catch { /* ignore */ }
    return
  }
  putCachedEntry(id, { width, height, bitmap, rgba: null, at: performance.now() })
}

export function rememberSceneFrameRaw(id, frame) {
  if (!id || !frame || frame.width <= 0 || frame.height <= 0 || !frame.rgba || Math.max(frame.width, frame.height) > 960) return
  putCachedEntry(id, { width: frame.width, height: frame.height, rgba: frame.rgba, bitmap: null, at: performance.now() })
}

export function getCachedSceneFrame(id) {
  const hit = lastFrameCache.get(id)
  if (!hit) return null
  lastFrameCache.delete(id)
  lastFrameCache.set(id, hit)
  return hit
}

export function getCachedScenePosterUrl(id) {
  if (!id) return ''
  const frame = lastFrameCache.get(id)
  const cached = posterUrlCache.get(id)
  if (cached && (!frame || frame.at - cached.at <= POSTER_MAX_AGE_MS)) return cached.url
  if (!frame || typeof document === 'undefined') return cached?.url ?? ''
  try {
    const maxDim = Math.max(frame.width, frame.height)
    const scale = maxDim > MAX_SNAPSHOT_EDGE ? MAX_SNAPSHOT_EDGE / maxDim : 1
    const outW = Math.max(1, Math.round(frame.width * scale))
    const outH = Math.max(1, Math.round(frame.height * scale))
    const offscreen = getScratchCanvas(outW, outH)
    const ctx = offscreen?.getContext('2d', { alpha: false })
    if (!ctx) return cached?.url ?? ''
    if (frame.bitmap) {
      ctx.drawImage(frame.bitmap, 0, 0, outW, outH)
    } else if (outW === frame.width && outH === frame.height) {
      ctx.putImageData(new ImageData(frame.rgba, frame.width, frame.height), 0, 0)
    } else {
      const srcCanvas = getTempSourceCanvas(frame.width, frame.height)
      const srcCtx = srcCanvas?.getContext('2d', { alpha: false })
      if (!srcCtx) return cached?.url ?? ''
      srcCtx.putImageData(new ImageData(frame.rgba, frame.width, frame.height), 0, 0)
      ctx.drawImage(srcCanvas, 0, 0, outW, outH)
    }
    const url = offscreen.toDataURL('image/jpeg', 0.88)
    posterUrlCache.set(id, { url, at: frame.at })
    return url
  } catch {
    return cached?.url ?? ''
  }
}

export function evictSceneFrameCache(ids) {
  if (!ids) return
  const list = [...ids]
  for (const id of list) {
    closeEntryBitmap(lastFrameCache.get(id))
    lastFrameCache.delete(id)
    posterUrlCache.delete(id)
  }
  workerCacheSync?.({ type: 'evictCache', ids: list })
}

export function clearSceneFrameCache() {
  for (const entry of lastFrameCache.values()) closeEntryBitmap(entry)
  lastFrameCache.clear()
  posterUrlCache.clear()
  workerCacheSync?.({ type: 'clearCache' })
}
