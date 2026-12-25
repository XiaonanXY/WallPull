import { useCallback, useEffect, useLayoutEffect, useRef } from 'react'
import AppIcon from './AppIcon.jsx'
import useBlurSpringPill from '../../hooks/useBlurSpringPill.js'
import { useI18n } from '../../i18n/index.jsx'

export default function AnimatedPagination({
  items = [],
  currentPage = 1,
  pageCount = 1,
  onStep,
  onSelect,
  onPrefetchPage,
}) {
  const { t } = useI18n()
  const listRef = useRef(null)
  const btnMapRef = useRef(new Map())
  const lastRootWRef = useRef(0)
  const currentPageRef = useRef(currentPage)
  currentPageRef.current = currentPage

  const { pillRef, maxSpanRef, snapTo, animateTo } = useBlurSpringPill({ omega: 12.5 })

  const measureTarget = useCallback(
    (pageNum = currentPageRef.current) => {
      const root = listRef.current
      const btn = btnMapRef.current.get(pageNum)
      if (!root || !btn) return null
      const rr = root.getBoundingClientRect()
      const br = btn.getBoundingClientRect()
      maxSpanRef.current = Math.max(1, rr.width - br.width)
      return { left: br.left - rr.left, width: br.width }
    },
    [maxSpanRef],
  )

  const itemsKey = items.join(',')
  useLayoutEffect(() => {
    const target = measureTarget(currentPage)
    if (target?.width > 0) animateTo(target)
  }, [animateTo, currentPage, itemsKey, measureTarget])

  useEffect(() => {
    const root = listRef.current
    if (!root) return undefined
    lastRootWRef.current = root.getBoundingClientRect().width
    const ro = new ResizeObserver(() => {
      const w = root.getBoundingClientRect().width
      if (Math.abs(w - lastRootWRef.current) < 0.5) return
      lastRootWRef.current = w
      const target = measureTarget()
      if (target?.width > 0) snapTo(target)
    })
    ro.observe(root)
    return () => ro.disconnect()
  }, [measureTarget, snapTo])

  return (
    <nav className="relative isolate flex items-center gap-1" aria-label={t.pageNav}>
      <button
        type="button"
        className="btn btn-ghost btn-sm h-8 w-8 min-w-0 rounded-xl px-0"
        disabled={currentPage <= 1}
        onPointerEnter={() => { if (currentPage > 1) onPrefetchPage?.(currentPage - 1) }}
        onClick={e => { if (e.detail > 0) e.currentTarget.blur(); onStep?.(-1) }}
        aria-label={t.pagePrev}
      >
        <AppIcon name="arrowLeft" size={16} />
      </button>
      <div ref={listRef} className="relative flex items-center gap-1">
        <span
          ref={pillRef}
          aria-hidden="true"
          className="pointer-events-none absolute top-0 left-0 h-8 rounded-xl bg-primary shadow-xs"
          style={{ opacity: 0, willChange: 'transform, width' }}
        />
        {items.map(entry =>
          typeof entry === 'string' ? (
            <span
              key={entry}
              className="relative z-10 inline-flex h-8 w-6 items-center justify-center text-sm text-base-content/55 select-none"
              aria-hidden="true"
            >
              …
            </span>
          ) : (
            <button
              key={entry}
              ref={el => {
                if (el) btnMapRef.current.set(entry, el)
                else btnMapRef.current.delete(entry)
              }}
              type="button"
              aria-current={entry === currentPage ? 'page' : undefined}
              onPointerEnter={() => { if (entry !== currentPage) onPrefetchPage?.(entry) }}
              onClick={e => {
                if (e.detail > 0) e.currentTarget.blur()
                if (entry !== currentPage) onSelect?.(entry)
              }}
              className={`relative z-10 inline-flex h-8 min-w-8 cursor-pointer items-center justify-center rounded-xl px-2.5 text-sm font-medium tabular-nums transition-colors duration-200 ${
                entry === currentPage
                  ? 'text-primary-content'
                  : 'text-base-content/78 hover:bg-base-content/7 hover:text-base-content'
              }`}
            >
              {entry}
            </button>
          ),
        )}
      </div>
      <button
        type="button"
        className="btn btn-ghost btn-sm h-8 w-8 min-w-0 rounded-xl px-0"
        disabled={currentPage >= pageCount}
        onPointerEnter={() => { if (currentPage < pageCount) onPrefetchPage?.(currentPage + 1) }}
        onClick={e => { if (e.detail > 0) e.currentTarget.blur(); onStep?.(1) }}
        aria-label={t.pageNext}
      >
        <AppIcon name="arrowRight" size={16} />
      </button>
    </nav>
  )
}
