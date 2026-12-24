import { memo, useCallback, useEffect, useMemo, useRef, useState } from 'react'
import { AnimatePresence, motion } from 'motion/react'
import { MusicNotes, ShieldCheck, Stack } from '@phosphor-icons/react'
import Magnet from './Magnet.jsx'
import HoloCard from './reactbits/HoloCard.jsx'
import PulseHeart from './reactbits/PulseHeart.jsx'
import SpringCheck from './reactbits/SpringCheck.jsx'
import BorderGlow from './BorderGlow.jsx'
import MediaSurface from './MediaSurface.jsx'
import { SPARK_EVENT } from './ClickSpark.jsx'
import { clamp, formatBytes, formatShortDate, parseResolutionDimensions, prefersReducedMotion } from '../appConfig.js'
import { saveVideoTime } from '../utils/mediaRevealState.js'
import useSpringCard from '../hooks/useSpringCard.js'

const CARD_RADIUS = 16
const LIVE_HOVER_DELAY_MS = 180
const DARK_PILL = 'inline-flex items-center gap-1 rounded-full bg-black/62 border border-white/14 px-2 py-0.5 text-[11px] font-medium text-white/95'
const EASE_OUT = [0.22, 1, 0.36, 1]
const EXIT_EASE = [0.32, 0.72, 0, 1]

function computeAdaptiveCardHeight(item, cardSize, fallbackRatio = 0) {
  const { width, height } = parseResolutionDimensions(item?.resolution)
  const ratio = width > 0 && height > 0 ? width / height : fallbackRatio > 0 ? fallbackRatio : item?.type === 'video' ? 16 / 10 : 1
  return Math.max(88, Math.round(cardSize / clamp(ratio, 0.56, 2.4)))
}

function makeSlotVariants(x, y, wasVisible, allReplaced, col, cols, dirHint, reduced) {
  if (reduced) {
    return {
      initial: { x, y, opacity: 0 },
      animate: { x, y, opacity: 1, transition: { duration: 0.06 } },
      exit: { x, y, opacity: 0, pointerEvents: 'none', transition: { duration: 0.06 } },
    }
  }
  const waveIdx = dirHint < 0 ? Math.max(0, cols - 1 - col) : col
  return {
    initial: {
      x: x + dirHint * (allReplaced ? 64 : 14),
      y: allReplaced ? y : y + 8,
      opacity: 0,
      scale: allReplaced ? 1 : 0.985,
    },
    animate: {
      x,
      y,
      opacity: 1,
      scale: 1,
      transition: wasVisible
        ? { duration: 0.28, ease: EASE_OUT }
        : allReplaced
          ? { duration: 0.28, delay: Math.min(waveIdx, 3) * 0.01, ease: EASE_OUT }
          : { duration: 0.22, ease: EASE_OUT },
    },
    exit: ({ dir = 1, replaced = false } = {}) => ({
      x: x - dir * (replaced ? 64 : 18),
      y,
      opacity: 0,
      scale: replaced ? 1 : 0.985,
      pointerEvents: 'none',
      transition: { duration: replaced ? 0.24 : 0.14, ease: EXIT_EASE },
    }),
  }
}

const PreviewCard = memo(function PreviewCard({
  item, mode, selected, selectionMode = false, favorited = false, badgeScheme = 'B',
  cardSize, cardHeight, selectionBorderMode, paused = false, livePreviewEnabled = false, ffmpegAvailable = false,
  liveRevision = 0, liveScene = null, onContextMenuItem, onToggleFavorite, onSelect, onToggleSelect, onHoverItem, onIntrinsicRatio,
}) {
  const selectModsRef = useRef({ shiftKey: false, ctrlKey: false })
  const showArchiveBadge = badgeScheme === 'C' && Boolean(item.isArchivedOffline)
  const resolvedHeight = cardHeight || cardSize
  const { width: resW, height: resH } = parseResolutionDimensions(item?.resolution)
  const hasKnownResolution = resW > 0 && resH > 0

  const handleIntrinsicSize = useCallback(
    size => { if (size?.width > 0 && size?.height > 0) onIntrinsicRatio?.(item.id, size.width / size.height) },
    [item.id, onIntrinsicRatio],
  )

  const cardRef = useRef(null)
  const openFromCard = () => {
    const el = cardRef.current
    if (!el) return
    const videoEl = el.querySelector('video')
    if (videoEl && videoEl.currentTime > 0) saveVideoTime(item.id, videoEl.currentTime)
    const r = el.getBoundingClientRect()
    onSelect?.(item, { left: r.left, top: r.top, width: r.width, height: r.height })
  }

  const mediaPanel = (
    <div className="fusion-card-surface" style={{ borderRadius: CARD_RADIUS }}>
      <BorderGlow active={selected} borderRadius={CARD_RADIUS} mode={selectionBorderMode}>
        <MediaSurface
          key={item.id} item={item} paused={paused} livePreviewEnabled={livePreviewEnabled} ffmpegAvailable={ffmpegAvailable}
          liveRevision={liveRevision} liveScene={liveScene} onIntrinsicSize={onIntrinsicRatio && !hasKnownResolution ? handleIntrinsicSize : null}
        />
        {onToggleSelect ? (
          <div
            className={`fusion-select-wrap absolute top-2.5 left-2.5 z-10 transition-opacity ${selected || selectionMode ? 'is-visible' : ''} ${selected ? 'opacity-100' : selectionMode ? 'opacity-92' : 'opacity-0'}`}
            onClickCapture={e => { selectModsRef.current = { shiftKey: e.shiftKey, ctrlKey: e.ctrlKey || e.metaKey } }}
            onClick={e => e.stopPropagation()} onKeyDown={e => e.stopPropagation()}
          >
            <SpringCheck checked={selected} onChange={() => onToggleSelect(item.id, selectModsRef.current)} boxSize={28} boxRadius={999} bounce={0.32} color="#ffffff" fillColor="var(--color-primary)" checkColor="var(--color-primary-content)" ariaLabel={selected ? '取消多选此壁纸' : '多选此壁纸'} />
          </div>
        ) : null}
        {onToggleFavorite ? (
          <div className="fusion-fav-wrap absolute top-2.5 right-2.5 z-10 opacity-0 transition-opacity" onClick={e => e.stopPropagation()} onKeyDown={e => e.stopPropagation()}>
            <PulseHeart liked={favorited} onChange={() => onToggleFavorite(item.id)} size={17} corner={999} pillColor="rgba(0, 0, 0, 0.44)" idleColor="rgba(255, 255, 255, 0.92)" likedColor="#ff4d6d" label={favorited ? '取消收藏' : '加入收藏'} />
          </div>
        ) : null}
        {item.assetCount > 1 || item.hasAudio || item.hasSceneLayers || showArchiveBadge ? (
          <div data-spring-badges className="pointer-events-none absolute bottom-2.5 left-2.5 z-10 flex flex-wrap items-center gap-1.5">
            {item.hasSceneLayers ? <span aria-hidden="true" className="inline-flex items-center gap-1 rounded-full bg-primary/92 px-2 py-0.5 text-[11px] font-medium text-primary-content shadow-xs"><Stack size={11} weight="bold" />可拆图层</span> : null}
            {item.assetCount > 1 ? <span aria-hidden="true" className={DARK_PILL}>{item.assetCount} 张</span> : null}
            {item.hasAudio ? <span aria-hidden="true" className={DARK_PILL}><MusicNotes size={11} weight="fill" />配乐</span> : null}
            {showArchiveBadge ? <span aria-hidden="true" className="fusion-archive-badge inline-flex items-center gap-1 rounded-full bg-emerald-600/92 px-2 py-0.5 text-[11px] font-medium text-white opacity-0 transition-opacity"><ShieldCheck size={11} weight="fill" />已备份</span> : null}
          </div>
        ) : null}
        {item.type === 'video' ? <span aria-hidden="true" className={`pointer-events-none absolute right-2.5 bottom-2.5 z-10 tracking-tight ${DARK_PILL}`}>{item.duration || '视频'}</span> : null}
      </BorderGlow>
    </div>
  )

  const content = mode === 'magnet'
    ? <Magnet magnetStrength={7} wrapperClassName="fusion-magnet" innerClassName="fusion-magnet-inner">{mediaPanel}</Magnet>
    : mode === 'tilt'
      ? <HoloCard width={cardSize} aspectRatio={cardSize / resolvedHeight} radius={CARD_RADIUS} tiltMax={15} hoverScale={1.03}>{mediaPanel}</HoloCard>
      : mediaPanel

  return (
    <article
      ref={cardRef}
      className="fusion-card" data-spark="off"
      onMouseEnter={() => onHoverItem?.(item)}
      onMouseLeave={() => onHoverItem?.(null)}
      onMouseDown={e => {
        if (e.button === 0 && !e.target.closest('button')) {
          e.preventDefault()
          const ae = document.activeElement
          if (ae && ae !== document.body && !e.currentTarget.contains(ae)) ae.blur?.()
        }
      }}
      onClick={e => {
        if (e.target.closest('button')) return
        if (e.detail > 0) globalThis.dispatchEvent(new CustomEvent(SPARK_EVENT, { detail: { x: e.clientX, y: e.clientY } }))
        if (e.ctrlKey || e.metaKey || e.shiftKey) { onToggleSelect?.(item.id, { shiftKey: e.shiftKey, ctrlKey: e.ctrlKey || e.metaKey }); return }
        openFromCard()
      }}
      onContextMenu={e => { e.preventDefault(); onContextMenuItem?.(item, e.clientX, e.clientY) }}
    >
      {content}
    </article>
  )
})

const WallpaperGalleryGrid = memo(function WallpaperGalleryGrid({
  items, mode, dragMode = 'spline', layoutMode = 'square', transitionDir = 1,
  onSelect, onContextMenuItem, onHoverItem, favoriteIds = [], onToggleFavorite, selectedIds = [], onToggleSelect,
  badgeScheme = 'B', cardSize = 230, cardHeight = 230, columnGap = 64, projectPreview = null,
  livePreviewEnabled = false, ffmpegAvailable = false, liveSceneMode = 'all', gridColumns = 0, selectionBorderMode = 'snake', showSize = false, showSubscribedDate = false,
  skeletonCount = 0, paused = false,
}) {
  const reduceMotion = prefersReducedMotion()
  const selectedSet = useMemo(() => new Set(selectedIds), [selectedIds])
  const favoriteSet = useMemo(() => new Set(favoriteIds), [favoriteIds])
  const selectionMode = selectedIds.length > 0
  const resolvedCardHeight = cardHeight || cardSize
  const isAdaptive = layoutMode === 'adaptive'
  const [intrinsicRatios, setIntrinsicRatios] = useState({})
  const [liveHoverId, setLiveHoverId] = useState(null)
  const liveHoverTimerRef = useRef(0)
  const gridRef = useRef(null)
  useSpringCard(gridRef, !reduceMotion, dragMode)

  const clearLiveHoverTimer = useCallback(() => {
    if (liveHoverTimerRef.current) {
      globalThis.clearTimeout(liveHoverTimerRef.current)
      liveHoverTimerRef.current = 0
    }
  }, [])

  useEffect(() => clearLiveHoverTimer, [clearLiveHoverTimer])

  useEffect(() => {
    clearLiveHoverTimer()
    setLiveHoverId(null)
  }, [clearLiveHoverTimer, items])

  useEffect(() => {
    if (!livePreviewEnabled || paused || liveSceneMode !== 'hover') {
      clearLiveHoverTimer()
      setLiveHoverId(null)
    }
  }, [clearLiveHoverTimer, livePreviewEnabled, liveSceneMode, paused])

  const handleCardHover = useCallback(item => {
    onHoverItem?.(item)
    clearLiveHoverTimer()
    if (!item || !livePreviewEnabled || paused || liveSceneMode !== 'hover' || item.originalType !== 'scene' || !item.canRunOriginal || item.type === 'video') {
      setLiveHoverId(null)
      return
    }
    const targetId = item.id
    liveHoverTimerRef.current = globalThis.setTimeout(() => {
      liveHoverTimerRef.current = 0
      setLiveHoverId(targetId)
    }, LIVE_HOVER_DELAY_MS)
  }, [clearLiveHoverTimer, livePreviewEnabled, liveSceneMode, onHoverItem, paused])

  const handleIntrinsicRatio = useCallback((id, ratio) => {
    if (!id || !Number.isFinite(ratio) || ratio <= 0) return
    setIntrinsicRatios(prev => (prev[id] && Math.abs(prev[id] - ratio) < 0.01 ? prev : { ...prev, [id]: ratio }))
  }, [])

  const cols = Math.max(1, gridColumns || 4)
  const prevSnapshotRef = useRef({ mounted: false, ids: new Set() })
  const prevSnapshot = prevSnapshotRef.current
  useEffect(() => {
    prevSnapshotRef.current = { mounted: true, ids: new Set(items.map(it => it.id)) }
  }, [items])

  const layoutPlan = useMemo(() => {
    const gapX = columnGap > 0 ? columnGap : 64, gapY = 44, metaH = 52
    const colH = new Array(cols).fill(0)
    const itemSlots = items.map((item, idx) => {
      const col = idx % cols, slotHeight = isAdaptive ? computeAdaptiveCardHeight(item, cardSize, intrinsicRatios[item.id]) : resolvedCardHeight
      const x = col * (cardSize + gapX), y = colH[col]
      colH[col] += slotHeight + metaH + gapY
      return { item, slotHeight, x, y, col }
    })
    const skeletonSlots = Array.from({ length: skeletonCount }, (_, i) => {
      const col = (items.length + i) % cols, x = col * (cardSize + gapX), y = colH[col]
      colH[col] += resolvedCardHeight + metaH + gapY
      return { key: `skeleton-${i}`, x, y }
    })
    return {
      renderSlots: [...itemSlots].sort((a, b) => a.item.id.localeCompare(b.item.id)),
      skeletonSlots,
      totalWidth: cols * cardSize + (cols - 1) * gapX,
      totalHeight: Math.max(0, Math.max(...colH) - (items.length + skeletonCount > 0 ? gapY : 0)),
    }
  }, [cardSize, cols, columnGap, intrinsicRatios, isAdaptive, items, resolvedCardHeight, skeletonCount])

  const allReplaced = prevSnapshot.mounted && prevSnapshot.ids.size > 0 && items.length > 0 && items.every(it => !prevSnapshot.ids.has(it.id))
  const transitionMeta = useMemo(() => ({ dir: transitionDir, replaced: allReplaced }), [allReplaced, transitionDir])

  return (
    <section className="fusion-stage" aria-label="壁纸预览" data-columns={gridColumns} style={{ '--card-size': `${cardSize}px`, '--card-height': `${resolvedCardHeight}px`, '--grid-columns': gridColumns || 'auto-fit' }}>
      <div ref={gridRef} className="fusion-grid" style={{ width: `${layoutPlan.totalWidth}px`, height: `${layoutPlan.totalHeight}px` }}>
        <AnimatePresence initial={false} custom={transitionMeta}>
        {layoutPlan.renderSlots.map(({ item, slotHeight, x, y, col }) => {
          const dateSuffix = showSubscribedDate ? formatShortDate(item.subscribedAt) : ''
          const metaLabel = `${item.type === 'video' ? '视频' : '图片'}${item.resolution ? `  ${item.resolution}` : ''}${showSize ? ` · ${formatBytes(item.folderSize || item.fileSize)}` : ''}${dateSuffix ? ` · ${dateSuffix}` : ''}`
          const wasAlreadyVisible = !prevSnapshot.mounted || prevSnapshot.ids.has(item.id)
          const slotVariants = makeSlotVariants(x, y, wasAlreadyVisible, allReplaced, col, cols, transitionDir, reduceMotion)
          const cardLiveEnabled = Boolean(
            livePreviewEnabled
            && (liveSceneMode === 'all' || (liveSceneMode === 'hover' && liveHoverId === item.id)),
          )
          return (
            <motion.div
              key={item.id}
              custom={transitionMeta}
              variants={slotVariants}
              initial={wasAlreadyVisible ? false : 'initial'}
              animate="animate"
              exit="exit"
              style={{ width: `${cardSize}px`, height: `${slotHeight + 52}px` }}
              className="fusion-grid-slot" data-spring-slot data-spring-card-id={item.id}
            >
              <div className="fusion-card-positioner" data-spring-mover>
                <div data-spring-shadow className="spring-elevation-shadow" />
                <PreviewCard
                  item={item} mode={mode} selected={selectedSet.has(item.id)} selectionMode={selectionMode}
                  favorited={favoriteSet.has(item.id)} badgeScheme={badgeScheme} cardSize={cardSize} cardHeight={slotHeight}
                  selectionBorderMode={selectionBorderMode} paused={paused} livePreviewEnabled={cardLiveEnabled} ffmpegAvailable={ffmpegAvailable}
                  liveRevision={projectPreview?.revisionById?.get(item.id) || 0} liveScene={projectPreview?.liveScene || null}
                  onContextMenuItem={onContextMenuItem} onToggleFavorite={onToggleFavorite} onSelect={onSelect}
                  onToggleSelect={onToggleSelect} onHoverItem={handleCardHover} onIntrinsicRatio={handleIntrinsicRatio}
                />
              </div>
              <div className="fusion-meta">
                <p
                  className="fusion-meta-title wp-shiny-text block w-full truncate font-medium"
                  style={{ '--wp-shine-delay': `${-(col * 0.28).toFixed(2)}s` }}
                >
                  {item.title}
                </p>
                <p
                  className="fusion-meta-sub wp-shiny-text mt-1 block w-full truncate text-sm"
                  style={{ '--wp-shine-delay': `${-(col * 0.28 + 0.2).toFixed(2)}s` }}
                >
                  {metaLabel}
                </p>
              </div>
            </motion.div>
          )
        })}
        </AnimatePresence>
        {layoutPlan.skeletonSlots.map(({ key, x, y }) => (
          <div key={key} className="fusion-grid-slot" aria-hidden="true" style={{ width: `${cardSize}px`, height: `${resolvedCardHeight + 52}px`, transform: `translate3d(${x}px, ${y}px, 0)` }}>
            <div className="fusion-card-positioner"><div className="skeleton h-full w-full rounded-[16px]" /></div>
            <div className="fusion-meta space-y-2"><div className="skeleton h-4 w-36" /><div className="skeleton h-3 w-24" /></div>
          </div>
        ))}
      </div>
    </section>
  )
})

export default WallpaperGalleryGrid
