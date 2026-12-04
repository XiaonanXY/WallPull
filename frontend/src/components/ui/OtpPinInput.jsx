import { useCallback, useEffect, useId, useRef, useState } from 'react'
import { useAnimate, useReducedMotion } from 'motion/react'
import useIsDarkTheme from '../../hooks/useIsDarkTheme.js'

// Crisp 5x7 LED dot-matrix font
const DIGIT_FONT = {
  '0': ['01110', '10001', '10011', '10101', '11001', '10001', '01110'],
  '1': ['00100', '01100', '00100', '00100', '00100', '00100', '01110'],
  '2': ['01110', '10001', '00001', '00110', '01000', '10000', '11111'],
  '3': ['01110', '10001', '00001', '00110', '00001', '10001', '01110'],
  '4': ['00010', '00110', '01010', '10010', '11111', '00010', '00010'],
  '5': ['11111', '10000', '11110', '00001', '00001', '10001', '01110'],
  '6': ['01110', '10000', '10000', '11110', '10001', '10001', '01110'],
  '7': ['11111', '00001', '00010', '00100', '01000', '01000', '01000'],
  '8': ['01110', '10001', '10001', '01110', '10001', '10001', '01110'],
  '9': ['01110', '10001', '10001', '01111', '00001', '00001', '01110'],
  '-': ['00000', '00000', '00000', '11111', '00000', '00000', '00000'],
}

const DOT_COLS = 5
const DOT_ROWS = 7

function drawRoundedRect(ctx, x, y, w, h, r) {
  ctx.beginPath()
  ctx.moveTo(x + r, y)
  ctx.lineTo(x + w - r, y)
  ctx.quadraticCurveTo(x + w, y, x + w, y + r)
  ctx.lineTo(x + w, y + h - r)
  ctx.quadraticCurveTo(x + w, y + h, x + w - r, y + h)
  ctx.lineTo(x + r, y + h)
  ctx.quadraticCurveTo(x, y + h, x, y + h - r)
  ctx.lineTo(x, y + r)
  ctx.quadraticCurveTo(x, y, x + r, y)
  ctx.closePath()
}

function easeOutCubic(t) {
  const c = Math.max(0, Math.min(1, t))
  return 1 - (1 - c) ** 3
}

function easeInOutCubic(t) {
  const c = Math.max(0, Math.min(1, t))
  return c < 0.5 ? 4 * c * c * c : 1 - (-2 * c + 2) ** 3 / 2
}

// Asymmetric 3-row-thick dot-matrix checkmark sorted cleanly along stroke
function buildCheckmarkTargets(canvasW, canvasH, step = 5.4) {
  const map = new Map()
  for (let i = 0; i <= 4; i++) {
    for (let t = 0; t <= 2; t++) {
      const gx = -4 + i
      const gy = -4 + i + t
      const key = `${gx},${gy}`
      if (!map.has(key)) map.set(key, { gx, gy, order: (i / 14) * 0.28 + t * 0.005 })
    }
  }
  for (let i = 1; i <= 10; i++) {
    for (let t = 0; t <= 2; t++) {
      const gx = i
      const gy = -i + t
      const key = `${gx},${gy}`
      if (!map.has(key)) map.set(key, { gx, gy, order: 0.28 + (i / 10) * 0.72 + t * 0.005 })
    }
  }
  let minX = Infinity, maxX = -Infinity, minY = Infinity, maxY = -Infinity
  map.forEach(({ gx, gy }) => {
    if (gx < minX) minX = gx
    if (gx > maxX) maxX = gx
    if (gy < minY) minY = gy
    if (gy > maxY) maxY = gy
  })
  const cx = (minX + maxX) / 2
  const cy = (minY + maxY) / 2
  const pts = []
  map.forEach(({ gx, gy, order }) => {
    pts.push({ x: canvasW / 2 + (gx - cx) * step, y: canvasH / 2 + (gy - cy) * step + 1, order })
  })
  pts.sort((a, b) => a.order - b.order)
  return pts
}

/**
 * Interactive 5x7 LED Dot-Matrix PIN input with sequential Bezier particle morph
 * into an emerald dot-matrix checkmark + white shimmer sweep on verification.
 */
export default function OtpPinInput({
  length = 4,
  value = '',
  onChange,
  onComplete,
  error = '',
  verified = false,
  verifiedLabel = '已配对',
  autoFocus = true,
  disabled = false,
  label = '配对码',
  className = '',
}) {
  const generatedId = useId()
  const reduced = useReducedMotion()
  const isDark = useIsDarkTheme()
  const [scope, animate] = useAnimate()
  const [verifiedVisible, setVerifiedVisible] = useState(false)

  const canvasRef = useRef(null)
  const inputRef = useRef(null)
  const rafRef = useRef(0)
  const timerRef = useRef(0)

  const digitsRef = useRef([])
  const digitTimesRef = useRef([])
  const phaseRef = useRef('input') // 'input' | 'morph' | 'verified' | 'clearing'
  const phaseStartRef = useRef(0)
  const focusedRef = useRef(Boolean(autoFocus))
  const particlesRef = useRef([])
  const lastErrorRef = useRef(error)
  const completedRef = useRef('')
  const onChangeRef = useRef(onChange)
  onChangeRef.current = onChange
  const isDarkRef = useRef(isDark)
  isDarkRef.current = isDark
  const errorRef = useRef(error)
  errorRef.current = error
  const reducedRef = useRef(reduced)
  reducedRef.current = reduced

  const SLOT_W = 58
  const SLOT_H = 78
  const SLOT_GAP = 10
  const CANVAS_W = Math.max(292, length * SLOT_W + (length - 1) * SLOT_GAP + 28)
  const CANVAS_H = 112
  const DOT_PITCH = 8.1
  const DOT_R = 2.35

  const getSlotX = useCallback(idx => {
    const totalW = length * SLOT_W + (length - 1) * SLOT_GAP
    return (CANVAS_W - totalW) / 2 + idx * (SLOT_W + SLOT_GAP)
  }, [CANVAS_W, length])

  const getSlotDotPos = useCallback((slotIdx, r, c) => {
    const sx = getSlotX(slotIdx)
    const sy = (CANVAS_H - SLOT_H) / 2
    const gw = (DOT_COLS - 1) * DOT_PITCH
    const gh = (DOT_ROWS - 1) * DOT_PITCH
    return {
      x: sx + (SLOT_W - gw) / 2 + c * DOT_PITCH,
      y: sy + (SLOT_H - gh) / 2 + r * DOT_PITCH,
    }
  }, [CANVAS_H, getSlotX])

  const buildSwarm = useCallback(codeArr => {
    const srcDots = []
    for (let s = 0; s < length; s++) {
      const glyph = DIGIT_FONT[codeArr[s]]
      if (!glyph) continue
      for (let r = 0; r < DOT_ROWS; r++) {
        for (let c = 0; c < DOT_COLS; c++) {
          if (glyph[r][c] === '1') {
            const p = getSlotDotPos(s, r, c)
            srcDots.push({ x: p.x, y: p.y, slotIdx: s })
          }
        }
      }
    }
    if (!srcDots.length) return []
    const targets = buildCheckmarkTargets(CANVAS_W, CANVAS_H, 5.2)
    const nSrc = srcDots.length
    const nTgt = targets.length
    const smallScale = 0.56
    const smallShiftX = -46
    const makeP = (src, tgt, idx, fadeOnly, spawnOnly) => {
      const mx = (src.x + tgt.x) * 0.5
      const my = (src.y + tgt.y) * 0.5
      const sign = idx % 2 === 0 ? 1 : -1
      const spread = 14 + ((idx * 23) % 24)
      return {
        sx: src.x,
        sy: src.y,
        cx: mx + sign * spread * 0.34,
        cy: my + (src.slotIdx < length / 2 ? 18 : -16) + sign * spread * 0.36,
        tx: tgt.x,
        ty: tgt.y,
        smallTx: CANVAS_W / 2 + (tgt.x - CANVAS_W / 2) * smallScale + smallShiftX,
        smallTy: CANVAS_H / 2 + (tgt.y - CANVAS_H / 2) * smallScale + 1,
        launchDelay: src.slotIdx * 0.088 + ((idx * 17) % 5) * 0.008,
        strokeOrder: tgt.order,
        fadeOnly,
        spawnOnly,
      }
    }
    const used = new Set()
    const out = []
    for (let tIdx = 0; tIdx < nTgt; tIdx++) {
      const sIdx = Math.min(nSrc - 1, Math.floor((tIdx / nTgt) * nSrc))
      const extra = used.has(sIdx)
      used.add(sIdx)
      out.push(makeP(srcDots[sIdx], targets[tIdx], tIdx, false, extra))
    }
    for (let sIdx = 0; sIdx < nSrc; sIdx++) {
      if (used.has(sIdx)) continue
      const tIdx = Math.min(nTgt - 1, Math.floor((sIdx / nSrc) * nTgt))
      out.push(makeP(srcDots[sIdx], targets[tIdx], nTgt + sIdx, true, false))
    }
    return out
  }, [CANVAS_H, CANVAS_W, getSlotDotPos, length])

  const drawFrame = useCallback(now => {
    const canvas = canvasRef.current
    if (!canvas) return false
    const ctx = canvas.getContext('2d')
    if (!ctx) return false

    const dpr = globalThis.devicePixelRatio || 1
    if (canvas.width !== CANVAS_W * dpr || canvas.height !== CANVAS_H * dpr) {
      canvas.width = CANVAS_W * dpr
      canvas.height = CANVAS_H * dpr
    }
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0)
    ctx.clearRect(0, 0, CANVAS_W, CANVAS_H)

    const dark = isDarkRef.current
    const curPhase = phaseRef.current
    const curDigits = digitsRef.current
    const elapsed = (now - phaseStartRef.current) / 1000
    const hasErr = Boolean(errorRef.current)

    let slotsAlpha = 1
    if (curPhase === 'morph') slotsAlpha = Math.max(0, 1 - elapsed / 0.22)
    else if (curPhase === 'verified') slotsAlpha = 0

    let needsMoreFrames = false

    if (slotsAlpha > 0.005) {
      ctx.save()
      ctx.globalAlpha = slotsAlpha
      const slotY = (CANVAS_H - SLOT_H) / 2
      const activeIdx = curPhase === 'input' && focusedRef.current && curDigits.length < length ? curDigits.length : -1
      const blink = 0.35 + 0.65 * (0.5 + 0.5 * Math.sin(now * 0.0068))

      if (activeIdx >= 0 && !reducedRef.current) needsMoreFrames = true

      for (let s = 0; s < length; s++) {
        const sx = getSlotX(s)
        const isActive = s === activeIdx

        if (isActive) {
          ctx.save()
          drawRoundedRect(ctx, sx - 2.5, slotY - 2.5, SLOT_W + 5, SLOT_H + 5, 15.5)
          ctx.strokeStyle = dark ? 'rgba(255, 255, 255, 0.09)' : 'rgba(124, 58, 237, 0.14)'
          ctx.lineWidth = 3
          ctx.stroke()
          ctx.restore()
        }

        drawRoundedRect(ctx, sx, slotY, SLOT_W, SLOT_H, 13)
        ctx.fillStyle = hasErr
          ? (dark ? '#231317' : '#fef2f2')
          : isActive
            ? (dark ? '#18181c' : '#ffffff')
            : (dark ? '#141416' : '#f4f4f7')
        ctx.fill()
        ctx.strokeStyle = hasErr
          ? (dark ? '#f43f5e' : '#e11d48')
          : isActive
            ? (dark ? '#9494a0' : '#7c3aed')
            : (dark ? '#28282f' : '#d8d8e2')
        ctx.lineWidth = isActive || hasErr ? 1.5 : 1
        ctx.stroke()

        const ch = curPhase === 'input' || curPhase === 'clearing' ? curDigits[s] : undefined
        const glyph = ch ? DIGIT_FONT[ch] : null
        const enterElapsed = ch && digitTimesRef.current[s] ? (now - digitTimesRef.current[s]) / 1000 : 1
        if (ch && enterElapsed < 0.32 && !reducedRef.current) needsMoreFrames = true
        const clearFade = curPhase === 'clearing' ? Math.max(0, 1 - Math.max(0, elapsed - s * 0.065) / 0.18) : 1
        if (curPhase === 'clearing' && elapsed < length * 0.065 + 0.22) needsMoreFrames = true

        for (let r = 0; r < DOT_ROWS; r++) {
          for (let c = 0; c < DOT_COLS; c++) {
            const pos = getSlotDotPos(s, r, c)
            const isLit = glyph ? glyph[r][c] === '1' : false
            if (isLit && clearFade > 0.02) {
              const rowDelay = r * 0.018
              const lp = curPhase === 'clearing' ? clearFade : reducedRef.current ? 1 : easeOutCubic((enterElapsed - rowDelay) / 0.13)
              const rad = (DOT_R + 0.22) * (0.76 + 0.24 * lp)
              ctx.save()
              if (dark) {
                ctx.shadowColor = `rgba(255, 255, 255, ${0.5 * lp})`
                ctx.shadowBlur = 7
                ctx.fillStyle = `rgba(255, 255, 255, ${0.24 + 0.76 * lp})`
              } else {
                ctx.shadowColor = `rgba(24, 24, 27, ${0.18 * lp})`
                ctx.shadowBlur = 3
                ctx.fillStyle = `rgba(24, 24, 27, ${0.24 + 0.76 * lp})`
              }
              ctx.beginPath()
              ctx.arc(pos.x, pos.y, rad, 0, Math.PI * 2)
              ctx.fill()
              ctx.restore()
            } else if (isActive && r === DOT_ROWS - 1) {
              ctx.save()
              const bVal = reducedRef.current ? 0.85 : blink
              ctx.shadowColor = dark ? `rgba(255, 255, 255, ${0.42 * bVal})` : `rgba(124, 58, 237, ${0.35 * bVal})`
              ctx.shadowBlur = 6
              ctx.fillStyle = dark ? `rgba(245, 245, 250, ${0.25 + 0.75 * bVal})` : `rgba(124, 58, 237, ${0.25 + 0.75 * bVal})`
              ctx.beginPath()
              ctx.arc(pos.x, pos.y, DOT_R * 1.02, 0, Math.PI * 2)
              ctx.fill()
              ctx.restore()
            } else {
              ctx.fillStyle = dark ? '#2b2b31' : '#dcdce4'
              ctx.beginPath()
              ctx.arc(pos.x, pos.y, DOT_R * 0.76, 0, Math.PI * 2)
              ctx.fill()
            }
          }
        }
      }
      ctx.restore()
    }

    if (curPhase === 'morph' || curPhase === 'verified') {
      const particles = particlesRef.current
      if (curPhase === 'morph' || (curPhase === 'verified' && elapsed < 0.44)) needsMoreFrames = true
      const startRgb = dark ? [255, 255, 255] : [24, 24, 27]
      const endRgb = dark ? [103, 233, 146] : [22, 163, 74]

      for (let i = 0; i < particles.length; i++) {
        const p = particles[i]
        let x = p.tx, y = p.ty, r = DOT_R, greenMix = 1, alpha = 1, whitePulse = 0

        if (curPhase === 'morph') {
          if (elapsed < p.launchDelay) {
            x = p.sx; y = p.sy; greenMix = 0; alpha = p.spawnOnly ? 0 : 1
          } else {
            const u = easeInOutCubic((elapsed - p.launchDelay) / 0.42)
            const inv = 1 - u
            x = inv * inv * p.sx + 2 * inv * u * p.cx + u * u * p.tx
            y = inv * inv * p.sy + 2 * inv * u * p.cy + u * u * p.ty
            greenMix = Math.max(0, Math.min(1, (u - 0.54) / 0.42))
            r = DOT_R * (0.94 + 0.14 * Math.sin(u * Math.PI))
            if (p.fadeOnly) alpha = Math.max(0, 1 - Math.max(0, u - 0.55) / 0.45)
            if (p.spawnOnly) alpha = Math.min(1, u * 1.8)
            if (elapsed > 0.82 && elapsed < 1.52) {
              const waveCenter = (elapsed - 0.82) / 0.56 - 0.08
              const dist = Math.abs(p.strokeOrder - waveCenter)
              if (dist < 0.24) {
                whitePulse = Math.cos((dist / 0.24) * (Math.PI / 2)) ** 1.35
                r = DOT_R * (1 + whitePulse * 0.48)
              }
            }
          }
        } else {
          const u = reducedRef.current ? 1 : easeInOutCubic(elapsed / 0.34)
          x = p.tx + (p.smallTx - p.tx) * u
          y = p.ty + (p.smallTy - p.ty) * u
          r = DOT_R * (1 - 0.34 * u)
          greenMix = 1
          if (p.fadeOnly) alpha = 0
        }

        if (alpha <= 0.01) continue
        const br = startRgb[0] + (endRgb[0] - startRgb[0]) * greenMix
        const bg = startRgb[1] + (endRgb[1] - startRgb[1]) * greenMix
        const bb = startRgb[2] + (endRgb[2] - startRgb[2]) * greenMix
        const cr = Math.min(255, Math.round(br + (255 - br) * whitePulse))
        const cg = Math.min(255, Math.round(bg + (255 - bg) * whitePulse))
        const cb = Math.min(255, Math.round(bb + (255 - bb) * whitePulse))

        ctx.save()
        ctx.globalAlpha = alpha
        ctx.shadowColor = whitePulse > 0.3
          ? `rgba(255, 255, 255, ${0.65 * whitePulse})`
          : greenMix > 0.5
            ? (dark ? 'rgba(103, 233, 146, 0.42)' : 'rgba(22, 163, 74, 0.28)')
            : (dark ? 'rgba(255, 255, 255, 0.34)' : 'rgba(24, 24, 27, 0.16)')
        ctx.shadowBlur = (dark ? 5 : 3) + whitePulse * 8
        ctx.fillStyle = `rgb(${cr},${cg},${cb})`
        ctx.beginPath()
        ctx.arc(x, y, r, 0, Math.PI * 2)
        ctx.fill()
        ctx.restore()
      }
    }

    return needsMoreFrames
  }, [CANVAS_H, CANVAS_W, getSlotDotPos, getSlotX, length])

  const wakeLoop = useCallback(() => {
    if (rafRef.current) return
    if (drawFrame(performance.now())) {
      const tick = () => {
        const keep = drawFrame(performance.now())
        if (keep) rafRef.current = globalThis.requestAnimationFrame(tick)
        else rafRef.current = 0
      }
      rafRef.current = globalThis.requestAnimationFrame(tick)
    }
  }, [drawFrame])

  // Sync external `value` into dot timestamps
  useEffect(() => {
    if (phaseRef.current === 'morph' || phaseRef.current === 'verified') return
    const clean = String(value ?? '').replace(/\D/g, '').slice(0, length).split('')
    const prev = digitsRef.current
    const now = performance.now()
    const nextTimes = clean.map((ch, idx) => (prev[idx] === ch && digitTimesRef.current[idx] ? digitTimesRef.current[idx] : now + idx * 18))
    digitsRef.current = clean
    digitTimesRef.current = nextTimes
    wakeLoop()

    if (clean.length === length) {
      const joined = clean.join('')
      if (joined !== completedRef.current) {
        completedRef.current = joined
        onComplete?.(joined)
      }
    } else {
      completedRef.current = ''
    }
  }, [length, onComplete, value, wakeLoop])

  // Trigger particle morph -> emerald checkmark -> verified label when `verified` flips true
  useEffect(() => {
    if (timerRef.current) {
      globalThis.clearTimeout(timerRef.current)
      timerRef.current = 0
    }
    if (!verified) {
      if (phaseRef.current === 'morph' || phaseRef.current === 'verified') {
        phaseRef.current = 'input'
        setVerifiedVisible(false)
        wakeLoop()
      }
      return undefined
    }
    const code = digitsRef.current.length === length ? digitsRef.current : String(value || '8681').replace(/\D/g, '').padEnd(length, '0').slice(0, length).split('')
    particlesRef.current = buildSwarm(code)
    phaseRef.current = reduced ? 'verified' : 'morph'
    phaseStartRef.current = performance.now()
    if (reduced) {
      setVerifiedVisible(true)
    } else {
      timerRef.current = globalThis.setTimeout(() => {
        phaseRef.current = 'verified'
        phaseStartRef.current = performance.now()
        setVerifiedVisible(true)
        wakeLoop()
      }, 1520)
    }
    wakeLoop()
    return () => {
      if (timerRef.current) {
        globalThis.clearTimeout(timerRef.current)
        timerRef.current = 0
      }
    }
  }, [verified, length, value, buildSwarm, reduced, wakeLoop])

  // Error shake & sequential clear
  useEffect(() => {
    if (error && error !== lastErrorRef.current) {
      completedRef.current = ''
      if (!reduced && scope.current) {
        animate(scope.current, { x: [0, -7, 6, -4, 3, 0] }, { duration: 0.34, ease: [0.22, 1, 0.36, 1] })
      }
      onChangeRef.current?.('', true)
      inputRef.current?.focus()
      wakeLoop()
    }
    lastErrorRef.current = error
  }, [animate, error, reduced, scope, wakeLoop])

  // Auto focus + theme repaint
  useEffect(() => {
    if (!autoFocus) return undefined
    const id = globalThis.requestAnimationFrame(() => inputRef.current?.focus())
    return () => globalThis.cancelAnimationFrame(id)
  }, [autoFocus])

  useEffect(() => {
    wakeLoop()
  }, [isDark, error, wakeLoop])

  useEffect(() => () => {
    if (rafRef.current) { globalThis.cancelAnimationFrame(rafRef.current); rafRef.current = 0 }
    if (timerRef.current) { globalThis.clearTimeout(timerRef.current); timerRef.current = 0 }
  }, [])

  const sanitize = s => String(s ?? '').replace(/\D/g, '').slice(0, length)

  return (
    <div
      ref={scope}
      id={generatedId}
      onClick={() => { if (!disabled && !verified) inputRef.current?.focus() }}
      className={`relative flex flex-col items-center select-none ${verified ? 'cursor-default' : 'cursor-text'} ${className}`}
    >
      <input
        ref={inputRef}
        type="text"
        inputMode="numeric"
        autoComplete="one-time-code"
        aria-label={label}
        aria-invalid={error ? true : undefined}
        value={value}
        disabled={disabled || verified}
        onChange={e => onChange?.(sanitize(e.target.value))}
        onPaste={e => {
          e.preventDefault()
          const pasted = sanitize(e.clipboardData?.getData('text'))
          if (pasted) onChange?.(pasted)
        }}
        onFocus={() => { focusedRef.current = true; wakeLoop() }}
        onBlur={() => { focusedRef.current = false; wakeLoop() }}
        className="pointer-events-none absolute h-px w-px opacity-0"
      />
      <div className="relative flex items-center justify-center" style={{ width: CANVAS_W, height: CANVAS_H }}>
        <canvas ref={canvasRef} style={{ width: CANVAS_W, height: CANVAS_H }} className="block" />
        <span
          style={{
            transform: verifiedVisible ? 'translate(-8px, -50%)' : 'translate(8px, -50%)',
            opacity: verifiedVisible ? 1 : 0,
            filter: verifiedVisible ? 'blur(0px)' : 'blur(8px)',
            transition: 'opacity 300ms cubic-bezier(0.22, 1, 0.36, 1), transform 340ms cubic-bezier(0.22, 1, 0.36, 1), filter 280ms ease',
          }}
          className="pointer-events-none absolute top-1/2 left-1/2 text-xl font-semibold tracking-tight text-base-content"
        >
          {verifiedLabel}
        </span>
      </div>
    </div>
  )
}

/**
 * Compact read-only 5x7 LED Dot-Matrix PIN badge for Settings -> LAN Transfer.
 * Re-illuminates digits with row stagger when PIN rotates; click to copy with emerald shimmer.
 */
export function DotMatrixPinDisplay({ pin = '----', onCopy, className = '' }) {
  const isDark = useIsDarkTheme()
  const reduced = useReducedMotion()
  const canvasRef = useRef(null)
  const rafRef = useRef(0)
  const animStartRef = useRef(0)
  const shimmerStartRef = useRef(0)
  const prevPinRef = useRef(pin)
  const isDarkRef = useRef(isDark)
  isDarkRef.current = isDark
  const pinRef = useRef(pin)
  pinRef.current = pin

  const SLOT_W = 28
  const SLOT_H = 36
  const GAP = 5
  const W = 4 * SLOT_W + 3 * GAP + 4
  const H = SLOT_H + 4
  const PITCH = 3.85
  const RAD = 1.25

  const draw = useCallback(now => {
    const canvas = canvasRef.current
    if (!canvas) return false
    const ctx = canvas.getContext('2d')
    if (!ctx) return false
    const dpr = globalThis.devicePixelRatio || 1
    if (canvas.width !== W * dpr || canvas.height !== H * dpr) {
      canvas.width = W * dpr
      canvas.height = H * dpr
    }
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0)
    ctx.clearRect(0, 0, W, H)

    const dark = isDarkRef.current
    const chars = String(pinRef.current || '----').padEnd(4, '-').slice(0, 4).split('')
    const enterElapsed = (now - animStartRef.current) / 1000
    const shimmerElapsed = shimmerStartRef.current ? (now - shimmerStartRef.current) / 1000 : 99
    let keep = false

    const gw = (DOT_COLS - 1) * PITCH
    const gh = (DOT_ROWS - 1) * PITCH

    for (let s = 0; s < 4; s++) {
      const sx = 2 + s * (SLOT_W + GAP)
      const sy = 2
      drawRoundedRect(ctx, sx, sy, SLOT_W, SLOT_H, 8)
      ctx.fillStyle = dark ? '#141418' : '#f4f4f8'
      ctx.fill()
      ctx.strokeStyle = shimmerElapsed < 0.72
        ? (dark ? 'rgba(74, 222, 128, 0.55)' : 'rgba(22, 163, 74, 0.45)')
        : (dark ? 'rgba(255, 255, 255, 0.12)' : 'rgba(24, 24, 27, 0.10)')
      ctx.lineWidth = 1
      ctx.stroke()

      const glyph = DIGIT_FONT[chars[s]] || DIGIT_FONT['-']
      const slotDelay = s * 0.055
      if (!reduced && enterElapsed < slotDelay + 0.28) keep = true
      if (!reduced && shimmerElapsed < 0.75) keep = true

      for (let r = 0; r < DOT_ROWS; r++) {
        for (let c = 0; c < DOT_COLS; c++) {
          const x = sx + (SLOT_W - gw) / 2 + c * PITCH
          const y = sy + (SLOT_H - gh) / 2 + r * PITCH
          if (glyph[r][c] === '1') {
            const p = reduced ? 1 : easeOutCubic((enterElapsed - slotDelay - r * 0.015) / 0.14)
            const waveDist = Math.abs((s + c / DOT_COLS) / 4 - shimmerElapsed * 1.65)
            const pulse = shimmerElapsed < 0.75 && waveDist < 0.25 ? Math.cos((waveDist / 0.25) * (Math.PI / 2)) : 0
            ctx.fillStyle = pulse > 0.15
              ? (dark ? '#4ade80' : '#16a34a')
              : (dark ? `rgba(255,255,255,${0.25 + 0.75 * p})` : `rgba(24,24,27,${0.25 + 0.75 * p})`)
            ctx.beginPath()
            ctx.arc(x, y, RAD * (0.78 + 0.22 * p + pulse * 0.28), 0, Math.PI * 2)
            ctx.fill()
          } else {
            ctx.fillStyle = dark ? '#27272e' : '#dcdce6'
            ctx.beginPath()
            ctx.arc(x, y, RAD * 0.68, 0, Math.PI * 2)
            ctx.fill()
          }
        }
      }
    }
    return keep
  }, [H, W, reduced])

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
    if (pin !== prevPinRef.current) {
      prevPinRef.current = pin
      animStartRef.current = performance.now()
    }
    wake()
  }, [pin, isDark, wake])

  useEffect(() => () => {
    if (rafRef.current) { globalThis.cancelAnimationFrame(rafRef.current); rafRef.current = 0 }
  }, [])

  return (
    <button
      type="button"
      aria-label={`跨端配对码 ${pin}，点击复制`}
      onClick={() => {
        if (!pin || pin.includes('-')) return
        shimmerStartRef.current = performance.now()
        wake()
        globalThis.navigator?.clipboard?.writeText?.(pin).catch(() => {})
        onCopy?.(pin)
      }}
      className={`inline-flex cursor-pointer items-center rounded-xl transition-transform active:scale-[0.97] ${className}`}
    >
      <canvas ref={canvasRef} style={{ width: W, height: H }} className="block" />
    </button>
  )
}
