import { forwardRef, useEffect, useImperativeHandle, useLayoutEffect, useRef, useState } from 'react'
import { X } from '@phosphor-icons/react'
import { clamp, prefersReducedMotion } from '../../appConfig.js'
import { attachSmoothCaret } from '../../utils/smoothCaret.js'

const SHUT = 34
const LENS = 15
const INSET = (SHUT - LENS) / 2
const WIDE = 228
const SNUG = 196

const springOf = tune => ({
  k: 0.08 + (tune / 100) * 0.16,
  d: 0.62 + (tune / 100) * 0.2,
})

function applySeekWidth(el, w, span) {
  if (!el) return
  const p = clamp((w - SHUT) / Math.max(1, Math.max(SHUT, span) - SHUT), 0, 1)
  el.style.setProperty('--w', `${w.toFixed(2)}px`)
  el.style.setProperty('--p', p.toFixed(3))
  el.style.setProperty('--say', clamp((p - 0.52) / 0.48, 0, 1).toFixed(3))
}

const SeekSearch = forwardRef(function SeekSearch(
  { value = '', onChange, placeholder = '搜索标题或 ID (Ctrl+F)', ariaLabel = '搜索壁纸', give = 48, spring = 28, paused = false },
  ref,
) {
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
  const skinRef = useRef(null)
  const fieldRef = useRef(null)
  const beatTimerRef = useRef(0)
  const restTimerRef = useRef(0)
  const [open, setOpen] = useState(() => Boolean(value))
  const [press, setPress] = useState(false)
  const [busy, setBusy] = useState(false)

  useEffect(() => {
    if (!open || !fieldRef.current || !skinRef.current) return undefined
    return attachSmoothCaret(fieldRef.current, skinRef.current)
  }, [open])

  const span = snug ? SNUG : WIDE
  const targetWidth = open ? Math.max(SHUT, span) : SHUT
  const curRef = useRef(targetWidth)
  const velRef = useRef(0)

  useEffect(() => { if (value && !open) setOpen(true) }, [open, value])
  useEffect(() => () => { globalThis.clearTimeout(beatTimerRef.current); globalThis.clearTimeout(restTimerRef.current) }, [])

  const setLean = (x, y) => {
    frameRef.current?.style.setProperty('--lx', `${x.toFixed(2)}px`)
    frameRef.current?.style.setProperty('--ly', `${y.toFixed(2)}px`)
  }

  useLayoutEffect(() => { applySeekWidth(frameRef.current, curRef.current, span) }, [span])

  useEffect(() => {
    const el = frameRef.current
    if (!el) return undefined
    if (prefersReducedMotion()) {
      curRef.current = targetWidth
      velRef.current = 0
      applySeekWidth(el, targetWidth, span)
      return undefined
    }
    const { k, d } = springOf(clamp(spring, 0, 100))
    let raf = 0
    let prev = 0
    const tick = t => {
      const dt = prev ? clamp((t - prev) / 16.67, 0, 2.5) : 1
      prev = t
      velRef.current += (targetWidth - curRef.current) * k * dt
      velRef.current *= Math.pow(d, dt)
      curRef.current += velRef.current * dt
      if (Math.abs(targetWidth - curRef.current) < 0.05 && Math.abs(velRef.current) < 0.05) {
        curRef.current = targetWidth
        velRef.current = 0
        applySeekWidth(el, targetWidth, span)
        if (open) fieldRef.current?.dispatchEvent(new Event('wp-caret-sync'))
        raf = 0
        return
      }
      applySeekWidth(el, curRef.current, span)
      raf = globalThis.requestAnimationFrame(tick)
    }
    raf = globalThis.requestAnimationFrame(tick)
    return () => globalThis.cancelAnimationFrame(raf)
  }, [open, span, spring, targetWidth])

  useEffect(() => {
    if (open) fieldRef.current?.dispatchEvent(new Event('wp-caret-sync'))
  }, [open, value])

  useEffect(() => {
    const el = frameRef.current
    if (!el || open || paused || prefersReducedMotion()) {
      setLean(0, 0)
      return undefined
    }
    let raf = 0
    let rect = null
    let rectAt = 0
    let nx = 0
    let ny = 0
    let lx = 0
    let ly = 0
    const invalidate = () => { rect = null }
    const publish = () => {
      raf = 0
      if (nx !== lx || ny !== ly) { lx = nx; ly = ny; setLean(nx, ny) }
    }
    const onMove = e => {
      const now = e.timeStamp
      if (!rect || now - rectAt > 250) { rect = el.getBoundingClientRect(); rectAt = now }
      const dx = e.clientX - (rect.left + rect.width / 2)
      const dy = e.clientY - (rect.top + rect.height / 2)
      const d = Math.hypot(dx, dy)
      const radius = 92
      if (d > radius) {
        if (nx || ny) { nx = 0; ny = 0; if (!raf) raf = globalThis.requestAnimationFrame(publish) }
        return
      }
      const pull = Math.pow(1 - d / radius, 1.4) * (1.8 + (give / 100) * 3.8)
      nx = (dx / (d || 1)) * pull
      ny = (dy / (d || 1)) * pull
      if (!raf) raf = globalThis.requestAnimationFrame(publish)
    }
    const onLeave = () => { nx = 0; ny = 0; rect = null; if (!raf) raf = globalThis.requestAnimationFrame(publish) }
    document.addEventListener('pointermove', onMove, { passive: true })
    document.addEventListener('pointerleave', onLeave)
    window.addEventListener('resize', invalidate, { passive: true })
    window.addEventListener('scroll', invalidate, { passive: true, capture: true })
    return () => {
      document.removeEventListener('pointermove', onMove)
      document.removeEventListener('pointerleave', onLeave)
      window.removeEventListener('resize', invalidate)
      window.removeEventListener('scroll', invalidate, true)
      globalThis.cancelAnimationFrame(raf)
    }
  }, [give, open, paused])

  useImperativeHandle(ref, () => ({
    focus() {
      globalThis.clearTimeout(beatTimerRef.current)
      setPress(false)
      setOpen(true)
      setLean(0, 0)
      globalThis.requestAnimationFrame(() => fieldRef.current?.focus())
    },
    select() { globalThis.requestAnimationFrame(() => fieldRef.current?.select()) },
    blur() { fieldRef.current?.blur() },
  }), [])

  const startOpen = () => {
    if (open) return
    setPress(true)
    setLean(0, 0)
    globalThis.clearTimeout(beatTimerRef.current)
    beatTimerRef.current = globalThis.setTimeout(
      () => { setPress(false); setOpen(true); fieldRef.current?.focus() },
      prefersReducedMotion() ? 0 : 90,
    )
  }

  return (
    <div
      ref={frameRef}
      className="wp-sek"
      data-open={open ? 'true' : 'false'}
      data-press={press ? 'true' : 'false'}
      data-busy={busy ? 'true' : 'false'}
      style={{ '--inset': `${INSET}px`, '--lens': `${LENS}px`, '--shut': `${SHUT}px` }}
    >
      <div ref={skinRef} className="wp-sek-skin">
        <svg className="wp-sek-lens" viewBox="0 0 18 18" aria-hidden="true">
          <circle cx="7.6" cy="7.6" r="5.4" />
          <path d="M11.6 11.6 L15.4 15.4" />
        </svg>
        <input
          ref={fieldRef}
          name="wallpaper-search"
          className="wp-sek-field"
          type="text"
          value={value}
          placeholder={placeholder}
          aria-label={ariaLabel}
          tabIndex={open ? 0 : -1}
          onChange={e => {
            onChange?.(e.target.value)
            setBusy(true)
            globalThis.clearTimeout(restTimerRef.current)
            restTimerRef.current = globalThis.setTimeout(() => setBusy(false), 340)
          }}
          onBlur={() => { if (!String(value || '').trim()) setOpen(false) }}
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
            onClick={() => { onChange?.(''); fieldRef.current?.focus() }}
          >
            <X size={12} weight="bold" />
          </button>
        ) : null}
        {!open ? <button type="button" className="wp-sek-hit" aria-label={ariaLabel} onClick={startOpen} /> : null}
      </div>
    </div>
  )
})

export default SeekSearch
