import { useEffect, useRef, useState } from 'react'
import { createPortal } from 'react-dom'
import { clamp, prefersReducedMotion } from '../../appConfig.js'

const CORNER_ANGLES = [0, 90, 180, 270]
const QUARTER = Math.PI / 2

const spring = (s, goal, k, c, dt) => {
  const h = dt / 2
  for (let i = 0; i < 2; i += 1) {
    s.v += (k * (goal - s.x) - c * s.v) * h
    s.x += s.v * h
  }
}

function readTargetRect(el) {
  if (!el || !el.isConnected) return null
  return el.__wpProjectedRect || el.getBoundingClientRect()
}

export default function TargetCursor({
  targetSelector = '.cursor-target',
  cursorColor = '#18181b',
  haloColor = 'rgba(255, 255, 255, 0.85)',
  spinDuration = 2,
  hoverDuration = 0.14,
  parallaxOn = true,
  hideDefaultCursor = true,
  size = 30,
  cornerSize = 10,
  thickness = 2.5,
  padding = 5,
  matchRadius = true,
  dotSize = 4,
  clickEffect = true,
}) {
  const [host, setHost] = useState(null)
  const rootRef = useRef(null)
  const reticleRef = useRef(null)
  const rotorRef = useRef(null)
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
    thickness: Math.max(0.5, thickness),
    padding,
    matchRadius,
    dotSize: Math.max(0, dotSize),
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
    const reticle = reticleRef.current
    const rotor = rotorRef.current
    if (!host || !root || !reticle || !rotor) return undefined

    const style = document.createElement('style')
    document.head.appendChild(style)

    const pointer = { x: 0, y: 0, inside: false, seen: false, pressed: false, evTarget: null, dirtyHit: false }
    const cx = { x: 0, v: 0 }
    const cy = { x: 0, v: 0 }
    const hw = { x: 0, v: 0 }
    const hh = { x: 0, v: 0 }
    const turn = { x: 0, v: 0 }
    const press = { x: 0, v: 0 }
    const pres = { x: 0, v: 0 }

    let target = null
    let cachedRect = null
    let targetDynamic = false
    let calmFrames = 0
    let quarter = 0
    let spinSpeed = 0
    let raf = 0
    let last = 0
    let alive = true
    let clickRaf = 0

    let isCssSpinning = false
    let cssSpinStart = 0
    let cssSpinFromRad = 0
    let cssSpinSpeed = 0

    let lastRadiusKey = ''
    let lastOpacity = ''
    let dotScaleStr = '1.000'
    let lastDotTf = ''
    let lastReticleTf = ''
    let lastCornerWH = ''

    root.style.visibility = 'hidden'
    reticle.style.opacity = '0'
    if (dotRef.current) dotRef.current.style.opacity = '0'

    const applyCornerRadius = rVal => {
      const rKey = clamp(rVal, 0, settingsRef.current.cornerSize).toFixed(1)
      if (rKey === lastRadiusKey) return
      lastRadiusKey = rKey
      for (let i = 0; i < 4; i += 1) {
        if (cornerRefs.current[i]) cornerRefs.current[i].style.borderTopLeftRadius = `${rKey}px`
      }
    }

    const paintCorners = (w, h) => {
      const whKey = `${w.toFixed(1)},${h.toFixed(1)}`
      if (whKey === lastCornerWH) return
      lastCornerWH = whKey
      const offsets = [[-w, -h], [w, -h], [w, h], [-w, h]]
      for (let i = 0; i < 4; i += 1) {
        const corner = cornerRefs.current[i]
        if (!corner) continue
        const [lx, ly] = offsets[i]
        corner.style.transform = `translate3d(${lx.toFixed(2)}px, ${ly.toFixed(2)}px, 0) rotate(${CORNER_ANGLES[i]}deg)`
      }
    }

    const paintReticle = (x, y) => {
      const tf = `translate3d(${x.toFixed(2)}px, ${y.toFixed(2)}px, 0)`
      if (tf !== lastReticleTf) {
        lastReticleTf = tf
        reticle.style.transform = tf
      }
    }

    const paintDot = () => {
      if (!dotRef.current) return
      const tf = `translate3d(${pointer.x}px, ${pointer.y}px, 0) translate(-50%, -50%) scale(${dotScaleStr})`
      if (tf !== lastDotTf) {
        lastDotTf = tf
        dotRef.current.style.transform = tf
      }
    }

    const stopCssSpin = () => {
      if (!isCssSpinning) return
      const elapsedSec = Math.max(0, (performance.now() - cssSpinStart) / 1000)
      turn.x = cssSpinFromRad + elapsedSec * cssSpinSpeed
      turn.v = cssSpinSpeed
      spinSpeed = cssSpinSpeed
      isCssSpinning = false
      rotor.classList.remove('is-css-spinning')
      rotor.style.transform = `rotate(${((turn.x * 180) / Math.PI).toFixed(2)}deg)`
    }

    const startCssSpin = (now, durationSec) => {
      if (isCssSpinning || durationSec <= 0) return
      const normRad = ((turn.x % (Math.PI * 2)) + Math.PI * 2) % (Math.PI * 2)
      turn.x = normRad
      cssSpinFromRad = normRad
      cssSpinStart = now
      cssSpinSpeed = (Math.PI * 2) / durationSec
      rotor.style.transform = ''
      rotor.style.setProperty('--tc-spin-from', `${((normRad * 180) / Math.PI).toFixed(2)}deg`)
      rotor.style.setProperty('--tc-spin-dur', `${durationSec}s`)
      rotor.classList.add('is-css-spinning')
      isCssSpinning = true
    }

    const ro = typeof ResizeObserver !== 'undefined'
      ? new ResizeObserver(() => {
          if (target) {
            cachedRect = readTargetRect(target)
            wake()
          }
        })
      : null

    const hideCursor = () => {
      const rule = settingsRef.current.hideDefaultCursor && pointer.inside
        ? 'html, html * { cursor: none !important; }'
        : ''
      if (style.textContent !== rule) style.textContent = rule
    }

    const isLensActive = () =>
      document.documentElement.dataset.wpLensActive === '1' || Boolean(document.querySelector('[data-lens-active="true"]'))

    const findTarget = (x, y, element) => {
      if (isLensActive()) return null
      const s = settingsRef.current
      const node = element && element.nodeType === 1 ? element : document.elementFromPoint(x, y)
      return node?.closest?.(s.targetSelector) || null
    }

    const lockOn = next => {
      if (next === target) return
      if (target && ro) try { ro.unobserve(target) } catch { /* ignore */ }
      if (next) stopCssSpin()
      target = next
      cachedRect = null
      targetDynamic = Boolean(target?.matches?.('.holo-card__rotor, .fusion-magnet-inner, .wp-compare-knob'))
      calmFrames = 0
      if (target) {
        if (ro) try { ro.observe(target) } catch { /* ignore */ }
        quarter = Math.round(turn.x / QUARTER)
        const s = settingsRef.current
        const tr = parseFloat(getComputedStyle(target).borderTopLeftRadius) || 0
        applyCornerRadius(s.matchRadius ? Math.min(tr + Math.max(0, s.padding), s.cornerSize) : 0)
        cachedRect = readTargetRect(target)
        spinSpeed = 0
      } else {
        applyCornerRadius(Math.min(2, settingsRef.current.cornerSize / 4))
      }
    }

    const frame = now => {
      raf = 0
      const s = settingsRef.current
      const dt = last ? Math.min(0.05, (now - last) / 1000) : 1 / 60
      last = now

      if (pointer.dirtyHit) {
        pointer.dirtyHit = false
        lockOn(pointer.inside ? findTarget(pointer.x, pointer.y, pointer.evTarget) : null)
      }
      if (target && !target.isConnected) lockOn(null)

      let rect = null
      if (target) {
        if (!cachedRect || targetDynamic) {
          const nextRect = readTargetRect(target)
          if (
            nextRect && cachedRect &&
            Math.abs(nextRect.left - cachedRect.left) < 0.08 &&
            Math.abs(nextRect.top - cachedRect.top) < 0.08 &&
            Math.abs(nextRect.width - cachedRect.width) < 0.08 &&
            Math.abs(nextRect.height - cachedRect.height) < 0.08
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
        rect = target ? cachedRect || readTargetRect(target) : null
      }

      const ds = document.documentElement.dataset
      const lensActive = isLensActive()
      const springActive = ds.wpSpringDragging === '1' || ds.wpSpringActive === '1'
      if (springActive && target) { lockOn(null); rect = null }

      const locked = Boolean(rect && pointer.inside && !lensActive && !springActive)
      const snapW = 4.6 / s.hoverDuration
      const snapK = snapW * snapW
      const snapC = 2 * 0.62 * snapW
      spring(pres, pointer.inside && !lensActive ? 1 : 0, 260, 32, dt)
      spring(press, pointer.pressed && s.clickEffect ? 1 : 0, 900, 40, dt)

      let gx = pointer.x
      let gy = pointer.y
      let gw = s.size / 2
      let gh = s.size / 2
      const isCompareKnob = Boolean(target?.classList?.contains('wp-compare-knob'))
      if (locked) {
        const rx = rect.left + rect.width / 2
        const ry = rect.top + rect.height / 2
        const lean = s.parallaxOn && !isCompareKnob && target.tagName !== 'INPUT' && target.tagName !== 'TEXTAREA' && rect.width <= 220 ? 0.06 : 0
        gx = rx + clamp((pointer.x - rx) * lean, -3.5, 3.5)
        gy = ry + clamp((pointer.y - ry) * lean, -3.5, 3.5)
        const odd = Math.abs(quarter) % 2 === 1
        const rw = rect.width / 2 + s.padding
        const rh = rect.height / 2 + s.padding
        gw = odd ? rh : rw
        gh = odd ? rw : rh
      }

      if (!pointer.inside && pres.x < 0.01) pointer.seen = false
      if (!pointer.seen) {
        cx.x = gx
        cy.x = gy
        hw.x = gw
        hh.x = gh
        pointer.seen = pointer.inside
      }

      if (locked) {
        stopCssSpin()
        const tightFollow = isCompareKnob && pointer.pressed
        const fk = tightFollow ? 2600 : snapK
        const fc = tightFollow ? 2 * Math.sqrt(2600) : snapC
        spring(cx, gx, fk, fc, dt)
        spring(cy, gy, fk, fc, dt)
      } else {
        cx.x = gx
        cx.v = 0
        cy.x = gy
        cy.v = 0
      }
      spring(hw, gw, snapK, snapC, dt)
      spring(hh, gh, snapK, snapC, dt)

      const reduced = prefersReducedMotion()
      const wantIdleSpin = pointer.inside && !locked && !lensActive && !document.hidden && s.spinDuration > 0 && !reduced
      const targetSpinSpeed = wantIdleSpin ? (Math.PI * 2) / s.spinDuration : 0

      if (locked) {
        spring(turn, quarter * QUARTER, snapK, snapC, dt)
      } else if (!isCssSpinning) {
        spinSpeed += (targetSpinSpeed - spinSpeed) * (1 - Math.exp(-dt * 6))
        turn.v = spinSpeed
        turn.x += spinSpeed * dt
      }

      const sq = 1 - press.x * 0.14
      const w = Math.max(0, hw.x) * sq
      const h = Math.max(0, hh.x) * sq
      paintReticle(cx.x, cy.x)
      paintCorners(w, h)
      if (!isCssSpinning) {
        rotor.style.transform = `rotate(${((turn.x * 180) / Math.PI).toFixed(2)}deg)`
      }

      const nextScale = (1 - press.x * 0.35).toFixed(3)
      if (nextScale !== dotScaleStr) {
        dotScaleStr = nextScale
        paintDot()
      }
      const opNum = clamp(pres.x, 0, 1)
      const op = opNum.toFixed(3)
      if (op !== lastOpacity) {
        lastOpacity = op
        const vis = opNum < 0.004 ? 'hidden' : 'visible'
        root.style.visibility = vis
        reticle.style.opacity = op
        if (dotRef.current) dotRef.current.style.opacity = op
      }

      const springsSettled =
        Math.abs(cx.v) + Math.abs(cy.v) + Math.abs(hw.v) + Math.abs(hh.v) <= 0.08 &&
        Math.abs(gx - cx.x) + Math.abs(gy - cy.x) <= 0.12 &&
        Math.abs(gw - hw.x) + Math.abs(gh - hh.x) <= 0.12 &&
        Math.abs(press.v) + Math.abs(pres.v) <= 0.004 &&
        Math.abs((pointer.inside && !lensActive ? 1 : 0) - pres.x) <= 0.005

      // Hand off steady idle rotation to GPU compositor CSS @keyframes so main-thread rAF drops to 0 FPS!
      if (wantIdleSpin && springsSettled && !pointer.pressed && !isCssSpinning) {
        if (Math.abs(targetSpinSpeed - spinSpeed) <= 0.25) {
          startCssSpin(now, s.spinDuration)
        }
      } else if (!wantIdleSpin && isCssSpinning) {
        stopCssSpin()
      }

      const turnGoal = quarter * QUARTER
      const needSpinRamp = wantIdleSpin && !isCssSpinning
      const moving =
        needSpinRamp ||
        pointer.dirtyHit ||
        (locked && targetDynamic && (pointer.pressed || calmFrames < 48)) ||
        !springsSettled ||
        (locked && (Math.abs(turn.v) > 0.01 || Math.abs(turnGoal - turn.x) > 0.004))

      if (moving) raf = requestAnimationFrame(frame)
      else last = 0
    }

    const wake = () => {
      calmFrames = 0
      if (!raf && alive) raf = requestAnimationFrame(frame)
    }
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
      pointer.x = e.clientX
      pointer.y = e.clientY
      pointer.evTarget = e.target
      const wasInside = pointer.inside
      if (!wasInside) {
        pointer.inside = true
        lastOpacity = ''
        hideCursor()
      } else if (root.style.visibility === 'hidden' && !isLensActive()) {
        lastOpacity = ''
      }
      paintDot()
      // Fast path: while freely spinning on GPU compositor and not hitting a target, track cursor with 0 rAF spin cost.
      if (isCssSpinning && wasInside && !pointer.pressed) {
        const hit = findTarget(pointer.x, pointer.y, pointer.evTarget)
        if (!hit && !target) {
          cx.x = pointer.x
          cy.x = pointer.y
          paintReticle(cx.x, cy.x)
          return
        }
        lockOn(hit)
        wake()
        return
      }
      pointer.dirtyHit = true
      wake()
    }

    const onDown = e => {
      if (e.pointerType && e.pointerType !== 'mouse') return
      pointer.pressed = true
      if (!pointer.inside) {
        pointer.inside = true
        lastOpacity = ''
        hideCursor()
      }
      stopCssSpin()
      syncAfterClick()
      wake()
    }
    const onUp = () => {
      pointer.pressed = false
      syncAfterClick()
      wake()
    }
    const onLeave = () => {
      pointer.inside = false
      pointer.pressed = false
      pointer.dirtyHit = false
      pointer.evTarget = null
      stopCssSpin()
      lockOn(null)
      hideCursor()
      wake()
    }
    const onScrollResize = () => {
      cachedRect = null
      if (target?.__wpProjectedRect) target.__wpProjectedRect = null
      if (pointer.inside) {
        pointer.dirtyHit = true
        pointer.evTarget = null
        wake()
      }
    }
    const onVisibility = () => { if (document.hidden) onLeave() }

    const wListeners = [
      ['pointermove', onMove, { passive: true, capture: true }],
      ['pointerdown', onDown, { passive: true, capture: true }],
      ['pointerup', onUp, { passive: true, capture: true }],
      ['pointercancel', onUp, { passive: true, capture: true }],
      ['scroll', onScrollResize, { passive: true, capture: true }],
      ['resize', onScrollResize, { passive: true }],
      ['wp-lens-active-change', wake, false],
      ['blur', onLeave, false],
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
      style={{ '--target-cursor-color': cursorColor, '--target-cursor-halo': haloColor }}
      aria-hidden="true"
    >
      <div ref={reticleRef} className="target-cursor__reticle">
        <div ref={rotorRef} className="target-cursor__rotor">
          {CORNER_ANGLES.map((angle, i) => (
            <span
              key={angle}
              ref={el => { cornerRefs.current[i] = el }}
              className="target-cursor__corner"
              style={{
                width: `${cornerSize}px`,
                height: `${cornerSize}px`,
                borderWidth: `${thickness}px 0 0 ${thickness}px`,
              }}
            />
          ))}
        </div>
      </div>
      <span
        ref={dotRef}
        className="target-cursor__dot"
        style={{ width: `${dotSize}px`, height: `${dotSize}px` }}
      />
    </div>,
    host,
  )
}
