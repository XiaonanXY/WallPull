import { useEffect, useRef } from 'react'
import { clamp, prefersReducedMotion } from '../../appConfig.js'
import { useLatest } from '../../utils/canvasKit.js'

const PERSPECTIVE = 1100
const DEG2RAD = Math.PI / 180

const spring = (val, vel, target, k, c, dt) => {
  const nextVel = vel + ((target - val) * k - vel * c) * dt
  return [val + nextVel * dt, nextVel]
}

function projectTiltedRect(base, lift, tiltXDeg, tiltYDeg) {
  const hw = base.width * 0.5, hh = base.height * 0.5, cx = base.left + hw, cy = base.top + hh
  const ax = tiltXDeg * DEG2RAD, ay = tiltYDeg * DEG2RAD
  const sinX = Math.sin(ax), cosX = Math.cos(ax), sinY = Math.sin(ay), cosY = Math.cos(ay)
  let minX = Infinity, maxX = -Infinity, minY = Infinity, maxY = -Infinity
  for (let i = 0; i < 4; i++) {
    const x = i & 1 ? hw : -hw, y = i & 2 ? hh : -hh
    const x2 = x * cosY * lift, y2 = (y * cosX + x * sinY * sinX) * lift, z2 = y * sinX - x * sinY * cosX
    const invW = 1 / Math.max(0.1, 1 - z2 / PERSPECTIVE), px = cx + x2 * invW, py = cy + y2 * invW
    if (px < minX) minX = px; if (px > maxX) maxX = px; if (py < minY) minY = py; if (py > maxY) maxY = py
  }
  return { left: minX, top: minY, right: maxX, bottom: maxY, width: maxX - minX, height: maxY - minY }
}

export default function HoloCard({
  width = 230, aspectRatio = 1, radius = 16, tiltMax = 15, hoverScale = 1.03, children = null, className = '', style,
}) {
  const rootRef = useRef(null), rotorRef = useRef(null), glareRef = useRef(null), baseRectRef = useRef(null)
  const pointerRef = useRef({ x: 0.5, y: 0.5, inside: false }), wakeRef = useRef(null)
  const configRef = useLatest({ tiltMax, hoverScale })

  useEffect(() => {
    baseRectRef.current = null
    if (rotorRef.current) rotorRef.current.__wpProjectedRect = null
  }, [aspectRatio, width])

  useEffect(() => {
    const rotor = rotorRef.current, glare = glareRef.current
    if (!rotor) return undefined
    const s = { tiltX: 0, tiltVX: 0, tiltY: 0, tiltVY: 0, lift: 1, liftV: 0, lx: 0.5, lxV: 0, ly: 0.5, lyV: 0 }
    let raf = 0, last = 0, calm = 0, alive = true

    const clearStyles = () => {
      rotor.__wpProjectedRect = null
      rotor.style.transform = ''
      rotor.style.willChange = 'auto'
      if (glare) { glare.style.transform = ''; glare.style.willChange = 'auto' }
    }

    const tick = now => {
      raf = 0
      if (!alive) return
      const dt = Math.min(0.05, Math.max(0.001, (now - last) / 1000))
      last = now
      const { tiltMax: maxTilt, hoverScale: scaleTarget } = configRef.current
      const p = pointerRef.current
      const targetX = p.inside ? (0.5 - p.y) * maxTilt * 2 : 0
      const targetY = p.inside ? (p.x - 0.5) * maxTilt * 2 : 0
      const liftTarget = p.inside ? scaleTarget : 1, lxTarget = p.inside ? p.x : 0.5, lyTarget = p.inside ? p.y : 0.5
      const steps = Math.min(4, Math.ceil(dt / (1 / 180))), h = dt / steps
      for (let i = 0; i < steps; i++) {
        ;[s.tiltX, s.tiltVX] = spring(s.tiltX, s.tiltVX, targetX, 160, 18, h)
        ;[s.tiltY, s.tiltVY] = spring(s.tiltY, s.tiltVY, targetY, 160, 18, h)
        ;[s.lift, s.liftV] = spring(s.lift, s.liftV, liftTarget, 320, 30, h)
        ;[s.lx, s.lxV] = spring(s.lx, s.lxV, lxTarget, 220, 30, h)
        ;[s.ly, s.lyV] = spring(s.ly, s.lyV, lyTarget, 220, 30, h)
      }
      rotor.style.transform = `perspective(${PERSPECTIVE}px) scale(${s.lift}) rotateX(${s.tiltX}deg) rotateY(${s.tiltY}deg)`
      const r = baseRectRef.current
      if (r && r.width > 0 && r.height > 0) rotor.__wpProjectedRect = projectTiltedRect(r, s.lift, s.tiltX, s.tiltY)
      if (glare) glare.style.transform = `translate3d(${((s.lx - 0.5) * 50).toFixed(2)}%, ${((s.ly - 0.5) * 50).toFixed(2)}%, 0)`

      const motion = Math.abs(s.tiltVX) + Math.abs(s.tiltVY) + Math.abs(s.liftV) * 40 + Math.abs(s.tiltX - targetX) + Math.abs(s.tiltY - targetY)
      calm = motion > 0.02 ? 0 : calm + dt
      if (calm > 0.25) {
        if (!p.inside) clearStyles()
        return
      }
      raf = requestAnimationFrame(tick)
    }

    const flattenImmediately = () => {
      pointerRef.current = { x: 0.5, y: 0.5, inside: false }
      cancelAnimationFrame(raf); raf = 0
      s.tiltX = s.tiltVX = s.tiltY = s.tiltVY = s.liftV = s.lxV = s.lyV = 0; s.lift = 1; s.lx = s.ly = 0.5
      rotor.style.transition = 'transform 110ms cubic-bezier(0.22, 1, 0.36, 1)'
      clearStyles()
    }

    wakeRef.current = () => {
      if (raf || !alive) return
      calm = 0; rotor.style.transition = ''
      rotor.style.willChange = 'transform'
      if (glare) glare.style.willChange = 'transform'
      last = performance.now(); raf = requestAnimationFrame(tick)
    }

    const onLens = e => { if (e.detail?.active && (raf || pointerRef.current.inside)) flattenImmediately() }
    const invalidateRect = () => { baseRectRef.current = null }
    globalThis.addEventListener('wp-lens-active-change', onLens)
    window.addEventListener('scroll', invalidateRect, { passive: true, capture: true })
    window.addEventListener('resize', invalidateRect, { passive: true })
    return () => {
      alive = false; cancelAnimationFrame(raf); rotor.__wpProjectedRect = null; baseRectRef.current = null; wakeRef.current = null
      globalThis.removeEventListener('wp-lens-active-change', onLens)
      window.removeEventListener('scroll', invalidateRect, { capture: true })
      window.removeEventListener('resize', invalidateRect)
    }
  }, [configRef])

  const track = e => {
    if (document.documentElement.dataset.wpLensActive === '1' || rootRef.current?.closest('.is-spring-active')) {
      if (pointerRef.current.inside) { pointerRef.current = { ...pointerRef.current, inside: false }; wakeRef.current?.() }
      return
    }
    if (prefersReducedMotion()) return
    const r = baseRectRef.current || e.currentTarget.getBoundingClientRect()
    if (!r || r.width <= 0 || r.height <= 0) return
    baseRectRef.current = r
    pointerRef.current = { x: clamp((e.clientX - r.left) / r.width, 0, 1), y: clamp((e.clientY - r.top) / r.height, 0, 1), inside: true }
    wakeRef.current?.()
  }

  const leave = () => { baseRectRef.current = null; pointerRef.current = { ...pointerRef.current, inside: false }; wakeRef.current?.() }

  return (
    <div
      ref={rootRef}
      className={`holo-card${className ? ` ${className}` : ''}`}
      onPointerEnter={track}
      onPointerMove={track}
      onPointerLeave={leave}
      onPointerCancel={leave}
      style={{ '--hc-w': `${width}px`, '--hc-ratio': aspectRatio, '--hc-radius': `${radius}px`, ...style }}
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
