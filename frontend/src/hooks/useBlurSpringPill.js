import { useCallback, useEffect, useRef } from 'react'
import { clamp, prefersReducedMotion } from '../appConfig.js'

/**
 * Shared critically-damped sliding pill spring engine with velocity-proportional blur,
 * driving both BlurDistanceTabs and AnimatedPagination with zero duplicated math.
 */
export default function useBlurSpringPill({ omega = 9.5, maxBlur = 3.5, onFrame = null } = {}) {
  const pillRef = useRef(null)
  const moveRef = useRef(null)
  const rafRef = useRef(0)
  const maxSpanRef = useRef(1)
  const onFrameRef = useRef(onFrame)
  onFrameRef.current = onFrame

  const evalSpring = useCallback(
    (move, now) => {
      const s = Math.max(now - move.at, 0) / 1000
      const decay = Math.exp(-omega * s)
      const eX = move.fromX - move.toX
      const bX = move.vx0 + omega * eX
      const eW = move.fromW - move.toW
      const bW = move.vw0 + omega * eW
      return {
        x: move.toX + (eX + bX * s) * decay,
        vx: (move.vx0 - omega * bX * s) * decay,
        w: move.toW + (eW + bW * s) * decay,
        vw: (move.vw0 - omega * bW * s) * decay,
      }
    },
    [omega],
  )

  const applyFrame = useCallback((x, w, blurPx) => {
    const pill = pillRef.current
    if (pill) {
      pill.style.transform = `translate3d(${x.toFixed(2)}px, 0px, 0px)`
      pill.style.width = `${Math.max(0, w).toFixed(2)}px`
      pill.style.opacity = w > 0 ? '1' : '0'
      pill.style.filter = blurPx > 0.04 ? `blur(${blurPx.toFixed(2)}px)` : 'none'
    }
    onFrameRef.current?.(x, w, blurPx)
  }, [])

  const snapTo = useCallback(
    (target, now = performance.now()) => {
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
    },
    [applyFrame],
  )

  const animateTo = useCallback(
    (target, reduced = false) => {
      if (!target || target.width <= 0) return
      const now = performance.now()
      const prev = moveRef.current
      if (!prev || reduced || prefersReducedMotion()) {
        snapTo(target, now)
        return
      }
      if (Math.abs(prev.toX - target.left) < 0.25 && Math.abs(prev.toW - target.width) < 0.25) return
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
      if (rafRef.current) return
      const tick = t => {
        rafRef.current = 0
        const move = moveRef.current
        if (!move) return
        const { x, vx, w, vw } = evalSpring(move, t)
        const dx = move.toX - move.fromX
        let blurPx = 0
        if (!prefersReducedMotion() && Math.abs(dx) > 1) {
          const p = clamp((x - move.fromX) / dx, 0, 1)
          blurPx = clamp(Math.abs(dx) / Math.max(1, maxSpanRef.current), 0, 1) * maxBlur * 4 * p * (1 - p)
        }
        if (Math.abs(x - move.toX) <= 0.06 && Math.abs(vx) <= 0.6 && Math.abs(w - move.toW) <= 0.06 && Math.abs(vw) <= 0.6) {
          moveRef.current = { fromX: move.toX, toX: move.toX, vx0: 0, fromW: move.toW, toW: move.toW, vw0: 0, at: t }
          applyFrame(move.toX, move.toW, 0)
          return
        }
        applyFrame(x, w, blurPx)
        rafRef.current = globalThis.requestAnimationFrame(tick)
      }
      rafRef.current = globalThis.requestAnimationFrame(tick)
    },
    [applyFrame, evalSpring, maxBlur, snapTo],
  )

  useEffect(() => () => {
    if (rafRef.current) {
      globalThis.cancelAnimationFrame(rafRef.current)
      rafRef.current = 0
    }
  }, [])

  return { pillRef, maxSpanRef, snapTo, animateTo }
}
