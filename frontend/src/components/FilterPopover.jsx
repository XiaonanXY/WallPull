import { useMemo, useState } from 'react'
import { ArrowsClockwise, Eye, EyeSlash, MusicNotes, Stack } from '@phosphor-icons/react'
import { AnimatePresence, motion, useReducedMotion } from 'motion/react'
import { COLOR_BUCKETS, GALLERY_CARD_LAYOUTS, RATING_FILTERS, SORT_MODES, SPEC_FILTERS, SUBSCRIBED_SORT_DIRECTIONS } from '../appConfig.js'
import useEscapeLayer from '../hooks/useEscapeLayer.js'
import { useColorIndexProgress, useScanProgress } from '../hooks/useActivityStore.js'
import ArcChipGroup from './arc/ArcChipGroup.jsx'
import { arcMotion } from './arc/arcMotion.js'
import LatticeLoader from './reactbits/LatticeLoader.jsx'
import CrispColorSwatches from './ui/CrispColorSwatches.jsx'
import SegmentedControl from './ui/SegmentedControl.jsx'

export default function FilterPopover({
  open, galleryCardLayout, sortBy, specFilter, ratingFilter, colorFilter,
  hiddenCount = 0, showHiddenOnly = false, onToggleShowHidden,
  activeFilterCount = 0, hasActiveFilter, colorCounts, sparkColor,
  onChangeCardLayout, onUpdateFilters, onResetFilters, onClose,
}) {
  const reduced = Boolean(useReducedMotion())
  const [hoveredBucket, setHoveredBucket] = useState(null)
  const colorIndexProgress = useColorIndexProgress()
  const scanProgress = useScanProgress()
  const colorIndexRunning = colorIndexProgress.running || scanProgress?.phase === 'color-index'

  useEscapeLayer(Boolean(open), 20, onClose)

  const specOptions = useMemo(
    () => SPEC_FILTERS.map(o => (o.value === 'audio' ? { ...o, icon: <MusicNotes size={12} weight="bold" /> } : o.value === 'layered' ? { ...o, icon: <Stack size={12} weight="bold" /> } : o)),
    [],
  )
  const activeBucket = COLOR_BUCKETS.find(b => b.value === (hoveredBucket ?? colorFilter))

  return (
    <AnimatePresence>
      {open ? (
        <motion.div
          role="dialog"
          aria-label="筛选与排序"
          className="filter-popover"
          initial={reduced ? { opacity: 0 } : { opacity: 0, y: -6, scale: 0.97 }}
          animate={{ opacity: 1, y: 0, scale: 1 }}
          exit={reduced ? { opacity: 0, transition: { duration: 0.1 } } : { opacity: 0, y: -4, scale: 0.98, transition: { duration: arcMotion.duration.exit, ease: arcMotion.ease.standard } }}
          transition={reduced ? { duration: 0.1 } : { duration: arcMotion.duration.standard, ease: arcMotion.ease.enter }}
        >
          <section className="filter-popover__section">
            <h3 className="filter-popover__title">卡片比例</h3>
            <SegmentedControl
              layoutId="filter-aspect-pill"
              ariaLabel="卡片比例"
              options={GALLERY_CARD_LAYOUTS}
              aspectIcons
              value={galleryCardLayout}
              className="grid w-full grid-cols-3"
              itemClassName="w-full px-1.5 text-[11.5px]"
              onChange={onChangeCardLayout}
            />
          </section>
          <section className="filter-popover__section">
            <h3 className="filter-popover__title">排序方式</h3>
            <ArcChipGroup
              label="排序方式"
              options={SORT_MODES}
              value={sortBy === 'subscribed-desc' ? 'subscribed-asc' : sortBy}
              columns={2}
              onValueChange={sortByNext => {
                if (sortByNext === 'subscribed-asc' && (sortBy === 'subscribed-asc' || sortBy === 'subscribed-desc')) {
                  onUpdateFilters({ sortBy: sortBy === 'subscribed-asc' ? 'subscribed-desc' : 'subscribed-asc' })
                } else {
                  onUpdateFilters({ sortBy: sortByNext })
                }
              }}
            />
            {sortBy === 'subscribed-asc' || sortBy === 'subscribed-desc' ? (
              <div className="mt-1.5">
                <SegmentedControl
                  variant="arc"
                  ariaLabel="订阅时间排序方向"
                  options={SUBSCRIBED_SORT_DIRECTIONS}
                  value={sortBy}
                  onChange={dir => onUpdateFilters({ sortBy: dir })}
                />
              </div>
            ) : null}
          </section>
          <section className="filter-popover__section">
            <h3 className="filter-popover__title">规格与特性</h3>
            <ArcChipGroup label="规格与特性" options={specOptions} value={specFilter} fallbackValue="all" columns={3} onValueChange={specNext => onUpdateFilters({ specFilter: specNext })} />
          </section>
          <section className="filter-popover__section">
            <h3 className="filter-popover__title">内容分级</h3>
            <SegmentedControl variant="arc" ariaLabel="内容分级" options={RATING_FILTERS} value={ratingFilter} onChange={ratingNext => onUpdateFilters({ ratingFilter: ratingNext })} />
          </section>
          <section className="filter-popover__section">
            <div className="filter-popover__section-head">
              <h3 className="filter-popover__title">主色调</h3>
              {colorIndexRunning ? (
                <LatticeLoader pattern="dots" cellSize={3} gap={1.5} fontSize={11} color={sparkColor} label="索引中" />
              ) : activeBucket ? (
                <span className="filter-popover__meta">{activeBucket.label} · {colorCounts[activeBucket.value] || 0} 项</span>
              ) : null}
            </div>
            <div className="pt-0.5">
              <CrispColorSwatches
                ariaLabel="按主色调筛选" size={25} className="gap-3.5" value={colorFilter}
                items={COLOR_BUCKETS.map(b => ({ value: b.value, color: b.swatch, label: b.label }))}
                onHoverItem={setHoveredBucket}
                onSelect={v => onUpdateFilters({ colorFilter: colorFilter === v ? null : v })}
              />
            </div>
          </section>
          {hiddenCount > 0 || showHiddenOnly ? (
            <section className="filter-popover__section">
              <button
                type="button"
                onClick={() => onToggleShowHidden?.()}
                className={`flex w-full items-center justify-between rounded-xl border px-3 py-2 text-xs font-medium transition ${
                  showHiddenOnly
                    ? 'border-primary/45 bg-primary/12 text-primary-ink'
                    : 'border-base-300/80 bg-base-200/45 text-base-content/80 hover:border-base-content/25'
                }`}
              >
                <span className="inline-flex items-center gap-1.5">
                  {showHiddenOnly ? <Eye size={14} weight="bold" /> : <EyeSlash size={14} weight="bold" />}
                  {showHiddenOnly ? '正在查看已隐藏壁纸（点击返回）' : '查看已隐藏壁纸'}
                </span>
                <span className="rounded-full bg-base-300/75 px-2 py-0.5 tabular-nums text-[11px]">{hiddenCount}</span>
              </button>
            </section>
          ) : null}
          {hasActiveFilter ? (
            <footer className="filter-popover__footer">
              <span className="filter-popover__summary">已启用 {activeFilterCount} 项筛选</span>
              <button type="button" className="filter-popover__reset" onClick={onResetFilters}><ArrowsClockwise size={12} weight="bold" /><span>重置全部</span></button>
            </footer>
          ) : null}
        </motion.div>
      ) : null}
    </AnimatePresence>
  )
}
