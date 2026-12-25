import { useEffect, useMemo, useRef } from 'react'
import { useReducedMotion } from 'motion/react'
import { APP_FONT_FAMILY, clamp } from '../../appConfig.js'

function resolvePixelFlowPalette({ isDark = false, accentColor = '#7c3aed' }) {
  const safeAccent = typeof accentColor === 'string' && /^#[0-9a-fA-F]{6}$/.test(accentColor.trim())
    ? accentColor.trim()
    : '#7c3aed'

  return isDark
    ? {
        surface: 'rgba(24, 24, 34, 0.72)',
        ink: '#f4f4fa',
        accent: safeAccent,
        ambient: 'rgba(244, 244, 250, 0.15)',
        border: 'rgba(255, 255, 255, 0.10)',
      }
    : {
        surface: 'rgba(255, 255, 255, 0.88)',
        ink: '#221c29',
        accent: safeAccent,
        ambient: 'rgba(34, 28, 41, 0.12)',
        border: 'rgba(24, 24, 34, 0.09)',
      }
}

const PARTICLE_CACHE = new Map()
const MAX_CACHE = 8

function smootherstep(e0, e1, x) {
  if (e1 <= e0) return x >= e1 ? 1 : 0
  const t = clamp((x - e0) / (e1 - e0), 0, 1)
  return t * t * t * (t * (t * 6 - 15) + 10)
}

const cloneTemplates = templates => templates.map(t => ({ ...t, x: t.hx, y: t.hy, vx: 0, vy: 0, returnDelay: 0, returnDuration: 2.2 }))

function sampleTextParticles({ width, height, text, cellSize, verticalOffsetRatio, fontScale }) {
  const safeW = Math.max(120, Math.floor(width)), safeH = Math.max(80, Math.floor(height))
  const label = String(text || 'WALLPULL').trim() || 'WALLPULL'
  const key = `${label}|${safeW}x${safeH}|${cellSize}|${verticalOffsetRatio}|${fontScale}`
  const cached = PARTICLE_CACHE.get(key)
  if (cached) return { particles: cloneTemplates(cached.templates), step: cached.step }

  const baseStep = cellSize || clamp(safeH / 24, 6, 10)
  const step = clamp(Math.round(baseStep * (label.length > 12 ? Math.max(0.72, 12 / label.length) : 1)), 4, 12)
  const off = document.createElement('canvas')
  off.width = safeW; off.height = safeH
  const octx = off.getContext('2d', { willReadFrequently: true })
  if (!octx) return { particles: [], step }

  const baseFont = Math.min(safeH * 0.54, safeW * 0.22) * fontScale
  octx.font = `800 ${Math.round(baseFont)}px ${APP_FONT_FAMILY}`
  const fitted = Math.max(18, Math.min(safeH * (label.length <= 4 ? 0.5 : 0.56), baseFont * ((safeW * 0.78) / Math.max(1, octx.measureText(label).width))))

  octx.clearRect(0, 0, safeW, safeH)
  octx.fillStyle = '#000000'
  octx.font = `800 ${Math.round(fitted)}px ${APP_FONT_FAMILY}`
  octx.textAlign = 'center'; octx.textBaseline = 'middle'
  octx.fillText(label, safeW * 0.5, safeH * (0.5 + verticalOffsetRatio))

  const imgData = octx.getImageData(0, 0, safeW, safeH).data
  const cols = Math.max(2, Math.round(safeW / step)), rows = Math.max(2, Math.round(safeH / step))
  const stepX = cols > 1 ? (safeW - step * 0.5) / (cols - 1) : step
  const stepY = rows > 1 ? (safeH - step * 0.5) / (rows - 1) : step
  const ox = step * 0.25, oy = step * 0.25
  const delta = Math.max(1, Math.floor(step * 0.3))
  const templates = []

  for (let row = 0; row < rows; row += 1) {
    const py = oy + row * stepY, iy = clamp(Math.round(py), 0, safeH - 1)
    for (let col = 0; col < cols; col += 1) {
      const px = ox + col * stepX, ix = clamp(Math.round(px), 0, safeW - 1)
      let sum = 0, cnt = 0
      for (let dy = -delta; dy <= delta; dy += delta) {
        const sy = clamp(iy + dy, 0, safeH - 1)
        for (let dx = -delta; dx <= delta; dx += delta) { sum += imgData[(sy * safeW + clamp(ix + dx, 0, safeW - 1)) * 4 + 3] / 255; cnt += 1 }
      }
      const weight = cnt > 0 ? sum / cnt : 0
      const role = weight >= 0.6 ? 2 : weight >= 0.14 ? 1 : 0
      if (role === 0 && cols * rows > 3400 && (row + col) % 2 === 1) continue
      const mass = role === 2 ? 0.88 + Math.random() * 0.52 : role === 1 ? 0.56 + Math.random() * 0.44 : 0.46 + Math.random() * 0.36
      templates.push({ hx: px, hy: py, weight, role, mass, drag: 0.948 + Math.random() * 0.026, phase: Math.random() * Math.PI * 2, swirlBias: (Math.random() - 0.5) * 1.4 })
    }
  }
  if (PARTICLE_CACHE.size >= MAX_CACHE) PARTICLE_CACHE.delete(PARTICLE_CACHE.keys().next().value)
  PARTICLE_CACHE.set(key, { step, templates })
  return { particles: cloneTemplates(templates), step }
}

function createScatterField(width, height) {
  const minDim = Math.min(width, height), sign = () => (Math.random() < 0.5 ? 1 : -1)
  const vortices = Array.from({ length: 2 + Math.floor(Math.random() * 3) }, () => ({
    x: width * (-0.08 + Math.random() * 1.16), y: height * (-0.12 + Math.random() * 1.24),
    radial: (Math.random() < 0.28 ? -1 : 1) * (10 + Math.random() * 20),
    swirl: (Math.random() < 0.5 ? -1 : 1) * (14 + Math.random() * 26),
    sigma: minDim * (0.26 + Math.random() * 0.58),
  }))
  const gustA = Math.random() * Math.PI * 2, gustM = 2.8 + Math.random() * 8.5, waveA = Math.random() * Math.PI * 2
  return {
    startTime: performance.now(), vortices,
    gustX: Math.cos(gustA) * gustM, gustY: Math.sin(gustA) * gustM,
    shearDirX: Math.cos(waveA), shearDirY: Math.sin(waveA),
    shearAmp: sign() * (4.5 + Math.random() * 8.5), shearFreq: 0.008 + Math.random() * 0.016, shearPhase: Math.random() * Math.PI * 2,
    kx1: (0.0055 + Math.random() * 0.009) * sign(), ky1: (0.0055 + Math.random() * 0.009) * sign(),
    kx2: (0.011 + Math.random() * 0.014) * sign(), ky2: (0.011 + Math.random() * 0.014) * sign(),
    p1: Math.random() * Math.PI * 2, p2: Math.random() * Math.PI * 2, p3: Math.random() * Math.PI * 2,
    curlGain: 0.42 + Math.random() * 0.42, wavefrontMode: Math.floor(Math.random() * 4), wavefrontAngle: Math.random() * Math.PI * 2,
  }
}

function applyScatterImpulse(particles, field, width, height) {
  const maxSpan = Math.max(1, Math.hypot(width, height)), v0 = field.vortices[0]
  const wfCos = Math.cos(field.wavefrontAngle), wfSin = Math.sin(field.wavefrontAngle)
  for (const p of particles) {
    let fx = field.gustX, fy = field.gustY
    for (const vt of field.vortices) {
      const dx = p.x - vt.x, dy = p.y - vt.y, dSq = dx * dx + dy * dy + 16, invD = 1 / Math.sqrt(dSq)
      const f = Math.exp(-dSq / (2 * vt.sigma * vt.sigma)), nx = dx * invD, ny = dy * invD
      fx += (nx * vt.radial - ny * vt.swirl) * f
      fy += (ny * vt.radial + nx * vt.swirl) * f
    }
    const sf = Math.sin(((p.hx - width * 0.5) * field.shearDirX + (p.hy - height * 0.5) * field.shearDirY) * field.shearFreq + field.shearPhase) * field.shearAmp
    fx += -field.shearDirY * sf; fy += field.shearDirX * sf
    const ja = Math.random() * Math.PI * 2, jm = (p.role > 0 ? 1.8 : 1) * (0.4 + Math.random() * 2.4), sc = (p.role > 0 ? 1 : 0.45) / p.mass
    p.vx += (fx + Math.cos(ja) * jm) * sc; p.vy += (fy + Math.sin(ja) * jm) * sc
    const sp = Math.hypot(p.vx, p.vy), maxSp = p.role > 0 ? 34 : 18
    if (sp > maxSp) { p.vx *= maxSp / sp; p.vy *= maxSp / sp }
    let order = Math.random()
    if (field.wavefrontMode === 0) order = Math.min(1, Math.hypot(p.hx - v0.x, p.hy - v0.y) / (maxSpan * 0.85))
    else if (field.wavefrontMode === 1) order = 1 - Math.min(1, Math.hypot(p.hx - v0.x, p.hy - v0.y) / (maxSpan * 0.85))
    else if (field.wavefrontMode === 2) order = clamp((((p.hx - width * 0.5) * wfCos + (p.hy - height * 0.5) * wfSin) / (maxSpan * 0.55)) * 0.5 + 0.5, 0, 1)
    p.returnDelay = 1.15 + order * 1.05 + Math.random() * 0.45
    p.returnDuration = 2.25 + Math.random() * 1.15
  }
}

export default function PixelFlowField({
  text = 'WALLPULL', cellSize = 0, isDark = false, accentColor = '#7c3aed', interactive = true,
  turbulent = false, scatterSignal = 0, verticalOffsetRatio = 0, fontScale = 1, className = '', children = null,
}) {
  const containerRef = useRef(null), canvasRef = useRef(null), particlesRef = useRef([]), stepRef = useRef(8)
  const sizeRef = useRef({ width: 300, height: 150 }), pointerRef = useRef({ active: false, x: 0, y: 0, vx: 0, vy: 0 })
  const scatterRef = useRef(null), lastScatterRef = useRef(scatterSignal), visibleRef = useRef(true)
  const reduceMotion = useReducedMotion()

  const palette = useMemo(() => resolvePixelFlowPalette({ isDark, accentColor }), [accentColor, isDark])
  const paletteRef = useRef(palette), turbulentRef = useRef(turbulent), interactiveRef = useRef(interactive), redrawRef = useRef(null), wakeRef = useRef(null)
  paletteRef.current = palette; turbulentRef.current = turbulent; interactiveRef.current = interactive

  useEffect(() => {
    redrawRef.current?.()
  }, [palette, reduceMotion])

  useEffect(() => {
    if (turbulent) wakeRef.current?.()
  }, [turbulent])

  useEffect(() => {
    if (scatterSignal === lastScatterRef.current) return
    lastScatterRef.current = scatterSignal
    if (reduceMotion) return
    const { width, height } = sizeRef.current
    const field = createScatterField(width, height)
    scatterRef.current = field
    applyScatterImpulse(particlesRef.current, field, width, height)
    wakeRef.current?.()
  }, [reduceMotion, scatterSignal])

  useEffect(() => {
    const container = containerRef.current, canvas = canvasRef.current, ctx = canvas?.getContext('2d')
    if (!container || !canvas || !ctx) return undefined

    let width = 0, height = 0, cornerRadius = 0, dpr = 1, rafId = 0, lastNow = performance.now(), disposed = false, pageVisible = !document.hidden

    const rebuildField = () => {
      width = Math.max(120, Math.round(container.clientWidth || container.getBoundingClientRect().width))
      height = Math.max(80, Math.round(container.clientHeight || container.getBoundingClientRect().height))
      cornerRadius = parseFloat(getComputedStyle(container).borderTopLeftRadius) || 0
      sizeRef.current = { width, height }
      dpr = Math.min(window.devicePixelRatio || 1, 2)
      canvas.width = Math.round(width * dpr); canvas.height = Math.round(height * dpr)
      const sampled = sampleTextParticles({ width, height, text, cellSize, verticalOffsetRatio, fontScale })
      particlesRef.current = sampled.particles; stepRef.current = sampled.step; scatterRef.current = null
    }

    const drawParticles = (targetCtx, pal, targetW, targetH, targetDpr) => {
      const step = stepRef.current, particles = particlesRef.current
      targetCtx.setTransform(targetDpr, 0, 0, targetDpr, 0, 0)
      targetCtx.clearRect(0, 0, targetW, targetH)
      targetCtx.globalAlpha = 1; targetCtx.fillStyle = pal.ambient
      const ambSz = Math.max(1.5, step * 0.19), ambHalf = ambSz * 0.5
      for (const p of particles) if (p.role === 0) targetCtx.fillRect(p.x - ambHalf, p.y - ambHalf, ambSz, ambSz)
      targetCtx.fillStyle = pal.accent
      targetCtx.globalAlpha = 0.78
      targetCtx.beginPath()
      if (typeof targetCtx.roundRect === 'function') {
        for (const p of particles) {
          if (p.role !== 1) continue
          const sz = step * (0.46 + p.weight * 0.36), half = sz * 0.5
          targetCtx.roundRect(p.x - half, p.y - half, sz, sz, Math.max(0.8, sz * 0.22))
        }
      } else {
        for (const p of particles) {
          if (p.role !== 1) continue
          const sz = step * (0.46 + p.weight * 0.36), half = sz * 0.5
          targetCtx.rect(p.x - half, p.y - half, sz, sz)
        }
      }
      targetCtx.fill()
      targetCtx.globalAlpha = 1; targetCtx.fillStyle = pal.ink
      const coreSz = step * 0.74, coreHalf = coreSz * 0.5, coreR = Math.max(0.8, coreSz * 0.22)
      targetCtx.beginPath()
      if (typeof targetCtx.roundRect === 'function') {
        for (const p of particles) if (p.role === 2) targetCtx.roundRect(p.x - coreHalf, p.y - coreHalf, coreSz, coreSz, coreR)
      } else {
        for (const p of particles) if (p.role === 2) targetCtx.rect(p.x - coreHalf, p.y - coreHalf, coreSz, coreSz)
      }
      targetCtx.fill()
    }

    const renderFrame = now => {
      const dt = clamp((now - lastNow) / 1000, 0.004, 0.033)
      lastNow = now
      const step60 = dt * 60, t = now * 0.001, pal = paletteRef.current, isTurb = turbulentRef.current
      const step = stepRef.current, particles = particlesRef.current, ptr = pointerRef.current, sf = scatterRef.current
      const elapsed = sf ? Math.max(0, (now - sf.startTime) / 1000) : -1
      const inScatter = Boolean(sf && elapsed < 8.5)
      if (sf && elapsed >= 8.5) scatterRef.current = null

      const repelR = clamp(width * 0.17, 82, 154), repelSq = repelR * repelR, rPad = Math.max(0.5, step * 0.25)
      const halfW = width * 0.5, halfH = height * 0.5
      const bx = Math.max(1, halfW - rPad), by = Math.max(1, halfH - rPad)
      const cr = clamp(cornerRadius - rPad, 0, Math.min(bx, by))
      const innerX = bx - cr, innerY = by - cr
      const curlDecay = inScatter ? Math.exp(-elapsed * 0.62) * sf.curlGain : 0

      if (!reduceMotion) {
        for (const p of particles) {
          if (interactiveRef.current && ptr.active) {
            const dx = p.x - ptr.x, dy = p.y - ptr.y, dSq = dx * dx + dy * dy
            if (dSq < repelSq && dSq > 0.01) {
              const d = Math.sqrt(dSq), f = 1 - d / repelR, imp = (f * f * (p.role > 0 ? 2.4 : 1.5)) / p.mass, nx = dx / d, ny = dy / d
              p.vx += (nx * imp - ny * imp * 0.36 + ptr.vx * 0.055 * f) * step60
              p.vy += (ny * imp + nx * imp * 0.36 + ptr.vy * 0.055 * f) * step60
            }
          }
          if (inScatter && sf) {
            if (curlDecay > 0.012) {
              const a1 = p.x * sf.kx1 + sf.p1 + t * 0.85, b1 = p.y * sf.ky1 + sf.p2 - t * 0.68, c2 = p.x * sf.kx2 - p.y * sf.ky2 + sf.p3 + t * 1.12
              const dPsiDy = -Math.sin(a1) * Math.sin(b1) * sf.ky1 + 0.55 * Math.sin(c2) * sf.ky2
              const dPsiDx = Math.cos(a1) * Math.cos(b1) * sf.kx1 - 0.55 * Math.sin(c2) * sf.kx2
              const cs = (curlDecay / Math.max(0.005, Math.abs(sf.kx1) + Math.abs(sf.ky1)) * (p.role > 0 ? 0.52 : 0.32)) / p.mass
              p.vx += dPsiDy * cs * step60; p.vy += -dPsiDx * cs * step60
            }
            if (elapsed >= p.returnDelay) {
              const prog = smootherstep(p.returnDelay, p.returnDelay + p.returnDuration, elapsed)
              const k = (p.role === 2 ? 0.029 : p.role === 1 ? 0.025 : 0.022) * prog
              const dx = p.hx - p.x, dy = p.hy - p.y, orbit = Math.sin(prog * Math.PI) * 0.0055 * p.swirlBias
              p.vx += (dx * k - dy * orbit) * step60; p.vy += (dy * k + dx * orbit) * step60
              const damp = Math.pow(Math.max(0.84, p.drag - prog * 0.065), step60)
              p.vx *= damp; p.vy *= damp
            } else { const damp = Math.pow(p.drag, step60); p.vx *= damp; p.vy *= damp }
          } else {
            const amp = p.role === 0 ? (isTurb ? 4.4 : 1.7) : isTurb ? (p.role === 1 ? 6.8 : 5) : p.role === 1 ? 0.55 : 0.3
            const freq = isTurb ? 2.1 : 0.85, ang = Math.sin(p.hx * 0.011 + t * freq) + Math.cos(p.hy * 0.013 - t * freq * 0.78)
            const k = p.role === 2 ? 0.032 : p.role === 1 ? 0.028 : 0.026, damp = Math.pow(0.895, step60)
            p.vx = (p.vx + (p.hx + Math.cos(ang + p.phase) * amp - p.x) * k * step60) * damp
            p.vy = (p.vy + (p.hy + Math.sin(ang + p.phase) * amp - p.y) * k * step60) * damp
          }
          p.x += p.vx * step60; p.y += p.vy * step60
          const rest = 0.36 + (Math.sin(p.phase * 1.7) * 0.5 + 0.5) * 0.24
          const lx = p.x - halfW, ly = p.y - halfH
          const ax = Math.abs(lx), ay = Math.abs(ly)
          if (ax <= innerX || ay <= innerY) {
            if (p.x < rPad) { p.x = rPad; p.vx = Math.abs(p.vx) * rest; p.vy *= 0.9 }
            else if (p.x > width - rPad) { p.x = width - rPad; p.vx = -Math.abs(p.vx) * rest; p.vy *= 0.9 }
            if (p.y < rPad) { p.y = rPad; p.vy = Math.abs(p.vy) * rest; p.vx *= 0.9 }
            else if (p.y > height - rPad) { p.y = height - rPad; p.vy = -Math.abs(p.vy) * rest; p.vx *= 0.9 }
          } else {
            const dx = ax - innerX, dy = ay - innerY
            const dist = Math.hypot(dx, dy)
            if (dist > cr && dist > 1e-4) {
              const sx = lx < 0 ? -1 : 1, sy = ly < 0 ? -1 : 1
              const nx = (dx / dist) * sx, ny = (dy / dist) * sy
              p.x = halfW + sx * innerX + nx * cr
              p.y = halfH + sy * innerY + ny * cr
              const vn = p.vx * nx + p.vy * ny
              if (vn > 0) {
                p.vx -= (1 + rest) * vn * nx
                p.vy -= (1 + rest) * vn * ny
              }
              p.vx *= 0.9; p.vy *= 0.9
            }
          }
        }
      } else { for (const p of particles) { p.x = p.hx; p.y = p.hy } }

      drawParticles(ctx, pal, width, height, dpr)

      const pd = Math.pow(0.8, step60)
      ptr.vx *= pd; ptr.vy *= pd
    }

    // Allow lake-ripple theme transitions to snapshot exact target-theme dot colors (no blank/inverted flash).
    canvas.__wpRepaintTheme = (isDarkWave, nextAccent, dstCanvas) => {
      if (!dstCanvas || width <= 0 || height <= 0) return false
      dstCanvas.width = canvas.width
      dstCanvas.height = canvas.height
      const dctx = dstCanvas.getContext('2d')
      if (!dctx) return false
      const wavePal = resolvePixelFlowPalette({ isDark: isDarkWave, accentColor: nextAccent || paletteRef.current.accent })
      drawParticles(dctx, wavePal, width, height, dpr)
      if (dstCanvas.parentElement) {
        dstCanvas.parentElement.style.backgroundColor = wavePal.surface
        dstCanvas.parentElement.style.borderColor = wavePal.border
      }
      return true
    }

    const stopLoop = () => { if (rafId) { cancelAnimationFrame(rafId); rafId = 0 } }
    let lastDrawAt = 0
    const isSettled = () => {
      if (pointerRef.current.active || Boolean(scatterRef.current) || turbulentRef.current) return false
      for (const p of particlesRef.current) {
        if (Math.abs(p.x - p.hx) > 0.2 || Math.abs(p.y - p.hy) > 0.2 || Math.abs(p.vx) > 0.08 || Math.abs(p.vy) > 0.08) return false
      }
      return true
    }
    const tick = now => {
      if (disposed || !visibleRef.current || !pageVisible) { rafId = 0; return }
      const active = pointerRef.current.active || Boolean(scatterRef.current) || turbulentRef.current
      const minGap = active ? 16 : 33
      if (now - lastDrawAt >= minGap) {
        lastDrawAt = now
        renderFrame(now)
        // Sleep rAF completely once particles rest so Settings/Empty screens idle at 0% CPU
        if (!active && isSettled()) { rafId = 0; return }
      }
      rafId = reduceMotion ? 0 : requestAnimationFrame(tick)
    }
    const startLoop = () => { if (disposed || !visibleRef.current || !pageVisible) return; lastNow = performance.now(); lastDrawAt = 0; if (reduceMotion) renderFrame(lastNow); else if (!rafId) rafId = requestAnimationFrame(tick) }
    wakeRef.current = startLoop
    redrawRef.current = () => { if (!disposed && visibleRef.current && pageVisible) renderFrame(performance.now()) }

    const bootRaf = requestAnimationFrame(() => { if (!disposed) { rebuildField(); startLoop() } })
    let resizeTimer = 0
    const resizeObserver = new ResizeObserver(() => {
      const nw = Math.max(120, Math.round(container.clientWidth || container.getBoundingClientRect().width))
      const nh = Math.max(80, Math.round(container.clientHeight || container.getBoundingClientRect().height))
      if (nw === width && nh === height) return
      globalThis.clearTimeout(resizeTimer)
      resizeTimer = globalThis.setTimeout(() => { if (!disposed) { rebuildField(); renderFrame(performance.now()); startLoop() } }, 60)
    })
    resizeObserver.observe(container)

    const intersectionObserver = new IntersectionObserver(entries => { visibleRef.current = Boolean(entries[0]?.isIntersecting); if (visibleRef.current) startLoop(); else stopLoop() }, { threshold: 0.02 })
    intersectionObserver.observe(container)

    const onVis = () => { pageVisible = !document.hidden; if (pageVisible) startLoop(); else stopLoop() }
    document.addEventListener('visibilitychange', onVis)
    if (document.fonts?.ready && document.fonts.status !== 'loaded') {
      document.fonts.ready.then(() => { if (!disposed) { PARTICLE_CACHE.clear(); rebuildField(); renderFrame(performance.now()) } })
    }

    return () => {
      disposed = true; delete canvas.__wpRepaintTheme; redrawRef.current = null; wakeRef.current = null; cancelAnimationFrame(bootRaf); stopLoop(); globalThis.clearTimeout(resizeTimer)
      resizeObserver.disconnect(); intersectionObserver.disconnect(); document.removeEventListener('visibilitychange', onVis)
    }
  }, [cellSize, fontScale, reduceMotion, text, verticalOffsetRatio])

  return (
    <div
      ref={containerRef}
      onPointerMove={e => {
        if (!interactive || !containerRef.current) return
        const c = containerRef.current, r = c.getBoundingClientRect()
        if (!r.width || !r.height) return
        const nx = (e.clientX - r.left) * ((c.clientWidth || r.width) / r.width)
        const ny = (e.clientY - r.top) * ((c.clientHeight || r.height) / r.height)
        const prev = pointerRef.current
        pointerRef.current = { active: true, x: nx, y: ny, vx: prev.active ? clamp(nx - prev.x, -24, 24) : 0, vy: prev.active ? clamp(ny - prev.y, -24, 24) : 0 }
        wakeRef.current?.()
      }}
      onPointerLeave={() => { pointerRef.current = { active: false, x: 0, y: 0, vx: 0, vy: 0 }; wakeRef.current?.() }}
      style={{ backgroundColor: palette.surface, borderColor: palette.border }}
      className={`relative overflow-hidden select-none border ${className}`.trim()}
    >
      <canvas ref={canvasRef} aria-hidden="true" className="pointer-events-none absolute inset-0 h-full w-full" />
      {children ? <div className="relative z-10 h-full w-full">{children}</div> : null}
    </div>
  )
}
