import { useCallback, useEffect, useMemo, useState } from 'react'
import { createPortal } from 'react-dom'
import { AnimatePresence, motion, useReducedMotion } from 'motion/react'
import { ArrowsOut, CaretLeft, CaretRight, Desktop, X } from '@phosphor-icons/react'
import { clamp, parseResolutionRatio } from '../appConfig.js'
import useEscapeLayer from '../hooks/useEscapeLayer.js'
import MediaSurface from './MediaSurface.jsx'

/**
 * macOS-style Spacebar Quick Look overlay:
 * Press Space on any hovered/selected card for instant borderless high-res preview.
 * ArrowLeft / ArrowRight step seamlessly; Enter opens full detail; Space / Esc dismisses.
 */
export default function QuickLookOverlay({
  item = null,
  hasPrev = false,
  hasNext = false,
  isNative = false,
  projectPreview = null,
  onPrev,
  onNext,
  onSetDesktop,
  onOpenDetail,
  onClose,
}) {
  const open = Boolean(item)
  const itemId = item?.id || null
  const reduceMotion = useReducedMotion()
  const [viewport, setViewport] = useState(() => ({ w: globalThis.innerWidth || 1280, h: globalThis.innerHeight || 860 }))
  const [intrinsicRatioState, setIntrinsicRatioState] = useState({ id: null, ratio: null })
  const [liveSceneRatioState, setLiveSceneRatioState] = useState({ id: null, ratio: null })

  useEscapeLayer(open, 75, onClose)

  useEffect(() => {
    if (!open) return undefined
    const syncViewport = () => setViewport({ w: globalThis.innerWidth || 1280, h: globalThis.innerHeight || 860 })
    syncViewport()
    globalThis.addEventListener('resize', syncViewport)
    return () => globalThis.removeEventListener('resize', syncViewport)
  }, [open])

  const handleIntrinsicSize = useCallback(({ width, height }) => {
    if (width > 0 && height > 0 && itemId) {
      const nextRatio = width / height
      setIntrinsicRatioState(prev => (prev.id === itemId && prev.ratio && Math.abs(prev.ratio - nextRatio) < 0.005 ? prev : { id: itemId, ratio: nextRatio }))
    }
  }, [itemId])

  const handleLiveSceneState = useCallback(state => {
    if (state?.status === 'playing' && Number.isFinite(state.aspectRatio) && state.aspectRatio > 0 && state.id) {
      setLiveSceneRatioState(prev => (prev.id === state.id && prev.ratio && Math.abs(prev.ratio - state.aspectRatio) < 0.005 ? prev : { id: state.id, ratio: state.aspectRatio }))
    }
  }, [])

  const frameLayout = useMemo(() => {
    const activeLiveRatio = itemId && liveSceneRatioState.id === itemId ? liveSceneRatioState.ratio : null
    const activeIntrinsicRatio = itemId && intrinsicRatioState.id === itemId ? intrinsicRatioState.ratio : null
    const parsedRatio = parseResolutionRatio(item?.resolution)
    const rawRatio = activeLiveRatio || activeIntrinsicRatio || parsedRatio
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
      if (e.key === ' ' || e.code === 'Space') {
        e.preventDefault()
        e.stopPropagation()
        onClose?.()
      } else if (e.key === 'ArrowLeft' && hasPrev) {
        e.preventDefault()
        e.stopPropagation()
        onPrev?.()
      } else if (e.key === 'ArrowRight' && hasNext) {
        e.preventDefault()
        e.stopPropagation()
        onNext?.()
      } else if (e.key === 'Enter') {
        e.preventDefault()
        e.stopPropagation()
        onOpenDetail?.(item)
      }
    }
    globalThis.addEventListener('keydown', onKeyDown, true)
    return () => globalThis.removeEventListener('keydown', onKeyDown, true)
  }, [hasNext, hasPrev, item, onClose, onNext, onOpenDetail, onPrev, open])

  if (typeof document === 'undefined') return null

  return createPortal(
    <AnimatePresence>
      {item ? (
        <motion.div
          role="dialog"
          aria-modal="true"
          aria-label={`极速预览：${item.title}`}
          initial={reduceMotion ? { opacity: 0 } : { opacity: 0 }}
          animate={{ opacity: 1 }}
          exit={{ opacity: 0 }}
          transition={{ duration: 0.16, ease: 'easeOut' }}
          onMouseDown={e => { if (e.target === e.currentTarget) onClose?.() }}
          className="fixed inset-0 z-75 flex flex-col items-center justify-center bg-black/80 p-6 backdrop-blur-md"
        >
          {hasPrev ? (
            <button
              type="button"
              aria-label="上一张壁纸"
              onClick={e => { e.stopPropagation(); onPrev?.() }}
              className="absolute left-5 z-20 inline-flex h-10 w-10 cursor-pointer items-center justify-center rounded-full border border-white/15 bg-black/50 text-white backdrop-blur-md transition hover:scale-105 hover:bg-black/75"
            >
              <CaretLeft size={18} weight="bold" />
            </button>
          ) : null}

          <motion.div
            key={item.id}
            initial={reduceMotion ? { opacity: 0 } : { opacity: 0, scale: 0.96 }}
            animate={{ opacity: 1, scale: 1 }}
            exit={reduceMotion ? { opacity: 0 } : { opacity: 0, scale: 0.97 }}
            transition={{ duration: 0.2, ease: [0.22, 1, 0.36, 1] }}
            style={{ width: `${frameLayout.width}px`, height: `${frameLayout.height}px` }}
            className="relative flex shrink-0 items-center justify-center overflow-hidden rounded-[20px] border border-white/12 bg-black/25 shadow-2xl"
          >
            <MediaSurface
              item={item}
              priority={12}
              fit={frameLayout.hasExactRatio ? 'cover' : 'contain'}
              interactive
              paused={false}
              onIntrinsicSize={handleIntrinsicSize}
              onLiveSceneState={handleLiveSceneState}
              livePreviewEnabled={Boolean(isNative && item.originalType === 'scene' && item.canRunOriginal && item.type !== 'video' && projectPreview?.liveScene)}
              liveRevision={projectPreview?.revisionById?.get(item.id) || 0}
              liveScene={projectPreview?.liveScene || null}
            />
          </motion.div>

          {hasNext ? (
            <button
              type="button"
              aria-label="下一张壁纸"
              onClick={e => { e.stopPropagation(); onNext?.() }}
              className="absolute right-5 z-20 inline-flex h-10 w-10 cursor-pointer items-center justify-center rounded-full border border-white/15 bg-black/50 text-white backdrop-blur-md transition hover:scale-105 hover:bg-black/75"
            >
              <CaretRight size={18} weight="bold" />
            </button>
          ) : null}

          <div className="mt-4 flex max-w-[min(86vw,960px)] items-center gap-3 rounded-full border border-white/15 bg-black/68 px-4 py-2 text-xs text-white shadow-xl backdrop-blur-xl">
            <span className="max-w-72 truncate font-semibold">{item.title}</span>
            {item.resolution ? <span className="shrink-0 tabular-nums text-white/70">{item.resolution}</span> : null}
            <span className="h-3.5 w-px bg-white/18" />
            <button
              type="button"
              disabled={!isNative}
              onClick={() => onSetDesktop?.(item)}
              className="inline-flex cursor-pointer items-center gap-1 rounded-full bg-white/12 px-2.5 py-1 font-medium text-white transition hover:bg-white/22 disabled:opacity-45"
            >
              <Desktop size={13} weight="bold" />设为桌面
            </button>
            <button
              type="button"
              onClick={() => onOpenDetail?.(item)}
              className="inline-flex cursor-pointer items-center gap-1 rounded-full bg-primary px-2.5 py-1 font-medium text-primary-content transition hover:brightness-110"
            >
              <ArrowsOut size={13} weight="bold" />打开详情
            </button>
            <button
              type="button"
              aria-label="关闭极速预览"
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
