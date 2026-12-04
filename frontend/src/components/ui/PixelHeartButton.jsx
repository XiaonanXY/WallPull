import { useCallback, useEffect, useRef } from 'react'
import { useReducedMotion } from 'motion/react'
import useIsDarkTheme from '../../hooks/useIsDarkTheme.js'

// 13x11 pixel heart bitmap with outline, specular highlight & deep edge metadata
const HEART_ROWS = [
  '..XXX...XXX..',
  '.XXXXX.XXXXX.',
  'XXXXXXXXXXXXX',
  'XXXXXXXXXXXXX',
  'XXXXXXXXXXXXX',
  '.XXXXXXXXXXX.',
  '..XXXXXXXXX..',
  '...XXXXXXX...',
  '....XXXXX....',
  '.....XXX.....',
  '......X......',
]

const HEART_PIXELS = (() => {
  const rows = HEART_ROWS.length
  const cols = HEART_ROWS[0].length
  const has = (r, c) => r >= 0 && r < rows && c >= 0 && c < cols && HEART_ROWS[r][c] === 'X'
  const highlights = new Set(['1,2', '1,3', '2,1'])
  const out = []
  for (let r = 0; r < rows; r++) {
    for (let c = 0; c < cols; c++) {
      if (!has(r, c)) continue
      const isOutline = !has(r - 1, c) || !has(r + 1, c) || !has(r, c - 1) || !has(r, c + 1)
      const isDeepEdge = (!has(r, c + 1) || !has(r + 1, c)) && (r >= 3 || c >= 9)
      out.push({
        r,
        c,
        isOutline,
        isHighlight: highlights.has(`${r},${c}`),
        isDeepEdge,
        shimmerSeed: ((r * 31 + c * 17) % 19) / 19,
        diagPos: (c / 12 + r / 10) * 0.5,
      })
    }
  }
  return out
})()

function stepSpring(s, stiffness, damping, dtSec) {
  const dt = Math.min(0.05, Math.max(0.001, dtSec))
  const substeps = Math.max(1, Math.min(8, Math.ceil(dt / 0.008)))
  const h = dt / substeps
  for (let i = 0; i < substeps; i++) {
    const accel = -stiffness * (s.value - s.target) - damping * s.velocity
    s.velocity += accel * h
    s.value += s.velocity * h
  }
}

function springSettled(s) {
  return Math.abs(s.value - s.target) < 0.0008 && Math.abs(s.velocity) < 0.004
}

function lerpRGB(a, b, t) {
  const c = Math.max(0, Math.min(1, t))
  return `rgb(${Math.round(a[0] + (b[0] - a[0]) * c)},${Math.round(a[1] + (b[1] - a[1]) * c)},${Math.round(a[2] + (b[2] - a[2]) * c)})`
}

/**
 * 13x11 Pixel Liquid Heart with dual coupled Hooke's Law springs, bottom-to-top
 * liquid charge, overflow square pixel confetti burst, and zero-idle-GPU sleep.
 */
export default function PixelHeartButton({
  liked = false,
  onChange,
  disabled = false,
  label = '收藏',
  tileSize = 34,
  className = '',
}) {
  const reduced = useReducedMotion()
  const isDark = useIsDarkTheme()
  const btnRef = useRef(null)
  const canvasRef = useRef(null)
  const rafRef = useRef(0)
  const lastTimeRef = useRef(0)

  const likedRef = useRef(liked)
  const hoveredRef = useRef(false)
  const hoverMixRef = useRef(liked ? 1 : 0)
  const pointerDownRef = useRef(false)
  const tileSpringRef = useRef({ value: 1, velocity: 0, target: 1 })
  const heartSpringRef = useRef({ value: 1, velocity: 0, target: 1 })
  const animRef = useRef({ mode: liked ? 'liked' : 'idle', start: 0, popped: false, impulseFired: false })
  const confettiRef = useRef([])
  const isDarkRef = useRef(isDark)
  isDarkRef.current = isDark
  const reducedRef = useRef(reduced)
  reducedRef.current = reduced

  const CANVAS_S = 104
  const CELL = 1.45
  const GAP = 0.45
  const PITCH = CELL + GAP
  const HEART_W = 13 * PITCH - GAP
  const HEART_H = 11 * PITCH - GAP
  const ORIGIN_X = (CANVAS_S - HEART_W) / 2
  const ORIGIN_Y = (CANVAS_S - HEART_H) / 2

  const spawnConfetti = useCallback(now => {
    const cx = CANVAS_S / 2
    const cy = CANVAS_S / 2
    const palette = ['#ff2d6f', '#ff598d', '#ff8db3', '#ffdce8', '#ffffff', '#e8245d']
    const total = 20
    for (let i = 0; i < total; i++) {
      const angle = (i / total) * Math.PI * 2 + (Math.random() - 0.5) * 0.3
      const dist0 = 10 + Math.random() * 6
      const spd = 1.35 + Math.random() * 1.65
      confettiRef.current.push({
        x: cx + Math.cos(angle) * dist0,
        y: cy + Math.sin(angle) * dist0,
        vx: Math.cos(angle) * spd,
        vy: Math.sin(angle) * spd,
        size: i % 4 === 0 ? 3.4 : i % 2 === 0 ? 2.5 : 1.9,
        color: palette[i % palette.length],
        birth: now,
        life: 460 + Math.random() * 220,
      })
    }
  }, [])

  const drawAndStep = useCallback(now => {
    const canvas = canvasRef.current
    if (!canvas) return false
    const ctx = canvas.getContext('2d')
    if (!ctx) return false

    const dpr = globalThis.devicePixelRatio || 1
    if (canvas.width !== CANVAS_S * dpr || canvas.height !== CANVAS_S * dpr) {
      canvas.width = CANVAS_S * dpr
      canvas.height = CANVAS_S * dpr
    }

    const dt = lastTimeRef.current ? Math.min(60, Math.max(1, now - lastTimeRef.current)) : 16.67
    lastTimeRef.current = now
    const dtSec = dt / 1000
    const dtNorm = dt / 16.667

    if (!reducedRef.current) {
      stepSpring(tileSpringRef.current, 460, 19, dtSec)
      stepSpring(heartSpringRef.current, 520, 17, dtSec)
    } else {
      tileSpringRef.current.value = tileSpringRef.current.target
      tileSpringRef.current.velocity = 0
      heartSpringRef.current.value = heartSpringRef.current.target
      heartSpringRef.current.velocity = 0
    }

    const btnEl = btnRef.current
    if (btnEl) {
      const ts = tileSpringRef.current.value
      btnEl.style.transform = Math.abs(ts - 1) < 0.0005 ? '' : `scale3d(${ts.toFixed(4)}, ${ts.toFixed(4)}, 1)`
    }

    ctx.setTransform(dpr, 0, 0, dpr, 0, 0)
    ctx.clearRect(0, 0, CANVAS_S, CANVAS_S)

    const targetHover = hoveredRef.current || likedRef.current ? 1 : 0
    hoverMixRef.current += (targetHover - hoverMixRef.current) * (1 - Math.exp(-14 * dtSec))
    if (Math.abs(targetHover - hoverMixRef.current) < 0.005) hoverMixRef.current = targetHover

    const anim = animRef.current
    const e = (now - anim.start) / 1000
    let fillMode = 'empty'
    let liquidLevel = 11
    let chargeShimmer = 0
    let popFlash = 0
    let showSpecular = false

    if (anim.mode === 'liked') {
      fillMode = 'full'
      showSpecular = true
    } else if (anim.mode === 'liking') {
      if (reducedRef.current) {
        fillMode = 'full'
        showSpecular = true
        anim.mode = 'liked'
      } else if (e < 0.30) {
        fillMode = 'rising'
        liquidLevel = 10.8 - (e / 0.30) * 11.4
      } else if (e < 0.46) {
        fillMode = 'full'
        chargeShimmer = Math.sin(((e - 0.30) / 0.16) * Math.PI)
        if (e > 0.39 && !pointerDownRef.current) heartSpringRef.current.target = 0.92
      } else {
        fillMode = 'full'
        showSpecular = true
        if (!anim.impulseFired) {
          anim.impulseFired = true
          heartSpringRef.current.target = 1.0
          heartSpringRef.current.velocity += 5.0
          tileSpringRef.current.target = 1.0
          tileSpringRef.current.velocity += 1.4
        }
        if (!anim.popped && e >= 0.48) {
          anim.popped = true
          spawnConfetti(now)
        }
        const pe = e - 0.46
        if (pe < 0.22) popFlash = 1 - pe / 0.22
        if (pe > 0.65) anim.mode = 'liked'
      }
    } else if (anim.mode === 'unliking') {
      if (reducedRef.current) {
        fillMode = 'empty'
        anim.mode = 'idle'
      } else if (e < 0.11) {
        fillMode = 'full'
        showSpecular = true
      } else if (e < 0.40) {
        fillMode = 'draining'
        liquidLevel = -0.5 + ((e - 0.11) / 0.29) * 11.8
      } else {
        fillMode = 'empty'
        anim.mode = 'idle'
      }
    }

    const dark = isDarkRef.current
    const idleOutlineRgb = dark ? [150, 150, 162] : [92, 92, 104]
    const roseOutlineRgb = [237, 54, 113]
    const unlitCell = dark ? (hoverMixRef.current > 0.3 ? '#32252d' : '#282830') : (hoverMixRef.current > 0.3 ? '#f3dae3' : '#e4e4ec')
    const hs = heartSpringRef.current.value

    ctx.save()
    ctx.translate(CANVAS_S / 2, CANVAS_S / 2)
    ctx.scale(hs, hs)
    ctx.translate(-CANVAS_S / 2, -CANVAS_S / 2)

    for (let i = 0; i < HEART_PIXELS.length; i++) {
      const px = HEART_PIXELS[i]
      const x = ORIGIN_X + px.c * PITCH
      const y = ORIGIN_Y + px.r * PITCH
      const wave = Math.sin(px.c * 0.85 + now * 0.022) * 0.62
      let isFilled = false
      let isMeniscus = false
      if (fillMode === 'full') isFilled = true
      else if (fillMode === 'rising' || fillMode === 'draining') {
        const th = liquidLevel + wave
        isFilled = px.r >= th
        isMeniscus = Math.abs(px.r - th) < 0.65
      }

      if (px.isOutline) {
        if (popFlash > 0.1 && px.diagPos < 0.55) {
          ctx.fillStyle = lerpRGB(roseOutlineRgb, [255, 224, 236], popFlash * 0.75)
        } else if (fillMode === 'full' || isFilled) {
          ctx.fillStyle = px.isDeepEdge ? '#c21949' : '#e82f68'
        } else {
          ctx.fillStyle = lerpRGB(idleOutlineRgb, roseOutlineRgb, hoverMixRef.current)
        }
        ctx.fillRect(x, y, CELL, CELL)
      } else if (isFilled) {
        let rgb = [237, 54, 113]
        if (showSpecular && px.isHighlight) rgb = px.r === 1 && px.c === 3 ? [255, 244, 248] : [255, 206, 222]
        else if (px.isDeepEdge) rgb = [184, 22, 68]
        else if ((px.r + px.c) % 2 === 0) rgb = [226, 42, 97]
        if (isMeniscus && (fillMode === 'rising' || fillMode === 'draining')) rgb = [255, 134, 174]

        if (chargeShimmer > 0.05) {
          const sp = Math.sin(now * 0.045 + px.shimmerSeed * 18)
          if (sp > 0.66) {
            ctx.fillStyle = lerpRGB(rgb, [255, 238, 245], ((sp - 0.66) / 0.34) * chargeShimmer)
            ctx.fillRect(x, y, CELL, CELL)
            continue
          }
        }
        if (popFlash > 0.05) {
          const band = Math.max(0, 1 - Math.abs(px.diagPos - (1 - popFlash)) * 3.5)
          ctx.fillStyle = lerpRGB(rgb, [255, 245, 250], Math.max(popFlash * 0.45, band * 0.85))
        } else {
          ctx.fillStyle = `rgb(${rgb[0]},${rgb[1]},${rgb[2]})`
        }
        ctx.fillRect(x, y, CELL, CELL)
      } else {
        ctx.fillStyle = unlitCell
        ctx.fillRect(x, y, CELL, CELL)
      }
    }
    ctx.restore()

    if (confettiRef.current.length > 0) {
      const next = []
      const drag = 0.93 ** dtNorm
      for (let i = 0; i < confettiRef.current.length; i++) {
        const sp = confettiRef.current[i]
        const age = (now - sp.birth) / sp.life
        if (age >= 1) continue
        sp.x += sp.vx * dtNorm
        sp.y += sp.vy * dtNorm
        sp.vx *= drag
        sp.vy *= drag
        const alpha = age < 0.62 ? 1 : 1 - (age - 0.62) / 0.38
        const sz = sp.size * (1 - age * 0.3)
        ctx.save()
        ctx.globalAlpha = Math.max(0, alpha)
        ctx.fillStyle = sp.color
        ctx.fillRect(sp.x - sz / 2, sp.y - sz / 2, sz, sz)
        ctx.restore()
        next.push(sp)
      }
      confettiRef.current = next
    }

    const activeMode = anim.mode === 'liking' || anim.mode === 'unliking'
    const hoverMoving = Math.abs(targetHover - hoverMixRef.current) > 0.004
    return activeMode || hoverMoving || confettiRef.current.length > 0 || !springSettled(tileSpringRef.current) || !springSettled(heartSpringRef.current)
  }, [ORIGIN_X, ORIGIN_Y, PITCH, spawnConfetti])

  const wake = useCallback(() => {
    if (rafRef.current) return
    lastTimeRef.current = performance.now()
    if (drawAndStep(lastTimeRef.current)) {
      const tick = () => {
        if (drawAndStep(performance.now())) {
          rafRef.current = globalThis.requestAnimationFrame(tick)
        } else {
          rafRef.current = 0
          lastTimeRef.current = 0
        }
      }
      rafRef.current = globalThis.requestAnimationFrame(tick)
    } else {
      lastTimeRef.current = 0
    }
  }, [drawAndStep])

  // Sync external liked prop changes (e.g. switching to next/prev wallpaper in detail lightbox)
  useEffect(() => {
    if (liked !== likedRef.current) {
      likedRef.current = liked
      animRef.current = { mode: liked ? 'liked' : 'idle', start: 0, popped: false, impulseFired: false }
      hoverMixRef.current = liked || hoveredRef.current ? 1 : 0
    }
    wake()
  }, [liked, isDark, wake])

  useEffect(() => () => {
    if (rafRef.current) { globalThis.cancelAnimationFrame(rafRef.current); rafRef.current = 0 }
    lastTimeRef.current = 0
  }, [])

  return (
    <button
      ref={btnRef}
      type="button"
      disabled={disabled}
      aria-pressed={liked}
      aria-label={label}
      onPointerEnter={() => {
        hoveredRef.current = true
        if (!reduced) {
          heartSpringRef.current.velocity += 1.25
          tileSpringRef.current.velocity += 0.25
        }
        wake()
      }}
      onPointerLeave={() => {
        hoveredRef.current = false
        if (pointerDownRef.current) {
          pointerDownRef.current = false
          tileSpringRef.current.target = 1
          heartSpringRef.current.target = 1
        }
        wake()
      }}
      onPointerDown={e => {
        if (disabled || e.button !== 0) return
        pointerDownRef.current = true
        tileSpringRef.current.target = 0.94
        heartSpringRef.current.target = likedRef.current ? 0.78 : 0.90
        wake()
      }}
      onPointerCancel={() => {
        pointerDownRef.current = false
        tileSpringRef.current.target = 1
        heartSpringRef.current.target = 1
        wake()
      }}
      onClick={() => {
        if (disabled) return
        const now = performance.now()
        pointerDownRef.current = false
        const next = !likedRef.current
        likedRef.current = next
        tileSpringRef.current.target = 1
        tileSpringRef.current.velocity += next ? 0.95 : 1.15
        heartSpringRef.current.target = 1
        heartSpringRef.current.velocity += next ? 1.4 : 2.7
        animRef.current = { mode: next ? 'liking' : 'unliking', start: now, popped: false, impulseFired: false }
        wake()
        onChange?.(next)
      }}
      style={{ width: tileSize, height: tileSize }}
      className={`relative inline-flex shrink-0 cursor-pointer items-center justify-center overflow-visible rounded-[10px] border transition-colors select-none disabled:cursor-not-allowed disabled:opacity-45 ${
        liked
          ? (isDark ? 'border-rose-500/35 bg-rose-500/12' : 'border-rose-300/90 bg-rose-50/90')
          : (isDark ? 'border-white/10 bg-white/[0.06] hover:border-rose-400/30 hover:bg-rose-500/[0.08]' : 'border-base-300/90 bg-base-200/65 hover:border-rose-300/80 hover:bg-rose-50/60')
      } ${className}`}
    >
      <canvas
        ref={canvasRef}
        aria-hidden="true"
        style={{ width: CANVAS_S, height: CANVAS_S }}
        className="pointer-events-none absolute top-1/2 left-1/2 block -translate-x-1/2 -translate-y-1/2"
      />
    </button>
  )
}
