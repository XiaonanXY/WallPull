const MAX_CACHED_FRAMES = 32
const lastFrameCache = new Map()
const posterUrlCache = new Map()

export function rememberSceneFrame(id, width, height, rgba) {
  if (!id || width <= 0 || height <= 0 || !rgba?.byteLength) return
  if (lastFrameCache.has(id)) {
    lastFrameCache.delete(id)
  }
  // Copy bytes so pooled/detached ArrayBuffers cannot corrupt cached posters
  lastFrameCache.set(id, { width, height, rgba: new Uint8ClampedArray(rgba) })
  posterUrlCache.delete(id)
  if (lastFrameCache.size > MAX_CACHED_FRAMES) {
    const oldest = lastFrameCache.keys().next().value
    if (oldest !== undefined) {
      lastFrameCache.delete(oldest)
      posterUrlCache.delete(oldest)
    }
  }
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
  const cachedUrl = posterUrlCache.get(id)
  if (cachedUrl) return cachedUrl
  const frame = lastFrameCache.get(id)
  if (!frame || typeof document === 'undefined') return ''
  try {
    const offscreen = document.createElement('canvas')
    offscreen.width = frame.width
    offscreen.height = frame.height
    const ctx = offscreen.getContext('2d', { alpha: false })
    if (!ctx) return ''
    ctx.putImageData(new ImageData(frame.rgba, frame.width, frame.height), 0, 0)
    const dataUrl = offscreen.toDataURL('image/jpeg', 0.9)
    posterUrlCache.set(id, dataUrl)
    return dataUrl
  } catch {
    return ''
  }
}
