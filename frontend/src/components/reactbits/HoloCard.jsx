import { useEffect, useRef } from 'react'
import { clamp, prefersReducedMotion } from '../../appConfig.js'
const PERSPECTIVE = 1100

const spring = (val, vel, target, k, c, dt) => {
  const nextVel = vel + ((target - val) * k - vel * c) * dt
  return [val + nextVel * dt, nextVel]
}

export default function HoloCard({
  width = 230,
  aspectRatio = 1,
  radius = 16,
  tiltMax = 15,
  hoverScale = 1.03,
  children = null,
  className = '',
  style,
}) {
  const rootRef = useRef(null)
  const rotorRef = useRef(null)
  const glareRef = useRef(null)
  const rectRef = useRef(null)
  const pointerRef = useRef({ x: 0.5, y: 0.5, inside: false })
  const wakeRef = useRef(null)
  const configRef = useRef({ tiltMax, hoverScale })
  configRef.current = { tiltMax, hoverScale }

  useEffect(() => {
    const rotor = rotorRef.current
    const glare = glareRef.current
    if (!rotor) return undefined

    const s = { tiltX: 0, tiltVX: 0, tiltY: 0, tiltVY: 0, lift: 1, liftV: 0, lx: 0.5, lxV: 0, ly: 0.5, lyV: 0 }
    let raf = 0
    let last = 0
    let calm = 0
    let alive = true

    const tick = now => {
      raf = 0
      if (!alive) return
      const dt = Math.min(0.05, Math.max(0.001, (now - last) / 1000))
      last = now

      const { tiltMax: maxTilt, hoverScale: scaleTarget } = configRef.current
      const p = pointerRef.current
      const targetX = p.inside ? (0.5 - p.y) * maxTilt * 2 : 0
      const targetY = p.inside ? (p.x - 0.5) * maxTilt * 2 : 0
      const liftTarget = p.inside ? scaleTarget : 1
      const lxTarget = p.inside ? p.x : 0.5
      const lyTarget = p.inside ? p.y : 0.5

      const steps = Math.min(4, Math.ceil(dt / (1 / 180)))
      const h = dt / steps
      for (let i = 0; i < steps; i++) {
        [s.tiltX, s.tiltVX] = spring(s.tiltX, s.tiltVX, targetX, 160, 18, h)
        ;[s.tiltY, s.tiltVY] = spring(s.tiltY, s.tiltVY, targetY, 160, 18, h)
        ;[s.lift, s.liftV] = spring(s.lift, s.liftV, liftTarget, 320, 30, h)
        ;[s.lx, s.lxV] = spring(s.lx, s.lxV, lxTarget, 220, 30, h)
        ;[s.ly, s.lyV] = spring(s.ly, s.lyV, lyTarget, 220, 30, h)
      }

      rotor.style.transform = `perspective(${PERSPECTIVE}px) scale(${s.lift}) rotateX(${s.tiltX}deg) rotateY(${s.tiltY}deg)`
      if (glare) {
        glare.style.transform = `translate3d(${((s.lx - 0.5) * 50).toFixed(2)}%, ${((s.ly - 0.5) * 50).toFixed(2)}%, 0)`
      }

      const motion =
        Math.abs(s.tiltVX) +
        Math.abs(s.tiltVY) +
        Math.abs(s.liftV) * 40 +
        Math.abs(s.tiltX - targetX) +
        Math.abs(s.tiltY - targetY)
      calm = motion > 0.02 ? 0 : calm + dt
      // Stop rAF whenever settled — EVEN while pointer rests stationary inside the card!
      if (calm > 0.25) {
        if (!p.inside) {
          rotor.style.transform = ''
          rotor.style.willChange = 'auto'
          if (glare) {
            glare.style.transform = ''
            glare.style.willChange = 'auto'
          }
        }
        return
      }
      raf = requestAnimationFrame(tick)
    }

    const flattenImmediately = () => {
      pointerRef.current = { x: 0.5, y: 0.5, inside: false }
      rectRef.current = null
      cancelAnimationFrame(raf)
      raf = 0
      s.tiltX = s.tiltVX = s.tiltY = s.tiltVY = s.liftV = s.lxV = s.lyV = 0
      s.lift = 1
      s.lx = s.ly = 0.5
      rotor.style.transition = 'transform 110ms cubic-bezier(0.22, 1, 0.36, 1)'
      rotor.style.transform = ''
      rotor.style.willChange = 'auto'
      if (glare) {
        glare.style.transform = ''
        glare.style.willChange = 'auto'
      }
    }

    const wake = () => {
      if (raf || !alive) return
      calm = 0
      rotor.style.transition = ''
      rotor.style.willChange = 'transform'
      if (glare) glare.style.willChange = 'transform'
      last = performance.now()
      raf = requestAnimationFrame(tick)
    }
    wakeRef.current = wake

    const onLens = e => { if (e.detail?.active) flattenImmediately() }
    globalThis.addEventListener('wp-lens-active-change', onLens)
    return () => {
      alive = false
      cancelAnimationFrame(raf)
      wakeRef.current = null
      globalThis.removeEventListener('wp-lens-active-change', onLens)
    }
  }, [])

  const track = (e, refreshRect = false) => {
    if (document.documentElement.dataset.wpLensActive === '1' || rootRef.current?.closest('.is-spring-active')) {
      if (pointerRef.current.inside) {
        pointerRef.current = { ...pointerRef.current, inside: false }
        wakeRef.current?.()
      }
      return
    }
    if (prefersReducedMotion()) return
    if (refreshRect || !rectRef.current) {
      rectRef.current = e.currentTarget.getBoundingClientRect()
    }
    const r = rectRef.current
    if (!r || r.width <= 0 || r.height <= 0) return
    pointerRef.current = {
      x: clamp((e.clientX - r.left) / r.width, 0, 1),
      y: clamp((e.clientY - r.top) / r.height, 0, 1),
      inside: true,
    }
    wakeRef.current?.()
  }

  const leave = () => {
    rectRef.current = null
    pointerRef.current = { ...pointerRef.current, inside: false }
    wakeRef.current?.()
  }

  return (
    <div
      ref={rootRef}
      className={`holo-card${className ? ` ${className}` : ''}`}
      onPointerEnter={e => track(e, true)}
      onPointerMove={e => track(e, false)}
      onPointerLeave={leave}
      onPointerCancel={leave}
      style={{
        '--hc-w': `${width}px`,
        '--hc-ratio': aspectRatio,
        '--hc-radius': `${radius}px`,
        ...style,
      }}
    >
      <div ref={rotorRef} className="holo-card__rotor">
        <div className="holo-card__face">
          {children}
          <div className="holo-card__glare-clip" aria-hidden="true">
            <div ref={glareRef} className="holo-card__glare" />
          </div>
        </div>
      </div>
    </div>
  )
}
