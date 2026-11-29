/**
 * useSpringCard — GPU-only spring-tethered drag & Catmull-Rom spline rewind for gallery cards.
 *
 * Hard rules enforced:
 *  1. No outline/border on lift — shadow opacity only (and focus outline suppressed).
 *  2. Original slot shows blank while dragging — meta hidden via CSS .is-spring-active.
 *  3. 120 Hz zero-jank: getBoundingClientRect only once at drag start; every frame writes
 *     only transform: translate3d and opacity (GPU composite properties).
 *  4. Zero flash: no position switching, no setState re-render on settle.
 *     Card DOM stays in place; only z-index + translate3d change.
 *
 * Architecture: a single event-delegated controller on the grid container manages a Map of
 * active cards concurrently so a rewinding card never hijacks pointer interactions aimed at
 * other cards, while still allowing mid-rewind re-grab when clicking the rewinding card itself.
 */
import { useEffect } from 'react'

// ── Helpers ──────────────────────────────────────────────────────────────────

function clamp(v, min, max) {
  return v < min ? min : v > max ? max : v
}

function softLimit(vx, vy, maxR) {
  if (maxR <= 1e-4) return { x: 0, y: 0 }
  const len = Math.hypot(vx, vy)
  if (len <= 1e-5) return { x: 0, y: 0 }
  const k = (maxR * Math.tanh(len / maxR)) / len
  return { x: vx * k, y: vy * k }
}

// ── Centripetal Catmull-Rom (alpha = 0.5) ────────────────────────────────────

function evalCR(p0, p1, p2, p3, u) {
  const d01 = Math.max(Math.pow(Math.hypot(p1.x - p0.x, p1.y - p0.y), 0.5), 1e-4)
  const d12 = Math.max(Math.pow(Math.hypot(p2.x - p1.x, p2.y - p1.y), 0.5), 1e-4)
  const d23 = Math.max(Math.pow(Math.hypot(p3.x - p2.x, p3.y - p2.y), 0.5), 1e-4)
  const t1 = d01
  const t2 = t1 + d12
  const t3 = t2 + d23
  const t = t1 + u * (t2 - t1)
  const a1x = ((t1 - t) / t1) * p0.x + (t / t1) * p1.x
  const a1y = ((t1 - t) / t1) * p0.y + (t / t1) * p1.y
  const a2x = ((t2 - t) / d12) * p1.x + ((t - t1) / d12) * p2.x
  const a2y = ((t2 - t) / d12) * p1.y + ((t - t1) / d12) * p2.y
  const a3x = ((t3 - t) / d23) * p2.x + ((t - t2) / d23) * p3.x
  const a3y = ((t3 - t) / d23) * p2.y + ((t - t2) / d23) * p3.y
  const b1x = ((t2 - t) / t2) * a1x + (t / t2) * a2x
  const b1y = ((t2 - t) / t2) * a1y + (t / t2) * a2y
  const b2x = ((t3 - t) / (t3 - t1)) * a2x + ((t - t1) / (t3 - t1)) * a3x
  const b2y = ((t3 - t) / (t3 - t1)) * a2y + ((t - t1) / (t3 - t1)) * a3y
  return {
    x: ((t2 - t) / d12) * b1x + ((t - t1) / d12) * b2x,
    y: ((t2 - t) / d12) * b1y + ((t - t1) / d12) * b2y,
  }
}

function buildArcLUT(points) {
  if (!points || points.length < 2) return null
  const clean = [points[0]]
  for (let i = 1; i < points.length; i++) {
    const prev = clean[clean.length - 1]
    if (Math.hypot(points[i].x - prev.x, points[i].y - prev.y) >= 0.8) {
      clean.push({ x: points[i].x, y: points[i].y })
    }
  }
  const tail = points[points.length - 1]
  const last = clean[clean.length - 1]
  if (Math.hypot(tail.x - last.x, tail.y - last.y) > 1e-3) clean.push({ x: tail.x, y: tail.y })
  if (clean.length < 2) return null
  const n = clean.length
  const pS = { x: 2 * clean[0].x - clean[1].x, y: 2 * clean[0].y - clean[1].y }
  const pE = { x: 2 * clean[n - 1].x - clean[n - 2].x, y: 2 * clean[n - 1].y - clean[n - 2].y }
  const lut = [{ x: clean[0].x, y: clean[0].y, s: 0 }]
  let cum = 0
  for (let i = 0; i < n - 1; i++) {
    const q0 = i === 0 ? pS : clean[i - 1]
    const q1 = clean[i]
    const q2 = clean[i + 1]
    const q3 = i + 2 < n ? clean[i + 2] : pE
    const st = clamp(Math.ceil(Math.hypot(q2.x - q1.x, q2.y - q1.y) / 2.5), 6, 32)
    for (let k = 1; k <= st; k++) {
      const pt = evalCR(q0, q1, q2, q3, k / st)
      const p = lut[lut.length - 1]
      cum += Math.hypot(pt.x - p.x, pt.y - p.y)
      lut.push({ x: pt.x, y: pt.y, s: cum })
    }
  }
  return cum >= 16 ? lut : null
}

function sampleLUT(lut, targetS) {
  const li = lut.length - 1
  if (targetS <= 0) {
    const dx = lut[1].x - lut[0].x
    const dy = lut[1].y - lut[0].y
    const len = Math.hypot(dx, dy) || 1
    return { x: lut[0].x, y: lut[0].y, tx: dx / len, ty: dy / len }
  }
  if (targetS >= lut[li].s) {
    const dx = lut[li].x - lut[li - 1].x
    const dy = lut[li].y - lut[li - 1].y
    const len = Math.hypot(dx, dy) || 1
    return { x: lut[li].x, y: lut[li].y, tx: dx / len, ty: dy / len }
  }
  let lo = 0
  let hi = li
  while (lo + 1 < hi) {
    const mid = (lo + hi) >> 1
    if (lut[mid].s <= targetS) lo = mid
    else hi = mid
  }
  const a = lut[lo]
  const b = lut[hi]
  const frac = b.s - a.s > 1e-6 ? (targetS - a.s) / (b.s - a.s) : 0
  const dx = b.x - a.x
  const dy = b.y - a.y
  const len = Math.hypot(dx, dy) || 1
  return { x: a.x + dx * frac, y: a.y + dy * frac, tx: dx / len, ty: dy / len }
}

// ── Multi-Card Spring Controller (event delegation on grid) ──────────────────

const LONG_PRESS_MS = 160
const STIFFNESS = 480
const DAMPING_RATIO = 0.64
const INNER_PARALLAX = 0.85
const SAMPLE_DIST = 8
const INTERACTIVE_SELECTOR = 'button, input, a, .fusion-select-wrap, .fusion-fav-wrap'

function createCardState(els) {
  return {
    mode: 'DRAGGING',
    slotEl: els.slot,
    moverEl: els.mover,
    shadowEl: els.shadow,
    badgesEl: els.badges,
    pointerId: null,
    anchorCX: 0,
    anchorCY: 0,
    grabOX: 0,
    grabOY: 0,
    x: 0,
    y: 0,
    vx: 0,
    vy: 0,
    tx: 0,
    ty: 0,
    lift: 0,
    liftVel: 0,
    liftTgt: 1,
    ix: 0,
    iy: 0,
    ivx: 0,
    ivy: 0,
    rawPath: [{ x: 0, y: 0 }],
    arcLUT: null,
    totalArc: 0,
    curS: 0,
    rwElapsed: 0,
    rwDur: 0.6,
  }
}

function resolveCardElements(target) {
  if (!(target instanceof Element)) return null
  const mover = target.closest('[data-spring-mover]')
  if (!mover) return null
  const slot = mover.closest('[data-spring-slot]')
  if (!slot) return null
  const shadow = mover.querySelector('[data-spring-shadow]')
  const badges = mover.querySelector('[data-spring-badges]')
  return { slot, mover, shadow, badges }
}

function resetCardVisuals(card) {
  if (card.moverEl) {
    card.moverEl.style.transform = 'translate3d(0px, 0px, 0px)'
    card.moverEl.classList.remove('is-spring-dragging')
  }
  if (card.shadowEl) {
    card.shadowEl.style.opacity = '0'
    card.shadowEl.style.transform = 'translate3d(0px, 0px, 0px)'
  }
  if (card.badgesEl) card.badgesEl.style.transform = 'translate3d(0px, 0px, 0px)'
  if (card.slotEl) {
    card.slotEl.classList.remove('is-spring-active', 'is-spring-dragging-slot')
  }
}

function setUnconstrained(ctrl, active) {
  if (ctrl.unconstrained === active) return
  ctrl.unconstrained = active
  const stage = ctrl.stageEl || ctrl.gridEl.closest('.fusion-stage')
  const appShell = ctrl.appShell || ctrl.gridEl.closest('.app-shell')
  ctrl.stageEl = stage
  ctrl.appShell = appShell

  if (active) {
    if (stage && stage.scrollTop > 0) {
      ctrl.savedScrollTop = stage.scrollTop
      ctrl.gridEl.style.marginTop = `${-ctrl.savedScrollTop}px`
    } else {
      ctrl.savedScrollTop = 0
    }
    if (appShell) appShell.classList.add('spring-card-active')
  } else {
    if (appShell) appShell.classList.remove('spring-card-active')
    if (ctrl.savedScrollTop > 0) {
      ctrl.gridEl.style.marginTop = ''
      if (stage) stage.scrollTop = ctrl.savedScrollTop
      ctrl.savedScrollTop = 0
    }
  }
}

function blurInsideCard(moverEl) {
  const activeEl = document.activeElement
  if (activeEl && moverEl.contains(activeEl)) {
    activeEl.blur?.()
  }
}

function clearArming(ctrl) {
  if (!ctrl.arming) return
  clearTimeout(ctrl.arming.timer)
  ctrl.arming = null
}

function startNewDrag(ctrl, els, grabX, grabY, curX, curY, pointerId) {
  setUnconstrained(ctrl, true)
  const card = createCardState(els)
  const rect = card.slotEl.getBoundingClientRect()
  card.anchorCX = rect.left + rect.width * 0.5
  card.anchorCY = rect.top + rect.height * 0.5
  card.grabOX = grabX - card.anchorCX
  card.grabOY = grabY - card.anchorCY
  card.tx = curX - card.anchorCX - card.grabOX
  card.ty = curY - card.anchorCY - card.grabOY
  card.pointerId = pointerId
  card.slotEl.classList.add('is-spring-active', 'is-spring-dragging-slot')
  card.moverEl.classList.add('is-spring-dragging')
  blurInsideCard(card.moverEl)
  if (pointerId != null) {
    try { card.moverEl.setPointerCapture(pointerId) } catch { /* */ }
  }
  ctrl.cards.set(card.moverEl, card)
  ctrl.draggingCard = card
  ensureLoop(ctrl)
}

function regrabCard(ctrl, card, clientX, clientY, pointerId) {
  card.pointerId = pointerId
  const curCX = card.anchorCX + card.x
  const curCY = card.anchorCY + card.y
  card.grabOX = clientX - curCX
  card.grabOY = clientY - curCY
  card.tx = clientX - card.anchorCX - card.grabOX
  card.ty = clientY - card.anchorCY - card.grabOY
  if (card.mode === 'REWINDING' && card.arcLUT && card.curS > 2) {
    const kept = [{ x: 0, y: 0 }]
    for (let d = SAMPLE_DIST; d < card.curS - 2; d += SAMPLE_DIST) {
      const p = sampleLUT(card.arcLUT, d)
      kept.push({ x: p.x, y: p.y })
    }
    kept.push({ x: card.x, y: card.y })
    card.rawPath = kept
  } else {
    card.rawPath = [{ x: 0, y: 0 }, { x: card.x, y: card.y }]
  }
  card.arcLUT = null
  card.mode = 'DRAGGING'
  card.liftTgt = 1
  card.slotEl.classList.add('is-spring-active', 'is-spring-dragging-slot')
  card.moverEl.classList.add('is-spring-dragging')
  blurInsideCard(card.moverEl)
  if (pointerId != null) {
    try { card.moverEl.setPointerCapture(pointerId) } catch { /* */ }
  }
  ctrl.draggingCard = card
  ensureLoop(ctrl)
}

function stepCardSubstep(card, dt) {
  // Lift spring
  const lk = 320
  const lc = 2 * 0.9 * Math.sqrt(lk)
  card.liftVel += (-lk * (card.lift - card.liftTgt) - lc * card.liftVel) * dt
  card.lift = clamp(card.lift + card.liftVel * dt, 0, 1.15)

  if (card.mode === 'DRAGGING') {
    const k = STIFFNESS
    const c = 2 * DAMPING_RATIO * Math.sqrt(k)
    card.vx += (-k * (card.x - card.tx) - c * card.vx) * dt
    card.vy += (-k * (card.y - card.ty) - c * card.vy) * dt
    card.x += card.vx * dt
    card.y += card.vy * dt
    const last = card.rawPath[card.rawPath.length - 1]
    if (Math.hypot(card.x - last.x, card.y - last.y) >= SAMPLE_DIST) {
      card.rawPath.push({ x: card.x, y: card.y })
    }
  } else if (card.mode === 'REWINDING' && card.arcLUT) {
    card.rwElapsed += dt
    const tau = clamp(card.rwElapsed / card.rwDur, 0, 1)
    const eased = tau * tau * (3 - 2 * tau)
    const dE = (6 * tau * (1 - tau)) / card.rwDur
    const nextS = card.totalArc * (1 - eased)
    const spd = card.totalArc * dE
    const p = sampleLUT(card.arcLUT, nextS)
    card.x = p.x
    card.y = p.y
    card.vx = -p.tx * spd
    card.vy = -p.ty * spd
    card.curS = nextS
    if (nextS <= Math.min(18, card.totalArc * 0.15) || tau >= 0.995) {
      card.mode = 'SETTLING'
      card.liftTgt = 0
    }
  } else if (card.mode === 'SETTLING') {
    const sk = 540
    const sc = 2 * 0.60 * Math.sqrt(sk)
    card.vx += (-sk * card.x - sc * card.vx) * dt
    card.vy += (-sk * card.y - sc * card.vy) * dt
    card.x += card.vx * dt
    card.y += card.vy * dt
    if (Math.hypot(card.x, card.y) < 0.1 && Math.hypot(card.vx, card.vy) < 1.2 && card.lift < 0.02) {
      card.x = 0; card.y = 0; card.vx = 0; card.vy = 0
      card.lift = 0; card.liftVel = 0
      card.ix = 0; card.iy = 0; card.ivx = 0; card.ivy = 0
      card.mode = 'IDLE'
      return
    }
  }

  // Inner parallax
  const tgt = softLimit(
    -0.008 * INNER_PARALLAX * card.vx,
    -0.008 * INNER_PARALLAX * card.vy,
    5.5 * INNER_PARALLAX,
  )
  const ik = 420
  const ic = 2 * 0.55 * Math.sqrt(ik)
  card.ivx += (-ik * (card.ix - tgt.x) - ic * card.ivx) * dt
  card.ivy += (-ik * (card.iy - tgt.y) - ic * card.ivy) * dt
  card.ix += card.ivx * dt
  card.iy += card.ivy * dt
}

function renderCard(card) {
  if (card.moverEl) {
    card.moverEl.style.transform = `translate3d(${card.x.toFixed(2)}px, ${card.y.toFixed(2)}px, 0)`
  }
  if (card.shadowEl) {
    card.shadowEl.style.opacity = clamp(card.lift, 0, 1).toFixed(3)
    card.shadowEl.style.transform = `translate3d(0px, ${(card.lift * 16).toFixed(2)}px, 0)`
  }
  if (card.badgesEl) {
    card.badgesEl.style.transform = `translate3d(${card.ix.toFixed(2)}px, ${card.iy.toFixed(2)}px, 0)`
  }
}

function ensureLoop(ctrl) {
  if (ctrl.rafId) return
  ctrl.lastTime = performance.now()
  const MAX_STEP = 1 / 480
  const tick = (now) => {
    ctrl.rafId = 0
    if (ctrl.cards.size === 0) {
      setUnconstrained(ctrl, false)
      return
    }
    const dt = Math.min((now - ctrl.lastTime) / 1000, 0.05)
    ctrl.lastTime = now
    const steps = dt > 0 ? Math.max(1, Math.ceil(dt / MAX_STEP)) : 0
    const sub = steps > 0 ? dt / steps : 0
    const finished = []

    for (const card of ctrl.cards.values()) {
      if (!card.slotEl.isConnected) {
        finished.push(card)
        continue
      }
      for (let i = 0; i < steps; i++) {
        stepCardSubstep(card, sub)
        if (card.mode === 'IDLE') break
      }
      if (card.mode === 'IDLE') {
        resetCardVisuals(card)
        finished.push(card)
      } else {
        renderCard(card)
      }
    }

    for (const card of finished) {
      ctrl.cards.delete(card.moverEl)
      if (ctrl.draggingCard === card) ctrl.draggingCard = null
    }

    if (ctrl.cards.size > 0) {
      ctrl.rafId = requestAnimationFrame(tick)
    } else {
      setUnconstrained(ctrl, false)
    }
  }
  ctrl.rafId = requestAnimationFrame(tick)
}

function onPointerDown(ctrl, e) {
  if (e.button !== 0) return
  if (e.target instanceof Element && e.target.closest(INTERACTIVE_SELECTOR)) return

  const els = resolveCardElements(e.target)
  if (!els) return

  // If the user clicked directly on a card that is currently rewinding/settling,
  // re-grab ONLY that specific card. Never hijack clicks intended for other cards.
  const existing = ctrl.cards.get(els.mover)
  if (existing && (existing.mode === 'REWINDING' || existing.mode === 'SETTLING')) {
    clearArming(ctrl)
    e.preventDefault()
    regrabCard(ctrl, existing, e.clientX, e.clientY, e.pointerId)
    return
  }

  // Already dragging another card on the same pointer? Ignore.
  if (ctrl.draggingCard) return

  clearArming(ctrl)
  const arm = {
    els,
    pointerId: e.pointerId,
    startCX: e.clientX,
    startCY: e.clientY,
    latestCX: e.clientX,
    latestCY: e.clientY,
    timer: 0,
  }
  arm.timer = setTimeout(() => {
    if (ctrl.arming !== arm) return
    ctrl.arming = null
    startNewDrag(ctrl, arm.els, arm.startCX, arm.startCY, arm.latestCX, arm.latestCY, arm.pointerId)
  }, LONG_PRESS_MS)
  ctrl.arming = arm
}

function onPointerMove(ctrl, e) {
  const arm = ctrl.arming
  if (arm && e.pointerId === arm.pointerId) {
    arm.latestCX = e.clientX
    arm.latestCY = e.clientY
    if (Math.hypot(e.clientX - arm.startCX, e.clientY - arm.startCY) >= 8) {
      clearArming(ctrl)
      startNewDrag(ctrl, arm.els, arm.startCX, arm.startCY, e.clientX, e.clientY, e.pointerId)
    }
    return
  }

  const card = ctrl.draggingCard
  if (card && card.mode === 'DRAGGING' && e.pointerId === card.pointerId) {
    card.tx = e.clientX - card.anchorCX - card.grabOX
    card.ty = e.clientY - card.anchorCY - card.grabOY
  }
}

function onFinish(ctrl, e) {
  if (ctrl.arming && (!e || e.pointerId === undefined || e.pointerId === ctrl.arming.pointerId)) {
    clearArming(ctrl)
  }

  const card = ctrl.draggingCard
  if (!card || card.mode !== 'DRAGGING') return
  if (e && card.pointerId !== null && e.pointerId !== undefined && e.pointerId !== card.pointerId) {
    return
  }

  if (card.pointerId !== null) {
    try { card.moverEl.releasePointerCapture(card.pointerId) } catch { /* */ }
  }
  card.pointerId = null
  ctrl.draggingCard = null
  card.moverEl.classList.remove('is-spring-dragging')
  card.slotEl.classList.remove('is-spring-dragging-slot')

  // Suppress the synthetic click event emitted right after releasing a dragged card
  ctrl.suppressClickMover = card.moverEl
  ctrl.suppressClickUntil = performance.now() + 300

  card.rawPath.push({ x: card.x, y: card.y })
  const lut = buildArcLUT(card.rawPath)
  if (!lut) {
    card.mode = 'SETTLING'
    card.liftTgt = 0
    card.arcLUT = null
    ensureLoop(ctrl)
    return
  }
  card.arcLUT = lut
  card.totalArc = lut[lut.length - 1].s
  card.curS = card.totalArc
  card.rwElapsed = 0
  const baseDur = 0.26 + Math.pow(card.totalArc, 0.72) * 0.0105
  card.rwDur = clamp(baseDur, 0.26, 2.0)
  card.mode = 'REWINDING'
  card.liftTgt = 0.45
  ensureLoop(ctrl)
}

function onClickCapture(ctrl, e) {
  if (!ctrl.suppressClickMover) return
  if (performance.now() > ctrl.suppressClickUntil) {
    ctrl.suppressClickMover = null
    return
  }
  if (e.target instanceof Node && ctrl.suppressClickMover.contains(e.target)) {
    e.preventDefault()
    e.stopPropagation()
    ctrl.suppressClickMover = null
  }
}

// ── React Hook (attaches to grid container) ──────────────────────────────────

/**
 * Attaches a spring-tethered drag controller to a gallery grid container.
 * Uses event delegation — no per-card hook instances needed.
 *
 * @param {React.RefObject<HTMLElement>} gridRef - Ref to the .fusion-grid container
 * @param {boolean} enabled - Set to false for prefers-reduced-motion
 */
export default function useSpringCard(gridRef, enabled = true) {
  useEffect(() => {
    const el = gridRef.current
    if (!el || !enabled) return

    const ctrl = {
      cards: new Map(),
      arming: null,
      draggingCard: null,
      rafId: 0,
      lastTime: 0,
      gridEl: el,
      stageEl: null,
      appShell: null,
      savedScrollTop: 0,
      unconstrained: false,
      suppressClickMover: null,
      suppressClickUntil: 0,
    }

    const handleDown = (e) => onPointerDown(ctrl, e)
    const handleMove = (e) => onPointerMove(ctrl, e)
    const handleUp = (e) => onFinish(ctrl, e)
    const handleBlur = () => onFinish(ctrl, null)
    const handleClickCapture = (e) => onClickCapture(ctrl, e)

    el.addEventListener('pointerdown', handleDown)
    el.addEventListener('click', handleClickCapture, true)
    window.addEventListener('pointermove', handleMove, { passive: true })
    window.addEventListener('pointerup', handleUp)
    window.addEventListener('pointercancel', handleUp)
    window.addEventListener('blur', handleBlur)

    return () => {
      clearArming(ctrl)
      if (ctrl.rafId) cancelAnimationFrame(ctrl.rafId)
      for (const card of ctrl.cards.values()) {
        resetCardVisuals(card)
      }
      ctrl.cards.clear()
      ctrl.draggingCard = null
      setUnconstrained(ctrl, false)
      el.removeEventListener('pointerdown', handleDown)
      el.removeEventListener('click', handleClickCapture, true)
      window.removeEventListener('pointermove', handleMove)
      window.removeEventListener('pointerup', handleUp)
      window.removeEventListener('pointercancel', handleUp)
      window.removeEventListener('blur', handleBlur)
    }
  }, [gridRef, enabled])
}
