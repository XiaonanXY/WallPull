import { useCallback, useEffect, useLayoutEffect, useRef } from 'react'
import { useReducedMotion } from 'motion/react'
import './BlurDistanceTabs.css'

/**
 * BlurDistanceTabs — faithful adaptation of vaunblu's "Blur that scales with distance"
 * (https://lab.vaunb.lu/blur-distance).
 *
 * Physics:
 * - Critically damped spring (OMEGA = 9 rad/s -> ~500ms settle, zero bounce) driving
 *   both pill X and pill Width, supporting velocity-preserving mid-flight interruption.
 * - Directional Gaussian blur scaled by travel distance (0..MAX_BLUR px) peaking at
 *   midpoint `4 * p * (1 - p)` and settling crisply to 0px at rest.
 * - Dual-layer label crossfade driven by real-time pill overlap ratio per tab.
 * - Zero React re-renders per frame; RAF parks cleanly at 0% CPU once settled.
 */

const OMEGA = 9
const MAX_BLUR = 4
const POS_EPS = 0.06
const VEL_EPS = 0.6

function clamp(value, lo, hi) {
  return value < lo ? lo : value > hi ? hi : value
}

function evalSpring(move, now) {
  const s = Math.max(now - move.at, 0) / 1000
  const decay = Math.exp(-OMEGA * s)

  const eX = move.fromX - move.toX
  const bX = move.vx0 + OMEGA * eX
  const x = move.toX + (eX + bX * s) * decay
  const vx = (move.vx0 - OMEGA * bX * s) * decay

  const eW = move.fromW - move.toW
  const bW = move.vw0 + OMEGA * eW
  const w = move.toW + (eW + bW * s) * decay
  const vw = (move.vw0 - OMEGA * bW * s) * decay

  return { x, vx, w, vw }
}

export default function BlurDistanceTabs({
  items,
  value,
  onChange,
  ariaLabel = '壁纸类型',
  className = '',
}) {
  const reduceMotion = Boolean(useReducedMotion())
  const reduceMotionRef = useRef(reduceMotion)
  reduceMotionRef.current = reduceMotion

  const rootRef = useRef(null)
  const pillRef = useRef(null)
  const buttonRefs = useRef([])
  const mutedRefs = useRef([])
  const activeRefs = useRef([])
  const metricsRef = useRef([]) // [{ left, width }]
  const maxDistanceRef = useRef(1)
  const moveRef = useRef(null)
  const rafRef = useRef(0)

  const activeIndex = Math.max(
    0,
    items.findIndex(item => item.value === value),
  )
  const activeIndexRef = useRef(activeIndex)
  activeIndexRef.current = activeIndex
  const lastRootWidthRef = useRef(0)

  const applyFrame = useCallback((x, w, blurPx) => {
    const pill = pillRef.current
    if (pill) {
      pill.style.transform = `translate3d(${x.toFixed(2)}px, 0px, 0px)`
      pill.style.width = `${Math.max(0, w).toFixed(2)}px`
      pill.style.opacity = w > 0 ? '1' : '0'
      pill.style.filter = blurPx > 0.04 ? `blur(${blurPx.toFixed(2)}px)` : 'none'
    }

    const metrics = metricsRef.current
    const pillRight = x + w
    for (let i = 0; i < metrics.length; i += 1) {
      const m = metrics[i]
      if (!m || m.width <= 0) continue
      const overlap = Math.max(0, Math.min(pillRight, m.left + m.width) - Math.max(x, m.left))
      const cover = clamp(overlap / m.width, 0, 1)
      const mutedEl = mutedRefs.current[i]
      const activeEl = activeRefs.current[i]
      if (mutedEl) mutedEl.style.opacity = (1 - cover).toFixed(3)
      if (activeEl) activeEl.style.opacity = cover.toFixed(3)
    }
  }, [])

  const measureTabs = useCallback(() => {
    const root = rootRef.current
    if (!root) return []
    const rootRect = root.getBoundingClientRect()
    const next = items.map((_, i) => {
      const btn = buttonRefs.current[i]
      if (!btn) return { left: 0, width: 0 }
      const rect = btn.getBoundingClientRect()
      return {
        left: rect.left - rootRect.left,
        width: rect.width,
      }
    })
    metricsRef.current = next
    if (next.length >= 2) {
      maxDistanceRef.current = Math.max(1, Math.abs(next[next.length - 1].left - next[0].left))
    } else {
      maxDistanceRef.current = 1
    }
    return next
  }, [items])

  const startLoop = useCallback(() => {
    if (rafRef.current) return
    const tick = now => {
      rafRef.current = 0
      const move = moveRef.current
      if (!move) return

      const { x, vx, w, vw } = evalSpring(move, now)
      const dx = move.toX - move.fromX
      const distance = Math.abs(dx)
      let blurPx = 0
      if (!reduceMotionRef.current && distance > 1) {
        const p = clamp((x - move.fromX) / dx, 0, 1)
        const distanceScale = clamp(distance / Math.max(1, maxDistanceRef.current), 0, 1)
        blurPx = distanceScale * MAX_BLUR * 4 * p * (1 - p)
      }

      const settled =
        Math.abs(x - move.toX) <= POS_EPS &&
        Math.abs(vx) <= VEL_EPS &&
        Math.abs(w - move.toW) <= POS_EPS &&
        Math.abs(vw) <= VEL_EPS

      if (settled) {
        moveRef.current = {
          fromX: move.toX,
          toX: move.toX,
          vx0: 0,
          fromW: move.toW,
          toW: move.toW,
          vw0: 0,
          at: now,
        }
        applyFrame(move.toX, move.toW, 0)
        return
      }

      applyFrame(x, w, blurPx)
      rafRef.current = globalThis.requestAnimationFrame(tick)
    }
    rafRef.current = globalThis.requestAnimationFrame(tick)
  }, [applyFrame])

  useLayoutEffect(() => {
    const cached = metricsRef.current
    const needsMeasure = cached.length !== items.length || !cached[activeIndex] || cached[activeIndex].width <= 0
    const metrics = needsMeasure ? measureTabs() : cached
    const target = metrics[activeIndex]
    if (!target || target.width <= 0) return

    const now = performance.now()
    const prev = moveRef.current
    if (!prev || reduceMotionRef.current) {
      if (rafRef.current) {
        globalThis.cancelAnimationFrame(rafRef.current)
        rafRef.current = 0
      }
      moveRef.current = {
        fromX: target.left,
        toX: target.left,
        vx0: 0,
        fromW: target.width,
        toW: target.width,
        vw0: 0,
        at: now,
      }
      applyFrame(target.left, target.width, 0)
      return
    }

    if (Math.abs(prev.toX - target.left) < 0.25 && Math.abs(prev.toW - target.width) < 0.25) {
      return
    }

    const cur = evalSpring(prev, now)
    moveRef.current = {
      fromX: cur.x,
      toX: target.left,
      vx0: cur.vx,
      fromW: cur.w,
      toW: target.width,
      vw0: cur.vw,
      at: now,
    }
    startLoop()
  }, [activeIndex, applyFrame, items.length, measureTabs, startLoop])

  useEffect(() => {
    const root = rootRef.current
    if (!root) return undefined

    lastRootWidthRef.current = root.getBoundingClientRect().width
    const handleResize = () => {
      const width = root.getBoundingClientRect().width
      if (Math.abs(width - lastRootWidthRef.current) < 0.5) return
      lastRootWidthRef.current = width
      const metrics = measureTabs()
      const target = metrics[activeIndexRef.current]
      if (!target || target.width <= 0) return
      if (rafRef.current) {
        globalThis.cancelAnimationFrame(rafRef.current)
        rafRef.current = 0
      }
      const now = performance.now()
      moveRef.current = {
        fromX: target.left,
        toX: target.left,
        vx0: 0,
        fromW: target.width,
        toW: target.width,
        vw0: 0,
        at: now,
      }
      applyFrame(target.left, target.width, 0)
    }

    const observer = new ResizeObserver(handleResize)
    observer.observe(root)
    return () => {
      observer.disconnect()
      if (rafRef.current) {
        globalThis.cancelAnimationFrame(rafRef.current)
        rafRef.current = 0
      }
    }
  }, [applyFrame, measureTabs])

  return (
    <div
      ref={rootRef}
      className={`blur-dist-tabs ${className}`.trim()}
      role="tablist"
      aria-label={ariaLabel}
    >
      <span ref={pillRef} className="blur-dist-tabs__pill" aria-hidden="true" />
      {items.map((item, index) => {
        const isActive = index === activeIndex
        return (
          <button
            key={item.value}
            ref={el => {
              buttonRefs.current[index] = el
            }}
            type="button"
            role="tab"
            aria-selected={isActive}
            tabIndex={isActive ? 0 : -1}
            className="blur-dist-tabs__tab"
            onClick={() => onChange(item.value)}
            onKeyDown={event => {
              if (event.key === 'ArrowRight') {
                event.preventDefault()
                const next = items[(index + 1) % items.length]
                onChange(next.value)
                buttonRefs.current[(index + 1) % items.length]?.focus()
              } else if (event.key === 'ArrowLeft') {
                event.preventDefault()
                const prevIdx = (index - 1 + items.length) % items.length
                onChange(items[prevIdx].value)
                buttonRefs.current[prevIdx]?.focus()
              }
            }}
          >
            <span
              ref={el => {
                mutedRefs.current[index] = el
              }}
              className="blur-dist-tabs__label blur-dist-tabs__label--muted"
            >
              {item.label}
            </span>
            <span
              ref={el => {
                activeRefs.current[index] = el
              }}
              className="blur-dist-tabs__label blur-dist-tabs__label--active"
              aria-hidden="true"
            >
              {item.label}
            </span>
          </button>
        )
      })}
    </div>
  )
}
