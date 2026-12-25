import { useState } from 'react'
import { ArrowsClockwise, Eye, EyeSlash } from '@phosphor-icons/react'
import { AnimatePresence, motion, useReducedMotion } from 'motion/react'
import { COLOR_BUCKETS, GALLERY_CARD_LAYOUTS, RATING_FILTERS, SORT_MODES, SPEC_FILTERS, SUBSCRIBED_SORT_DIRECTIONS } from '../appConfig.js'
import useEscapeLayer from '../hooks/useEscapeLayer.js'
import { useColorIndexProgress, useScanProgress } from '../hooks/useActivityStore.js'
import { useI18n } from '../i18n/index.jsx'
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
  const { t } = useI18n()
  const [hoveredBucket, setHoveredBucket] = useState(null)
  const colorIndexProgress = useColorIndexProgress()
  const scanProgress = useScanProgress()
  const colorIndexRunning = colorIndexProgress.running || scanProgress?.phase === 'color-index'

  useEscapeLayer(Boolean(open), 20, onClose)

  const mapLabels = (list, dict) => list.map(o => ({ ...o, label: dict?.[o.value] ?? o.label }))
  const localizedLayouts = mapLabels(GALLERY_CARD_LAYOUTS, t.aspectLabels)
  const localizedSorts = mapLabels(SORT_MODES, t.sortLabels)
  const localizedSubDirs = mapLabels(SUBSCRIBED_SORT_DIRECTIONS, t.subDirLabels)
  const localizedSpecs = mapLabels(SPEC_FILTERS, t.specLabels)
  const localizedRatings = mapLabels(RATING_FILTERS, t.ratingLabels)
  const localizedColors = mapLabels(COLOR_BUCKETS, t.colorLabels)
  const activeBucket = localizedColors.find(b => b.value === (hoveredBucket ?? colorFilter))

  return (
    <AnimatePresence>
      {open ? (
        <motion.div
          role="dialog"
          aria-label={t.filterSort}
          className="filter-popover"
          initial={reduced ? { opacity: 0 } : { opacity: 0, y: -6, scale: 0.97 }}
          animate={{ opacity: 1, y: 0, scale: 1 }}
          exit={reduced ? { opacity: 0, transition: { duration: 0.1 } } : { opacity: 0, y: -4, scale: 0.98, transition: { duration: arcMotion.duration.exit, ease: arcMotion.ease.standard } }}
          transition={reduced ? { duration: 0.1 } : { duration: arcMotion.duration.standard, ease: arcMotion.ease.enter }}
        >
          <section className="filter-popover__section">
            <h3 className="filter-popover__title">{t.fpAspect}</h3>
            <SegmentedControl
              layoutId="filter-aspect-pill"
              ariaLabel={t.fpAspect}
              options={localizedLayouts}
              value={galleryCardLayout}
              className="grid w-full grid-cols-3"
              itemClassName="w-full px-1.5 text-[11.5px]"
              onChange={onChangeCardLayout}
            />
          </section>
          <section className="filter-popover__section">
            <h3 className="filter-popover__title">{t.fpSort}</h3>
            <ArcChipGroup
              label={t.fpSort}
              options={localizedSorts}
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
                  ariaLabel={t.fpSubDir}
                  options={localizedSubDirs}
                  value={sortBy}
                  onChange={dir => onUpdateFilters({ sortBy: dir })}
                />
              </div>
            ) : null}
          </section>
          <section className="filter-popover__section">
            <h3 className="filter-popover__title">{t.fpSpec}</h3>
            <ArcChipGroup label={t.fpSpec} options={localizedSpecs} value={specFilter} fallbackValue="all" columns={3} onValueChange={specNext => onUpdateFilters({ specFilter: specNext })} />
          </section>
          <section className="filter-popover__section">
            <h3 className="filter-popover__title">{t.fpRating}</h3>
            <SegmentedControl variant="arc" ariaLabel={t.fpRating} options={localizedRatings} value={ratingFilter} onChange={ratingNext => onUpdateFilters({ ratingFilter: ratingNext })} />
          </section>
          <section className="filter-popover__section">
            <div className="filter-popover__section-head">
              <h3 className="filter-popover__title">{t.fpColor}</h3>
              {colorIndexRunning ? (
                <LatticeLoader pattern="dots" cellSize={3} gap={1.5} fontSize={11} color={sparkColor} label={t.fpIndexing} />
              ) : activeBucket ? (
                <span className="filter-popover__meta">{activeBucket.label} · {t.fpItems(colorCounts[activeBucket.value] || 0)}</span>
              ) : null}
            </div>
            <div className="pt-0.5">
              <CrispColorSwatches
                ariaLabel={t.fpColorAria} size={25} className="gap-3.5" value={colorFilter}
                items={localizedColors.map(b => ({ value: b.value, color: b.swatch, label: b.label }))}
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
                  {showHiddenOnly ? t.fpViewingHidden : t.fpViewHidden}
                </span>
                <span className="rounded-full bg-base-300/75 px-2 py-0.5 tabular-nums text-[11px]">{hiddenCount}</span>
              </button>
            </section>
          ) : null}
          {hasActiveFilter ? (
            <footer className="filter-popover__footer">
              <span className="filter-popover__summary">{t.fpActiveSummary(activeFilterCount)}</span>
              <button type="button" className="filter-popover__reset" onClick={onResetFilters}><ArrowsClockwise size={12} weight="bold" /><span>{t.fpResetAll}</span></button>
            </footer>
          ) : null}
        </motion.div>
      ) : null}
    </AnimatePresence>
  )
}
