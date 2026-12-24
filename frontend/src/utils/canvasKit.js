import { useCallback, useEffect, useRef } from 'react'

export const BAYER_4X4 = [
  [0, 8 / 16, 2 / 16, 10 / 16],
  [12 / 16, 4 / 16, 14 / 16, 6 / 16],
  [3 / 16, 11 / 16, 1 / 16, 9 / 16],
  [15 / 16, 7 / 16, 13 / 16, 5 / 16],
]

export function syncCanvas2D(canvas, w, h, dpr = globalThis.devicePixelRatio || 1, clear = true) {
  const ctx = canvas?.getContext('2d')
  if (!ctx) return null
  const pw = Math.max(1, Math.round(w * dpr))
  const ph = Math.max(1, Math.round(h * dpr))
  if (canvas.width !== pw || canvas.height !== ph) {
    canvas.width = pw
    canvas.height = ph
  }
  ctx.setTransform(dpr, 0, 0, dpr, 0, 0)
  if (clear) ctx.clearRect(0, 0, w, h)
  return ctx
}

export function drawRoundedRect(ctx, x, y, w, h, r) {
  ctx.beginPath()
  if (ctx.roundRect) {
    ctx.roundRect(x, y, w, h, r)
  } else {
    ctx.moveTo(x + r, y)
    ctx.arcTo(x + w, y, x + w, y + h, r)
    ctx.arcTo(x + w, y + h, x, y + h, r)
    ctx.arcTo(x, y + h, x, y, r)
    ctx.arcTo(x, y, x + w, y, r)
    ctx.closePath()
  }
}

export const easeOutCubic = t => 1 - (1 - Math.max(0, Math.min(1, t))) ** 3

export const easeInOutCubic = t => {
  const c = Math.max(0, Math.min(1, t))
  return c < 0.5 ? 4 * c * c * c : 1 - (-2 * c + 2) ** 3 / 2
}

export const qBezier = (p0, p1, p2, t) =>
  (1 - t) * (1 - t) * p0 + 2 * (1 - t) * t * p1 + t * t * p2

export function lerpRGB(a, b, t) {
  const c = Math.max(0, Math.min(1, t))
  return `rgb(${Math.round(a[0] + (b[0] - a[0]) * c)},${Math.round(a[1] + (b[1] - a[1]) * c)},${Math.round(a[2] + (b[2] - a[2]) * c)})`
}

export function stepSpring1D(s, stiffness, damping, dtSec) {
  const dt = Math.min(0.05, Math.max(0.001, dtSec))
  const n = Math.max(1, Math.min(8, Math.ceil(dt / 0.008)))
  const h = dt / n
  for (let i = 0; i < n; i += 1) {
    s.velocity += (-stiffness * (s.value - s.target) - damping * s.velocity) * h
    s.value += s.velocity * h
  }
}

export const springSettled1D = s =>
  Math.abs(s.value - s.target) < 0.0008 && Math.abs(s.velocity) < 0.004

export function unpackBitFont(cols, rows, spec) {
  const out = {}
  for (const [ch, hex] of Object.entries(spec)) {
    const bits = BigInt(`0x${hex}`).toString(2).padStart(cols * rows, '0')
    out[ch] = Array.from({ length: rows }, (_, r) => bits.slice(r * cols, (r + 1) * cols))
  }
  return out
}

export function useLatest(value) {
  const ref = useRef(value)
  ref.current = value
  return ref
}

export function useRafWake(drawFn, onStop) {
  const rafRef = useRef(0)
  const drawRef = useLatest(drawFn)
  const stopRef = useLatest(onStop)
  const stop = useCallback(() => {
    if (rafRef.current) {
      globalThis.cancelAnimationFrame(rafRef.current)
      rafRef.current = 0
    }
    stopRef.current?.()
  }, [stopRef])
  const wake = useCallback(() => {
    if (rafRef.current) return
    const tick = now => {
      if (drawRef.current(now)) rafRef.current = globalThis.requestAnimationFrame(tick)
      else {
        rafRef.current = 0
        stopRef.current?.()
      }
    }
    if (drawRef.current(globalThis.performance?.now?.() ?? Date.now())) {
      rafRef.current = globalThis.requestAnimationFrame(tick)
    } else {
      stopRef.current?.()
    }
  }, [drawRef, stopRef])
  useEffect(() => stop, [stop])
  return { wake, stop, rafRef }
}
