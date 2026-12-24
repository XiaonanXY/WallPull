import { useCallback, useEffect, useRef } from 'react'
import { useReducedMotion } from 'motion/react'
import useIsDarkTheme from '../../hooks/useIsDarkTheme.js'
import { lerpRGB, springSettled1D, stepSpring1D, syncCanvas2D, useLatest, useRafWake } from '../../utils/canvasKit.js'

const HEART_ROWS = [
  '..XXX...XXX..', '.XXXXX.XXXXX.', 'XXXXXXXXXXXXX', 'XXXXXXXXXXXXX', 'XXXXXXXXXXXXX',
  '.XXXXXXXXXXX.', '..XXXXXXXXX..', '...XXXXXXX...', '....XXXXX....', '.....XXX.....', '......X......',
]

const HEART_PIXELS = (() => {
  const has = (r, c) => HEART_ROWS[r]?.[c] === 'X'
  const highlights = new Set(['1,2', '1,3', '2,1']), out = []
  for (let r = 0; r < 11; r++) for (let c = 0; c < 13; c++) {
    if (!has(r, c)) continue
    out.push({
      r, c, isHighlight: highlights.has(`${r},${c}`),
      isOutline: !has(r - 1, c) || !has(r + 1, c) || !has(r, c - 1) || !has(r, c + 1),
      isDeepEdge: (!has(r, c + 1) || !has(r + 1, c)) && (r >= 3 || c >= 9),
      shimmerSeed: ((r * 31 + c * 17) % 19) / 19,
      diagPos: (c / 12 + r / 10) * 0.5,
    })
  }
  return out
})()

const CONFETTI_PALETTE = ['#ff2d6f', '#ff598d', '#ff8db3', '#ffdce8', '#ffffff', '#e8245d']
const ROSE_OUTLINE = [237, 54, 113]
const CANVAS_S = 104, CELL = 1.45, GAP = 0.45, PITCH = CELL + GAP
const ORIGIN_X = (CANVAS_S - (13 * PITCH - GAP)) / 2
const ORIGIN_Y = (CANVAS_S - (11 * PITCH - GAP)) / 2

export default function PixelHeartButton({
  liked = false, onChange, disabled = false, label = '收藏', tileSize = 34, className = '',
}) {
  const reduced = useReducedMotion(), isDark = useIsDarkTheme()
  const btnRef = useRef(null), canvasRef = useRef(null), lastTimeRef = useRef(0)
  const likedRef = useRef(liked), hoveredRef = useRef(false), hoverMixRef = useRef(liked ? 1 : 0), pointerDownRef = useRef(false)
  const tileSpringRef = useRef({ value: 1, velocity: 0, target: 1 }), heartSpringRef = useRef({ value: 1, velocity: 0, target: 1 })
  const animRef = useRef({ mode: liked ? 'liked' : 'idle', start: 0, popped: false, impulseFired: false }), confettiRef = useRef([])
  const isDarkRef = useLatest(isDark), reducedRef = useLatest(reduced)

  const spawnConfetti = useCallback(now => {
    const c = CANVAS_S / 2
    for (let i = 0; i < 20; i++) {
      const a = (i / 20) * Math.PI * 2 + (Math.random() - 0.5) * 0.3, d0 = 10 + Math.random() * 6, spd = 1.35 + Math.random() * 1.65
      confettiRef.current.push({
        x: c + Math.cos(a) * d0, y: c + Math.sin(a) * d0, vx: Math.cos(a) * spd, vy: Math.sin(a) * spd,
        size: i % 4 === 0 ? 3.4 : i % 2 === 0 ? 2.5 : 1.9, color: CONFETTI_PALETTE[i % 6], birth: now, life: 460 + Math.random() * 220,
      })
    }
  }, [])

  const drawAndStep = useCallback(now => {
    const ctx = syncCanvas2D(canvasRef.current, CANVAS_S, CANVAS_S)
    if (!ctx) return false
    const dt = lastTimeRef.current ? Math.min(60, Math.max(1, now - lastTimeRef.current)) : 16.67
    lastTimeRef.current = now
    const dtSec = dt / 1000, dtNorm = dt / 16.667, ts = tileSpringRef.current, hs = heartSpringRef.current

    if (!reducedRef.current) { stepSpring1D(ts, 460, 19, dtSec); stepSpring1D(hs, 520, 17, dtSec) }
    else { ts.value = ts.target; ts.velocity = 0; hs.value = hs.target; hs.velocity = 0 }

    if (btnRef.current) btnRef.current.style.transform = Math.abs(ts.value - 1) < 0.0005 ? '' : `scale3d(${ts.value.toFixed(4)}, ${ts.value.toFixed(4)}, 1)`

    const targetHover = hoveredRef.current || likedRef.current ? 1 : 0
    hoverMixRef.current += (targetHover - hoverMixRef.current) * (1 - Math.exp(-14 * dtSec))
    if (Math.abs(targetHover - hoverMixRef.current) < 0.005) hoverMixRef.current = targetHover

    const anim = animRef.current, e = (now - anim.start) / 1000
    let fillMode = 'empty', liquidLevel = 11, chargeShimmer = 0, popFlash = 0, showSpecular = false

    if (anim.mode === 'liked') { fillMode = 'full'; showSpecular = true }
    else if (anim.mode === 'liking') {
      if (reducedRef.current) { fillMode = 'full'; showSpecular = true; anim.mode = 'liked' }
      else if (e < 0.30) { fillMode = 'rising'; liquidLevel = 10.8 - (e / 0.30) * 11.4 }
      else if (e < 0.46) {
        fillMode = 'full'; chargeShimmer = Math.sin(((e - 0.30) / 0.16) * Math.PI)
        if (e > 0.39 && !pointerDownRef.current) hs.target = 0.92
      } else {
        fillMode = 'full'; showSpecular = true
        if (!anim.impulseFired) { anim.impulseFired = true; hs.target = 1; hs.velocity += 5; ts.target = 1; ts.velocity += 1.4 }
        if (!anim.popped && e >= 0.48) { anim.popped = true; spawnConfetti(now) }
        const pe = e - 0.46
        if (pe < 0.22) popFlash = 1 - pe / 0.22
        if (pe > 0.65) anim.mode = 'liked'
      }
    } else if (anim.mode === 'unliking') {
      if (reducedRef.current || e >= 0.40) { fillMode = 'empty'; anim.mode = 'idle' }
      else if (e < 0.11) { fillMode = 'full'; showSpecular = true }
      else { fillMode = 'draining'; liquidLevel = -0.5 + ((e - 0.11) / 0.29) * 11.8 }
    }

    const dark = isDarkRef.current, idleOutline = dark ? [150, 150, 162] : [92, 92, 104]
    const unlitCell = dark ? (hoverMixRef.current > 0.3 ? '#32252d' : '#282830') : (hoverMixRef.current > 0.3 ? '#f3dae3' : '#e4e4ec')

    ctx.save()
    ctx.translate(CANVAS_S / 2, CANVAS_S / 2); ctx.scale(hs.value, hs.value); ctx.translate(-CANVAS_S / 2, -CANVAS_S / 2)
    for (const px of HEART_PIXELS) {
      const x = ORIGIN_X + px.c * PITCH, y = ORIGIN_Y + px.r * PITCH
      const th = liquidLevel + Math.sin(px.c * 0.85 + now * 0.022) * 0.62
      const inWave = fillMode === 'rising' || fillMode === 'draining'
      const isFilled = fillMode === 'full' || (inWave && px.r >= th)
      if (px.isOutline) {
        ctx.fillStyle = popFlash > 0.1 && px.diagPos < 0.55 ? lerpRGB(ROSE_OUTLINE, [255, 224, 236], popFlash * 0.75)
          : isFilled ? (px.isDeepEdge ? '#c21949' : '#e82f68') : lerpRGB(idleOutline, ROSE_OUTLINE, hoverMixRef.current)
      } else if (isFilled) {
        let rgb = showSpecular && px.isHighlight ? (px.r === 1 && px.c === 3 ? [255, 244, 248] : [255, 206, 222])
          : px.isDeepEdge ? [184, 22, 68] : (px.r + px.c) % 2 === 0 ? [226, 42, 97] : ROSE_OUTLINE
        if (inWave && Math.abs(px.r - th) < 0.65) rgb = [255, 134, 174]
        const sp = chargeShimmer > 0.05 ? Math.sin(now * 0.045 + px.shimmerSeed * 18) : 0
        ctx.fillStyle = sp > 0.66 ? lerpRGB(rgb, [255, 238, 245], ((sp - 0.66) / 0.34) * chargeShimmer)
          : popFlash > 0.05 ? lerpRGB(rgb, [255, 245, 250], Math.max(popFlash * 0.45, Math.max(0, 1 - Math.abs(px.diagPos - (1 - popFlash)) * 3.5) * 0.85))
          : `rgb(${rgb[0]},${rgb[1]},${rgb[2]})`
      } else ctx.fillStyle = unlitCell
      ctx.fillRect(x, y, CELL, CELL)
    }
    ctx.restore()

    if (confettiRef.current.length) {
      const drag = 0.93 ** dtNorm
      confettiRef.current = confettiRef.current.filter(sp => {
        const age = (now - sp.birth) / sp.life
        if (age >= 1) return false
        sp.x += sp.vx * dtNorm; sp.y += sp.vy * dtNorm; sp.vx *= drag; sp.vy *= drag
        const sz = sp.size * (1 - age * 0.3)
        ctx.globalAlpha = Math.max(0, age < 0.62 ? 1 : 1 - (age - 0.62) / 0.38)
        ctx.fillStyle = sp.color; ctx.fillRect(sp.x - sz / 2, sp.y - sz / 2, sz, sz)
        return true
      })
      ctx.globalAlpha = 1
    }

    return anim.mode === 'liking' || anim.mode === 'unliking' || Math.abs(targetHover - hoverMixRef.current) > 0.004
      || confettiRef.current.length > 0 || !springSettled1D(ts) || !springSettled1D(hs)
  }, [isDarkRef, reducedRef, spawnConfetti])

  const { wake } = useRafWake(drawAndStep, () => { lastTimeRef.current = 0 })

  useEffect(() => {
    if (liked !== likedRef.current) {
      likedRef.current = liked
      animRef.current = { mode: liked ? 'liked' : 'idle', start: 0, popped: false, impulseFired: false }
      hoverMixRef.current = liked || hoveredRef.current ? 1 : 0
    }
    wake()
  }, [liked, isDark, wake])

  const resetPress = () => { pointerDownRef.current = false; tileSpringRef.current.target = 1; heartSpringRef.current.target = 1 }

  return (
    <button
      ref={btnRef} type="button" disabled={disabled} aria-pressed={liked} aria-label={label}
      onPointerEnter={() => { hoveredRef.current = true; if (!reduced) { heartSpringRef.current.velocity += 1.25; tileSpringRef.current.velocity += 0.25 } wake() }}
      onPointerLeave={() => { hoveredRef.current = false; if (pointerDownRef.current) resetPress(); wake() }}
      onPointerDown={e => {
        if (disabled || e.button !== 0) return
        pointerDownRef.current = true; tileSpringRef.current.target = 0.94; heartSpringRef.current.target = likedRef.current ? 0.78 : 0.90; wake()
      }}
      onPointerCancel={() => { resetPress(); wake() }}
      onClick={() => {
        if (disabled) return
        pointerDownRef.current = false
        const next = !likedRef.current; likedRef.current = next
        tileSpringRef.current.target = 1; tileSpringRef.current.velocity += next ? 0.95 : 1.15
        heartSpringRef.current.target = 1; heartSpringRef.current.velocity += next ? 1.4 : 2.7
        animRef.current = { mode: next ? 'liking' : 'unliking', start: performance.now(), popped: false, impulseFired: false }
        wake(); onChange?.(next)
      }}
      style={{ width: tileSize, height: tileSize }}
      className={`relative inline-flex shrink-0 cursor-pointer items-center justify-center overflow-visible rounded-[10px] border transition-colors select-none disabled:cursor-not-allowed disabled:opacity-45 ${
        liked
          ? (isDark ? 'border-rose-500/35 bg-rose-500/12' : 'border-rose-300/90 bg-rose-50/90')
          : (isDark ? 'border-white/10 bg-white/[0.06] hover:border-rose-400/30 hover:bg-rose-500/[0.08]' : 'border-base-300/90 bg-base-200/65 hover:border-rose-300/80 hover:bg-rose-50/60')
      } ${className}`}
    >
      <canvas ref={canvasRef} aria-hidden="true" style={{ width: CANVAS_S, height: CANVAS_S }} className="pointer-events-none absolute top-1/2 left-1/2 block -translate-x-1/2 -translate-y-1/2" />
    </button>
  )
}
