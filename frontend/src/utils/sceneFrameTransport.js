export const FRAME_HEADER_BYTES = 12
export const MAX_FRAME_PIXELS = 3840 * 2160
export const EXPIRED_FRAME_SOURCE = Symbol('expired frame source')

export function parseSceneFrame(buffer, clamped = false) {
  if (buffer.byteLength < FRAME_HEADER_BYTES) throw new Error('Invalid scene frame header')
  const h = new DataView(buffer)
  const serial = h.getUint32(0, true)
  const width = h.getUint32(4, true)
  const height = h.getUint32(8, true)
  const pixels = width * height
  if (!serial || !pixels || pixels > MAX_FRAME_PIXELS || buffer.byteLength !== FRAME_HEADER_BYTES + pixels * 4) {
    throw new Error('Invalid scene frame dimensions')
  }
  const rgba = clamped
    ? new Uint8ClampedArray(buffer, FRAME_HEADER_BYTES, pixels * 4)
    : new Uint8Array(buffer, FRAME_HEADER_BYTES, pixels * 4)
  return { serial, width, height, rgba }
}

export function createFrameSourcePool({ clamped = false } = {}) {
  const sources = new Map()
  return {
    acquire(hrefOrUrl) {
      const href = typeof hrefOrUrl === 'string' ? hrefOrUrl : hrefOrUrl.href
      let source = sources.get(href)
      if (!source) {
        source = { href, url: hrefOrUrl, subscribers: 0, latest: null, pending: null, lastRequest: -Infinity, expired: false, abort: new AbortController() }
        sources.set(href, source)
      }
      source.subscribers += 1
      return source
    },
    release(source) {
      if (!source || --source.subscribers > 0) return
      sources.delete(source.href)
      source.abort.abort()
    },
    fetchFrame(source, after) {
      if (source.expired) return Promise.resolve(EXPIRED_FRAME_SOURCE)
      if (source.latest && source.latest.serial !== after) return Promise.resolve(source.latest)
      if (source.pending) return source.pending
      const now = performance.now()
      if (now - source.lastRequest < 8) return Promise.resolve(null)
      source.lastRequest = now
      const sep = source.href.includes('?') ? '&' : '?'
      source.pending = fetch(`${source.href}${sep}after=${source.latest?.serial ?? 0}`, { signal: source.abort.signal, cache: 'no-store' })
        .then(async res => {
          if (res.status === 410) { source.expired = true; return EXPIRED_FRAME_SOURCE }
          if (!res.ok) throw new Error(`HTTP ${res.status}`)
          if (res.status === 204) return null
          source.latest = parseSceneFrame(await res.arrayBuffer(), clamped)
          return source.latest
        })
        .finally(() => { source.pending = null })
      return source.pending
    },
  }
}
