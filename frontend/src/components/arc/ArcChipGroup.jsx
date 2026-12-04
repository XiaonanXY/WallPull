import { useLayoutEffect, useState } from 'react'
import { animate, motion, useMotionValue, useReducedMotion, useTransform } from 'motion/react'
import { arcMotion } from './arcMotion.js'
function ArcChip({ option, selected, tabbable, reduce, onSelect, onFocusChip }) {
  const grown = useMotionValue(selected ? 1 : 0)
  const checkScale = useTransform(grown, v => Math.min(v, 1.08))
  const checkOpacity = useTransform(grown, v => Math.min(1, v * 1.4))
  const checkDraw = useTransform(grown, v => Math.min(1, Math.max(0.001, v)))

  useLayoutEffect(() => {
    if (reduce) {
      grown.jump(selected ? 1 : 0)
      return undefined
    }
    const controls = animate(grown, selected ? 1 : 0, arcMotion.spring.snappy)
    return () => controls.stop()
  }, [grown, reduce, selected])

  return (
    <button
      type="button"
      className="arc-chip"
      data-arc-chip={option.value}
      aria-pressed={selected}
      tabIndex={tabbable ? 0 : -1}
      onClick={() => onSelect(option.value)}
      onFocus={() => onFocusChip(option.value)}
    >
      <span className="arc-chip__body" data-selected={selected}>
        <span className="arc-chip__surface" aria-hidden="true" />
        <span className="arc-chip__inner">
          {selected ? (
            <motion.span className="arc-chip__check" style={{ scale: checkScale, opacity: checkOpacity }} aria-hidden="true">
              <svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2.8" strokeLinecap="round" strokeLinejoin="round">
                <motion.path d="M4.5 12.5 9.8 17.8 19.5 6.8" style={{ pathLength: checkDraw }} />
              </svg>
            </motion.span>
          ) : option.icon ? (
            <span className="arc-chip__icon" aria-hidden="true">{option.icon}</span>
          ) : null}
          <span className="arc-chip__label">{option.label}</span>
        </span>
      </span>
    </button>
  )
}

export default function ArcChipGroup({
  options = [],
  value = '',
  onValueChange,
  label,
  fallbackValue = null,
  columns = 2,
  className = '',
}) {
  const reduce = Boolean(useReducedMotion())
  const [focused, setFocused] = useState(null)
  const keys = options.map(o => o.value)
  const tabStop = (focused && keys.includes(focused) ? focused : null) ?? (keys.includes(value) ? value : keys[0] ?? null)

  const handleSelect = next => {
    if (next === value) {
      if (fallbackValue !== null && fallbackValue !== value) onValueChange?.(fallbackValue)
      return
    }
    onValueChange?.(next)
  }

  const handleKeyDown = event => {
    const buttons = Array.from(event.currentTarget.querySelectorAll('button[data-arc-chip]'))
    const idx = buttons.indexOf(document.activeElement)
    if (idx < 0) return
    const last = buttons.length - 1
    const moves = {
      ArrowRight: idx === last ? 0 : idx + 1,
      ArrowDown: idx === last ? 0 : idx + 1,
      ArrowLeft: idx === 0 ? last : idx - 1,
      ArrowUp: idx === 0 ? last : idx - 1,
      Home: 0,
      End: last,
    }
    if (!(event.key in moves)) return
    event.preventDefault()
    buttons[moves[event.key]]?.focus({ preventScroll: true })
  }

  return (
    <div
      className={`arc-chip-group ${className}`.trim()}
      style={{ gridTemplateColumns: `repeat(${Math.max(1, columns)}, minmax(0, 1fr))` }}
      role="group"
      aria-label={label}
      onKeyDown={handleKeyDown}
    >
      {options.map(option => (
        <ArcChip
          key={option.value}
          option={option}
          selected={value === option.value}
          tabbable={tabStop === option.value}
          reduce={reduce}
          onSelect={handleSelect}
          onFocusChip={setFocused}
        />
      ))}
    </div>
  )
}
