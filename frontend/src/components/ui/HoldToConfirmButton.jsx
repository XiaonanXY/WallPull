import { useCallback, useEffect, useRef, useState } from 'react'
import { useReducedMotion } from 'motion/react'
import { Trash } from '@phosphor-icons/react'
import useIsDarkTheme from '../../hooks/useIsDarkTheme.js'

const BAYER_4X4 = [
  [0, 8 / 16, 2 / 16, 10 / 16],
  [12 / 16, 4 / 16, 14 / 16, 6 / 16],
  [3 / 16, 11 / 16, 1 / 16, 9 / 16],
  [15 / 16, 7 / 16, 13 / 16, 5 / 16],
]

const NUM_SEGMENTS = 18
const SEG_COLS = 4
const SEG_ROWS = 12
const CHECK_PATH_LEN = 18

export default function HoldToConfirmButton({
  label,
  confirmedLabel = '已完成',
  onConfirm,
  duration = 1100,
  icon = <Trash size={14} weight="bold" />,
  tone = 'danger',
  disabled = false,
  fullWidth = false,
  className = '',
}) {
  const reduced = useReducedMotion()
  const isDark = useIsDarkTheme()
  const [phase, setPhase] = useState('idle') // 'idle' | 'holding' | 'done'
  const [pressed, setPressed] = useState(false)
  const [remainingText, setRemainingText] = useState(() => (duration / 1000).toFixed(1))
  const [checkDraw, setCheckDraw] = useState(0)
  const [clipPct, setClipPct] = useState(0)

  const canvasRef = useRef(null)
  const btnRef = useRef(null)
  const sourceRef = useRef(null)
  const phaseRef = useRef('idle')
  const progressRef = useRef(0)
  const holdStartRef = useRef(0)
  const holdBaseRef = useRef(0)
  const drainStartRef = useRef(0)
  const drainBaseRef = useRef(0)
  const doneStartRef = useRef(0)
  const confirmTimerRef = useRef(0)
  const rafRef = useRef(0)
  const onConfirmRef = useRef(onConfirm)
  onConfirmRef.current = onConfirm
  const isDarkRef = useRef(isDark)
  isDarkRef.current = isDark
  const toneRef = useRef(tone)
  toneRef.current = tone
  const durationRef = useRef(duration)
  durationRef.current = duration
  const reducedRef = useRef(reduced)
  reducedRef.current = reduced

  const drawFrame = useCallback((now) => {
    const canvas = canvasRef.current
    if (!canvas) return false
    const ctx = canvas.getContext('2d')
    if (!ctx) return false

    const rect = canvas.getBoundingClientRect()
    const W = Math.max(1, Math.round(rect.width))
    const H = Math.max(1, Math.round(rect.height))
    const dpr = globalThis.devicePixelRatio || 1
    if (canvas.width !== W * dpr || canvas.height !== H * dpr) {
      canvas.width = W * dpr
      canvas.height = H * dpr
    }

    const dark = isDarkRef.current
    const isDanger = toneRef.current === 'danger'
    const curPhase = phaseRef.current
    const isHolding = curPhase === 'holding'
    const isDone = curPhase === 'done'
    const p = progressRef.current

    ctx.setTransform(dpr, 0, 0, dpr, 0, 0)
    ctx.clearRect(0, 0, W, H)

    const padX = 2
    const padY = 2
    const innerW = W - padX * 2
    const innerH = H - padY * 2
    const segGap = W < 220 ? 2.2 : 3
    const segW = (innerW - segGap * (NUM_SEGMENTS - 1)) / NUM_SEGMENTS
    const cellGap = 0.8
    const cellW = Math.max(1, (segW - cellGap * (SEG_COLS - 1)) / SEG_COLS)
    const cellH = Math.max(1, (innerH - cellGap * (SEG_ROWS - 1)) / SEG_ROWS)
    const frontSeg = p * NUM_SEGMENTS
    const uniformWave = isDone ? Math.max(0, (now - doneStartRef.current - 40) / 420) * (NUM_SEGMENTS + 3) : 0

    // Palette tuned for both Obsidian Dark and Porcelain Light modes
    const idleBack = dark ? '#18181c' : isDanger ? '#f4eef0' : '#eef0f6'
    const idleCellA = dark ? '#232328' : isDanger ? '#e9dfe3' : '#e0e3ec'
    const idleCellB = dark ? '#28282e' : isDanger ? '#efe7ea' : '#e7eaf2'
    const leadEmpty = dark ? '#221a1e' : isDanger ? '#f2d9e0' : '#dce3f6'

    const settledBack = isDanger ? (dark ? '#6a1527' : '#9f1239') : (dark ? '#3b1d7a' : '#5b21b6')
    const waveBack = isDanger ? (dark ? '#8c1d34' : '#be123c') : (dark ? '#5b21b6' : '#7c3aed')
    const settledA = isDanger ? '#dd3a57' : '#7c3aed'
    const settledB = isDanger ? '#d2314e' : '#6d28d9'
    const crestHiA = isDanger ? '#ff8ba3' : '#c4b5fd'
    const crestHiB = isDanger ? '#f25877' : '#a78bfa'
    const crestLoA = isDanger ? '#e64260' : '#8b5cf6'
    const crestLoB = isDanger ? '#cc2a47' : '#6d28d9'
    const ignHotA = isDanger ? '#ffd5e0' : '#ede9fe'
    const ignHotB = isDanger ? '#ffb2c6' : '#ddd6fe'
    const ignMidA = isDanger ? '#ff6f8c' : '#a78bfa'
    const ignMidB = isDanger ? '#ee3f60' : '#8b5cf6'
    const bodyHi = isDanger ? '#f34e6c' : '#8b5cf6'
    const bodyMid = isDanger ? '#dc3553' : '#7c3aed'
    const bodyLo = isDanger ? '#a41c34' : '#5b21b6'
    const leadHi = isDanger ? '#fd4161' : '#8b5cf6'
    const leadLo = isDanger ? '#d82d4c' : '#6d28d9'

    for (let s = 0; s < NUM_SEGMENTS; s++) {
      const sx = padX + s * (segW + segGap)
      const f = frontSeg - s
      const isSettledUniform = isDone && s < uniformWave - 1.5
      const isWaveCrest = isDone && s >= uniformWave - 1.5 && s < uniformWave + 1.2

      ctx.fillStyle = isSettledUniform ? settledBack : isWaveCrest ? waveBack : idleBack
      ctx.fillRect(sx, padY, segW, innerH)

      for (let r = 0; r < SEG_ROWS; r++) {
        const cy = padY + r * (cellH + cellGap)
        for (let c = 0; c < SEG_COLS; c++) {
          const cx = sx + c * (cellW + cellGap)
          const bayer = BAYER_4X4[r & 3][c & 3]
          const checker = (r + c) & 1

          let color = checker ? idleCellA : idleCellB
          if (isSettledUniform) {
            color = checker ? settledA : settledB
          } else if (isDone) {
            const distWave = s - (uniformWave - 1.5)
            if (distWave >= 0 && distWave < 2.0) {
              const crest = 1 - Math.abs(distWave - 0.8) / 1.2
              color = crest > bayer * 0.6 ? (checker ? crestHiA : crestHiB) : (checker ? crestLoA : crestLoB)
            } else {
              color = bayer < 0.35 ? crestHiB : checker ? settledA : bodyLo
            }
          } else if (f > 0) {
            if (f < 1.0) {
              const localProb = Math.max(0, Math.min(1, f * 0.95))
              color = localProb > bayer + 0.05 ? (checker ? leadHi : leadLo) : leadEmpty
            } else if (isHolding && f < 2.05) {
              const peak = Math.max(0, Math.min(1, 1 - Math.abs(f - 1.48) / 0.62))
              color = peak > bayer * 0.78 ? (checker ? ignHotA : ignHotB) : (checker ? ignMidA : ignMidB)
            } else {
              color = bayer < 0.25 ? bodyHi : bayer < 0.65 ? bodyMid : bodyLo
            }
          }
          ctx.fillStyle = color
          ctx.fillRect(cx, cy, cellW, cellH)
        }
      }
    }

    const doneAnimActive = isDone && now - doneStartRef.current < 560
    const drainingActive = curPhase === 'idle' && p > 0.001
    return isHolding || drainingActive || doneAnimActive
  }, [])

  const stopLoop = useCallback(() => {
    if (rafRef.current) {
      globalThis.cancelAnimationFrame(rafRef.current)
      rafRef.current = 0
    }
  }, [])

  const startLoop = useCallback(() => {
    if (rafRef.current) return
    let lastRemLabel = ''
    let lastCheckQ = -1
    let lastClipQ = -1

    const step = () => {
      const now = performance.now()
      const dur = Math.max(250, durationRef.current)

      if (phaseRef.current === 'holding') {
        const heldMs = Math.max(0, now - holdStartRef.current)
        const nextP = reducedRef.current ? 1 : Math.min(1, holdBaseRef.current + heldMs / dur)
        progressRef.current = nextP

        const rem = Math.max(0.1, (1 - nextP) * (dur / 1000)).toFixed(1)
        if (rem !== lastRemLabel) {
          lastRemLabel = rem
          setRemainingText(rem)
        }
        const cq = Math.round(nextP * 100)
        if (cq !== lastClipQ) {
          lastClipQ = cq
          setClipPct(cq)
        }

        if (nextP >= 1) {
          sourceRef.current = null
          doneStartRef.current = now
          phaseRef.current = 'done'
          setPhase('done')
          setPressed(false)
          setClipPct(100)
          lastCheckQ = -1
          if (confirmTimerRef.current) globalThis.clearTimeout(confirmTimerRef.current)
          confirmTimerRef.current = globalThis.setTimeout(() => {
            confirmTimerRef.current = 0
            onConfirmRef.current?.()
          }, reducedRef.current ? 40 : 340)
        }
      } else if (phaseRef.current === 'idle' && progressRef.current > 0) {
        const de = Math.max(0, now - drainStartRef.current)
        const nextP = reducedRef.current ? 0 : Math.max(0, drainBaseRef.current - de / 260)
        progressRef.current = nextP
        const cq = Math.round(nextP * 100)
        if (cq !== lastClipQ) {
          lastClipQ = cq
          setClipPct(cq)
        }
      } else if (phaseRef.current === 'done') {
        const delElapsed = now - doneStartRef.current
        const draw = reducedRef.current ? 1 : Math.max(0, Math.min(1, (delElapsed - 70) / 220))
        const q = Math.round(draw * 24)
        if (q !== lastCheckQ) {
          lastCheckQ = q
          setCheckDraw(q / 24)
        }
      }

      const keepGoing = drawFrame(now)
      if (keepGoing) {
        rafRef.current = globalThis.requestAnimationFrame(step)
      } else {
        rafRef.current = 0
      }
    }

    rafRef.current = globalThis.requestAnimationFrame(step)
  }, [drawFrame])

  // Reset on disabled/label change
  useEffect(() => {
    stopLoop()
    if (confirmTimerRef.current) {
      globalThis.clearTimeout(confirmTimerRef.current)
      confirmTimerRef.current = 0
    }
    sourceRef.current = null
    phaseRef.current = 'idle'
    progressRef.current = 0
    setPhase('idle')
    setPressed(false)
    setCheckDraw(0)
    setClipPct(0)
    setRemainingText((duration / 1000).toFixed(1))
    drawFrame(performance.now())
  }, [disabled, label, duration, drawFrame, stopLoop])

  // Repaint static LED lattice when theme, tone, or container size changes (0% idle GPU)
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
  }, [stopLoop])

  const beginHold = src => {
    if (disabled || phaseRef.current === 'done' || sourceRef.current) return
    sourceRef.current = src
    holdStartRef.current = performance.now()
    holdBaseRef.current = progressRef.current
    phaseRef.current = 'holding'
    setPhase('holding')
    setPressed(true)
    startLoop()
  }

  const releaseHold = () => {
    setPressed(false)
    if (!sourceRef.current) return
    sourceRef.current = null
    if (phaseRef.current === 'holding') {
      drainStartRef.current = performance.now()
      drainBaseRef.current = progressRef.current
      phaseRef.current = 'idle'
      setPhase('idle')
      startLoop()
    }
  }

  const isDone = phase === 'done'
  const isHolding = phase === 'holding'
  const isDanger = tone === 'danger'

  const content = isDone ? (
    <>
      <svg width="14" height="14" viewBox="0 0 16 16" fill="none" aria-hidden="true" className="shrink-0">
        <path
          d="M3.2 8.4L6.4 11.6L12.8 4.8"
          stroke="currentColor"
          strokeWidth="2.1"
          strokeLinecap="round"
          strokeLinejoin="round"
          strokeDasharray={CHECK_PATH_LEN}
          strokeDashoffset={CHECK_PATH_LEN * (1 - checkDraw)}
        />
      </svg>
      <span>{confirmedLabel}</span>
    </>
  ) : isHolding ? (
    <>
      {icon}
      <span>继续按住 · {remainingText} s</span>
    </>
  ) : (
    <>
      {icon}
      <span>{label}</span>
    </>
  )

  const idleBorder = isDark
    ? isDone
      ? isDanger ? 'border-[#dc3756]/45' : 'border-primary/50'
      : isHolding
        ? isDanger ? 'border-[#fd4161]/45' : 'border-primary/50'
        : 'border-white/14'
    : isDone || isHolding
      ? isDanger ? 'border-rose-500/45' : 'border-primary/45'
      : isDanger ? 'border-rose-300/80' : 'border-base-300'

  const idleTextClass = isDark
    ? 'text-white [text-shadow:0_1px_2px_rgba(0,0,0,0.42)]'
    : isDanger ? 'text-rose-700' : 'text-primary-ink'

  return (
    <button
      ref={btnRef}
      type="button"
      disabled={disabled}
      aria-label={isDone ? confirmedLabel : label}
      onPointerDown={e => {
        if (!e.isPrimary || e.button !== 0 || disabled) return
        try { e.currentTarget.setPointerCapture(e.pointerId) } catch { /* ignore */ }
        beginHold('pointer')
      }}
      onPointerMove={e => {
        if (sourceRef.current !== 'pointer') return
        const box = e.currentTarget.getBoundingClientRect()
        const slack = 22
        if (e.clientX < box.left - slack || e.clientX > box.right + slack || e.clientY < box.top - slack || e.clientY > box.bottom + slack) {
          releaseHold()
        }
      }}
      onPointerUp={releaseHold}
      onPointerCancel={releaseHold}
      onLostPointerCapture={releaseHold}
      onKeyDown={e => {
        if (e.key !== ' ' && e.key !== 'Enter') return
        e.preventDefault()
        if (!e.repeat) beginHold('key')
      }}
      onKeyUp={e => {
        if (e.key !== ' ' && e.key !== 'Enter') return
        e.preventDefault()
        if (sourceRef.current === 'key') releaseHold()
      }}
      onBlur={releaseHold}
      onContextMenu={e => e.preventDefault()}
      style={{
        transform: pressed && !reduced ? 'scale(0.986)' : 'scale(1)',
        transition: 'transform 150ms cubic-bezier(0.22, 1, 0.36, 1), border-color 180ms ease',
      }}
      className={`wp-hold-btn relative inline-flex items-center justify-center overflow-hidden border font-semibold tabular-nums select-none cursor-pointer touch-none disabled:cursor-not-allowed disabled:opacity-45 ${
        fullWidth ? 'h-11 w-full rounded-[13px] px-4 text-[13.5px]' : 'h-9 min-w-[168px] rounded-[11px] px-4 text-xs'
      } ${isDark ? 'bg-[#121215]' : 'bg-[#f4eef0]'} ${idleBorder} ${className}`}
    >
      <canvas ref={canvasRef} aria-hidden="true" className="pointer-events-none absolute inset-0 block h-full w-full" />

      {/* Base label (visible on unlit LED region) */}
      <span className={`pointer-events-none relative z-10 inline-flex items-center gap-1.5 whitespace-nowrap ${idleTextClass}`}>
        {content}
      </span>

      {/* High-contrast pure-white label clipped strictly to the advancing lit LED frontier in light mode */}
      {!isDark && clipPct > 0 ? (
        <span
          aria-hidden="true"
          style={{ clipPath: `inset(0 ${Math.max(0, 100 - clipPct)}% 0 0)` }}
          className="pointer-events-none absolute inset-0 z-20 inline-flex items-center justify-center gap-1.5 whitespace-nowrap text-white [text-shadow:0_1px_2px_rgba(0,0,0,0.34)]"
        >
          {content}
        </span>
      ) : null}
    </button>
  )
}
