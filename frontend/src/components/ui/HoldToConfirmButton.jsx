import { useCallback, useEffect, useLayoutEffect, useRef, useState } from 'react'
import { useReducedMotion } from 'motion/react'
import { Trash } from '@phosphor-icons/react'
import useIsDarkTheme from '../../hooks/useIsDarkTheme.js'
import { BAYER_4X4, syncCanvas2D, useLatest } from '../../utils/canvasKit.js'

const NUM_SEGMENTS = 18
const SEG_COLS = 4
const SEG_ROWS = 12
const CHECK_PATH_LEN = 18

const TONE_PALETTES = {
  danger: {
    lightIdle: ['#f4eef0', '#e9dfe3', '#efe7ea', '#f2d9e0'],
    darkBack: ['#6a1527', '#8c1d34'], lightBack: ['#9f1239', '#be123c'],
    settled: ['#dd3a57', '#d2314e'], crestHi: ['#ff8ba3', '#f25877'], crestLo: ['#e64260', '#cc2a47'],
    ignHot: ['#ffd5e0', '#ffb2c6'], ignMid: ['#ff6f8c', '#ee3f60'],
    body: ['#f34e6c', '#dc3553', '#a41c34'], lead: ['#fd4161', '#d82d4c'],
  },
  primary: {
    lightIdle: ['#eef0f6', '#e0e3ec', '#e7eaf2', '#dce3f6'],
    darkBack: ['#3b1d7a', '#5b21b6'], lightBack: ['#5b21b6', '#7c3aed'],
    settled: ['#7c3aed', '#6d28d9'], crestHi: ['#c4b5fd', '#a78bfa'], crestLo: ['#8b5cf6', '#6d28d9'],
    ignHot: ['#ede9fe', '#ddd6fe'], ignMid: ['#a78bfa', '#8b5cf6'],
    body: ['#8b5cf6', '#7c3aed', '#5b21b6'], lead: ['#8b5cf6', '#6d28d9'],
  },
}
const DARK_IDLE = ['#18181c', '#232328', '#28282e', '#221a1e']

export default function HoldToConfirmButton({
  label, confirmedLabel = '已完成', onConfirm, duration = 1100,
  icon = <Trash size={14} weight="bold" />, tone = 'danger', disabled = false, fullWidth = false, className = '',
}) {
  const reduced = useReducedMotion(), isDark = useIsDarkTheme()
  const [phase, setPhase] = useState('idle')
  const [pressed, setPressed] = useState(false)

  const canvasRef = useRef(null), btnRef = useRef(null), clipLayerRef = useRef(null)
  const remBaseRef = useRef(null), remClipRef = useRef(null), checkBaseRef = useRef(null), checkClipRef = useRef(null)
  const sourceRef = useRef(null), phaseRef = useRef('idle'), progressRef = useRef(0)
  const holdStartRef = useRef(0), holdBaseRef = useRef(0), drainStartRef = useRef(0), drainBaseRef = useRef(0), doneStartRef = useRef(0)
  const confirmTimerRef = useRef(0), resetTimerRef = useRef(0), rafRef = useRef(0)
  const onConfirmRef = useLatest(onConfirm), isDarkRef = useLatest(isDark), toneRef = useLatest(tone)
  const durationRef = useLatest(duration), reducedRef = useLatest(reduced)

  const drawFrame = useCallback(now => {
    const canvas = canvasRef.current
    if (!canvas) return false
    const rect = canvas.getBoundingClientRect(), W = Math.max(1, Math.round(rect.width)), H = Math.max(1, Math.round(rect.height))
    const ctx = syncCanvas2D(canvas, W, H)
    if (!ctx) return false

    const dark = isDarkRef.current, pal = TONE_PALETTES[toneRef.current === 'danger' ? 'danger' : 'primary']
    const [idleBack, idleA, idleB, leadEmpty] = dark ? DARK_IDLE : pal.lightIdle
    const [settledBack, waveBack] = dark ? pal.darkBack : pal.lightBack
    const curPhase = phaseRef.current, isHolding = curPhase === 'holding', isDone = curPhase === 'done', p = progressRef.current

    const innerW = W - 4, innerH = H - 4, segGap = W < 220 ? 2.2 : 3, segW = (innerW - segGap * (NUM_SEGMENTS - 1)) / NUM_SEGMENTS
    const cellW = Math.max(1, (segW - 0.8 * (SEG_COLS - 1)) / SEG_COLS), cellH = Math.max(1, (innerH - 0.8 * (SEG_ROWS - 1)) / SEG_ROWS)
    const frontSeg = p * NUM_SEGMENTS, uniformWave = isDone ? Math.max(0, (now - doneStartRef.current - 40) / 420) * (NUM_SEGMENTS + 3) : 0

    for (let s = 0; s < NUM_SEGMENTS; s++) {
      const sx = 2 + s * (segW + segGap), f = frontSeg - s
      const isSettledUniform = isDone && s < uniformWave - 1.5
      const isWaveCrest = isDone && s >= uniformWave - 1.5 && s < uniformWave + 1.2
      ctx.fillStyle = isSettledUniform ? settledBack : isWaveCrest ? waveBack : idleBack
      ctx.fillRect(sx, 2, segW, innerH)

      for (let r = 0; r < SEG_ROWS; r++) {
        const cy = 2 + r * (cellH + 0.8)
        for (let c = 0; c < SEG_COLS; c++) {
          const bayer = BAYER_4X4[r & 3][c & 3], ch = (r + c) & 1
          let color = ch ? idleA : idleB
          if (isSettledUniform) color = pal.settled[1 - ch]
          else if (isDone) {
            const dw = s - (uniformWave - 1.5)
            color = dw >= 0 && dw < 2 ? ((1 - Math.abs(dw - 0.8) / 1.2) > bayer * 0.6 ? pal.crestHi[1 - ch] : pal.crestLo[1 - ch])
              : (bayer < 0.35 ? pal.crestHi[1] : ch ? pal.settled[0] : pal.body[2])
          } else if (f > 0) {
            color = f < 1 ? (Math.max(0, Math.min(1, f * 0.95)) > bayer + 0.05 ? pal.lead[1 - ch] : leadEmpty)
              : (isHolding && f < 2.05) ? (Math.max(0, Math.min(1, 1 - Math.abs(f - 1.48) / 0.62)) > bayer * 0.78 ? pal.ignHot[1 - ch] : pal.ignMid[1 - ch])
              : (bayer < 0.25 ? pal.body[0] : bayer < 0.65 ? pal.body[1] : pal.body[2])
          }
          ctx.fillStyle = color
          ctx.fillRect(sx + c * (cellW + 0.8), cy, cellW, cellH)
        }
      }
    }
    return isHolding || (curPhase === 'idle' && p > 0.001) || (isDone && now - doneStartRef.current < 560)
  }, [isDarkRef, toneRef])

  const stopLoop = useCallback(() => { if (rafRef.current) { globalThis.cancelAnimationFrame(rafRef.current); rafRef.current = 0 } }, [])

  const syncVisualRefs = useCallback((pct, remStr, checkFrac) => {
    const clipEl = clipLayerRef.current
    if (clipEl) { clipEl.style.clipPath = `inset(0 ${Math.max(0, 100 - pct)}% 0 0)`; clipEl.style.opacity = pct > 0 ? '1' : '0' }
    if (remStr !== null) {
      const txt = `继续按住 · ${remStr} s`
      if (remBaseRef.current) remBaseRef.current.textContent = txt
      if (remClipRef.current) remClipRef.current.textContent = txt
    }
    if (checkFrac !== null) {
      const off = String(CHECK_PATH_LEN * (1 - checkFrac))
      if (checkBaseRef.current) checkBaseRef.current.style.strokeDashoffset = off
      if (checkClipRef.current) checkClipRef.current.style.strokeDashoffset = off
    }
  }, [])

  const startLoop = useCallback(() => {
    if (rafRef.current) return
    let lastRem = '', lastCheckQ = -1, lastClipQ = -1
    const step = () => {
      const now = performance.now(), dur = Math.max(250, durationRef.current)
      if (phaseRef.current === 'holding') {
        const nextP = reducedRef.current ? 1 : Math.min(1, holdBaseRef.current + Math.max(0, now - holdStartRef.current) / dur)
        progressRef.current = nextP
        const rem = Math.max(0.1, (1 - nextP) * (dur / 1000)).toFixed(1), remChanged = rem !== lastRem, cq = Math.round(nextP * 100)
        if (remChanged) lastRem = rem
        if (cq !== lastClipQ || remChanged) { lastClipQ = cq; syncVisualRefs(cq, remChanged ? rem : null, null) }
        if (nextP >= 1) {
          sourceRef.current = null; doneStartRef.current = now; phaseRef.current = 'done'; setPhase('done'); setPressed(false)
          syncVisualRefs(100, null, reducedRef.current ? 1 : 0); lastCheckQ = -1
          if (confirmTimerRef.current) globalThis.clearTimeout(confirmTimerRef.current)
          if (resetTimerRef.current) globalThis.clearTimeout(resetTimerRef.current)
          confirmTimerRef.current = globalThis.setTimeout(() => {
            confirmTimerRef.current = 0
            onConfirmRef.current?.()
            resetTimerRef.current = globalThis.setTimeout(() => {
              resetTimerRef.current = 0
              if (phaseRef.current !== 'done') return
              sourceRef.current = null; phaseRef.current = 'idle'; progressRef.current = 0; setPhase('idle'); setPressed(false)
              syncVisualRefs(0, (Math.max(250, durationRef.current) / 1000).toFixed(1), 0); drawFrame(performance.now())
            }, 900)
          }, reducedRef.current ? 40 : 340)
        }
      } else if (phaseRef.current === 'idle' && progressRef.current > 0) {
        const nextP = reducedRef.current ? 0 : Math.max(0, drainBaseRef.current - Math.max(0, now - drainStartRef.current) / 260)
        progressRef.current = nextP
        const cq = Math.round(nextP * 100)
        if (cq !== lastClipQ) { lastClipQ = cq; syncVisualRefs(cq, null, null) }
      } else if (phaseRef.current === 'done') {
        const q = Math.round((reducedRef.current ? 1 : Math.max(0, Math.min(1, (now - doneStartRef.current - 70) / 220))) * 24)
        if (q !== lastCheckQ) { lastCheckQ = q; syncVisualRefs(100, null, q / 24) }
      }
      rafRef.current = drawFrame(now) ? globalThis.requestAnimationFrame(step) : 0
    }
    rafRef.current = globalThis.requestAnimationFrame(step)
  }, [drawFrame, durationRef, onConfirmRef, reducedRef, syncVisualRefs])

  useEffect(() => {
    stopLoop()
    if (confirmTimerRef.current) { globalThis.clearTimeout(confirmTimerRef.current); confirmTimerRef.current = 0 }
    if (resetTimerRef.current) { globalThis.clearTimeout(resetTimerRef.current); resetTimerRef.current = 0 }
    sourceRef.current = null; phaseRef.current = 'idle'; progressRef.current = 0; setPhase('idle'); setPressed(false)
    syncVisualRefs(0, (duration / 1000).toFixed(1), 0); drawFrame(performance.now())
  }, [disabled, label, duration, drawFrame, stopLoop, syncVisualRefs])

  useEffect(() => {
    drawFrame(performance.now())
    const btn = btnRef.current
    if (!btn || typeof ResizeObserver === 'undefined') return undefined
    const ro = new ResizeObserver(() => drawFrame(performance.now()))
    ro.observe(btn)
    return () => ro.disconnect()
  }, [isDark, tone, drawFrame])

  useEffect(() => () => {
    stopLoop()
    if (confirmTimerRef.current) globalThis.clearTimeout(confirmTimerRef.current)
    if (resetTimerRef.current) globalThis.clearTimeout(resetTimerRef.current)
  }, [stopLoop])

  const beginHold = src => {
    if (disabled || phaseRef.current === 'done' || sourceRef.current) return
    sourceRef.current = src; holdStartRef.current = performance.now(); holdBaseRef.current = progressRef.current
    phaseRef.current = 'holding'; setPhase('holding'); setPressed(true); startLoop()
  }

  const releaseHold = () => {
    setPressed(false)
    if (!sourceRef.current) return
    sourceRef.current = null
    if (phaseRef.current === 'holding') {
      drainStartRef.current = performance.now(); drainBaseRef.current = progressRef.current
      phaseRef.current = 'idle'; setPhase('idle'); startLoop()
    }
  }

  const isDone = phase === 'done', isHolding = phase === 'holding', isDanger = tone === 'danger'

  useLayoutEffect(() => {
    if (phase !== 'holding') return
    const dur = Math.max(250, durationRef.current)
    syncVisualRefs(Math.round(progressRef.current * 100), Math.max(0.1, (1 - progressRef.current) * (dur / 1000)).toFixed(1), null)
  }, [durationRef, phase, syncVisualRefs])

  const renderContent = (remRef, checkRef) => (isDone ? (
    <>
      <svg width="14" height="14" viewBox="0 0 16 16" fill="none" aria-hidden="true" className="shrink-0">
        <path ref={checkRef} d="M3.2 8.4L6.4 11.6L12.8 4.8" stroke="currentColor" strokeWidth="2.1" strokeLinecap="round" strokeLinejoin="round" strokeDasharray={CHECK_PATH_LEN} style={{ strokeDashoffset: reduced ? 0 : CHECK_PATH_LEN }} />
      </svg>
      <span>{confirmedLabel}</span>
    </>
  ) : isHolding ? <>{icon}<span ref={remRef} /></> : <>{icon}<span>{label}</span></>)

  const idleBorder = isDark
    ? (isDone ? (isDanger ? 'border-[#dc3756]/45' : 'border-primary/50') : isHolding ? (isDanger ? 'border-[#fd4161]/45' : 'border-primary/50') : 'border-white/14')
    : (isDone || isHolding ? (isDanger ? 'border-rose-500/45' : 'border-primary/45') : isDanger ? 'border-rose-300/80' : 'border-base-300')
  const idleTextClass = isDark ? 'text-white [text-shadow:0_1px_2px_rgba(0,0,0,0.42)]' : isDanger ? 'text-rose-700' : 'text-primary-ink'

  return (
    <button
      ref={btnRef} type="button" disabled={disabled} aria-label={isDone ? confirmedLabel : label}
      onPointerDown={e => {
        if (!e.isPrimary || e.button !== 0 || disabled) return
        try { e.currentTarget.setPointerCapture(e.pointerId) } catch { /* ignore */ }
        beginHold('pointer')
      }}
      onPointerMove={e => {
        if (sourceRef.current !== 'pointer') return
        const b = e.currentTarget.getBoundingClientRect()
        if (e.clientX < b.left - 22 || e.clientX > b.right + 22 || e.clientY < b.top - 22 || e.clientY > b.bottom + 22) releaseHold()
      }}
      onPointerUp={releaseHold} onPointerCancel={releaseHold} onLostPointerCapture={releaseHold}
      onKeyDown={e => { if (e.key === ' ' || e.key === 'Enter') { e.preventDefault(); if (!e.repeat) beginHold('key') } }}
      onKeyUp={e => { if (e.key === ' ' || e.key === 'Enter') { e.preventDefault(); if (sourceRef.current === 'key') releaseHold() } }}
      onBlur={releaseHold} onContextMenu={e => e.preventDefault()}
      style={{ transform: pressed && !reduced ? 'scale(0.986)' : 'scale(1)', transition: 'transform 150ms cubic-bezier(0.22, 1, 0.36, 1), border-color 180ms ease' }}
      className={`wp-hold-btn relative inline-flex items-center justify-center overflow-hidden border font-semibold tabular-nums select-none cursor-pointer touch-none disabled:cursor-not-allowed disabled:opacity-45 ${
        fullWidth ? 'h-11 w-full rounded-[13px] px-4 text-[13.5px]' : 'h-9 min-w-[168px] rounded-[11px] px-4 text-xs'
      } ${isDark ? 'bg-[#121215]' : 'bg-[#f4eef0]'} ${idleBorder} ${className}`}
    >
      <canvas ref={canvasRef} aria-hidden="true" className="pointer-events-none absolute inset-0 block h-full w-full" />
      <span className={`pointer-events-none relative z-10 inline-flex items-center gap-1.5 whitespace-nowrap ${idleTextClass}`}>
        {renderContent(remBaseRef, checkBaseRef)}
      </span>
      {!isDark ? (
        <span
          ref={clipLayerRef} aria-hidden="true" style={{ clipPath: 'inset(0 100% 0 0)', opacity: 0 }}
          className="pointer-events-none absolute inset-0 z-20 inline-flex items-center justify-center gap-1.5 whitespace-nowrap text-white [text-shadow:0_1px_2px_rgba(0,0,0,0.34)]"
        >
          {renderContent(remClipRef, checkClipRef)}
        </span>
      ) : null}
    </button>
  )
}
