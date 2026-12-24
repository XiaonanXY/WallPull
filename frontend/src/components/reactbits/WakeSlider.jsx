import { useCallback, useEffect, useLayoutEffect, useMemo, useRef } from 'react'
import { frame, useMotionValue, useMotionValueEvent, useReducedMotion, useSpring, useVelocity } from 'motion/react'
import { clamp } from '../../appConfig.js'

const smoothstep = s => s * s * (3 - 2 * s)
const toPct = (v, min, max) => (max > min ? ((v - min) / (max - min)) * 100 : 0)
const snap = (v, min, max, step) => {
  if (!(max > min)) return min
  if (!(step > 0)) return clamp(v, min, max)
  const lastWhole = min + Math.floor(+((max - min) / step).toFixed(6)) * step
  const grid = clamp(Math.round((v - min) / step) * step + min, min, lastWhole)
  return +(lastWhole < max && Math.abs(v - max) <= Math.abs(v - grid) ? max : grid).toFixed(6)
}

export default function WakeSlider({
  value: valueProp = 50, onChange, min = 0, max = 100, step = 1, bars = 32,
  height = 30, restHeight = 8, gap = 4, fillColor = '#7c3aed', trackColor = '#e4e2ec',
  crestColor = '#ffffff', disabled = false, ariaLabel = 'Value', className = '',
}) {
  const value = clamp(valueProp, min, max)
  const pct = toPct(value, min, max)
  const reduce = useReducedMotion()
  const rest = Math.min(restHeight, height - 1) / height

  const rootRef = useRef(null), trackRef = useRef(null), handleRef = useRef(null)
  const barEls = useRef([]), crestEls = useRef([]), pointerId = useRef(null), lastAmp = useRef(0)
  const latest = useRef(value)
  latest.current = value

  const target = useMotionValue(pct)
  const w0 = 9.23 / 0.3
  const head = useSpring(target, { stiffness: w0 * w0, damping: 2 * w0, mass: 1 })
  const speed = useSpring(useVelocity(head), { stiffness: 400, damping: 50, mass: 1 })

  useEffect(() => {
    if (reduce) { target.jump(pct); head.jump(pct); speed.jump(0) }
    else target.set(pct)
  }, [head, pct, reduce, speed, target])

  const paint = (force = false) => {
    const p = clamp(reduce ? pct : head.get(), 0, 100)
    const h = (p / 100) * (bars - 1)
    const v = reduce ? 0 : speed.get(), amp = smoothstep(clamp(Math.abs(v) / 320, 0, 1))
    const dir = Math.sign(v) || 1, r = 1.5 + 4.5 * amp, behind = r * 1.6, ahead = r * 0.7
    const litCount = p <= 0.2 ? 0 : Math.max(1, Math.round((p / 100) * bars)), flat = !force && amp < 0.002 && lastAmp.current < 0.002
    for (let i = 0; i < bars; i++) {
      const el = barEls.current[i]
      if (!el) continue
      const on = i < litCount ? 'true' : 'false'
      if (el.dataset.on !== on) el.dataset.on = on
      if (flat) continue
      const d = i - h, R = d * dir < 0 ? behind : ahead
      const lift = Math.abs(d) < R ? amp * Math.cos((Math.PI * d) / (2 * R)) ** 2 : 0
      el.style.transform = `scaleY(${rest + lift * (1 - rest)})`
      if (crestEls.current[i]) crestEls.current[i].style.opacity = String(lift)
    }
    lastAmp.current = amp
  }
  const paintRef = useRef(paint)
  paintRef.current = paint
  const run = useCallback(() => paintRef.current(), [])
  const schedule = useCallback(() => frame.render(run, false, true), [run])
  useMotionValueEvent(head, 'change', schedule)
  useMotionValueEvent(speed, 'change', schedule)
  useLayoutEffect(() => { paintRef.current(true) })

  const commit = next => { const clean = snap(next, min, max, step); if (clean !== latest.current) { latest.current = clean; onChange?.(clean) } }
  const commitFromX = x => { const r = trackRef.current?.getBoundingClientRect(); if (r?.width) commit(min + clamp((x - r.left) / r.width, 0, 1) * (max - min)) }

  const barNodes = useMemo(() => {
    barEls.current.length = crestEls.current.length = bars
    return Array.from({ length: bars }, (_, i) => (
      <span key={i} ref={el => { barEls.current[i] = el }} className="wake-slider__bar">
        {crestColor ? <span ref={el => { crestEls.current[i] = el }} className="wake-slider__crest" /> : null}
      </span>
    ))
  }, [bars, crestColor])

  return (
    <div ref={rootRef} className={`wake-slider${className ? ` ${className}` : ''}`} aria-disabled={disabled || undefined} style={{ '--ws-fill': fillColor, '--ws-track': trackColor, '--ws-crest': crestColor || fillColor, '--ws-height': `${height}px`, '--ws-gap': `${gap}px`, '--ws-rest': rest }}>
      <div
        ref={trackRef} className="wake-slider__track"
        onPointerDown={e => {
          if (disabled || pointerId.current !== null) return
          pointerId.current = e.pointerId
          try { e.currentTarget.setPointerCapture(e.pointerId) } catch { /* ignore */ }
          rootRef.current?.removeAttribute('data-instant'); handleRef.current?.focus({ preventScroll: true }); commitFromX(e.clientX)
        }}
        onPointerMove={e => { if (e.pointerId === pointerId.current) commitFromX(e.clientX) }}
        onPointerUp={e => { if (e.pointerId === pointerId.current) pointerId.current = null }}
        onPointerCancel={e => { if (e.pointerId === pointerId.current) pointerId.current = null }}
        onLostPointerCapture={() => { pointerId.current = null }}
      >
        {barNodes}
        <button
          ref={handleRef} type="button" role="slider" className="wake-slider__handle" tabIndex={disabled ? -1 : 0}
          aria-label={ariaLabel} aria-valuemin={min} aria-valuemax={max} aria-valuenow={value}
          onKeyDown={e => {
            if (disabled) return
            const jumps = { ArrowRight: value + step, ArrowUp: value + step, ArrowLeft: value - step, ArrowDown: value - step, PageUp: value + step * 10, PageDown: value - step * 10, Home: min, End: max }
            if (!(e.key in jumps)) return
            e.preventDefault()
            const clean = snap(jumps[e.key], min, max, step), p = toPct(clean, min, max)
            rootRef.current?.setAttribute('data-instant', 'true')
            head.jump(p); speed.jump(0); target.jump(p); commit(clean)
          }}
        />
      </div>
    </div>
  )
}
