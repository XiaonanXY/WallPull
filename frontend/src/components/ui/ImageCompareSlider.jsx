import { useCallback, useEffect, useLayoutEffect, useRef, useState } from 'react'
import { useReducedMotion } from 'motion/react'
import { clamp } from '../../appConfig.js'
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
  surfaceClassName = 'border-base-300/80 bg-black/85',
  className = '',
}) {
  const reduced = Boolean(useReducedMotion())
  const initFrac = clamp((Number(defaultPosition) || 50) / 100, 0, 1)

  const stageWrapRef = useRef(null)
  const rootRef = useRef(null)
  const beforeRef = useRef(null)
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
    if (!reduced && Math.abs(d.v) > 0.0024) glideTo(d.v > 0 ? 1 : 0)
  }

  const frameNode = (
    <div
      ref={rootRef}
      style={fittedStyle}
      onPointerDown={event => {
        if (event.button !== 0 || !event.isPrimary || !rootRef.current) return
        event.stopPropagation()
        const onHandle = Boolean(event.target.closest?.('[data-compare-handle]'))
        pressedHandleRef.current = onHandle
        try { event.currentTarget.setPointerCapture(event.pointerId) } catch { /* ignore */ }
        const v = fractionAt(event.clientX)
        const vy = fractionYAt(event.clientY)
        dragRef.current = { pointerId: event.pointerId, v: 0, t: performance.now(), last: v }
        rootRef.current.dataset.held = 'true'
        if (onHandle) placeAt(v, vy)
        else glideTo(v, vy)
      }}
      onPointerMove={event => {
        const d = dragRef.current
        if (!d || d.pointerId !== event.pointerId) return
        event.stopPropagation()
        const v = fractionAt(event.clientX)
        const vy = fractionYAt(event.clientY)
        const now = performance.now()
        d.v = (v - d.last) / Math.max(1, now - d.t)
        d.t = now
        d.last = v
        placeAt(v, vy)
      }}
      onPointerUp={onPointerEnd}
      onPointerCancel={onPointerEnd}
      onLostPointerCapture={onPointerEnd}
      onMouseDown={e => { e.preventDefault(); e.stopPropagation() }}
      onDragStart={e => e.preventDefault()}
      onDoubleClick={e => {
        e.stopPropagation()
        if (pressedHandleRef.current) glideTo(0.5, 0.5)
      }}
      className={`wp-compare-frame relative ${fitContainer ? '' : 'w-full'} overflow-hidden rounded-2xl border cursor-ew-resize ${surfaceClassName} ${className}`}
    >
      <img src={afterSrc} alt={afterLabel} draggable={false} className="absolute inset-0 h-full w-full object-contain" />
      <div ref={beforeRef} className="wp-compare-before">
        <img src={beforeSrc} alt={beforeLabel} draggable={false} className="h-full w-full object-contain" />
      </div>

      <span ref={leftTagRef} className="wp-compare-tag wp-compare-tag--left">{beforeLabel}</span>
      <span ref={rightTagRef} className="wp-compare-tag wp-compare-tag--right">{afterLabel}</span>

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
            else if (event.key === 'Home') { event.preventDefault(); glideTo(1) }
            else if (event.key === 'End') { event.preventDefault(); glideTo(0) }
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
