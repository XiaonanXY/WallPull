import { useId, useRef } from 'react'
import { LayoutGroup, motion, useReducedMotion } from 'motion/react'
import { arcMotion } from '../arc/arcMotion.js'

/**
 * Unified segmented / pill control across SettingsPage, SuperToolboxDialog, FilterPopover, and SceneLayerStudio.
 *
 * Variants:
 * - 'segmented': Sunken capsule with elevated active pill
 * - 'pill':      Rounded primary-filled active pill
 * - 'arc':       Full-width radiogroup with keyboard arrow navigation
 */
function aspectRectForRatio(ratio, swapped = false) {
  if (!Number.isFinite(ratio) || ratio <= 0) return null
  const effective = swapped ? 1 / ratio : ratio
  let w = Math.sqrt(132 * effective)
  let h = w / effective
  const maxDim = 14.8
  if (w > maxDim) { h *= maxDim / w; w = maxDim }
  if (h > maxDim) { w *= maxDim / h; h = maxDim }
  return { x: Number(((18 - w) / 2).toFixed(2)), y: Number(((18 - h) / 2).toFixed(2)), w: Number(w.toFixed(2)), h: Number(h.toFixed(2)) }
}

function AspectIcon({ option, swapped = false }) {
  const kind = option.kind || option.value
  if (kind === 'free' || kind === 'adaptive') {
    return (
      <svg width={14} height={14} viewBox="0 0 18 18" aria-hidden="true">
        <path d="M3 6.5V4.2A1.2 1.2 0 0 1 4.2 3h2.3M11.5 3h2.3A1.2 1.2 0 0 1 15 4.2v2.3M15 11.5v2.3a1.2 1.2 0 0 1-1.2 1.2h-2.3M6.5 15H4.2A1.2 1.2 0 0 1 3 13.8v-2.3" fill="none" stroke="currentColor" strokeWidth={1.6} strokeLinecap="round" />
        <rect x={6.2} y={6.2} width={5.6} height={5.6} rx={1.2} fill="none" stroke="currentColor" strokeWidth={1.3} strokeDasharray="1.8 1.4" />
      </svg>
    )
  }
  const ratio = option.ratio || (kind === 'square' || kind === '1:1' ? 1 : kind === 'widescreen' ? 16 / 10 : 1)
  const rect = aspectRectForRatio(ratio, swapped)
  if (!rect) return null
  return (
    <svg width={14} height={14} viewBox="0 0 18 18" aria-hidden="true">
      <rect x={rect.x} y={rect.y} width={rect.w} height={rect.h} rx={2} fill="none" stroke="currentColor" strokeWidth={1.55} />
    </svg>
  )
}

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
  aspectIcons = false,
  swapped = false,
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

  const themeFrozen = typeof document !== 'undefined' && document.documentElement.dataset.wpThemeFreeze === '1'
  const transition = reduced || themeFrozen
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
              <span className={isArc ? 'arc-segmented__label' : 'relative z-10 inline-flex items-center justify-center gap-1 whitespace-nowrap'}>
                {aspectIcons ? <span className="inline-flex shrink-0"><AspectIcon option={opt} swapped={swapped} /></span> : opt.icon ? <span className="inline-flex shrink-0">{opt.icon}</span> : null}
                <span>{opt.label}</span>
              </span>
            </button>
          )
        })}
      </div>
    </LayoutGroup>
  )
}
