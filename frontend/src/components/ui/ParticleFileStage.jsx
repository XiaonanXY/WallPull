import { useCallback, useEffect, useRef, useState } from 'react'
import { createPortal } from 'react-dom'
import { useReducedMotion } from 'motion/react'
import { getMediaFormatTone } from '../../appConfig.js'
import useIsDarkTheme from '../../hooks/useIsDarkTheme.js'
import { BAYER_4X4, easeOutCubic, qBezier, syncCanvas2D, unpackBitFont, useLatest, useRafWake } from '../../utils/canvasKit.js'

const PIXEL_FONT_3X5 = unpackBitFont(3, 5, {
  0: '7b6f', 1: '2c97', 2: '73e7', 3: '73cf', 4: '5bc9', 5: '79cf', 6: '79ef', 7: '7292', 8: '7bef', 9: '7bcf',
  A: '2bed', B: '6bae', C: '7927', D: '6b6e', E: '79a7', F: '79a4', G: '796f', H: '5bed', I: '7497', J: '126f',
  K: '5bad', L: '4927', M: '5fed', N: '7b6d', O: '7b6f', P: '7be4', Q: '7b79', R: '6bad', S: '79cf', T: '7492',
  U: '5b6f', V: '5b6a', W: '5bfd', X: '5aad', Y: '5a92', Z: '72a7',
})

const GLOBAL_POINTER = { x: 0, y: 0, hasMoved: false }
let pointerUsers = 0
const onGlobalPointer = e => { GLOBAL_POINTER.x = e.clientX; GLOBAL_POINTER.y = e.clientY; GLOBAL_POINTER.hasMoved = true }

function retainGlobalPointer() {
  if (typeof window === 'undefined') return () => {}
  if (pointerUsers++ === 0) {
    window.addEventListener('pointermove', onGlobalPointer, { passive: true })
    window.addEventListener('pointerdown', onGlobalPointer, { passive: true })
  }
  return () => {
    if (--pointerUsers <= 0) {
      pointerUsers = 0
      window.removeEventListener('pointermove', onGlobalPointer)
      window.removeEventListener('pointerdown', onGlobalPointer)
    }
  }
}

const EXT_PALETTES = {
  image: { top: '#7cc4ff', main: '#4f9cf9', deep: '#2b6cd4', glow: 'rgba(79, 156, 249, 0.52)' },
  audio: { top: '#ff8ea1', main: '#ea526f', deep: '#c83a56', glow: 'rgba(234, 82, 111, 0.52)' },
  package: { top: '#ffd27d', main: '#f0a830', deep: '#cc881c', glow: 'rgba(240, 168, 48, 0.52)' },
  default: { top: '#bc88ff', main: '#9e69e8', deep: '#7a44cc', glow: 'rgba(158, 105, 232, 0.54)' },
}
const getExtPalette = ext => EXT_PALETTES[getMediaFormatTone(ext).group] || EXT_PALETTES.default

function buildDocumentCells(extRaw, isDark) {
  const ext = String(extRaw || 'PKG').toUpperCase().replace(/[^A-Z0-9]/g, '').slice(0, 3).padEnd(3, ' ')
  const palette = getExtPalette(ext), cells = [], textSet = new Set(), charStarts = [1, 5, 9]
  for (let i = 0; i < 3; i++) {
    const glyph = PIXEL_FONT_3X5[ext[i]]
    if (!glyph) continue
    for (let gr = 0; gr < 5; gr++) for (let gc = 0; gc < 3; gc++) if (glyph[gr][gc] === '1') textSet.add(`${10 + gr},${charStarts[i] + gc}`)
  }
  for (let r = 0; r < 16; r++) {
    for (let c = 0; c < 13; c++) {
      if ((r === 0 && c >= 10) || (r === 1 && c >= 11) || (r === 2 && c >= 12)) continue
      let color = isDark ? '#e4e4e7' : '#d2d2dc'
      if (r <= 8) {
        const foldOuter = (r === 0 && c === 9) || (r === 1 && c === 10) || (r === 2 && c === 11) || (r === 3 && c === 12)
        const foldInner = (r === 1 && c === 9) || (r === 2 && (c === 9 || c === 10)) || (r === 3 && (c >= 9 && c <= 11))
        color = foldOuter ? (isDark ? '#6e6e75' : '#63636e')
          : foldInner ? (isDark ? '#8a8a93' : '#8e8e9b')
          : r === 7 ? (isDark ? '#888890' : '#9696a3')
          : r === 8 ? (isDark ? '#d6d6dc' : '#bebec9')
          : (r === 0 || c === 0) ? (isDark ? '#efefef' : '#e0e0e9')
          : (r % 2 === 1 && c >= 1 && c <= 8) ? (isDark ? '#dadadf' : '#c6c6d2')
          : (isDark ? '#e5e5ea' : '#d5d5e0')
      } else {
        color = textSet.has(`${r},${c}`) ? '#ffffff' : r === 9 ? palette.top : r === 15 ? palette.deep : palette.main
      }
      cells.push({ row: r, col: c, color, order: r / 16 + (((r * 37 + c * 17) % 13) / 13) * 0.085 })
    }
  }
  return cells.sort((a, b) => a.order - b.order)
}

const CHECK_BADGE_CELLS = (() => {
  const mask = ['..GGG..', '.GGGGG.', 'GGGGGGG', 'GGGGGGG', 'GGGGGGG', '.GGGGG.', '..GGG..']
  const check = new Set(['3,1', '4,2', '5,3', '4,4', '3,5', '2,5']), out = []
  for (let r = 0; r < 7; r++) for (let c = 0; c < 7; c++) {
    if (mask[r][c] === '.') continue
    out.push({ row: r, col: c, color: check.has(`${r},${c}`) ? '#ffffff' : (r === 0 || r === 6 || c === 0 || c === 6) ? '#28c958' : '#45ef74', order: BAYER_4X4[r & 3][c & 3] })
  }
  return out
})()

const DOTTED_X_COORDS = [[0, 0], [4, 0], [1, 1], [3, 1], [2, 2], [1, 3], [3, 3], [0, 4], [4, 4]]

export function ParticleDocBadge({ ext = 'MP4', progress = 0, done = false, size = 38, className = '' }) {
  const isDark = useIsDarkTheme(), reduced = useReducedMotion()
  const canvasRef = useRef(null), cellsRef = useRef([]), flyingRef = useRef([])
  const spawnedCountRef = useRef(0), progressRef = useRef(0), doneRef = useRef(done), doneTsRef = useRef(0)

  const W = Math.round(size * 1.15), H = Math.round(size * 1.25), CELL = size / 19.5
  const GAP = Math.max(0.4, CELL * 0.28), STRIDE = CELL + GAP, OX = (W - 13 * STRIDE) / 2, OY = (H - 16 * STRIDE) / 2

  const draw = useCallback(now => {
    const ctx = syncCanvas2D(canvasRef.current, W, H)
    if (!ctx) return false
    const cells = cellsRef.current, frac = Math.max(0.06, Math.min(1, progressRef.current / 100))
    const targetCount = doneRef.current ? cells.length : Math.floor(frac * cells.length)

    if (!reduced && targetCount > spawnedCountRef.current) {
      const spawnCap = Math.min(targetCount, spawnedCountRef.current + 14)
      for (let i = spawnedCountRef.current; i < spawnCap; i++) {
        const cell = cells[i], tx = OX + cell.col * STRIDE, ty = OY + cell.row * STRIDE, sx = W + 4, sy = H * (0.25 + Math.random() * 0.5)
        flyingRef.current.push({
          sx, sy, tx, ty, birth: now, dur: 220 + Math.random() * 140, color: cell.color, idx: i,
          cx: (sx + tx) * 0.5 + (Math.random() - 0.5) * 14, cy: (sy + ty) * 0.5 + (Math.random() - 0.5) * 16,
        })
      }
      spawnedCountRef.current = spawnCap
    } else if (reduced || targetCount < spawnedCountRef.current) {
      spawnedCountRef.current = targetCount; flyingRef.current = []
    }

    const inFlightSet = new Set(), nextFlying = []
    for (const f of flyingRef.current) {
      const u = Math.min(1, (now - f.birth) / f.dur)
      if (u >= 1) continue
      inFlightSet.add(f.idx)
      const e = easeOutCubic(u)
      ctx.fillStyle = f.color
      ctx.fillRect(qBezier(f.sx, f.cx, f.tx, e), qBezier(f.sy, f.cy, f.ty, e), CELL, CELL)
      nextFlying.push(f)
    }
    flyingRef.current = nextFlying

    const dimFill = isDark ? 'rgba(255,255,255,0.08)' : 'rgba(24,24,27,0.08)'
    for (let i = 0; i < cells.length; i++) {
      const cell = cells[i]
      ctx.fillStyle = i < spawnedCountRef.current && !inFlightSet.has(i) ? cell.color : dimFill
      ctx.fillRect(OX + cell.col * STRIDE, OY + cell.row * STRIDE, CELL, CELL)
    }

    let badgeActive = false
    if (doneRef.current) {
      const bp = reduced ? 1 : Math.min(1, (now - doneTsRef.current) / 280)
      if (bp < 1) badgeActive = true
      const bCell = CELL * 0.86, bStride = bCell + GAP * 0.7, bx0 = OX + 8.5 * STRIDE, by0 = OY + 10.5 * STRIDE
      for (const bc of CHECK_BADGE_CELLS) {
        if (bp >= bc.order * 0.85) { ctx.fillStyle = bc.color; ctx.fillRect(bx0 + bc.col * bStride, by0 + bc.row * bStride, bCell, bCell) }
      }
    }
    return flyingRef.current.length > 0 || spawnedCountRef.current < targetCount || badgeActive
  }, [CELL, GAP, H, OX, OY, STRIDE, W, isDark, reduced])

  const { wake } = useRafWake(draw)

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

  return <canvas ref={canvasRef} style={{ width: W, height: H }} aria-hidden="true" className={`block shrink-0 ${className}`} />
}

function drawDocumentSilhouette(ctx, ox, oy, iconW, iconH, stride, isDark) {
  const r = 3, fold = 3 * stride
  ctx.beginPath()
  ctx.moveTo(ox + r, oy); ctx.lineTo(ox + iconW - fold, oy); ctx.lineTo(ox + iconW, oy + fold); ctx.lineTo(ox + iconW, oy + iconH - r)
  ctx.quadraticCurveTo(ox + iconW, oy + iconH, ox + iconW - r, oy + iconH); ctx.lineTo(ox + r, oy + iconH)
  ctx.quadraticCurveTo(ox, oy + iconH, ox, oy + iconH - r); ctx.lineTo(ox, oy + r); ctx.quadraticCurveTo(ox, oy, ox + r, oy)
  ctx.closePath()
  ctx.fillStyle = isDark ? '#1b1b1d' : '#f1f1f5'; ctx.fill()
  ctx.strokeStyle = isDark ? '#333338' : '#d2d2dc'; ctx.lineWidth = 1.1; ctx.stroke()
}

export default function ParticleWorkStage({
  ext = 'PKG', badgeLabel = '', status = 'idle', progress = null, heading = '', subtitle = '',
  compact = false, cancellable = false, cancelling = false, onCancel, action = null, className = '',
}) {
  const isDark = useIsDarkTheme(), reduced = useReducedMotion()
  const stageRef = useRef(null), iconSlotRef = useRef(null), slotCanvasRef = useRef(null), streamCanvasRef = useRef(null)
  const [streamMounted, setStreamMounted] = useState(() => status === 'active' && !reduced)

  const cellsRef = useRef([]), spawnedSetRef = useRef(new Set()), lockedSetRef = useRef(new Set()), flashMapRef = useRef(new Map())
  const flyingRef = useRef([]), nozzleRef = useRef([]), activeStartRef = useRef(status === 'active' ? performance.now() : 0)
  const doneStartRef = useRef(0), lastNozzleSpawnRef = useRef(0), lastDustSpawnRef = useRef(0)
  const statusRef = useRef(status), prevStatusRef = useRef(status), progressRef = useRef(progress)
  const isDarkRef = useLatest(isDark), paletteRef = useLatest(getExtPalette(ext))

  const CELL = compact ? 2.25 : 2.55, GAP = compact ? 0.68 : 0.8, STRIDE = CELL + GAP
  const displayExt = String(badgeLabel || ext || 'PKG').toUpperCase(), tone = getMediaFormatTone(ext), palette = paletteRef.current

  useEffect(() => retainGlobalPointer(), [])

  const resetParticles = useCallback((clearStream = false) => {
    spawnedSetRef.current = new Set(); lockedSetRef.current = new Set(); flashMapRef.current = new Map()
    flyingRef.current = []; if (clearStream) nozzleRef.current = []
  }, [])

  const resolveEmitterPos = useCallback(() => {
    if (GLOBAL_POINTER.hasMoved) return { x: GLOBAL_POINTER.x, y: GLOBAL_POINTER.y }
    const r = stageRef.current?.getBoundingClientRect()
    return r ? { x: r.left + r.width * 0.76, y: r.top + r.height * 0.54 } : { x: (globalThis.innerWidth || 800) * 0.6, y: (globalThis.innerHeight || 600) * 0.5 }
  }, [])

  const drawFrame = useCallback(now => {
    const slot = iconSlotRef.current, slotCanvas = slotCanvasRef.current
    if (!slot || !slotCanvas) return false
    const rect = slot.getBoundingClientRect(), sw = Math.max(1, Math.round(rect.width)), sh = Math.max(1, Math.round(rect.height))
    const sCtx = syncCanvas2D(slotCanvas, sw, sh)
    if (!sCtx) return false

    const iconW = 13 * STRIDE, iconH = 16 * STRIDE
    const localOx = (rect.width - iconW) / 2, localOy = (rect.height - iconH) / 2
    const viewOx = rect.left + localOx, viewOy = rect.top + localOy
    const curStatus = statusRef.current, cells = cellsRef.current, dark = isDarkRef.current, pal = paletteRef.current

    const p = progressRef.current
    const frac = curStatus !== 'active' ? 1 : Number.isFinite(p) ? Math.max(0.08, Math.min(0.99, p / 100)) : 0.14 + 0.76 * (1 - Math.exp(-Math.max(0, now - activeStartRef.current) / 1800))
    const targetCount = curStatus === 'idle' || curStatus === 'done' ? cells.length : Math.floor(frac * cells.length)

    if (curStatus === 'active' && !reduced) {
      const { x: emitX, y: emitY } = resolveEmitterPos()
      const activeCell = cells[Math.min(cells.length - 1, Math.max(0, targetCount))] || { row: 8, col: 6, color: pal.main }
      const pushArc = (tx, ty, spreadCap, distGain, baseSpread, cyBias, durMin, durSpan, color, size, cellIdx, isDust) => {
        const sx = emitX + (Math.random() - 0.5) * 14, sy = emitY + (Math.random() - 0.5) * 14
        const dx = tx - sx, dy = ty - sy, dist = Math.hypot(dx, dy) || 1
        const perp = (Math.random() - 0.5) * Math.min(spreadCap, dist * distGain + baseSpread)
        flyingRef.current.push({
          sx, sy, tx, ty, spawnTime: now, duration: durMin + Math.random() * durSpan, color, size, cellIdx, isDust,
          cx: (sx + tx) * 0.5 - (dy / dist) * perp, cy: (sy + ty) * 0.5 + (dx / dist) * perp - cyBias,
        })
      }

      if (frac < 0.995 && now - lastNozzleSpawnRef.current > 18) {
        lastNozzleSpawnRef.current = now
        for (let k = 0; k < 2; k++) {
          const ang = Math.random() * Math.PI * 2, spd = 0.22 + Math.random() * 0.95
          nozzleRef.current.push({
            x: emitX + (Math.random() - 0.5) * 10, y: emitY + (Math.random() - 0.5) * 10, vx: Math.cos(ang) * spd, vy: Math.sin(ang) * spd,
            color: Math.random() < 0.35 ? (dark ? '#ffffff' : pal.deep) : (dark ? activeCell.color : pal.main),
            size: 1.55 + Math.random() * 1.35, birth: now, life: 210 + Math.random() * 210,
          })
        }
      }
      for (let i = 0; i < targetCount; i++) {
        if (spawnedSetRef.current.has(i)) continue
        spawnedSetRef.current.add(i)
        const cell = cells[i]
        pushArc(viewOx + cell.col * STRIDE, viewOy + cell.row * STRIDE, 185, 0.52, 48, 12, 480, 340, cell.color, CELL, i, false)
      }
      if (frac < 0.995 && now - lastDustSpawnRef.current > 22) {
        lastDustSpawnRef.current = now
        pushArc(
          viewOx + activeCell.col * STRIDE + (Math.random() - 0.5) * 24, viewOy + activeCell.row * STRIDE + (Math.random() - 0.5) * 22,
          205, 0.62, 54, 10, 540, 380, Math.random() < 0.28 ? (dark ? '#ffffff' : pal.top) : (dark ? activeCell.color : pal.main),
          1.45 + Math.random() * 1.2, -1, true,
        )
      }
    }

    const vCtx = syncCanvas2D(streamCanvasRef.current, Math.max(1, globalThis.innerWidth || 1), Math.max(1, globalThis.innerHeight || 1))
    if (vCtx) {
      if (curStatus === 'active' && !reduced && frac < 0.995) {
        const { x: ex, y: ey } = resolveEmitterPos(), r = dark ? 7 : 8.5
        const grad = vCtx.createRadialGradient(ex, ey, 0, ex, ey, r)
        grad.addColorStop(0, dark ? 'rgba(255, 255, 255, 0.94)' : 'rgba(255, 255, 255, 0.95)')
        grad.addColorStop(dark ? 0.45 : 0.42, !dark || frac > 0.52 ? pal.glow : 'rgba(235, 235, 240, 0.38)')
        grad.addColorStop(1, 'rgba(0, 0, 0, 0)')
        vCtx.fillStyle = grad; vCtx.beginPath(); vCtx.arc(ex, ey, r, 0, Math.PI * 2); vCtx.fill()
      }
      if (nozzleRef.current.length) {
        nozzleRef.current = nozzleRef.current.filter(s => {
          const age = (now - s.birth) / s.life
          if (age >= 1) return false
          s.x += s.vx; s.y += s.vy; s.vx *= 0.94; s.vy *= 0.94
          vCtx.globalAlpha = (1 - age) * 0.92; vCtx.fillStyle = s.color
          vCtx.fillRect(s.x - s.size / 2, s.y - s.size / 2, s.size, s.size)
          return true
        })
        vCtx.globalAlpha = 1
      }
      if (flyingRef.current.length) {
        flyingRef.current = flyingRef.current.filter(pt => {
          const t = (now - pt.spawnTime) / pt.duration
          if (pt.cellIdx >= 0 && cells[pt.cellIdx]) {
            pt.tx = viewOx + cells[pt.cellIdx].col * STRIDE; pt.ty = viewOy + cells[pt.cellIdx].row * STRIDE
          }
          if (t >= 1) {
            if (pt.cellIdx >= 0) { lockedSetRef.current.add(pt.cellIdx); flashMapRef.current.set(pt.cellIdx, 1) }
            return false
          }
          const u = t < 0.5 ? 2 * t * t : 1 - ((-2 * t + 2) ** 2) / 2
          const sz = pt.isDust ? pt.size * (1 - t * 0.35) : pt.size * (0.85 + 0.25 * Math.sin(t * Math.PI))
          vCtx.globalAlpha = pt.isDust ? Math.sin(t * Math.PI) * 0.86 : Math.min(1, t * 5.5)
          vCtx.fillStyle = pt.color
          vCtx.fillRect(qBezier(pt.sx, pt.cx, pt.tx, u) - sz / 2, qBezier(pt.sy, pt.cy, pt.ty, u) - sz / 2, sz, sz)
          return true
        })
        vCtx.globalAlpha = 1
      }
    } else if (flyingRef.current.length) {
      for (const pt of flyingRef.current) if (pt.cellIdx >= 0) lockedSetRef.current.add(pt.cellIdx)
      flyingRef.current = []; nozzleRef.current = []
    }

    if (curStatus === 'active') drawDocumentSilhouette(sCtx, localOx, localOy, iconW, iconH, STRIDE, dark)

    let flashActive = false
    for (let i = 0; i < cells.length; i++) {
      const cell = cells[i], x = localOx + cell.col * STRIDE, y = localOy + cell.row * STRIDE
      if (curStatus === 'idle' || curStatus === 'done' || reduced || lockedSetRef.current.has(i)) {
        sCtx.fillStyle = cell.color; sCtx.fillRect(x, y, CELL, CELL)
        const flash = flashMapRef.current.get(i) || 0
        if (flash > 0.03) {
          sCtx.fillStyle = `rgba(255, 255, 255, ${(flash * 0.72).toFixed(3)})`; sCtx.fillRect(x, y, CELL, CELL)
          if (flash * 0.82 > 0.03) { flashMapRef.current.set(i, flash * 0.82); flashActive = true } else flashMapRef.current.delete(i)
        }
      } else {
        sCtx.fillStyle = dark ? '#27272c' : '#dedee7'; sCtx.fillRect(x, y, CELL, CELL)
      }
    }

    let badgeAnimating = false
    if (curStatus === 'done') {
      const bp = reduced ? 1 : Math.min(1, (now - doneStartRef.current) / 280)
      if (bp < 1) badgeAnimating = true
      const bCell = CELL * 0.9, bStride = bCell + GAP * 0.72, bx0 = localOx + 8.3 * STRIDE, by0 = localOy + 10.6 * STRIDE, bw = 7 * bStride
      sCtx.save()
      sCtx.fillStyle = dark ? `rgba(24, 24, 28, ${Math.min(1, bp * 1.4)})` : `rgba(255, 255, 255, ${Math.min(1, bp * 1.4)})`
      sCtx.beginPath(); sCtx.arc(bx0 + bw / 2, by0 + bw / 2, bw * 0.54, 0, Math.PI * 2); sCtx.fill()
      for (const bc of CHECK_BADGE_CELLS) if (bp >= bc.order * 0.86) { sCtx.fillStyle = bc.color; sCtx.fillRect(bx0 + bc.col * bStride, by0 + bc.row * bStride, bCell, bCell) }
      sCtx.restore()
    }

    const stillStreaming = curStatus === 'active' || flyingRef.current.length > 0 || nozzleRef.current.length > 0
    if (!stillStreaming) setStreamMounted(prev => (prev ? false : prev))
    return stillStreaming || flashActive || badgeAnimating
  }, [CELL, GAP, STRIDE, isDarkRef, paletteRef, reduced, resolveEmitterPos])

  const { wake } = useRafWake(drawFrame)

  useEffect(() => {
    statusRef.current = status; progressRef.current = progress
    if (status === 'active' && prevStatusRef.current !== 'active') {
      resetParticles(true); activeStartRef.current = performance.now()
      if (!reduced) setStreamMounted(true)
    } else if (status === 'active' && !reduced) {
      if (!activeStartRef.current) activeStartRef.current = performance.now()
      setStreamMounted(true)
    } else if (status === 'done' && prevStatusRef.current !== 'done') {
      doneStartRef.current = performance.now()
    } else if (status === 'idle') {
      resetParticles(true); setStreamMounted(false)
    }
    prevStatusRef.current = status; wake()
  }, [status, progress, reduced, resetParticles, wake])

  useEffect(() => { if (streamMounted) wake() }, [streamMounted, wake])

  useEffect(() => {
    cellsRef.current = buildDocumentCells(ext, isDark)
    for (const pt of flyingRef.current) {
      if (pt.cellIdx >= 0 && cellsRef.current[pt.cellIdx]) pt.color = cellsRef.current[pt.cellIdx].color
    }
    wake()
    const slot = iconSlotRef.current
    if (!slot || typeof ResizeObserver === 'undefined') return undefined
    const ro = new ResizeObserver(() => wake())
    ro.observe(slot)
    return () => ro.disconnect()
  }, [ext, isDark, wake])

  const pctNum = status === 'done' ? 100 : Number.isFinite(progress) ? Math.max(0, Math.min(100, Math.round(progress))) : null

  return (
    <div
      ref={stageRef}
      className={`relative overflow-hidden rounded-2xl border transition-colors ${compact ? 'min-h-48 p-4' : 'p-6'} ${
        isDark ? 'border-white/10 bg-[#131317]' : 'border-base-300/85 bg-base-200/45'
      } ${className}`}
    >
      {streamMounted && typeof document !== 'undefined'
        ? createPortal(<canvas ref={streamCanvasRef} aria-hidden="true" data-wp-particle-stream="1" className="pointer-events-none fixed inset-0 z-[120] block h-full w-full" />, document.body)
        : null}

      <div className={`relative z-10 flex ${compact ? 'h-full flex-col justify-between gap-4' : 'flex-col gap-5 sm:flex-row sm:items-center sm:justify-between'}`}>
        <div className="flex items-center gap-3.5">
          <div
            ref={iconSlotRef}
            className={`relative flex shrink-0 items-center justify-center rounded-xl border ${compact ? 'h-16 w-14' : 'h-20 w-16'} ${
              isDark ? 'border-white/10 bg-white/[0.03]' : 'border-base-300/80 bg-base-100/85'
            }`}
          >
            <canvas ref={slotCanvasRef} aria-hidden="true" className="pointer-events-none block h-full w-full" />
          </div>
          <div className="min-w-0 flex-1 space-y-1">
            <div className="flex flex-wrap items-center gap-1.5">
              <h3 className="truncate text-sm font-semibold text-base-content">{heading}</h3>
              <span className={`rounded-md px-1.5 py-0.5 tabular-nums text-[10.5px] font-semibold ${tone.badgeClass}`}>{displayExt}</span>
              {pctNum !== null && status !== 'idle' ? <span className="tabular-nums text-[11px] font-medium text-base-content/65">{pctNum}%</span> : null}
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
                        style={{ background: isDark ? '#ffffff' : palette.top, boxShadow: isDark ? '0 0 8px 1px rgba(255,255,255,0.85)' : `0 0 8px 1px ${palette.glow}` }}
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
                type="button" disabled={cancelling} aria-label="停止当前任务" onClick={onCancel}
                className={`inline-flex h-8 w-8 cursor-pointer items-center justify-center rounded-lg border transition hover:border-error/50 hover:text-error disabled:opacity-50 ${
                  isDark ? 'border-white/12 bg-white/[0.04]' : 'border-base-300 bg-base-100'
                }`}
              >
                <svg width="13" height="13" viewBox="0 0 15 15" fill="currentColor" className="text-base-content/75">
                  {DOTTED_X_COORDS.map(([gx, gy], i) => <rect key={i} x={gx * 3 + 0.5} y={gy * 3 + 0.5} width="2.2" height="2.2" rx="0.4" />)}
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
