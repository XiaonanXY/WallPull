const MAX_CONCURRENT_SNIFFS = 4
const colorCache = new Map()
const pending = new Set()
let scratchCtx = null
let activeRunGeneration = 0

export function resetColorCache() {
  activeRunGeneration += 1
  colorCache.clear()
  pending.clear()
}

function getScratchContext() {
  if (!scratchCtx && typeof document !== 'undefined') {
    const c = document.createElement('canvas')
    c.width = c.height = 16
    scratchCtx = c.getContext('2d', { willReadFrequently: true })
  }
  return scratchCtx
}

function classifyRgbPixels(data) {
  const counts = { dark: 0, light: 0, blue: 0, purple: 0, green: 0, warm: 0 }
  let totalLuma = 0, chromaPixels = 0
  const pixelCount = data.length / 4

  for (let i = 0; i < data.length; i += 4) {
    const r = data[i] / 255, g = data[i + 1] / 255, b = data[i + 2] / 255
    const max = Math.max(r, g, b), min = Math.min(r, g, b), delta = max - min, l = (max + min) / 2
    totalLuma += l
    const s = delta < 0.12 ? 0 : l > 0.5 ? delta / (2 - max - min) : delta / (max + min)
    if (s < 0.16) { if (l < 0.28) counts.dark += 1; else if (l > 0.78) counts.light += 1; continue }
    chromaPixels += 1
    const hue = (max === r ? (g - b) / delta + (g < b ? 6 : 0) : max === g ? (b - r) / delta + 2 : (r - g) / delta + 4) * 60
    if (hue >= 335 || hue < 55) counts.warm += 1.25
    else if (hue < 168) counts.green += 1.25
    else if (hue < 252) counts.blue += 1.25
    else counts.purple += 1.25
  }

  const avgLuma = totalLuma / Math.max(1, pixelCount)
  if (chromaPixels < pixelCount * 0.22) {
    if (avgLuma < 0.34) return 'dark'
    if (avgLuma > 0.72) return 'light'
  }
  let bestKey = avgLuma < 0.4 ? 'dark' : 'light', bestScore = -1
  for (const [key, score] of Object.entries(counts)) if (score > bestScore) { bestScore = score; bestKey = key }
  return bestKey
}

export function getCachedColorBucket(itemOrId) {
  if (itemOrId && typeof itemOrId === 'object') return itemOrId.colorBucket || colorCache.get(itemOrId.id) || null
  return colorCache.get(itemOrId) ?? null
}

export function sniffWallpaperColors(items, onUpdated) {
  if (!Array.isArray(items) || !items.length) { onUpdated?.({ indexed: 0, total: 0, running: false, changed: false }); return () => {} }
  let preIndexed = 0
  const queue = []
  for (const item of items) {
    if (!item?.id) continue
    if (item.colorBucket) { colorCache.set(item.id, item.colorBucket); preIndexed += 1; continue }
    if (colorCache.has(item.id)) { preIndexed += 1; continue }
    const url = item.previewUrl || (item.type !== 'video' ? item.mediaUrl : '')
    if (!pending.has(item.id) && url) queue.push({ item, url })
  }
  const total = items.length
  if (!queue.length) { onUpdated?.({ indexed: preIndexed, total, running: false, changed: false }); return () => {} }

  const gen = ++activeRunGeneration, inRunPending = new Set()
  let disposed = false, idleHandle = 0, timeoutHandle = 0, runNotifyTimer = 0, index = 0, inFlight = 0, doneCount = preIndexed
  const isActive = () => !disposed && activeRunGeneration === gen
  onUpdated?.({ indexed: doneCount, total, running: true, changed: false })

  const emitProgress = immediate => {
    if (!onUpdated || !isActive()) return
    const fire = () => { runNotifyTimer = 0; if (isActive()) onUpdated({ indexed: Math.min(total, doneCount), total, running: inRunPending.size > 0 || index < queue.length, changed: true }) }
    if (immediate) { if (runNotifyTimer) { globalThis.clearTimeout(runNotifyTimer); runNotifyTimer = 0 } fire() }
    else if (!runNotifyTimer) runNotifyTimer = globalThis.setTimeout(fire, 180)
  }

  const schedulePump = () => {
    if (idleHandle || timeoutHandle || !isActive()) return
    if (typeof globalThis.requestIdleCallback === 'function') idleHandle = globalThis.requestIdleCallback(pump, { timeout: 600 })
    else timeoutHandle = globalThis.setTimeout(pump, 32)
  }

  const pump = () => {
    idleHandle = timeoutHandle = 0
    if (!isActive()) return
    while (inFlight < MAX_CONCURRENT_SNIFFS && index < queue.length) {
      const { item, url } = queue[index++]
      pending.add(item.id); inRunPending.add(item.id); inFlight += 1
      const img = new Image()
      img.crossOrigin = 'anonymous'; img.decoding = 'async'
      const finish = ok => {
        pending.delete(item.id); inRunPending.delete(item.id); inFlight -= 1
        if (!isActive()) return
        if (ok) {
          try {
            const ctx = getScratchContext()
            if (ctx) { ctx.clearRect(0, 0, 16, 16); ctx.drawImage(img, 0, 0, 16, 16); colorCache.set(item.id, classifyRgbPixels(ctx.getImageData(0, 0, 16, 16).data)) }
          } catch { /* cross-origin ignored */ }
        }
        doneCount += 1
        emitProgress(inRunPending.size === 0 && index >= queue.length)
        if (index < queue.length) schedulePump()
      }
      img.onload = () => finish(true); img.onerror = () => finish(false); img.src = url
    }
  }
  schedulePump()

  return () => {
    disposed = true
    inRunPending.forEach(id => pending.delete(id)); inRunPending.clear()
    if (runNotifyTimer) globalThis.clearTimeout(runNotifyTimer)
    if (idleHandle && typeof globalThis.cancelIdleCallback === 'function') globalThis.cancelIdleCallback(idleHandle)
    if (timeoutHandle) globalThis.clearTimeout(timeoutHandle)
  }
}
