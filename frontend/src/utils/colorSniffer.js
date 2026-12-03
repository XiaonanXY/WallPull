const MAX_CONCURRENT_SNIFFS = 4
const colorCache = new Map()
const pending = new Set()

let scratchCanvas = null
let scratchCtx = null
let activeRunGeneration = 0

export function resetColorCache() {
  activeRunGeneration += 1
  colorCache.clear()
  pending.clear()
}

function getScratchContext() {
  if (!scratchCtx && typeof document !== 'undefined') {
    scratchCanvas = document.createElement('canvas')
    scratchCanvas.width = 16
    scratchCanvas.height = 16
    scratchCtx = scratchCanvas.getContext('2d', { willReadFrequently: true })
  }
  return scratchCtx
}

function classifyRgbPixels(data) {
  const counts = { dark: 0, light: 0, blue: 0, purple: 0, green: 0, warm: 0 }
  let totalLuma = 0
  let chromaPixels = 0
  const pixelCount = data.length / 4

  for (let i = 0; i < data.length; i += 4) {
    const r = data[i] / 255
    const g = data[i + 1] / 255
    const b = data[i + 2] / 255
    const max = Math.max(r, g, b)
    const min = Math.min(r, g, b)
    const delta = max - min
    const l = (max + min) / 2
    totalLuma += l

    if (delta < 0.12) {
      if (l < 0.28) counts.dark += 1
      else if (l > 0.78) counts.light += 1
      continue
    }

    const s = l > 0.5 ? delta / (2 - max - min) : delta / (max + min)
    if (s < 0.16) {
      if (l < 0.28) counts.dark += 1
      else if (l > 0.78) counts.light += 1
      continue
    }

    chromaPixels += 1
    let hue = 0
    if (max === r) hue = ((g - b) / delta + (g < b ? 6 : 0)) * 60
    else if (max === g) hue = ((b - r) / delta + 2) * 60
    else hue = ((r - g) / delta + 4) * 60

    if (hue >= 335 || hue < 55) counts.warm += 1.25
    else if (hue >= 55 && hue < 168) counts.green += 1.25
    else if (hue >= 168 && hue < 252) counts.blue += 1.25
    else counts.purple += 1.25
  }

  const avgLuma = totalLuma / Math.max(1, pixelCount)
  if (chromaPixels < pixelCount * 0.22) {
    if (avgLuma < 0.34) return 'dark'
    if (avgLuma > 0.72) return 'light'
  }

  let bestKey = avgLuma < 0.4 ? 'dark' : 'light'
  let bestScore = -1
  for (const [key, score] of Object.entries(counts)) {
    if (score > bestScore) {
      bestScore = score
      bestKey = key
    }
  }
  return bestKey
}

export function getCachedColorBucket(itemOrId) {
  if (itemOrId && typeof itemOrId === 'object') {
    if (itemOrId.colorBucket) return itemOrId.colorBucket
    return colorCache.get(itemOrId.id) ?? null
  }
  return colorCache.get(itemOrId) ?? null
}

export function sniffWallpaperColors(items, onUpdated) {
  const gen = ++activeRunGeneration
  let disposed = false
  let idleHandle = null
  let timeoutHandle = null
  const inRunPending = new Set()

  if (!Array.isArray(items) || items.length === 0) {
    onUpdated?.({ indexed: 0, total: 0, running: false })
    return () => {
      disposed = true
    }
  }

  let preIndexed = 0
  const queue = []
  for (const item of items) {
    if (!item?.id) continue
    if (item.colorBucket) {
      colorCache.set(item.id, item.colorBucket)
      preIndexed += 1
      continue
    }
    if (colorCache.has(item.id)) {
      preIndexed += 1
      continue
    }
    const thumbUrl = item.previewUrl || (item.type !== 'video' ? item.mediaUrl : '')
    if (!pending.has(item.id) && thumbUrl) {
      queue.push({ item, url: thumbUrl })
    }
  }

  const total = items.length
  if (queue.length === 0) {
    onUpdated?.({ indexed: preIndexed, total, running: false })
    return () => {
      disposed = true
    }
  }

  let doneCount = preIndexed
  onUpdated?.({ indexed: doneCount, total, running: true })

  let index = 0
  let inFlight = 0
  let runNotifyTimer = null
  const isActive = () => !disposed && activeRunGeneration === gen

  const emitProgress = immediate => {
    if (!onUpdated || !isActive()) return
    const fire = () => {
      runNotifyTimer = null
      if (!isActive()) return
      onUpdated({
        indexed: Math.min(total, doneCount),
        total,
        running: inRunPending.size > 0 || index < queue.length,
      })
    }
    if (immediate) {
      if (runNotifyTimer) {
        globalThis.clearTimeout(runNotifyTimer)
        runNotifyTimer = null
      }
      fire()
      return
    }
    if (!runNotifyTimer) {
      runNotifyTimer = globalThis.setTimeout(fire, 180)
    }
  }

  const schedulePump = () => {
    if (idleHandle || timeoutHandle || !isActive()) return
    if (typeof globalThis.requestIdleCallback === 'function') {
      idleHandle = globalThis.requestIdleCallback(pump, { timeout: 600 })
    } else {
      timeoutHandle = globalThis.setTimeout(pump, 32)
    }
  }

  const pump = () => {
    idleHandle = null
    timeoutHandle = null
    if (!isActive()) return

    while (inFlight < MAX_CONCURRENT_SNIFFS && index < queue.length) {
      const { item, url } = queue[index++]
      pending.add(item.id)
      inRunPending.add(item.id)
      inFlight += 1
      const img = new Image()
      img.crossOrigin = 'anonymous'
      img.decoding = 'async'
      const finish = ok => {
        pending.delete(item.id)
        inRunPending.delete(item.id)
        inFlight -= 1
        if (!isActive()) return
        if (ok) {
          try {
            const ctx = getScratchContext()
            if (ctx) {
              ctx.clearRect(0, 0, 16, 16)
              ctx.drawImage(img, 0, 0, 16, 16)
              const pixels = ctx.getImageData(0, 0, 16, 16).data
              colorCache.set(item.id, classifyRgbPixels(pixels))
            }
          } catch {
            // Cross-origin fallback ignored silently
          }
        }
        doneCount += 1
        const allDone = inRunPending.size === 0 && index >= queue.length
        emitProgress(allDone)
        if (index < queue.length) {
          schedulePump()
        }
      }
      img.onload = () => finish(true)
      img.onerror = () => finish(false)
      img.src = url
    }
  }

  schedulePump()

  return () => {
    disposed = true
    for (const id of inRunPending) pending.delete(id)
    inRunPending.clear()
    if (runNotifyTimer) {
      globalThis.clearTimeout(runNotifyTimer)
      runNotifyTimer = null
    }
    if (idleHandle && typeof globalThis.cancelIdleCallback === 'function') {
      globalThis.cancelIdleCallback(idleHandle)
    }
    if (timeoutHandle) {
      globalThis.clearTimeout(timeoutHandle)
    }
  }
}
