import { useCallback, useEffect, useLayoutEffect, useRef } from 'react'
import { useReducedMotion } from 'motion/react'
import { clamp } from '../../appConfig.js'
import useBlurSpringPill from '../../hooks/useBlurSpringPill.js'

export default function BlurDistanceTabs({ items, value, onChange, ariaLabel = '壁纸类型', className = '' }) {
  const reduceMotion = Boolean(useReducedMotion())
  const rootRef = useRef(null)
  const buttonRefs = useRef([])
  const mutedRefs = useRef([])
  const activeRefs = useRef([])
  const metricsRef = useRef([])
  const lastRootW = useRef(0)

  const activeIndex = Math.max(0, items.findIndex(item => item.value === value))
  const activeIndexRef = useRef(activeIndex)
  activeIndexRef.current = activeIndex

  const onFrame = useCallback((x, w) => {
    const metrics = metricsRef.current
    const pillRight = x + w
    for (let i = 0; i < metrics.length; i += 1) {
      const m = metrics[i]
      if (!m || m.width <= 0) continue
      const cover = clamp(Math.max(0, Math.min(pillRight, m.left + m.width) - Math.max(x, m.left)) / m.width, 0, 1)
      if (mutedRefs.current[i]) mutedRefs.current[i].style.opacity = (1 - cover).toFixed(3)
      if (activeRefs.current[i]) activeRefs.current[i].style.opacity = cover.toFixed(3)
    }
  }, [])

  const { pillRef, maxSpanRef, snapTo, animateTo } = useBlurSpringPill({ omega: 9, maxBlur: 4, onFrame })

  const measureTabs = useCallback(() => {
    const root = rootRef.current
    if (!root) return []
    const rr = root.getBoundingClientRect()
    const next = items.map((_, i) => {
      const r = buttonRefs.current[i]?.getBoundingClientRect()
      return r ? { left: r.left - rr.left, width: r.width } : { left: 0, width: 0 }
    })
    metricsRef.current = next
    maxSpanRef.current = next.length >= 2 ? Math.max(1, Math.abs(next[next.length - 1].left - next[0].left)) : 1
    return next
  }, [items, maxSpanRef])

  useLayoutEffect(() => {
    const target = measureTabs()[activeIndex]
    if (target?.width > 0) animateTo(target, reduceMotion)
  }, [activeIndex, animateTo, items, measureTabs, reduceMotion])

  useEffect(() => {
    const root = rootRef.current
    if (!root) return undefined
    lastRootW.current = root.getBoundingClientRect().width
    const ro = new ResizeObserver(() => {
      const w = root.getBoundingClientRect().width
      if (Math.abs(w - lastRootW.current) < 0.5) return
      lastRootW.current = w
      const target = measureTabs()[activeIndexRef.current]
      if (target?.width > 0) snapTo(target)
    })
    ro.observe(root)
    return () => ro.disconnect()
  }, [measureTabs, snapTo])

  return (
    <div ref={rootRef} className={`blur-dist-tabs ${className}`.trim()} role="tablist" aria-label={ariaLabel}>
      <span ref={pillRef} className="blur-dist-tabs__pill" aria-hidden="true" />
      {items.map((item, idx) => {
        const isActive = idx === activeIndex
        return (
          <button
            key={item.value}
            ref={el => { buttonRefs.current[idx] = el }}
            type="button"
            role="tab"
            aria-selected={isActive}
            tabIndex={isActive ? 0 : -1}
            className="blur-dist-tabs__tab"
            onClick={e => {
              if (e.detail > 0) e.currentTarget.blur()
              onChange(item.value)
            }}
            onKeyDown={e => {
              if (e.key !== 'ArrowRight' && e.key !== 'ArrowLeft') return
              e.preventDefault()
              const nextIdx = (idx + (e.key === 'ArrowRight' ? 1 : items.length - 1)) % items.length
              onChange(items[nextIdx].value)
              buttonRefs.current[nextIdx]?.focus()
            }}
          >
            <span ref={el => { mutedRefs.current[idx] = el }} className="blur-dist-tabs__label blur-dist-tabs__label--muted">
              {item.label}
            </span>
            <span ref={el => { activeRefs.current[idx] = el }} className="blur-dist-tabs__label blur-dist-tabs__label--active" aria-hidden="true">
              {item.label}
            </span>
          </button>
        )
      })}
    </div>
  )
}
