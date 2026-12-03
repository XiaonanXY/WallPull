import { useRef } from 'react'
import './AspectPresetSelector.css'

/**
 * Computes constant-area proportional SVG rectangle geometry inside an 18x18 viewBox
 * (Bencho Aspect principle: each mark IS the real aspect ratio, equal visual area).
 */
function markRectForRatio(ratio, swapped = false) {
  if (!Number.isFinite(ratio) || ratio <= 0) {
    return null
  }
  const effective = swapped ? 1 / ratio : ratio
  const targetArea = 132
  let w = Math.sqrt(targetArea * effective)
  let h = w / effective
  const maxDim = 14.8
  if (w > maxDim) {
    h *= maxDim / w
    w = maxDim
  }
  if (h > maxDim) {
    w *= maxDim / h
    h = maxDim
  }
  return {
    x: Number(((18 - w) / 2).toFixed(2)),
    y: Number(((18 - h) / 2).toFixed(2)),
    w: Number(w.toFixed(2)),
    h: Number(h.toFixed(2)),
  }
}

function AspectGlyph({ option, swapped = false }) {
  const kind = option.kind || option.value
  if (kind === 'free' || kind === 'adaptive') {
    return (
      <svg className="wp-asp-icon" width={15} height={15} viewBox="0 0 18 18" aria-hidden="true">
        <path
          d="M3 6.5V4.2A1.2 1.2 0 0 1 4.2 3h2.3M11.5 3h2.3A1.2 1.2 0 0 1 15 4.2v2.3M15 11.5v2.3a1.2 1.2 0 0 1-1.2 1.2h-2.3M6.5 15H4.2A1.2 1.2 0 0 1 3 13.8v-2.3"
          fill="none"
          stroke="currentColor"
          strokeWidth={1.6}
          strokeLinecap="round"
        />
        <rect
          x={6.2}
          y={6.2}
          width={5.6}
          height={5.6}
          rx={1.2}
          fill="none"
          stroke="currentColor"
          strokeWidth={1.3}
          strokeDasharray="1.8 1.4"
        />
      </svg>
    )
  }

  let ratio = option.ratio
  if (!ratio) {
    if (kind === 'square' || kind === '1:1') ratio = 1
    else if (kind === 'widescreen') ratio = 16 / 10
  }
  const rect = markRectForRatio(ratio || 1, swapped)
  if (!rect) return null
  return (
    <svg className="wp-asp-icon" width={15} height={15} viewBox="0 0 18 18" aria-hidden="true">
      <rect
        x={rect.x}
        y={rect.y}
        width={rect.w}
        height={rect.h}
        rx={2}
        fill="none"
        stroke="currentColor"
        strokeWidth={1.55}
      />
    </svg>
  )
}

export default function AspectPresetSelector({
  options = [],
  value,
  onChange,
  ariaLabel = '选择比例',
  swapped = false,
  compact = false,
  className = '',
}) {
  const tabRefs = useRef([])
  const count = Math.max(1, options.length)
  const activeIdx = Math.max(
    0,
    options.findIndex(opt => opt.value === value),
  )

  const pick = (idx, focus = false) => {
    const opt = options[idx]
    if (!opt) return
    if (opt.value !== value) onChange?.(opt.value)
    if (focus) tabRefs.current[idx]?.focus()
  }

  const handleKeyDown = event => {
    const dir =
      event.key === 'ArrowRight' || event.key === 'ArrowDown'
        ? 1
        : event.key === 'ArrowLeft' || event.key === 'ArrowUp'
          ? -1
          : 0
    if (!dir) return
    event.preventDefault()
    pick((activeIdx + dir + count) % count, true)
  }

  return (
    <div
      className={`wp-asp-tabs ${className}`}
      role="radiogroup"
      aria-label={ariaLabel}
      onKeyDown={handleKeyDown}
      style={{ gridTemplateColumns: `repeat(${count}, minmax(0, 1fr))` }}
    >
      <span
        className="wp-asp-thumb"
        aria-hidden="true"
        style={{
          width: `calc((100% - 5px) / ${count})`,
          transform: `translateX(${activeIdx * 100}%)`,
        }}
      />
      {options.map((opt, idx) => {
        const checked = idx === activeIdx
        return (
          <button
            key={opt.value}
            ref={el => {
              tabRefs.current[idx] = el
            }}
            type="button"
            role="radio"
            aria-checked={checked}
            tabIndex={checked ? 0 : -1}
            className={`wp-asp-tab${compact ? ' wp-asp-tab--compact' : ''}`}
            onClick={() => pick(idx)}
          >
            <AspectGlyph option={opt} swapped={swapped} />
            <span>{opt.label}</span>
          </button>
        )
      })}
    </div>
  )
}
