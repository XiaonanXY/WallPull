import { useCallback, useEffect, useId, useRef, useState } from 'react'
import { useAnimate, useReducedMotion } from 'motion/react'
import useIsDarkTheme from '../../hooks/useIsDarkTheme.js'
import { drawRoundedRect, easeInOutCubic, easeOutCubic, qBezier, syncCanvas2D, unpackBitFont, useLatest, useRafWake } from '../../utils/canvasKit.js'

const DOT_COLS = 5
const DOT_ROWS = 7
const DIGIT_FONT = unpackBitFont(DOT_COLS, DOT_ROWS, {
  0: '3a33ae62e', 1: '11842108e', 2: '3a213221f', 3: '3a213062e', 4: '8ca97c42',
  5: '7e1e0862e', 6: '3a10f462e', 7: '7c2222108', 8: '3a317462e', 9: '3a317842e', '-': 'f8000',
})

function buildCheckmarkTargets(canvasW, canvasH, step = 5.4) {
  const map = new Map()
  const add = (gx, gy, order) => { const k = `${gx},${gy}`; if (!map.has(k)) map.set(k, { gx, gy, order }) }
  for (let i = 0; i <= 4; i++) for (let t = 0; t <= 2; t++) add(-4 + i, -4 + i + t, (i / 14) * 0.28 + t * 0.005)
  for (let i = 1; i <= 10; i++) for (let t = 0; t <= 2; t++) add(i, -i + t, 0.28 + (i / 10) * 0.72 + t * 0.005)
  const vals = [...map.values()]
  const cx = (Math.min(...vals.map(v => v.gx)) + Math.max(...vals.map(v => v.gx))) / 2
  const cy = (Math.min(...vals.map(v => v.gy)) + Math.max(...vals.map(v => v.gy))) / 2
  return vals
    .map(({ gx, gy, order }) => ({ x: canvasW / 2 + (gx - cx) * step, y: canvasH / 2 + (gy - cy) * step + 1, order }))
    .sort((a, b) => a.order - b.order)
}

const fillDot = (ctx, x, y, r, style) => { ctx.fillStyle = style; ctx.beginPath(); ctx.arc(x, y, r, 0, Math.PI * 2); ctx.fill() }

export default function OtpPinInput({
  length = 4, value = '', onChange, onComplete, error = '', verified = false,
  verifiedLabel = '已配对', autoFocus = true, disabled = false, label = '配对码', className = '',
}) {
  const generatedId = useId(), reduced = useReducedMotion(), isDark = useIsDarkTheme()
  const [scope, animate] = useAnimate()
  const [verifiedVisible, setVerifiedVisible] = useState(false)

  const canvasRef = useRef(null), inputRef = useRef(null), timerRef = useRef(0), blinkTimerRef = useRef(0), blinkOnRef = useRef(true)
  const digitsRef = useRef([]), digitTimesRef = useRef([]), phaseRef = useRef('input'), phaseStartRef = useRef(0)
  const focusedRef = useRef(Boolean(autoFocus)), particlesRef = useRef([]), lastErrorRef = useRef(error), completedRef = useRef('')
  const onChangeRef = useLatest(onChange), isDarkRef = useLatest(isDark), errorRef = useLatest(error), reducedRef = useLatest(reduced)

  const SLOT_W = 58, SLOT_H = 78, SLOT_GAP = 10, CANVAS_H = 112, DOT_PITCH = 8.1, DOT_R = 2.35
  const CANVAS_W = Math.max(292, length * SLOT_W + (length - 1) * SLOT_GAP + 28)

  const getSlotX = useCallback(idx => (CANVAS_W - (length * SLOT_W + (length - 1) * SLOT_GAP)) / 2 + idx * (SLOT_W + SLOT_GAP), [CANVAS_W, length])
  const getSlotDotPos = useCallback((slotIdx, r, c) => ({
    x: getSlotX(slotIdx) + (SLOT_W - (DOT_COLS - 1) * DOT_PITCH) / 2 + c * DOT_PITCH,
    y: (CANVAS_H - SLOT_H) / 2 + (SLOT_H - (DOT_ROWS - 1) * DOT_PITCH) / 2 + r * DOT_PITCH,
  }), [getSlotX])

  const buildSwarm = useCallback(codeArr => {
    const srcDots = []
    for (let s = 0; s < length; s++) {
      const glyph = DIGIT_FONT[codeArr[s]]
      if (!glyph) continue
      for (let r = 0; r < DOT_ROWS; r++) for (let c = 0; c < DOT_COLS; c++) if (glyph[r][c] === '1') srcDots.push({ ...getSlotDotPos(s, r, c), slotIdx: s })
    }
    if (!srcDots.length) return []
    const targets = buildCheckmarkTargets(CANVAS_W, CANVAS_H, 5.2), nSrc = srcDots.length, nTgt = targets.length
    const makeP = (src, tgt, idx, fadeOnly, spawnOnly) => {
      const sign = idx % 2 === 0 ? 1 : -1, spread = 14 + ((idx * 23) % 24)
      return {
        sx: src.x, sy: src.y, tx: tgt.x, ty: tgt.y, fadeOnly, spawnOnly, strokeOrder: tgt.order,
        cx: (src.x + tgt.x) * 0.5 + sign * spread * 0.34,
        cy: (src.y + tgt.y) * 0.5 + (src.slotIdx < length / 2 ? 18 : -16) + sign * spread * 0.36,
        smallTx: CANVAS_W / 2 + (tgt.x - CANVAS_W / 2) * 0.56 - 46,
        smallTy: CANVAS_H / 2 + (tgt.y - CANVAS_H / 2) * 0.56 + 1,
        launchDelay: src.slotIdx * 0.088 + ((idx * 17) % 5) * 0.008,
      }
    }
    const used = new Set(), out = []
    for (let tIdx = 0; tIdx < nTgt; tIdx++) {
      const sIdx = Math.min(nSrc - 1, Math.floor((tIdx / nTgt) * nSrc)), extra = used.has(sIdx)
      used.add(sIdx); out.push(makeP(srcDots[sIdx], targets[tIdx], tIdx, false, extra))
    }
    for (let sIdx = 0; sIdx < nSrc; sIdx++) {
      if (!used.has(sIdx)) out.push(makeP(srcDots[sIdx], targets[Math.min(nTgt - 1, Math.floor((sIdx / nSrc) * nTgt))], nTgt + sIdx, true, false))
    }
    return out
  }, [CANVAS_W, getSlotDotPos, length])

  const drawFrame = useCallback(now => {
    const ctx = syncCanvas2D(canvasRef.current, CANVAS_W, CANVAS_H)
    if (!ctx) return false
    const dark = isDarkRef.current, curPhase = phaseRef.current, curDigits = digitsRef.current
    const elapsed = (now - phaseStartRef.current) / 1000, hasErr = Boolean(errorRef.current)
    const slotsAlpha = curPhase === 'morph' ? Math.max(0, 1 - elapsed / 0.22) : curPhase === 'verified' ? 0 : 1
    let needsMoreFrames = false

    if (slotsAlpha > 0.005) {
      ctx.save(); ctx.globalAlpha = slotsAlpha
      const slotY = (CANVAS_H - SLOT_H) / 2
      const activeIdx = curPhase === 'input' && focusedRef.current && curDigits.length < length ? curDigits.length : -1
      for (let s = 0; s < length; s++) {
        const sx = getSlotX(s), isActive = s === activeIdx
        if (isActive) {
          ctx.save(); drawRoundedRect(ctx, sx - 2.5, slotY - 2.5, SLOT_W + 5, SLOT_H + 5, 15.5)
          ctx.strokeStyle = dark ? 'rgba(255, 255, 255, 0.09)' : 'rgba(124, 58, 237, 0.14)'; ctx.lineWidth = 3; ctx.stroke(); ctx.restore()
        }
        drawRoundedRect(ctx, sx, slotY, SLOT_W, SLOT_H, 13)
        ctx.fillStyle = hasErr ? (dark ? '#231317' : '#fef2f2') : isActive ? (dark ? '#18181c' : '#ffffff') : (dark ? '#141416' : '#f4f4f7')
        ctx.fill()
        ctx.strokeStyle = hasErr ? (dark ? '#f43f5e' : '#e11d48') : isActive ? (dark ? '#9494a0' : '#7c3aed') : (dark ? '#28282f' : '#d8d8e2')
        ctx.lineWidth = isActive || hasErr ? 1.5 : 1; ctx.stroke()

        const ch = curPhase === 'input' || curPhase === 'clearing' ? curDigits[s] : undefined
        const glyph = ch ? DIGIT_FONT[ch] : null
        const enterElapsed = ch && digitTimesRef.current[s] ? (now - digitTimesRef.current[s]) / 1000 : 1
        if (ch && enterElapsed < 0.32 && !reducedRef.current) needsMoreFrames = true
        const clearFade = curPhase === 'clearing' ? Math.max(0, 1 - Math.max(0, elapsed - s * 0.065) / 0.18) : 1
        if (curPhase === 'clearing' && elapsed < length * 0.065 + 0.22) needsMoreFrames = true

        for (let r = 0; r < DOT_ROWS; r++) for (let c = 0; c < DOT_COLS; c++) {
          const pos = getSlotDotPos(s, r, c)
          if (glyph?.[r][c] === '1' && clearFade > 0.02) {
            const lp = curPhase === 'clearing' ? clearFade : reducedRef.current ? 1 : easeOutCubic((enterElapsed - r * 0.018) / 0.13)
            fillDot(ctx, pos.x, pos.y, (DOT_R + 0.22) * (0.76 + 0.24 * lp), dark ? `rgba(255, 255, 255, ${0.24 + 0.76 * lp})` : `rgba(24, 24, 27, ${0.24 + 0.76 * lp})`)
          } else if (isActive && r === DOT_ROWS - 1) {
            const bVal = reducedRef.current || blinkOnRef.current ? 0.95 : 0.28
            fillDot(ctx, pos.x, pos.y, DOT_R * 1.02, dark ? `rgba(245, 245, 250, ${bVal})` : `rgba(124, 58, 237, ${bVal})`)
          } else {
            fillDot(ctx, pos.x, pos.y, DOT_R * 0.76, dark ? '#2b2b31' : '#dcdce4')
          }
        }
      }
      ctx.restore()
    }

    if (curPhase === 'morph' || curPhase === 'verified') {
      if (curPhase === 'morph' || elapsed < 0.44) needsMoreFrames = true
      const startRgb = dark ? [255, 255, 255] : [24, 24, 27], endRgb = dark ? [103, 233, 146] : [22, 163, 74]
      for (const p of particlesRef.current) {
        let x = p.tx, y = p.ty, r = DOT_R, greenMix = 1, alpha = 1, whitePulse = 0
        if (curPhase === 'morph') {
          if (elapsed < p.launchDelay) {
            x = p.sx; y = p.sy; greenMix = 0; alpha = p.spawnOnly ? 0 : 1
          } else {
            const u = easeInOutCubic((elapsed - p.launchDelay) / 0.42)
            x = qBezier(p.sx, p.cx, p.tx, u); y = qBezier(p.sy, p.cy, p.ty, u)
            greenMix = Math.max(0, Math.min(1, (u - 0.54) / 0.42))
            r = DOT_R * (0.94 + 0.14 * Math.sin(u * Math.PI))
            if (p.fadeOnly) alpha = Math.max(0, 1 - Math.max(0, u - 0.55) / 0.45)
            if (p.spawnOnly) alpha = Math.min(1, u * 1.8)
            if (elapsed > 0.82 && elapsed < 1.52) {
              const dist = Math.abs(p.strokeOrder - ((elapsed - 0.82) / 0.56 - 0.08))
              if (dist < 0.24) { whitePulse = Math.cos((dist / 0.24) * (Math.PI / 2)) ** 1.35; r = DOT_R * (1 + whitePulse * 0.48) }
            }
          }
        } else {
          const u = reducedRef.current ? 1 : easeInOutCubic(elapsed / 0.34)
          x = p.tx + (p.smallTx - p.tx) * u; y = p.ty + (p.smallTy - p.ty) * u; r = DOT_R * (1 - 0.34 * u)
          if (p.fadeOnly) alpha = 0
        }
        if (alpha <= 0.01) continue
        const mix = k => { const b = startRgb[k] + (endRgb[k] - startRgb[k]) * greenMix; return Math.min(255, Math.round(b + (255 - b) * whitePulse)) }
        ctx.globalAlpha = alpha
        fillDot(ctx, x, y, r, `rgb(${mix(0)},${mix(1)},${mix(2)})`)
      }
      ctx.globalAlpha = 1
    }
    return needsMoreFrames
  }, [CANVAS_W, errorRef, getSlotDotPos, getSlotX, isDarkRef, length, reducedRef])

  const { wake: wakeLoop } = useRafWake(drawFrame)

  const syncBlinkTimer = useCallback(() => {
    if (blinkTimerRef.current) { globalThis.clearInterval(blinkTimerRef.current); blinkTimerRef.current = 0 }
    if (focusedRef.current && phaseRef.current === 'input' && digitsRef.current.length < length && !reducedRef.current) {
      blinkOnRef.current = true
      blinkTimerRef.current = globalThis.setInterval(() => { blinkOnRef.current = !blinkOnRef.current; wakeLoop() }, 500)
    }
  }, [length, reducedRef, wakeLoop])

  useEffect(() => {
    if (phaseRef.current === 'morph' || phaseRef.current === 'verified') return
    const clean = String(value ?? '').replace(/\D/g, '').slice(0, length).split('')
    const prev = digitsRef.current, now = performance.now()
    digitTimesRef.current = clean.map((ch, idx) => (prev[idx] === ch && digitTimesRef.current[idx] ? digitTimesRef.current[idx] : now + idx * 18))
    digitsRef.current = clean; syncBlinkTimer(); wakeLoop()
    if (clean.length === length) {
      const joined = clean.join('')
      if (joined !== completedRef.current) { completedRef.current = joined; onComplete?.(joined) }
    } else completedRef.current = ''
  }, [length, onComplete, syncBlinkTimer, value, wakeLoop])

  useEffect(() => {
    if (!verified) {
      if (timerRef.current) { globalThis.clearTimeout(timerRef.current); timerRef.current = 0 }
      if (phaseRef.current === 'morph' || phaseRef.current === 'verified') {
        phaseRef.current = 'input'; setVerifiedVisible(false); syncBlinkTimer(); wakeLoop()
      }
      return undefined
    }
    if (phaseRef.current === 'morph' || phaseRef.current === 'verified') return undefined
    if (timerRef.current) { globalThis.clearTimeout(timerRef.current); timerRef.current = 0 }
    const code = digitsRef.current.length === length ? digitsRef.current : String(value || '8681').replace(/\D/g, '').padEnd(length, '0').slice(0, length).split('')
    particlesRef.current = buildSwarm(code)
    phaseRef.current = reduced ? 'verified' : 'morph'
    phaseStartRef.current = performance.now()
    syncBlinkTimer()
    if (reduced) setVerifiedVisible(true)
    else timerRef.current = globalThis.setTimeout(() => { phaseRef.current = 'verified'; phaseStartRef.current = performance.now(); setVerifiedVisible(true); wakeLoop() }, 1520)
    wakeLoop()
    return () => { if (timerRef.current) { globalThis.clearTimeout(timerRef.current); timerRef.current = 0 } }
  }, [verified, length, value, buildSwarm, reduced, syncBlinkTimer, wakeLoop])

  useEffect(() => {
    if (error && error !== lastErrorRef.current) {
      completedRef.current = ''
      if (!reduced && scope.current) animate(scope.current, { x: [0, -7, 6, -4, 3, 0] }, { duration: 0.34, ease: [0.22, 1, 0.36, 1] })
      onChangeRef.current?.('', true); inputRef.current?.focus(); wakeLoop()
    }
    lastErrorRef.current = error
  }, [animate, error, onChangeRef, reduced, scope, wakeLoop])

  useEffect(() => {
    if (!autoFocus) return undefined
    const id = globalThis.requestAnimationFrame(() => inputRef.current?.focus())
    return () => globalThis.cancelAnimationFrame(id)
  }, [autoFocus])

  useEffect(() => { wakeLoop() }, [isDark, error, wakeLoop])
  useEffect(() => () => {
    if (timerRef.current) globalThis.clearTimeout(timerRef.current)
    if (blinkTimerRef.current) globalThis.clearInterval(blinkTimerRef.current)
  }, [])

  const sanitize = s => String(s ?? '').replace(/\D/g, '').slice(0, length)

  return (
    <div
      ref={scope} id={generatedId}
      onClick={() => { if (!disabled && !verified) inputRef.current?.focus() }}
      className={`relative flex flex-col items-center select-none ${verified ? 'cursor-default' : 'cursor-text'} ${className}`}
    >
      <input
        ref={inputRef} type="text" inputMode="numeric" autoComplete="one-time-code" aria-label={label}
        aria-invalid={error ? true : undefined} value={value} disabled={disabled || verified}
        onChange={e => onChange?.(sanitize(e.target.value))}
        onKeyDown={e => {
          if (e.key === 'ArrowLeft' || e.key === 'ArrowRight' || e.key === 'Home' || e.key === 'End') e.preventDefault()
        }}
        onSelect={e => { const n = e.currentTarget.value.length; try { e.currentTarget.setSelectionRange(n, n) } catch { /* ignore */ } }}
        onPaste={e => { e.preventDefault(); const pasted = sanitize(e.clipboardData?.getData('text')); if (pasted) onChange?.(pasted) }}
        onFocus={e => { const n = e.currentTarget.value.length; try { e.currentTarget.setSelectionRange(n, n) } catch { /* ignore */ } focusedRef.current = true; syncBlinkTimer(); wakeLoop() }}
        onBlur={() => { focusedRef.current = false; syncBlinkTimer(); wakeLoop() }}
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

export function DotMatrixPinDisplay({ pin = '----', onCopy, className = '' }) {
  const isDark = useIsDarkTheme(), reduced = useReducedMotion()
  const canvasRef = useRef(null), animStartRef = useRef(0), shimmerStartRef = useRef(0), prevPinRef = useRef(pin)
  const isDarkRef = useLatest(isDark), pinRef = useLatest(pin)

  const SLOT_W = 28, SLOT_H = 36, GAP = 5, W = 4 * SLOT_W + 3 * GAP + 4, H = SLOT_H + 4, PITCH = 3.85, RAD = 1.25

  const draw = useCallback(now => {
    const ctx = syncCanvas2D(canvasRef.current, W, H)
    if (!ctx) return false
    const dark = isDarkRef.current, chars = String(pinRef.current || '----').padEnd(4, '-').slice(0, 4).split('')
    const enterElapsed = (now - animStartRef.current) / 1000, shimmerElapsed = shimmerStartRef.current ? (now - shimmerStartRef.current) / 1000 : 99
    const gw = (DOT_COLS - 1) * PITCH, gh = (DOT_ROWS - 1) * PITCH
    let keep = false

    for (let s = 0; s < 4; s++) {
      const sx = 2 + s * (SLOT_W + GAP), sy = 2
      drawRoundedRect(ctx, sx, sy, SLOT_W, SLOT_H, 8)
      ctx.fillStyle = dark ? '#141418' : '#f4f4f8'; ctx.fill()
      ctx.strokeStyle = shimmerElapsed < 0.72 ? (dark ? 'rgba(74, 222, 128, 0.55)' : 'rgba(22, 163, 74, 0.45)') : (dark ? 'rgba(255, 255, 255, 0.12)' : 'rgba(24, 24, 27, 0.10)')
      ctx.lineWidth = 1; ctx.stroke()

      const glyph = DIGIT_FONT[chars[s]] || DIGIT_FONT['-'], slotDelay = s * 0.055
      if (!reduced && (enterElapsed < slotDelay + 0.28 || shimmerElapsed < 0.75)) keep = true

      for (let r = 0; r < DOT_ROWS; r++) for (let c = 0; c < DOT_COLS; c++) {
        const x = sx + (SLOT_W - gw) / 2 + c * PITCH, y = sy + (SLOT_H - gh) / 2 + r * PITCH
        if (glyph[r][c] === '1') {
          const p = reduced ? 1 : easeOutCubic((enterElapsed - slotDelay - r * 0.015) / 0.14)
          const waveDist = Math.abs((s + c / DOT_COLS) / 4 - shimmerElapsed * 1.65)
          const pulse = shimmerElapsed < 0.75 && waveDist < 0.25 ? Math.cos((waveDist / 0.25) * (Math.PI / 2)) : 0
          const style = pulse > 0.15 ? (dark ? '#4ade80' : '#16a34a') : (dark ? `rgba(255,255,255,${0.25 + 0.75 * p})` : `rgba(24,24,27,${0.25 + 0.75 * p})`)
          fillDot(ctx, x, y, RAD * (0.78 + 0.22 * p + pulse * 0.28), style)
        } else fillDot(ctx, x, y, RAD * 0.68, dark ? '#27272e' : '#dcdce6')
      }
    }
    return keep
  }, [H, W, isDarkRef, pinRef, reduced])

  const { wake } = useRafWake(draw)

  useEffect(() => {
    if (pin !== prevPinRef.current) { prevPinRef.current = pin; animStartRef.current = performance.now() }
    wake()
  }, [pin, isDark, wake])

  return (
    <button
      type="button" aria-label={`跨端配对码 ${pin}，点击复制`}
      onClick={() => {
        if (!pin || pin.includes('-')) return
        shimmerStartRef.current = performance.now(); wake()
        globalThis.navigator?.clipboard?.writeText?.(pin).catch(() => {})
        onCopy?.(pin)
      }}
      className={`inline-flex cursor-pointer items-center rounded-xl transition-transform active:scale-[0.97] ${className}`}
    >
      <canvas ref={canvasRef} style={{ width: W, height: H }} className="block" />
    </button>
  )
}
