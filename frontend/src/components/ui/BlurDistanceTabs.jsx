import { useCallback, useEffect, useLayoutEffect, useRef } from 'react'
import { useReducedMotion } from 'motion/react'
import { clamp } from '../../appConfig.js'

const OMEGA = 9
const MAX_BLUR = 4

function evalSpring(move, now) {
  const s = Math.max(now - move.at, 0) / 1000, decay = Math.exp(-OMEGA * s)
  const eX = move.fromX - move.toX, bX = move.vx0 + OMEGA * eX
  const eW = move.fromW - move.toW, bW = move.vw0 + OMEGA * eW
  return { x: move.toX + (eX + bX * s) * decay, vx: (move.vx0 - OMEGA * bX * s) * decay, w: move.toW + (eW + bW * s) * decay, vw: (move.vw0 - OMEGA * bW * s) * decay }
}

const restMove = (left, width, at) => ({ fromX: left, toX: left, vx0: 0, fromW: width, toW: width, vw0: 0, at })

export default function BlurDistanceTabs({ items, value, onChange, ariaLabel = '壁纸类型', className = '' }) {
  const reduceMotion = Boolean(useReducedMotion())
  const reduceRef = useRef(reduceMotion)
  reduceRef.current = reduceMotion

  const rootRef = useRef(null), pillRef = useRef(null)
  const buttonRefs = useRef([]), mutedRefs = useRef([]), activeRefs = useRef([])
  const metricsRef = useRef([]), maxDistanceRef = useRef(1), moveRef = useRef(null), rafRef = useRef(0), lastRootW = useRef(0)

  const activeIndex = Math.max(0, items.findIndex(item => item.value === value))
  const activeIndexRef = useRef(activeIndex)
  activeIndexRef.current = activeIndex

  const applyFrame = useCallback((x, w, blurPx) => {
    const pill = pillRef.current
    if (pill) {
      pill.style.transform = `translate3d(${x.toFixed(2)}px, 0px, 0px)`
      pill.style.width = `${Math.max(0, w).toFixed(2)}px`
      pill.style.opacity = w > 0 ? '1' : '0'
      pill.style.filter = blurPx > 0.04 ? `blur(${blurPx.toFixed(2)}px)` : 'none'
    }
    const metrics = metricsRef.current, pillRight = x + w
    for (let i = 0; i < metrics.length; i += 1) {
      const m = metrics[i]
      if (!m || m.width <= 0) continue
      const cover = clamp(Math.max(0, Math.min(pillRight, m.left + m.width) - Math.max(x, m.left)) / m.width, 0, 1)
      if (mutedRefs.current[i]) mutedRefs.current[i].style.opacity = (1 - cover).toFixed(3)
      if (activeRefs.current[i]) activeRefs.current[i].style.opacity = cover.toFixed(3)
    }
  }, [])

  const measureTabs = useCallback(() => {
    const root = rootRef.current
    if (!root) return []
    const rr = root.getBoundingClientRect()
    const next = items.map((_, i) => { const r = buttonRefs.current[i]?.getBoundingClientRect(); return r ? { left: r.left - rr.left, width: r.width } : { left: 0, width: 0 } })
    metricsRef.current = next
    maxDistanceRef.current = next.length >= 2 ? Math.max(1, Math.abs(next[next.length - 1].left - next[0].left)) : 1
    return next
  }, [items])

  const snapTo = useCallback((target, now) => {
    if (rafRef.current) { globalThis.cancelAnimationFrame(rafRef.current); rafRef.current = 0 }
    moveRef.current = restMove(target.left, target.width, now)
    applyFrame(target.left, target.width, 0)
  }, [applyFrame])

  const startLoop = useCallback(() => {
    if (rafRef.current) return
    const tick = now => {
      rafRef.current = 0
      const move = moveRef.current
      if (!move) return
      const { x, vx, w, vw } = evalSpring(move, now), dx = move.toX - move.fromX
      let blurPx = 0
      if (!reduceRef.current && Math.abs(dx) > 1) {
        const p = clamp((x - move.fromX) / dx, 0, 1)
        blurPx = clamp(Math.abs(dx) / Math.max(1, maxDistanceRef.current), 0, 1) * MAX_BLUR * 4 * p * (1 - p)
      }
      if (Math.abs(x - move.toX) <= 0.06 && Math.abs(vx) <= 0.6 && Math.abs(w - move.toW) <= 0.06 && Math.abs(vw) <= 0.6) {
        moveRef.current = restMove(move.toX, move.toW, now); applyFrame(move.toX, move.toW, 0); return
      }
      applyFrame(x, w, blurPx)
      rafRef.current = globalThis.requestAnimationFrame(tick)
    }
    rafRef.current = globalThis.requestAnimationFrame(tick)
  }, [applyFrame])

  useLayoutEffect(() => {
    const cached = metricsRef.current
    const target = (cached.length !== items.length || !cached[activeIndex]?.width ? measureTabs() : cached)[activeIndex]
    if (!target || target.width <= 0) return
    const now = performance.now(), prev = moveRef.current
    if (!prev || reduceRef.current) { snapTo(target, now); return }
    if (Math.abs(prev.toX - target.left) < 0.25 && Math.abs(prev.toW - target.width) < 0.25) return
    const cur = evalSpring(prev, now)
    moveRef.current = { fromX: cur.x, toX: target.left, vx0: cur.vx, fromW: cur.w, toW: target.width, vw0: cur.vw, at: now }
    startLoop()
  }, [activeIndex, items.length, measureTabs, snapTo, startLoop])

  useEffect(() => {
    const root = rootRef.current
    if (!root) return undefined
    lastRootW.current = root.getBoundingClientRect().width
    const ro = new ResizeObserver(() => {
      const w = root.getBoundingClientRect().width
      if (Math.abs(w - lastRootW.current) < 0.5) return
      lastRootW.current = w
      const target = measureTabs()[activeIndexRef.current]
      if (target?.width > 0) snapTo(target, performance.now())
    })
    ro.observe(root)
    return () => { ro.disconnect(); if (rafRef.current) { globalThis.cancelAnimationFrame(rafRef.current); rafRef.current = 0 } }
  }, [measureTabs, snapTo])

  return (
    <div ref={rootRef} className={`blur-dist-tabs ${className}`.trim()} role="tablist" aria-label={ariaLabel}>
      <span ref={pillRef} className="blur-dist-tabs__pill" aria-hidden="true" />
      {items.map((item, idx) => {
        const isActive = idx === activeIndex
        return (
          <button
            key={item.value} ref={el => { buttonRefs.current[idx] = el }} type="button" role="tab"
            aria-selected={isActive} tabIndex={isActive ? 0 : -1} className="blur-dist-tabs__tab"
            onClick={() => onChange(item.value)}
            onKeyDown={e => {
              if (e.key !== 'ArrowRight' && e.key !== 'ArrowLeft') return
              e.preventDefault()
              const nextIdx = (idx + (e.key === 'ArrowRight' ? 1 : items.length - 1)) % items.length
              onChange(items[nextIdx].value); buttonRefs.current[nextIdx]?.focus()
            }}
          >
            <span ref={el => { mutedRefs.current[idx] = el }} className="blur-dist-tabs__label blur-dist-tabs__label--muted">{item.label}</span>
            <span ref={el => { activeRefs.current[idx] = el }} className="blur-dist-tabs__label blur-dist-tabs__label--active" aria-hidden="true">{item.label}</span>
          </button>
        )
      })}
    </div>
  )
}
