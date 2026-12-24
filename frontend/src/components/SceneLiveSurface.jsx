import { useEffect, useRef, useState } from 'react'
import { useIsPresent } from 'motion/react'
import {
  getCachedSceneFrame,
  rememberSceneFrameBitmap,
  rememberSceneFrameRaw,
  setSceneWorkerCacheSync,
} from '../utils/sceneFrameCache.js'
import { EXPIRED_FRAME_SOURCE, createFrameSourcePool } from '../utils/sceneFrameTransport.js'

const CARD_MIN_EDGE = 768
const CARD_DEFAULT_EDGE = 896
const CARD_MAX_EDGE = 960
const INTERACTIVE_MAX_EDGE = 2560
const MAX_CONCURRENT_CARD_OPENS = 4
const SNAPSHOT_THROTTLE_MS = 1500
const framePool = createFrameSourcePool({ clamped: true })
const pendingCardOpens = []
const canvasBindings = new WeakMap()
const resizeCallbacks = new WeakMap()
const slotListeners = new Map()
let sharedResizeObserver = null
let sharedWorker = undefined

function observeSceneCanvasResize(canvas, cb) {
  if (typeof ResizeObserver === 'undefined') return () => {}
  if (!sharedResizeObserver) {
    sharedResizeObserver = new ResizeObserver(entries => {
      for (const entry of entries) resizeCallbacks.get(entry.target)?.()
    })
  }
  resizeCallbacks.set(canvas, cb)
  sharedResizeObserver.observe(canvas)
  return () => {
    resizeCallbacks.delete(canvas)
    sharedResizeObserver?.unobserve(canvas)
  }
}
let nextSlotId = 0
let nextWorkerGen = 0
let nextLease = 0
let activeCardOpens = 0

function getSharedSceneWorker() {
  if (sharedWorker !== undefined) return sharedWorker
  if (typeof Worker === 'undefined' || typeof OffscreenCanvas === 'undefined') {
    sharedWorker = null
    return null
  }
  try {
    const w = new Worker(new URL('../utils/sceneLiveWorker.js', import.meta.url), { type: 'module' })
    w.onmessage = ({ data: msg }) => {
      if (!msg) return
      if (msg.type === 'snapshot') {
        rememberSceneFrameBitmap(msg.id, msg.bitmap, msg.width, msg.height)
        return
      }
      slotListeners.get(msg.slotId)?.(msg)
    }
    w.onerror = () => {}
    const syncWorkerHidden = () => {
      const hidden = Boolean(document.hidden || document.documentElement.dataset.wpPageHidden === '1')
      w.postMessage({ type: 'hidden', hidden })
    }
    document.addEventListener('visibilitychange', syncWorkerHidden)
    globalThis.addEventListener('wp-page-hidden-change', syncWorkerHidden)
    syncWorkerHidden()
    globalThis.addEventListener('wp-lens-active-change', e => w.postMessage({ type: 'lens', active: Boolean(e.detail?.active) }))
    if (document.documentElement.dataset.wpLensActive === '1') w.postMessage({ type: 'lens', active: true })
    setSceneWorkerCacheSync(cmd => w.postMessage(cmd))
    sharedWorker = w
  } catch {
    sharedWorker = null
  }
  return sharedWorker
}

function ensureWorkerSlot(canvas) {
  let binding = canvasBindings.get(canvas)
  if (binding !== undefined) return binding
  const worker = getSharedSceneWorker()
  if (!worker || typeof canvas.transferControlToOffscreen !== 'function') {
    canvasBindings.set(canvas, null)
    return null
  }
  try {
    const offscreen = canvas.transferControlToOffscreen()
    const slotId = ++nextSlotId
    worker.postMessage({ type: 'attach', slotId, canvas: offscreen }, [offscreen])
    binding = { slotId, worker, lastId: '', pendingDetach: false }
    canvasBindings.set(canvas, binding)
    return binding
  } catch {
    canvasBindings.set(canvas, null)
    return null
  }
}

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

function renderSize(element, fit, ratio, interactive = false, targetSize = null) {
  const dpr = globalThis.devicePixelRatio || 1
  if (!interactive) {
    const cw = element?.clientWidth || 0
    const ch = element?.clientHeight || 0
    if (cw <= 0 || ch <= 0) return { width: CARD_DEFAULT_EDGE, height: CARD_DEFAULT_EDGE }
    let w = cw, h = ch
    if (fit === 'cover' && ratio > 0) {
      if (w / h < ratio) w = h * ratio
      else h = w / ratio
    }
    const scale = Math.min(dpr, 2) * 1.2
    let outW = w * scale, outH = h * scale
    const maxSide = Math.max(outW, outH)
    const clampedMax = Math.min(CARD_MAX_EDGE, Math.max(CARD_MIN_EDGE, maxSide))
    const k = clampedMax / Math.max(1, maxSide)
    outW = Math.max(256, Math.round((outW * k) / 32) * 32)
    outH = Math.max(256, Math.round((outH * k) / 32) * 32)
    return { width: outW, height: outH }
  }
  // Prefer precomputed final container dimensions so 2D scenes never render at a mid-transition size and zoom!
  let width = targetSize?.width > 0 ? targetSize.width : element.clientWidth
  let height = targetSize?.height > 0 ? targetSize.height : element.clientHeight
  if (fit === 'cover' && ratio > 0) {
    width = Math.max(width, height * ratio)
    height = Math.max(height, width / ratio)
  }
  // Supersample interactive previews (at least 2× within INTERACTIVE_MAX_EDGE) so live 2D scenes stay razor-sharp.
  const sharpScale = Math.max(dpr, 2)
  let outW = Math.max(1, Math.ceil(width * sharpScale))
  let outH = Math.max(1, Math.ceil(height * sharpScale))
  const maxDim = Math.max(outW, outH)
  if (maxDim > INTERACTIVE_MAX_EDGE) {
    const k = INTERACTIVE_MAX_EDGE / maxDim
    outW = Math.max(1, Math.round(outW * k))
    outH = Math.max(1, Math.round(outH * k))
  }
  return { width: outW, height: outH }
}

function drawFrame({ serial, width, height, rgba, bitmap }, ctx) {
  if (ctx.canvas.width !== width) ctx.canvas.width = width
  if (ctx.canvas.height !== height) ctx.canvas.height = height
  ctx.canvas.dataset.sceneWidth = String(width)
  ctx.canvas.dataset.sceneHeight = String(height)
  if (bitmap) ctx.drawImage(bitmap, 0, 0)
  else ctx.putImageData(new ImageData(rgba, width, height), 0, 0)
  if (serial) ctx.canvas.dataset.sceneSerial = String(serial)
}

export default function SceneLiveSurface({ id, active, suspended = false, highPriority = false, openDelayMs = 0, revision, fit, ratio, targetSize = null, interactive, transport, onState }) {
  const isPresent = useIsPresent()
  const surfaceRef = useRef(null)
  const onStateRef = useRef(onState)
  const paintedRef = useRef(false)
  const paintedSizeRef = useRef({ w: 0, h: 0 })
  const suspendedRef = useRef(suspended)
  const wakeRef = useRef(null)
  const reopenRef = useRef(null)
  const snapshotRef = useRef(null)
  const resizeRef = useRef(null)
  const specRef = useRef({ fit, ratio, targetSize })
  onStateRef.current = onState
  suspendedRef.current = suspended
  specRef.current = { fit, ratio, targetSize }
  const [painted, setPainted] = useState(false)

  useEffect(() => {
    if (interactive) resizeRef.current?.()
  }, [fit, interactive, ratio])

  useEffect(() => {
    const canvas = surfaceRef.current
    const cur = canvas ? canvasBindings.get(canvas) : null
    if (cur) cur.pendingDetach = false
    return () => {
      const binding = canvas ? canvasBindings.get(canvas) : null
      if (binding) {
        binding.pendingDetach = true
        queueMicrotask(() => {
          if (!binding.pendingDetach) return
          slotListeners.delete(binding.slotId)
          binding.worker.postMessage({ type: 'detach', slotId: binding.slotId, snapshotId: binding.lastId })
          canvasBindings.delete(canvas)
        })
      }
    }
  }, [])

  useEffect(() => {
    const canvas = surfaceRef.current
    const binding = canvas ? canvasBindings.get(canvas) : null
    if (binding) {
      binding.worker.postMessage({ type: 'suspend', slotId: binding.slotId, suspended })
      if (!suspended) reopenRef.current?.()
      return
    }
    if (suspended) snapshotRef.current?.()
    else {
      reopenRef.current?.()
      wakeRef.current?.()
    }
  }, [suspended])

  useEffect(() => {
    if (!active || !isPresent || !transport) return undefined
    const canvas = surfaceRef.current
    if (!canvas) { onStateRef.current?.({ id, status: 'error' }); return undefined }
    const workerSlot = ensureWorkerSlot(canvas)
    if (workerSlot) workerSlot.pendingDetach = false
    let ctx = null
    if (!workerSlot) {
      try { ctx = canvas.getContext('2d', { alpha: false }) } catch { ctx = null }
    }
    if (!workerSlot && !ctx) { onStateRef.current?.({ id, status: 'error' }); return undefined }

    if (workerSlot) {
      workerSlot.lastId = id
      // Never stretch the low-res <=960px card snapshot inside the large interactive preview modal.
      if (!interactive) workerSlot.worker.postMessage({ type: 'paintCached', slotId: workerSlot.slotId, id })
    } else if (!interactive) {
      const cached = getCachedSceneFrame(id)
      if (cached && !paintedRef.current) {
        try {
          drawFrame(cached, ctx)
          paintedSizeRef.current = { w: cached.width, h: cached.height }
          paintedRef.current = true
          setPainted(true)
        } catch { /* ignore */ }
      }
    }

    let closed = false, releaseQueueSlot = null, cancelQueueEntry = null, lease = '', frameSource = null, fallbackUrl = null
    let animation = 0, delayTimer = 0, resizeTimer = 0, retryTimer = 0, serial = 0, retryCount = 0, workerGen = 0
    let reportedPlaying = false, needsReopenOnWake = false, dueAt = 0, lastSnapshotAt = 0, lastPointerAt = 0, requestedSize = null, resQuery = null, latestFrame = null
    const isEffectivelyHidden = () => Boolean(suspendedRef.current || document.hidden || document.documentElement.dataset.wpPageHidden === '1')
    const minInterval = interactive ? 16 : 33
    const notify = (status, aspectRatio) => onStateRef.current?.({ id, status, aspectRatio })

    if (workerSlot) {
      slotListeners.set(workerSlot.slotId, msg => {
        if (closed) return
        if (msg.type === 'cachedPainted') {
          if (msg.width > 0 && msg.height > 0) {
            paintedSizeRef.current = { w: msg.width, h: msg.height }
            canvas.dataset.sceneWidth = String(msg.width)
            canvas.dataset.sceneHeight = String(msg.height)
            notify('playing', msg.width / msg.height)
          }
          if (!paintedRef.current) { paintedRef.current = true; setPainted(true) }
          return
        }
        if (msg.type === 'serial') {
          canvas.dataset.sceneSerial = String(msg.serial)
          return
        }
        if (msg.gen !== workerGen) return
        if (msg.type === 'playing') {
          retryCount = 0
          reportedPlaying = true
          paintedRef.current = true
          setPainted(true)
          if (msg.width > 0 && msg.height > 0) {
            paintedSizeRef.current = { w: msg.width, h: msg.height }
            canvas.dataset.sceneWidth = String(msg.width)
            canvas.dataset.sceneHeight = String(msg.height)
          }
          canvas.dataset.sceneSerial = String(msg.serial)
          notify('playing', msg.width > 0 && msg.height > 0 ? msg.width / msg.height : undefined)
        } else if (msg.type === 'expired' || msg.type === 'error') {
          scheduleRetry()
        }
      })
    }

    const saveSnapshot = () => {
      if (!workerSlot && latestFrame && Math.max(latestFrame.width, latestFrame.height) <= CARD_MAX_EDGE) {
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
      if (workerSlot || closed || !frameSource || suspendedRef.current || animation || delayTimer || document.hidden) return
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

    const stopLease = (snap = false) => {
      clearFrameTimers()
      fallbackUrl = null
      if (workerSlot) {
        workerGen = 0
        workerSlot.worker.postMessage({ type: 'stop', slotId: workerSlot.slotId, snapshotId: snap ? id : '' })
      }
      if (frameSource) { framePool.release(frameSource); frameSource = null }
      if (lease) { transport.close(lease); lease = '' }
    }
    const finish = status => {
      if (status === 'static') { paintedRef.current = false; setPainted(false) }
      notify(status)
      stopLease(false)
    }
    const scheduleRetry = () => {
      if (closed) return
      if (isEffectivelyHidden()) {
        needsReopenOnWake = true
        reportedPlaying = false
        stopLease(false)
        return
      }
      if (retryCount >= 2) { finish('error'); return }
      const delay = retryCount++ === 0 ? 650 : 1600
      reportedPlaying = false
      stopLease(false)
      globalThis.clearTimeout(retryTimer)
      retryTimer = globalThis.setTimeout(() => { retryTimer = 0; if (!closed) open() }, delay)
    }
    const resumeIfDeferred = () => {
      if (closed || !needsReopenOnWake || isEffectivelyHidden()) return
      needsReopenOnWake = false
      retryCount = 0
      open()
    }
    reopenRef.current = resumeIfDeferred

    function open(onSettled = null) {
      const key = `${transport.revision}-${revision}-${globalThis.crypto?.randomUUID?.() || String(++nextLease)}`
      lease = key; serial = 0
      requestedSize = renderSize(canvas, specRef.current.fit, specRef.current.ratio, interactive, specRef.current.targetSize)
      const ps = paintedSizeRef.current
      notify(paintedRef.current ? 'playing' : 'loading', paintedRef.current && ps.h > 0 ? ps.w / ps.h : undefined)
      const ok = transport.open({ id, lease: key, interactive: Boolean(interactive), ...requestedSize }, result => {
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
          if (workerSlot) {
            workerGen = ++nextWorkerGen
            workerSlot.worker.postMessage({
              type: 'start', slotId: workerSlot.slotId, gen: workerGen, id,
              frameUrl: url.href, fallbackUrl: fallbackUrl?.href || '',
              minInterval, suspended: suspendedRef.current,
            })
          } else {
            if (frameSource) framePool.release(frameSource)
            frameSource = framePool.acquire(url)
            scheduleTick()
          }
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
        const frame = await framePool.fetchFrame(reqSrc, serial)
        if (closed || frameSource !== reqSrc) return
        if (frame === EXPIRED_FRAME_SOURCE) { scheduleRetry(); return }
        if (frame && frame.serial !== serial) {
          serial = frame.serial
          latestFrame = Math.max(frame.width, frame.height) <= CARD_MAX_EDGE ? frame : null
          drawFrame(frame, ctx)
          paintedSizeRef.current = { w: frame.width, h: frame.height }
          retryCount = 0
          if (!reportedPlaying) {
            reportedPlaying = true; paintedRef.current = true; setPainted(true)
            notify('playing', canvas.width / canvas.height)
            saveSnapshot()
          } else if (now - lastSnapshotAt >= SNAPSHOT_THROTTLE_MS) {
            saveSnapshot()
          }
        } else if (!frame) {
          dueAt = performance.now() + 6
        }
        scheduleTick()
      } catch {
        if (closed || frameSource !== reqSrc) return
        if (fallbackUrl && reqSrc.href !== fallbackUrl.href) {
          const fb = fallbackUrl
          fallbackUrl = null
          framePool.release(frameSource)
          frameSource = framePool.acquire(fb)
          dueAt = 0
          scheduleTick()
          return
        }
        scheduleRetry()
      }
    }

    const movePointer = e => {
      if (!lease || (!workerSlot && !frameSource) || e.timeStamp - lastPointerAt < 16) return
      lastPointerAt = e.timeStamp
      const r = canvas.getBoundingClientRect()
      if (r.width && r.height) transport.pointer({ lease, x: ((e.clientX - r.left) / r.width) * 2 - 1, y: 1 - ((e.clientY - r.top) / r.height) * 2 })
    }
    const resetPointer = () => { if (lease && (workerSlot || frameSource)) transport.pointer({ lease, x: -10, y: -10 }) }
    const scheduleResize = () => {
      if (!interactive) return
      globalThis.clearTimeout(resizeTimer)
      resizeTimer = globalThis.setTimeout(() => {
        if (closed || !lease) return
        const size = renderSize(canvas, specRef.current.fit, specRef.current.ratio, true, specRef.current.targetSize)
        if (size.width !== requestedSize.width || size.height !== requestedSize.height) { requestedSize = size; transport.resize({ lease, ...size }) }
      }, 120)
    }
    resizeRef.current = scheduleResize
    const watchResolution = () => {
      resQuery?.removeEventListener('change', watchResolution)
      resQuery = globalThis.matchMedia?.(`(resolution: ${globalThis.devicePixelRatio || 1}dppx)`)
      resQuery?.addEventListener('change', watchResolution)
      scheduleResize()
    }
    const onVis = () => {
      if (isEffectivelyHidden()) clearFrameTimers()
      else {
        resumeIfDeferred()
        scheduleTick()
      }
    }

    let openTimer = 0
    if (interactive) {
      if (openDelayMs > 0) {
        openTimer = globalThis.setTimeout(() => {
          openTimer = 0
          if (!closed) open()
        }, openDelayMs)
      } else {
        open()
      }
    } else {
      openTimer = globalThis.setTimeout(() => {
        openTimer = 0
        if (!closed) {
          cancelQueueEntry = enqueueCardOpen(release => {
            releaseQueueSlot = release
            if (closed) release()
            else open(release)
          }, highPriority)
        }
      }, 32)
    }

    let unobserveResize = () => {}
    if (interactive) {
      let lastRoW = canvas.clientWidth
      let lastRoH = canvas.clientHeight
      unobserveResize = observeSceneCanvasResize(canvas, () => {
        const cw = canvas.clientWidth
        const ch = canvas.clientHeight
        if (cw === lastRoW && ch === lastRoH) return
        lastRoW = cw
        lastRoH = ch
        scheduleResize()
      })
      globalThis.addEventListener('resize', scheduleResize, { passive: true })
      watchResolution()
    }
    document.addEventListener('visibilitychange', onVis)
    globalThis.addEventListener('wp-page-hidden-change', onVis)
    const surface = canvas.parentElement
    if (interactive) {
      surface?.addEventListener('pointermove', movePointer, { passive: true })
      surface?.addEventListener('pointerleave', resetPointer)
    }
    return () => {
      if (lease && !frameSource?.expired) saveSnapshot()
      closed = true
      if (workerSlot) slotListeners.delete(workerSlot.slotId)
      wakeRef.current = reopenRef.current = snapshotRef.current = resizeRef.current = null
      globalThis.clearTimeout(openTimer); globalThis.clearTimeout(retryTimer); globalThis.clearTimeout(resizeTimer)
      clearFrameTimers()
      cancelQueueEntry?.(); releaseQueueSlot?.(); unobserveResize()
      if (interactive) {
        globalThis.removeEventListener('resize', scheduleResize)
        resQuery?.removeEventListener('change', watchResolution)
        surface?.removeEventListener('pointermove', movePointer)
        surface?.removeEventListener('pointerleave', resetPointer)
      }
      document.removeEventListener('visibilitychange', onVis)
      globalThis.removeEventListener('wp-page-hidden-change', onVis)
      stopLease(true)
    }
  }, [active, highPriority, id, interactive, isPresent, openDelayMs, revision, transport])

  return (
    <canvas
      ref={surfaceRef}
      className={`scene-live-frame pointer-events-none absolute inset-0 z-[2] h-full w-full ${painted ? 'opacity-100' : 'opacity-0'}`}
      style={{ objectFit: fit }}
      aria-hidden="true"
    />
  )
}
