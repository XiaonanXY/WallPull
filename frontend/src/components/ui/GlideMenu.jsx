import { useCallback, useEffect, useId, useLayoutEffect, useRef, useState } from 'react'
import useEscapeLayer from '../../hooks/useEscapeLayer.js'

const STEP = 31

/**
 * Action popover menu inheriting GlideSelect's tactile sliding-pill highlight,
 * pointer drag-scrubbing, keyboard navigation, and theme-token surfaces.
 */
export default function GlideMenu({
  items = [],
  trigger,
  placement = 'top',
  align = 'left',
  menuWidth = 176,
  ariaLabel = '更多操作',
  triggerClassName = '',
  triggerLabel = ariaLabel,
  onOpenChange = null,
}) {
  const [phase, setPhase] = useState('closed')
  const [active, setActive] = useState(null)
  const [side, setSide] = useState(placement)
  const rootRef = useRef(null)
  const triggerRef = useRef(null)
  const menuRef = useRef(null)
  const pillRef = useRef(null)
  const instant = useRef(false)
  const closeTimer = useRef(0)
  const scrub = useRef(null)
  const id = useId()

  const actionRows = items.filter(it => it && !it.separator)
  const rowEntries = items.reduce((acc, it) => {
    if (!it) return acc
    if (it.separator) acc.push({ separator: true, key: it.key || `sep-${acc.length}` })
    else acc.push({ ...it, actionIndex: acc.filter(r => !r.separator).length })
    return acc
  }, [])

  const close = useCallback(mode => {
    setActive(null)
    globalThis.clearTimeout(closeTimer.current)
    const el = menuRef.current
    if (mode === 'instant' || !el) {
      setPhase('closed')
      onOpenChange?.(false)
      return
    }
    el.style.transitionDuration = ''
    el.dataset.state = 'closed'
    setPhase('closing')
    closeTimer.current = globalThis.setTimeout(() => {
      setPhase('closed')
      onOpenChange?.(false)
    }, 140)
  }, [onOpenChange])

  useEscapeLayer(phase === 'open', 85, () => {
    close('instant')
    triggerRef.current?.focus({ preventScroll: true })
  })

  useLayoutEffect(() => {
    if (phase !== 'open' || !menuRef.current || !rootRef.current) return undefined
    const el = menuRef.current
    const r = rootRef.current.getBoundingClientRect()
    const need = el.offsetHeight + 8
    setSide(
      placement === 'bottom' && r.bottom + need > window.innerHeight
        ? 'top'
        : placement === 'top' && r.top - need < 0
          ? 'bottom'
          : placement,
    )
    el.style.transitionDuration = instant.current ? '0ms' : ''
    el.dataset.state = 'closed'
    const p = pillRef.current
    if (p) {
      p.style.transition = 'none'
      p.style.transform = 'translateY(0px)'
      p.style.opacity = '0'
    }
    const raf = globalThis.requestAnimationFrame(() => {
      if (el.isConnected) el.dataset.state = 'open'
      if (p && p.isConnected) p.style.transition = ''
    })
    return () => globalThis.cancelAnimationFrame(raf)
  }, [phase, placement])

  const getRowOffset = useCallback(actionIndex => {
    const listEl = menuRef.current?.querySelector('.glide-select__list')
    const targetEl = listEl?.querySelector(`[data-action-index="${actionIndex}"]`)
    if (!targetEl || !listEl) return actionIndex * STEP
    return targetEl.offsetTop
  }, [])

  useLayoutEffect(() => {
    const p = pillRef.current
    if (!p || phase !== 'open') return
    if (active === null || !actionRows[active] || actionRows[active].disabled) {
      p.style.opacity = '0'
      return
    }
    const y = getRowOffset(active)
    const isDanger = Boolean(actionRows[active].danger)
    p.style.background = isDanger
      ? 'color-mix(in oklch, var(--color-error) 12%, transparent)'
      : ''
    p.style.transitionDuration = instant.current || p.style.opacity !== '1' ? '0ms, 150ms' : ''
    p.style.transform = `translateY(${y}px)`
    p.style.opacity = '1'
    instant.current = false
  }, [actionRows, active, getRowOffset, phase])

  useEffect(() => {
    if (phase === 'closed') return undefined
    const onDown = e => {
      if (rootRef.current && !rootRef.current.contains(e.target)) close('pop')
    }
    document.addEventListener('pointerdown', onDown, true)
    return () => document.removeEventListener('pointerdown', onDown, true)
  }, [close, phase])

  useEffect(() => () => globalThis.clearTimeout(closeTimer.current), [])

  const openMenu = viaKey => {
    globalThis.clearTimeout(closeTimer.current)
    instant.current = true
    const firstEnabled = actionRows.findIndex(r => !r.disabled)
    setActive(viaKey && firstEnabled >= 0 ? firstEnabled : null)
    setPhase('open')
    onOpenChange?.(true)
  }

  const runAction = (actionIndex, viaKey) => {
    const row = actionRows[actionIndex]
    if (!row || row.disabled) return
    close('pop')
    if (viaKey) triggerRef.current?.focus({ preventScroll: true })
    else triggerRef.current?.blur()
    row.onSelect?.()
  }

  const findEnabled = (start, delta) => {
    const n = actionRows.length
    if (!n) return null
    for (let step = 1; step <= n; step += 1) {
      const idx = (start + delta * step + n) % n
      if (!actionRows[idx].disabled) return idx
    }
    return null
  }

  const hitRowAt = clientY => {
    const listEl = scrub.current?.listEl
    if (!listEl) return null
    const children = listEl.querySelectorAll('[data-action-index]')
    for (const el of children) {
      const r = el.getBoundingClientRect()
      if (clientY >= r.top && clientY <= r.bottom) {
        const idx = Number(el.dataset.actionIndex)
        return actionRows[idx]?.disabled ? null : idx
      }
    }
    return null
  }

  return (
    <div
      ref={rootRef}
      className="glide-select"
      style={{
        '--gs-radius': '14px',
        '--gs-inner-radius': '9px',
        '--gs-menu-w': `${menuWidth}px`,
        '--gs-origin': `${side === 'bottom' ? 'top' : 'bottom'} ${align}`,
      }}
    >
      <button
        ref={triggerRef}
        type="button"
        aria-label={triggerLabel}
        aria-haspopup="menu"
        aria-expanded={phase === 'open'}
        aria-controls={`${id}-menu`}
        className={triggerClassName}
        data-open={phase === 'open' ? 'true' : undefined}
        onPointerDown={e => {
          if (e.button !== 0) return
          if (phase === 'open') {
            close('pop')
            e.currentTarget.blur()
          } else {
            e.currentTarget.focus({ preventScroll: true })
            openMenu(false)
          }
        }}
        onClick={e => {
          if (e.detail === 0) {
            if (phase === 'open') close('pop')
            else openMenu(true)
          }
        }}
        onKeyDown={e => {
          if (phase !== 'open') {
            if (['Enter', ' ', 'ArrowDown', 'ArrowUp'].includes(e.key)) {
              e.preventDefault()
              openMenu(true)
            }
            return
          }
          if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
            e.preventDefault()
            instant.current = true
            const base = active === null ? (e.key === 'ArrowDown' ? -1 : 0) : active
            const next = findEnabled(base, e.key === 'ArrowDown' ? 1 : -1)
            if (next !== null) setActive(next)
          } else if (e.key === 'Home') {
            e.preventDefault()
            instant.current = true
            const next = actionRows.findIndex(r => !r.disabled)
            if (next >= 0) setActive(next)
          } else if (e.key === 'End') {
            e.preventDefault()
            instant.current = true
            for (let i = actionRows.length - 1; i >= 0; i -= 1) {
              if (!actionRows[i].disabled) { setActive(i); break }
            }
          } else if ((e.key === 'Enter' || e.key === ' ') && active !== null) {
            e.preventDefault()
            runAction(active, true)
          } else if (e.key === 'Tab') {
            close('instant')
          }
        }}
      >
        {trigger}
      </button>

      {phase !== 'closed' ? (
        <div
          ref={menuRef}
          id={`${id}-menu`}
          className="glide-select__menu z-40"
          data-state="open"
          data-side={side}
          data-align={align}
        >
          <div
            role="menu"
            aria-label={ariaLabel}
            className="glide-select__list"
            data-live={active !== null ? '' : undefined}
            onPointerOver={e => {
              if (e.pointerType === 'touch' || scrub.current) return
              const rowEl = e.target.closest('[data-action-index]')
              if (!rowEl) return
              const idx = Number(rowEl.dataset.actionIndex)
              setActive(actionRows[idx]?.disabled ? null : idx)
            }}
            onPointerLeave={() => {
              if (!scrub.current) setActive(null)
            }}
            onPointerDown={e => {
              if (e.button !== 0 || scrub.current) return
              try { e.currentTarget.setPointerCapture(e.pointerId) } catch { /* ignore */ }
              scrub.current = { id: e.pointerId, listEl: e.currentTarget }
              instant.current = true
              setActive(hitRowAt(e.clientY))
            }}
            onPointerMove={e => {
              if (scrub.current?.id !== e.pointerId) return
              const idx = hitRowAt(e.clientY)
              if (idx !== active) setActive(idx)
            }}
            onPointerUp={e => {
              if (scrub.current?.id !== e.pointerId) return
              const idx = hitRowAt(e.clientY)
              scrub.current = null
              if (idx !== null) runAction(idx, false)
            }}
            onPointerCancel={() => { scrub.current = null }}
            onLostPointerCapture={() => { scrub.current = null }}
          >
            <span ref={pillRef} className="glide-select__pill" aria-hidden="true" />
            {rowEntries.map(entry =>
              entry.separator ? (
                <div key={entry.key} className="my-1 h-px bg-base-300/75" role="separator" />
              ) : (
                <div
                  key={entry.key}
                  role="menuitem"
                  aria-disabled={entry.disabled ? 'true' : undefined}
                  data-action-index={entry.actionIndex}
                  className={`glide-select__option gap-2 ${entry.danger ? 'text-error' : ''} ${entry.disabled ? 'cursor-not-allowed opacity-45' : 'cursor-pointer'}`}
                >
                  {entry.icon ? <span className={`inline-flex shrink-0 ${entry.danger ? '' : 'opacity-80'}`}>{entry.icon}</span> : null}
                  <span className="glide-select__name">{entry.label}</span>
                </div>
              ),
            )}
          </div>
        </div>
      ) : null}
    </div>
  )
}
