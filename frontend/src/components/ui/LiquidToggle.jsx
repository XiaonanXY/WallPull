import { useEffect, useMemo, useRef, useState } from 'react'
import {
  animate,
  motion,
  useMotionValue,
  useReducedMotion,
  useSpring,
  useTransform,
  useVelocity,
} from 'motion/react'
import './LiquidToggle.css'

const clamp = (v, lo, hi) => Math.min(hi, Math.max(lo, v))

const SIZES = {
  md: { track: 54, height: 30, thumb: 22, velDivisor: 280 },
  sm: { track: 42, height: 22, thumb: 16, velDivisor: 215 },
}

export default function LiquidToggle({
  checked = false,
  onChange,
  disabled = false,
  ariaLabel = '切换开关',
  size = 'md',
  stretch = 46,
  className = '',
}) {
  const reduced = Boolean(useReducedMotion())
  const spec = SIZES[size] || SIZES.md
  const pad = (spec.height - spec.thumb) / 2
  const shutX = pad
  const openX = spec.track - spec.thumb - pad
  const midX = (shutX + openX) / 2

  const [held, setHeld] = useState(false)
  const [hot, setHot] = useState(false)
  const railRef = useRef(null)
  const gripRef = useRef(null)
  const checkedRef = useRef(Boolean(checked))
  checkedRef.current = Boolean(checked)

  const x = useMotionValue(checked ? openX : shutX)
  const vel = useVelocity(x)
  const easedVel = useSpring(vel, { stiffness: 380, damping: 32, mass: 0.55 })

  const lengthen = v => {
    if (reduced) return 1
    return 1 + Math.min(0.42, Math.abs(v) / spec.velDivisor) * (clamp(stretch, 0, 100) / 100)
  }

  const swell = useSpring(hot && !disabled && !reduced ? 1.06 : 1, {
    stiffness: 380,
    damping: 32,
    mass: 0.55,
  })
  const scaleX = useTransform([easedVel, swell], ([v, s]) => lengthen(v) * s)
  const scaleY = useTransform([easedVel, swell], ([v, s]) => s / lengthen(v))

  const settleSpring = useMemo(
    () =>
      reduced
        ? { duration: 0.12 }
        : { type: 'spring', stiffness: 210, damping: 21.5, mass: 0.85 },
    [reduced],
  )

  useEffect(() => {
    if (held) return undefined
    const target = checked ? openX : shutX
    const ctrl = animate(x, target, settleSpring)
    return () => ctrl.stop()
  }, [checked, held, openX, settleSpring, shutX, x])

  const localX = clientX => {
    const el = railRef.current
    if (!el) return 0
    const b = el.getBoundingClientRect()
    const k = b.width / (el.offsetWidth || b.width) || 1
    return (clientX - b.left) / k
  }

  const handlePointerDown = e => {
    if (disabled || e.button !== 0) return
    e.stopPropagation()
    gripRef.current = { id: e.pointerId, grab: null, moved: false }
    setHeld(true)
    try {
      railRef.current?.setPointerCapture(e.pointerId)
    } catch {
      // ignore synthetic pointer capture failures
    }
  }

  const handlePointerMove = e => {
    const g = gripRef.current
    if (!g || g.id !== e.pointerId) return
    const at = localX(e.clientX)
    if (g.grab === null) g.grab = at - x.get()
    const next = clamp(at - g.grab, shutX, openX)
    if (Math.abs(next - x.get()) > 0.4) g.moved = true
    x.set(next)
    const past = next > midX
    if (past !== checkedRef.current) {
      checkedRef.current = past
      onChange?.(past)
    }
  }

  const handlePointerUp = e => {
    const g = gripRef.current
    if (!g) return
    gripRef.current = null
    try {
      railRef.current?.releasePointerCapture?.(e.pointerId)
    } catch {
      // ignore
    }
    if (!g.moved && !disabled) {
      const next = !checkedRef.current
      checkedRef.current = next
      onChange?.(next)
    }
    setHeld(false)
  }

  return (
    <button
      ref={railRef}
      type="button"
      role="switch"
      disabled={disabled}
      aria-checked={Boolean(checked)}
      aria-label={ariaLabel}
      data-on={checked ? 'true' : 'false'}
      className={`liq-sw ${className}`}
      style={{
        '--liq-track': `${spec.track}px`,
        '--liq-height': `${spec.height}px`,
        '--liq-thumb': `${spec.thumb}px`,
      }}
      onPointerDown={handlePointerDown}
      onPointerMove={handlePointerMove}
      onPointerUp={handlePointerUp}
      onPointerCancel={handlePointerUp}
      onPointerEnter={() => setHot(true)}
      onPointerLeave={() => setHot(false)}
      onKeyDown={e => {
        if (disabled || (e.key !== ' ' && e.key !== 'Enter')) return
        e.preventDefault()
        onChange?.(!checked)
      }}
    >
      <span className="liq-sw-blobs" aria-hidden="true">
        <motion.span className="liq-thumb" style={{ x, scaleX, scaleY }} />
      </span>
    </button>
  )
}
