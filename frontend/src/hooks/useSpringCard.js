/**
 * useSpringCard — GPU-only spring-tethered drag & true solid-body 2D billiard controller.
 *
 * Two interaction modes selectable in Settings:
 *  - 'spline':    Free drag anywhere across the window; on release, glides smoothly
 *                 and directly back to its home slot via a critically-damped spring.
 *  - 'slingshot': Pure tactile billiard physics (no visible bracket/tether overlay) —
 *                 pull back with progressive elastic resistance and subtle compression,
 *                 release to fire into strict non-overlapping solid-body collisions
 *                 (every card on the table — dragging, flying, resting, or returning —
 *                 is a solid impenetrable body with wall-aware multi-pass MTV separation
 *                 and tangential return avoidance, so cards NEVER stack on top of each other).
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

// ── Constants ────────────────────────────────────────────────────────────────

const LONG_PRESS_MS = 160
const DRAG_STIFFNESS = 480
const DRAG_DAMPING_RATIO = 0.68
const INNER_PARALLAX = 0.85
const INTERACTIVE_SELECTOR = 'button, input, a, .fusion-select-wrap, .fusion-fav-wrap'

// Smooth direct-return spring constants
const SPLINE_RETURN_STIFFNESS = 76
const SPLINE_RETURN_DAMPING = 0.9
const SLING_RETURN_STIFFNESS = 66
const SLING_RETURN_DAMPING = 0.9

// Solid-Body Billiard Constants
const SLING_WINDOW_PAD = 10
const SLING_TABLE_PAD = 8
const SLING_WALL_RESTITUTION = 0.84
const SLING_BALL_RESTITUTION = 0.88
const SLING_DRAG_RATE = 1.48
const SLING_COULOMB_DECEL = 135
const SLING_MIN_LAUNCH_PULL = 14
const SLING_POWER_REF_DIST = 500
const SLING_MAX_LAUNCH_SPEED = 4400
const COLLISION_ITERS = 20
const CARD_GAP = 8

let nextCardUid = 1

function createCardState(els, dragMode) {
  const uid = nextCardUid
  nextCardUid += 1
  return {
    uid,
    dragMode,
    mode: 'DRAGGING',
    slotEl: els.slot,
    moverEl: els.mover,
    shadowEl: els.shadow,
    badgesEl: els.badges,
    pointerId: null,
    anchorCX: 0,
    anchorCY: 0,
    halfW: 110,
    halfH: 110,
    grabOX: 0,
    grabOY: 0,
    x: 0,
    y: 0,
    vx: 0,
    vy: 0,
    tx: 0,
    ty: 0,
    rawPullX: 0,
    rawPullY: 0,
    pullTension: 0,
    lift: 0,
    liftVel: 0,
    liftTgt: 1,
    ix: 0,
    iy: 0,
    ivx: 0,
    ivy: 0,
    flyElapsed: 0,
    pauseElapsed: 0,
    returnElapsed: 0,
    // Full-window drag / return bounds
    winMinX: -400,
    winMaxX: 400,
    winMinY: -300,
    winMaxY: 300,
    // Gallery billiard-table cushion bounds
    tableMinX: -400,
    tableMaxX: 400,
    tableMinY: -300,
    tableMaxY: 300,
    // Per-side table cushion gates (activated once card enters table from an outside pull)
    railLeftActive: true,
    railRightActive: true,
    railTopActive: true,
    railBottomActive: true,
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

function measureCardBox(mover) {
  const visual = mover.querySelector('.fusion-card') || mover
  const rect = visual.getBoundingClientRect()
  const w = Math.max(rect.width, visual.offsetWidth || 0)
  const h = Math.max(rect.height, visual.offsetHeight || 0)
  return {
    cx: rect.left + rect.width * 0.5,
    cy: rect.top + rect.height * 0.5,
    halfW: Math.max(36, w * 0.5),
    halfH: Math.max(36, h * 0.5),
    width: w,
    height: h,
  }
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

function measureTableBounds(ctrl) {
  const winW = globalThis.innerWidth || 1280
  const winH = globalThis.innerHeight || 800
  const stage = ctrl.stageEl || ctrl.gridEl.closest('.fusion-stage')
  ctrl.stageEl = stage
  if (!stage) {
    return {
      left: SLING_WINDOW_PAD,
      right: winW - SLING_WINDOW_PAD,
      top: 56,
      bottom: winH - 56,
    }
  }
  const rect = stage.getBoundingClientRect()
  return {
    left: Math.max(SLING_WINDOW_PAD, rect.left + SLING_TABLE_PAD),
    right: Math.min(winW - SLING_WINDOW_PAD, rect.right - SLING_TABLE_PAD),
    top: Math.max(SLING_WINDOW_PAD, rect.top + SLING_TABLE_PAD),
    bottom: Math.min(winH - SLING_WINDOW_PAD, rect.bottom - SLING_TABLE_PAD),
  }
}

function updateCardBounds(ctrl, card) {
  const winW = globalThis.innerWidth || 1280
  const winH = globalThis.innerHeight || 800

  const winMinCX = SLING_WINDOW_PAD + card.halfW
  const winMaxCX = Math.max(winMinCX, winW - SLING_WINDOW_PAD - card.halfW)
  const winMinCY = SLING_WINDOW_PAD + card.halfH
  const winMaxCY = Math.max(winMinCY, winH - SLING_WINDOW_PAD - card.halfH)
  card.winMinX = winMinCX - card.anchorCX
  card.winMaxX = winMaxCX - card.anchorCX
  card.winMinY = winMinCY - card.anchorCY
  card.winMaxY = winMaxCY - card.anchorCY

  const table = measureTableBounds(ctrl)
  const tabMinCX = Math.min(table.left + card.halfW, card.anchorCX)
  const tabMaxCX = Math.max(table.right - card.halfW, card.anchorCX)
  const tabMinCY = Math.min(table.top + card.halfH, card.anchorCY)
  const tabMaxCY = Math.max(table.bottom - card.halfH, card.anchorCY)
  card.tableMinX = tabMinCX - card.anchorCX
  card.tableMaxX = tabMaxCX - card.anchorCX
  card.tableMinY = tabMinCY - card.anchorCY
  card.tableMaxY = tabMaxCY - card.anchorCY
}

function getEffectiveBounds(card) {
  const useTable = card.mode === 'SLING_FLY' || card.mode === 'SLING_PAUSE'
  return {
    minX: useTable && card.railLeftActive ? card.tableMinX : card.winMinX,
    maxX: useTable && card.railRightActive ? card.tableMaxX : card.winMaxX,
    minY: useTable && card.railTopActive ? card.tableMinY : card.winMinY,
    maxY: useTable && card.railBottomActive ? card.tableMaxY : card.winMaxY,
  }
}

function applySlingshotPullFeel(card, rawX, rawY) {
  const clampedRawX = clamp(rawX, card.winMinX, card.winMaxX)
  const clampedRawY = clamp(rawY, card.winMinY, card.winMaxY)
  const rawDist = Math.hypot(clampedRawX, clampedRawY)
  card.rawPullX = clampedRawX
  card.rawPullY = clampedRawY

  if (rawDist <= 1e-4) {
    card.pullTension = 0
    return { x: 0, y: 0 }
  }
  // Progressive rubber-band tension feel without any visible bracket/line overlay
  const tension = Math.tanh(rawDist / SLING_POWER_REF_DIST)
  card.pullTension = tension
  const stretchFactor = 0.94 - 0.16 * tension
  return {
    x: clamp(clampedRawX * stretchFactor, card.winMinX, card.winMaxX),
    y: clamp(clampedRawY * stretchFactor, card.winMinY, card.winMaxY),
  }
}

// ── Table Card Snapshots ─────────────────────────────────────────────────────

function snapshotTableCards(ctrl) {
  const table = new Map()
  const movers = ctrl.gridEl.querySelectorAll('[data-spring-mover]')
  for (const mover of movers) {
    if (ctrl.cards.has(mover)) continue
    const els = resolveCardElements(mover)
    if (!els) continue
    const box = measureCardBox(mover)
    if (box.width < 20 || box.height < 20) continue
    table.set(mover, {
      els,
      anchorCX: box.cx,
      anchorCY: box.cy,
      halfW: box.halfW,
      halfH: box.halfH,
    })
  }
  ctrl.tableCards = table
}

function promoteStationaryCard(ctrl, entry) {
  const card = createCardState(entry.els, 'slingshot')
  card.mode = 'SLING_FLY'
  card.anchorCX = entry.anchorCX
  card.anchorCY = entry.anchorCY
  card.halfW = entry.halfW
  card.halfH = entry.halfH
  card.x = 0
  card.y = 0
  card.vx = 0
  card.vy = 0
  card.lift = 0.25
  card.liftTgt = 0.72
  updateCardBounds(ctrl, card)
  card.slotEl.classList.add('is-spring-active')
  ctrl.cards.set(card.moverEl, card)
  ctrl.tableCards.delete(card.moverEl)
  return card
}

function syncSpringDataset(ctrl) {
  const root = document.documentElement
  if (ctrl.draggingCard) {
    root.dataset.wpSpringDragging = '1'
  } else {
    delete root.dataset.wpSpringDragging
  }
  if (ctrl.cards.size > 0) {
    root.dataset.wpSpringActive = '1'
  } else {
    delete root.dataset.wpSpringActive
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
    const stuck = ctrl.gridEl.querySelectorAll('.is-spring-active, .is-spring-dragging-slot')
    for (const el of stuck) {
      el.classList.remove('is-spring-active', 'is-spring-dragging-slot')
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

function startSmoothReturn(card, velocityKeep = 0.14) {
  card.vx *= velocityKeep
  card.vy *= velocityKeep
  const speed = Math.hypot(card.vx, card.vy)
  if (speed > 380) {
    const scale = 380 / speed
    card.vx *= scale
    card.vy *= scale
  }
  card.pullTension = 0
  card.returnElapsed = 0
  card.mode = 'RETURNING'
  card.liftTgt = 0
}

function startNewDrag(ctrl, els, grabX, grabY, curX, curY, pointerId) {
  setUnconstrained(ctrl, true)
  const card = createCardState(els, ctrl.dragMode)
  const box = measureCardBox(card.moverEl)
  card.anchorCX = box.cx
  card.anchorCY = box.cy
  card.halfW = box.halfW
  card.halfH = box.halfH
  card.grabOX = grabX - card.anchorCX
  card.grabOY = grabY - card.anchorCY
  updateCardBounds(ctrl, card)

  const rawX = curX - card.anchorCX - card.grabOX
  const rawY = curY - card.anchorCY - card.grabOY
  if (card.dragMode === 'slingshot') {
    const felt = applySlingshotPullFeel(card, rawX, rawY)
    card.tx = felt.x
    card.ty = felt.y
  } else {
    card.tx = rawX
    card.ty = rawY
  }

  card.pointerId = pointerId
  card.slotEl.classList.add('is-spring-active', 'is-spring-dragging-slot')
  card.moverEl.classList.add('is-spring-dragging')
  blurInsideCard(card.moverEl)
  if (pointerId != null) {
    try { card.moverEl.setPointerCapture(pointerId) } catch { /* */ }
  }
  ctrl.cards.set(card.moverEl, card)
  ctrl.tableCards.delete(card.moverEl)
  if (card.dragMode === 'slingshot') {
    snapshotTableCards(ctrl)
  }
  ctrl.draggingCard = card
  syncSpringDataset(ctrl)
  ensureLoop(ctrl)
}

function regrabCard(ctrl, card, clientX, clientY, pointerId) {
  card.dragMode = ctrl.dragMode
  card.pointerId = pointerId
  const curCX = card.anchorCX + card.x
  const curCY = card.anchorCY + card.y
  card.grabOX = clientX - curCX
  card.grabOY = clientY - curCY
  updateCardBounds(ctrl, card)

  const rawX = clientX - card.anchorCX - card.grabOX
  const rawY = clientY - card.anchorCY - card.grabOY
  if (card.dragMode === 'slingshot') {
    const felt = applySlingshotPullFeel(card, rawX, rawY)
    card.tx = felt.x
    card.ty = felt.y
    snapshotTableCards(ctrl)
  } else {
    card.tx = rawX
    card.ty = rawY
  }

  card.mode = 'DRAGGING'
  card.liftTgt = 1
  card.slotEl.classList.add('is-spring-active', 'is-spring-dragging-slot')
  card.moverEl.classList.add('is-spring-dragging')
  blurInsideCard(card.moverEl)
  if (pointerId != null) {
    try { card.moverEl.setPointerCapture(pointerId) } catch { /* */ }
  }
  ctrl.draggingCard = card
  syncSpringDataset(ctrl)
  ensureLoop(ctrl)
}

function computeOverlap(ax, ay, aHalfW, aHalfH, bx, by, bHalfW, bHalfH, pad = 0) {
  const dx = bx - ax
  const dy = by - ay
  const ox = aHalfW + bHalfW + pad - Math.abs(dx)
  const oy = aHalfH + bHalfH + pad - Math.abs(dy)
  if (ox <= 0 || oy <= 0) return null
  return { dx, dy, ox, oy }
}

function clampCardToActiveRails(card, bounce = true) {
  const b = getEffectiveBounds(card)

  if (card.x < b.minX) {
    card.x = b.minX
    if (bounce && card.vx < 0) card.vx = Math.abs(card.vx) * SLING_WALL_RESTITUTION
    else if (!bounce && card.vx < 0) card.vx = 0
  } else if (card.x > b.maxX) {
    card.x = b.maxX
    if (bounce && card.vx > 0) card.vx = -Math.abs(card.vx) * SLING_WALL_RESTITUTION
    else if (!bounce && card.vx > 0) card.vx = 0
  }

  if (card.y < b.minY) {
    card.y = b.minY
    if (bounce && card.vy < 0) card.vy = Math.abs(card.vy) * SLING_WALL_RESTITUTION
    else if (!bounce && card.vy < 0) card.vy = 0
  } else if (card.y > b.maxY) {
    card.y = b.maxY
    if (bounce && card.vy > 0) card.vy = -Math.abs(card.vy) * SLING_WALL_RESTITUTION
    else if (!bounce && card.vy > 0) card.vy = 0
  }

  if (card.mode === 'SLING_FLY' || card.mode === 'SLING_PAUSE') {
    if (!card.railLeftActive && card.x >= card.tableMinX) card.railLeftActive = true
    if (!card.railRightActive && card.x <= card.tableMaxX) card.railRightActive = true
    if (!card.railTopActive && card.y >= card.tableMinY) card.railTopActive = true
    if (!card.railBottomActive && card.y <= card.tableMaxY) card.railBottomActive = true
  }
}

function isPinnedAgainstRail(card, dirX, dirY) {
  const b = getEffectiveBounds(card)
  if (dirX < 0 && card.x <= b.minX + 0.5) return true
  if (dirX > 0 && card.x >= b.maxX - 0.5) return true
  if (dirY < 0 && card.y <= b.minY + 0.5) return true
  if (dirY > 0 && card.y >= b.maxY - 0.5) return true
  return false
}

/**
 * Strict impenetrable solid-body 2D billiard solver:
 * - Every active card in slingshot mode (DRAGGING, SLING_FLY, SLING_PAUSE, RETURNING)
 *   AND every stationary table card acts as a true solid body — cards NEVER stack on top
 *   of another card during aiming, impact, wall-pinning, or smooth return.
 * - Stationary neighbors touched during any solver pass are promoted immediately within
 *   the same pass so multi-card chain impacts never penetrate.
 * - Wall-aware asymmetric mass separation stops edge-pinned cards from being crushed into neighbors.
 */
function resolveBilliardCollisions(ctrl, subDt) {
  const balls = []
  for (const card of ctrl.cards.values()) {
    if (!card.slotEl.isConnected || card.mode === 'IDLE') continue
    if (card.dragMode !== 'slingshot') continue
    balls.push(card)
  }
  if (balls.length === 0) return

  for (let iter = 0; iter < COLLISION_ITERS; iter += 1) {
    // 1. Promote ANY stationary table card touched by any active solid body inside this pass
    if (ctrl.tableCards.size > 0) {
      const toPromote = []
      for (let i = 0; i < balls.length; i += 1) {
        const card = balls[i]
        const ax = card.anchorCX + card.x
        const ay = card.anchorCY + card.y
        for (const entry of ctrl.tableCards.values()) {
          if (
            computeOverlap(
              ax,
              ay,
              card.halfW,
              card.halfH,
              entry.anchorCX,
              entry.anchorCY,
              entry.halfW,
              entry.halfH,
              CARD_GAP,
            )
          ) {
            toPromote.push(entry)
          }
        }
      }
      for (const entry of toPromote) {
        if (!ctrl.tableCards.has(entry.els.mover)) continue
        const promoted = promoteStationaryCard(ctrl, entry)
        balls.push(promoted)
      }
    }

    if (balls.length < 2) break

    // 2. Pairwise wall-aware solid-body MTV separation (alternating forward/backward Gauss-Seidel passes)
    let anyOverlap = false
    const reverse = iter % 2 === 1
    for (let stepI = 0; stepI < balls.length; stepI += 1) {
      const i = reverse ? balls.length - 1 - stepI : stepI
      const a = balls[i]
      for (let stepJ = stepI + 1; stepJ < balls.length; stepJ += 1) {
        const j = reverse ? balls.length - 1 - stepJ : stepJ
        const b = balls[j]
        const ax = a.anchorCX + a.x
        const ay = a.anchorCY + a.y
        const bx = b.anchorCX + b.x
        const by = b.anchorCY + b.y

        const ov = computeOverlap(ax, ay, a.halfW, a.halfH, bx, by, b.halfW, b.halfH, CARD_GAP)
        if (!ov) continue
        anyOverlap = true

        const mtvX = ov.ox < ov.oy ? (ov.dx >= 0 ? 1 : -1) : 0
        const mtvY = ov.ox < ov.oy ? 0 : (ov.dy >= 0 ? 1 : -1)
        const pen = Math.min(ov.ox, ov.oy) + 0.25

        // Wall-aware asymmetric split so cards against a table rail are never crushed into neighbors
        const aBlocked = isPinnedAgainstRail(a, -mtvX, -mtvY)
        const bBlocked = isPinnedAgainstRail(b, mtvX, mtvY)
        let shareA = 0.5
        let shareB = 0.5
        if (aBlocked && !bBlocked) {
          shareA = 0
          shareB = 1
        } else if (bBlocked && !aBlocked) {
          shareA = 1
          shareB = 0
        } else if (a.mode === 'DRAGGING' && b.mode !== 'DRAGGING') {
          shareA = 0.15
          shareB = 0.85
        } else if (b.mode === 'DRAGGING' && a.mode !== 'DRAGGING') {
          shareA = 0.85
          shareB = 0.15
        }

        a.x -= mtvX * pen * shareA
        a.y -= mtvY * pen * shareA
        b.x += mtvX * pen * shareB
        b.y += mtvY * pen * shareB

        clampCardToActiveRails(a, a.mode === 'SLING_FLY' || a.mode === 'SLING_PAUSE')
        clampCardToActiveRails(b, b.mode === 'SLING_FLY' || b.mode === 'SLING_PAUSE')

        // Cancel inward velocity component on DRAGGING cue card when blocked so spring cannot force overlap
        if (a.mode === 'DRAGGING' && shareA > 0) {
          const vnA = a.vx * mtvX + a.vy * mtvY
          if (vnA > 0) {
            a.vx -= vnA * mtvX
            a.vy -= vnA * mtvY
          }
        }
        if (b.mode === 'DRAGGING' && shareB > 0) {
          const vnB = b.vx * mtvX + b.vy * mtvY
          if (vnB < 0) {
            b.vx -= vnB * mtvX
            b.vy -= vnB * mtvY
          }
        }

        if (iter === 0) {
          const dist = Math.hypot(ov.dx, ov.dy) || 1
          const cx = ov.dx / dist
          const cy = ov.dy / dist
          const blendX = mtvX * 0.65 + cx * 0.35
          const blendY = mtvY * 0.65 + cy * 0.35
          const nLen = Math.hypot(blendX, blendY) || 1
          const nx = blendX / nLen
          const ny = blendY / nLen

          const bothReturning = a.mode === 'RETURNING' && b.mode === 'RETURNING'
          if (bothReturning) {
            // Smooth tangential slide around each other so swapped cards never deadlock or overlap returning home
            const sign = a.uid < b.uid ? 1 : -1
            const tx = -ny * sign
            const ty = nx * sign
            const steer = 460 * subDt
            a.vx += tx * steer
            a.vy += ty * steer
            b.vx -= tx * steer
            b.vy -= ty * steer
          }

          const rvx = b.vx - a.vx
          const rvy = b.vy - a.vy
          const velAlongNormal = rvx * nx + rvy * ny
          if (velAlongNormal < 0) {
            const restitution =
              a.mode === 'RETURNING' || b.mode === 'RETURNING'
                ? 0.22
                : a.mode === 'DRAGGING' || b.mode === 'DRAGGING'
                  ? 0.45
                  : SLING_BALL_RESTITUTION
            const imp = (-(1 + restitution) * velAlongNormal) * 0.5
            if (a.mode !== 'DRAGGING') {
              a.vx -= imp * nx * (shareA > 0 ? 1 : 0)
              a.vy -= imp * ny * (shareA > 0 ? 1 : 0)
            }
            if (b.mode !== 'DRAGGING') {
              b.vx += imp * nx * (shareB > 0 ? 1 : 0)
              b.vy += imp * ny * (shareB > 0 ? 1 : 0)
            }
            if (a.mode === 'SLING_PAUSE') {
              a.mode = 'SLING_FLY'
              a.pauseElapsed = 0
              a.liftTgt = 0.78
            }
            if (b.mode === 'SLING_PAUSE') {
              b.mode = 'SLING_FLY'
              b.pauseElapsed = 0
              b.liftTgt = 0.78
            }
            if (a.mode === 'DRAGGING' && b.mode === 'RETURNING') {
              b.mode = 'SLING_FLY'
              b.flyElapsed = 0
              b.pauseElapsed = 0
              b.liftTgt = 0.72
            }
            if (b.mode === 'DRAGGING' && a.mode === 'RETURNING') {
              a.mode = 'SLING_FLY'
              a.flyElapsed = 0
              a.pauseElapsed = 0
              a.liftTgt = 0.72
            }
          }
        }
      }
    }

    if (!anyOverlap) break
  }
}

function stepCardSubstep(card, dt) {
  // Lift spring
  const lk = 280
  const lc = 2 * 0.92 * Math.sqrt(lk)
  card.liftVel += (-lk * (card.lift - card.liftTgt) - lc * card.liftVel) * dt
  card.lift = clamp(card.lift + card.liftVel * dt, 0, 1.15)

  if (card.mode === 'DRAGGING') {
    const k = card.dragMode === 'slingshot' ? 420 + card.pullTension * 280 : DRAG_STIFFNESS
    const c = 2 * (card.dragMode === 'slingshot' ? 0.82 : DRAG_DAMPING_RATIO) * Math.sqrt(k)
    card.vx += (-k * (card.x - card.tx) - c * card.vx) * dt
    card.vy += (-k * (card.y - card.ty) - c * card.vy) * dt
    card.x += card.vx * dt
    card.y += card.vy * dt
    if (card.dragMode === 'slingshot') {
      clampCardToActiveRails(card, false)
    }
  } else if (card.mode === 'SLING_FLY') {
    card.flyElapsed += dt
    const drag = Math.exp(-SLING_DRAG_RATE * dt)
    card.vx *= drag
    card.vy *= drag
    const spPre = Math.hypot(card.vx, card.vy)
    if (spPre > 1) {
      const decel = Math.min(spPre, SLING_COULOMB_DECEL * dt)
      const scale = (spPre - decel) / spPre
      card.vx *= scale
      card.vy *= scale
    }

    card.x += card.vx * dt
    card.y += card.vy * dt
    clampCardToActiveRails(card, true)

    const sp = Math.hypot(card.vx, card.vy)
    if ((card.flyElapsed > 0.14 && sp < 48) || card.flyElapsed > 2.2) {
      card.mode = 'SLING_PAUSE'
      card.pauseElapsed = 0
      card.liftTgt = 0.42
    }
  } else if (card.mode === 'SLING_PAUSE') {
    const drag = Math.exp(-8.5 * dt)
    card.vx *= drag
    card.vy *= drag
    card.x += card.vx * dt
    card.y += card.vy * dt
    clampCardToActiveRails(card, true)
    card.pauseElapsed += dt
  } else if (card.mode === 'RETURNING') {
    card.returnElapsed += dt
    const sk = card.dragMode === 'slingshot' ? SLING_RETURN_STIFFNESS : SPLINE_RETURN_STIFFNESS
    const sr = card.dragMode === 'slingshot' ? SLING_RETURN_DAMPING : SPLINE_RETURN_DAMPING
    const sc = 2 * sr * Math.sqrt(sk)
    card.vx += (-sk * card.x - sc * card.vx) * dt
    card.vy += (-sk * card.y - sc * card.vy) * dt
    card.x += card.vx * dt
    card.y += card.vy * dt
    if (card.dragMode === 'slingshot') {
      clampCardToActiveRails(card, false)
    }
    if (Math.hypot(card.x, card.y) < 0.35 && Math.hypot(card.vx, card.vy) < 2.5 && card.lift < 0.04) {
      card.x = 0
      card.y = 0
      card.vx = 0
      card.vy = 0
      card.lift = 0
      card.liftVel = 0
      card.ix = 0
      card.iy = 0
      card.ivx = 0
      card.ivy = 0
      card.mode = 'IDLE'
      return
    }
  }

  // Inner badge parallax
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

function maybeStartSynchronizedTableReturn(ctrl) {
  let hasSlingPause = false
  let minPause = Infinity
  for (const card of ctrl.cards.values()) {
    if (card.dragMode !== 'slingshot' || card.mode === 'IDLE') continue
    if (card.mode === 'DRAGGING' || card.mode === 'SLING_FLY') {
      return
    }
    if (card.mode === 'SLING_PAUSE') {
      hasSlingPause = true
      if (card.pauseElapsed < minPause) minPause = card.pauseElapsed
    }
  }
  if (hasSlingPause && minPause >= 0.24) {
    for (const card of ctrl.cards.values()) {
      if (card.dragMode === 'slingshot' && card.mode === 'SLING_PAUSE') {
        startSmoothReturn(card, 0.16)
      }
    }
  }
}

function renderCard(card) {
  if (card.moverEl) {
    const squeeze =
      card.mode === 'DRAGGING' && card.dragMode === 'slingshot'
        ? 1 - card.pullTension * 0.035
        : 1
    card.moverEl.style.transform =
      squeeze < 0.999
        ? `translate3d(${card.x.toFixed(2)}px, ${card.y.toFixed(2)}px, 0) scale(${squeeze.toFixed(4)})`
        : `translate3d(${card.x.toFixed(2)}px, ${card.y.toFixed(2)}px, 0)`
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
  const tick = now => {
    ctrl.rafId = 0
    if (ctrl.cards.size === 0) {
      ctrl.tableCards.clear()
      syncSpringDataset(ctrl)
      setUnconstrained(ctrl, false)
      return
    }
    const dt = Math.min((now - ctrl.lastTime) / 1000, 0.05)
    ctrl.lastTime = now
    const steps = dt > 0 ? Math.max(1, Math.ceil(dt / MAX_STEP)) : 0
    const sub = steps > 0 ? dt / steps : 0
    const finished = []

    for (let i = 0; i < steps; i += 1) {
      for (const card of ctrl.cards.values()) {
        if (!card.slotEl.isConnected || card.mode === 'IDLE') continue
        stepCardSubstep(card, sub)
      }
      if (ctrl.dragMode === 'slingshot') {
        resolveBilliardCollisions(ctrl, sub)
        maybeStartSynchronizedTableReturn(ctrl)
      }
    }

    for (const card of ctrl.cards.values()) {
      if (!card.slotEl.isConnected) {
        finished.push(card)
        continue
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
      // Re-register returned card as a solid stationary table card while any other ball is still active
      if (ctrl.dragMode === 'slingshot' && ctrl.cards.size > 0 && card.slotEl.isConnected) {
        ctrl.tableCards.set(card.moverEl, {
          els: {
            slot: card.slotEl,
            mover: card.moverEl,
            shadow: card.shadowEl,
            badges: card.badgesEl,
          },
          anchorCX: card.anchorCX,
          anchorCY: card.anchorCY,
          halfW: card.halfW,
          halfH: card.halfH,
        })
      }
    }

    syncSpringDataset(ctrl)

    if (ctrl.cards.size > 0) {
      ctrl.rafId = requestAnimationFrame(tick)
    } else {
      ctrl.tableCards.clear()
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

  const existing = ctrl.cards.get(els.mover)
  if (
    existing &&
    (existing.mode === 'RETURNING' ||
      existing.mode === 'SLING_FLY' ||
      existing.mode === 'SLING_PAUSE')
  ) {
    clearArming(ctrl)
    e.preventDefault()
    regrabCard(ctrl, existing, e.clientX, e.clientY, e.pointerId)
    return
  }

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
    const rawX = e.clientX - card.anchorCX - card.grabOX
    const rawY = e.clientY - card.anchorCY - card.grabOY
    if (card.dragMode === 'slingshot') {
      const felt = applySlingshotPullFeel(card, rawX, rawY)
      card.tx = felt.x
      card.ty = felt.y
    } else {
      card.tx = rawX
      card.ty = rawY
    }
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
  syncSpringDataset(ctrl)

  // Suppress synthetic click emitted right after releasing a dragged card
  ctrl.suppressClickMover = card.moverEl
  ctrl.suppressClickUntil = performance.now() + 300

  if (card.dragMode === 'slingshot') {
    const pulled = Math.hypot(card.x, card.y)
    if (pulled < SLING_MIN_LAUNCH_PULL) {
      card.mode = 'SLING_PAUSE'
      card.pauseElapsed = 0
      card.liftTgt = 0.25
      ensureLoop(ctrl)
      return
    }
    // Non-linear progressive launch power: pulling farther builds real slingshot punch
    const rawDist = Math.max(pulled, Math.hypot(card.rawPullX, card.rawPullY))
    const power = clamp(rawDist / SLING_POWER_REF_DIST, 0, 1.35)
    const speed = clamp(rawDist * (6.2 + 4.4 * power), 240, SLING_MAX_LAUNCH_SPEED)
    card.vx = (-card.x / pulled) * speed
    card.vy = (-card.y / pulled) * speed
    card.pullTension = 0
    card.flyElapsed = 0
    card.pauseElapsed = 0

    updateCardBounds(ctrl, card)
    card.railLeftActive = card.x >= card.tableMinX
    card.railRightActive = card.x <= card.tableMaxX
    card.railTopActive = card.y >= card.tableMinY
    card.railBottomActive = card.y <= card.tableMaxY

    snapshotTableCards(ctrl)
    card.mode = 'SLING_FLY'
    card.liftTgt = 0.82
    ensureLoop(ctrl)
    return
  }

  startSmoothReturn(card, 0.16)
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

export default function useSpringCard(gridRef, enabled = true, dragMode = 'spline') {
  useEffect(() => {
    const el = gridRef.current
    if (!el || !enabled) return

    const ctrl = {
      dragMode: dragMode === 'slingshot' ? 'slingshot' : 'spline',
      cards: new Map(),
      tableCards: new Map(),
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

    const handleDown = e => onPointerDown(ctrl, e)
    const handleMove = e => onPointerMove(ctrl, e)
    const handleUp = e => onFinish(ctrl, e)
    const handleBlur = () => onFinish(ctrl, null)
    const handleClickCapture = e => onClickCapture(ctrl, e)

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
      ctrl.tableCards.clear()
      ctrl.draggingCard = null
      syncSpringDataset(ctrl)
      setUnconstrained(ctrl, false)
      el.removeEventListener('pointerdown', handleDown)
      el.removeEventListener('click', handleClickCapture, true)
      window.removeEventListener('pointermove', handleMove)
      window.removeEventListener('pointerup', handleUp)
      window.removeEventListener('pointercancel', handleUp)
      window.removeEventListener('blur', handleBlur)
    }
  }, [gridRef, enabled, dragMode])
}
