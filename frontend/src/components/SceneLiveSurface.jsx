import { useEffect, useRef, useState } from 'react'
import { useIsPresent } from 'motion/react'
import { getCachedSceneFrame, rememberSceneFrame } from '../utils/sceneFrameCache.js'

const FRAME_HEADER_BYTES = 12
const MAX_FRAME_PIXELS = 3840 * 2160
const CARD_MAX_EDGE = 840
const CARD_MIN_SCALE = 2
const CARD_OPEN_INITIAL_DELAY_MS = 45
const MAX_CONCURRENT_CARD_OPENS = 3
const RESIZE_DEBOUNCE_MS = 520
const EXPIRED_FRAME_SOURCE = Symbol('expired frame source')
const frameSources = new Map()
let nextLease = 0
let activeCardOpens = 0
const pendingCardOpens = []

function pumpCardOpenQueue() {
  while (activeCardOpens < MAX_CONCURRENT_CARD_OPENS && pendingCardOpens.length > 0) {
    const startNext = pendingCardOpens.shift()
    if (!startNext) break
    activeCardOpens += 1
    startNext()
  }
}

function enqueueCardOpen(run, highPriority = false) {
  let released = false
  let cancelled = false
  let started = false
  const release = () => {
    if (released) return
    released = true
    if (started) {
      activeCardOpens = Math.max(0, activeCardOpens - 1)
      pumpCardOpenQueue()
    }
  }
  const entry = () => {
    if (cancelled) {
      activeCardOpens = Math.max(0, activeCardOpens - 1)
      pumpCardOpenQueue()
      return
    }
    started = true
    run(release)
  }
  if (highPriority) {
    pendingCardOpens.unshift(entry)
  } else {
    pendingCardOpens.push(entry)
  }
  pumpCardOpenQueue()
  return () => {
    cancelled = true
    const idx = pendingCardOpens.indexOf(entry)
    if (idx >= 0) pendingCardOpens.splice(idx, 1)
    release()
  }
}

function renderSize(element, fit, ratio, interactive = false) {
  const dpr = globalThis.devicePixelRatio || 1
  const scale = interactive ? dpr : Math.max(dpr, CARD_MIN_SCALE)
  let width = element.clientWidth
  let height = element.clientHeight
  if (fit === 'cover' && ratio > 0) {
    width = Math.max(width, height * ratio)
    height = Math.max(height, width / ratio)
  }
  let outW = Math.max(1, Math.ceil(width * scale))
  let outH = Math.max(1, Math.ceil(height * scale))
  if (!interactive) {
    const maxDim = Math.max(outW, outH)
    if (maxDim > CARD_MAX_EDGE) {
      const k = CARD_MAX_EDGE / maxDim
      outW = Math.max(1, Math.round(outW * k))
      outH = Math.max(1, Math.round(outH * k))
    }
  }
  return { width: outW, height: outH }
}

function parseFrame(buffer) {
  if (buffer.byteLength < FRAME_HEADER_BYTES) throw new Error('Invalid scene frame header')
  const header = new DataView(buffer)
  const serial = header.getUint32(0, true)
  const width = header.getUint32(4, true)
  const height = header.getUint32(8, true)
  const pixels = width * height
  if (!serial || !pixels || pixels > MAX_FRAME_PIXELS || buffer.byteLength !== FRAME_HEADER_BYTES + pixels * 4) {
    throw new Error('Invalid scene frame dimensions')
  }
  return { serial, width, height, rgba: new Uint8ClampedArray(buffer, FRAME_HEADER_BYTES) }
}

function drawFrame({ width, height, rgba }, context) {
  const canvas = context.canvas
  if (canvas.width !== width) canvas.width = width
  if (canvas.height !== height) canvas.height = height
  context.putImageData(new ImageData(rgba, width, height), 0, 0)
}

// A selected card and its detail use the same native stream. Share the read, even
// when each canvas presents frames at a different rate.
function acquireFrameSource(url) {
  const key = url.href
  let source = frameSources.get(key)
  if (!source) {
    source = { url, subscribers: 0, latest: null, pending: null, lastRequest: -Infinity, expired: false, abort: new AbortController() }
    frameSources.set(key, source)
  }
  source.subscribers += 1
  return source
}

function releaseFrameSource(source) {
  source.subscribers -= 1
  if (source.subscribers > 0) return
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
  source.pending = fetch(url, { signal: source.abort.signal, cache: 'no-store' }).then(async response => {
    if (response.status === 410) {
      source.expired = true
      return EXPIRED_FRAME_SOURCE
    }
    if (!response.ok) throw new Error(`Scene frame request returned ${response.status}`)
    if (response.status === 204) return null
    source.latest = parseFrame(await response.arrayBuffer())
    return source.latest
  }).finally(() => {
    source.pending = null
  })
  return source.pending
}

export default function SceneLiveSurface({
  id,
  active,
  suspended = false,
  highPriority = false,
  revision,
  fit,
  ratio,
  interactive,
  transport,
  canvasRef,
  onState,
}) {
  const isPresent = useIsPresent()
  const surfaceRef = useRef(null)
  const onStateRef = useRef(onState)
  const paintedRef = useRef(false)
  const suspendedRef = useRef(suspended)
  onStateRef.current = onState
  suspendedRef.current = suspended
  const [painted, setPainted] = useState(false)

  useEffect(() => {
    if (!canvasRef || !isPresent) return undefined
    const canvas = surfaceRef.current
    canvasRef.current = canvas
    return () => {
      if (canvasRef.current === canvas) canvasRef.current = null
    }
  }, [canvasRef, isPresent])

  useEffect(() => {
    if (!active || !isPresent || !transport) return undefined
    const canvas = surfaceRef.current
    const context = canvas?.getContext('2d', { alpha: false })
    if (!context) {
      onStateRef.current?.({ id, status: 'error' })
      return undefined
    }

    const cachedFrame = getCachedSceneFrame(id)
    if (cachedFrame && !paintedRef.current) {
      try {
        drawFrame(cachedFrame, context)
        paintedRef.current = true
        setPainted(true)
      } catch {
        // ignore stale cached frame errors
      }
    }

    let closed = false
    let releaseQueueSlot = null
    let cancelQueueEntry = null
    let lease = ''
    let frameSource = null
    let animation = 0
    let resizeTimer = 0
    let retryTimer = 0
    let serial = 0
    let retryCount = 0
    let reportedPlaying = false
    let dueAt = 0
    let lastPointerAt = 0
    let requestedSize = null
    let resolutionQuery = null
    const minimumInterval = interactive ? 25 : 45
    const notify = (status, aspectRatio) => onStateRef.current?.({ id, status, aspectRatio })

    function stopLease() {
      if (frameSource) releaseFrameSource(frameSource)
      frameSource = null
      if (lease) transport.close(lease)
      lease = ''
    }

    function finish(status) {
      if (status === 'static') {
        paintedRef.current = false
        setPainted(false)
      }
      notify(status)
      stopLease()
    }

    function scheduleRetry() {
      if (closed || retryCount >= 2) {
        finish('error')
        return
      }
      const delay = retryCount === 0 ? 650 : 1600
      retryCount += 1
      reportedPlaying = false
      stopLease()
      globalThis.clearTimeout(retryTimer)
      retryTimer = globalThis.setTimeout(() => {
        retryTimer = 0
        if (!closed) open()
      }, delay)
    }

    function open(onSettled = null) {
      const nonce = globalThis.crypto?.randomUUID?.() || String(++nextLease)
      const key = `${transport.revision}-${revision}-${nonce}`
      lease = key
      serial = 0
      requestedSize = renderSize(canvas, fit, ratio, interactive)
      if (paintedRef.current) notify('playing', canvas.width / canvas.height)
      else notify('loading')
      const opened = transport.open({ id, lease: key, ...requestedSize }, result => {
        onSettled?.()
        if (closed || lease !== key) return
        if (result.status === 'static') {
          finish('static')
          return
        }
        if (result.status !== 'live') {
          scheduleRetry()
          return
        }
        try {
          const url = new URL(result.frameUrl, globalThis.location.href)
          if (url.origin !== 'https://live-scene.wallpapervault'
            && (url.origin !== globalThis.location.origin || !url.pathname.startsWith('/live-scene/'))) {
            throw new Error('Invalid scene frame URL')
          }
          frameSource = acquireFrameSource(url)
          animation = requestAnimationFrame(tick)
        } catch {
          scheduleRetry()
        }
      })
      if (!opened) {
        lease = ''
        onSettled?.()
      }
    }

    async function tick(now) {
      if (closed || !frameSource) return
      if (suspendedRef.current) {
        // Keep the last rendered live frame painted behind modals with 0 polling overhead.
        dueAt = now + 180
        animation = requestAnimationFrame(tick)
        return
      }
      if (now < dueAt) {
        animation = requestAnimationFrame(tick)
        return
      }
      dueAt = now + minimumInterval
      const requestedSource = frameSource
      try {
        const frame = await readFrame(requestedSource, serial)
        if (closed || frameSource !== requestedSource) return
        if (frame === EXPIRED_FRAME_SOURCE) {
          scheduleRetry()
          return
        }
        if (frame && frame.serial !== serial) {
          serial = frame.serial
          drawFrame(frame, context)
          rememberSceneFrame(id, frame.width, frame.height, frame.rgba)
          retryCount = 0
          if (!reportedPlaying) {
            reportedPlaying = true
            paintedRef.current = true
            setPainted(true)
            notify('playing', canvas.width / canvas.height)
          }
        }
        animation = requestAnimationFrame(tick)
      } catch {
        if (!closed && frameSource === requestedSource) scheduleRetry()
      }
    }

    function movePointer(event) {
      if (!lease || !frameSource || event.timeStamp - lastPointerAt < 33) return
      lastPointerAt = event.timeStamp
      const rect = canvas.getBoundingClientRect()
      if (!rect.width || !rect.height) return
      transport.pointer({
        lease,
        x: (event.clientX - rect.left) / rect.width * 2 - 1,
        y: 1 - (event.clientY - rect.top) / rect.height * 2,
      })
    }

    function resetPointer() {
      if (lease && frameSource) transport.pointer({ lease, x: -10, y: -10 })
    }

    function scheduleResize() {
      globalThis.clearTimeout(resizeTimer)
      resizeTimer = globalThis.setTimeout(() => {
        if (closed || !lease) return
        const size = renderSize(canvas, fit, ratio, interactive)
        if (size.width === requestedSize.width && size.height === requestedSize.height) return
        requestedSize = size
        transport.resize({ lease, ...size })
      }, interactive ? 120 : RESIZE_DEBOUNCE_MS)
    }

    function watchResolution() {
      resolutionQuery?.removeEventListener('change', watchResolution)
      resolutionQuery = globalThis.matchMedia?.(`(resolution: ${globalThis.devicePixelRatio || 1}dppx)`)
      resolutionQuery?.addEventListener('change', watchResolution)
      scheduleResize()
    }

    let openTimer = 0
    if (interactive) {
      open()
    } else {
      openTimer = globalThis.setTimeout(() => {
        openTimer = 0
        if (closed) return
        cancelQueueEntry = enqueueCardOpen(release => {
          releaseQueueSlot = release
          if (closed) {
            release()
            return
          }
          open(release)
        }, highPriority)
      }, CARD_OPEN_INITIAL_DELAY_MS)
    }
    const observer = new ResizeObserver(scheduleResize)
    observer.observe(canvas)
    globalThis.addEventListener('resize', scheduleResize, { passive: true })
    watchResolution()
    const surface = canvas.parentElement
    if (interactive) {
      surface?.addEventListener('pointermove', movePointer, { passive: true })
      surface?.addEventListener('pointerleave', resetPointer)
    }
    return () => {
      closed = true
      globalThis.clearTimeout(openTimer)
      globalThis.clearTimeout(retryTimer)
      cancelQueueEntry?.()
      releaseQueueSlot?.()
      cancelAnimationFrame(animation)
      globalThis.clearTimeout(resizeTimer)
      observer.disconnect()
      globalThis.removeEventListener('resize', scheduleResize)
      resolutionQuery?.removeEventListener('change', watchResolution)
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
