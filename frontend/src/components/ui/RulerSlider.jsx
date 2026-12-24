import { useEffect, useRef, useState } from 'react'
import { animate, motion, useMotionValue, useReducedMotion, useTransform } from 'motion/react'
import { clamp } from '../../appConfig.js'
import RollingDigits from './RollingDigits.jsx'

const rubber = (dist, limit = 34) => Math.sign(dist) * (1 - 1 / ((Math.abs(dist) * 0.55) / limit + 1)) * limit
const glideSpring = { type: 'spring', stiffness: 420, damping: 32 }

export default function RulerSlider({
  label = '缩放比例',
  value = 100,
  onChange,
  onCommit,
  min = 100,
  max = 400,
  step = 5,
  majorEvery = 5,
  spacing = 8,
  unit = '%',
  disabled = false,
  className = '',
}) {
  const reduced = useReducedMotion()
  const viewportRef = useRef(null)
  const dragRef = useRef(null)
  const animRef = useRef(null)
  const wheelTimerRef = useRef(null)
  const [dragging, setDragging] = useState(false)

  const perUnit = spacing / step
  const snap = raw => clamp(Math.round((raw - min) / step) * step + min, min, max)
  const snappedValue = snap(value)
  const latestRef = useRef(snappedValue)
  const pos = useMotionValue(snappedValue)
  const tapeX = useTransform(pos, at => -(at - min) * perUnit)

  useEffect(() => {
    if (snappedValue !== latestRef.current && !dragRef.current) {
      if (wheelTimerRef.current) { globalThis.clearTimeout(wheelTimerRef.current); wheelTimerRef.current = null }
      latestRef.current = snappedValue
      animRef.current?.stop()
      if (reduced) pos.jump(snappedValue)
      else animRef.current = animate(pos, snappedValue, glideSpring)
    }
  }, [pos, reduced, snappedValue])

  useEffect(() => () => {
    animRef.current?.stop()
    if (wheelTimerRef.current) globalThis.clearTimeout(wheelTimerRef.current)
  }, [])

  const emit = next => {
    if (next === latestRef.current) return
    latestRef.current = next
    onChange?.(next)
  }

  const glideTo = next => {
    if (wheelTimerRef.current) { globalThis.clearTimeout(wheelTimerRef.current); wheelTimerRef.current = null }
    const target = snap(next)
    animRef.current?.stop()
    emit(target)
    if (reduced) pos.jump(target)
    else animRef.current = animate(pos, target, glideSpring)
    onCommit?.(target)
  }

  const wheelHandlerRef = useRef(null)
  wheelHandlerRef.current = event => {
    event.stopPropagation()
    const delta = Math.abs(event.deltaX) > Math.abs(event.deltaY) ? event.deltaX : -event.deltaY
    if (!delta) return
    event.preventDefault()
    animRef.current?.stop()
    const next = clamp(pos.get() + delta / perUnit, min, max)
    pos.set(next)
    emit(snap(next))
    if (wheelTimerRef.current) globalThis.clearTimeout(wheelTimerRef.current)
    wheelTimerRef.current = globalThis.setTimeout(() => glideTo(pos.get()), 110)
  }

  useEffect(() => {
    const el = viewportRef.current
    if (!el || disabled) return undefined
    const onWheel = event => wheelHandlerRef.current?.(event)
    el.addEventListener('wheel', onWheel, { passive: false })
    return () => el.removeEventListener('wheel', onWheel)
  }, [disabled])

  const majorStep = step * majorEvery
  const majors = []
  for (let v = min; v <= max; v += majorStep) majors.push(v)

  return (
    <div className={`wp-ruler-root inline-flex items-center gap-2.5 rounded-full border border-base-300/80 bg-base-100/88 px-3 py-1 shadow-lg backdrop-blur-xl ${className}`}>
      <span className="shrink-0 text-[11px] font-medium text-base-content/68">{label}</span>
      <div
        ref={viewportRef}
        role="slider"
        tabIndex={disabled ? -1 : 0}
        aria-label={label}
        aria-valuemin={min}
        aria-valuemax={max}
        aria-valuenow={snappedValue}
        onPointerDown={e => {
          e.stopPropagation()
          if (disabled || e.button !== 0 || !e.isPrimary) return
          if (wheelTimerRef.current) { globalThis.clearTimeout(wheelTimerRef.current); wheelTimerRef.current = null }
          animRef.current?.stop()
          try { e.currentTarget.setPointerCapture(e.pointerId) } catch { /* ignore */ }
          dragRef.current = { pointer: e.pointerId, x: e.clientX, from: pos.get(), moved: false }
        }}
        onDoubleClick={e => e.stopPropagation()}
        onPointerMove={e => {
          const s = dragRef.current
          if (!s || s.pointer !== e.pointerId) return
          const dx = e.clientX - s.x
          if (!s.moved && Math.abs(dx) < 3) return
          s.moved = true
          setDragging(true)
          const raw = s.from - dx / perUnit
          const edge = clamp(raw, min, max)
          pos.set(reduced ? edge : edge + rubber((raw - edge) * perUnit) / perUnit)
          emit(snap(edge))
        }}
        onPointerUp={e => {
          const s = dragRef.current
          if (!s || s.pointer !== e.pointerId) return
          dragRef.current = null
          setDragging(false)
          if (!s.moved) {
            const r = viewportRef.current?.getBoundingClientRect()
            if (r) glideTo(pos.get() + (e.clientX - (r.left + r.width / 2)) / perUnit)
            return
          }
          glideTo(pos.get())
        }}
        onPointerCancel={e => { if (!dragRef.current || dragRef.current.pointer !== e.pointerId) return; dragRef.current = null; setDragging(false); glideTo(pos.get()) }}
        onLostPointerCapture={() => { if (!dragRef.current) return; dragRef.current = null; setDragging(false); glideTo(pos.get()) }}
        onKeyDown={e => {
          if (disabled) return
          const delta = e.shiftKey ? majorStep : step
          if (e.key === 'ArrowRight' || e.key === 'ArrowUp') { e.preventDefault(); glideTo(latestRef.current + delta) }
          else if (e.key === 'ArrowLeft' || e.key === 'ArrowDown') { e.preventDefault(); glideTo(latestRef.current - delta) }
          else if (e.key === 'Home') { e.preventDefault(); glideTo(min) }
          else if (e.key === 'End') { e.preventDefault(); glideTo(max) }
        }}
        className={`relative h-7 w-40 touch-none overflow-hidden rounded-full outline-none select-none ${dragging ? 'cursor-grabbing' : 'cursor-grab'}`}
        style={{
          maskImage: 'linear-gradient(90deg, transparent 0%, black 18%, black 82%, transparent 100%)',
          WebkitMaskImage: 'linear-gradient(90deg, transparent 0%, black 18%, black 82%, transparent 100%)',
        }}
      >
        <motion.div style={{ x: tapeX, width: (max - min) * perUnit + 1, left: '50%' }} className="wp-ruler-tape pointer-events-none absolute top-0 h-full">
          <span className="absolute inset-x-0 bottom-0.5 h-2.5 opacity-45" style={{ backgroundImage: `repeating-linear-gradient(90deg, currentColor 0 1px, transparent 1px ${spacing}px)` }} />
          {majors.map(mark => (
            <span key={mark} style={{ left: (mark - min) * perUnit }} className="absolute bottom-0 flex -translate-x-1/2 flex-col items-center">
              <span className="text-[11px] leading-none font-medium text-base-content/68 tabular-nums">{mark}</span>
              <span className="mt-0.5 h-2.5 w-[1.5px] bg-base-content/55" />
            </span>
          ))}
        </motion.div>
        <span aria-hidden="true" className="pointer-events-none absolute top-0 bottom-0 left-1/2 w-[2px] -translate-x-1/2 rounded-full bg-primary shadow-[0_0_6px_var(--color-primary)]" />
      </div>
      <span className="min-w-11 text-right text-xs font-bold text-primary-ink">
        <RollingDigits value={`${snappedValue}${unit}`} />
      </span>
    </div>
  )
}
