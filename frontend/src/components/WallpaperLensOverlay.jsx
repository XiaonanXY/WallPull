import { useEffect, useRef, useState } from 'react'
import { createPortal } from 'react-dom'
import { AnimatePresence, motion, useReducedMotion } from 'motion/react'
import {
  LENS_DEFAULTS,
  clampLensZoom,
  computeLensDiameter,
  computeLensDrawPlan,
  computeRenderedContentRect,
  intersectRects,
  pointInRect,
} from '../utils/lensMath.js'
import './WallpaperLensOverlay.css'

const MEDIA_CONTAINER_SELECTOR =
  '[data-lens-surface], .media-surface, .wp-compare-frame, [data-lens-media="true"]'

function getMediaDimensions(el) {
  if (!el) return { width: 0, height: 0 }
  if (el.tagName === 'VIDEO') {
    return {
      width: el.videoWidth || 0,
      height: el.videoHeight || 0,
    }
  }
  if (el.tagName === 'IMG') {
    return {
      width: el.naturalWidth || 0,
      height: el.naturalHeight || 0,
    }
  }
  return { width: 0, height: 0 }
}

function isUsableWallpaperMedia(el) {
  if (!el || (el.tagName !== 'IMG' && el.tagName !== 'VIDEO')) return false
  if (el.getAttribute('aria-hidden') === 'true') return false
  if (el.dataset.lensIgnore === 'true') return false
  if (!el.closest?.(MEDIA_CONTAINER_SELECTOR)) return false
  const rect = el.getBoundingClientRect()
  if (rect.width < 44 || rect.height < 44) return false
  const style = getComputedStyle(el)
  if (style.display === 'none' || style.visibility === 'hidden' || Number.parseFloat(style.opacity) < 0.05) {
    return false
  }
  const { width, height } = getMediaDimensions(el)
  return width > 0 && height > 0
}

/**
 * Compute the exact visible pixel rectangle & matching border-radius of the wallpaper
 * element (intersected with clipping ancestors so the Lens NEVER leaks outside the wallpaper).
 */
function computeWallpaperClipWindow(el) {
  if (!el || !el.isConnected) return null
  const { width: mediaW, height: mediaH } = getMediaDimensions(el)
  if (mediaW <= 0 || mediaH <= 0) return null

  const elemRect = el.getBoundingClientRect()
  const style = getComputedStyle(el)
  const objectFit = style.objectFit || 'contain'
  const rendered = computeRenderedContentRect(elemRect, mediaW, mediaH, objectFit)
  if (!rendered) return null

  let clip = intersectRects(rendered, {
    left: elemRect.left,
    top: elemRect.top,
    width: elemRect.width,
    height: elemRect.height,
  })
  if (!clip) return null

  let borderRadius = style.borderRadius && style.borderRadius !== '0px' ? style.borderRadius : ''
  let node = el.parentElement
  let depth = 0
  while (node && node !== document.body && depth < 12) {
    const cs = getComputedStyle(node)
    const clipsOverflow =
      cs.overflow === 'hidden' ||
      cs.overflow === 'clip' ||
      cs.overflow === 'auto' ||
      cs.overflow === 'scroll' ||
      cs.overflowX === 'hidden' ||
      cs.overflowX === 'clip' ||
      cs.overflowY === 'hidden' ||
      cs.overflowY === 'clip'
    if (clipsOverflow) {
      const nr = node.getBoundingClientRect()
      const nextClip = intersectRects(clip, {
        left: nr.left,
        top: nr.top,
        width: nr.width,
        height: nr.height,
      })
      if (!nextClip) return null
      // Adopt rounded corners from tight-fitting overflow containers (e.g. gallery card 16px / detail 14px).
      if (
        !borderRadius &&
        cs.borderRadius &&
        cs.borderRadius !== '0px' &&
        Math.abs(nr.width - nextClip.width) < 6 &&
        Math.abs(nr.height - nextClip.height) < 6
      ) {
        borderRadius = cs.borderRadius
      }
      clip = nextClip
    }
    node = node.parentElement
    depth += 1
  }

  return {
    ...clip,
    borderRadius: borderRadius || '0px',
  }
}

function resolveCompareFrameMedia(compareFrame, clientX) {
  const imgs = Array.from(compareFrame.querySelectorAll('img')).filter(isUsableWallpaperMedia)
  if (imgs.length < 2) return imgs[0] || null
  const afterImg = imgs[0]
  const beforeImg = imgs[1]
  const clipParent = beforeImg.parentElement
  const clipStr = clipParent ? getComputedStyle(clipParent).clipPath || '' : ''
  const match = clipStr.match(/inset\(\s*0(?:px|%)?\s+([\d.]+)%/i)
  if (match) {
    const rightInsetPct = Number.parseFloat(match[1])
    const rect = compareFrame.getBoundingClientRect()
    if (rect.width > 0 && Number.isFinite(rightInsetPct)) {
      const splitX = rect.left + rect.width * (1 - rightInsetPct / 100)
      return clientX <= splitX ? beforeImg : afterImg
    }
  }
  return afterImg
}

function pickMediaInsideContainer(container, clientX, clientY) {
  if (!container) return null
  if (container.classList?.contains('wp-compare-frame')) {
    const chosen = resolveCompareFrameMedia(container, clientX)
    if (chosen) {
      const clip = computeWallpaperClipWindow(chosen)
      if (clip && pointInRect(clientX, clientY, clip)) return chosen
    }
  }
  // Prefer active <video> before fallback/still <img>; handles pointer-events: none gallery media!
  const candidates = Array.from(container.querySelectorAll('video, img'))
  for (const el of candidates) {
    if (!isUsableWallpaperMedia(el)) continue
    const clip = computeWallpaperClipWindow(el)
    if (clip && pointInRect(clientX, clientY, clip)) {
      return el
    }
  }
  return null
}

function findLensMediaAt(clientX, clientY) {
  const stack = document.elementsFromPoint(clientX, clientY)
  const visitedContainers = new Set()

  for (const node of stack) {
    if (!(node instanceof Element)) continue
    if (node.closest?.('.wp-lens-clip-window')) continue
    if (node.closest?.('[data-lens-ignore="true"]')) return null

    if (isUsableWallpaperMedia(node)) {
      const compareFrame = node.closest?.('.wp-compare-frame')
      const resolved = compareFrame ? resolveCompareFrameMedia(compareFrame, clientX) || node : node
      const clip = computeWallpaperClipWindow(resolved)
      if (clip && pointInRect(clientX, clientY, clip)) {
        return {
          element: resolved,
          clip,
          isGalleryCard: Boolean(resolved.closest?.('.fusion-card')),
          checkerBackdrop: Boolean(resolved.closest?.('[data-lens-checker="true"]')),
        }
      }
    }

    // Look inside .media-surface / .fusion-card / [data-lens-surface] so pointer-events: none
    // images & videos inside gallery cards are discovered reliably.
    const container =
      node.closest?.('.wp-compare-frame, .media-surface, [data-lens-surface], .fusion-card') || null
    if (container && !visitedContainers.has(container)) {
      visitedContainers.add(container)
      const found = pickMediaInsideContainer(container, clientX, clientY)
      if (found) {
        const clip = computeWallpaperClipWindow(found)
        if (clip && pointInRect(clientX, clientY, clip)) {
          return {
            element: found,
            clip,
            isGalleryCard: Boolean(found.closest?.('.fusion-card')),
            checkerBackdrop: Boolean(found.closest?.('[data-lens-checker="true"]')),
          }
        }
      }
    }
  }
  return null
}

/**
 * Magic-UI-style optical magnifying lens sandwiched strictly inside the wallpaper's
 * own visible rectangular cutout (never protruding outside the artwork or onto panels).
 * - Gallery cards: quick right-click opens CardContextMenu; hold right-click opens Lens.
 * - Preview / Studio / Crop / Frame-Capture / Duplicate surfaces: right-click opens Lens immediately.
 */
export default function WallpaperLensOverlay() {
  const reduceMotion = useReducedMotion()
  const [lensView, setLensView] = useState(null) // { size, checkerBackdrop, clip } | null
  const [insideBounds, setInsideBounds] = useState(true)
  const [zoomPill, setZoomPill] = useState({ value: LENS_DEFAULTS.defaultZoom, visible: false })

  const clipWindowRef = useRef(null)
  const loupeRef = useRef(null)
  const canvasRef = useRef(null)
  const sessionRef = useRef(null)
  const rafRef = useRef(0)
  const zoomPillTimerRef = useRef(0)
  const suppressContextUntilRef = useRef(0)

  useEffect(() => {
    const stopLoop = () => {
      if (rafRef.current) {
        globalThis.cancelAnimationFrame(rafRef.current)
        rafRef.current = 0
      }
    }

    const renderFrame = () => {
      rafRef.current = 0
      const s = sessionRef.current
      if (!s || !s.active) return

      // In compare mode, dynamically switch between before/after images as cursor crosses split.
      if (s.compareFrame && s.compareFrame.isConnected) {
        const nextCompareImg = resolveCompareFrameMedia(s.compareFrame, s.x)
        if (nextCompareImg && nextCompareImg !== s.element) {
          s.element = nextCompareImg
        }
      }

      const el = s.element
      if (!el || !el.isConnected) {
        endSession()
        return
      }

      const clip = computeWallpaperClipWindow(el)
      if (!clip) {
        endSession()
        return
      }

      const clipEl = clipWindowRef.current
      if (clipEl) {
        clipEl.style.left = `${clip.left.toFixed(1)}px`
        clipEl.style.top = `${clip.top.toFixed(1)}px`
        clipEl.style.width = `${clip.width.toFixed(1)}px`
        clipEl.style.height = `${clip.height.toFixed(1)}px`
        clipEl.style.borderRadius = clip.borderRadius
      }

      const isInside = pointInRect(s.x, s.y, clip)
      if (isInside !== s.inside) {
        s.inside = isInside
        setInsideBounds(isInside)
      }

      const loupe = loupeRef.current
      if (loupe) {
        const half = s.lensSize / 2
        const localX = s.x - clip.left - half
        const localY = s.y - clip.top - half
        loupe.style.transform = `translate3d(${localX.toFixed(1)}px, ${localY.toFixed(1)}px, 0)`
      }

      const canvas = canvasRef.current
      if (canvas && isInside) {
        const dpr = Math.min(globalThis.devicePixelRatio || 1, 2)
        const targetPx = Math.round(s.lensSize * dpr)
        if (canvas.width !== targetPx || canvas.height !== targetPx) {
          canvas.width = targetPx
          canvas.height = targetPx
        }
        const ctx = canvas.getContext('2d')
        if (ctx) {
          ctx.setTransform(dpr, 0, 0, dpr, 0, 0)
          ctx.clearRect(0, 0, s.lensSize, s.lensSize)
          ctx.imageSmoothingEnabled = true
          ctx.imageSmoothingQuality = 'high'

          const { width: mediaWidth, height: mediaHeight } = getMediaDimensions(el)
          const elemRect = el.getBoundingClientRect()
          const objectFit = getComputedStyle(el).objectFit || 'contain'
          const plan = computeLensDrawPlan({
            mediaWidth,
            mediaHeight,
            elemRect,
            objectFit,
            pointerX: s.x,
            pointerY: s.y,
            lensSize: s.lensSize,
            zoomFactor: s.zoom,
          })
          if (plan) {
            try {
              ctx.drawImage(
                el,
                plan.sx,
                plan.sy,
                plan.sw,
                plan.sh,
                plan.dx,
                plan.dy,
                plan.dw,
                plan.dh,
              )
            } catch {
              // Ignore transient unloaded video frames; next RAF retries cleanly.
            }
          }
        }
      }

      rafRef.current = globalThis.requestAnimationFrame(renderFrame)
    }

    const activateLens = s => {
      if (!s || s.active) return
      const clip = computeWallpaperClipWindow(s.element)
      if (!clip || !pointInRect(s.x, s.y, clip)) return

      s.active = true
      s.inside = true
      s.lensSize = computeLensDiameter(clip, s.isGalleryCard)
      globalThis.clearTimeout(s.holdTimer)
      suppressContextUntilRef.current = performance.now() + 900
      setInsideBounds(true)
      setZoomPill({ value: s.zoom, visible: false })
      setLensView({
        size: s.lensSize,
        checkerBackdrop: s.checkerBackdrop,
        clip,
      })
      stopLoop()
      rafRef.current = globalThis.requestAnimationFrame(renderFrame)
    }

    const endSession = () => {
      const s = sessionRef.current
      if (!s) return
      globalThis.clearTimeout(s.holdTimer)
      globalThis.clearTimeout(zoomPillTimerRef.current)
      if (s.active) {
        suppressContextUntilRef.current = performance.now() + 500
      }
      sessionRef.current = null
      stopLoop()
      setLensView(null)
    }

    const onPointerDown = event => {
      if (event.button !== 2) {
        if (sessionRef.current?.active) endSession()
        return
      }

      const hit = findLensMediaAt(event.clientX, event.clientY)
      if (!hit) return

      endSession()
      const session = {
        pointerId: event.pointerId,
        element: hit.element,
        compareFrame: hit.element.closest?.('.wp-compare-frame') || null,
        isGalleryCard: hit.isGalleryCard,
        checkerBackdrop: hit.checkerBackdrop,
        startX: event.clientX,
        startY: event.clientY,
        x: event.clientX,
        y: event.clientY,
        zoom: hit.isGalleryCard ? LENS_DEFAULTS.galleryDefaultZoom : LENS_DEFAULTS.defaultZoom,
        lensSize: computeLensDiameter(hit.clip, hit.isGalleryCard),
        active: false,
        inside: true,
        holdTimer: 0,
      }
      sessionRef.current = session

      if (hit.isGalleryCard) {
        // Gallery cards: quick right-click keeps CardContextMenu; holding right-click opens Lens.
        session.holdTimer = globalThis.setTimeout(() => {
          if (sessionRef.current === session && !session.active) {
            activateLens(session)
          }
        }, LENS_DEFAULTS.galleryHoldMs)
      } else {
        // Detail / Studio / Crop / Frame-Capture / Duplicate surfaces open Lens immediately.
        activateLens(session)
      }
    }

    const onPointerMove = event => {
      const s = sessionRef.current
      if (!s || event.pointerId !== s.pointerId) return
      s.x = event.clientX
      s.y = event.clientY
      if (!s.active && s.isGalleryCard) {
        if (Math.hypot(s.x - s.startX, s.y - s.startY) >= LENS_DEFAULTS.galleryMoveSlopPx) {
          activateLens(s)
        }
      }
    }

    const onPointerUp = event => {
      const s = sessionRef.current
      if (!s) return
      if (event.pointerId !== undefined && event.pointerId !== s.pointerId) return
      endSession()
    }

    const onContextMenuCapture = event => {
      const s = sessionRef.current
      if (s?.active || (s && !s.isGalleryCard) || performance.now() < suppressContextUntilRef.current) {
        event.preventDefault()
        event.stopPropagation()
      }
    }

    const onWheel = event => {
      const s = sessionRef.current
      if (!s) return
      if (!s.active) {
        if ((event.buttons & 2) !== 0) {
          activateLens(s)
        } else {
          return
        }
      }
      if (!s.active) return
      event.preventDefault()
      event.stopPropagation()
      event.stopImmediatePropagation?.()
      const delta = event.deltaY < 0 ? LENS_DEFAULTS.zoomStep : -LENS_DEFAULTS.zoomStep
      const nextZoom = clampLensZoom(Math.round((s.zoom + delta) * 100) / 100)
      if (nextZoom !== s.zoom) {
        s.zoom = nextZoom
        setZoomPill({ value: nextZoom, visible: true })
        globalThis.clearTimeout(zoomPillTimerRef.current)
        zoomPillTimerRef.current = globalThis.setTimeout(() => {
          setZoomPill(prev => ({ ...prev, visible: false }))
        }, 900)
      }
    }

    const onKeyDown = event => {
      if (event.key === 'Escape' && sessionRef.current) {
        endSession()
      }
    }

    globalThis.addEventListener('pointerdown', onPointerDown, true)
    globalThis.addEventListener('pointermove', onPointerMove, true)
    globalThis.addEventListener('pointerup', onPointerUp, true)
    globalThis.addEventListener('pointercancel', onPointerUp, true)
    globalThis.addEventListener('contextmenu', onContextMenuCapture, true)
    globalThis.addEventListener('wheel', onWheel, { passive: false, capture: true })
    globalThis.addEventListener('blur', endSession)
    globalThis.addEventListener('keydown', onKeyDown)

    return () => {
      endSession()
      globalThis.removeEventListener('pointerdown', onPointerDown, true)
      globalThis.removeEventListener('pointermove', onPointerMove, true)
      globalThis.removeEventListener('pointerup', onPointerUp, true)
      globalThis.removeEventListener('pointercancel', onPointerUp, true)
      globalThis.removeEventListener('contextmenu', onContextMenuCapture, true)
      globalThis.removeEventListener('wheel', onWheel, { capture: true })
      globalThis.removeEventListener('blur', endSession)
      globalThis.removeEventListener('keydown', onKeyDown)
    }
  }, [])

  const initialClip = lensView?.clip
  const initialLocalX =
    lensView && sessionRef.current && initialClip
      ? sessionRef.current.x - initialClip.left - lensView.size / 2
      : 0
  const initialLocalY =
    lensView && sessionRef.current && initialClip
      ? sessionRef.current.y - initialClip.top - lensView.size / 2
      : 0

  return createPortal(
    <AnimatePresence>
      {lensView && initialClip ? (
        <div
          key="wp-lens-clip-window"
          ref={clipWindowRef}
          className="wp-lens-clip-window"
          data-lens-active="true"
          aria-hidden="true"
          style={{
            left: `${initialClip.left.toFixed(1)}px`,
            top: `${initialClip.top.toFixed(1)}px`,
            width: `${initialClip.width.toFixed(1)}px`,
            height: `${initialClip.height.toFixed(1)}px`,
            borderRadius: initialClip.borderRadius,
          }}
        >
          <div
            ref={loupeRef}
            className="wp-lens-loupe"
            style={{
              width: `${lensView.size}px`,
              height: `${lensView.size}px`,
              transform: `translate3d(${initialLocalX.toFixed(1)}px, ${initialLocalY.toFixed(1)}px, 0)`,
            }}
          >
            <motion.div
              className={`wp-lens-ring${lensView.checkerBackdrop ? ' wp-lens-ring--checker' : ''}`}
              initial={reduceMotion ? { opacity: 0 } : { opacity: 0, scale: 0.56 }}
              animate={
                insideBounds
                  ? reduceMotion
                    ? { opacity: 1 }
                    : { opacity: 1, scale: 1 }
                  : reduceMotion
                    ? { opacity: 0 }
                    : { opacity: 0, scale: 0.72 }
              }
              exit={reduceMotion ? { opacity: 0 } : { opacity: 0, scale: 0.72 }}
              transition={
                reduceMotion
                  ? { duration: 0.1 }
                  : { type: 'spring', stiffness: 460, damping: 28, mass: 0.7 }
              }
            >
              <canvas ref={canvasRef} className="wp-lens-canvas" />
              <div className="wp-lens-gloss" />
              <span
                className="wp-lens-zoom-pill"
                style={{ opacity: zoomPill.visible ? 1 : 0 }}
              >
                {zoomPill.value.toFixed(1)}×
              </span>
            </motion.div>
          </div>
        </div>
      ) : null}
    </AnimatePresence>,
    document.body,
  )
}
