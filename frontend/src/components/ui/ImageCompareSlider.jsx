import { useCallback, useEffect, useLayoutEffect, useRef, useState } from 'react'
import { useReducedMotion } from 'motion/react'
import './ImageCompareSlider.css'

const clamp = (val, low, high) => Math.min(high, Math.max(low, val))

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
  const initFraction = clamp((Number(defaultPosition) || 50) / 100, 0, 1)

  const stageWrapRef = useRef(null)
  const rootRef = useRef(null)
  const pressedHandleRef = useRef(false)
  const [wrapSize, setWrapSize] = useState({ width: 0, height: 0 })
  const [boxSize, setBoxSize] = useState({ width: 0, height: 0 })
  const boxSizeRef = useRef({ width: 0, height: 0 })

  const [p, setP] = useState(initFraction)
  const [bend, setBend] = useState(0)
  const [held, setHeld] = useState(false)

  const curRef = useRef(initFraction)
  const targetRef = useRef(null)
  const endsRef = useRef({ x: initFraction, v: 0 })
  const rafRef = useRef(0)
  const dragRef = useRef(null)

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

      const ends = endsRef.current
      if (reduced) {
        ends.x = curRef.current
        ends.v = 0
        setP(curRef.current)
        setBend(0)
      } else {
        // Under-damped spring pulling the top & bottom divider ends toward the knob
        ends.v += ((curRef.current - ends.x) * 620 - ends.v * 44) * dt
        ends.x += ends.v * dt
        setP(curRef.current)
        const w = boxSizeRef.current.width || 600
        setBend(clamp((curRef.current - ends.x) * w * 0.5, -12, 12))
      }

      const still =
        targetRef.current === null &&
        Math.abs(curRef.current - ends.x) < 0.0006 &&
        Math.abs(ends.v) < 0.002
      if (still) {
        ends.x = curRef.current
        ends.v = 0
        setBend(0)
        rafRef.current = 0
        return
      }
      rafRef.current = globalThis.requestAnimationFrame(step)
    }
    rafRef.current = globalThis.requestAnimationFrame(step)
  }, [reduced])

  const glideTo = useCallback(
    nextFraction => {
      targetRef.current = clamp(nextFraction, 0, 1)
      startLoop()
    },
    [startLoop],
  )

  const placeAt = useCallback(
    nextFraction => {
      const clamped = clamp(nextFraction, 0, 1)
      targetRef.current = null
      curRef.current = clamped
      setP(clamped)
      if (!reduced) startLoop()
    },
    [reduced, startLoop],
  )

  useEffect(
    () => () => {
      if (rafRef.current) {
        globalThis.cancelAnimationFrame(rafRef.current)
        rafRef.current = 0
      }
    },
    [],
  )

  useLayoutEffect(() => {
    const root = rootRef.current
    if (!root || typeof ResizeObserver === 'undefined') return undefined
    const measure = () => {
      const next = { width: root.clientWidth || 0, height: root.clientHeight || 0 }
      boxSizeRef.current = next
      setBoxSize(prev =>
        prev.width === next.width && prev.height === next.height ? prev : next,
      )
    }
    const observer = new ResizeObserver(measure)
    observer.observe(root)
    measure()
    return () => observer.disconnect()
  }, [fitContainer])

  useLayoutEffect(() => {
    if (!fitContainer) return undefined
    const wrap = stageWrapRef.current
    if (!wrap || typeof ResizeObserver === 'undefined') return undefined
    const measure = () =>
      setWrapSize({ width: wrap.clientWidth || 0, height: wrap.clientHeight || 0 })
    const observer = new ResizeObserver(measure)
    observer.observe(wrap)
    measure()
    return () => observer.disconnect()
  }, [fitContainer])

  const fractionAt = clientX => {
    const rect = rootRef.current?.getBoundingClientRect()
    if (!rect || rect.width <= 0) return 0.5
    return clamp((clientX - rect.left) / rect.width, 0, 1)
  }

  const onPointerDown = event => {
    if (event.button !== 0 || !event.isPrimary || !rootRef.current) return
    event.stopPropagation()
    const onHandle = Boolean(event.target.closest?.('[data-compare-handle]'))
    pressedHandleRef.current = onHandle
    try {
      event.currentTarget.setPointerCapture(event.pointerId)
    } catch {
      // ignore synthetic pointer capture failures
    }
    const v = fractionAt(event.clientX)
    dragRef.current = {
      pointerId: event.pointerId,
      v: 0,
      t: performance.now(),
      last: v,
    }
    setHeld(true)
    if (onHandle) placeAt(v)
    else glideTo(v)
  }

  const onPointerMove = event => {
    const d = dragRef.current
    if (!d || d.pointerId !== event.pointerId) return
    event.stopPropagation()
    const v = fractionAt(event.clientX)
    const now = performance.now()
    d.v = (v - d.last) / Math.max(1, now - d.t)
    d.t = now
    d.last = v
    placeAt(v)
  }

  const onPointerEnd = event => {
    const d = dragRef.current
    if (!d || d.pointerId !== event.pointerId) return
    event.stopPropagation()
    dragRef.current = null
    setHeld(false)
    try {
      event.currentTarget.releasePointerCapture(event.pointerId)
    } catch {
      // ignore
    }
    // Flick momentum carries the divider cleanly to the edge it was thrown toward
    if (!reduced && Math.abs(d.v) > 0.0024) {
      glideTo(d.v > 0 ? 1 : 0)
    }
  }

  const onKeyDown = event => {
    const step = event.shiftKey ? 0.1 : 0.02
    const base = targetRef.current ?? curRef.current
    if (event.key === 'ArrowLeft') {
      event.preventDefault()
      glideTo(base - step)
    } else if (event.key === 'ArrowRight') {
      event.preventDefault()
      glideTo(base + step)
    } else if (event.key === 'Home') {
      event.preventDefault()
      glideTo(1)
    } else if (event.key === 'End') {
      event.preventDefault()
      glideTo(0)
    }
  }

  const numericRatio = Number.isFinite(canvasRatio) && canvasRatio > 0 ? canvasRatio : 16 / 9
  const fittedStyle = (() => {
    if (!fitContainer) return { aspectRatio }
    if (wrapSize.width <= 0 || wrapSize.height <= 0) {
      return { width: '100%', height: '100%' }
    }
    if (wrapSize.width / wrapSize.height > numericRatio) {
      const h = Math.max(120, Math.floor(wrapSize.height))
      const w = Math.max(120, Math.floor(h * numericRatio))
      return { width: `${w}px`, height: `${h}px` }
    }
    const w = Math.max(120, Math.floor(wrapSize.width))
    const h = Math.max(90, Math.floor(w / numericRatio))
    return { width: `${w}px`, height: `${h}px` }
  })()

  const w = boxSize.width
  const h = boxSize.height
  const hasGeom = w > 0 && h > 0
  const x = p * w
  const top = x - bend
  const curvePath = hasGeom
    ? `M ${top.toFixed(2)} 0 Q ${(x + bend).toFixed(2)} ${(h / 2).toFixed(2)} ${top.toFixed(2)} ${h.toFixed(2)}`
    : ''
  const clipPath = hasGeom
    ? `path("M 0 0 L ${top.toFixed(2)} 0 Q ${(x + bend).toFixed(2)} ${(h / 2).toFixed(2)} ${top.toFixed(2)} ${h.toFixed(2)} L 0 ${h.toFixed(2)} Z")`
    : `inset(0 ${((1 - p) * 100).toFixed(3)}% 0 0)`

  const handleInset = 20
  const handleLeftPx = hasGeom ? clamp(x, handleInset, Math.max(handleInset, w - handleInset)) : null

  const frameNode = (
    <div
      ref={rootRef}
      style={fittedStyle}
      data-held={held ? 'true' : undefined}
      data-compare-split={p.toFixed(4)}
      onPointerDown={onPointerDown}
      onPointerMove={onPointerMove}
      onPointerUp={onPointerEnd}
      onPointerCancel={onPointerEnd}
      onLostPointerCapture={onPointerEnd}
      onMouseDown={e => {
        e.preventDefault()
        e.stopPropagation()
      }}
      onDragStart={e => e.preventDefault()}
      onDoubleClick={e => {
        e.stopPropagation()
        if (pressedHandleRef.current) glideTo(0.5)
      }}
      className={`wp-compare-frame relative ${fitContainer ? '' : 'w-full'} overflow-hidden rounded-2xl border cursor-ew-resize ${surfaceClassName} ${className}`}
    >
      <img
        src={afterSrc}
        alt={afterLabel}
        draggable={false}
        className="absolute inset-0 h-full w-full object-contain"
      />
      <div className="wp-compare-before" style={{ clipPath }}>
        <img
          src={beforeSrc}
          alt={beforeLabel}
          draggable={false}
          className="h-full w-full object-contain"
        />
      </div>

      <span className="wp-compare-tag wp-compare-tag--left" data-off={p < 0.22 ? 'true' : undefined}>
        {beforeLabel}
      </span>
      <span className="wp-compare-tag wp-compare-tag--right" data-off={p > 0.78 ? 'true' : undefined}>
        {afterLabel}
      </span>

      {hasGeom ? (
        <svg className="wp-compare-line" width={w} height={h} viewBox={`0 0 ${w} ${h}`} aria-hidden="true">
          <path d={curvePath} />
        </svg>
      ) : null}

      <span
        className="wp-compare-grip"
        style={{ left: handleLeftPx !== null ? `${handleLeftPx.toFixed(2)}px` : `${(p * 100).toFixed(2)}%` }}
      >
        <span
          data-compare-handle=""
          role="slider"
          tabIndex={0}
          aria-label="左右对比滑块"
          aria-valuemin={0}
          aria-valuemax={100}
          aria-valuenow={Math.round(p * 100)}
          onKeyDown={onKeyDown}
          className="wp-compare-knob"
        >
          <svg width="16" height="10" viewBox="0 0 16 10" aria-hidden="true">
            <path
              d="M5 1 1 5l4 4M11 1l4 4-4 4"
              fill="none"
              stroke="currentColor"
              strokeWidth="1.8"
              strokeLinecap="round"
              strokeLinejoin="round"
            />
          </svg>
        </span>
      </span>
    </div>
  )

  if (fitContainer) {
    return (
      <div ref={stageWrapRef} className="flex h-full w-full items-center justify-center overflow-hidden">
        {frameNode}
      </div>
    )
  }

  return frameNode
}
