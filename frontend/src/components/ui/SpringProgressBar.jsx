import { useEffect, useState } from 'react'
import { motion, useMotionValue, useReducedMotion, useSpring, useTransform } from 'motion/react'

const PROGRESS_SPRING = { stiffness: 300, damping: 35, restDelta: 0.01, restSpeed: 0.1 }

/**
 * Spring progress bar (zero overshoot) with synchronized smooth-counting readout.
 */
export function SpringPercentText({ value, fallback = '处理中…', className = '' }) {
  const reduced = Boolean(useReducedMotion())
  const valid = Number.isFinite(value)
  const clamped = valid ? Math.max(0, Math.min(100, value)) : 0
  const mv = useMotionValue(clamped)
  const spring = useSpring(mv, PROGRESS_SPRING)
  const [display, setDisplay] = useState(() => Math.round(clamped))

  useEffect(() => {
    if (!valid) {
      mv.jump(0)
      spring.jump(0)
      setDisplay(0)
    } else if (reduced) {
      mv.jump(clamped)
      spring.jump(clamped)
      setDisplay(Math.round(clamped))
    } else {
      mv.set(clamped)
    }
  }, [clamped, mv, reduced, spring, valid])

  useEffect(() => spring.on('change', latest => {
    const next = Math.round(latest)
    setDisplay(prev => (prev === next ? prev : next))
  }), [spring])

  if (!valid) return <span className={className}>{fallback}</span>
  return <span className={`tabular-nums ${className}`}>{display}%</span>
}

export default function SpringProgressBar({ value = null, height = 6, className = '' }) {
  const reduced = Boolean(useReducedMotion())
  const valid = Number.isFinite(value)
  const clamped = valid ? Math.max(0, Math.min(100, value)) : 0
  const mv = useMotionValue(clamped)
  const smooth = useSpring(mv, PROGRESS_SPRING)
  const widthPct = useTransform(smooth, v => `${Math.max(0, Math.min(100, v)).toFixed(2)}%`)

  useEffect(() => {
    if (!valid) {
      mv.jump(0)
      smooth.jump(0)
    } else if (reduced) {
      mv.jump(clamped)
      smooth.jump(clamped)
    } else {
      mv.set(clamped)
    }
  }, [clamped, mv, reduced, smooth, valid])

  return (
    <div
      className={`flux-bar-track ${className}`}
      style={{ height }}
      role="progressbar"
      aria-valuemin={0}
      aria-valuemax={100}
      aria-valuenow={valid ? Math.round(clamped) : undefined}
    >
      {valid ? (
        <motion.div
          className="h-full rounded-full bg-primary"
          style={{ width: reduced ? `${clamped}%` : widthPct }}
        />
      ) : (
        <div className="flux-bar-fill is-indeterminate" />
      )}
    </div>
  )
}
