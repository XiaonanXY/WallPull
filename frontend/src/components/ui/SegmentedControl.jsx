import { useId, useRef } from 'react'
import { LayoutGroup, motion, useReducedMotion } from 'motion/react'
import { arcMotion } from '../arc/arcMotion.js'

/**
 * Unified segmented / pill control replacing AnimatedPillGroup, ArcSegmentedControl,
 * and repeated wv-segmented blocks across SettingsPage & SuperToolboxDialog.
 *
 * Variants:
 * - 'segmented': Sunken capsule with crisp white/elevated active pill (Settings & Toolbox)
 * - 'pill':      Rounded primary-filled active pill (SceneLayerStudio backdrop selector)
 * - 'arc':       Full-width radiogroup with keyboard arrow navigation (FilterPopover rating)
 */
export default function SegmentedControl({
  options = [],
  value,
  onChange,
  ariaLabel,
  variant = 'segmented',
  layoutId,
  className = '',
  itemClassName = '',
  pointerSelect = false,
  getItemProps = null,
}) {
  const autoId = useId()
  const reduced = Boolean(useReducedMotion())
  const trackRef = useRef(null)
  const pillId = layoutId || `seg-pill-${autoId}`
  const isArc = variant === 'arc'
  const isPill = variant === 'pill'
  const selectedIndex = Math.max(0, options.findIndex(o => o.value === value))

  const handleKeyDown = event => {
    const last = options.length - 1
    if (last < 0) return
    const nextIdx =
      event.key === 'ArrowRight' || event.key === 'ArrowDown'
        ? (selectedIndex === last ? 0 : selectedIndex + 1)
        : event.key === 'ArrowLeft' || event.key === 'ArrowUp'
          ? (selectedIndex === 0 ? last : selectedIndex - 1)
          : event.key === 'Home'
            ? 0
            : event.key === 'End'
              ? last
              : -1
    if (nextIdx < 0 || !options[nextIdx]) return
    event.preventDefault()
    onChange?.(options[nextIdx].value, null)
    trackRef.current?.querySelectorAll('button[data-seg-btn]')?.[nextIdx]?.focus({ preventScroll: true })
  }

  const transition = reduced
    ? { duration: 0 }
    : isArc
      ? arcMotion.spring.morph
      : isPill
        ? { type: 'spring', stiffness: 480, damping: 34 }
        : { type: 'spring', duration: 0.28, bounce: 0 }

  return (
    <LayoutGroup id={autoId}>
      <div
        ref={trackRef}
        role={isArc ? 'radiogroup' : 'group'}
        aria-label={ariaLabel}
        className={
          isPill
            ? `inline-flex items-center gap-0.5 rounded-full border border-base-300/90 bg-base-200/60 p-0.5 ${className}`
            : isArc
              ? `arc-segmented ${className}`
              : `wv-segmented ${className}`
        }
      >
        {options.map((opt, idx) => {
          const active = opt.value === value
          const extraProps = getItemProps ? getItemProps(opt, active) : null
          return (
            <button
              key={String(opt.value)}
              type="button"
              data-seg-btn=""
              role={isArc ? 'radio' : undefined}
              aria-checked={isArc ? active : undefined}
              aria-pressed={isArc ? undefined : active}
              tabIndex={isArc ? (idx === selectedIndex ? 0 : -1) : undefined}
              onKeyDown={isArc ? handleKeyDown : undefined}
              onPointerDown={
                pointerSelect
                  ? event => {
                      if (event.button !== 0) return
                      event.preventDefault()
                      onChange?.(opt.value, event.currentTarget)
                    }
                  : undefined
              }
              onClick={event => {
                if (pointerSelect && event.detail !== 0) return
                onChange?.(opt.value, event.currentTarget)
              }}
              className={
                isPill
                  ? `relative h-7 rounded-full px-3 text-xs font-semibold transition-colors cursor-pointer ${
                      active ? 'text-primary-content' : 'text-base-content/70 hover:text-base-content'
                    } ${itemClassName}`
                  : isArc
                    ? `arc-segmented__button ${itemClassName}`
                    : `wv-segmented__item ${itemClassName}`
              }
              {...extraProps}
            >
              {active ? (
                <motion.span
                  layoutId={pillId}
                  transition={transition}
                  aria-hidden="true"
                  className={
                    isPill
                      ? 'absolute inset-0 rounded-full bg-primary shadow-xs'
                      : isArc
                        ? 'arc-segmented__selection'
                        : 'wv-segmented__pill'
                  }
                />
              ) : null}
              <span className={isArc ? 'arc-segmented__label' : 'relative z-10 whitespace-nowrap'}>{opt.label}</span>
            </button>
          )
        })}
      </div>
    </LayoutGroup>
  )
}
