import { useCallback, useEffect, useLayoutEffect, useRef, useState } from 'react'
import { useReducedMotion } from 'motion/react'
import { clamp, corsMode } from '../../appConfig.js'

/**
 * Jelly Bezier image comparison slider — mutates clip-path, SVG curve, grip position,
 * and labels directly via DOM refs inside rAF for zero React re-renders during drag/glide.
 */
export default function ImageCompareSlider({
  beforeSrc,
  afterSrc,
  beforeLabel = '保留最优',
  afterLabel = '候选副本',
  defaultPosition = 50,
  aspectRatio = '16 / 9',
  canvasRatio = null,
  fitContainer = false,
  zoom = 1,
  zoomOrigin = '50% 46%',
  interactiveZoom = false,
  onZoomChange = null,
  surfaceClassName = 'border-base-300/80 bg-black/85',
  className = '',
}) {
  const reduced = Boolean(useReducedMotion())
  const initFrac = clamp((Number(defaultPosition) || 50) / 100, 0, 1)
  const [internalZoom, setInternalZoom] = useState(1)
  const effectiveZoom = interactiveZoom ? (onZoomChange ? zoom : internalZoom) : zoom
  const zoomRef = useRef(effectiveZoom)
  zoomRef.current = effectiveZoom
  const panRef = useRef({ x: 0, y: 0 })

  const stageWrapRef = useRef(null)
  const rootRef = useRef(null)
  const beforeRef = useRef(null)
  const afterImgRef = useRef(null)
  const beforeImgRef = useRef(null)
  const svgRef = useRef(null)
  const pathRef = useRef(null)
  const gripRef = useRef(null)
  const handleRef = useRef(null)
  const leftTagRef = useRef(null)
  const rightTagRef = useRef(null)
  const pressedHandleRef = useRef(false)

  const [wrapSize, setWrapSize] = useState({ width: 0, height: 0 })
  const boxSizeRef = useRef({ width: 0, height: 0 })
  const curRef = useRef(initFrac)
  const targetRef = useRef(null)
  const curYRef = useRef(0.5)
  const targetYRef = useRef(null)
  const endsRef = useRef({ x: initFrac, v: 0 })
  const rafRef = useRef(0)
  const dragRef = useRef(null)

  const clampComparePan = useCallback((rawX, rawY, z = zoomRef.current) => {
    if (z <= 1) return { x: 0, y: 0 }
    const { width: w, height: h } = boxSizeRef.current
    if (w <= 0 || h <= 0) return { x: rawX, y: rawY }
    const maxX = Math.max(0, (w * (z - 1)) / 2)
    const maxY = Math.max(0, (h * (z - 1)) / 2)
    return { x: clamp(rawX, -maxX, maxX), y: clamp(rawY, -maxY, maxY) }
  }, [])

  const syncZoomTransform = useCallback((nextPan = panRef.current, z = zoomRef.current, animateTransform = false) => {
    const t = z > 1
      ? (interactiveZoom ? `translate3d(${nextPan.x.toFixed(1)}px, ${nextPan.y.toFixed(1)}px, 0) scale(${z})` : `scale(${z})`)
      : ''
    const origin = interactiveZoom ? '50% 50%' : zoomOrigin
    for (const img of [afterImgRef.current, beforeImgRef.current]) {
      if (!img) continue
      img.style.transition = animateTransform && !reduced ? 'transform 180ms cubic-bezier(0.22, 1, 0.36, 1)' : 'none'
      img.style.transformOrigin = origin
      img.style.transform = t
    }
  }, [interactiveZoom, reduced, zoomOrigin])

  const commitZoom = useCallback((nextRaw, anchor = null, animateTransform = false) => {
    const prev = zoomRef.current
    const next = clamp(Number(nextRaw) || 1, 1, 6)
    zoomRef.current = next
    if (onZoomChange) onZoomChange(next)
    else setInternalZoom(next)
    if (next <= 1) {
      panRef.current = { x: 0, y: 0 }
      syncZoomTransform(panRef.current, 1, animateTransform)
      return
    }
    let nx = panRef.current.x
    let ny = panRef.current.y
    if (anchor && rootRef.current && prev > 0) {
      const rect = rootRef.current.getBoundingClientRect()
      if (rect.width > 0 && rect.height > 0) {
        const cx = anchor.clientX - (rect.left + rect.width / 2)
        const cy = anchor.clientY - (rect.top + rect.height / 2)
        const ratio = next / prev
        nx = cx - (cx - nx) * ratio
        ny = cy - (cy - ny) * ratio
      }
    }
    panRef.current = clampComparePan(nx, ny, next)
    syncZoomTransform(panRef.current, next, animateTransform)
  }, [clampComparePan, onZoomChange, syncZoomTransform])

  useLayoutEffect(() => {
    panRef.current = clampComparePan(panRef.current.x, panRef.current.y, effectiveZoom)
    syncZoomTransform(panRef.current, effectiveZoom, true)
  }, [clampComparePan, effectiveZoom, syncZoomTransform])

  const prevPairRef = useRef(`${beforeSrc || ''}\n${afterSrc || ''}`)
  useLayoutEffect(() => {
    const pairKey = `${beforeSrc || ''}\n${afterSrc || ''}`
    if (prevPairRef.current === pairKey) return
    prevPairRef.current = pairKey
    panRef.current = { x: 0, y: 0 }
    if (!onZoomChange) {
      zoomRef.current = 1
      setInternalZoom(1)
      syncZoomTransform(panRef.current, 1, false)
    } else {
      syncZoomTransform(panRef.current, zoomRef.current, false)
    }
  }, [afterSrc, beforeSrc, onZoomChange, syncZoomTransform])

  useEffect(() => {
    const el = rootRef.current
    if (!interactiveZoom || !el) return undefined
    const onWheel = event => {
      if ((event.buttons & 2) !== 0) return
      event.preventDefault()
      event.stopPropagation()
      const factor = event.deltaY < 0 ? 1.18 : 0.85
      const next = Number((zoomRef.current * factor).toFixed(2))
      commitZoom(next < 1.06 ? 1 : next, { clientX: event.clientX, clientY: event.clientY }, false)
    }
    el.addEventListener('wheel', onWheel, { passive: false })
    return () => el.removeEventListener('wheel', onWheel)
  }, [commitZoom, interactiveZoom])

  const paintDom = useCallback((frac, bend, fracY = curYRef.current) => {
    const root = rootRef.current
    const { width: w, height: h } = boxSizeRef.current
    const hasGeom = w > 0 && h > 0
    const yPad = hasGeom ? Math.min(24, h * 0.25) : 0
    const gripY = hasGeom ? clamp(fracY * h, yPad, Math.max(yPad, h - yPad)) : 0
    if (root) root.dataset.compareSplit = frac.toFixed(4)

    if (beforeRef.current) {
      if (hasGeom) {
        const x = frac * w
        const top = x - bend
        const curve = `M ${top.toFixed(2)} 0 Q ${(x + bend).toFixed(2)} ${gripY.toFixed(2)} ${top.toFixed(2)} ${h.toFixed(2)}`
        beforeRef.current.style.clipPath = `path("M 0 0 L ${top.toFixed(2)} 0 Q ${(x + bend).toFixed(2)} ${gripY.toFixed(2)} ${top.toFixed(2)} ${h.toFixed(2)} L 0 ${h.toFixed(2)} Z")`
        if (svgRef.current) {
          svgRef.current.setAttribute('width', String(w))
          svgRef.current.setAttribute('height', String(h))
          svgRef.current.setAttribute('viewBox', `0 0 ${w} ${h}`)
        }
        if (pathRef.current) pathRef.current.setAttribute('d', curve)
      } else {
        beforeRef.current.style.clipPath = `inset(0 ${((1 - frac) * 100).toFixed(3)}% 0 0)`
      }
    }

    if (gripRef.current) {
      gripRef.current.style.left = hasGeom
        ? `${clamp(frac * w, 20, Math.max(20, w - 20)).toFixed(2)}px`
        : `${(frac * 100).toFixed(2)}%`
    }
    if (handleRef.current) {
      handleRef.current.style.top = hasGeom ? `${gripY.toFixed(2)}px` : `${(fracY * 100).toFixed(2)}%`
      handleRef.current.setAttribute('aria-valuenow', String(Math.round(frac * 100)))
    }
    if (leftTagRef.current) {
      if (frac < 0.22) leftTagRef.current.dataset.off = 'true'
      else delete leftTagRef.current.dataset.off
    }
    if (rightTagRef.current) {
      if (frac > 0.78) rightTagRef.current.dataset.off = 'true'
      else delete rightTagRef.current.dataset.off
    }
  }, [])

  const startLoop = useCallback(() => {
    if (rafRef.current) return
    let prev = performance.now()
    const step = now => {
      const dt = Math.min(0.033, (now - prev) / 1000)
      prev = now

      if (targetRef.current !== null) {
        if (reduced) {
          curRef.current = targetRef.current
          targetRef.current = null
        } else {
          curRef.current += (targetRef.current - curRef.current) * (1 - Math.pow(0.0004, dt))
          if (Math.abs(targetRef.current - curRef.current) < 0.0005) {
            curRef.current = targetRef.current
            targetRef.current = null
          }
        }
      }

      if (targetYRef.current !== null) {
        if (reduced) {
          curYRef.current = targetYRef.current
          targetYRef.current = null
        } else {
          curYRef.current += (targetYRef.current - curYRef.current) * (1 - Math.pow(0.00015, dt))
          if (Math.abs(targetYRef.current - curYRef.current) < 0.0005) {
            curYRef.current = targetYRef.current
            targetYRef.current = null
          }
        }
      }

      const ends = endsRef.current
      let bend = 0
      if (reduced) {
        ends.x = curRef.current
        ends.v = 0
      } else {
        ends.v += ((curRef.current - ends.x) * 620 - ends.v * 44) * dt
        ends.x += ends.v * dt
        bend = clamp((curRef.current - ends.x) * (boxSizeRef.current.width || 600) * 0.5, -12, 12)
      }

      const still =
        targetRef.current === null &&
        targetYRef.current === null &&
        Math.abs(curRef.current - ends.x) < 0.0006 &&
        Math.abs(ends.v) < 0.002
      if (still) {
        ends.x = curRef.current
        ends.v = 0
        paintDom(curRef.current, 0, curYRef.current)
        rafRef.current = 0
        return
      }
      paintDom(curRef.current, bend, curYRef.current)
      rafRef.current = globalThis.requestAnimationFrame(step)
    }
    rafRef.current = globalThis.requestAnimationFrame(step)
  }, [paintDom, reduced])

  const glideTo = useCallback((nextFrac, nextFracY = null) => {
    targetRef.current = clamp(nextFrac, 0, 1)
    if (nextFracY !== null) targetYRef.current = clamp(nextFracY, 0, 1)
    startLoop()
  }, [startLoop])

  const placeAt = useCallback((nextFrac, nextFracY = null) => {
    const clamped = clamp(nextFrac, 0, 1)
    targetRef.current = null
    curRef.current = clamped
    if (nextFracY !== null) {
      targetYRef.current = null
      curYRef.current = clamp(nextFracY, 0, 1)
    }
    if (reduced) {
      endsRef.current = { x: clamped, v: 0 }
      paintDom(clamped, 0, curYRef.current)
    } else {
      paintDom(clamped, clamp((clamped - endsRef.current.x) * (boxSizeRef.current.width || 600) * 0.5, -12, 12), curYRef.current)
      startLoop()
    }
  }, [paintDom, reduced, startLoop])

  useEffect(() => () => {
    if (rafRef.current) globalThis.cancelAnimationFrame(rafRef.current)
  }, [])

  useLayoutEffect(() => {
    const root = rootRef.current
    if (!root || typeof ResizeObserver === 'undefined') return undefined
    const measure = () => {
      boxSizeRef.current = { width: root.clientWidth || 0, height: root.clientHeight || 0 }
      paintDom(curRef.current, 0)
    }
    const observer = new ResizeObserver(measure)
    observer.observe(root)
    measure()
    return () => observer.disconnect()
  }, [fitContainer, paintDom])

  useLayoutEffect(() => {
    if (!fitContainer) return undefined
    const wrap = stageWrapRef.current
    if (!wrap || typeof ResizeObserver === 'undefined') return undefined
    const measure = () => setWrapSize({ width: wrap.clientWidth || 0, height: wrap.clientHeight || 0 })
    const observer = new ResizeObserver(measure)
    observer.observe(wrap)
    measure()
    return () => observer.disconnect()
  }, [fitContainer])

  const fractionAt = clientX => {
    const rect = rootRef.current?.getBoundingClientRect()
    return rect && rect.width > 0 ? clamp((clientX - rect.left) / rect.width, 0, 1) : 0.5
  }

  const fractionYAt = clientY => {
    const rect = rootRef.current?.getBoundingClientRect()
    if (!rect || rect.height <= 0) return 0.5
    const pad = Math.min(24, rect.height * 0.25)
    return clamp((clientY - rect.top) / rect.height, pad / rect.height, 1 - pad / rect.height)
  }

  const numericRatio = Number.isFinite(canvasRatio) && canvasRatio > 0 ? canvasRatio : 16 / 9
  const fittedStyle = (() => {
    if (!fitContainer) return { aspectRatio }
    if (wrapSize.width <= 0 || wrapSize.height <= 0) return { width: '100%', height: '100%' }
    if (wrapSize.width / wrapSize.height > numericRatio) {
      const h = Math.max(120, Math.floor(wrapSize.height))
      return { width: `${Math.max(120, Math.floor(h * numericRatio))}px`, height: `${h}px` }
    }
    const w = Math.max(120, Math.floor(wrapSize.width))
    return { width: `${w}px`, height: `${Math.max(90, Math.floor(w / numericRatio))}px` }
  })()

  const onPointerEnd = event => {
    const d = dragRef.current
    if (!d || d.pointerId !== event.pointerId) return
    event.stopPropagation()
    dragRef.current = null
    if (rootRef.current) delete rootRef.current.dataset.held
    try { event.currentTarget.releasePointerCapture(event.pointerId) } catch { /* ignore */ }
    if (d.mode === 'split' && !reduced && performance.now() - d.t < 40 && Math.abs(d.v) > 0.0032) glideTo(d.v > 0 ? 1 : 0)
  }

  const frameNode = (
    <div
      ref={rootRef}
      style={fittedStyle}
      onPointerDown={event => {
        if (event.button !== 0 || !event.isPrimary || !rootRef.current) return
        if (event.target.closest?.('[data-compare-reset]')) return
        event.stopPropagation()
        const onHandle = Boolean(event.target.closest?.('[data-compare-handle]'))
        const rect = rootRef.current.getBoundingClientRect()
        const splitPx = rect.left + curRef.current * rect.width
        const nearSplit = Math.abs(event.clientX - splitPx) <= 18
        const shouldPan = interactiveZoom && zoomRef.current > 1 && !onHandle && !nearSplit
        pressedHandleRef.current = onHandle || nearSplit
        try { event.currentTarget.setPointerCapture(event.pointerId) } catch { /* ignore */ }
        if (shouldPan) {
          dragRef.current = {
            mode: 'pan',
            pointerId: event.pointerId,
            originX: event.clientX - panRef.current.x,
            originY: event.clientY - panRef.current.y,
          }
          return
        }
        const v = fractionAt(event.clientX)
        const vy = fractionYAt(event.clientY)
        dragRef.current = { mode: 'split', pointerId: event.pointerId, v: 0, t: performance.now(), last: v }
        rootRef.current.dataset.held = 'true'
        if (onHandle || nearSplit) {
          handleRef.current?.focus({ preventScroll: true })
          placeAt(v, vy)
        } else glideTo(v, vy)
      }}
      onPointerMove={event => {
        const d = dragRef.current
        if (!d || d.pointerId !== event.pointerId) return
        event.stopPropagation()
        if (d.mode === 'pan') {
          panRef.current = clampComparePan(event.clientX - d.originX, event.clientY - d.originY, zoomRef.current)
          syncZoomTransform(panRef.current, zoomRef.current, false)
          return
        }
        const v = fractionAt(event.clientX)
        const vy = fractionYAt(event.clientY)
        const now = performance.now()
        const dt = now - d.t
        if (dt >= 8) {
          const instV = (v - d.last) / dt
          d.v = d.v ? d.v * 0.35 + instV * 0.65 : instV
          d.t = now
          d.last = v
        }
        placeAt(v, vy)
      }}
      onPointerUp={onPointerEnd}
      onPointerCancel={onPointerEnd}
      onLostPointerCapture={onPointerEnd}
      onMouseDown={e => {
        if (e.target.closest?.('[data-compare-reset], [data-compare-handle]')) return
        e.preventDefault()
        e.stopPropagation()
      }}
      onDragStart={e => e.preventDefault()}
      onDoubleClick={e => {
        if (e.target.closest?.('[data-compare-reset]')) return
        e.stopPropagation()
        if (pressedHandleRef.current) {
          glideTo(0.5, 0.5)
        } else if (interactiveZoom) {
          commitZoom(zoomRef.current > 1 ? 1 : 2.5, { clientX: e.clientX, clientY: e.clientY }, true)
        }
      }}
      className={`wp-compare-frame relative ${fitContainer ? '' : 'w-full'} overflow-hidden rounded-2xl border ${interactiveZoom && effectiveZoom > 1 ? 'cursor-grab active:cursor-grabbing' : 'cursor-ew-resize'} ${surfaceClassName} ${className}`}
    >
      <img ref={afterImgRef} src={afterSrc} crossOrigin={corsMode(afterSrc)} alt={afterLabel} draggable={false} className="absolute inset-0 h-full w-full object-contain will-change-transform" />
      <div ref={beforeRef} className="wp-compare-before">
        <img ref={beforeImgRef} src={beforeSrc} crossOrigin={corsMode(beforeSrc)} alt={beforeLabel} draggable={false} className="h-full w-full object-contain will-change-transform" />
      </div>

      <span ref={leftTagRef} className="wp-compare-tag wp-compare-tag--left">{beforeLabel}</span>
      <span ref={rightTagRef} className="wp-compare-tag wp-compare-tag--right">{afterLabel}</span>

      {interactiveZoom && effectiveZoom > 1.02 ? (
        <button
          type="button"
          data-compare-reset=""
          onClick={e => {
            e.stopPropagation()
            commitZoom(1, null, true)
          }}
          className="absolute bottom-2.5 right-2.5 z-10 inline-flex h-6 items-center gap-1 rounded-full border border-white/18 bg-black/68 px-2.5 text-[11px] font-medium tabular-nums text-white/95 backdrop-blur-md transition hover:bg-black/82"
        >
          <span>{effectiveZoom.toFixed(1)}× · 重置视图</span>
        </button>
      ) : null}

      <svg ref={svgRef} className="wp-compare-line" aria-hidden="true">
        <path ref={pathRef} />
      </svg>

      <span ref={gripRef} className="wp-compare-grip">
        <span
          ref={handleRef}
          data-compare-handle=""
          role="slider"
          tabIndex={0}
          aria-label="左右对比滑块"
          aria-valuemin={0}
          aria-valuemax={100}
          onKeyDown={event => {
            const step = event.shiftKey ? 0.1 : 0.02
            const base = targetRef.current ?? curRef.current
            if (event.key === 'ArrowLeft') { event.preventDefault(); glideTo(base - step) }
            else if (event.key === 'ArrowRight') { event.preventDefault(); glideTo(base + step) }
            else if (event.key === 'Home') { event.preventDefault(); glideTo(0) }
            else if (event.key === 'End') { event.preventDefault(); glideTo(1) }
          }}
          className="wp-compare-knob"
        >
          <svg width="16" height="10" viewBox="0 0 16 10" aria-hidden="true">
            <path d="M5 1 1 5l4 4M11 1l4 4-4 4" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" />
          </svg>
        </span>
      </span>
    </div>
  )

  return fitContainer ? (
    <div ref={stageWrapRef} className="flex h-full w-full items-center justify-center overflow-hidden">
      {frameNode}
    </div>
  ) : frameNode
}
