import { useEffect, useMemo, useRef } from 'react'
import { useReducedMotion } from 'motion/react'
import { resolvePixelFlowPalette } from '../../utils/pixelFlowConfig.js'

function drawRoundedSquare(ctx, x, y, size, radius) {
  if (size <= 0.5) return
  const half = size * 0.5
  const left = x - half
  const top = y - half
  const r = Math.min(radius, half)
  ctx.beginPath()
  ctx.moveTo(left + r, top)
  ctx.arcTo(left + size, top, left + size, top + size, r)
  ctx.arcTo(left + size, top + size, left, top + size, r)
  ctx.arcTo(left, top + size, left, top, r)
  ctx.arcTo(left, top, left + size, top, r)
  ctx.closePath()
  ctx.fill()
}

function smootherstep(edge0, edge1, x) {
  if (edge1 <= edge0) return x >= edge1 ? 1 : 0
  const t = Math.max(0, Math.min(1, (x - edge0) / (edge1 - edge0)))
  return t * t * t * (t * (t * 6 - 15) + 10)
}

const PARTICLE_TEMPLATE_CACHE = new Map()
const MAX_PARTICLE_CACHE = 8

function cloneParticleTemplates(templates) {
  const out = new Array(templates.length)
  for (let i = 0; i < templates.length; i += 1) {
    const t = templates[i]
    out[i] = {
      hx: t.hx,
      hy: t.hy,
      x: t.hx,
      y: t.hy,
      vx: 0,
      vy: 0,
      weight: t.weight,
      role: t.role,
      mass: t.mass,
      drag: t.drag,
      phase: t.phase,
      swirlBias: t.swirlBias,
      returnDelay: 0,
      returnDuration: 2.2,
    }
  }
  return out
}

function sampleTextParticles({
  width,
  height,
  text,
  cellSize,
  verticalOffsetRatio,
  fontScale,
}) {
  const safeW = Math.max(120, Math.floor(width))
  const safeH = Math.max(80, Math.floor(height))
  const label = String(text || 'WALLPULL').trim() || 'WALLPULL'
  const cacheKey = `${label}|${safeW}x${safeH}|${cellSize}|${verticalOffsetRatio}|${fontScale}`
  const cached = PARTICLE_TEMPLATE_CACHE.get(cacheKey)
  if (cached) {
    return { particles: cloneParticleTemplates(cached.templates), step: cached.step, fromCache: true }
  }

  // Adapt grid density slightly for longer custom device aliases so characters stay crisp.
  const baseStep = cellSize || Math.max(6, Math.min(10, safeH / 24))
  const lengthFactor = label.length > 12 ? Math.max(0.72, 12 / label.length) : 1
  const step = Math.max(4, Math.min(12, Math.round(baseStep * lengthFactor)))

  const offscreen = document.createElement('canvas')
  offscreen.width = safeW
  offscreen.height = safeH
  const octx = offscreen.getContext('2d', { willReadFrequently: true })
  if (!octx) return { particles: [], step }

  const fontFamily = '"MiSans VF", "Segoe UI", system-ui, sans-serif'
  const baseFont = Math.min(safeH * 0.54, safeW * 0.22) * fontScale
  octx.font = `800 ${Math.round(baseFont)}px ${fontFamily}`
  const measured = Math.max(1, octx.measureText(label).width)
  const targetWidth = safeW * 0.78
  const maxHeightFont = safeH * (label.length <= 4 ? 0.50 : 0.56)
  const fittedSize = Math.max(18, Math.min(maxHeightFont, baseFont * (targetWidth / measured)))

  octx.clearRect(0, 0, safeW, safeH)
  octx.fillStyle = '#000000'
  octx.font = `800 ${Math.round(fittedSize)}px ${fontFamily}`
  octx.textAlign = 'center'
  octx.textBaseline = 'middle'
  octx.fillText(label, safeW * 0.5, safeH * (0.5 + verticalOffsetRatio))

  const imgData = octx.getImageData(0, 0, safeW, safeH).data
  const cols = Math.floor(safeW / step)
  const rows = Math.floor(safeH / step)
  const offsetX = (safeW - (cols - 1) * step) * 0.5
  const offsetY = (safeH - (rows - 1) * step) * 0.5
  const sampleDelta = Math.max(1, Math.floor(step * 0.3))
  const particles = []

  for (let row = 0; row < rows; row += 1) {
    const py = offsetY + row * step
    const iy = Math.min(safeH - 1, Math.max(0, Math.round(py)))
    for (let col = 0; col < cols; col += 1) {
      const px = offsetX + col * step
      const ix = Math.min(safeW - 1, Math.max(0, Math.round(px)))

      let sumAlpha = 0
      let count = 0
      for (let dy = -sampleDelta; dy <= sampleDelta; dy += sampleDelta) {
        const sy = Math.min(safeH - 1, Math.max(0, iy + dy))
        for (let dx = -sampleDelta; dx <= sampleDelta; dx += sampleDelta) {
          const sx = Math.min(safeW - 1, Math.max(0, ix + dx))
          sumAlpha += imgData[(sy * safeW + sx) * 4 + 3] / 255
          count += 1
        }
      }
      const weight = count > 0 ? sumAlpha / count : 0
      const role = weight >= 0.60 ? 2 : weight >= 0.14 ? 1 : 0

      if (role === 0 && (cols * rows > 3400) && ((row + col) % 2 === 1)) {
        continue
      }

      const mass = role === 2
        ? 0.88 + Math.random() * 0.52
        : role === 1
          ? 0.56 + Math.random() * 0.44
          : 0.46 + Math.random() * 0.36

      particles.push({
        hx: px,
        hy: py,
        x: px,
        y: py,
        vx: 0,
        vy: 0,
        weight,
        role,
        mass,
        drag: 0.948 + Math.random() * 0.026,
        phase: Math.random() * Math.PI * 2,
        swirlBias: (Math.random() - 0.5) * 1.4,
        returnDelay: 0,
        returnDuration: 2.2,
      })
    }
  }

  if (PARTICLE_TEMPLATE_CACHE.size >= MAX_PARTICLE_CACHE) {
    const oldestKey = PARTICLE_TEMPLATE_CACHE.keys().next().value
    if (oldestKey !== undefined) PARTICLE_TEMPLATE_CACHE.delete(oldestKey)
  }
  PARTICLE_TEMPLATE_CACHE.set(cacheKey, {
    step,
    templates: particles.map(p => ({
      hx: p.hx,
      hy: p.hy,
      weight: p.weight,
      role: p.role,
      mass: p.mass,
      drag: p.drag,
      phase: p.phase,
      swirlBias: p.swirlBias,
    })),
  })

  return { particles, step, fromCache: false }
}

function createRandomScatterField(width, height) {
  const minDim = Math.min(width, height)
  const vortexCount = 2 + Math.floor(Math.random() * 3) // 2 to 4 unique vortices per click
  const vortices = []

  for (let i = 0; i < vortexCount; i += 1) {
    vortices.push({
      x: width * (-0.08 + Math.random() * 1.16),
      y: height * (-0.12 + Math.random() * 1.24),
      radial: (Math.random() < 0.28 ? -1 : 1) * (10 + Math.random() * 20),
      swirl: (Math.random() < 0.5 ? -1 : 1) * (14 + Math.random() * 26),
      sigma: minDim * (0.26 + Math.random() * 0.58),
    })
  }

  const gustAngle = Math.random() * Math.PI * 2
  const gustMag = 2.8 + Math.random() * 8.5
  const waveAngle = Math.random() * Math.PI * 2

  return {
    startTime: performance.now(),
    vortices,
    gustX: Math.cos(gustAngle) * gustMag,
    gustY: Math.sin(gustAngle) * gustMag,
    shearDirX: Math.cos(waveAngle),
    shearDirY: Math.sin(waveAngle),
    shearAmp: (Math.random() < 0.5 ? -1 : 1) * (4.5 + Math.random() * 8.5),
    shearFreq: (0.008 + Math.random() * 0.016),
    shearPhase: Math.random() * Math.PI * 2,
    // Unique divergence-free 2D curl-flow parameters for the drift phase
    kx1: (0.0055 + Math.random() * 0.009) * (Math.random() < 0.5 ? 1 : -1),
    ky1: (0.0055 + Math.random() * 0.009) * (Math.random() < 0.5 ? 1 : -1),
    kx2: (0.011 + Math.random() * 0.014) * (Math.random() < 0.5 ? 1 : -1),
    ky2: (0.011 + Math.random() * 0.014) * (Math.random() < 0.5 ? 1 : -1),
    p1: Math.random() * Math.PI * 2,
    p2: Math.random() * Math.PI * 2,
    p3: Math.random() * Math.PI * 2,
    curlGain: 0.42 + Math.random() * 0.42,
    wavefrontMode: Math.floor(Math.random() * 4),
    wavefrontAngle: Math.random() * Math.PI * 2,
  }
}

function applyScatterImpulse(particles, field, width, height) {
  const maxSpan = Math.max(1, Math.hypot(width, height))
  const primaryVortex = field.vortices[0]
  const wfCos = Math.cos(field.wavefrontAngle)
  const wfSin = Math.sin(field.wavefrontAngle)

  for (let i = 0; i < particles.length; i += 1) {
    const p = particles[i]
    let fx = field.gustX
    let fy = field.gustY

    for (let v = 0; v < field.vortices.length; v += 1) {
      const vt = field.vortices[v]
      const dx = p.x - vt.x
      const dy = p.y - vt.y
      const distSq = dx * dx + dy * dy + 16
      const dist = Math.sqrt(distSq)
      const invDist = 1 / dist
      const falloff = Math.exp(-distSq / (2 * vt.sigma * vt.sigma))
      const nx = dx * invDist
      const ny = dy * invDist
      // Radial blast + tangential vortex swirl
      fx += (nx * vt.radial - ny * vt.swirl) * falloff
      fy += (ny * vt.radial + nx * vt.swirl) * falloff
    }

    // Smooth non-uniform shear wave across the text so letters tear apart organically
    const proj = (p.hx - width * 0.5) * field.shearDirX + (p.hy - height * 0.5) * field.shearDirY
    const shearForce = Math.sin(proj * field.shearFreq + field.shearPhase) * field.shearAmp
    fx += -field.shearDirY * shearForce
    fy += field.shearDirX * shearForce

    // Unique per-particle thermal jitter (Box-Muller-like irregular spread)
    const jitterAngle = Math.random() * Math.PI * 2
    const jitterMag = (p.role > 0 ? 1.8 : 1.0) * (0.4 + Math.random() * 2.4)
    fx += Math.cos(jitterAngle) * jitterMag
    fy += Math.sin(jitterAngle) * jitterMag

    const scale = (p.role > 0 ? 1 : 0.45) / p.mass
    p.vx += fx * scale
    p.vy += fy * scale

    // Clamp extreme velocities so particles remain fluid and visible inside the canvas
    const speed = Math.hypot(p.vx, p.vy)
    const maxSpeed = p.role > 0 ? 34 : 18
    if (speed > maxSpeed) {
      const ratio = maxSpeed / speed
      p.vx *= ratio
      p.vy *= ratio
    }

    // Staggered organic return timings so pixels never snap back uniformly
    let order = Math.random()
    if (field.wavefrontMode === 0) {
      order = Math.min(1, Math.hypot(p.hx - primaryVortex.x, p.hy - primaryVortex.y) / (maxSpan * 0.85))
    } else if (field.wavefrontMode === 1) {
      order = 1 - Math.min(1, Math.hypot(p.hx - primaryVortex.x, p.hy - primaryVortex.y) / (maxSpan * 0.85))
    } else if (field.wavefrontMode === 2) {
      const sweep = ((p.hx - width * 0.5) * wfCos + (p.hy - height * 0.5) * wfSin) / (maxSpan * 0.55)
      order = Math.max(0, Math.min(1, sweep * 0.5 + 0.5))
    }

    p.returnDelay = 1.15 + order * 1.05 + Math.random() * 0.45
    p.returnDuration = 2.25 + Math.random() * 1.15
  }
}

export default function PixelFlowField({
  text = 'WALLPULL',
  cellSize = 0,
  isDark = false,
  accentColor = '#7c3aed',
  interactive = true,
  turbulent = false,
  scatterSignal = 0,
  verticalOffsetRatio = 0,
  fontScale = 1,
  className = '',
  children = null,
}) {
  const containerRef = useRef(null)
  const canvasRef = useRef(null)
  const particlesRef = useRef([])
  const stepRef = useRef(8)
  const sizeRef = useRef({ width: 300, height: 150 })
  const pointerRef = useRef({ active: false, x: 0, y: 0, vx: 0, vy: 0 })
  const scatterFieldRef = useRef(null)
  const lastScatterRef = useRef(scatterSignal)
  const visibleRef = useRef(true)
  const reduceMotion = useReducedMotion()

  const palette = useMemo(
    () => resolvePixelFlowPalette({ isDark, accentColor }),
    [accentColor, isDark],
  )
  const paletteRef = useRef(palette)
  const turbulentRef = useRef(turbulent)
  const interactiveRef = useRef(interactive)

  useEffect(() => {
    paletteRef.current = palette
  }, [palette])

  useEffect(() => {
    turbulentRef.current = turbulent
  }, [turbulent])

  useEffect(() => {
    interactiveRef.current = interactive
  }, [interactive])

  useEffect(() => {
    if (scatterSignal === lastScatterRef.current) return
    lastScatterRef.current = scatterSignal
    if (reduceMotion) return
    const { width, height } = sizeRef.current
    const field = createRandomScatterField(width, height)
    scatterFieldRef.current = field
    applyScatterImpulse(particlesRef.current, field, width, height)
  }, [reduceMotion, scatterSignal])

  useEffect(() => {
    const container = containerRef.current
    const canvas = canvasRef.current
    if (!container || !canvas) return undefined
    const ctx = canvas.getContext('2d')
    if (!ctx) return undefined

    let width = 0
    let height = 0
    let dpr = 1
    let rafId = 0
    let lastNow = performance.now()
    let disposed = false
    let pageVisible = typeof document === 'undefined' ? true : document.visibilityState !== 'hidden'

    const rebuildField = () => {
      const layoutW = container.clientWidth || Math.round(container.getBoundingClientRect().width)
      const layoutH = container.clientHeight || Math.round(container.getBoundingClientRect().height)
      width = Math.max(120, Math.round(layoutW))
      height = Math.max(80, Math.round(layoutH))
      sizeRef.current = { width, height }
      dpr = Math.min(window.devicePixelRatio || 1, 2)
      canvas.width = Math.round(width * dpr)
      canvas.height = Math.round(height * dpr)

      const sampled = sampleTextParticles({
        width,
        height,
        text,
        cellSize,
        verticalOffsetRatio,
        fontScale,
      })
      particlesRef.current = sampled.particles
      stepRef.current = sampled.step
      scatterFieldRef.current = null
    }

    const renderFrame = now => {
      const dt = Math.min(0.033, Math.max(0.004, (now - lastNow) / 1000))
      lastNow = now
      const step60 = dt * 60
      const t = now * 0.001

      const currentPalette = paletteRef.current
      const isTurbulent = turbulentRef.current
      const step = stepRef.current
      const particles = particlesRef.current
      const pointer = pointerRef.current
      const scatterField = scatterFieldRef.current
      // Clamp elapsed >= 0 because rAF's frame timestamp can trail event-time performance.now() by <1ms.
      const scatterElapsed = scatterField ? Math.max(0, (now - scatterField.startTime) / 1000) : -1
      const inScatter = Boolean(scatterField && scatterElapsed < 8.5)
      if (scatterField && scatterElapsed >= 8.5) {
        scatterFieldRef.current = null
      }

      const repelRadius = Math.max(82, Math.min(154, width * 0.17))
      const repelRadiusSq = repelRadius * repelRadius
      const pad = Math.max(4, step * 0.6)
      const curlDecay = inScatter ? Math.exp(-scatterElapsed * 0.62) * scatterField.curlGain : 0

      ctx.setTransform(dpr, 0, 0, dpr, 0, 0)
      ctx.clearRect(0, 0, width, height)

      // Update physics once per particle, then batch-draw by layer for speed
      if (!reduceMotion) {
        for (let i = 0; i < particles.length; i += 1) {
          const p = particles[i]

          // Pointer fluid wake interaction
          if (interactiveRef.current && pointer.active) {
            const dx = p.x - pointer.x
            const dy = p.y - pointer.y
            const distSq = dx * dx + dy * dy
            if (distSq < repelRadiusSq && distSq > 0.01) {
              const dist = Math.sqrt(distSq)
              const falloff = 1 - dist / repelRadius
              const impulse = falloff * falloff * (p.role > 0 ? 2.4 : 1.5) / p.mass
              const nx = dx / dist
              const ny = dy / dist
              p.vx += (nx * impulse - ny * impulse * 0.36 + pointer.vx * 0.055 * falloff) * step60
              p.vy += (ny * impulse + nx * impulse * 0.36 + pointer.vy * 0.055 * falloff) * step60
            }
          }

          if (inScatter && scatterField) {
            // Divergence-free 2D curl flow field: F = (dPsi/dy, -dPsi/dx)
            if (curlDecay > 0.012) {
              const a1 = p.x * scatterField.kx1 + scatterField.p1 + t * 0.85
              const b1 = p.y * scatterField.ky1 + scatterField.p2 - t * 0.68
              const c2 = p.x * scatterField.kx2 - p.y * scatterField.ky2 + scatterField.p3 + t * 1.12
              const dPsiDy = -Math.sin(a1) * Math.sin(b1) * scatterField.ky1 + 0.55 * Math.sin(c2) * scatterField.ky2
              const dPsiDx = Math.cos(a1) * Math.cos(b1) * scatterField.kx1 - 0.55 * Math.sin(c2) * scatterField.kx2
              const norm = 1 / Math.max(0.005, Math.abs(scatterField.kx1) + Math.abs(scatterField.ky1))
              const curlScale = (curlDecay * norm * (p.role > 0 ? 0.52 : 0.32)) / p.mass
              p.vx += dPsiDy * curlScale * step60
              p.vy += -dPsiDx * curlScale * step60
            }

            // Three-phase organic return: free drift -> gentle curved re-assembly -> settle
            if (scatterElapsed >= p.returnDelay) {
              const progress = smootherstep(
                p.returnDelay,
                p.returnDelay + p.returnDuration,
                scatterElapsed,
              )
              const maxK = p.role === 2 ? 0.029 : p.role === 1 ? 0.025 : 0.022
              const k = maxK * progress
              const dx = p.hx - p.x
              const dy = p.hy - p.y

              // Subtle perpendicular swirl during mid-return creates curved orbital trails
              const orbit = Math.sin(progress * Math.PI) * 0.0055 * p.swirlBias
              p.vx += (dx * k - dy * orbit) * step60
              p.vy += (dy * k + dx * orbit) * step60

              // Increase damping softly as particles approach home to settle without harsh snap
              const dampBase = p.drag - progress * 0.065
              const damp = Math.pow(Math.max(0.84, dampBase), step60)
              p.vx *= damp
              p.vy *= damp
            } else {
              // Pure fluid drag during free-flight phase (zero return pull)
              const damp = Math.pow(p.drag, step60)
              p.vx *= damp
              p.vy *= damp
            }
          } else {
            // Calm resting / gentle checking-update breathing
            const waveAmp = p.role === 0
              ? (isTurbulent ? 4.4 : 1.7)
              : isTurbulent
                ? (p.role === 1 ? 6.8 : 5.0)
                : (p.role === 1 ? 0.55 : 0.30)
            const waveFreq = isTurbulent ? 2.1 : 0.85
            const angle = Math.sin(p.hx * 0.011 + t * waveFreq) + Math.cos(p.hy * 0.013 - t * waveFreq * 0.78)
            const tx = p.hx + Math.cos(angle + p.phase) * waveAmp
            const ty = p.hy + Math.sin(angle + p.phase) * waveAmp

            // Soft spring so pointer wakes drift back unhurriedly
            const k = p.role === 2 ? 0.032 : p.role === 1 ? 0.028 : 0.026
            p.vx += (tx - p.x) * k * step60
            p.vy += (ty - p.y) * k * step60
            const damp = Math.pow(0.895, step60)
            p.vx *= damp
            p.vy *= damp
          }

          p.x += p.vx * step60
          p.y += p.vy * step60

          // Soft elastic containment bounce against canvas boundaries
          if (p.x < pad) {
            p.x = pad
            p.vx = Math.abs(p.vx) * 0.46
            p.vy *= 0.92
          } else if (p.x > width - pad) {
            p.x = width - pad
            p.vx = -Math.abs(p.vx) * 0.46
            p.vy *= 0.92
          }
          if (p.y < pad) {
            p.y = pad
            p.vy = Math.abs(p.vy) * 0.46
            p.vx *= 0.92
          } else if (p.y > height - pad) {
            p.y = height - pad
            p.vy = -Math.abs(p.vy) * 0.46
            p.vx *= 0.92
          }
        }
      } else {
        for (let i = 0; i < particles.length; i += 1) {
          const p = particles[i]
          p.x = p.hx
          p.y = p.hy
        }
      }

      // Layer 0: ambient background dots
      ctx.globalAlpha = 1
      ctx.fillStyle = currentPalette.ambient
      const ambientSize = Math.max(1.5, step * 0.19)
      for (let i = 0; i < particles.length; i += 1) {
        const p = particles[i]
        if (p.role !== 0) continue
        ctx.fillRect(p.x - ambientSize * 0.5, p.y - ambientSize * 0.5, ambientSize, ambientSize)
      }

      // Layer 1: theme-accented edge pixels
      ctx.fillStyle = currentPalette.accent
      for (let i = 0; i < particles.length; i += 1) {
        const p = particles[i]
        if (p.role !== 1) continue
        const size = step * (0.46 + p.weight * 0.36)
        ctx.globalAlpha = Math.min(0.92, 0.42 + p.weight * 0.65)
        drawRoundedSquare(ctx, p.x, p.y, size, Math.max(0.8, size * 0.22))
      }

      // Layer 2: core letterform pixels
      ctx.globalAlpha = 1
      ctx.fillStyle = currentPalette.ink
      const coreSize = step * 0.74
      const coreRadius = Math.max(0.8, coreSize * 0.22)
      for (let i = 0; i < particles.length; i += 1) {
        const p = particles[i]
        if (p.role !== 2) continue
        drawRoundedSquare(ctx, p.x, p.y, coreSize, coreRadius)
      }

      pointer.vx *= Math.pow(0.80, step60)
      pointer.vy *= Math.pow(0.80, step60)
    }

    const stopLoop = () => {
      if (rafId) {
        cancelAnimationFrame(rafId)
        rafId = 0
      }
    }

    const tick = now => {
      if (disposed || !visibleRef.current || !pageVisible) {
        rafId = 0
        return
      }
      renderFrame(now)
      if (!reduceMotion) {
        rafId = requestAnimationFrame(tick)
      } else {
        rafId = 0
      }
    }

    const startLoop = () => {
      if (disposed || !visibleRef.current || !pageVisible) return
      lastNow = performance.now()
      if (reduceMotion) {
        renderFrame(lastNow)
        return
      }
      if (!rafId) {
        rafId = requestAnimationFrame(tick)
      }
    }

    let bootRaf = 0
    const bootLayoutW = container.clientWidth || Math.round(container.getBoundingClientRect().width)
    const bootLayoutH = container.clientHeight || Math.round(container.getBoundingClientRect().height)
    const bootKey = `${String(text || 'WALLPULL').trim() || 'WALLPULL'}|${Math.max(120, Math.floor(Math.max(120, Math.round(bootLayoutW))))}x${Math.max(80, Math.floor(Math.max(80, Math.round(bootLayoutH))))}|${cellSize}|${verticalOffsetRatio}|${fontScale}`
    if (PARTICLE_TEMPLATE_CACHE.has(bootKey)) {
      rebuildField()
      startLoop()
    } else {
      bootRaf = requestAnimationFrame(() => {
        bootRaf = 0
        if (disposed) return
        rebuildField()
        startLoop()
      })
    }

    let resizeTimer = 0
    const resizeObserver = new ResizeObserver(() => {
      const nextW = Math.max(120, Math.round(container.clientWidth || container.getBoundingClientRect().width))
      const nextH = Math.max(80, Math.round(container.clientHeight || container.getBoundingClientRect().height))
      if (nextW === width && nextH === height) return
      if (resizeTimer) globalThis.clearTimeout(resizeTimer)
      resizeTimer = globalThis.setTimeout(() => {
        if (disposed) return
        rebuildField()
        renderFrame(performance.now())
        startLoop()
      }, 60)
    })
    resizeObserver.observe(container)

    const intersectionObserver = new IntersectionObserver(
      entries => {
        const entry = entries[0]
        visibleRef.current = Boolean(entry?.isIntersecting)
        if (visibleRef.current) {
          startLoop()
        } else {
          stopLoop()
        }
      },
      { threshold: 0.02 },
    )
    intersectionObserver.observe(container)

    const handleVisibility = () => {
      pageVisible = document.visibilityState !== 'hidden'
      if (pageVisible) {
        startLoop()
      } else {
        stopLoop()
      }
    }
    document.addEventListener('visibilitychange', handleVisibility)

    if (document.fonts?.ready && document.fonts.status !== 'loaded') {
      document.fonts.ready.then(() => {
        if (disposed) return
        PARTICLE_TEMPLATE_CACHE.clear()
        rebuildField()
        renderFrame(performance.now())
      })
    }

    return () => {
      disposed = true
      if (bootRaf) cancelAnimationFrame(bootRaf)
      stopLoop()
      if (resizeTimer) globalThis.clearTimeout(resizeTimer)
      resizeObserver.disconnect()
      intersectionObserver.disconnect()
      document.removeEventListener('visibilitychange', handleVisibility)
    }
  }, [cellSize, fontScale, reduceMotion, text, verticalOffsetRatio])

  const handlePointerMove = event => {
    if (!interactive) return
    const container = containerRef.current
    if (!container) return
    const rect = container.getBoundingClientRect()
    if (!rect.width || !rect.height) return
    const scaleX = (container.clientWidth || rect.width) / rect.width
    const scaleY = (container.clientHeight || rect.height) / rect.height
    const nextX = (event.clientX - rect.left) * scaleX
    const nextY = (event.clientY - rect.top) * scaleY
    const prev = pointerRef.current
    pointerRef.current = {
      active: true,
      x: nextX,
      y: nextY,
      vx: prev.active ? Math.max(-24, Math.min(24, nextX - prev.x)) : 0,
      vy: prev.active ? Math.max(-24, Math.min(24, nextY - prev.y)) : 0,
    }
  }

  const handlePointerLeave = () => {
    pointerRef.current = { active: false, x: 0, y: 0, vx: 0, vy: 0 }
  }

  return (
    <div
      ref={containerRef}
      onPointerMove={handlePointerMove}
      onPointerLeave={handlePointerLeave}
      style={{
        backgroundColor: palette.surface,
        borderColor: palette.border,
      }}
      className={`relative overflow-hidden select-none border ${className}`.trim()}
    >
      <canvas
        ref={canvasRef}
        aria-hidden="true"
        className="pointer-events-none absolute inset-0 h-full w-full"
      />
      {children ? (
        <div className="relative z-10 h-full w-full">
          {children}
        </div>
      ) : null}
    </div>
  )
}
