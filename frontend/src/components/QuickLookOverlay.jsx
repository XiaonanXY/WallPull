import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import { createPortal } from 'react-dom'
import { AnimatePresence, motion, useReducedMotion } from 'motion/react'
import { ArrowsOut, CaretLeft, CaretRight, Desktop, X } from '@phosphor-icons/react'
import { clamp, corsMode, parseResolutionRatio } from '../appConfig.js'
import useEscapeLayer, { hasHigherOverlayLayer } from '../hooks/useEscapeLayer.js'
import { preloadImageUrl } from '../utils/mediaRevealState.js'
import { useI18n } from '../i18n/index.jsx'
import { evictIdleDetailVideos, prewarmDetailVideo } from '../utils/videoElementPool.js'
import ShinyText from './reactbits/ShinyText.jsx'
import MediaSurface from './MediaSurface.jsx'

const QL_SLIDE_EASE = [0.22, 1, 0.36, 1]

/**
 * macOS-style Spacebar Quick Look overlay:
 * Press Space on any hovered/selected card for instant borderless high-res preview.
 * ArrowLeft / ArrowRight step seamlessly; Enter opens full detail; Space / Esc dismisses.
 */
export default function QuickLookOverlay({
  item = null,
  hasPrev = false,
  hasNext = false,
  prevItem = null,
  nextItem = null,
  isNative = false,
  enable2dLiveRender = false,
  paused = false,
  projectPreview = null,
  getScenePoster = null,
  onPrev,
  onNext,
  onSetDesktop,
  onOpenDetail,
  onClose,
}) {
  const open = Boolean(item)
  const { t } = useI18n()
  const itemId = item?.id || null
  const reduceMotion = useReducedMotion()
  const [viewport, setViewport] = useState(() => ({ w: globalThis.innerWidth || 1280, h: globalThis.innerHeight || 860 }))
  const [intrinsicRatioState, setIntrinsicRatioState] = useState({ id: null, ratio: null })
  const [liveSceneRatioState, setLiveSceneRatioState] = useState({ id: null, ratio: null })
  const [navState, setNavState] = useState({ dir: 0, count: 0 })
  const [exitGhost, setExitGhost] = useState(null)
  const exitGhostTimerRef = useRef(0)
  const wasOpenRef = useRef(false)
  const openingDetailRef = useRef(false)
  const knownResRatioRef = useRef(null)
  knownResRatioRef.current = parseResolutionRatio(item?.resolution)

  const handleOpenDetail = useCallback(target => {
    openingDetailRef.current = true
    onOpenDetail?.(target)
  }, [onOpenDetail])

  useEscapeLayer(open, 75, onClose)

  useEffect(() => {
    if (!open) {
      if (wasOpenRef.current) {
        wasOpenRef.current = false
        if (!openingDetailRef.current) evictIdleDetailVideos()
        openingDetailRef.current = false
      }
      if (exitGhostTimerRef.current) { globalThis.clearTimeout(exitGhostTimerRef.current); exitGhostTimerRef.current = 0 }
      setExitGhost(null)
      setNavState({ dir: 0, count: 0 })
      return undefined
    }
    wasOpenRef.current = true
    openingDetailRef.current = false
    const syncViewport = () => setViewport({ w: globalThis.innerWidth || 1280, h: globalThis.innerHeight || 860 })
    syncViewport()
    globalThis.addEventListener('resize', syncViewport)
    return () => globalThis.removeEventListener('resize', syncViewport)
  }, [open])

  useEffect(() => {
    if (!open) return
    for (const n of [nextItem, prevItem]) {
      if (!n) continue
      if (n.previewUrl) preloadImageUrl(n.previewUrl, `${n.id}:${n.previewUrl}`, true)
      if (n.type === 'video' && n.mediaUrl) prewarmDetailVideo(n.mediaUrl, n.previewUrl || '', n.id)
      else if (n.mediaUrl) preloadImageUrl(n.mediaUrl, `${n.id}:${n.mediaUrl}`, true)
    }
  }, [itemId, nextItem, open, prevItem])

  useEffect(() => () => {
    if (exitGhostTimerRef.current) globalThis.clearTimeout(exitGhostTimerRef.current)
    if (wasOpenRef.current && !openingDetailRef.current) evictIdleDetailVideos()
  }, [])

  const handleIntrinsicSize = useCallback(({ width, height }) => {
    if (width > 0 && height > 0 && itemId) {
      const nextRatio = width / height
      const known = knownResRatioRef.current
      if (known && Math.abs(known - nextRatio) / known < 0.04) return
      setIntrinsicRatioState(prev => (prev.id === itemId && prev.ratio && Math.abs(prev.ratio - nextRatio) < 0.015 ? prev : { id: itemId, ratio: nextRatio }))
    }
  }, [itemId])

  const handleLiveSceneState = useCallback(state => {
    if (state?.status === 'playing' && Number.isFinite(state.aspectRatio) && state.aspectRatio > 0 && state.id) {
      const known = knownResRatioRef.current
      if (known && Math.abs(known - state.aspectRatio) / known < 0.04) return
      setLiveSceneRatioState(prev => (prev.id === state.id && prev.ratio && Math.abs(prev.ratio - state.aspectRatio) < 0.015 ? prev : { id: state.id, ratio: state.aspectRatio }))
    }
  }, [])

  const stepNav = useCallback(dir => {
    if ((dir < 0 && !hasPrev) || (dir > 0 && !hasNext)) return
    if (item && !reduceMotion) {
      const isScene = item.originalType === 'scene' && item.type !== 'video'
      const sceneSnap = isScene ? (getScenePoster?.(item.id) || '') : ''
      const ghostSrc = sceneSnap || (item.type === 'video' || isScene ? item.previewUrl || item.mediaUrl : item.mediaUrl || item.previewUrl) || ''
      if (ghostSrc) {
        setExitGhost({ key: `${item.id}:${Date.now()}`, src: ghostSrc, dir })
        if (exitGhostTimerRef.current) globalThis.clearTimeout(exitGhostTimerRef.current)
        exitGhostTimerRef.current = globalThis.setTimeout(() => {
          exitGhostTimerRef.current = 0
          setExitGhost(null)
        }, 320)
      }
    }
    setNavState(prev => ({ dir, count: prev.count + 1 }))
    if (dir < 0) onPrev?.(); else onNext?.()
  }, [getScenePoster, hasNext, hasPrev, item, onNext, onPrev, reduceMotion])

  const frameLayout = useMemo(() => {
    const activeLiveRatio = itemId && liveSceneRatioState.id === itemId ? liveSceneRatioState.ratio : null
    const activeIntrinsicRatio = itemId && intrinsicRatioState.id === itemId ? intrinsicRatioState.ratio : null
    const parsedRatio = parseResolutionRatio(item?.resolution)
    const rawRatio = parsedRatio || activeIntrinsicRatio || activeLiveRatio
    const hasExactRatio = Number.isFinite(rawRatio) && rawRatio > 0
    const ratio = clamp(hasExactRatio ? rawRatio : 16 / 9, 0.25, 4.5)

    const sideInset = hasPrev || hasNext ? 156 : 56
    const maxW = Math.max(220, Math.min(viewport.w - sideInset, 1440))
    const maxH = Math.max(200, Math.min(viewport.h - 116, 900))

    let width = maxW
    let height = width / ratio
    if (height > maxH) {
      height = maxH
      width = height * ratio
    }
    return {
      width: Math.max(120, Math.round(width)),
      height: Math.max(120, Math.round(height)),
      hasExactRatio,
    }
  }, [hasNext, hasPrev, intrinsicRatioState, item?.resolution, itemId, liveSceneRatioState, viewport.h, viewport.w])

  useEffect(() => {
    if (!open) return undefined
    const onKeyDown = e => {
      if (hasHigherOverlayLayer(75)) return
      const activeEl = document.activeElement
      const tag = activeEl?.tagName
      const activeRole = activeEl?.getAttribute?.('role')
      if (e.key === ' ' || e.code === 'Space') {
        if (tag === 'BUTTON' || tag === 'A' || tag === 'INPUT' || activeRole === 'button' || activeRole === 'slider') return
        e.preventDefault()
        e.stopPropagation()
        onClose?.()
      } else if (e.key === 'ArrowLeft' && hasPrev && activeRole !== 'slider') {
        e.preventDefault()
        e.stopPropagation()
        stepNav(-1)
      } else if (e.key === 'ArrowRight' && hasNext && activeRole !== 'slider') {
        e.preventDefault()
        e.stopPropagation()
        stepNav(1)
      } else if (e.key === 'Enter') {
        e.preventDefault()
        e.stopPropagation()
        handleOpenDetail(item)
      }
    }
    globalThis.addEventListener('keydown', onKeyDown, true)
    return () => globalThis.removeEventListener('keydown', onKeyDown, true)
  }, [handleOpenDetail, hasNext, hasPrev, item, onClose, open, stepNav])

  if (typeof document === 'undefined') return null

  return createPortal(
    <AnimatePresence>
      {item ? (
        <motion.div
          role="dialog"
          aria-modal="true"
          aria-label={t.qlPreviewAria(item.title)}
          initial={{ opacity: 0 }}
          animate={{ opacity: 1 }}
          exit={{ opacity: 0 }}
          transition={{ duration: 0.16, ease: 'easeOut' }}
          onMouseDown={e => { if (e.target === e.currentTarget) onClose?.() }}
          className="fixed inset-0 z-75 flex flex-col items-center justify-center bg-black/84 p-6"
        >
          {hasPrev ? (
            <button
              type="button"
              aria-label={t.qlPrev}
              onClick={e => { e.stopPropagation(); e.currentTarget?.blur?.(); stepNav(-1) }}
              className="absolute left-5 z-20 inline-flex h-10 w-10 cursor-pointer items-center justify-center rounded-full border border-white/15 bg-black/50 text-white backdrop-blur-md transition hover:scale-105 hover:bg-black/75"
            >
              <CaretLeft size={18} weight="bold" />
            </button>
          ) : null}

          <motion.div
            initial={reduceMotion ? { opacity: 0 } : { opacity: 0, scale: 0.96 }}
            animate={{ opacity: 1, scale: 1 }}
            exit={reduceMotion ? { opacity: 0 } : { opacity: 0, scale: 0.97 }}
            transition={{ duration: 0.2, ease: QL_SLIDE_EASE }}
            style={{ width: `${frameLayout.width}px`, height: `${frameLayout.height}px` }}
            className={`relative flex shrink-0 items-center justify-center overflow-hidden rounded-[20px] border border-white/12 bg-black/25 shadow-2xl ${reduceMotion ? '' : 'transition-[width,height] duration-[220ms] ease-[cubic-bezier(0.22,1,0.36,1)]'}`}
          >
            {exitGhost && !reduceMotion ? (
              <motion.img
                key={exitGhost.key}
                src={exitGhost.src}
                crossOrigin={corsMode(exitGhost.src)}
                alt=""
                aria-hidden="true"
                draggable="false"
                decoding="async"
                initial={{ opacity: 1, x: 0 }}
                animate={{ opacity: [1, 1, 0], x: -exitGhost.dir * 28 }}
                transition={{ duration: 0.24, times: [0, 0.68, 1], ease: QL_SLIDE_EASE }}
                className={`pointer-events-none absolute inset-0 z-[1] h-full w-full select-none ${frameLayout.hasExactRatio ? 'object-cover' : 'object-contain'}`}
              />
            ) : null}
            <motion.div
              key={item.id}
              initial={navState.dir === 0 ? false : reduceMotion ? { opacity: 0 } : { opacity: 0.001, x: navState.dir * 28 }}
              animate={{ opacity: 1, x: 0 }}
              transition={reduceMotion ? { duration: 0.1 } : { duration: 0.22, ease: QL_SLIDE_EASE }}
              className="relative z-[2] h-full w-full"
            >
              <MediaSurface
                item={item}
                priority={12}
                fit={frameLayout.hasExactRatio ? 'cover' : 'contain'}
                targetSize={{ width: frameLayout.width, height: frameLayout.height }}
                interactive
                paused={paused}
                onIntrinsicSize={handleIntrinsicSize}
                onLiveSceneState={handleLiveSceneState}
                livePreviewEnabled={Boolean(enable2dLiveRender && isNative && item.originalType === 'scene' && item.canRunOriginal && item.type !== 'video' && projectPreview?.liveScene)}
                liveOpenDelayMs={navState.count > 0 ? 35 : 0}
                liveRevision={projectPreview?.revisionById?.get(item.id) || 0}
                liveScene={projectPreview?.liveScene || null}
              />
            </motion.div>
          </motion.div>

          {hasNext ? (
            <button
              type="button"
              aria-label={t.qlNext}
              onClick={e => { e.stopPropagation(); e.currentTarget?.blur?.(); stepNav(1) }}
              className="absolute right-5 z-20 inline-flex h-10 w-10 cursor-pointer items-center justify-center rounded-full border border-white/15 bg-black/50 text-white backdrop-blur-md transition hover:scale-105 hover:bg-black/75"
            >
              <CaretRight size={18} weight="bold" />
            </button>
          ) : null}

          <div className="mt-4 flex max-w-[min(86vw,960px)] items-center gap-3 rounded-full border border-white/15 bg-black/68 px-4 py-2 text-xs text-white shadow-xl backdrop-blur-xl">
            <span className="max-w-72 truncate font-semibold">
              <ShinyText text={item.title} color="#d8d8e6" shineColor="#ffffff" speed={2.6} delay={1.0} className="block truncate" />
            </span>
            {item.resolution ? <span className="shrink-0 tabular-nums text-white/70">{item.resolution}</span> : null}
            <span className="h-3.5 w-px bg-white/18" />
            <button
              type="button"
              disabled={!isNative}
              onClick={e => { e.currentTarget?.blur?.(); onSetDesktop?.(item) }}
              className="inline-flex cursor-pointer items-center gap-1 rounded-full bg-white/12 px-2.5 py-1 font-medium text-white transition hover:bg-white/22 disabled:opacity-45"
            >
              <Desktop size={13} weight="bold" />{t.qlSetDesktop}
            </button>
            <button
              type="button"
              onClick={() => handleOpenDetail(item)}
              className="inline-flex cursor-pointer items-center gap-1 rounded-full bg-primary px-2.5 py-1 font-medium text-primary-content transition hover:brightness-110"
            >
              <ArrowsOut size={13} weight="bold" />{t.qlOpenDetail}
            </button>
            <button
              type="button"
              aria-label={t.qlClose}
              onClick={onClose}
              className="inline-flex h-6 w-6 cursor-pointer items-center justify-center rounded-full text-white/75 transition hover:bg-white/15 hover:text-white"
            >
              <X size={13} weight="bold" />
            </button>
          </div>
        </motion.div>
      ) : null}
    </AnimatePresence>,
    document.body,
  )
}
