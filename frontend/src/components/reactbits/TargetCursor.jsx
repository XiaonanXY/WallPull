import { useEffect, useRef, useState } from 'react'
import { createPortal } from 'react-dom'
import { clamp, prefersReducedMotion } from '../../appConfig.js'

const CORNER_ANGLES = [0, 90, 180, 270]
const QUARTER = Math.PI / 2

const spring = (s, goal, k, c, dt) => {
  const h = dt * 0.5
  for (let i = 0; i < 2; i++) {
    s.v += (k * (goal - s.x) - c * s.v) * h
    s.x += s.v * h
  }
}

export default function TargetCursor({
  targetSelector = '.cursor-target',
  cursorColor = '#ffffff',
  spinDuration = 2,
  hoverDuration = 0.2,
  parallaxOn = true,
  hideDefaultCursor = true,
  size = 30,
  cornerSize = 10,
  thickness = 2.5,
  padding = 5,
  matchRadius = true,
  dotSize = 4,
  blendMode = 'difference',
  clickEffect = true,
}) {
  const [host, setHost] = useState(null)
  const rootRef = useRef(null)
  const cornerRefs = useRef([])
  const dotRef = useRef(null)
  const wakeRef = useRef(null)
  const settingsRef = useRef(null)
  settingsRef.current = {
    targetSelector,
    spinDuration,
    hoverDuration: Math.max(0.05, hoverDuration),
    parallaxOn,
    hideDefaultCursor,
    size: Math.max(4, size),
    cornerSize: Math.max(2, cornerSize),
    padding,
    matchRadius,
    clickEffect,
  }

  useEffect(() => {
    const mq = window.matchMedia('(hover: hover) and (pointer: fine)')
    const sync = () => setHost(mq.matches ? document.body : null)
    sync()
    mq.addEventListener('change', sync)
    return () => mq.removeEventListener('change', sync)
  }, [])

  useEffect(() => {
    const root = rootRef.current
    if (!host || !root) return undefined

    const style = document.createElement('style')
    document.head.appendChild(style)

    const pointer = { x: 0, y: 0, inside: false, seen: false, pressed: false }
    const cx = { x: 0, v: 0 }, cy = { x: 0, v: 0 }, hw = { x: 0, v: 0 }, hh = { x: 0, v: 0 }
    const rad = { x: 0, v: 0 }, turn = { x: 0, v: 0 }, press = { x: 0, v: 0 }, pres = { x: 0, v: 0 }
    let target = null, targetRadius = 0, cachedRect = null, targetDynamic = false
    let quarter = 0, spinSpeed = 0, raf = 0, last = 0, alive = true, clickRaf = 0
    let lastRadiusKey = '', lastOpacity = ''

    const hideCursor = () => {
      const rule = settingsRef.current.hideDefaultCursor && pointer.inside ? 'html, html * { cursor: none !important; }' : ''
      if (style.textContent !== rule) style.textContent = rule
    }
    const isDynamic = el =>
      Boolean(el && (el.classList.contains('holo-card__rotor') || el.classList.contains('fusion-magnet-inner') || el.classList.contains('wp-sek-skin') || el.classList.contains('wp-compare-knob') || el.closest?.('.wp-sek-skin, .is-spring-active')))

    const ro = typeof ResizeObserver !== 'undefined' ? new ResizeObserver(() => { if (alive && target) { cachedRect = null; wake() } }) : null

    const findTarget = (x, y, el) => {
      const ds = document.documentElement.dataset
      if (ds.wpLensActive === '1' || ds.wpSpringDragging === '1' || ds.wpSpringActive === '1') return null
      const heldCompare = (el || document.elementFromPoint(x, y))?.closest?.('.wp-compare-frame[data-held="true"]')
      if (heldCompare) {
        const knob = heldCompare.querySelector('.wp-compare-knob')
        if (knob) return knob
      }
      const found = (el || document.elementFromPoint(x, y))?.closest?.(settingsRef.current.targetSelector) || null
      return found && !found.closest('.is-spring-active') ? found : null
    }

    let calmFrames = 0
    const lockOn = next => {
      if (next === target) return
      if (target && ro) try { ro.unobserve(target) } catch { /* ignore */ }
      target = next
      cachedRect = null
      calmFrames = 0
      targetDynamic = isDynamic(target)
      if (target) {
        if (ro) try { ro.observe(target) } catch { /* ignore */ }
        quarter = Math.round(turn.x / QUARTER)
        targetRadius = parseFloat(getComputedStyle(target).borderTopLeftRadius) || 0
        cachedRect = target.getBoundingClientRect()
        spinSpeed = 0
      }
    }

    const frame = now => {
      raf = 0
      const s = settingsRef.current
      const dt = last ? Math.min(0.05, (now - last) / 1000) : 1 / 60
      last = now
      if (target && !target.isConnected) lockOn(null)
      let rect = null
      if (target) {
        if (targetDynamic || !cachedRect) {
          const prevRect = cachedRect
          const nextRect = target.getBoundingClientRect()
          if (
            prevRect &&
            Math.abs(nextRect.left - prevRect.left) + Math.abs(nextRect.top - prevRect.top) +
            Math.abs(nextRect.width - prevRect.width) + Math.abs(nextRect.height - prevRect.height) < 0.25
          ) {
            calmFrames += 1
          } else {
            calmFrames = 0
          }
          cachedRect = nextRect
        }
        rect = cachedRect
      }
      if (
        target && rect && pointer.inside && !pointer.pressed &&
        (rect.width <= 0 || rect.height <= 0 ||
          pointer.x < rect.left - 8 || pointer.x > rect.right + 8 ||
          pointer.y < rect.top - 8 || pointer.y > rect.bottom + 8)
      ) {
        lockOn(findTarget(pointer.x, pointer.y, null))
        rect = target ? cachedRect || target.getBoundingClientRect() : null
      }

      const ds = document.documentElement.dataset
      const lensActive = ds.wpLensActive === '1'
      const springActive = ds.wpSpringDragging === '1' || ds.wpSpringActive === '1'
      if (springActive && target) { lockOn(null); rect = null }

      const locked = Boolean(rect && pointer.inside && !lensActive && !springActive)
      const snapW = 4.6 / s.hoverDuration
      const snapK = snapW * snapW
      const snapC = 2 * 0.62 * snapW
      spring(pres, pointer.inside && !lensActive ? 1 : 0, 260, 32, dt)
      spring(press, pointer.pressed && s.clickEffect ? 1 : 0, 900, 40, dt)

      let gx = pointer.x, gy = pointer.y, gw = s.size / 2, gh = s.size / 2, gr = Math.min(2, s.cornerSize / 4)
      const isCompareKnob = Boolean(target?.classList?.contains('wp-compare-knob'))
      if (locked) {
        const rx = rect.left + rect.width / 2, ry = rect.top + rect.height / 2
        const lean = s.parallaxOn && !isCompareKnob && target.tagName !== 'INPUT' && target.tagName !== 'TEXTAREA' && rect.width <= 220 ? 0.06 : 0
        gx = rx + clamp((pointer.x - rx) * lean, -3.5, 3.5)
        gy = ry + clamp((pointer.y - ry) * lean, -3.5, 3.5)
        const odd = Math.abs(quarter) % 2 === 1
        const rw = rect.width / 2 + s.padding, rh = rect.height / 2 + s.padding
        gw = odd ? rh : rw
        gh = odd ? rw : rh
        gr = s.matchRadius ? Math.min(targetRadius + Math.max(0, s.padding), s.cornerSize) : 0
      }

      if (!pointer.inside && pres.x < 0.01) pointer.seen = false
      if (!pointer.seen) { cx.x = gx; cy.x = gy; hw.x = gw; hh.x = gh; pointer.seen = pointer.inside }

      const tightFollow = locked && isCompareKnob && pointer.pressed
      const fk = tightFollow ? 2600 : locked ? snapK : 2200
      const fc = tightFollow ? 2 * Math.sqrt(2600) : locked ? snapC : 2 * Math.sqrt(2200)
      spring(cx, gx, fk, fc, dt)
      spring(cy, gy, fk, fc, dt)
      spring(hw, gw, snapK, snapC, dt)
      spring(hh, gh, snapK, snapC, dt)
      spring(rad, gr, snapK, 2 * snapW, dt)

      const reduced = prefersReducedMotion()
      const idleSpinning = pointer.inside && !locked && !lensActive && !document.hidden && s.spinDuration > 0 && !reduced
      if (locked) {
        spring(turn, quarter * QUARTER, snapK, snapC, dt)
      } else {
        const speed = s.spinDuration > 0 && !reduced ? (Math.PI * 2) / s.spinDuration : 0
        spinSpeed += (speed - spinSpeed) * (1 - Math.exp(-dt * 3))
        turn.v = spinSpeed
        turn.x += spinSpeed * dt
      }

      const sq = 1 - press.x * 0.14
      const cos = Math.cos(turn.x), sin = Math.sin(turn.x)
      const w = Math.max(0, hw.x) * sq, h = Math.max(0, hh.x) * sq
      const offsets = [[-w, -h], [w, -h], [w, h], [-w, h]]
      const degrees = (turn.x * 180) / Math.PI
      const rKey = clamp(rad.x, 0, s.cornerSize).toFixed(2)
      for (let i = 0; i < 4; i++) {
        const corner = cornerRefs.current[i]
        if (!corner) continue
        const [lx, ly] = offsets[i]
        const x = cx.x + lx * cos - ly * sin
        const y = cy.x + lx * sin + ly * cos
        corner.style.transform = `translate3d(${x.toFixed(2)}px, ${y.toFixed(2)}px, 0) rotate(${(CORNER_ANGLES[i] + degrees).toFixed(2)}deg)`
        if (rKey !== lastRadiusKey) corner.style.borderTopLeftRadius = `${rKey}px`
      }
      lastRadiusKey = rKey

      if (dotRef.current) {
        dotRef.current.style.transform = `translate3d(${pointer.x}px, ${pointer.y}px, 0) translate(-50%, -50%) scale(${(1 - press.x * 0.35).toFixed(3)})`
      }
      const op = clamp(pres.x, 0, 1).toFixed(3)
      if (op !== lastOpacity) { root.style.opacity = op; lastOpacity = op }

      const turnGoal = quarter * QUARTER
      const moving =
        idleSpinning ||
        (locked && targetDynamic && (pointer.pressed || calmFrames < 18)) ||
        Math.abs(cx.v) + Math.abs(cy.v) + Math.abs(hw.v) + Math.abs(hh.v) > 0.08 ||
        Math.abs(gx - cx.x) + Math.abs(gy - cy.x) > 0.12 ||
        Math.abs(gw - hw.x) + Math.abs(gh - hh.x) > 0.12 ||
        (locked && (Math.abs(turn.v) > 0.01 || Math.abs(turnGoal - turn.x) > 0.004)) ||
        Math.abs(press.v) + Math.abs(pres.v) > 0.004 ||
        Math.abs((pointer.inside && !lensActive ? 1 : 0) - pres.x) > 0.005
      if (moving) raf = requestAnimationFrame(frame)
      else last = 0
    }

    const wake = () => { calmFrames = 0; if (!raf && alive) raf = requestAnimationFrame(frame) }
    wakeRef.current = () => { hideCursor(); wake() }

    const syncAfterClick = () => {
      cachedRect = null
      if (clickRaf) cancelAnimationFrame(clickRaf)
      clickRaf = requestAnimationFrame(() => {
        clickRaf = 0
        if (!alive || !pointer.inside) return
        cachedRect = null
        lockOn(findTarget(pointer.x, pointer.y))
        wake()
      })
    }
    const onMove = e => {
      if (e.pointerType && e.pointerType !== 'mouse') return
      pointer.x = e.clientX; pointer.y = e.clientY
      if (!pointer.inside) { pointer.inside = true; hideCursor() }
      lockOn(findTarget(pointer.x, pointer.y, e.target))
      wake()
    }
    const onDown = e => { if (!e.pointerType || e.pointerType === 'mouse') { pointer.pressed = true; syncAfterClick(); wake() } }
    const onUp = () => { pointer.pressed = false; syncAfterClick(); wake() }
    const onLeave = () => { pointer.inside = pointer.pressed = false; lockOn(null); hideCursor(); wake() }
    const onScrollResize = () => { cachedRect = null; if (pointer.inside) { lockOn(findTarget(pointer.x, pointer.y)); wake() } }

    const onVisibility = () => { if (document.hidden) onLeave() }

    const wListeners = [
      ['pointermove', onMove, { passive: true, capture: true }], ['pointerdown', onDown, { passive: true, capture: true }],
      ['pointerup', onUp, { passive: true, capture: true }], ['pointercancel', onUp, { passive: true, capture: true }],
      ['scroll', onScrollResize, { passive: true, capture: true }], ['resize', onScrollResize, { passive: true }],
      ['wp-lens-active-change', wake, false], ['blur', onLeave, false],
    ]
    wListeners.forEach(([ev, fn, opts]) => window.addEventListener(ev, fn, opts))
    document.documentElement.addEventListener('pointerleave', onLeave)
    document.addEventListener('visibilitychange', onVisibility)

    return () => {
      alive = false
      cancelAnimationFrame(raf)
      if (clickRaf) cancelAnimationFrame(clickRaf)
      ro?.disconnect()
      wakeRef.current = null
      wListeners.forEach(([ev, fn, opts]) => window.removeEventListener(ev, fn, opts?.capture ? { capture: true } : false))
      document.documentElement.removeEventListener('pointerleave', onLeave)
      document.removeEventListener('visibilitychange', onVisibility)
      style.remove()
    }
  }, [host])

  useEffect(() => {
    wakeRef.current?.()
  }, [targetSelector, spinDuration, hoverDuration, parallaxOn, hideDefaultCursor, size, cornerSize, padding, matchRadius, clickEffect])

  if (!host) return null

  return createPortal(
    <div
      ref={rootRef}
      className="target-cursor"
      style={{ mixBlendMode: blendMode, opacity: 0, '--target-cursor-color': cursorColor }}
      aria-hidden="true"
    >
      {CORNER_ANGLES.map((angle, i) => (
        <span
          key={angle}
          ref={el => { cornerRefs.current[i] = el }}
          className="target-cursor__corner"
          style={{ width: `${cornerSize}px`, height: `${cornerSize}px`, borderWidth: `${thickness}px 0 0 ${thickness}px` }}
        />
      ))}
      <span ref={dotRef} className="target-cursor__dot" style={{ width: `${dotSize}px`, height: `${dotSize}px` }} />
    </div>,
    host,
  )
}
