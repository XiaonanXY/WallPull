import { forwardRef, useEffect, useImperativeHandle, useRef, useState } from 'react'
import { useReducedMotion } from 'motion/react'
import { X } from '@phosphor-icons/react'
import './SeekSearch.css'

const clamp = (v, lo, hi) => Math.min(hi, Math.max(lo, v))

const springOf = tune => ({
  k: 0.08 + (tune / 100) * 0.16,
  d: 0.62 + (tune / 100) * 0.2,
})

function useSeekSpring(target, tune = 28, instant = false) {
  const [at, setAt] = useState(target)
  const curRef = useRef(target)
  const velRef = useRef(0)
  const rafRef = useRef(0)

  useEffect(() => {
    if (instant) {
      curRef.current = target
      velRef.current = 0
      setAt(target)
      return undefined
    }
    const { k, d } = springOf(tune)
    let prev = 0
    const tick = t => {
      const dt = prev ? clamp((t - prev) / 16.67, 0, 2.5) : 1
      prev = t
      velRef.current += (target - curRef.current) * k * dt
      velRef.current *= Math.pow(d, dt)
      curRef.current += velRef.current * dt
      if (Math.abs(target - curRef.current) < 0.05 && Math.abs(velRef.current) < 0.05) {
        curRef.current = target
        velRef.current = 0
        setAt(target)
        rafRef.current = 0
        return
      }
      setAt(curRef.current)
      rafRef.current = globalThis.requestAnimationFrame(tick)
    }
    rafRef.current = globalThis.requestAnimationFrame(tick)
    return () => {
      globalThis.cancelAnimationFrame(rafRef.current)
      rafRef.current = 0
    }
  }, [target, tune, instant])

  return at
}

const SHUT = 34
const LENS = 15
const INSET = (SHUT - LENS) / 2
const WIDE = 228
const SNUG = 196

const SeekSearch = forwardRef(function SeekSearch(
  {
    value = '',
    onChange,
    placeholder = '搜索标题或 ID (Ctrl+F)',
    ariaLabel = '搜索壁纸',
    give = 48,
    spring = 28,
  },
  ref,
) {
  const reduced = Boolean(useReducedMotion())
  const [snug, setSnug] = useState(
    () => typeof window !== 'undefined' && window.matchMedia('(max-width: 760px)').matches,
  )
  useEffect(() => {
    const mq = window.matchMedia('(max-width: 760px)')
    const sync = () => setSnug(mq.matches)
    mq.addEventListener('change', sync)
    return () => mq.removeEventListener('change', sync)
  }, [])

  const frameRef = useRef(null)
  const fieldRef = useRef(null)
  const beatTimerRef = useRef(0)
  const restTimerRef = useRef(0)

  const [open, setOpen] = useState(() => Boolean(value))
  const [press, setPress] = useState(false)
  const [busy, setBusy] = useState(false)
  const [lean, setLean] = useState({ x: 0, y: 0 })

  useEffect(() => {
    if (value && !open) {
      setOpen(true)
    }
  }, [open, value])

  useEffect(
    () => () => {
      globalThis.clearTimeout(beatTimerRef.current)
      globalThis.clearTimeout(restTimerRef.current)
    },
    [],
  )

  useImperativeHandle(
    ref,
    () => ({
      focus() {
        globalThis.clearTimeout(beatTimerRef.current)
        setPress(false)
        setOpen(true)
        setLean({ x: 0, y: 0 })
        globalThis.requestAnimationFrame(() => {
          fieldRef.current?.focus()
        })
      },
      select() {
        globalThis.requestAnimationFrame(() => {
          fieldRef.current?.select()
        })
      },
      blur() {
        fieldRef.current?.blur()
      },
    }),
    [],
  )

  const span = snug ? SNUG : WIDE
  const targetWidth = open ? Math.max(SHUT, span) : SHUT
  const w = useSeekSpring(targetWidth, clamp(spring, 0, 100), reduced)
  const p = clamp((w - SHUT) / Math.max(1, Math.max(SHUT, span) - SHUT), 0, 1)

  // Subtle magnetic cursor lean when closed; completely disabled while open
  useEffect(() => {
    const el = frameRef.current
    if (!el || open || reduced) {
      setLean({ x: 0, y: 0 })
      return undefined
    }
    let raf = 0
    let next = { x: 0, y: 0 }
    const publish = () => {
      raf = 0
      setLean(next)
    }
    const onMove = e => {
      const b = el.getBoundingClientRect()
      const dx = e.clientX - (b.left + b.width / 2)
      const dy = e.clientY - (b.top + b.height / 2)
      const d = Math.hypot(dx, dy)
      const radius = 92
      if (d > radius) {
        if (next.x || next.y) {
          next = { x: 0, y: 0 }
          if (!raf) raf = globalThis.requestAnimationFrame(publish)
        }
        return
      }
      const pull = Math.pow(1 - d / radius, 1.4) * (1.8 + (give / 100) * 3.8)
      next = { x: (dx / (d || 1)) * pull, y: (dy / (d || 1)) * pull }
      if (!raf) raf = globalThis.requestAnimationFrame(publish)
    }
    const onLeave = () => {
      next = { x: 0, y: 0 }
      if (!raf) raf = globalThis.requestAnimationFrame(publish)
    }
    document.addEventListener('pointermove', onMove, { passive: true })
    document.addEventListener('pointerleave', onLeave)
    return () => {
      document.removeEventListener('pointermove', onMove)
      document.removeEventListener('pointerleave', onLeave)
      globalThis.cancelAnimationFrame(raf)
    }
  }, [open, give, reduced])

  const startOpen = () => {
    if (open) return
    setPress(true)
    setLean({ x: 0, y: 0 })
    globalThis.clearTimeout(beatTimerRef.current)
    beatTimerRef.current = globalThis.setTimeout(() => {
      setPress(false)
      setOpen(true)
      fieldRef.current?.focus()
    }, reduced ? 0 : 90)
  }

  const handleBlur = () => {
    if (String(value || '').trim()) return
    setOpen(false)
  }

  const markTyping = () => {
    setBusy(true)
    globalThis.clearTimeout(restTimerRef.current)
    restTimerRef.current = globalThis.setTimeout(() => setBusy(false), 340)
  }

  return (
    <div
      ref={frameRef}
      className="wp-sek"
      data-open={open ? 'true' : 'false'}
      data-press={press ? 'true' : 'false'}
      data-busy={busy ? 'true' : 'false'}
      style={{
        '--w': `${w.toFixed(2)}px`,
        '--p': p.toFixed(3),
        '--say': clamp((p - 0.52) / 0.48, 0, 1).toFixed(3),
        '--lx': `${lean.x.toFixed(2)}px`,
        '--ly': `${lean.y.toFixed(2)}px`,
        '--inset': `${INSET}px`,
        '--lens': `${LENS}px`,
        '--shut': `${SHUT}px`,
      }}
    >
      <div className="wp-sek-skin">
        <svg className="wp-sek-lens" viewBox="0 0 18 18" aria-hidden="true">
          <circle cx="7.6" cy="7.6" r="5.4" />
          <path d="M11.6 11.6 L15.4 15.4" />
        </svg>

        <input
          ref={fieldRef}
          className="wp-sek-field"
          type="text"
          value={value}
          placeholder={placeholder}
          aria-label={ariaLabel}
          tabIndex={open ? 0 : -1}
          onChange={e => {
            onChange?.(e.target.value)
            markTyping()
          }}
          onBlur={handleBlur}
          onKeyDown={e => {
            if (e.key !== 'Escape') return
            e.preventDefault()
            e.stopPropagation()
            onChange?.('')
            setOpen(false)
            fieldRef.current?.blur()
          }}
        />

        {open && value ? (
          <button
            type="button"
            className="wp-sek-clear"
            aria-label="清空搜索"
            onMouseDown={e => e.preventDefault()}
            onClick={() => {
              onChange?.('')
              fieldRef.current?.focus()
            }}
          >
            <X size={12} weight="bold" />
          </button>
        ) : null}

        {!open ? (
          <button
            type="button"
            className="wp-sek-hit"
            aria-label={ariaLabel}
            onClick={startOpen}
          />
        ) : null}
      </div>
    </div>
  )
})

export default SeekSearch
