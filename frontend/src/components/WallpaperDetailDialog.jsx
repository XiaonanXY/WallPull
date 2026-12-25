import { useCallback, useEffect, useId, useMemo, useRef, useState } from 'react'
import { createPortal } from 'react-dom'
import { AnimatePresence, animate, motion, useMotionValue, useReducedMotion, useTransform } from 'motion/react'
import {
  ArrowSquareOut, Camera, CaretDown, CaretLeft, CaretRight, Check, Copy, Crop,
  Desktop, DeviceTablet, DotsThree, DownloadSimple, FolderOpen, MagicWand, MusicNotes,
  PaperPlaneTilt, Pause, PencilSimple, Play, SlidersHorizontal, Stack, Trash, VideoCamera, X,
} from '@phosphor-icons/react'
import GlideSelect from './reactbits/GlideSelect.jsx'
import GlideMenu from './ui/GlideMenu.jsx'
import LiquidToggle from './ui/LiquidToggle.jsx'
import PixelHeartButton from './ui/PixelHeartButton.jsx'
import ShinyText from './reactbits/ShinyText.jsx'
import RollingDigits from './ui/RollingDigits.jsx'
import MediaSurface from './MediaSurface.jsx'
import useEscapeLayer, { hasHigherOverlayLayer } from '../hooks/useEscapeLayer.js'
import { playGlobalAudioTrack, seekGlobalAudio, syncDetailAutoAudio, toggleGlobalAudio, useGlobalAudioMeta, useGlobalAudioTime } from '../hooks/useGlobalAudio.js'
import usePanZoom from '../hooks/usePanZoom.js'
import { useI18n } from '../i18n/index.jsx'
import {
  IMAGE_EXPORT_FORMATS, VIDEO_EXPORT_FORMATS, clamp, corsMode, formatBytes,
  formatClock, isLocalImportedWorkshop, parseResolutionDimensions, parseResolutionRatio,
} from '../appConfig.js'
import { preloadImageUrl } from '../utils/mediaRevealState.js'
import { clearDetailVideoPool, prewarmDetailVideo } from '../utils/videoElementPool.js'

const DETAIL_SLIDE_EASE = [0.22, 1, 0.36, 1]
const FRAME_SIZE_TRANSITION = 'transition-[width,height] duration-[240ms] ease-[cubic-bezier(0.22,1,0.36,1)]'

function DetailAudioProgress({ activeForItem, trackAvailable }) {
  const { t } = useI18n()
  const { currentTime, duration } = useGlobalAudioTime()
  const cur = activeForItem ? currentTime || 0 : 0
  const dur = activeForItem ? duration || 0 : 0
  return (
    <>
      <input type="range" aria-label={t.dtAudioSeek} min={0} max={dur || 100} step={0.1} value={Math.min(cur, dur || 100)} disabled={!trackAvailable || dur <= 0} onChange={e => { if (activeForItem) seekGlobalAudio(Number(e.target.value)) }} className="range range-primary range-xs min-w-20 flex-1" />
      <span className="shrink-0 tabular-nums text-[11px] text-base-content/68"><RollingDigits value={`${formatClock(cur)} / ${formatClock(dur)}`} /></span>
    </>
  )
}

function DetailAudioBar({ item, audioTracks, isNative, sendNativeMessage }) {
  const { t } = useI18n()
  const globalAudio = useGlobalAudioMeta()
  const [trackIndex, setTrackIndex] = useState(0)
  useEffect(() => { setTrackIndex(0) }, [item.id])

  const activeForItem = Boolean(globalAudio?.item?.id === item.id)
  const globalMatchIdx = activeForItem ? audioTracks.findIndex(t => t.origIndex === globalAudio.trackIndex) : -1
  const displayIdx = globalMatchIdx >= 0 ? globalMatchIdx : clamp(trackIndex, 0, audioTracks.length - 1)
  const displayTrack = audioTracks[displayIdx] || audioTracks[0]
  if (!displayTrack) return null

  const playing = Boolean(activeForItem && globalAudio?.playing)

  return (
    <div className="mt-3 flex shrink-0 flex-wrap items-center gap-3 rounded-xl border border-base-300/80 bg-base-200/55 px-3.5 py-2">
      <button type="button" className="btn btn-primary btn-sm h-8 w-8 min-w-0 shrink-0 rounded-full px-0" aria-label={playing ? t.dtPauseAudio : t.dtPlayAudio} disabled={!displayTrack.url} onClick={() => (activeForItem ? toggleGlobalAudio() : playGlobalAudioTrack(item, displayTrack.origIndex ?? 0))}>
        {playing ? <Pause size={14} weight="fill" /> : <Play size={14} weight="fill" />}
      </button>
      <div className="flex min-w-0 flex-1 items-center gap-2.5">
        <MusicNotes size={15} weight="fill" className="shrink-0 text-primary-ink" />
        <span className="max-w-44 truncate text-xs font-semibold">{displayTrack.name}</span>
        {audioTracks.length > 1 ? (
          <button type="button" className="btn btn-ghost btn-xs h-6 min-h-0 rounded-full px-2 text-[11px]" onClick={() => { const nextIdx = (displayIdx + 1) % audioTracks.length; setTrackIndex(nextIdx); playGlobalAudioTrack(item, audioTracks[nextIdx]?.origIndex ?? nextIdx) }}>
            {t.dtTrack(displayIdx + 1, audioTracks.length)}
          </button>
        ) : null}
        <DetailAudioProgress activeForItem={activeForItem} trackAvailable={Boolean(displayTrack.url)} />
      </div>
      <div className="flex shrink-0 items-center gap-1">
        <button type="button" className="btn btn-ghost btn-sm h-7 min-h-0 px-2.5 text-xs" disabled={!isNative} onClick={() => sendNativeMessage('wallpapers.export-audio.request', { id: item.id, trackIndex: displayTrack.origIndex ?? 0 })}>
          <DownloadSimple size={13} weight="bold" />
          {audioTracks.length > 1 ? t.dtExportTrack : t.dtExportBgm}
        </button>
        {audioTracks.length > 1 ? (
          <button type="button" className="btn btn-ghost btn-sm h-7 min-h-0 px-2.5 text-xs" disabled={!isNative} onClick={() => sendNativeMessage('wallpapers.export-audio.request', { id: item.id })}>
            {t.dtExportAllTracks(audioTracks.length)}
          </button>
        ) : null}
      </div>
    </div>
  )
}

function coerceWeBool(val) {
  if (typeof val === 'boolean') return val
  if (typeof val === 'number') return val !== 0
  if (typeof val === 'string') {
    const s = val.trim().toLowerCase()
    return s === 'true' || s === '1' || s === 'yes'
  }
  return Boolean(val)
}

function weColorToHex(val) {
  const s = String(val ?? '').trim()
  if (/^#[0-9a-f]{6}$/i.test(s)) return s.toLowerCase()
  const nums = s.split(/[\s,]+/).map(Number)
  if (nums.length >= 3 && nums.slice(0, 3).every(Number.isFinite)) {
    const scale = nums.slice(0, 3).some(n => n > 1.001) ? 1 : 255
    return `#${nums.slice(0, 3).map(n => clamp(Math.round(n * scale), 0, 255).toString(16).padStart(2, '0')).join('')}`
  }
  return '#ffffff'
}

function hexToWeColor(hex) {
  const m = /^#?([0-9a-f]{2})([0-9a-f]{2})([0-9a-f]{2})$/i.exec(String(hex || '').trim())
  if (!m) return '1 1 1'
  return [m[1], m[2], m[3]].map(h => (Number.parseInt(h, 16) / 255).toFixed(4).replace(/\.?0+$/, '') || '0').join(' ')
}

export default function WallpaperDetailDialog({
  item, originRect = null, isDark = false, isFavorited = false,
  hasPrev = false, hasNext = false, prevItem = null, nextItem = null, prev2Item = null, next2Item = null,
  wePropertiesState = { loading: false, properties: [] }, projectPreview = null, getScenePoster = null,
  enable2dLiveRender = false,
  isNative, sendNativeMessage, onPrev, onNext, onToggleFavorite,
  onSendToTablet, onPushClipboardToTablet, onOpenLayerStudio, onRecordScene = null, onOpenUpscale = null, onRename,
  onCaptureFrame, onOpenCrop, onDelete, onClose, overlayPaused = false,
}) {
  const reduceMotion = useReducedMotion()
  const { t } = useI18n()
  const [closing, setClosing] = useState(false)
  const closingRef = useRef(false)
  closingRef.current = closing
  const [settled, setSettled] = useState(false)
  const [viewport, setViewport] = useState(() => ({ w: globalThis.innerWidth || 1280, h: globalThis.innerHeight || 860 }))
  const [exportFormat, setExportFormat] = useState('original')
  const [assetIndex, setAssetIndex] = useState(0)
  const [intrinsicRatioState, setIntrinsicRatioState] = useState({ id: null, ratio: null })
  const [liveSceneRatioState, setLiveSceneRatioState] = useState({ id: null, ratio: null })
  const [navState, setNavState] = useState({ dir: 0, count: 0 })
  const [exitGhost, setExitGhost] = useState(null)
  const exitGhostTimerRef = useRef(0)
  const [propsOpen, setPropsOpen] = useState(false)
  const [moreOpen, setMoreOpen] = useState(false)
  const [titleExpanded, setTitleExpanded] = useState(false)
  const [propValues, setPropValues] = useState({})
  const propValuesRef = useRef({})
  propValuesRef.current = propValues
  const propPreviewTimerRef = useRef(null)
  const [copiedNotice, setCopiedNotice] = useState(false)
  const copyTimerRef = useRef(null)
  const detailVideoRef = useRef(null)
  const titleId = useId()
  const panelRef = useRef(null), wasOpenRef = useRef(false)
  const flipControlRef = useRef(null), animTokenRef = useRef(0)
  const itemId = item?.id

  const { zoom, pan, reset: resetZoom, stageRef, panTargetRef, panHandlers } = usePanZoom({
    enabled: Boolean(item) && item.type !== 'video' && settled && !closing,
    minZoom: 1, maxZoom: 5, wheelMode: 'additive', wheelStep: 0.22, doubleClickZoom: 2, resetKey: itemId,
  })

  useEffect(() => {
    if (!itemId) return undefined
    const onResize = () => setViewport({ w: globalThis.innerWidth || 1280, h: globalThis.innerHeight || 860 })
    onResize()
    globalThis.addEventListener('resize', onResize)
    return () => globalThis.removeEventListener('resize', onResize)
  }, [itemId])

  const activeIntrinsicRatio = intrinsicRatioState.id === itemId ? intrinsicRatioState.ratio : null
  const activeLiveRatio = assetIndex === 0 && liveSceneRatioState.id === itemId ? liveSceneRatioState.ratio : null
  const layoutMetrics = useMemo(() => {
    // Keep preview frame locked to known resolution/poster ratio so live 2D scene boot never zooms/resizes mid-playback.
    const rawRatio = assetIndex > 0
      ? (activeIntrinsicRatio || parseResolutionRatio(item?.resolution) || activeLiveRatio)
      : (parseResolutionRatio(item?.resolution) || activeIntrinsicRatio || activeLiveRatio)
    const effectiveRatio = clamp(Number.isFinite(rawRatio) && rawRatio > 0 ? rawRatio : 16 / 9, 0.25, 4.5)
    const padX = viewport.w < 640 ? 16 : 20, panelChromeX = padX * 2 + 2, outerMargin = viewport.w < 640 ? 24 : 48
    const hasAssets = Array.isArray(item?.assetUrls) && item.assetUrls.length > 1
    const hasStandaloneAudio = Array.isArray(item?.audioTracks) && item.audioTracks.some(t => t?.url && t.url !== item?.mediaUrl)
    const availW = Math.max(260, Math.min(viewport.w - outerMargin - panelChromeX, effectiveRatio > 1.95 ? 1080 : 920))
    const chromeY = panelChromeX + (hasAssets ? 56 : 0) + (hasStandaloneAudio ? 52 : 0) + 152
    const availH = Math.max(220, Math.min(viewport.h - outerMargin - chromeY, Math.round(viewport.h * 0.68), 720))
    const [stageW, stageH] = availW / availH > effectiveRatio ? [Math.max(160, Math.round(availH * effectiveRatio)), availH] : [availW, Math.max(160, Math.round(availW / effectiveRatio))]
    const contentW = Math.max(stageW, Math.min(availW, 560))
    return { stageW, stageH, contentW, modalW: contentW + panelChromeX, chromeY, isNarrowStage: stageW < contentW - 2 }
  }, [activeIntrinsicRatio, activeLiveRatio, assetIndex, item?.assetUrls, item?.audioTracks, item?.mediaUrl, item?.resolution, viewport.h, viewport.w])

  const flipMetrics = useMemo(() => {
    const vw = viewport.w || 1280, vh = viewport.h || 860
    const frontSize = Math.max(180, Math.min(layoutMetrics.modalW, layoutMetrics.stageH + layoutMetrics.chromeY))
    if (!originRect?.width) return { dx: 0, dy: 24, startScale: 0.42, frontSize }
    return { dx: originRect.left + originRect.width / 2 - vw / 2, dy: originRect.top + originRect.height / 2 - vh / 2, startScale: clamp(originRect.width / frontSize, 0.18, 0.92), frontSize }
  }, [layoutMetrics.chromeY, layoutMetrics.modalW, layoutMetrics.stageH, originRect, viewport.h, viewport.w])

  const knownResRatioRef = useRef(null)
  knownResRatioRef.current = parseResolutionRatio(item?.resolution)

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

  const flipProgress = useMotionValue(0)
  const cardX = useTransform(flipProgress, [0, 1], [flipMetrics.dx, 0])
  const cardY = useTransform(flipProgress, [0, 1], [flipMetrics.dy, 0])
  const cardScale = useTransform(flipProgress, [0, 0.5, 1], [flipMetrics.startScale, (flipMetrics.startScale + 1) * 0.52, 1])
  const rotorRotateY = useTransform(flipProgress, [0, 1], [0, 180])

  useEffect(() => {
    if (propPreviewTimerRef.current) { globalThis.clearTimeout(propPreviewTimerRef.current); propPreviewTimerRef.current = null }
    if (!itemId) {
      wasOpenRef.current = false; animTokenRef.current += 1
      flipControlRef.current?.stop(); flipProgress.set(0)
      if (exitGhostTimerRef.current) { globalThis.clearTimeout(exitGhostTimerRef.current); exitGhostTimerRef.current = 0 }
      setExitGhost(null)
      setSettled(false); setClosing(false); setNavState({ dir: 0, count: 0 })
      return undefined
    }
    if (!wasOpenRef.current) {
      wasOpenRef.current = true
      setNavState({ dir: 0, count: 0 })
      flipControlRef.current?.stop()
      if (reduceMotion) {
        flipProgress.set(1)
        setSettled(true)
      } else {
        setSettled(false)
        flipProgress.set(0)
        const token = ++animTokenRef.current
        flipControlRef.current = animate(flipProgress, 1, { duration: 0.56, ease: [0.32, 0.08, 0.24, 1] })
        flipControlRef.current.then(() => { if (animTokenRef.current === token && flipProgress.get() >= 0.99) setSettled(true) })
      }
    } else if (closingRef.current) {
      animTokenRef.current += 1; flipControlRef.current?.stop(); flipProgress.set(1); setSettled(true)
    }
    setClosing(false); setCopiedNotice(false); setTitleExpanded(false); setExportFormat('original')
    setAssetIndex(0); setLiveSceneRatioState({ id: null, ratio: null }); setPropsOpen(false)
    setPropValues({}); propValuesRef.current = {}
    return undefined
  }, [flipProgress, itemId, reduceMotion])

  useEffect(() => {
    if (!itemId) { clearDetailVideoPool(); return undefined }
    if (!settled) return undefined
    const warmItem = (n, includeVideo) => {
      if (!n) return
      if (n.previewUrl) preloadImageUrl(n.previewUrl, `${n.id}:${n.previewUrl}`, true)
      if (n.type === 'video' && n.mediaUrl) {
        if (includeVideo) prewarmDetailVideo(n.mediaUrl, n.previewUrl || '', n.id)
      } else if (n.mediaUrl) {
        preloadImageUrl(n.mediaUrl, `${n.id}:${n.mediaUrl}`, true)
      }
    }
    warmItem(nextItem, true)
    warmItem(prevItem, true)
    const farTimer = globalThis.setTimeout(() => {
      warmItem(next2Item, false)
      warmItem(prev2Item, false)
    }, 120)
    return () => globalThis.clearTimeout(farTimer)
  }, [itemId, next2Item, nextItem, prev2Item, prevItem, settled])

  useEffect(() => () => {
    clearDetailVideoPool(); animTokenRef.current += 1; flipControlRef.current?.stop()
    if (copyTimerRef.current) globalThis.clearTimeout(copyTimerRef.current)
    if (propPreviewTimerRef.current) globalThis.clearTimeout(propPreviewTimerRef.current)
    if (exitGhostTimerRef.current) globalThis.clearTimeout(exitGhostTimerRef.current)
  }, [])

  useEffect(() => {
    if (wePropertiesState?.id !== itemId || !Array.isArray(wePropertiesState?.properties)) return
    const nextMap = Object.fromEntries(wePropertiesState.properties.map(p => [p.key, p.value]))
    propValuesRef.current = nextMap
    setPropValues(nextMap)
  }, [itemId, wePropertiesState])

  const triggerClose = useCallback(() => {
    if (closingRef.current) return
    syncDetailAutoAudio(null)
    if (reduceMotion) {
      flipControlRef.current?.stop()
      onClose?.()
      return
    }
    setClosing(true); setSettled(false); flipControlRef.current?.stop()
    const token = ++animTokenRef.current
    flipControlRef.current = animate(flipProgress, 0, { duration: 0.44, ease: [0.32, 0, 0.24, 1] })
    flipControlRef.current.then(() => { if (animTokenRef.current === token) onClose?.() })
  }, [flipProgress, onClose, reduceMotion])

  useEscapeLayer(Boolean(item) && !closing, 40, triggerClose)

  const stepNav = useCallback(dir => {
    if ((dir < 0 && !hasPrev) || (dir > 0 && !hasNext)) return
    if (item && !reduceMotion) {
      const assets = Array.isArray(item.assetUrls) && item.assetUrls.length > 1 ? item.assetUrls : null
      const curAsset = assets ? assets[assetIndex] || item.mediaUrl : ''
      const isScene = item.originalType === 'scene' && item.type !== 'video'
      const sceneSnap = isScene && assetIndex === 0 ? (getScenePoster?.(item.id) || '') : ''
      const ghostSrc = sceneSnap || curAsset || (item.type === 'video' || isScene ? item.previewUrl || item.mediaUrl : item.mediaUrl || item.previewUrl) || ''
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
  }, [assetIndex, getScenePoster, hasNext, hasPrev, item, onNext, onPrev, reduceMotion])

  useEffect(() => {
    if (!item || closing) return undefined
    const onKeyDown = e => {
      if (hasHigherOverlayLayer(40)) return
      const tag = document.activeElement?.tagName
      const activeRole = document.activeElement?.getAttribute?.('role')
      if (tag === 'INPUT' || tag === 'TEXTAREA' || tag === 'SELECT') return
      if ((e.code === 'Space' || e.key === ' ') && item.type === 'video' && detailVideoRef.current) {
        if (activeRole === 'slider') return
        e.preventDefault()
        e.stopPropagation()
        if (tag === 'BUTTON' || tag === 'A') document.activeElement?.blur?.()
        if (detailVideoRef.current.paused) detailVideoRef.current.play()?.catch(() => {})
        else detailVideoRef.current.pause()
      } else if (e.key === 'Delete' && isNative) { e.preventDefault(); onDelete?.(item) }
      else if (e.key === 'ArrowLeft' && hasPrev && activeRole !== 'slider') { e.preventDefault(); stepNav(-1) }
      else if (e.key === 'ArrowRight' && hasNext && activeRole !== 'slider') { e.preventDefault(); stepNav(1) }
    }
    globalThis.addEventListener('keydown', onKeyDown, true)
    return () => globalThis.removeEventListener('keydown', onKeyDown, true)
  }, [closing, hasNext, hasPrev, isNative, item, onDelete, stepNav])

  const isLiveSceneItem = item?.originalType === 'scene' && item?.type !== 'video'
  const liveItemRevision = (item?.id && projectPreview?.revisionById?.get(item.id)) || 0
  const previewStamp = item?.previewUrl || ''
  const cachedLiveScenePoster = useMemo(
    () => (isLiveSceneItem && item?.id && !previewStamp && liveItemRevision >= 0 ? (getScenePoster?.(item.id) || '') : ''),
    [getScenePoster, isLiveSceneItem, item?.id, liveItemRevision, previewStamp],
  )

  if (!item) return null

  const rawFormats = item.type === 'video' ? VIDEO_EXPORT_FORMATS : IMAGE_EXPORT_FORMATS
  const formatOptions = rawFormats.map(f => ({
    ...f,
    label: f.value === 'original' ? t.dtFormatOriginal : f.label,
    tag: f.value === 'original'
      ? (item.type === 'video' ? t.dtTagDirect : t.dtTagLossless)
      : f.value === 'png' ? t.dtTagLossless
        : f.value === 'jpg' ? t.dtTagLight
          : f.value === 'webp' ? t.dtTagCompact
            : f.value === 'gif' ? t.dtTagGif
              : f.tag,
  }))
  const assetUrls = Array.isArray(item.assetUrls) && item.assetUrls.length > 1 ? item.assetUrls : null
  const activeImageSrc = assetUrls && !(isLiveSceneItem && assetIndex === 0) ? assetUrls[assetIndex] || item.mediaUrl : ''
  const rawAudioTracks = Array.isArray(item.audioTracks) && item.audioTracks.length > 0 ? item.audioTracks : null
  const standaloneList = rawAudioTracks ? rawAudioTracks.map((track, origIndex) => ({ ...track, origIndex })).filter(t => t?.url && t.url !== item.mediaUrl) : []
  const audioTracks = standaloneList.length > 0 ? standaloneList : null
  const hasVideoBgm = !audioTracks && item.type === 'video' && (Boolean(item.hasAudio) || Boolean(rawAudioTracks?.length))
  const isLocalImported = isLocalImportedWorkshop(item.workshopId)
  const folderExtra = (item.folderSize || 0) > (item.fileSize || 0) * 1.15
    ? ` · ${item.isVaultOnly ? t.dtVaultSize(formatBytes(item.folderSize)) : item.isWeLocalProject || isLocalImported ? t.dtProjectSize(formatBytes(item.folderSize)) : t.dtWorkshopSize(formatBytes(item.folderSize))}`
    : ''
  const metaText = `${item.type === 'video' ? t.mediaVideo : t.mediaImage}${item.resolution ? ` · ${item.resolution}` : ''}${item.duration ? ` · ${item.duration}` : ''} · ${t.dtSourceSize(formatBytes(item.fileSize))}${folderExtra}${assetUrls ? ` · ${t.dtAssetsCount(assetUrls.length)}` : ''}`

  const updatePropertyValue = (propKey, nextVal, immediate = false) => {
    const merged = { ...propValuesRef.current, [propKey]: nextVal }
    propValuesRef.current = merged
    setPropValues(merged)
    if (!isNative || !item?.id) return
    if (propPreviewTimerRef.current) { globalThis.clearTimeout(propPreviewTimerRef.current); propPreviewTimerRef.current = null }
    const targetId = item.id
    const dispatch = () => { propPreviewTimerRef.current = null; sendNativeMessage('wallpapers.we-properties.preview', { id: targetId, properties: merged }) }
    if (immediate) dispatch()
    else propPreviewTimerRef.current = globalThis.setTimeout(dispatch, 180)
  }

  const weProps = wePropertiesState?.id === item.id ? wePropertiesState.properties ?? [] : []
  const flipFrontSrc = item.previewUrl || cachedLiveScenePoster || (item.type !== 'video' ? item.mediaUrl : '')
  const narrowBackdropSrc = item.previewUrl || cachedLiveScenePoster || activeImageSrc || item.mediaUrl

  return createPortal(
    <motion.div
      className={`fixed inset-0 z-50 flex items-center justify-center bg-black/64 p-4 sm:p-6 ${closing ? 'pointer-events-none' : ''}`}
      style={settled && !closing ? undefined : { perspective: 1300 }}
      initial={{ opacity: 0 }} animate={{ opacity: closing ? 0 : 1 }} transition={{ duration: closing ? 0.44 : 0.26 }}
      onMouseDown={e => { if (e.target === e.currentTarget) triggerClose() }}
    >
      <motion.div
        className={`relative ${settled && !closing && !reduceMotion ? FRAME_SIZE_TRANSITION : ''}`}
        style={{ width: layoutMetrics.modalW, maxWidth: '100%', ...(settled && !closing ? undefined : { transformStyle: 'preserve-3d', x: cardX, y: cardY, scale: cardScale, rotateY: rotorRotateY }) }}
      >
        {!settled || closing ? (
          <div
            aria-hidden="true"
            className="pointer-events-none absolute overflow-hidden rounded-[22px] border border-base-300 bg-base-200 shadow-2xl"
            style={{ width: flipMetrics.frontSize, height: flipMetrics.frontSize, left: '50%', top: '50%', marginLeft: -flipMetrics.frontSize / 2, marginTop: -flipMetrics.frontSize / 2, backfaceVisibility: 'hidden', WebkitBackfaceVisibility: 'hidden', transform: 'rotateY(0deg) translateZ(1px)' }}
          >
            {flipFrontSrc ? <img src={flipFrontSrc} crossOrigin={corsMode(flipFrontSrc)} alt="" className="h-full w-full object-cover" decoding="async" draggable="false" /> : null}
            <div className="absolute inset-0" style={{ background: 'linear-gradient(135deg, rgba(255,255,255,0.28) 0%, rgba(255,255,255,0) 55%)' }} />
          </div>
        ) : null}

        <div
          ref={panelRef} role="dialog" aria-modal="true" aria-labelledby={titleId} tabIndex={-1}
          onClickCapture={e => {
            if (e.detail > 0 && e.target instanceof Element) {
              const btn = e.target.closest('button')
              if (btn && !btn.getAttribute('aria-haspopup')) btn.blur()
            }
          }}
          className="wp-subtle-scroll relative flex max-h-[calc(100vh-32px)] w-full flex-col overflow-y-auto rounded-[22px] border border-base-300 bg-base-100 p-4 sm:p-5 text-base-content shadow-2xl outline-none [contain:layout_style]"
          style={settled && !closing ? undefined : { backfaceVisibility: 'hidden', WebkitBackfaceVisibility: 'hidden', transform: 'rotateY(180deg) translateZ(1px)' }}
        >
          <div
            ref={stageRef}
            className={`relative flex shrink-0 items-center justify-center overflow-hidden rounded-[14px] ${settled && !closing && !reduceMotion ? FRAME_SIZE_TRANSITION : ''}`}
            {...(item.type !== 'video' ? panHandlers : {})}
            style={{ width: '100%', height: layoutMetrics.stageH, cursor: zoom > 1 ? 'grab' : undefined }}
          >
            {layoutMetrics.isNarrowStage && narrowBackdropSrc ? (
              <>
                <img src={narrowBackdropSrc} crossOrigin={corsMode(narrowBackdropSrc)} alt="" aria-hidden="true" draggable={false} decoding="async" className="pointer-events-none absolute inset-0 h-full w-full scale-115 object-cover opacity-45 blur-2xl saturate-125 select-none" />
                <div aria-hidden="true" className="pointer-events-none absolute inset-0 bg-base-300/35" />
              </>
            ) : null}

            {hasPrev ? (
              <button type="button" className="absolute left-3 z-20 inline-flex h-9 w-9 cursor-pointer items-center justify-center rounded-full border border-white/18 bg-black/52 text-white shadow-sm backdrop-blur-md transition hover:scale-105 hover:bg-black/72" onClick={e => { e.stopPropagation(); stepNav(-1) }} aria-label="上一张壁纸">
                <CaretLeft size={16} weight="bold" />
              </button>
            ) : null}

            <div
              ref={panTargetRef}
              className={`relative z-[1] mx-auto max-w-full shrink-0 overflow-hidden rounded-[14px] ${layoutMetrics.isNarrowStage ? 'shadow-xl' : ''} ${settled && !closing && !reduceMotion ? FRAME_SIZE_TRANSITION : ''}`}
              style={{ width: layoutMetrics.isNarrowStage ? layoutMetrics.stageW : layoutMetrics.contentW, height: layoutMetrics.stageH, ...(zoom > 1 ? { transform: `translate3d(${pan.x}px, ${pan.y}px, 0) scale(${zoom})`, transformOrigin: 'center center' } : null) }}
            >
              {exitGhost && !reduceMotion ? (
                <motion.img
                  key={exitGhost.key}
                  src={exitGhost.src}
                  crossOrigin={corsMode(exitGhost.src)}
                  alt=""
                  aria-hidden="true"
                  draggable="false"
                  decoding="sync"
                  initial={{ opacity: 1, x: 0 }}
                  animate={{ opacity: [1, 1, 0], x: -exitGhost.dir * 28 }}
                  transition={{ duration: 0.24, times: [0, 0.68, 1], ease: DETAIL_SLIDE_EASE }}
                  className="pointer-events-none absolute inset-0 z-[1] h-full w-full object-cover select-none"
                />
              ) : null}
              <motion.div
                key={`${item.id}:${activeImageSrc || item.mediaUrl}`}
                initial={navState.dir === 0 ? false : reduceMotion ? { opacity: 0 } : { opacity: 0.001, x: navState.dir * 28 }}
                animate={{ opacity: 1, x: 0 }}
                transition={reduceMotion ? { duration: 0.1 } : { duration: 0.22, ease: DETAIL_SLIDE_EASE }}
                className="relative z-[2] h-full w-full"
              >
                <MediaSurface
                  item={item} priority={10} fit="cover" interactive paused={closing || overlayPaused} resumeSavedTime={navState.count === 0}
                  targetSize={{ width: layoutMetrics.isNarrowStage ? layoutMetrics.stageW : layoutMetrics.contentW, height: layoutMetrics.stageH }}
                  livePreviewEnabled={Boolean(enable2dLiveRender && isNative && item.originalType === 'scene' && item.canRunOriginal && item.type !== 'video' && projectPreview?.liveScene && assetIndex === 0)}
                  liveOpenDelayMs={0}
                  liveRevision={projectPreview?.revisionById?.get(item.id) || 0} liveScene={projectPreview?.liveScene || null}
                  onLiveSceneState={handleLiveSceneState} videoElementRef={detailVideoRef} overrideImageSrc={activeImageSrc}
                  onIntrinsicSize={handleIntrinsicSize} onCaptureFrame={item.type === 'video' && onCaptureFrame ? el => onCaptureFrame(el, item) : null}
                />
              </motion.div>
            </div>

            {hasNext ? (
              <button type="button" className="absolute right-3 z-20 inline-flex h-9 w-9 cursor-pointer items-center justify-center rounded-full border border-white/18 bg-black/52 text-white shadow-sm backdrop-blur-md transition hover:scale-105 hover:bg-black/72" onClick={e => { e.stopPropagation(); stepNav(1) }} aria-label="下一张壁纸">
                <CaretRight size={16} weight="bold" />
              </button>
            ) : null}

            {zoom > 1 ? (
              <button type="button" className="btn btn-ghost btn-sm absolute right-3 bottom-3 z-20 h-7 min-h-0 rounded-full bg-black/52 px-2.5 text-xs text-white backdrop-blur-md" onClick={e => { e.stopPropagation(); resetZoom() }}>
                {Math.round(zoom * 100)}% · 重置
              </button>
            ) : null}
          </div>

          {assetUrls ? (
            <div className="wp-subtle-scroll mt-3 flex shrink-0 items-center justify-center gap-2 overflow-x-auto py-0.5">
              {assetUrls.map((url, idx) => (
                <button
                  key={url}
                  type="button"
                  aria-label={`原画版本 ${idx + 1}`}
                  onClick={() => {
                    if (idx === assetIndex) return
                    const dir = idx > assetIndex ? 1 : -1
                    const curSrc = assetUrls[assetIndex] || item.mediaUrl || item.previewUrl || ''
                    if (!reduceMotion && curSrc) {
                      setExitGhost({ key: `${item.id}:asset:${idx}:${Date.now()}`, src: curSrc, dir })
                      if (exitGhostTimerRef.current) globalThis.clearTimeout(exitGhostTimerRef.current)
                      exitGhostTimerRef.current = globalThis.setTimeout(() => {
                        exitGhostTimerRef.current = 0
                        setExitGhost(null)
                      }, 250)
                    }
                    setNavState(prev => ({ dir, count: prev.count + 1 }))
                    setAssetIndex(idx)
                    setIntrinsicRatioState({ id: null, ratio: null })
                    resetZoom()
                  }}
                  className={`h-11 w-11 shrink-0 overflow-hidden rounded-lg border-2 p-0 transition-transform ${idx === assetIndex ? 'scale-105 border-primary' : 'border-transparent opacity-65 hover:opacity-100'}`}
                >
                  <img src={url} crossOrigin={corsMode(url)} decoding="async" alt="" className="h-full w-full object-cover" />
                </button>
              ))}
            </div>
          ) : null}

          {audioTracks ? <DetailAudioBar item={item} audioTracks={audioTracks} isNative={isNative} sendNativeMessage={sendNativeMessage} /> : null}

          <div className="mt-4 shrink-0">
            <div className="flex items-start justify-between gap-3">
              <div className="min-w-0 flex-1">
                <div className="flex items-center gap-1.5">
                  <h2
                    id={titleId} role="button" tabIndex={0} aria-expanded={titleExpanded}
                    onClick={() => setTitleExpanded(p => !p)}
                    onKeyDown={e => { if (e.key === 'Enter' || e.key === ' ') { e.preventDefault(); setTitleExpanded(p => !p) } }}
                    className={`min-w-0 cursor-pointer select-text text-lg font-semibold transition-opacity hover:opacity-80 ${titleExpanded ? 'whitespace-normal break-words leading-snug' : 'truncate'}`}
                  >
                    <ShinyText text={item.title} color={isDark ? 'var(--wp-meta-title, #d6d6e2)' : 'var(--wp-meta-title, #18181b)'} shineColor={isDark ? 'var(--wp-meta-title-shine, #ffffff)' : 'var(--wp-meta-title-shine, #9a9ab0)'} speed={2.6} delay={1.0} shineWidth={38} className={titleExpanded ? 'block whitespace-normal break-words' : 'block truncate'} />
                  </h2>
                  {onRename ? (
                    <button
                      type="button"
                      aria-label={t.dtRenameAria}
                      onClick={() => onRename(item)}
                      className="inline-flex h-7 w-7 shrink-0 items-center justify-center rounded-full text-base-content/55 transition hover:bg-base-content/10 hover:text-base-content"
                    >
                      <PencilSimple size={13.5} weight="bold" />
                    </button>
                  ) : null}
                </div>
                <p className="mt-1 text-sm text-base-content/70">
                  <ShinyText text={metaText} color={isDark ? 'var(--wp-meta-sub, #9494a6)' : 'var(--wp-meta-sub, #575766)'} shineColor={isDark ? 'var(--wp-meta-sub-shine, #f2f2fa)' : 'var(--wp-meta-sub-shine, #b8b8ca)'} speed={3.2} delay={1.2} shineWidth={36} className="block truncate" />
                </p>
              </div>
              <div className="flex shrink-0 items-center gap-1.5">
                <div className="wv-utility-island" role="group" aria-label={t.dtSendGroupAria}>
                  <button className="wv-utility-island__btn" type="button" disabled={!isNative} onClick={() => onSendToTablet?.(item, assetIndex)}>
                    <PaperPlaneTilt size={13} weight="bold" /><span>{t.dtSendIpad}</span>
                  </button>
                  {item.type === 'image' ? (
                    <>
                      <span className="wv-utility-island__divider" aria-hidden="true" />
                      <button className="wv-utility-island__btn wv-utility-island__btn--icon" type="button" aria-label={t.dtPushClip} disabled={!isNative} onClick={() => onPushClipboardToTablet?.(item, assetIndex)}>
                        <DeviceTablet size={15} weight="bold" />
                      </button>
                    </>
                  ) : null}
                </div>
                {item.customizableCount > 0 ? (
                  <button
                    type="button"
                    className={`btn btn-sm h-8 gap-1 px-2.5 text-xs ${propsOpen ? 'btn-primary' : 'btn-ghost'}`}
                    onClick={() => {
                      const nextOpen = !propsOpen
                      setPropsOpen(nextOpen)
                      if (nextOpen && isNative && item.customizableCount > 0) sendNativeMessage('wallpapers.we-properties.get', { id: item.id })
                    }}
                  >
                    <SlidersHorizontal size={14} weight="bold" />
                    <span>{t.dtPropsBtn(item.customizableCount)}</span>
                    <CaretDown size={12} weight="bold" className={`transition-transform ${propsOpen ? 'rotate-180' : ''}`} />
                  </button>
                ) : null}
                <PixelHeartButton liked={isFavorited} onChange={() => onToggleFavorite?.(item.id)} label={isFavorited ? t.removeFav : t.addFav} />
                <button type="button" className="btn btn-ghost btn-sm h-8 w-8 min-w-0 shrink-0 rounded-full px-0" aria-label={t.dtCloseAria} onClick={triggerClose}><X size={16} weight="bold" /></button>
              </div>
            </div>

            <AnimatePresence>
              {propsOpen ? (
                <motion.div initial={{ opacity: 0, height: 0 }} animate={{ opacity: 1, height: 'auto' }} exit={{ opacity: 0, height: 0 }} transition={{ duration: 0.18 }} className="mt-3 overflow-hidden rounded-xl border border-base-300/85 bg-base-200/60 px-4 py-3">
                  <div className="flex flex-wrap items-center justify-between gap-2 pb-2">
                    <p className="text-xs font-semibold">{t.dtPropsTitle}</p>
                    <button
                      type="button" className="btn btn-primary btn-xs rounded-full px-3" disabled={!isNative || !weProps.length}
                      onClick={() => {
                        if (propPreviewTimerRef.current) { globalThis.clearTimeout(propPreviewTimerRef.current); propPreviewTimerRef.current = null }
                        sendNativeMessage('wallpapers.we-properties.apply', { id: item.id, properties: propValuesRef.current })
                      }}
                    >
                      {t.dtPropsSync}
                    </button>
                  </div>
                  {wePropertiesState.loading ? (
                    <p className="py-2 text-xs text-base-content/68">{t.dtPropsLoading}</p>
                  ) : wePropertiesState.error ? (
                    <div role="alert" className="flex flex-wrap items-center justify-between gap-2 rounded-lg border border-error/25 bg-error/10 px-3 py-2 text-xs text-error">
                      <span>{wePropertiesState.error}</span>
                      <button type="button" className="btn btn-xs btn-ghost text-error hover:bg-error/15" onClick={() => sendNativeMessage('wallpapers.we-properties.get', { id: item.id })}>{t.dtPropsRetry}</button>
                    </div>
                  ) : !weProps.length ? (
                    <p className="py-2 text-xs text-base-content/68">{t.dtPropsEmpty}</p>
                  ) : (
                    <div className="wp-subtle-scroll grid max-h-40 grid-cols-1 gap-2.5 overflow-y-auto pt-1 sm:grid-cols-2">
                      {weProps.map(prop => {
                        const val = propValues[prop.key] ?? prop.value
                        return (
                          <div key={prop.key} className="flex items-center justify-between gap-2 rounded-lg border border-base-300/70 bg-base-100/75 px-3 py-1.5">
                            <span className="truncate text-xs font-medium">{prop.label}</span>
                            {prop.type === 'bool' ? (
                              <LiquidToggle size="sm" checked={coerceWeBool(val)} ariaLabel={prop.label || prop.key} onChange={v => updatePropertyValue(prop.key, v, true)} />
                            ) : prop.type === 'combo' && prop.options?.length > 0 ? (
                              <GlideSelect
                                options={prop.options.map(opt => ({ value: String(opt.value), label: opt.label }))}
                                value={String(val ?? '')}
                                onChange={nextVal => updatePropertyValue(prop.key, nextVal, true)}
                                placement="bottom"
                                align="right"
                                menuWidth={168}
                                accentColor="var(--color-primary)"
                                ariaLabel={prop.label || prop.key}
                              />
                            ) : prop.type === 'slider' ? (
                              <input type="range" aria-label={prop.label || prop.key} className="range range-primary range-xs w-28" min={prop.min ?? 0} max={prop.max ?? 100} step="any" value={Number(val) || 0} onChange={e => updatePropertyValue(prop.key, Number(e.target.value), false)} />
                            ) : prop.type === 'color' ? (
                              <input type="color" aria-label={prop.label || prop.key} className="h-6 w-10 cursor-pointer rounded border border-base-300 bg-transparent p-0.5" value={weColorToHex(val)} onChange={e => updatePropertyValue(prop.key, hexToWeColor(e.target.value), false)} />
                            ) : (
                              <input type="text" aria-label={prop.label || prop.key} className="input input-xs w-36" value={String(val ?? '')} onChange={e => updatePropertyValue(prop.key, e.target.value, false)} />
                            )}
                          </div>
                        )
                      })}
                    </div>
                  )}
                </motion.div>
              ) : null}
            </AnimatePresence>

            <div className="mt-4 flex flex-wrap items-center justify-between gap-x-4 gap-y-2.5 border-t border-base-300/65 pt-3">
              <div className="flex flex-wrap items-center gap-1.5">
                <button className="btn btn-ghost btn-sm h-8 gap-1.5 px-2.5 text-[13px]" type="button" disabled={!isNative} onClick={() => sendNativeMessage('wallpapers.set-desktop.request', { id: item.id, assetIndex })}>
                  <Desktop size={15} weight="bold" /><span>{t.dtSetDesktop}</span>
                </button>
                {onOpenUpscale ? (
                  <button
                    className="btn btn-ghost btn-sm h-8 gap-1.5 px-2.5 text-[13px] text-primary-ink hover:bg-primary/10"
                    type="button"
                    onClick={() => onOpenUpscale({
                      item,
                      assetIndex: item.type === 'video' || (isLiveSceneItem && assetIndex === 0) ? null : (assetUrls ? assetIndex : null),
                      src: item.type === 'video' || (isLiveSceneItem && assetIndex === 0) ? (item.previewUrl || activeImageSrc || item.mediaUrl) : (activeImageSrc || item.mediaUrl || item.previewUrl),
                    })}
                  >
                    <MagicWand size={14} weight="bold" /><span>{item.type === 'video' ? t.dtUpscaleVideo : t.dtUpscaleImage}</span>
                  </button>
                ) : null}
                {isLiveSceneItem && item.canRunOriginal && onRecordScene ? (
                  <button
                    className="btn btn-ghost btn-sm h-8 gap-1.5 px-2.5 text-[13px]"
                    type="button"
                    disabled={!isNative}
                    onClick={() => onRecordScene(item)}
                  >
                    <VideoCamera size={14} weight="bold" /><span>{t.dtRecordVideo}</span>
                  </button>
                ) : null}
                {item.hasSceneLayers ? (
                  <button className="btn btn-ghost btn-sm h-8 gap-1.5 px-2.5 text-[13px]" type="button" disabled={!isNative} onClick={() => onOpenLayerStudio?.(item)}>
                    <Stack size={14} weight="bold" /><span>{t.dtLayerStudio}</span>
                  </button>
                ) : null}
                {item.type === 'video' && onCaptureFrame ? (
                  <button className="btn btn-ghost btn-sm h-8 gap-1.5 px-2.5 text-[13px]" type="button" onClick={() => onCaptureFrame(detailVideoRef.current, item)}>
                    <Camera size={14} weight="bold" /><span>{t.dtCaptureFrame}</span>
                  </button>
                ) : null}
                {item.type !== 'video' && onOpenCrop ? (
                  <button
                    className="btn btn-ghost btn-sm h-8 gap-1.5 px-2.5 text-[13px]" type="button"
                    onClick={() => {
                      const dims = parseResolutionDimensions(item.resolution)
                      onOpenCrop({
                        src: activeImageSrc || item.mediaUrl || item.previewUrl,
                        heading: t.dtCropHeading(item.title || ''),
                        suggestedName: item.title || 'wallpull-crop',
                        sourceKind: 'wallpaper', wallpaperId: item.id, assetIndex: assetUrls ? assetIndex : null,
                        nativeSize: (!assetUrls || assetIndex === 0) && dims.width > 0 && dims.height > 0 ? { w: dims.width, h: dims.height } : null,
                      })
                    }}
                  >
                    <Crop size={14} weight="bold" /><span>{t.dtCrop}</span>
                  </button>
                ) : null}
                <GlideMenu
                  ariaLabel={t.dtMoreAria}
                  triggerLabel={t.dtMoreTitle}
                  placement="top"
                  align="left"
                  menuWidth={184}
                  onOpenChange={setMoreOpen}
                  triggerClassName={`btn btn-ghost btn-sm h-8 w-8 min-w-0 rounded-full px-0 ${moreOpen ? 'bg-base-content/10 text-base-content' : 'text-base-content/72'}`}
                  trigger={<DotsThree size={18} weight="bold" />}
                  items={[
                    {
                      key: 'copy',
                      label: copiedNotice ? t.copied : item.type === 'video' ? t.dtCopyVideo : t.dtCopyImage,
                      icon: copiedNotice ? <Check size={15} weight="bold" className="text-success" /> : <Copy size={15} weight="bold" />,
                      disabled: !isNative,
                      onSelect: () => {
                        sendNativeMessage('wallpapers.copy.request', { id: item.id, assetIndex })
                        setCopiedNotice(true)
                        if (copyTimerRef.current) globalThis.clearTimeout(copyTimerRef.current)
                        copyTimerRef.current = globalThis.setTimeout(() => setCopiedNotice(false), 1600)
                      },
                    },
                    ...(hasVideoBgm ? [{
                      key: 'bgm',
                      label: t.dtExtractBgm,
                      icon: <MusicNotes size={15} weight="bold" />,
                      disabled: !isNative,
                      onSelect: () => sendNativeMessage('wallpapers.export-audio.request', { id: item.id }),
                    }] : []),
                    {
                      key: 'folder',
                      label: t.dtFolder,
                      icon: <FolderOpen size={15} weight="bold" />,
                      disabled: !isNative,
                      onSelect: () => sendNativeMessage('wallpapers.open-folder.request', { id: item.id }),
                    },
                    ...(!isLocalImported && !item.isWeLocalProject && item.workshopId ? [{
                      key: 'workshop',
                      label: t.dtWorkshop,
                      icon: <ArrowSquareOut size={15} weight="bold" />,
                      disabled: !isNative,
                      onSelect: () => sendNativeMessage('wallpapers.open-workshop.request', { id: item.id }),
                    }] : []),
                    { separator: true, key: 'sep-danger' },
                    {
                      key: 'delete',
                      label: t.dtDelete,
                      icon: <Trash size={15} weight="bold" />,
                      danger: true,
                      disabled: !isNative,
                      onSelect: () => onDelete?.(item),
                    },
                  ]}
                />
              </div>

              <div className="ml-auto flex shrink-0 items-center gap-2">
                <GlideSelect options={formatOptions} value={exportFormat} onChange={setExportFormat} placement="top" align="right" menuWidth={164} accentColor="var(--color-primary)" ariaLabel={t.dtFormatAria} />
                <button className="btn btn-sm wp-action-btn h-8 px-3 text-[13px]" type="button" disabled={!isNative} onClick={() => sendNativeMessage('wallpapers.export-as.request', { ids: [item.id], format: exportFormat, assetIndex })}>
                  {t.dtSaveTo}
                </button>
                <button className="btn btn-primary btn-sm h-8 gap-1.5 px-3.5 text-[13px]" type="button" disabled={!isNative} onClick={() => sendNativeMessage('wallpapers.export.request', { ids: [item.id], format: exportFormat, assetIndex })}>
                  <DownloadSimple size={14} weight="bold" /><span>{t.dtExport}</span>
                </button>
              </div>
            </div>
          </div>
        </div>
      </motion.div>
    </motion.div>,
    document.body,
  )
}
