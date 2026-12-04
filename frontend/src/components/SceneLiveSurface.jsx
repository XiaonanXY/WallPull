import { useEffect, useRef, useState } from 'react'
import { useIsPresent } from 'motion/react'
import { getCachedSceneFrame, rememberSceneFrameRaw } from '../utils/sceneFrameCache.js'

const FRAME_HEADER_BYTES = 12
const MAX_FRAME_PIXELS = 3840 * 2160
const CARD_MAX_EDGE = 768
const MAX_CONCURRENT_CARD_OPENS = 3
const SNAPSHOT_THROTTLE_MS = 1500
const EXPIRED_FRAME_SOURCE = Symbol('expired frame source')
const frameSources = new Map()
const pendingCardOpens = []
let nextLease = 0
let activeCardOpens = 0

function pumpCardOpenQueue() {
  while (activeCardOpens < MAX_CONCURRENT_CARD_OPENS && pendingCardOpens.length > 0) {
    const startNext = pendingCardOpens.shift()
    if (!startNext) break
    activeCardOpens += 1
    startNext()
  }
}

function enqueueCardOpen(run, highPriority = false) {
  let released = false, cancelled = false, started = false
  const release = () => {
    if (released) return
    released = true
    if (started) { activeCardOpens = Math.max(0, activeCardOpens - 1); pumpCardOpenQueue() }
  }
  const entry = () => {
    if (cancelled) { activeCardOpens = Math.max(0, activeCardOpens - 1); pumpCardOpenQueue(); return }
    started = true
    run(release)
  }
  if (highPriority) pendingCardOpens.unshift(entry)
  else pendingCardOpens.push(entry)
  pumpCardOpenQueue()
  return () => {
    cancelled = true
    const idx = pendingCardOpens.indexOf(entry)
    if (idx >= 0) pendingCardOpens.splice(idx, 1)
    release()
  }
}

function isAllowedFrameUrl(url) {
  if (url.origin === 'https://live-scene.wallpapervault') return true
  if (url.protocol === 'http:' && url.hostname === '127.0.0.1' && url.pathname.startsWith('/ls/')) return true
  return url.origin === globalThis.location.origin && url.pathname.startsWith('/live-scene/')
}

function renderSize(element, fit, ratio, interactive = false) {
  const dpr = globalThis.devicePixelRatio || 1
  // 1.5x+ supersampling keeps 230px gallery 2D line-art crisp while cutting RGBA upload bandwidth ~45% vs 2x/960px.
  const scale = interactive ? dpr : Math.min(Math.max(dpr * 1.35, 1.5), 2)
  let width = element.clientWidth, height = element.clientHeight
  if (fit === 'cover' && ratio > 0) {
    width = Math.max(width, height * ratio)
    height = Math.max(height, width / ratio)
  }
  let outW = Math.max(1, Math.ceil(width * scale))
  let outH = Math.max(1, Math.ceil(height * scale))
  if (!interactive) {
    const maxDim = Math.max(outW, outH)
    const limit = Math.max(CARD_MAX_EDGE, Math.ceil(Math.max(width, height) * dpr))
    if (maxDim > limit) {
      const k = limit / maxDim
      outW = Math.max(1, Math.round(outW * k))
      outH = Math.max(1, Math.round(outH * k))
    }
  }
  return { width: outW, height: outH }
}

function parseFrame(buffer) {
  if (buffer.byteLength < FRAME_HEADER_BYTES) throw new Error('Invalid scene frame header')
  const h = new DataView(buffer)
  const serial = h.getUint32(0, true), width = h.getUint32(4, true), height = h.getUint32(8, true)
  const pixels = width * height
  if (!serial || !pixels || pixels > MAX_FRAME_PIXELS || buffer.byteLength !== FRAME_HEADER_BYTES + pixels * 4) {
    throw new Error('Invalid scene frame dimensions')
  }
  return { serial, width, height, rgba: new Uint8ClampedArray(buffer, FRAME_HEADER_BYTES) }
}

function drawFrame({ width, height, rgba }, ctx) {
  if (ctx.canvas.width !== width) ctx.canvas.width = width
  if (ctx.canvas.height !== height) ctx.canvas.height = height
  ctx.putImageData(new ImageData(rgba, width, height), 0, 0)
}

function acquireFrameSource(url) {
  let source = frameSources.get(url.href)
  if (!source) {
    source = { url, subscribers: 0, latest: null, pending: null, lastRequest: -Infinity, expired: false, abort: new AbortController() }
    frameSources.set(url.href, source)
  }
  source.subscribers += 1
  return source
}

function releaseFrameSource(source) {
  if (--source.subscribers > 0) return
  frameSources.delete(source.url.href)
  source.abort.abort()
}

async function readFrame(source, after) {
  if (source.expired) return EXPIRED_FRAME_SOURCE
  if (source.latest && source.latest.serial !== after) return source.latest
  if (source.pending) return source.pending
  const now = performance.now()
  if (now - source.lastRequest < 25) return null
  source.lastRequest = now
  const url = new URL(source.url)
  url.searchParams.set('after', String(source.latest?.serial ?? 0))
  source.pending = fetch(url, { signal: source.abort.signal, cache: 'no-store' })
    .then(async res => {
      if (res.status === 410) { source.expired = true; return EXPIRED_FRAME_SOURCE }
      if (!res.ok) throw new Error(`Scene frame request returned ${res.status}`)
      if (res.status === 204) return null
      source.latest = parseFrame(await res.arrayBuffer())
      return source.latest
    })
    .finally(() => { source.pending = null })
  return source.pending
}

export default function SceneLiveSurface({ id, active, suspended = false, highPriority = false, revision, fit, ratio, interactive, transport, canvasRef, onState }) {
  const isPresent = useIsPresent()
  const surfaceRef = useRef(null)
  const onStateRef = useRef(onState)
  const paintedRef = useRef(false)
  const suspendedRef = useRef(suspended)
  const wakeRef = useRef(null)
  const snapshotRef = useRef(null)
  onStateRef.current = onState
  suspendedRef.current = suspended
  const [painted, setPainted] = useState(false)

  useEffect(() => {
    if (!canvasRef || !isPresent) return undefined
    const canvas = surfaceRef.current
    canvasRef.current = canvas
    return () => { if (canvasRef.current === canvas) canvasRef.current = null }
  }, [canvasRef, isPresent])

  useEffect(() => {
    if (suspended) snapshotRef.current?.()
    else wakeRef.current?.()
  }, [suspended])

  useEffect(() => {
    if (!active || !isPresent || !transport) return undefined
    const canvas = surfaceRef.current
    const ctx = canvas?.getContext('2d', { alpha: false })
    if (!ctx) { onStateRef.current?.({ id, status: 'error' }); return undefined }

    const cached = getCachedSceneFrame(id)
    if (cached && !paintedRef.current) {
      try { drawFrame(cached, ctx); paintedRef.current = true; setPainted(true) } catch { /* ignore */ }
    }

    let closed = false, releaseQueueSlot = null, cancelQueueEntry = null, lease = '', frameSource = null, fallbackUrl = null
    let animation = 0, delayTimer = 0, resizeTimer = 0, retryTimer = 0, serial = 0, retryCount = 0
    let reportedPlaying = false, dueAt = 0, lastSnapshotAt = 0, lastPointerAt = 0, requestedSize = null, resQuery = null, latestFrame = null
    const minInterval = interactive ? 33 : 55
    const notify = (status, aspectRatio) => onStateRef.current?.({ id, status, aspectRatio })

    const saveSnapshot = () => {
      if (latestFrame && Math.max(latestFrame.width, latestFrame.height) <= CARD_MAX_EDGE) {
        rememberSceneFrameRaw(id, latestFrame)
        lastSnapshotAt = performance.now()
      }
    }
    snapshotRef.current = saveSnapshot

    const clearFrameTimers = () => {
      if (delayTimer) { globalThis.clearTimeout(delayTimer); delayTimer = 0 }
      if (animation) { cancelAnimationFrame(animation); animation = 0 }
    }

    const scheduleTick = () => {
      if (closed || !frameSource || suspendedRef.current || animation || delayTimer || document.hidden) return
      const waitMs = dueAt - performance.now()
      if (waitMs > 6) {
        delayTimer = globalThis.setTimeout(() => {
          delayTimer = 0
          if (!closed && frameSource && !suspendedRef.current && !animation && !document.hidden) animation = requestAnimationFrame(tick)
        }, Math.floor(waitMs - 4))
      } else {
        animation = requestAnimationFrame(tick)
      }
    }
    wakeRef.current = scheduleTick

    const stopLease = () => {
      clearFrameTimers()
      fallbackUrl = null
      if (frameSource) { releaseFrameSource(frameSource); frameSource = null }
      if (lease) { transport.close(lease); lease = '' }
    }
    const finish = status => {
      if (status === 'static') { paintedRef.current = false; setPainted(false) }
      notify(status)
      stopLease()
    }
    const scheduleRetry = () => {
      if (closed || retryCount >= 2) { finish('error'); return }
      const delay = retryCount++ === 0 ? 650 : 1600
      reportedPlaying = false
      stopLease()
      globalThis.clearTimeout(retryTimer)
      retryTimer = globalThis.setTimeout(() => { retryTimer = 0; if (!closed) open() }, delay)
    }

    function open(onSettled = null) {
      const key = `${transport.revision}-${revision}-${globalThis.crypto?.randomUUID?.() || String(++nextLease)}`
      lease = key; serial = 0
      requestedSize = renderSize(canvas, fit, ratio, interactive)
      notify(paintedRef.current ? 'playing' : 'loading', paintedRef.current ? canvas.width / canvas.height : undefined)
      const ok = transport.open({ id, lease: key, ...requestedSize }, result => {
        onSettled?.()
        if (closed || lease !== key) return
        if (result.status === 'static') { finish('static'); return }
        if (result.status !== 'live') { scheduleRetry(); return }
        try {
          const url = new URL(result.frameUrl, globalThis.location.href)
          if (!isAllowedFrameUrl(url)) throw new Error('Invalid scene frame URL')
          fallbackUrl = null
          if (result.fallbackFrameUrl && result.fallbackFrameUrl !== result.frameUrl) {
            const fb = new URL(result.fallbackFrameUrl, globalThis.location.href)
            if (isAllowedFrameUrl(fb)) fallbackUrl = fb
          }
          frameSource = acquireFrameSource(url)
          scheduleTick()
        } catch { scheduleRetry() }
      })
      if (!ok) { lease = ''; onSettled?.() }
    }

    async function tick(now) {
      animation = 0
      if (closed || !frameSource || suspendedRef.current || document.hidden) return
      if (now < dueAt) { scheduleTick(); return }
      dueAt = now + minInterval
      const reqSrc = frameSource
      try {
        const frame = await readFrame(reqSrc, serial)
        if (closed || frameSource !== reqSrc) return
        if (frame === EXPIRED_FRAME_SOURCE) { scheduleRetry(); return }
        if (frame && frame.serial !== serial) {
          serial = frame.serial
          latestFrame = frame
          drawFrame(frame, ctx)
          retryCount = 0
          if (!reportedPlaying) {
            reportedPlaying = true; paintedRef.current = true; setPainted(true)
            notify('playing', canvas.width / canvas.height)
            saveSnapshot()
          } else if (now - lastSnapshotAt >= SNAPSHOT_THROTTLE_MS) {
            saveSnapshot()
          }
        }
        scheduleTick()
      } catch {
        if (closed || frameSource !== reqSrc) return
        if (fallbackUrl && reqSrc.url.href !== fallbackUrl.href) {
          const fb = fallbackUrl
          fallbackUrl = null
          releaseFrameSource(frameSource)
          frameSource = acquireFrameSource(fb)
          dueAt = 0
          scheduleTick()
          return
        }
        scheduleRetry()
      }
    }

    const movePointer = e => {
      if (!lease || !frameSource || e.timeStamp - lastPointerAt < 33) return
      lastPointerAt = e.timeStamp
      const r = canvas.getBoundingClientRect()
      if (r.width && r.height) transport.pointer({ lease, x: ((e.clientX - r.left) / r.width) * 2 - 1, y: 1 - ((e.clientY - r.top) / r.height) * 2 })
    }
    const resetPointer = () => { if (lease && frameSource) transport.pointer({ lease, x: -10, y: -10 }) }
    const scheduleResize = () => {
      globalThis.clearTimeout(resizeTimer)
      resizeTimer = globalThis.setTimeout(() => {
        if (closed || !lease) return
        const size = renderSize(canvas, fit, ratio, interactive)
        if (size.width !== requestedSize.width || size.height !== requestedSize.height) { requestedSize = size; transport.resize({ lease, ...size }) }
      }, interactive ? 120 : 520)
    }
    const watchResolution = () => {
      resQuery?.removeEventListener('change', watchResolution)
      resQuery = globalThis.matchMedia?.(`(resolution: ${globalThis.devicePixelRatio || 1}dppx)`)
      resQuery?.addEventListener('change', watchResolution)
      scheduleResize()
    }
    const onVis = () => {
      if (document.hidden) clearFrameTimers()
      else scheduleTick()
    }

    let openTimer = 0
    if (interactive) open()
    else {
      openTimer = globalThis.setTimeout(() => {
        openTimer = 0
        if (!closed) {
          cancelQueueEntry = enqueueCardOpen(release => {
            releaseQueueSlot = release
            if (closed) release()
            else open(release)
          }, highPriority)
        }
      }, 45)
    }

    const ro = new ResizeObserver(scheduleResize)
    ro.observe(canvas)
    globalThis.addEventListener('resize', scheduleResize, { passive: true })
    document.addEventListener('visibilitychange', onVis)
    watchResolution()
    const surface = canvas.parentElement
    if (interactive) {
      surface?.addEventListener('pointermove', movePointer, { passive: true })
      surface?.addEventListener('pointerleave', resetPointer)
    }
    return () => {
      saveSnapshot()
      closed = true
      wakeRef.current = snapshotRef.current = null
      globalThis.clearTimeout(openTimer); globalThis.clearTimeout(retryTimer); globalThis.clearTimeout(resizeTimer)
      clearFrameTimers()
      cancelQueueEntry?.(); releaseQueueSlot?.(); ro.disconnect()
      globalThis.removeEventListener('resize', scheduleResize)
      document.removeEventListener('visibilitychange', onVis)
      resQuery?.removeEventListener('change', watchResolution)
      if (interactive) {
        surface?.removeEventListener('pointermove', movePointer)
        surface?.removeEventListener('pointerleave', resetPointer)
      }
      stopLease()
    }
  }, [active, fit, highPriority, id, interactive, isPresent, ratio, revision, transport])

  return (
    <canvas
      ref={surfaceRef}
      className={`scene-live-frame pointer-events-none absolute inset-0 z-[2] h-full w-full ${painted ? '' : 'invisible'}`}
      style={{ objectFit: fit }}
      aria-hidden="true"
    />
  )
}
