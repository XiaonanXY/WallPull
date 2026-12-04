import { useCallback, useEffect, useLayoutEffect, useRef } from 'react'
import { CaretLeft, CaretRight } from '@phosphor-icons/react'
import { clamp, prefersReducedMotion } from '../../appConfig.js'

const OMEGA = 10.5
const MAX_BLUR = 2.6

function evalSpring(move, now) {
  const s = Math.max(now - move.at, 0) / 1000
  const decay = Math.exp(-OMEGA * s)
  const eX = move.fromX - move.toX, bX = move.vx0 + OMEGA * eX
  const eW = move.fromW - move.toW, bW = move.vw0 + OMEGA * eW
  return {
    x: move.toX + (eX + bX * s) * decay,
    vx: (move.vx0 - OMEGA * bX * s) * decay,
    w: move.toW + (eW + bW * s) * decay,
    vw: (move.vw0 - OMEGA * bW * s) * decay,
  }
}

const restMove = (left, width, at) => ({ fromX: left, toX: left, vx0: 0, fromW: width, toW: width, vw0: 0, at })

/**
 * Persistent critically-damped sliding-pill pagination (matching BlurDistanceTabs feel):
 * zero unmount/remount snap, GPU-only translate3d + subtle velocity blur, plus hover prefetch.
 */
export default function AnimatedPagination({
  items = [],
  currentPage = 1,
  pageCount = 1,
  onStep,
  onSelect,
  onPrefetchPage,
}) {
  const listRef = useRef(null)
  const pillRef = useRef(null)
  const btnMapRef = useRef(new Map())
  const moveRef = useRef(null)
  const rafRef = useRef(0)
  const maxSpanRef = useRef(1)
  const lastRootWRef = useRef(0)
  const currentPageRef = useRef(currentPage)
  currentPageRef.current = currentPage

  const applyFrame = useCallback((x, w, blurPx) => {
    const pill = pillRef.current
    if (!pill) return
    pill.style.transform = `translate3d(${x.toFixed(2)}px, 0px, 0px)`
    pill.style.width = `${Math.max(0, w).toFixed(2)}px`
    pill.style.opacity = w > 0 ? '1' : '0'
    pill.style.filter = blurPx > 0.04 ? `blur(${blurPx.toFixed(2)}px)` : 'none'
  }, [])

  const measureTarget = useCallback((pageNum = currentPageRef.current) => {
    const root = listRef.current
    const btn = btnMapRef.current.get(pageNum)
    if (!root || !btn) return null
    const rr = root.getBoundingClientRect()
    const br = btn.getBoundingClientRect()
    maxSpanRef.current = Math.max(1, rr.width - br.width)
    return { left: br.left - rr.left, width: br.width }
  }, [])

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
      const { x, vx, w, vw } = evalSpring(move, now)
      const dx = move.toX - move.fromX
      let blurPx = 0
      if (!prefersReducedMotion() && Math.abs(dx) > 1) {
        const p = clamp((x - move.fromX) / dx, 0, 1)
        blurPx = clamp(Math.abs(dx) / Math.max(1, maxSpanRef.current), 0, 1) * MAX_BLUR * 4 * p * (1 - p)
      }
      if (Math.abs(x - move.toX) <= 0.06 && Math.abs(vx) <= 0.6 && Math.abs(w - move.toW) <= 0.06 && Math.abs(vw) <= 0.6) {
        moveRef.current = restMove(move.toX, move.toW, now)
        applyFrame(move.toX, move.toW, 0)
        return
      }
      applyFrame(x, w, blurPx)
      rafRef.current = globalThis.requestAnimationFrame(tick)
    }
    rafRef.current = globalThis.requestAnimationFrame(tick)
  }, [applyFrame])

  const itemsKey = items.join(',')
  useLayoutEffect(() => {
    const target = measureTarget(currentPage)
    if (!target || target.width <= 0) return
    const now = performance.now()
    const prev = moveRef.current
    if (!prev || prefersReducedMotion()) { snapTo(target, now); return }
    if (Math.abs(prev.toX - target.left) < 0.25 && Math.abs(prev.toW - target.width) < 0.25) return
    const cur = evalSpring(prev, now)
    moveRef.current = { fromX: cur.x, toX: target.left, vx0: cur.vx, fromW: cur.w, toW: target.width, vw0: cur.vw, at: now }
    startLoop()
  }, [currentPage, itemsKey, measureTarget, snapTo, startLoop])

  useEffect(() => {
    const root = listRef.current
    if (!root) return undefined
    lastRootWRef.current = root.getBoundingClientRect().width
    const ro = new ResizeObserver(() => {
      const w = root.getBoundingClientRect().width
      if (Math.abs(w - lastRootWRef.current) < 0.5) return
      lastRootWRef.current = w
      const target = measureTarget()
      if (target?.width > 0) snapTo(target, performance.now())
    })
    ro.observe(root)
    return () => {
      ro.disconnect()
      if (rafRef.current) { globalThis.cancelAnimationFrame(rafRef.current); rafRef.current = 0 }
    }
  }, [measureTarget, snapTo])

  return (
    <nav className="relative isolate flex items-center gap-1" aria-label="分页导航">
      <button
        type="button"
        className="btn btn-ghost btn-sm h-8 w-8 min-w-0 rounded-xl px-0"
        disabled={currentPage <= 1}
        onPointerEnter={() => { if (currentPage > 1) onPrefetchPage?.(currentPage - 1) }}
        onClick={() => onStep?.(-1)}
        aria-label="上一页"
      >
        <CaretLeft size={15} weight="bold" />
      </button>
      <div ref={listRef} className="relative flex items-center gap-1">
        <span
          ref={pillRef}
          aria-hidden="true"
          className="pointer-events-none absolute top-0 left-0 h-8 rounded-xl bg-primary shadow-xs"
          style={{ opacity: 0, willChange: 'transform, width, filter' }}
        />
        {items.map(entry =>
          typeof entry === 'string' ? (
            <span
              key={entry}
              className="relative z-10 inline-flex h-8 w-6 items-center justify-center text-sm text-base-content/55 select-none"
              aria-hidden="true"
            >
              …
            </span>
          ) : (
            <button
              key={entry}
              ref={el => {
                if (el) btnMapRef.current.set(entry, el)
                else btnMapRef.current.delete(entry)
              }}
              type="button"
              aria-current={entry === currentPage ? 'page' : undefined}
              onPointerEnter={() => { if (entry !== currentPage) onPrefetchPage?.(entry) }}
              onClick={() => { if (entry !== currentPage) onSelect?.(entry) }}
              className={`relative z-10 inline-flex h-8 min-w-8 cursor-pointer items-center justify-center rounded-xl px-2.5 text-sm font-medium tabular-nums transition-colors duration-200 ${
                entry === currentPage
                  ? 'text-primary-content'
                  : 'text-base-content/78 hover:bg-base-content/7 hover:text-base-content'
              }`}
            >
              {entry}
            </button>
          ),
        )}
      </div>
      <button
        type="button"
        className="btn btn-ghost btn-sm h-8 w-8 min-w-0 rounded-xl px-0"
        disabled={currentPage >= pageCount}
        onPointerEnter={() => { if (currentPage < pageCount) onPrefetchPage?.(currentPage + 1) }}
        onClick={() => onStep?.(1)}
        aria-label="下一页"
      >
        <CaretRight size={15} weight="bold" />
      </button>
    </nav>
  )
}
