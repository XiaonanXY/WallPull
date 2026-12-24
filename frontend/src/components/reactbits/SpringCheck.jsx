import { useCallback, useEffect, useLayoutEffect, useRef } from 'react'
import { animate, useMotionValue, useMotionValueEvent, useReducedMotion } from 'motion/react'

const TICK_PATH = 'M5 14L8.5 17.5L19 6.5'
const clamp01 = v => Math.min(1, Math.max(0, v))
const zetaOf = b => (b <= 0 ? 1 : -Math.log(b) / Math.sqrt(Math.PI ** 2 + Math.log(b) ** 2))

export default function SpringCheck({
  checked = false,
  onChange,
  disabled = false,
  color = '#ffffff',
  fillColor = '#ffffff',
  checkColor = '#0b0b0f',
  boxSize = 28,
  boxRadius = 999,
  bounce = 0.32,
  ariaLabel,
  className = '',
}) {
  const reduce = useReducedMotion()
  const t = useMotionValue(checked ? 1 : 0)
  const viaPointer = useRef(false)
  const instant = useRef(false)
  const rowRef = useRef(null)
  const boxRef = useRef(null)
  const fillRef = useRef(null)
  const tickRef = useRef(null)

  const write = useCallback(value => {
    const held = clamp01(value)
    if (fillRef.current) fillRef.current.style.transform = `scale(${Math.max(value, 0)})`
    if (boxRef.current) boxRef.current.style.transform = `scale(${1 + 0.35 * Math.max(0, value - 1)})`
    if (tickRef.current) tickRef.current.style.strokeDashoffset = 1 - held
  }, [])

  useMotionValueEvent(t, 'change', write)
  useLayoutEffect(() => {
    write(t.get())
  }, [checked, t, write])

  useEffect(() => {
    const target = checked ? 1 : 0
    if (reduce || instant.current) {
      instant.current = false
      t.jump(target)
      return undefined
    }
    if (t.get() === target && t.getVelocity() === 0) return undefined
    const controls = animate(t, target, {
      type: 'spring',
      visualDuration: 0.2,
      bounce: 1 - zetaOf(bounce),
    })
    return () => controls.stop()
  }, [bounce, checked, reduce, t])

  const initialVal = checked ? 1 : 0

  return (
    <button
      ref={rowRef}
      type="button"
      role="checkbox"
      aria-checked={checked}
      aria-label={ariaLabel}
      disabled={disabled}
      className={`spring-check${className ? ` ${className}` : ''}`}
      style={{
        '--sc-ink': color,
        '--sc-fill': fillColor,
        '--sc-check': checkColor,
        '--sc-box': `${boxSize}px`,
        '--sc-radius': `${boxRadius}px`,
        '--sc-ring': `${boxSize >= 24 ? 2 : 1.5}px`,
      }}
      onPointerDown={e => {
        if (e.button !== 0 || disabled) return
        viaPointer.current = true
        if (!reduce && rowRef.current) rowRef.current.dataset.pressed = ''
      }}
      onPointerUp={() => { if (rowRef.current) delete rowRef.current.dataset.pressed }}
      onPointerCancel={() => {
        viaPointer.current = false
        if (rowRef.current) delete rowRef.current.dataset.pressed
      }}
      onPointerLeave={() => {
        viaPointer.current = false
        if (rowRef.current) delete rowRef.current.dataset.pressed
      }}
      onClick={() => {
        if (disabled) return
        instant.current = !viaPointer.current
        viaPointer.current = false
        onChange?.(!checked)
      }}
    >
      <span className="spring-check__press">
        <span ref={boxRef} className="spring-check__box">
          <span className="spring-check__ring" aria-hidden="true" />
          <span ref={fillRef} className="spring-check__fill" style={{ transform: `scale(${initialVal})` }} />
          <svg className="spring-check__tick" viewBox="0 0 24 24" aria-hidden="true">
            <path ref={tickRef} d={TICK_PATH} pathLength={1} strokeDasharray={1} style={{ strokeDashoffset: 1 - initialVal }} />
          </svg>
        </span>
      </span>
    </button>
  )
}
