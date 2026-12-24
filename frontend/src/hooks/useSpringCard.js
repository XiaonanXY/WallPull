/**
 * useSpringCard — GPU-only spring-tethered drag & solid-body 2D billiard controller.
 * Supports 'spline' (free drag + smooth spring return) and 'slingshot' (tactile billiard collisions).
 */
import { useEffect } from 'react'
import { clamp } from '../appConfig.js'
import { isThemeRippleActive, syncThemeRippleSpringSlots } from '../utils/themeTransition.js'

const LONG_PRESS_MS = 160
const INTERACTIVE_SELECTOR = 'button, input, a, .fusion-select-wrap, .fusion-fav-wrap'
const SLING_WINDOW_PAD = 10, SLING_TABLE_PAD = 8
const SLING_WALL_REST = 0.84, SLING_BALL_REST = 0.88
const SLING_DRAG_RATE = 1.48, SLING_COULOMB_DECEL = 135
const SLING_MIN_PULL = 14, SLING_REF_DIST = 500, SLING_MAX_SPEED = 4400
const MAX_STEP = 1 / 240, COLLISION_ITERS = 16, CARD_GAP = 8
let nextCardUid = 1

function softLimit(vx, vy, maxR) {
  const len = Math.hypot(vx, vy)
  if (maxR <= 1e-4 || len <= 1e-5) return { x: 0, y: 0 }
  const k = (maxR * Math.tanh(len / maxR)) / len
  return { x: vx * k, y: vy * k }
}

function createCardState(els, dragMode) {
  return {
    uid: nextCardUid++, dragMode, mode: 'DRAGGING', pointerId: null,
    slotEl: els.slot, moverEl: els.mover, shadowEl: els.shadow, badgesEl: els.badges,
    anchorCX: 0, anchorCY: 0, halfW: 110, halfH: 110, grabOX: 0, grabOY: 0,
    x: 0, y: 0, vx: 0, vy: 0, tx: 0, ty: 0, rawPullX: 0, rawPullY: 0, pullTension: 0,
    lift: 0, liftVel: 0, liftTgt: 1, ix: 0, iy: 0, ivx: 0, ivy: 0,
    flyElapsed: 0, pauseElapsed: 0, returnElapsed: 0,
    winMinX: -400, winMaxX: 400, winMinY: -300, winMaxY: 300,
    tableMinX: -400, tableMaxX: 400, tableMinY: -300, tableMaxY: 300,
    railLeftActive: true, railRightActive: true, railTopActive: true, railBottomActive: true,
  }
}

function resolveCardElements(target) {
  if (!(target instanceof Element)) return null
  const mover = target.closest('[data-spring-mover]'), slot = mover?.closest('[data-spring-slot]')
  return mover && slot
    ? { slot, mover, shadow: mover.querySelector('[data-spring-shadow]'), badges: mover.querySelector('[data-spring-badges]') }
    : null
}

function measureCardBox(mover) {
  const visual = mover.querySelector('.fusion-card') || mover
  const r = visual.getBoundingClientRect()
  const w = Math.max(r.width, visual.offsetWidth || 0), h = Math.max(r.height, visual.offsetHeight || 0)
  return { cx: r.left + r.width * 0.5, cy: r.top + r.height * 0.5, halfW: Math.max(36, w * 0.5), halfH: Math.max(36, h * 0.5), width: w, height: h }
}

function resetCardVisuals(card) {
  if (card.moverEl) { card.moverEl.style.transform = 'translate3d(0px, 0px, 0px)'; card.moverEl.classList.remove('is-spring-dragging') }
  if (card.shadowEl) { card.shadowEl.style.opacity = '0'; card.shadowEl.style.transform = 'translate3d(0px, 0px, 0px)' }
  if (card.badgesEl) card.badgesEl.style.transform = 'translate3d(0px, 0px, 0px)'
  card.slotEl?.classList.remove('is-spring-active', 'is-spring-dragging-slot')
  if (isThemeRippleActive()) syncThemeRippleSpringSlots()
}

function updateCardBounds(ctrl, card) {
  const winW = globalThis.innerWidth || 1280, winH = globalThis.innerHeight || 800
  const winMinCX = SLING_WINDOW_PAD + card.halfW, winMaxCX = Math.max(winMinCX, winW - SLING_WINDOW_PAD - card.halfW)
  const winMinCY = SLING_WINDOW_PAD + card.halfH, winMaxCY = Math.max(winMinCY, winH - SLING_WINDOW_PAD - card.halfH)
  card.winMinX = winMinCX - card.anchorCX; card.winMaxX = winMaxCX - card.anchorCX
  card.winMinY = winMinCY - card.anchorCY; card.winMaxY = winMaxCY - card.anchorCY

  const stage = (ctrl.stageEl = ctrl.stageEl || ctrl.gridEl.closest('.fusion-stage'))
  const rect = stage?.getBoundingClientRect()
  const table = rect
    ? { left: Math.max(SLING_WINDOW_PAD, rect.left + SLING_TABLE_PAD), right: Math.min(winW - SLING_WINDOW_PAD, rect.right - SLING_TABLE_PAD), top: Math.max(SLING_WINDOW_PAD, rect.top + SLING_TABLE_PAD), bottom: Math.min(winH - SLING_WINDOW_PAD, rect.bottom - SLING_TABLE_PAD) }
    : { left: SLING_WINDOW_PAD, right: winW - SLING_WINDOW_PAD, top: 56, bottom: winH - 56 }
  card.tableMinX = Math.min(table.left + card.halfW, card.anchorCX) - card.anchorCX
  card.tableMaxX = Math.max(table.right - card.halfW, card.anchorCX) - card.anchorCX
  card.tableMinY = Math.min(table.top + card.halfH, card.anchorCY) - card.anchorCY
  card.tableMaxY = Math.max(table.bottom - card.halfH, card.anchorCY) - card.anchorCY
}

function getEffectiveBounds(card) {
  const t = card.mode === 'SLING_FLY' || card.mode === 'SLING_PAUSE' || (card.mode === 'RETURNING' && card.dragMode === 'slingshot')
  return {
    minX: t && card.railLeftActive ? card.tableMinX : card.winMinX,
    maxX: t && card.railRightActive ? card.tableMaxX : card.winMaxX,
    minY: t && card.railTopActive ? card.tableMinY : card.winMinY,
    maxY: t && card.railBottomActive ? card.tableMaxY : card.winMaxY,
  }
}

function applySlingshotPullFeel(card, rawX, rawY) {
  const cx = clamp(rawX, card.winMinX, card.winMaxX), cy = clamp(rawY, card.winMinY, card.winMaxY)
  card.rawPullX = cx; card.rawPullY = cy
  const dist = Math.hypot(cx, cy)
  if (dist <= 1e-4) { card.pullTension = 0; return { x: 0, y: 0 } }
  const tension = (card.pullTension = Math.tanh(dist / SLING_REF_DIST))
  const factor = 0.94 - 0.16 * tension
  return { x: clamp(cx * factor, card.winMinX, card.winMaxX), y: clamp(cy * factor, card.winMinY, card.winMaxY) }
}

function snapshotTableCards(ctrl) {
  const table = new Map()
  for (const mover of ctrl.gridEl.querySelectorAll('[data-spring-mover]')) {
    if (ctrl.cards.has(mover)) continue
    const els = resolveCardElements(mover)
    const box = els && measureCardBox(mover)
    if (box && box.width >= 20 && box.height >= 20) table.set(mover, { els, anchorCX: box.cx, anchorCY: box.cy, halfW: box.halfW, halfH: box.halfH })
  }
  ctrl.tableCards = table
}

function promoteStationaryCard(ctrl, entry) {
  const card = createCardState(entry.els, 'slingshot')
  Object.assign(card, { mode: 'SLING_FLY', anchorCX: entry.anchorCX, anchorCY: entry.anchorCY, halfW: entry.halfW, halfH: entry.halfH, lift: 0.25, liftTgt: 0.72 })
  updateCardBounds(ctrl, card)
  card.slotEl.classList.add('is-spring-active')
  ctrl.cards.set(card.moverEl, card); ctrl.tableCards.delete(card.moverEl)
  if (isThemeRippleActive()) syncThemeRippleSpringSlots()
  return card
}

function syncSpringDataset(ctrl) {
  const ds = document.documentElement.dataset
  if (ctrl.draggingCard) ds.wpSpringDragging = '1'; else delete ds.wpSpringDragging
  if (ctrl.cards.size > 0) ds.wpSpringActive = '1'; else delete ds.wpSpringActive
}

function setUnconstrained(ctrl, active) {
  if (ctrl.unconstrained === active) return
  ctrl.unconstrained = active
  const stage = (ctrl.stageEl = ctrl.stageEl || ctrl.gridEl.closest('.fusion-stage'))
  const appShell = (ctrl.appShell = ctrl.appShell || ctrl.gridEl.closest('.app-shell'))
  if (active) {
    ctrl.savedScrollTop = stage && stage.scrollTop > 0 ? stage.scrollTop : 0
    if (ctrl.savedScrollTop > 0) ctrl.gridEl.style.marginTop = `${-ctrl.savedScrollTop}px`
    appShell?.classList.add('spring-card-active')
  } else {
    appShell?.classList.remove('spring-card-active')
    if (ctrl.savedScrollTop > 0) {
      ctrl.gridEl.style.marginTop = ''
      if (stage) stage.scrollTop = ctrl.savedScrollTop
      ctrl.savedScrollTop = 0
    }
    ctrl.gridEl.querySelectorAll('.is-spring-active, .is-spring-dragging-slot').forEach(el => el.classList.remove('is-spring-active', 'is-spring-dragging-slot'))
  }
}

function clearArming(ctrl) { if (ctrl.arming) { clearTimeout(ctrl.arming.timer); ctrl.arming = null } }

function startSmoothReturn(card, velocityKeep = 0.14) {
  card.vx *= velocityKeep; card.vy *= velocityKeep
  const speed = Math.hypot(card.vx, card.vy)
  if (speed > 380) { const s = 380 / speed; card.vx *= s; card.vy *= s }
  card.pullTension = 0; card.returnElapsed = 0; card.mode = 'RETURNING'; card.liftTgt = 0
}

function activateDraggedCard(ctrl, card, rawX, rawY, pointerId) {
  if (card.dragMode === 'slingshot') {
    const felt = applySlingshotPullFeel(card, rawX, rawY)
    card.tx = felt.x; card.ty = felt.y
    snapshotTableCards(ctrl)
  } else { card.tx = rawX; card.ty = rawY }
  card.pointerId = pointerId; card.mode = 'DRAGGING'; card.liftTgt = 1
  card.slotEl.classList.add('is-spring-active', 'is-spring-dragging-slot')
  card.moverEl.classList.add('is-spring-dragging')
  if (document.activeElement && card.moverEl.contains(document.activeElement)) document.activeElement.blur?.()
  if (pointerId != null) try { card.moverEl.setPointerCapture(pointerId) } catch { /* ignore */ }
  ctrl.draggingCard = card
  syncSpringDataset(ctrl); ensureLoop(ctrl)
  if (isThemeRippleActive()) syncThemeRippleSpringSlots()
}

function startNewDrag(ctrl, els, grabX, grabY, curX, curY, pointerId) {
  setUnconstrained(ctrl, true)
  const card = createCardState(els, ctrl.dragMode)
  const box = measureCardBox(card.moverEl)
  Object.assign(card, { anchorCX: box.cx, anchorCY: box.cy, halfW: box.halfW, halfH: box.halfH, grabOX: grabX - box.cx, grabOY: grabY - box.cy })
  updateCardBounds(ctrl, card)
  ctrl.cards.set(card.moverEl, card); ctrl.tableCards.delete(card.moverEl)
  activateDraggedCard(ctrl, card, curX - card.anchorCX - card.grabOX, curY - card.anchorCY - card.grabOY, pointerId)
}

function regrabCard(ctrl, card, clientX, clientY, pointerId) {
  card.dragMode = ctrl.dragMode
  card.grabOX = clientX - (card.anchorCX + card.x)
  card.grabOY = clientY - (card.anchorCY + card.y)
  updateCardBounds(ctrl, card)
  activateDraggedCard(ctrl, card, clientX - card.anchorCX - card.grabOX, clientY - card.anchorCY - card.grabOY, pointerId)
}

function computeOverlap(ax, ay, aHalfW, aHalfH, bx, by, bHalfW, bHalfH, pad = 0) {
  const dx = bx - ax, dy = by - ay, ox = aHalfW + bHalfW + pad - Math.abs(dx), oy = aHalfH + bHalfH + pad - Math.abs(dy)
  return ox > 0 && oy > 0 ? { dx, dy, ox, oy } : null
}

function clampCardToActiveRails(card, bounce = true) {
  const b = getEffectiveBounds(card), rest = bounce ? SLING_WALL_REST : 0
  if (card.x < b.minX) { card.x = b.minX; if (card.vx < 0) card.vx = Math.abs(card.vx) * rest }
  else if (card.x > b.maxX) { card.x = b.maxX; if (card.vx > 0) card.vx = -Math.abs(card.vx) * rest }
  if (card.y < b.minY) { card.y = b.minY; if (card.vy < 0) card.vy = Math.abs(card.vy) * rest }
  else if (card.y > b.maxY) { card.y = b.maxY; if (card.vy > 0) card.vy = -Math.abs(card.vy) * rest }
  if (card.mode === 'SLING_FLY' || card.mode === 'SLING_PAUSE' || (card.mode === 'RETURNING' && card.dragMode === 'slingshot')) {
    if (!card.railLeftActive && card.x >= card.tableMinX) card.railLeftActive = true
    if (!card.railRightActive && card.x <= card.tableMaxX) card.railRightActive = true
    if (!card.railTopActive && card.y >= card.tableMinY) card.railTopActive = true
    if (!card.railBottomActive && card.y <= card.tableMaxY) card.railBottomActive = true
  }
}

function isPinnedAgainstRail(card, dirX, dirY) {
  const b = getEffectiveBounds(card)
  return (dirX < 0 && card.x <= b.minX + 0.5) || (dirX > 0 && card.x >= b.maxX - 0.5) || (dirY < 0 && card.y <= b.minY + 0.5) || (dirY > 0 && card.y >= b.maxY - 0.5)
}

function resolveBilliardCollisions(ctrl, subDt) {
  const balls = []
  for (const card of ctrl.cards.values()) if (card.slotEl.isConnected && card.mode !== 'IDLE' && card.dragMode === 'slingshot') balls.push(card)
  if (!balls.length) return

  for (let iter = 0; iter < COLLISION_ITERS; iter += 1) {
    if (ctrl.tableCards.size > 0) {
      const toPromote = []
      for (const card of balls) {
        const ax = card.anchorCX + card.x, ay = card.anchorCY + card.y
        for (const entry of ctrl.tableCards.values()) {
          if (computeOverlap(ax, ay, card.halfW, card.halfH, entry.anchorCX, entry.anchorCY, entry.halfW, entry.halfH, CARD_GAP)) toPromote.push(entry)
        }
      }
      for (const entry of toPromote) if (ctrl.tableCards.has(entry.els.mover)) balls.push(promoteStationaryCard(ctrl, entry))
    }
    if (balls.length < 2) break

    let anyOverlap = false
    const rev = iter % 2 === 1
    for (let i = 0; i < balls.length; i += 1) {
      const a = balls[rev ? balls.length - 1 - i : i]
      for (let j = i + 1; j < balls.length; j += 1) {
        const b = balls[rev ? balls.length - 1 - j : j]
        const ov = computeOverlap(a.anchorCX + a.x, a.anchorCY + a.y, a.halfW, a.halfH, b.anchorCX + b.x, b.anchorCY + b.y, b.halfW, b.halfH, CARD_GAP)
        if (!ov) continue
        anyOverlap = true

        const mtvX = ov.ox < ov.oy ? (ov.dx >= 0 ? 1 : -1) : 0
        const mtvY = ov.ox < ov.oy ? 0 : (ov.dy >= 0 ? 1 : -1)
        const pen = Math.min(ov.ox, ov.oy) + 0.25
        const aBlk = isPinnedAgainstRail(a, -mtvX, -mtvY), bBlk = isPinnedAgainstRail(b, mtvX, mtvY)
        const shareA = aBlk && !bBlk ? 0 : bBlk && !aBlk ? 1 : a.mode === 'DRAGGING' && b.mode !== 'DRAGGING' ? 0.15 : b.mode === 'DRAGGING' && a.mode !== 'DRAGGING' ? 0.85 : 0.5
        const shareB = 1 - shareA

        a.x -= mtvX * pen * shareA; a.y -= mtvY * pen * shareA
        b.x += mtvX * pen * shareB; b.y += mtvY * pen * shareB
        clampCardToActiveRails(a, a.mode === 'SLING_FLY' || a.mode === 'SLING_PAUSE')
        clampCardToActiveRails(b, b.mode === 'SLING_FLY' || b.mode === 'SLING_PAUSE')

        if (a.mode === 'DRAGGING' && shareA > 0) { const vn = a.vx * mtvX + a.vy * mtvY; if (vn > 0) { a.vx -= vn * mtvX; a.vy -= vn * mtvY } }
        if (b.mode === 'DRAGGING' && shareB > 0) { const vn = b.vx * mtvX + b.vy * mtvY; if (vn < 0) { b.vx -= vn * mtvX; b.vy -= vn * mtvY } }

        if (iter === 0) {
          const dist = Math.hypot(ov.dx, ov.dy) || 1
          const bx = mtvX * 0.65 + (ov.dx / dist) * 0.35, by = mtvY * 0.65 + (ov.dy / dist) * 0.35
          const nLen = Math.hypot(bx, by) || 1, nx = bx / nLen, ny = by / nLen
          if (a.mode === 'RETURNING' && b.mode === 'RETURNING') {
            const steer = 460 * subDt * (a.uid < b.uid ? 1 : -1)
            a.vx += -ny * steer; a.vy += nx * steer; b.vx -= -ny * steer; b.vy -= nx * steer
          }
          const vn = (b.vx - a.vx) * nx + (b.vy - a.vy) * ny
          if (vn < 0) {
            const rest = a.mode === 'RETURNING' || b.mode === 'RETURNING' ? 0.22 : a.mode === 'DRAGGING' || b.mode === 'DRAGGING' ? 0.45 : SLING_BALL_REST
            const imp = -(1 + rest) * vn * 0.5
            if (a.mode !== 'DRAGGING' && shareA > 0) { a.vx -= imp * nx; a.vy -= imp * ny }
            if (b.mode !== 'DRAGGING' && shareB > 0) { b.vx += imp * nx; b.vy += imp * ny }
            for (const [self, other] of [[a, b], [b, a]]) {
              if (self.mode === 'SLING_PAUSE') { self.mode = 'SLING_FLY'; self.pauseElapsed = 0; self.liftTgt = 0.78 }
              else if (other.mode === 'DRAGGING' && self.mode === 'RETURNING') { self.mode = 'SLING_FLY'; self.flyElapsed = self.pauseElapsed = 0; self.liftTgt = 0.72 }
            }
          }
        }
      }
    }
    if (!anyOverlap) break
  }
}

function stepCardSubstep(card, dt) {
  card.liftVel += (-280 * (card.lift - card.liftTgt) - 2 * 0.92 * Math.sqrt(280) * card.liftVel) * dt
  card.lift = clamp(card.lift + card.liftVel * dt, 0, 1.15)

  if (card.mode === 'DRAGGING') {
    const k = card.dragMode === 'slingshot' ? 420 + card.pullTension * 280 : 480
    const c = 2 * (card.dragMode === 'slingshot' ? 0.82 : 0.68) * Math.sqrt(k)
    card.vx += (-k * (card.x - card.tx) - c * card.vx) * dt; card.vy += (-k * (card.y - card.ty) - c * card.vy) * dt
    card.x += card.vx * dt; card.y += card.vy * dt
    if (card.dragMode === 'slingshot') clampCardToActiveRails(card, false)
  } else if (card.mode === 'SLING_FLY') {
    card.flyElapsed += dt
    const drag = Math.exp(-SLING_DRAG_RATE * dt)
    card.vx *= drag; card.vy *= drag
    const spPre = Math.hypot(card.vx, card.vy)
    if (spPre > 1) { const s = (spPre - Math.min(spPre, SLING_COULOMB_DECEL * dt)) / spPre; card.vx *= s; card.vy *= s }
    card.x += card.vx * dt; card.y += card.vy * dt
    clampCardToActiveRails(card, true)
    if ((card.flyElapsed > 0.14 && Math.hypot(card.vx, card.vy) < 48) || card.flyElapsed > 2.2) {
      card.mode = 'SLING_PAUSE'; card.pauseElapsed = 0; card.liftTgt = 0.42
    }
  } else if (card.mode === 'SLING_PAUSE') {
    const drag = Math.exp(-8.5 * dt)
    card.vx *= drag; card.vy *= drag; card.x += card.vx * dt; card.y += card.vy * dt
    clampCardToActiveRails(card, true)
    card.pauseElapsed += dt
  } else if (card.mode === 'RETURNING') {
    card.returnElapsed += dt
    const sk = card.dragMode === 'slingshot' ? 66 : 76, sc = 2 * 0.9 * Math.sqrt(sk)
    card.vx += (-sk * card.x - sc * card.vx) * dt; card.vy += (-sk * card.y - sc * card.vy) * dt
    card.x += card.vx * dt; card.y += card.vy * dt
    if (card.dragMode === 'slingshot') clampCardToActiveRails(card, false)
    if (Math.hypot(card.x, card.y) < 1.2 && Math.hypot(card.vx, card.vy) < 12 && card.lift < 0.08) {
      card.x = card.y = card.vx = card.vy = card.lift = card.liftVel = card.ix = card.iy = card.ivx = card.ivy = 0
      card.mode = 'IDLE'; return
    }
  }

  const tgt = softLimit(-0.0068 * card.vx, -0.0068 * card.vy, 4.675)
  const ic = 2 * 0.55 * Math.sqrt(420)
  card.ivx += (-420 * (card.ix - tgt.x) - ic * card.ivx) * dt; card.ivy += (-420 * (card.iy - tgt.y) - ic * card.ivy) * dt
  card.ix += card.ivx * dt; card.iy += card.ivy * dt
}

function maybeStartSynchronizedTableReturn(ctrl) {
  let hasSlingPause = false, minPause = Infinity
  for (const card of ctrl.cards.values()) {
    if (card.dragMode !== 'slingshot' || card.mode === 'IDLE') continue
    if (card.mode === 'DRAGGING' || card.mode === 'SLING_FLY') return
    if (card.mode === 'SLING_PAUSE') { hasSlingPause = true; if (card.pauseElapsed < minPause) minPause = card.pauseElapsed }
  }
  if (hasSlingPause && minPause >= 0.24) {
    for (const card of ctrl.cards.values()) if (card.dragMode === 'slingshot' && card.mode === 'SLING_PAUSE') startSmoothReturn(card, 0.16)
  }
}

function renderCard(card) {
  if (card.moverEl) {
    const sq = card.mode === 'DRAGGING' && card.dragMode === 'slingshot' ? 1 - card.pullTension * 0.035 : 1
    card.moverEl.style.transform = sq < 0.999 ? `translate3d(${card.x.toFixed(2)}px, ${card.y.toFixed(2)}px, 0) scale(${sq.toFixed(4)})` : `translate3d(${card.x.toFixed(2)}px, ${card.y.toFixed(2)}px, 0)`
  }
  if (card.shadowEl) {
    card.shadowEl.style.opacity = clamp(card.lift, 0, 1).toFixed(3)
    card.shadowEl.style.transform = `translate3d(0px, ${(card.lift * 16).toFixed(2)}px, 0)`
  }
  if (card.badgesEl) card.badgesEl.style.transform = `translate3d(${card.ix.toFixed(2)}px, ${card.iy.toFixed(2)}px, 0)`
}

function ensureLoop(ctrl) {
  if (ctrl.rafId) return
  ctrl.lastTime = performance.now()
  const tick = now => {
    ctrl.rafId = 0
    if (ctrl.cards.size === 0) { ctrl.tableCards.clear(); syncSpringDataset(ctrl); setUnconstrained(ctrl, false); return }
    const dt = Math.min((now - ctrl.lastTime) / 1000, 0.05)
    ctrl.lastTime = now
    const steps = dt > 0 ? Math.max(1, Math.min(6, Math.ceil(dt / MAX_STEP))) : 0
    const sub = steps > 0 ? dt / steps : 0
    for (let i = 0; i < steps; i += 1) {
      for (const card of ctrl.cards.values()) if (card.slotEl.isConnected && card.mode !== 'IDLE') stepCardSubstep(card, sub)
      if (ctrl.dragMode === 'slingshot') { resolveBilliardCollisions(ctrl, sub); maybeStartSynchronizedTableReturn(ctrl) }
    }
    const finished = []
    for (const card of ctrl.cards.values()) {
      if (!card.slotEl.isConnected) finished.push(card)
      else if (card.mode === 'IDLE') { resetCardVisuals(card); finished.push(card) }
      else renderCard(card)
    }
    for (const card of finished) {
      ctrl.cards.delete(card.moverEl)
      if (ctrl.draggingCard === card) ctrl.draggingCard = null
      if (ctrl.dragMode === 'slingshot' && ctrl.cards.size > 0 && card.slotEl.isConnected) {
        ctrl.tableCards.set(card.moverEl, { els: { slot: card.slotEl, mover: card.moverEl, shadow: card.shadowEl, badges: card.badgesEl }, anchorCX: card.anchorCX, anchorCY: card.anchorCY, halfW: card.halfW, halfH: card.halfH })
      }
    }
    syncSpringDataset(ctrl)
    if (ctrl.cards.size > 0) ctrl.rafId = requestAnimationFrame(tick)
    else { ctrl.tableCards.clear(); setUnconstrained(ctrl, false) }
  }
  ctrl.rafId = requestAnimationFrame(tick)
}

function onPointerDown(ctrl, e) {
  if (e.button !== 0 || (e.target instanceof Element && e.target.closest(INTERACTIVE_SELECTOR))) return
  const els = resolveCardElements(e.target)
  if (!els) return
  const existing = ctrl.cards.get(els.mover)
  if (existing && (existing.mode === 'RETURNING' || existing.mode === 'SLING_FLY' || existing.mode === 'SLING_PAUSE')) {
    clearArming(ctrl); e.preventDefault(); regrabCard(ctrl, existing, e.clientX, e.clientY, e.pointerId); return
  }
  if (ctrl.draggingCard) return
  clearArming(ctrl)
  const arm = { els, pointerId: e.pointerId, startCX: e.clientX, startCY: e.clientY, latestCX: e.clientX, latestCY: e.clientY, timer: 0 }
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
    arm.latestCX = e.clientX; arm.latestCY = e.clientY
    if (Math.hypot(e.clientX - arm.startCX, e.clientY - arm.startCY) >= 8) {
      clearArming(ctrl); startNewDrag(ctrl, arm.els, arm.startCX, arm.startCY, e.clientX, e.clientY, e.pointerId)
    }
    return
  }
  const card = ctrl.draggingCard
  if (card && card.mode === 'DRAGGING' && e.pointerId === card.pointerId) {
    const rawX = e.clientX - card.anchorCX - card.grabOX, rawY = e.clientY - card.anchorCY - card.grabOY
    if (card.dragMode === 'slingshot') { const felt = applySlingshotPullFeel(card, rawX, rawY); card.tx = felt.x; card.ty = felt.y }
    else { card.tx = rawX; card.ty = rawY }
  }
}

function onFinish(ctrl, e) {
  if (ctrl.arming && (!e || e.pointerId === undefined || e.pointerId === ctrl.arming.pointerId)) clearArming(ctrl)
  const card = ctrl.draggingCard
  if (!card || card.mode !== 'DRAGGING') return
  if (e && card.pointerId !== null && e.pointerId !== undefined && e.pointerId !== card.pointerId) return
  if (card.pointerId !== null) try { card.moverEl.releasePointerCapture(card.pointerId) } catch { /* ignore */ }
  card.pointerId = null; ctrl.draggingCard = null
  card.moverEl.classList.remove('is-spring-dragging'); card.slotEl.classList.remove('is-spring-dragging-slot')
  syncSpringDataset(ctrl)
  ctrl.suppressClickMover = card.moverEl; ctrl.suppressClickUntil = performance.now() + 300

  if (card.dragMode === 'slingshot') {
    const pulled = Math.hypot(card.x, card.y)
    if (pulled < SLING_MIN_PULL) { card.mode = 'SLING_PAUSE'; card.pauseElapsed = 0; card.liftTgt = 0.25; ensureLoop(ctrl); return }
    const rawDist = Math.max(pulled, Math.hypot(card.rawPullX, card.rawPullY))
    const speed = clamp(rawDist * (6.2 + 4.4 * clamp(rawDist / SLING_REF_DIST, 0, 1.35)), 240, SLING_MAX_SPEED)
    card.vx = (-card.x / pulled) * speed; card.vy = (-card.y / pulled) * speed
    card.pullTension = card.flyElapsed = card.pauseElapsed = 0
    updateCardBounds(ctrl, card)
    card.railLeftActive = card.x >= card.tableMinX; card.railRightActive = card.x <= card.tableMaxX
    card.railTopActive = card.y >= card.tableMinY; card.railBottomActive = card.y <= card.tableMaxY
    snapshotTableCards(ctrl)
    card.mode = 'SLING_FLY'; card.liftTgt = 0.82
    ensureLoop(ctrl); return
  }
  startSmoothReturn(card, 0.16); ensureLoop(ctrl)
}

function onClickCapture(ctrl, e) {
  if (!ctrl.suppressClickMover) return
  if (performance.now() > ctrl.suppressClickUntil) { ctrl.suppressClickMover = null; return }
  if (e.target instanceof Node && ctrl.suppressClickMover.contains(e.target)) { e.preventDefault(); e.stopPropagation(); ctrl.suppressClickMover = null }
}

export default function useSpringCard(gridRef, enabled = true, dragMode = 'spline') {
  useEffect(() => {
    const el = gridRef.current
    if (!el || !enabled) return undefined
    const ctrl = {
      dragMode: dragMode === 'slingshot' ? 'slingshot' : 'spline',
      cards: new Map(), tableCards: new Map(), arming: null, draggingCard: null, rafId: 0, lastTime: 0,
      gridEl: el, stageEl: null, appShell: null, savedScrollTop: 0, unconstrained: false, suppressClickMover: null, suppressClickUntil: 0,
    }
    const handleDown = e => onPointerDown(ctrl, e), handleClick = e => onClickCapture(ctrl, e)
    const wListeners = [['pointermove', e => onPointerMove(ctrl, e), { passive: true }], ['pointerup', e => onFinish(ctrl, e), false], ['pointercancel', e => onFinish(ctrl, e), false], ['blur', () => onFinish(ctrl, null), false]]
    el.addEventListener('pointerdown', handleDown); el.addEventListener('click', handleClick, true)
    wListeners.forEach(([ev, fn, opts]) => window.addEventListener(ev, fn, opts))
    return () => {
      clearArming(ctrl)
      if (ctrl.rafId) cancelAnimationFrame(ctrl.rafId)
      for (const card of ctrl.cards.values()) resetCardVisuals(card)
      ctrl.cards.clear(); ctrl.tableCards.clear(); ctrl.draggingCard = null
      syncSpringDataset(ctrl); setUnconstrained(ctrl, false)
      el.removeEventListener('pointerdown', handleDown); el.removeEventListener('click', handleClick, true)
      wListeners.forEach(([ev, fn]) => window.removeEventListener(ev, fn))
    }
  }, [gridRef, enabled, dragMode])
}
