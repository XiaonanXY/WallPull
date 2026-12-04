import { useCallback, useEffect, useRef, useState } from 'react'
import { createPortal } from 'react-dom'
import { useReducedMotion } from 'motion/react'
import { getMediaFormatTone } from '../../appConfig.js'
import useIsDarkTheme from '../../hooks/useIsDarkTheme.js'

const BAYER_4X4 = [
  [0, 8 / 16, 2 / 16, 10 / 16],
  [12 / 16, 4 / 16, 14 / 16, 6 / 16],
  [3 / 16, 11 / 16, 1 / 16, 9 / 16],
  [15 / 16, 7 / 16, 13 / 16, 5 / 16],
]

const PIXEL_FONT_3X5 = {
  M: ['101', '111', '111', '101', '101'], P: ['111', '101', '111', '100', '100'],
  '4': ['101', '101', '111', '001', '001'], V: ['101', '101', '101', '101', '010'],
  O: ['111', '101', '101', '101', '111'], J: ['001', '001', '001', '101', '111'],
  G: ['111', '100', '101', '101', '111'], N: ['111', '101', '101', '101', '101'],
  D: ['110', '101', '101', '101', '110'], F: ['111', '100', '110', '100', '100'],
  Z: ['111', '001', '010', '100', '111'], I: ['111', '010', '010', '010', '111'],
  A: ['010', '101', '111', '101', '101'], C: ['111', '100', '100', '100', '111'],
  E: ['111', '100', '110', '100', '111'], H: ['101', '101', '111', '101', '101'],
  K: ['101', '101', '110', '101', '101'], L: ['100', '100', '100', '100', '111'],
  R: ['110', '101', '110', '101', '101'], S: ['111', '100', '111', '001', '111'],
  T: ['111', '010', '010', '010', '010'], U: ['101', '101', '101', '101', '111'],
  W: ['101', '101', '111', '111', '101'], X: ['101', '101', '010', '101', '101'],
  Y: ['101', '101', '010', '010', '010'], B: ['110', '101', '110', '101', '110'],
  Q: ['111', '101', '101', '111', '001'], '0': ['111', '101', '101', '101', '111'],
  '1': ['010', '110', '010', '010', '111'], '2': ['111', '001', '111', '100', '111'],
  '3': ['111', '001', '111', '001', '111'], '5': ['111', '100', '111', '001', '111'],
  '6': ['111', '100', '111', '101', '111'], '7': ['111', '001', '010', '010', '010'],
  '8': ['111', '101', '111', '101', '111'], '9': ['111', '101', '111', '001', '111'],
}

// Track real viewport pointer globally so particle streams erupt from the exact cursor tip
// the very millisecond any task starts, even when the cursor is outside the modal/card.
const GLOBAL_POINTER = { x: 0, y: 0, hasMoved: false }
let globalPointerAttached = false

function ensureGlobalPointerTracking() {
  if (globalPointerAttached || typeof window === 'undefined') return
  globalPointerAttached = true
  window.addEventListener(
    'pointermove',
    e => {
      GLOBAL_POINTER.x = e.clientX
      GLOBAL_POINTER.y = e.clientY
      GLOBAL_POINTER.hasMoved = true
    },
    { passive: true },
  )
}

ensureGlobalPointerTracking()

function getExtPalette(ext) {
  const tone = getMediaFormatTone(ext)
  if (tone.group === 'image') return { top: '#7cc4ff', main: '#4f9cf9', deep: '#2b6cd4', glow: 'rgba(79, 156, 249, 0.52)' }
  if (tone.group === 'audio') return { top: '#ff8ea1', main: '#ea526f', deep: '#c83a56', glow: 'rgba(234, 82, 111, 0.52)' }
  if (tone.group === 'package') return { top: '#ffd27d', main: '#f0a830', deep: '#cc881c', glow: 'rgba(240, 168, 48, 0.52)' }
  return { top: '#bc88ff', main: '#9e69e8', deep: '#7a44cc', glow: 'rgba(158, 105, 232, 0.54)' }
}

function buildDocumentCells(extRaw, isDark) {
  const ext = String(extRaw || 'PKG').toUpperCase().replace(/[^A-Z0-9]/g, '').slice(0, 3).padEnd(3, ' ')
  const palette = getExtPalette(ext)
  const cells = []
  const COLS = 13
  const ROWS = 16
  const textSet = new Set()
  const charStarts = [1, 5, 9]
  for (let i = 0; i < 3; i++) {
    const glyph = PIXEL_FONT_3X5[ext[i]]
    if (!glyph) continue
    for (let gr = 0; gr < 5; gr++) {
      for (let gc = 0; gc < 3; gc++) {
        if (glyph[gr][gc] === '1') textSet.add(`${10 + gr},${charStarts[i] + gc}`)
      }
    }
  }
  for (let r = 0; r < ROWS; r++) {
    for (let c = 0; c < COLS; c++) {
      if ((r === 0 && c >= 10) || (r === 1 && c >= 11) || (r === 2 && c >= 12)) continue
      let color = isDark ? '#e4e4e7' : '#d2d2dc'
      if (r <= 8) {
        const foldOuter = (r === 0 && c === 9) || (r === 1 && c === 10) || (r === 2 && c === 11) || (r === 3 && c === 12)
        const foldInner = (r === 1 && c === 9) || (r === 2 && (c === 9 || c === 10)) || (r === 3 && (c === 9 || c === 10 || c === 11))
        if (foldOuter) color = isDark ? '#6e6e75' : '#63636e'
        else if (foldInner) color = isDark ? '#8a8a93' : '#8e8e9b'
        else if (r === 7) color = isDark ? '#888890' : '#9696a3'
        else if (r === 8) color = isDark ? '#d6d6dc' : '#bebec9'
        else if (r === 0 || c === 0) color = isDark ? '#efefef' : '#e0e0e9'
        else if (r % 2 === 1 && c >= 1 && c <= 8) color = isDark ? '#dadadf' : '#c6c6d2'
        else color = isDark ? '#e5e5ea' : '#d5d5e0'
      } else {
        if (textSet.has(`${r},${c}`)) color = '#ffffff'
        else if (r === 9) color = palette.top
        else if (r === 15) color = palette.deep
        else color = palette.main
      }
      const hash = ((r * 37 + c * 17) % 13) / 13
      cells.push({ row: r, col: c, color, order: r / ROWS + hash * 0.085 })
    }
  }
  cells.sort((a, b) => a.order - b.order)
  return cells
}

const CHECK_BADGE_CELLS = (() => {
  const mask = ['..GGG..', '.GGGGG.', 'GGGGGGG', 'GGGGGGG', 'GGGGGGG', '.GGGGG.', '..GGG..']
  const check = new Set(['3,1', '4,2', '5,3', '4,4', '3,5', '2,5'])
  const out = []
  for (let r = 0; r < 7; r++) {
    for (let c = 0; c < 7; c++) {
      if (mask[r][c] === '.') continue
      const isEdge = r === 0 || r === 6 || c === 0 || c === 6
      out.push({
        row: r,
        col: c,
        color: check.has(`${r},${c}`) ? '#ffffff' : isEdge ? '#28c958' : '#45ef74',
        order: BAYER_4X4[r & 3][c & 3],
      })
    }
  }
  return out
})()

const DOTTED_X_COORDS = [
  [0, 0], [4, 0], [1, 1], [3, 1], [2, 2], [1, 3], [3, 3], [0, 4], [4, 4],
]

/**
 * Compact 13x16 Pixel-Art Document Icon with live Bezier particle assembly
 * driven directly by real transfer/task progress (0..100). Sleeps at 0 FPS when settled.
 */
export function ParticleDocBadge({ ext = 'MP4', progress = 0, done = false, size = 38, className = '' }) {
  const isDark = useIsDarkTheme()
  const reduced = useReducedMotion()
  const canvasRef = useRef(null)
  const rafRef = useRef(0)
  const cellsRef = useRef([])
  const flyingRef = useRef([])
  const spawnedCountRef = useRef(0)
  const progressRef = useRef(0)
  const doneRef = useRef(done)
  const doneTsRef = useRef(0)

  const W = Math.round(size * 1.15)
  const H = Math.round(size * 1.25)
  const CELL = size / 19.5
  const GAP = Math.max(0.4, CELL * 0.28)
  const STRIDE = CELL + GAP
  const OX = (W - 13 * STRIDE) / 2
  const OY = (H - 16 * STRIDE) / 2

  const draw = useCallback(now => {
    const canvas = canvasRef.current
    if (!canvas) return false
    const ctx = canvas.getContext('2d')
    if (!ctx) return false
    const dpr = globalThis.devicePixelRatio || 1
    const pw = Math.max(1, Math.round(W * dpr))
    const ph = Math.max(1, Math.round(H * dpr))
    if (canvas.width !== pw || canvas.height !== ph) {
      canvas.width = pw
      canvas.height = ph
    }
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0)
    ctx.clearRect(0, 0, W, H)

    const cells = cellsRef.current
    const frac = Math.max(0.06, Math.min(1, progressRef.current / 100))
    const targetCount = doneRef.current ? cells.length : Math.floor(frac * cells.length)

    if (!reduced && targetCount > spawnedCountRef.current) {
      const spawnCap = Math.min(targetCount, spawnedCountRef.current + 14)
      for (let i = spawnedCountRef.current; i < spawnCap; i++) {
        const cell = cells[i]
        const tx = OX + cell.col * STRIDE
        const ty = OY + cell.row * STRIDE
        const sx = W + 4
        const sy = H * (0.25 + Math.random() * 0.5)
        flyingRef.current.push({
          sx, sy,
          cx: (sx + tx) * 0.5 + (Math.random() - 0.5) * 14,
          cy: (sy + ty) * 0.5 + (Math.random() - 0.5) * 16,
          tx, ty,
          birth: now,
          dur: 220 + Math.random() * 140,
          color: cell.color,
          idx: i,
        })
      }
      spawnedCountRef.current = spawnCap
    } else if (reduced || targetCount < spawnedCountRef.current) {
      spawnedCountRef.current = targetCount
      flyingRef.current = []
    }

    const inFlightSet = new Set()
    const nextFlying = []
    for (let i = 0; i < flyingRef.current.length; i++) {
      const f = flyingRef.current[i]
      const u = Math.min(1, (now - f.birth) / f.dur)
      if (u >= 1) continue
      inFlightSet.add(f.idx)
      const e = 1 - (1 - u) ** 3
      const inv = 1 - e
      const x = inv * inv * f.sx + 2 * inv * e * f.cx + e * e * f.tx
      const y = inv * inv * f.sy + 2 * inv * e * f.cy + e * e * f.ty
      ctx.fillStyle = f.color
      ctx.fillRect(x, y, CELL, CELL)
      nextFlying.push(f)
    }
    flyingRef.current = nextFlying

    for (let i = 0; i < cells.length; i++) {
      const cell = cells[i]
      const x = OX + cell.col * STRIDE
      const y = OY + cell.row * STRIDE
      if (i < spawnedCountRef.current && !inFlightSet.has(i)) {
        ctx.fillStyle = cell.color
        ctx.fillRect(x, y, CELL, CELL)
      } else {
        ctx.fillStyle = isDark ? 'rgba(255,255,255,0.08)' : 'rgba(24,24,27,0.08)'
        ctx.fillRect(x, y, CELL, CELL)
      }
    }

    let badgeActive = false
    if (doneRef.current) {
      const bp = reduced ? 1 : Math.min(1, (now - doneTsRef.current) / 280)
      if (bp < 1) badgeActive = true
      const bCell = CELL * 0.86
      const bStride = bCell + GAP * 0.7
      const bx0 = OX + 8.5 * STRIDE
      const by0 = OY + 10.5 * STRIDE
      for (let i = 0; i < CHECK_BADGE_CELLS.length; i++) {
        const bc = CHECK_BADGE_CELLS[i]
        if (bp >= bc.order * 0.85) {
          ctx.fillStyle = bc.color
          ctx.fillRect(bx0 + bc.col * bStride, by0 + bc.row * bStride, bCell, bCell)
        }
      }
    }

    return flyingRef.current.length > 0 || spawnedCountRef.current < targetCount || badgeActive
  }, [CELL, GAP, H, OX, OY, STRIDE, W, isDark, reduced])

  const wake = useCallback(() => {
    if (rafRef.current) return
    if (draw(performance.now())) {
      const tick = () => {
        if (draw(performance.now())) rafRef.current = globalThis.requestAnimationFrame(tick)
        else rafRef.current = 0
      }
      rafRef.current = globalThis.requestAnimationFrame(tick)
    }
  }, [draw])

  useEffect(() => {
    cellsRef.current = buildDocumentCells(ext, isDark)
    spawnedCountRef.current = Math.min(spawnedCountRef.current, cellsRef.current.length)
    wake()
  }, [ext, isDark, wake])

  useEffect(() => {
    progressRef.current = Number.isFinite(progress) ? progress : 18
    if (done && !doneRef.current) doneTsRef.current = performance.now()
    doneRef.current = done
    wake()
  }, [progress, done, wake])

  useEffect(() => () => {
    if (rafRef.current) { globalThis.cancelAnimationFrame(rafRef.current); rafRef.current = 0 }
  }, [])

  return <canvas ref={canvasRef} style={{ width: W, height: H }} aria-hidden="true" className={`block shrink-0 ${className}`} />
}

function drawDocumentSilhouette(ctx, ox, oy, iconW, iconH, stride, isDark) {
  const r = 3
  const fold = 3 * stride
  ctx.beginPath()
  ctx.moveTo(ox + r, oy)
  ctx.lineTo(ox + iconW - fold, oy)
  ctx.lineTo(ox + iconW, oy + fold)
  ctx.lineTo(ox + iconW, oy + iconH - r)
  ctx.quadraticCurveTo(ox + iconW, oy + iconH, ox + iconW - r, oy + iconH)
  ctx.lineTo(ox + r, oy + iconH)
  ctx.quadraticCurveTo(ox, oy + iconH, ox, oy + iconH - r)
  ctx.lineTo(ox, oy + r)
  ctx.quadraticCurveTo(ox, oy, ox + r, oy)
  ctx.closePath()
  ctx.fillStyle = isDark ? '#1b1b1d' : '#f1f1f5'
  ctx.fill()
  ctx.strokeStyle = isDark ? '#333338' : '#d2d2dc'
  ctx.lineWidth = 1.1
  ctx.stroke()
}

/**
 * Unified Particle File Assembly Stage faithful to the reference Neon ParticleFileUpload:
 * - Global viewport pointer tracking (`window` `pointermove`) + full-viewport portal stream canvas
 *   so plasma-nozzle glow, nozzle sparks, Bezier cell arcs, and continuous constellation dust river
 *   follow the live mouse cursor anywhere on screen and converge onto the 13x16 pixel document icon.
 * - Sleeps at 0 FPS and unmounts the portal canvas whenever idle or settled.
 */
export default function ParticleWorkStage({
  ext = 'PKG',
  badgeLabel = '',
  status = 'idle', // 'idle' | 'active' | 'done'
  progress = null, // 0..100 or null (indeterminate)
  heading = '',
  subtitle = '',
  compact = false,
  cancellable = false,
  cancelling = false,
  onCancel,
  action = null,
  className = '',
}) {
  const isDark = useIsDarkTheme()
  const reduced = useReducedMotion()

  const stageRef = useRef(null)
  const iconSlotRef = useRef(null)
  const slotCanvasRef = useRef(null)
  const streamCanvasRef = useRef(null)
  const rafRef = useRef(0)

  const [streamMounted, setStreamMounted] = useState(() => status === 'active' && !reduced)

  const cellsRef = useRef([])
  const spawnedSetRef = useRef(new Set())
  const lockedSetRef = useRef(new Set())
  const flashMapRef = useRef(new Map())
  const flyingRef = useRef([])
  const nozzleRef = useRef([])
  const activeStartRef = useRef(status === 'active' ? performance.now() : 0)
  const doneStartRef = useRef(0)
  const lastNozzleSpawnRef = useRef(0)
  const lastDustSpawnRef = useRef(0)
  const statusRef = useRef(status)
  const prevStatusRef = useRef(status)
  const progressRef = useRef(progress)
  const isDarkRef = useRef(isDark)
  isDarkRef.current = isDark
  const paletteRef = useRef(getExtPalette(ext))
  paletteRef.current = getExtPalette(ext)

  const CELL = compact ? 2.25 : 2.55
  const GAP = compact ? 0.68 : 0.8
  const STRIDE = CELL + GAP
  const displayExt = String(badgeLabel || ext || 'PKG').toUpperCase()
  const tone = getMediaFormatTone(ext)

  useEffect(() => {
    ensureGlobalPointerTracking()
  }, [])

  const getSlotMetrics = useCallback(() => {
    const slot = iconSlotRef.current
    if (!slot) return null
    const rect = slot.getBoundingClientRect()
    const iconW = 13 * STRIDE
    const iconH = 16 * STRIDE
    return {
      rect,
      localOx: (rect.width - iconW) / 2,
      localOy: (rect.height - iconH) / 2,
      viewOx: rect.left + (rect.width - iconW) / 2,
      viewOy: rect.top + (rect.height - iconH) / 2,
      iconW,
      iconH,
    }
  }, [STRIDE])

  const resolveEmitterPos = useCallback(() => {
    if (GLOBAL_POINTER.hasMoved) {
      return { x: GLOBAL_POINTER.x, y: GLOBAL_POINTER.y }
    }
    const host = stageRef.current
    if (host) {
      const r = host.getBoundingClientRect()
      return { x: r.left + r.width * 0.76, y: r.top + r.height * 0.54 }
    }
    return { x: (globalThis.innerWidth || 800) * 0.6, y: (globalThis.innerHeight || 600) * 0.5 }
  }, [])

  const drawFrame = useCallback(now => {
    const slotCanvas = slotCanvasRef.current
    const metrics = getSlotMetrics()
    if (!slotCanvas || !metrics) return false
    const sCtx = slotCanvas.getContext('2d')
    if (!sCtx) return false

    const dpr = globalThis.devicePixelRatio || 1
    const sw = Math.max(1, Math.round(metrics.rect.width))
    const sh = Math.max(1, Math.round(metrics.rect.height))
    const spw = Math.max(1, Math.round(sw * dpr))
    const sph = Math.max(1, Math.round(sh * dpr))
    if (slotCanvas.width !== spw || slotCanvas.height !== sph) {
      slotCanvas.width = spw
      slotCanvas.height = sph
    }
    sCtx.setTransform(dpr, 0, 0, dpr, 0, 0)
    sCtx.clearRect(0, 0, sw, sh)

    const curStatus = statusRef.current
    const cells = cellsRef.current
    const dark = isDarkRef.current
    const palette = paletteRef.current

    let frac = 1
    if (curStatus === 'active') {
      const p = progressRef.current
      if (Number.isFinite(p)) {
        frac = Math.max(0.08, Math.min(0.99, p / 100))
      } else {
        const elapsed = Math.max(0, now - activeStartRef.current)
        frac = 0.14 + 0.76 * (1 - Math.exp(-elapsed / 1800))
      }
    }

    const targetCount = curStatus === 'idle' || curStatus === 'done'
      ? cells.length
      : Math.floor(frac * cells.length)

    // --- 1. Spawn cursor-following plasma nozzle sparks, real cell arcs & airy dust river ---
    if (curStatus === 'active' && !reduced) {
      const { x: emitX, y: emitY } = resolveEmitterPos()
      const activeCell = cells[Math.min(cells.length - 1, Math.max(0, targetCount))] || { row: 8, col: 6, color: palette.main }

      // Continuous plasma-nozzle cluster right at pointer tip (every 18ms, 2 crisp pixel sparks)
      if (frac < 0.995 && now - lastNozzleSpawnRef.current > 18) {
        lastNozzleSpawnRef.current = now
        for (let k = 0; k < 2; k++) {
          const ang = Math.random() * Math.PI * 2
          const spd = 0.22 + Math.random() * 0.95
          const pickAccent = Math.random() < 0.35
          nozzleRef.current.push({
            x: emitX + (Math.random() - 0.5) * 10,
            y: emitY + (Math.random() - 0.5) * 10,
            vx: Math.cos(ang) * spd,
            vy: Math.sin(ang) * spd,
            color: pickAccent ? (dark ? '#ffffff' : palette.deep) : (dark ? activeCell.color : palette.main),
            size: 1.55 + Math.random() * 1.35,
            birth: now,
            life: 210 + Math.random() * 210,
          })
        }
      }

      // Real destination cell particles with wide airy quadratic Bezier arcs
      for (let i = 0; i < targetCount; i++) {
        if (spawnedSetRef.current.has(i)) continue
        spawnedSetRef.current.add(i)
        const cell = cells[i]
        const tx = metrics.viewOx + cell.col * STRIDE
        const ty = metrics.viewOy + cell.row * STRIDE
        const sx = emitX + (Math.random() - 0.5) * 14
        const sy = emitY + (Math.random() - 0.5) * 14
        const dx = tx - sx
        const dy = ty - sy
        const dist = Math.hypot(dx, dy) || 1
        const perp = (Math.random() - 0.5) * Math.min(185, dist * 0.52 + 48)
        flyingRef.current.push({
          sx, sy,
          cx: (sx + tx) * 0.5 - (dy / dist) * perp,
          cy: (sy + ty) * 0.5 + (dx / dist) * perp - 12,
          tx, ty,
          spawnTime: now,
          duration: 480 + Math.random() * 340,
          color: cell.color,
          size: CELL,
          cellIdx: i,
          isDust: false,
        })
      }

      // Continuous airy constellation dust river from live mouse pointer -> active build front
      if (frac < 0.995 && now - lastDustSpawnRef.current > 22) {
        lastDustSpawnRef.current = now
        const tx = metrics.viewOx + activeCell.col * STRIDE
        const ty = metrics.viewOy + activeCell.row * STRIDE
        const sx = emitX + (Math.random() - 0.5) * 14
        const sy = emitY + (Math.random() - 0.5) * 14
        const dx = tx - sx
        const dy = ty - sy
        const dist = Math.hypot(dx, dy) || 1
        const perp = (Math.random() - 0.5) * Math.min(205, dist * 0.62 + 54)
        flyingRef.current.push({
          sx, sy,
          cx: (sx + tx) * 0.5 - (dy / dist) * perp,
          cy: (sy + ty) * 0.5 + (dx / dist) * perp - 10,
          tx: tx + (Math.random() - 0.5) * 24,
          ty: ty + (Math.random() - 0.5) * 22,
          spawnTime: now,
          duration: 540 + Math.random() * 380,
          color: Math.random() < 0.28 ? (dark ? '#ffffff' : palette.top) : (dark ? activeCell.color : palette.main),
          size: 1.45 + Math.random() * 1.2,
          cellIdx: -1,
          isDust: true,
        })
      }
    }

    // --- 2. Render full-viewport portal stream canvas (nozzle glow + sparks + Bezier arcs) ---
    const streamCanvas = streamCanvasRef.current
    if (streamCanvas) {
      const vw = Math.max(1, globalThis.innerWidth || 1)
      const vh = Math.max(1, globalThis.innerHeight || 1)
      const vpw = Math.max(1, Math.round(vw * dpr))
      const vph = Math.max(1, Math.round(vh * dpr))
      if (streamCanvas.width !== vpw || streamCanvas.height !== vph) {
        streamCanvas.width = vpw
        streamCanvas.height = vph
      }
      const vCtx = streamCanvas.getContext('2d')
      if (vCtx) {
        vCtx.setTransform(dpr, 0, 0, dpr, 0, 0)
        vCtx.clearRect(0, 0, vw, vh)

        // Tight crisp pixel-core spark right at live mouse pointer tip
        if (curStatus === 'active' && !reduced && frac < 0.995) {
          const { x: ex, y: ey } = resolveEmitterPos()
          const r = dark ? 7 : 8.5
          const grad = vCtx.createRadialGradient(ex, ey, 0, ex, ey, r)
          if (dark) {
            grad.addColorStop(0, 'rgba(255, 255, 255, 0.94)')
            grad.addColorStop(0.45, frac > 0.52 ? palette.glow : 'rgba(235, 235, 240, 0.38)')
            grad.addColorStop(1, 'rgba(0, 0, 0, 0)')
          } else {
            grad.addColorStop(0, 'rgba(255, 255, 255, 0.95)')
            grad.addColorStop(0.42, palette.glow)
            grad.addColorStop(1, 'rgba(0, 0, 0, 0)')
          }
          vCtx.fillStyle = grad
          vCtx.beginPath()
          vCtx.arc(ex, ey, r, 0, Math.PI * 2)
          vCtx.fill()
        }

        // Plasma-nozzle cursor nucleus sparks
        if (nozzleRef.current.length > 0) {
          const nextNozzle = []
          for (let i = 0; i < nozzleRef.current.length; i++) {
            const s = nozzleRef.current[i]
            const age = (now - s.birth) / s.life
            if (age >= 1) continue
            s.x += s.vx
            s.y += s.vy
            s.vx *= 0.94
            s.vy *= 0.94
            vCtx.globalAlpha = (1 - age) * 0.92
            vCtx.fillStyle = s.color
            vCtx.fillRect(s.x - s.size / 2, s.y - s.size / 2, s.size, s.size)
            nextNozzle.push(s)
          }
          vCtx.globalAlpha = 1
          nozzleRef.current = nextNozzle
        }

        // Flying Bezier constellation particles (wall-clock synced + live target tracking)
        if (flyingRef.current.length > 0) {
          const nextFly = []
          for (let i = 0; i < flyingRef.current.length; i++) {
            const p = flyingRef.current[i]
            const progressT = (now - p.spawnTime) / p.duration

            if (p.cellIdx >= 0) {
              const cell = cells[p.cellIdx]
              if (cell) {
                p.tx = metrics.viewOx + cell.col * STRIDE
                p.ty = metrics.viewOy + cell.row * STRIDE
              }
            }

            if (progressT >= 1) {
              if (p.cellIdx >= 0) {
                lockedSetRef.current.add(p.cellIdx)
                flashMapRef.current.set(p.cellIdx, 1)
              }
              continue
            }

            const u = progressT < 0.5
              ? 2 * progressT * progressT
              : 1 - ((-2 * progressT + 2) ** 2) / 2
            const inv = 1 - u
            const px = inv * inv * p.sx + 2 * inv * u * p.cx + u * u * p.tx
            const py = inv * inv * p.sy + 2 * inv * u * p.cy + u * u * p.ty
            const alpha = p.isDust
              ? Math.sin(progressT * Math.PI) * 0.86
              : Math.min(1, progressT * 5.5)
            const sz = p.isDust
              ? p.size * (1 - progressT * 0.35)
              : p.size * (0.85 + 0.25 * Math.sin(progressT * Math.PI))

            vCtx.globalAlpha = alpha
            vCtx.fillStyle = p.color
            vCtx.fillRect(px - sz / 2, py - sz / 2, sz, sz)
            nextFly.push(p)
          }
          vCtx.globalAlpha = 1
          flyingRef.current = nextFly
        }
      }
    } else if (flyingRef.current.length > 0) {
      // Fallback settle if stream canvas is unmounted (e.g. reduced motion toggle)
      for (let i = 0; i < flyingRef.current.length; i++) {
        if (flyingRef.current[i].cellIdx >= 0) lockedSetRef.current.add(flyingRef.current[i].cellIdx)
      }
      flyingRef.current = []
      nozzleRef.current = []
    }

    // --- 3. Render 13x16 pixel document silhouette, locked pixels + arrival flash & green badge ---
    if (curStatus === 'active') {
      drawDocumentSilhouette(sCtx, metrics.localOx, metrics.localOy, metrics.iconW, metrics.iconH, STRIDE, dark)
    }

    let flashActive = false
    for (let i = 0; i < cells.length; i++) {
      const cell = cells[i]
      const x = metrics.localOx + cell.col * STRIDE
      const y = metrics.localOy + cell.row * STRIDE
      const visible = curStatus === 'idle' || curStatus === 'done' || reduced || lockedSetRef.current.has(i)
      if (visible) {
        sCtx.fillStyle = cell.color
        sCtx.fillRect(x, y, CELL, CELL)
        const flash = flashMapRef.current.get(i) || 0
        if (flash > 0.03) {
          sCtx.fillStyle = `rgba(255, 255, 255, ${(flash * 0.72).toFixed(3)})`
          sCtx.fillRect(x, y, CELL, CELL)
          const nextFlash = flash * 0.82
          if (nextFlash > 0.03) {
            flashMapRef.current.set(i, nextFlash)
            flashActive = true
          } else {
            flashMapRef.current.delete(i)
          }
        }
      } else {
        sCtx.fillStyle = dark ? '#27272c' : '#dedee7'
        sCtx.fillRect(x, y, CELL, CELL)
      }
    }

    let badgeAnimating = false
    if (curStatus === 'done') {
      const bp = reduced ? 1 : Math.min(1, (now - doneStartRef.current) / 280)
      if (bp < 1) badgeAnimating = true
      const bCell = CELL * 0.9
      const bStride = bCell + GAP * 0.72
      const bx0 = metrics.localOx + 8.3 * STRIDE
      const by0 = metrics.localOy + 10.6 * STRIDE
      const bw = 7 * bStride
      const bh = 7 * bStride
      sCtx.save()
      sCtx.fillStyle = dark
        ? `rgba(24, 24, 28, ${Math.min(1, bp * 1.4)})`
        : `rgba(255, 255, 255, ${Math.min(1, bp * 1.4)})`
      sCtx.beginPath()
      sCtx.arc(bx0 + bw / 2, by0 + bh / 2, bw * 0.54, 0, Math.PI * 2)
      sCtx.fill()
      for (let i = 0; i < CHECK_BADGE_CELLS.length; i++) {
        const bc = CHECK_BADGE_CELLS[i]
        if (bp >= bc.order * 0.86) {
          sCtx.fillStyle = bc.color
          sCtx.fillRect(bx0 + bc.col * bStride, by0 + bc.row * bStride, bCell, bCell)
        }
      }
      sCtx.restore()
    }

    const stillStreaming = curStatus === 'active' || flyingRef.current.length > 0 || nozzleRef.current.length > 0
    if (!stillStreaming) {
      setStreamMounted(prev => (prev ? false : prev))
    }

    return stillStreaming || flashActive || badgeAnimating
  }, [CELL, GAP, STRIDE, getSlotMetrics, reduced, resolveEmitterPos])

  const wake = useCallback(() => {
    if (rafRef.current) return
    if (drawFrame(performance.now())) {
      const tick = () => {
        if (drawFrame(performance.now())) rafRef.current = globalThis.requestAnimationFrame(tick)
        else rafRef.current = 0
      }
      rafRef.current = globalThis.requestAnimationFrame(tick)
    }
  }, [drawFrame])

  useEffect(() => {
    statusRef.current = status
    progressRef.current = progress
    if (status === 'active' && prevStatusRef.current !== 'active') {
      spawnedSetRef.current = new Set()
      lockedSetRef.current = new Set()
      flashMapRef.current = new Map()
      flyingRef.current = []
      nozzleRef.current = []
      activeStartRef.current = performance.now()
      if (!reduced) setStreamMounted(true)
    } else if (status === 'active' && !reduced) {
      if (!activeStartRef.current) activeStartRef.current = performance.now()
      setStreamMounted(true)
    } else if (status === 'done' && prevStatusRef.current !== 'done') {
      doneStartRef.current = performance.now()
    } else if (status === 'idle') {
      spawnedSetRef.current = new Set()
      lockedSetRef.current = new Set()
      flashMapRef.current = new Map()
      flyingRef.current = []
      nozzleRef.current = []
      setStreamMounted(false)
    }
    prevStatusRef.current = status
    wake()
  }, [status, progress, reduced, wake])

  useEffect(() => {
    if (streamMounted) wake()
  }, [streamMounted, wake])

  useEffect(() => {
    cellsRef.current = buildDocumentCells(ext, isDark)
    if (statusRef.current === 'active') {
      spawnedSetRef.current = new Set()
      lockedSetRef.current = new Set()
      flashMapRef.current = new Map()
      flyingRef.current = []
    }
    wake()
    const slot = iconSlotRef.current
    if (!slot || typeof ResizeObserver === 'undefined') return undefined
    const ro = new ResizeObserver(() => wake())
    ro.observe(slot)
    return () => ro.disconnect()
  }, [ext, isDark, wake])

  useEffect(() => () => {
    if (rafRef.current) { globalThis.cancelAnimationFrame(rafRef.current); rafRef.current = 0 }
  }, [])

  const pctNum = status === 'done' ? 100 : Number.isFinite(progress) ? Math.max(0, Math.min(100, Math.round(progress))) : null
  const pctText = pctNum !== null ? `${pctNum}%` : null
  const palette = getExtPalette(ext)

  return (
    <div
      ref={stageRef}
      className={`relative overflow-hidden rounded-2xl border transition-colors ${
        compact ? 'min-h-48 p-4' : 'p-6'
      } ${
        isDark ? 'border-white/10 bg-[#131317]' : 'border-base-300/85 bg-base-200/45'
      } ${className}`}
    >
      {streamMounted && typeof document !== 'undefined'
        ? createPortal(
            <canvas
              ref={streamCanvasRef}
              aria-hidden="true"
              data-wp-particle-stream="1"
              className="pointer-events-none fixed inset-0 z-[120] block h-full w-full"
            />,
            document.body,
          )
        : null}

      <div className={`relative z-10 flex ${compact ? 'h-full flex-col justify-between gap-4' : 'flex-col gap-5 sm:flex-row sm:items-center sm:justify-between'}`}>
        <div className="flex items-center gap-3.5">
          <div
            ref={iconSlotRef}
            className={`relative flex shrink-0 items-center justify-center rounded-xl border ${
              compact ? 'h-16 w-14' : 'h-20 w-16'
            } ${
              isDark ? 'border-white/10 bg-white/[0.03]' : 'border-base-300/80 bg-base-100/85'
            }`}
          >
            <canvas ref={slotCanvasRef} aria-hidden="true" className="pointer-events-none block h-full w-full" />
          </div>
          <div className="min-w-0 flex-1 space-y-1">
            <div className="flex flex-wrap items-center gap-1.5">
              <h3 className="truncate text-sm font-semibold text-base-content">{heading}</h3>
              <span className={`rounded-md px-1.5 py-0.5 tabular-nums text-[10.5px] font-semibold ${tone.badgeClass}`}>
                {displayExt}
              </span>
              {pctText && status !== 'idle' ? (
                <span className="tabular-nums text-[11px] font-medium text-base-content/65">{pctText}</span>
              ) : null}
            </div>
            {subtitle ? <p className="text-xs leading-relaxed text-base-content/68">{subtitle}</p> : null}
            {status === 'active' && pctNum !== null ? (
              <div className="pt-1.5">
                <div className={`relative h-[3px] w-full rounded-full ${isDark ? 'bg-white/10' : 'bg-base-content/10'}`}>
                  <div
                    className="relative h-full rounded-full transition-[width] duration-150 ease-out"
                    style={{ width: `${Math.max(2, pctNum)}%`, background: isDark ? '#f2f2f5' : palette.main }}
                  >
                    {pctNum > 0 && pctNum < 100 ? (
                      <span
                        className="absolute top-1/2 -right-0.5 h-1.5 w-1.5 -translate-y-1/2 rounded-full"
                        style={{
                          background: isDark ? '#ffffff' : palette.top,
                          boxShadow: isDark ? '0 0 8px 1px rgba(255,255,255,0.85)' : `0 0 8px 1px ${palette.glow}`,
                        }}
                      />
                    ) : null}
                  </div>
                </div>
              </div>
            ) : null}
          </div>
        </div>

        {(status === 'active' && cancellable && onCancel) || action ? (
          <div className={`flex shrink-0 items-center gap-2 ${compact ? 'justify-end' : ''}`}>
            {status === 'active' && cancellable && onCancel ? (
              <button
                type="button"
                disabled={cancelling}
                aria-label="停止当前任务"
                onClick={onCancel}
                className={`inline-flex h-8 w-8 cursor-pointer items-center justify-center rounded-lg border transition hover:border-error/50 hover:text-error disabled:opacity-50 ${
                  isDark ? 'border-white/12 bg-white/[0.04]' : 'border-base-300 bg-base-100'
                }`}
              >
                <svg width="13" height="13" viewBox="0 0 15 15" fill="currentColor" className="text-base-content/75">
                  {DOTTED_X_COORDS.map(([gx, gy], i) => (
                    <rect key={i} x={gx * 3 + 0.5} y={gy * 3 + 0.5} width="2.2" height="2.2" rx="0.4" />
                  ))}
                </svg>
              </button>
            ) : null}
            {action}
          </div>
        ) : null}
      </div>
    </div>
  )
}
