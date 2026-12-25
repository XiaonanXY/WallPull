import { useCallback, useEffect, useId, useLayoutEffect, useRef, useState } from 'react'
import { CaretDown, Check } from '@phosphor-icons/react'
import useEscapeLayer from '../../hooks/useEscapeLayer.js'

const STEP = 31

export default function GlideSelect({
  options = [], value, onChange, placeholder = 'Select…',
  accentColor = 'var(--color-primary)', surfaceColor = 'var(--color-base-100)', highlightColor = 'color-mix(in oklch, var(--color-base-content) 8%, var(--color-base-200))', textColor = 'var(--color-base-content)',
  radius = 14, menuWidth = 176, placement = 'bottom', align = 'left', disabled = false, ariaLabel = 'Select', className = '',
}) {
  const items = options.map(o => (typeof o === 'string' ? { value: o, label: o } : o))
  const selected = items.findIndex(it => it.value === value)
  const [phase, setPhase] = useState('closed')
  const [active, setActive] = useState(null)
  const [side, setSide] = useState(placement)
  const rootRef = useRef(null), triggerRef = useRef(null), menuRef = useRef(null), pillRef = useRef(null)
  const instant = useRef(false), closeTimer = useRef(0), scrub = useRef(null)
  const id = useId()

  const close = useCallback(mode => {
    setActive(null)
    globalThis.clearTimeout(closeTimer.current)
    const el = menuRef.current
    if (mode === 'instant' || !el) { setPhase('closed'); return }
    el.style.transitionDuration = ''
    el.dataset.state = 'closed'
    setPhase('closing')
    closeTimer.current = globalThis.setTimeout(() => setPhase('closed'), 140)
  }, [])

  useEscapeLayer(phase === 'open', 90, () => { close('instant') })

  useLayoutEffect(() => {
    if (phase !== 'open' || !menuRef.current || !rootRef.current) return undefined
    const el = menuRef.current, r = rootRef.current.getBoundingClientRect(), need = el.offsetHeight + 6
    setSide(placement === 'bottom' && r.bottom + need > window.innerHeight ? 'top' : placement === 'top' && r.top - need < 0 ? 'bottom' : placement)
    el.style.transitionDuration = instant.current ? '0ms' : ''
    el.dataset.state = 'closed'
    const p = pillRef.current
    if (p) {
      p.style.transition = 'none'
      p.style.transform = `translateY(${Math.max(0, selected) * STEP}px)`
      p.style.opacity = '0'
    }
    const raf = globalThis.requestAnimationFrame(() => {
      if (el.isConnected) el.dataset.state = 'open'
      if (p && p.isConnected) p.style.transition = ''
    })
    return () => globalThis.cancelAnimationFrame(raf)
  }, [phase, placement, selected])

  useLayoutEffect(() => {
    const p = pillRef.current
    if (!p || phase !== 'open') return
    if (active === null) { p.style.opacity = '0'; return }
    p.style.transitionDuration = instant.current || p.style.opacity !== '1' ? '0ms, 150ms' : ''
    p.style.transform = `translateY(${active * STEP}px)`
    p.style.opacity = '1'
    instant.current = false
  }, [active, phase])

  useEffect(() => {
    if (phase === 'closed') return undefined
    const onDown = e => { if (rootRef.current && !rootRef.current.contains(e.target)) close('pop') }
    document.addEventListener('pointerdown', onDown, true)
    return () => document.removeEventListener('pointerdown', onDown, true)
  }, [close, phase])

  useEffect(() => () => globalThis.clearTimeout(closeTimer.current), [])

  const openMenu = viaKey => {
    if (disabled) return
    globalThis.clearTimeout(closeTimer.current)
    instant.current = true
    setActive(selected >= 0 ? selected : viaKey ? 0 : null)
    setPhase('open')
  }

  const pick = (i, viaKey) => {
    const it = items[i]
    if (it && it.value !== value) {
      onChange?.(it.value, it)
      if (rootRef.current) rootRef.current.dataset.swap = ''
    }
    close('pop')
    if (viaKey) triggerRef.current?.focus({ preventScroll: true })
    else triggerRef.current?.blur()
  }

  const rowAt = y => {
    const s = scrub.current
    if (!s) return null
    const i = Math.floor((y - s.top) / STEP)
    return i >= 0 && i < items.length ? i : null
  }

  return (
    <div
      ref={rootRef} className={`glide-select${className ? ` ${className}` : ''}`} data-disabled={disabled ? '' : undefined}
      style={{
        '--gs-accent': accentColor, '--gs-surface': surfaceColor, '--gs-highlight': highlightColor, '--gs-text': textColor,
        '--gs-radius': `${radius}px`, '--gs-inner-radius': `${Math.max(3, radius - 4)}px`, '--gs-menu-w': `${menuWidth}px`,
        '--gs-origin': `${side === 'bottom' ? 'top' : 'bottom'} ${align}`,
      }}
      onAnimationEnd={e => { if (e.animationName === 'gs-swap' && rootRef.current) delete rootRef.current.dataset.swap }}
    >
      <button
        ref={triggerRef} type="button" role="combobox" aria-haspopup="listbox" aria-expanded={phase === 'open'}
        aria-controls={`${id}-list`} aria-activedescendant={active !== null ? `${id}-${active}` : undefined}
        aria-label={ariaLabel} disabled={disabled} className="glide-select__trigger"
        onPointerDown={e => { if (e.button !== 0 || disabled) return; if (phase === 'open') { close('pop'); e.currentTarget.blur() } else { e.currentTarget.focus({ preventScroll: true }); openMenu(false) } }}
        onClick={e => { if (e.detail === 0 && !disabled) { if (phase === 'open') close('pop'); else openMenu(true) } }}
        onKeyDown={e => {
          const n = items.length, cur = active ?? Math.max(0, selected)
          if (phase !== 'open') { if (['Enter', ' ', 'ArrowDown', 'ArrowUp'].includes(e.key)) { e.preventDefault(); openMenu(true) } return }
          if (e.key === 'ArrowDown' || e.key === 'ArrowUp') { e.preventDefault(); instant.current = true; setActive(Math.min(n - 1, Math.max(0, active === null ? cur : cur + (e.key === 'ArrowDown' ? 1 : -1)))) }
          else if (e.key === 'Home' || e.key === 'End') { e.preventDefault(); instant.current = true; setActive(e.key === 'Home' ? 0 : n - 1) }
          else if (e.key === 'Enter' || e.key === ' ') { e.preventDefault(); pick(cur, true) }
          else if (e.key === 'Tab') close('instant')
        }}
      >
        <span className="glide-select__label" key={value} data-empty={selected < 0 ? '' : undefined}>{selected >= 0 ? items[selected].label : placeholder}</span>
        <span className="glide-select__chevron" aria-hidden="true"><CaretDown size={12} weight="bold" /></span>
      </button>
      {phase !== 'closed' ? (
        <div ref={menuRef} className="glide-select__menu" data-state="open" data-side={side} data-align={align}>
          <div
            id={`${id}-list`} role="listbox" aria-label={ariaLabel} className="glide-select__list" data-live={active !== null ? '' : undefined}
            onPointerOver={e => { if (e.pointerType !== 'touch' && !scrub.current) { const row = e.target.closest('[data-index]'); if (row) setActive(Number(row.dataset.index)) } }}
            onPointerDown={e => { if (e.button !== 0 || scrub.current) return; try { e.currentTarget.setPointerCapture(e.pointerId) } catch { /* ignore */ } scrub.current = { id: e.pointerId, top: e.currentTarget.getBoundingClientRect().top }; instant.current = true; setActive(rowAt(e.clientY)) }}
            onPointerMove={e => { if (scrub.current?.id === e.pointerId) { const i = rowAt(e.clientY); if (i !== active) setActive(i) } }}
            onPointerUp={e => { if (scrub.current?.id === e.pointerId) { const i = rowAt(e.clientY); scrub.current = null; if (i !== null) pick(i, false) } }}
            onPointerCancel={() => { scrub.current = null }} onLostPointerCapture={() => { scrub.current = null }}
          >
            <span ref={pillRef} className="glide-select__pill" aria-hidden="true" />
            {items.map((it, i) => (
              <div key={it.value} id={`${id}-${i}`} role="option" aria-selected={i === selected} data-index={i} className="glide-select__option">
                <span className="glide-select__name">{it.label}</span>
                {it.tag ? <span className="glide-select__tag">{it.tag}</span> : null}
                <span className="glide-select__check" data-on={i === selected ? '' : undefined} aria-hidden="true"><Check size={13} weight="bold" /></span>
              </div>
            ))}
          </div>
        </div>
      ) : null}
    </div>
  )
}
