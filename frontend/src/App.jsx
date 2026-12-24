import { Suspense, lazy, startTransition, useCallback, useEffect, useMemo, useRef, useState } from 'react'
import {
  ArrowsClockwise, CheckSquare, DownloadSimple, Eye, EyeSlash, FadersHorizontal,
  FolderOpen, GearSix, Heart, PaperPlaneTilt, Toolbox, Trash, UploadSimple, WarningCircle, X,
} from '@phosphor-icons/react'
import { AnimatePresence, MotionConfig, motion, useReducedMotion } from 'motion/react'
import CardContextMenu from './components/CardContextMenu.jsx'
import ClickSpark from './components/ClickSpark.jsx'
import FilterPopover from './components/FilterPopover.jsx'
import QuickLookOverlay from './components/QuickLookOverlay.jsx'
import SettingsPage from './components/SettingsPage.jsx'
import WallpaperDetailDialog from './components/WallpaperDetailDialog.jsx'
import WallpaperGalleryGrid from './components/WallpaperGalleryGrid.jsx'
import WallpaperLensOverlay from './components/WallpaperLensOverlay.jsx'
import AnimatedPagination from './components/ui/AnimatedPagination.jsx'
import BlurDistanceTabs from './components/ui/BlurDistanceTabs.jsx'
import FloatingActivityIsland from './components/ui/FloatingActivityIsland.jsx'
import { EmptyGalleryPixelStage } from './components/ui/PixelFlowShowcase.jsx'
import SeekSearch from './components/ui/SeekSearch.jsx'
import StackedToaster from './components/ui/StackedToaster.jsx'
import ThemeToggleIcon from './components/ui/ThemeToggleIcon.jsx'
import LatticeLoader from './components/reactbits/LatticeLoader.jsx'
import ShinyText from './components/reactbits/ShinyText.jsx'
import TargetCursor from './components/reactbits/TargetCursor.jsx'
import TechText from './components/reactbits/TechText.jsx'
import useNativeBridge from './hooks/useNativeBridge.js'
import { hasHigherOverlayLayer } from './hooks/useEscapeLayer.js'
import useProjectPreview from './hooks/useProjectPreview.js'
import {
  clearCompletedTask, dismissToast, dismissToastsByActionKind, getCloudUpdateState, setCloudUpdateState,
  setColorIndexProgress, setCompletedTask, setToolboxTask, showToast,
  useCloudUpdateOpen, useColorIndexProgress, useLibraryStatus, useScanProgress,
} from './hooks/useActivityStore.js'
import { pauseGlobalAudio, syncDetailAutoAudio } from './hooks/useGlobalAudio.js'
import { clearSceneFrameCache, evictSceneFrameCache, getCachedScenePosterUrl } from './utils/sceneFrameCache.js'
import { flushThemeRippleSession, isThemeRippleActive, runAnimatedThemeToggle } from './utils/themeTransition.js'
import { preloadImageUrl, preloadWallpaperBatch, preloadWallpaperBatchNow } from './utils/mediaRevealState.js'
import { prewarmDetailVideo, prewarmGalleryVideosIdle } from './utils/videoElementPool.js'
import { getCachedColorBucket, sniffWallpaperColors } from './utils/colorSniffer.js'
import { captureVideoFrameToPng } from './utils/videoFrameCapture.js'
import {
  APP_FONT_FAMILY, APP_INFO, COLOR_BUCKETS, DEFAULT_CARD_SIZE, DEFAULT_SETTINGS, TYPE_FILTERS,
  applyAccentCssVars, formatBytes, isNewerVersion, isValidHexColor,
  parseResolutionDimensions, parseResolutionPixels, sameValue, sumDistinctWorkshopBytes,
} from './appConfig.js'

function eagerLazy(load) {
  let Resolved = null
  let inflight = null
  const preload = () => (inflight ||= load().then(m => { Resolved = m.default; return m }))
  const Lazy = lazy(preload)
  const EagerWrapper = props => (Resolved ? <Resolved {...props} /> : <Lazy {...props} />)
  EagerWrapper.preload = preload
  return EagerWrapper
}

const LAZY_DIALOG_COMPONENTS = [
  () => import('./components/AiUpscaleDialog.jsx'),
  () => import('./components/CloudUpdateDialog.jsx'),
  () => import('./components/DeleteConfirmDialog.jsx'),
  () => import('./components/DuplicateInspectorDialog.jsx'),
  () => import('./components/ImageCropDialog.jsx'),
  () => import('./components/LocalImportDialog.jsx'),
  () => import('./components/LocalSendModals.jsx'),
  () => import('./components/RenameWallpaperDialog.jsx'),
  () => import('./components/SceneLayerStudioDialog.jsx'),
  () => import('./components/SceneRecordDialog.jsx'),
  () => import('./components/SuperToolboxDialog.jsx'),
  () => import('./components/VideoFrameCaptureDialog.jsx'),
  () => import('./components/WorkshopHealthDialog.jsx'),
].map(eagerLazy)
const [
  AiUpscaleDialog, CloudUpdateDialog, DeleteConfirmDialog, DuplicateInspectorDialog,
  ImageCropDialog, LocalImportDialog, LocalSendModals, RenameWallpaperDialog, SceneLayerStudioDialog,
  SceneRecordDialog, SuperToolboxDialog, VideoFrameCaptureDialog, WorkshopHealthDialog,
] = LAZY_DIALOG_COMPONENTS

const ZH_COLLATOR = new Intl.Collator('zh-CN')
const EMPTY_COLOR_COUNTS = { dark: 0, light: 0, blue: 0, purple: 0, green: 0, warm: 0 }
const CAPTION_BTN = 'wv-caption-btn inline-flex h-12 w-[46px] items-center justify-center border-0 bg-transparent text-base-content/80 outline-none transition-colors'
const CURSOR_TARGETS = ".holo-card__rotor, .fusion-magnet-inner, .wp-sek-skin, .wp-compare-knob, button:not(.wake-slider__handle):not(.wv-caption-btn):not(.wp-sek-hit):not(.wp-sek-clear):not(:disabled), input:not([type='range']):not(.wp-sek-field):not(:disabled), .glide-select__trigger:not(:disabled), .glide-select__option"

function LazyDialog({ mounted, children }) {
  return mounted ? <Suspense fallback={null}>{children}</Suspense> : null
}

function extractWorkshopIdQuery(raw) {
  const text = String(raw || '').trim()
  if (!text) return ''
  if (/^\d{5,}$/.test(text)) return text
  return text.match(/[?&]id=(\d{5,})/i)?.[1] || text.match(/(?:^|[\\/])431960[\\/](\d{5,})(?:[\\/]|$)/)?.[1] || ''
}

function useOpenedOnce(open) {
  const [mounted, setMounted] = useState(Boolean(open))
  useEffect(() => { if (open && !mounted) setMounted(true) }, [mounted, open])
  return mounted || Boolean(open)
}

function LibraryStatusBadges({ loading, isDark, sparkColor }) {
  const status = useLibraryStatus()
  const scanProgress = useScanProgress()
  const colorIndexProgress = useColorIndexProgress()
  if (!loading && !colorIndexProgress.running) return null
  return (
    <div className="mt-1 flex flex-wrap items-center gap-2.5 text-sm text-base-content/65">
      {loading && scanProgress?.phase === 'color-index' ? (
        <LatticeLoader pattern="orbit" cellSize={4} gap={2} fontSize={13} color={sparkColor} label={scanProgress.message} />
      ) : loading ? (
        <ShinyText text={status} color={isDark ? '#a0a0b4' : '#6d5f7c'} shineColor={isDark ? '#ffffff' : sparkColor} speed={1.8} />
      ) : null}
      {!loading && colorIndexProgress.running ? (
        <LatticeLoader pattern="dots" cellSize={3.5} gap={1.5} fontSize={12} color={sparkColor} label={`色彩索引 ${colorIndexProgress.indexed}/${colorIndexProgress.total}`} />
      ) : null}
    </div>
  )
}

function WindowCaptionButtons({ isMaximized, sendNativeMessage }) {
  const buttons = [
    { msg: 'window.minimize', label: '最小化', cls: 'hover:bg-base-content/8 hover:text-base-content', icon: <path d="M0 5h10" stroke="currentColor" strokeWidth="1" /> },
    {
      msg: 'window.toggle-maximize',
      label: isMaximized ? '还原窗口' : '最大化',
      cls: 'hover:bg-base-content/8 hover:text-base-content',
      icon: isMaximized
        ? <><rect x="0.5" y="2.5" width="7" height="7" stroke="currentColor" strokeWidth="1" /><path d="M2.5 2.5V0.5H9.5V7.5H7.5" stroke="currentColor" strokeWidth="1" /></>
        : <rect x="0.5" y="0.5" width="9" height="9" stroke="currentColor" strokeWidth="1" />,
    },
    { msg: 'window.close', label: '关闭', cls: 'hover:bg-[#c42b1c] hover:text-white', icon: <path d="M1 1l8 8M9 1L1 9" stroke="currentColor" strokeWidth="1.05" /> },
  ]
  return (
    <div className="absolute top-0 right-0 flex h-12 items-stretch" style={{ WebkitAppRegion: 'no-drag' }}>
      {buttons.map(b => (
        <button key={b.msg} type="button" tabIndex={-1} className={`${CAPTION_BTN} ${b.cls}`} aria-label={b.label} onMouseDown={e => e.preventDefault()} onClick={() => sendNativeMessage(b.msg)}>
          <svg width="10" height="10" viewBox="0 0 10 10" fill="none" aria-hidden="true">{b.icon}</svg>
        </button>
      ))}
    </div>
  )
}

export default function App() {
  const [page, setPage] = useState('library')
  const [filter, setFilter] = useState('all')
  const [filterTransitionDir, setFilterTransitionDir] = useState(1)
  const [specFilter, setSpecFilter] = useState('all')
  const [ratingFilter, setRatingFilter] = useState('all')
  const [colorFilter, setColorFilter] = useState(null)
  const [colorVersion, setColorVersion] = useState(0)
  const [sortBy, setSortBy] = useState('default')
  const [filterPopoverOpen, setFilterPopoverOpen] = useState(false)
  const [query, setQuery] = useState('')
  const [deferredQuery, setDeferredQuery] = useState('')
  const [currentPage, setCurrentPage] = useState(1)
  const [detailItem, setDetailItem] = useState(null)
  const [detailOriginRect, setDetailOriginRect] = useState(null)
  const [contextMenu, setContextMenu] = useState(null)
  const [selectedIds, setSelectedIds] = useState([])
  const [stageBounds, setStageBounds] = useState({ width: 1280, height: 720, viewportWidth: 1440 })
  const [frameCaptureState, setFrameCaptureState] = useState(null)
  const [cropState, setCropState] = useState(null)
  const [toolboxOpen, setToolboxOpen] = useState(false)
  const [deleteTargets, setDeleteTargets] = useState([])
  const [peerPickerState, setPeerPickerState] = useState(null)
  const [showHiddenOnly, setShowHiddenOnly] = useState(false)
  const [quickLookItem, setQuickLookItem] = useState(null)
  const [renameTarget, setRenameTarget] = useState(null)
  const [sceneRecordTarget, setSceneRecordTarget] = useState(null)
  const [bgSceneRecordTarget, setBgSceneRecordTarget] = useState(null)
  const [upscaleTarget, setUpscaleTarget] = useState(null)
  const [bgUpscaleTarget, setBgUpscaleTarget] = useState(null)
  const sceneRecordTargetRef = useRef(null); sceneRecordTargetRef.current = sceneRecordTarget
  const bgSceneRecordTargetRef = useRef(null); bgSceneRecordTargetRef.current = bgSceneRecordTarget
  const upscaleTargetRef = useRef(null); upscaleTargetRef.current = upscaleTarget
  const bgUpscaleTargetRef = useRef(null); bgUpscaleTargetRef.current = bgUpscaleTarget

  const searchInputRef = useRef(null), filterPopoverRef = useRef(null), stageSectionRef = useRef(null)
  const lastSelectedIdRef = useRef(null), hoveredItemRef = useRef(null)
  const filterPopoverOpenRef = useRef(false); filterPopoverOpenRef.current = filterPopoverOpen
  const colorFilterRef = useRef(null); colorFilterRef.current = colorFilter
  const reduceMotion = useReducedMotion()
  const isNative = Boolean(globalThis.chrome?.webview)

  const onHydrateFilters = useCallback(inc => {
    if (typeof inc.mediaFilter === 'string') setFilter(inc.mediaFilter)
    if (typeof inc.specFilter === 'string') setSpecFilter(inc.specFilter)
    if (typeof inc.ratingFilter === 'string') setRatingFilter(inc.ratingFilter)
    if (typeof inc.sortBy === 'string') setSortBy(inc.sortBy === 'title' ? 'default' : inc.sortBy)
    if (inc.colorFilter !== undefined) setColorFilter(inc.colorFilter ?? null)
  }, [])

  const sendBridgeRef = useRef(() => null)
  const stableSendForPreview = useCallback((type, payload) => sendBridgeRef.current(type, payload), [])
  const projectPreview = useProjectPreview(stableSendForPreview)

  const handleUpscaleCompleted = useCallback(payload => {
    const completedAssetIdx = payload?.assetIndex ?? bgUpscaleTargetRef.current?.assetIndex ?? null
    const isOpenForSame = Boolean(upscaleTargetRef.current)
      && (!payload?.wallpaperId || upscaleTargetRef.current.item?.id === payload.wallpaperId)
      && (upscaleTargetRef.current.assetIndex ?? null) === completedAssetIdx
    const dims = payload?.width && payload?.height ? `${payload.width}×${payload.height}` : ''
    const kindTitle = payload?.isVideo ? 'AI 视频超分完成' : payload?.isScene ? '2D 逐层超分完成' : 'AI 图片超分完成'
    const layerTag = payload?.isScene && payload?.upscaledLayers ? `已超分 ${payload.upscaledLayers} 层` : ''
    const summaryBits = [layerTag, dims].filter(Boolean).join(' · ')
    const wpTitle = bgUpscaleTargetRef.current?.item?.title || ''
    if (isOpenForSame) {
      clearCompletedTask('upscale')
      dismissToastsByActionKind('open-upscale-result')
      showToast(`${kindTitle}${summaryBits ? `：${summaryBits}` : ''}`)
    } else {
      setCompletedTask({
        kind: 'upscale',
        title: kindTitle,
        subtitle: [summaryBits, wpTitle].filter(Boolean).join(' · ') || '点击查看并保存成品',
        actionLabel: '查看并保存',
        wallpaperId: payload?.wallpaperId ?? bgUpscaleTargetRef.current?.item?.id ?? null,
      })
      dismissToastsByActionKind('open-upscale-result')
      showToast(
        `${kindTitle}${summaryBits ? `（${summaryBits}）` : ''}，点此查看并保存`,
        { actionLabel: '查看并保存', actionKind: 'open-upscale-result', persistent: true },
      )
    }
  }, [])

  const handleSceneRecordCompleted = useCallback(payload => {
    const isOpenForSame = Boolean(sceneRecordTargetRef.current)
      && (!payload?.wallpaperId || sceneRecordTargetRef.current.id === payload.wallpaperId)
    if (isOpenForSame) {
      clearCompletedTask('scene-record')
      dismissToastsByActionKind('open-scene-record-result')
    } else {
      const dims = payload?.width && payload?.height ? `${payload.width}×${payload.height}` : ''
      const wpTitle = payload?.title || bgSceneRecordTargetRef.current?.title || ''
      setCompletedTask({
        kind: 'scene-record',
        title: '动态视频录制完成',
        subtitle: [dims, wpTitle].filter(Boolean).join(' · ') || '点击查看录制成品',
        actionLabel: '查看结果',
        wallpaperId: payload?.wallpaperId ?? bgSceneRecordTargetRef.current?.id ?? null,
      })
    }
  }, [])

  const {
    wallpapers, settings, setSettings, savedSettings, savedSettingsRef, sparkSizeText, setSparkSizeText,
    meta, loading, errorMessage, setErrorMessage, checkingUpdate, setCheckingUpdate, cropActionSeq,
    wePropertiesState, toolboxFiles, setToolboxFiles, studioState, setStudioState, dupState, setDupState,
    pairingPromptState, setPairingPromptState, localImportState, setLocalImportState,
    upscalerState, setUpscalerState, sceneRecordResult, setSceneRecordResult, healthState, setHealthState,
    sendNativeMessage, persistSettings, scheduleSettingsPatch, requestScan,
  } = useNativeBridge({
    isNative, detailItem, setDetailItem, setDetailOriginRect, setSelectedIds, setCurrentPage,
    onHydrateFilters, onUpscaleCompleted: handleUpscaleCompleted, onSceneRecordCompleted: handleSceneRecordCompleted,
    handleProjectPreviewMessage: projectPreview.handleMessage, resetProjectPreviews: projectPreview.reset,
    onEvictSceneCache: evictSceneFrameCache, onClearSceneCache: clearSceneFrameCache,
  })
  sendBridgeRef.current = sendNativeMessage

  const openUpscaleModal = useCallback(target => {
    const sameBg = bgUpscaleTargetRef.current?.item?.id === target?.item?.id
      && (bgUpscaleTargetRef.current?.assetIndex ?? null) === (target?.assetIndex ?? null)
    if (sameBg) {
      clearCompletedTask('upscale')
      dismissToastsByActionKind('open-upscale-result')
    }
    setUpscalerState(prev => (prev.error || prev.downloadError ? { ...prev, error: '', downloadError: '' } : prev))
    setUpscaleTarget(target)
  }, [setUpscalerState])

  const openSceneRecordModal = useCallback(item => {
    const sameBg = bgSceneRecordTargetRef.current?.id === item?.id
    if (sameBg) {
      clearCompletedTask('scene-record')
      dismissToastsByActionKind('open-scene-record-result')
    }
    setSceneRecordTarget(item)
  }, [])

  const reopenBackgroundTask = useCallback(taskKind => {
    if (taskKind === 'upscale' && bgUpscaleTargetRef.current) {
      clearCompletedTask('upscale')
      dismissToastsByActionKind('open-upscale-result')
      setUpscaleTarget(bgUpscaleTargetRef.current)
    } else if (taskKind === 'scene-record' && bgSceneRecordTargetRef.current) {
      clearCompletedTask('scene-record')
      dismissToastsByActionKind('open-scene-record-result')
      setSceneRecordTarget(bgSceneRecordTargetRef.current)
    } else {
      setToolboxOpen(true)
    }
  }, [])

  const openCompletedBackgroundTask = useCallback(task => {
    if (!task) return
    clearCompletedTask(task.kind)
    if (task.kind === 'upscale') {
      dismissToastsByActionKind('open-upscale-result')
      if (bgUpscaleTargetRef.current) setUpscaleTarget(bgUpscaleTargetRef.current)
    } else if (task.kind === 'scene-record') {
      dismissToastsByActionKind('open-scene-record-result')
      if (bgSceneRecordTargetRef.current) setSceneRecordTarget(bgSceneRecordTargetRef.current)
    }
  }, [])

  const updateOpen = useCloudUpdateOpen()
  const mountedSettings = useOpenedOnce(page === 'settings')
  const mountedToolbox = useOpenedOnce(toolboxOpen)
  const mountedFilterPopover = useOpenedOnce(filterPopoverOpen)
  const mountedContextMenu = useOpenedOnce(Boolean(contextMenu))
  const mountedDetail = useOpenedOnce(Boolean(detailItem))
  const mountedDelete = useOpenedOnce(deleteTargets.length > 0)
  const mountedLocalSend = useOpenedOnce(Boolean(peerPickerState || pairingPromptState))
  const mountedLocalImport = useOpenedOnce(localImportState.open)
  const mountedHealth = useOpenedOnce(healthState.open)
  const mountedUpdate = useOpenedOnce(updateOpen)
  const mountedStudio = useOpenedOnce(studioState.open)
  const mountedSceneRecord = useOpenedOnce(Boolean(sceneRecordTarget))
  const mountedUpscale = useOpenedOnce(Boolean(upscaleTarget))
  const mountedDup = useOpenedOnce(dupState.open)
  const mountedRename = useOpenedOnce(Boolean(renameTarget))
  const mountedQuickLook = useOpenedOnce(Boolean(quickLookItem))
  const mountedCrop = useOpenedOnce(Boolean(cropState))
  const mountedCapture = useOpenedOnce(Boolean(frameCaptureState))

  useEffect(() => {
    if (!query.trim()) { startTransition(() => setDeferredQuery('')); return undefined }
    const t = globalThis.setTimeout(() => startTransition(() => setDeferredQuery(query)), 180)
    return () => globalThis.clearTimeout(t)
  }, [query])

  const anyModalOpenRef = useRef(false)

  useEffect(() => {
    const prevent = e => e.preventDefault()
    const onDragEnter = e => {
      if (anyModalOpenRef.current) return
      const types = e.dataTransfer?.types
      if (types && Array.from(types).includes('Files')) {
        setLocalImportState(prev => (prev.open ? prev : { ...prev, open: true, error: '' }))
      }
    }
    globalThis.addEventListener('dragenter', onDragEnter)
    globalThis.addEventListener('dragover', prevent)
    globalThis.addEventListener('drop', prevent)
    document.documentElement.toggleAttribute('data-native', isNative)
    return () => {
      globalThis.removeEventListener('dragenter', onDragEnter)
      globalThis.removeEventListener('dragover', prevent)
      globalThis.removeEventListener('drop', prevent)
    }
  }, [isNative, setLocalImportState])

  useEffect(() => { syncDetailAutoAudio(detailItem) }, [detailItem])
  useEffect(() => { if (quickLookItem?.type === 'video') pauseGlobalAudio() }, [quickLookItem])

  useEffect(() => {
    if (!filterPopoverOpen) return undefined
    const handleOutside = e => { if (!filterPopoverRef.current?.contains(e.target)) setFilterPopoverOpen(false) }
    globalThis.addEventListener('pointerdown', handleOutside)
    return () => globalThis.removeEventListener('pointerdown', handleOutside)
  }, [filterPopoverOpen])

  useEffect(() => { setCurrentPage(1); setSelectedIds(prev => (prev.length ? [] : prev)) }, [colorFilter, deferredQuery, filter, ratingFilter, showHiddenOnly, sortBy, specFilter])
  useEffect(() => { if (selectedIds.length === 0) lastSelectedIdRef.current = null }, [selectedIds.length])

  const lazyWarmedRef = useRef(false)
  useEffect(() => {
    if (loading || lazyWarmedRef.current) return undefined
    let idleId = 0
    const timerId = globalThis.setTimeout(() => {
      const warmChunks = () => {
        lazyWarmedRef.current = true
        for (const Comp of LAZY_DIALOG_COMPONENTS) Comp.preload().catch(() => {})
      }
      if (typeof globalThis.requestIdleCallback === 'function') idleId = globalThis.requestIdleCallback(warmChunks, { timeout: 1200 })
      else warmChunks()
    }, 220)
    return () => {
      globalThis.clearTimeout(timerId)
      if (idleId && typeof globalThis.cancelIdleCallback === 'function') globalThis.cancelIdleCallback(idleId)
    }
  }, [loading])

  useEffect(() => {
    if (loading || !wallpapers.length) return undefined
    const cancelSniff = sniffWallpaperColors(wallpapers, info => {
      if (info?.changed && (colorFilterRef.current || filterPopoverOpenRef.current)) setColorVersion(v => v + 1)
      if (info && typeof info === 'object') {
        setColorIndexProgress({ running: Boolean(info.running), indexed: Number(info.indexed) || 0, total: Number(info.total) || wallpapers.length })
      }
    })
    return () => { cancelSniff?.() }
  }, [loading, wallpapers])

  const updateGalleryCardLayout = useCallback(galleryCardLayout => scheduleSettingsPatch({ galleryCardLayout }, 520), [scheduleSettingsPatch])

  const updateFilterPreferences = useCallback(patch => {
    const next = {
      mediaFilter: patch.mediaFilter !== undefined ? patch.mediaFilter : filter,
      specFilter: patch.specFilter !== undefined ? patch.specFilter : specFilter,
      ratingFilter: patch.ratingFilter !== undefined ? patch.ratingFilter : ratingFilter,
      sortBy: patch.sortBy !== undefined ? patch.sortBy : sortBy,
      colorFilter: patch.colorFilter !== undefined ? patch.colorFilter : colorFilter,
    }
    if (patch.mediaFilter !== undefined) {
      const pIdx = TYPE_FILTERS.findIndex(e => e.value === filter), nIdx = TYPE_FILTERS.findIndex(e => e.value === next.mediaFilter)
      if (pIdx >= 0 && nIdx >= 0 && pIdx !== nIdx) setFilterTransitionDir(nIdx > pIdx ? 1 : -1)
      setFilter(next.mediaFilter); setCurrentPage(1)
    }
    startTransition(() => {
      if (patch.specFilter !== undefined) setSpecFilter(next.specFilter)
      if (patch.ratingFilter !== undefined) setRatingFilter(next.ratingFilter)
      if (patch.sortBy !== undefined) setSortBy(next.sortBy)
      if (patch.colorFilter !== undefined) setColorFilter(next.colorFilter)
      if (patch.mediaFilter === undefined) setCurrentPage(1)
      setSelectedIds(prev => (prev.length ? [] : prev))
      scheduleSettingsPatch(next, 320)
    })
  }, [colorFilter, filter, ratingFilter, scheduleSettingsPatch, sortBy, specFilter])

  const openExternalUrl = useCallback(({ url, copyText, toastMessage } = {}) => {
    if (!url) return
    if (isNative) { sendNativeMessage('shell.open-url.request', { url, copyText: copyText || null, toastMessage: toastMessage || null }); return }
    globalThis.open(url, '_blank', 'noopener,noreferrer')
    if (copyText) globalThis.navigator?.clipboard?.writeText?.(copyText).catch(() => {})
    if (toastMessage) showToast(toastMessage)
  }, [isNative, sendNativeMessage])

  const checkLatestUpdate = useCallback(async () => {
    if (checkingUpdate) return
    setCheckingUpdate(true)
    if (isNative) { sendNativeMessage('app.check-update.request', { currentVersion: meta.appVersion }); return }
    try {
      const resp = await globalThis.fetch('https://api.github.com/repos/XiaonanXY/WallPull/releases/latest', { headers: { Accept: 'application/vnd.github+json' } })
      if (resp.status === 403) { showToast('GitHub API 当前触发频率限制，请点击「GitHub 链接」查看最新版本', { status: 'error', actionLabel: '前往发布页', actionUrl: APP_INFO.releasesUrl }); return }
      if (!resp.ok) throw new Error(`检查更新失败（状态码 ${resp.status}）`)
      const data = await resp.json(), tag = String(data?.tag_name || '').trim()
      if (!tag) throw new Error('GitHub 响应中缺少版本号信息。')
      if (isNewerVersion(tag, meta.appVersion)) {
        showToast(`发现新版本 ${tag}（当前 v${meta.appVersion}）`, { actionLabel: '前往发布页', actionUrl: data?.html_url || APP_INFO.releasesUrl })
      } else showToast(`当前已是最新版本（v${meta.appVersion}）`)
    } catch (err) { showToast(err?.message || '无法连接到 GitHub 检查更新，请稍后再试。', { status: 'error' }) }
    finally { setCheckingUpdate(false) }
  }, [checkingUpdate, isNative, meta.appVersion, sendNativeMessage, setCheckingUpdate])

  const startCloudUpdateDownload = useCallback(() => {
    const cur = getCloudUpdateState()
    const info = cur.info
    if (!info || cur.downloading || !isNative || !info.downloadUrl) return
    setCloudUpdateState(prev => ({
      ...prev, downloading: true, error: '',
      progress: { stage: 'connecting', message: '正在连接 GitHub Releases 下载服务器…', downloadedBytes: 0, totalBytes: info.assetSize || 0, percent: 0, bytesPerSecond: 0 },
    }))
    sendNativeMessage('app.update.download.request', {
      latestTag: info.latestTag, downloadUrl: info.downloadUrl, sha256Url: info.sha256Url || null, assetSize: info.assetSize || null,
    })
  }, [isNative, sendNativeMessage])

  const cancelCloudUpdateDownload = useCallback(() => {
    if (isNative) sendNativeMessage('app.update.cancel.request', {})
  }, [isNative, sendNativeMessage])

  const favoriteIds = useMemo(() => (Array.isArray(settings.favoriteIds) ? settings.favoriteIds : []), [settings.favoriteIds])
  const favoriteSet = useMemo(() => new Set(favoriteIds), [favoriteIds])
  const customTitles = useMemo(() => (settings.customTitles && typeof settings.customTitles === 'object' ? settings.customTitles : {}), [settings.customTitles])
  const hiddenIds = useMemo(() => (Array.isArray(settings.hiddenIds) ? settings.hiddenIds : []), [settings.hiddenIds])
  const hiddenSet = useMemo(() => new Set(hiddenIds), [hiddenIds])

  const displayWallpapers = useMemo(
    () => wallpapers.map(item => {
      const alias = customTitles[item.id]
      if (!alias || alias === item.title) return item
      return { ...item, originalTitle: item.title, title: alias }
    }),
    [customTitles, wallpapers],
  )
  const displayWallpapersRef = useRef(displayWallpapers)
  displayWallpapersRef.current = displayWallpapers

  useEffect(() => {
    if (loading && !displayWallpapers.length) return
    const byId = new Map(displayWallpapers.map(it => [it.id, it]))
    const reconcileItem = prev => (prev?.id ? (byId.get(prev.id) ?? (loading ? prev : null)) : prev)
    setDetailItem(reconcileItem)
    setQuickLookItem(reconcileItem)
    setRenameTarget(reconcileItem)
    setContextMenu(prev => (prev?.item?.id && !byId.has(prev.item.id) && !loading ? null : prev))
  }, [displayWallpapers, loading])

  const hiddenCount = useMemo(
    () => (hiddenSet.size ? displayWallpapers.reduce((n, w) => n + (hiddenSet.has(w.id) ? 1 : 0), 0) : 0),
    [displayWallpapers, hiddenSet],
  )

  useEffect(() => {
    if (showHiddenOnly && hiddenCount === 0) setShowHiddenOnly(false)
  }, [hiddenCount, showHiddenOnly])

  const contextFilteredWallpapers = useMemo(() => {
    const q = deferredQuery.trim().toLocaleLowerCase(), widQ = extractWorkshopIdQuery(deferredQuery)
    return displayWallpapers.filter(item => {
      const isHidden = hiddenSet.has(item.id)
      if (showHiddenOnly ? !isHidden : isHidden) return false
      if (!showHiddenOnly && filter !== 'all' && (filter === 'favorite' ? !favoriteSet.has(item.id) : item.type !== filter)) return false
      if (specFilter !== 'all') {
        if (specFilter === 'audio') { if (!item.hasAudio) return false }
        else if (specFilter === 'layered') { if (!item.hasSceneLayers) return false }
        else {
          const { width, height } = parseResolutionDimensions(item.resolution)
          if ((specFilter === '4k' && Math.max(width, height) < 3800) || (specFilter === 'landscape' && !(width > height && width > 0)) || (specFilter === 'portrait' && !(height > width && height > 0))) return false
        }
      }
      if (ratingFilter === 'everyone' && item.contentRating && item.contentRating !== 'Everyone') return false
      if (ratingFilter === 'mature' && item.contentRating !== 'Questionable' && item.contentRating !== 'Mature') return false
      return !q
        || String(item.title || '').toLocaleLowerCase().includes(q)
        || String(item.originalTitle || '').toLocaleLowerCase().includes(q)
        || String(item.workshopId || '').includes(q)
        || (widQ && String(item.workshopId || '').includes(widQ))
    })
  }, [deferredQuery, displayWallpapers, favoriteSet, filter, hiddenSet, ratingFilter, showHiddenOnly, specFilter])

  const matchedSkippedEntry = useMemo(() => {
    const q = deferredQuery.trim().toLocaleLowerCase()
    if (loading || !q || !meta.skippedScanEntries.length) return null
    const widQ = extractWorkshopIdQuery(deferredQuery)
    return meta.skippedScanEntries.find(e => {
      const wid = String(e.workshopId || ''), t = String(e.title || '').toLocaleLowerCase()
      return (widQ && wid === widQ) || (wid && wid.includes(q)) || (t && t.includes(q))
    }) ?? null
  }, [deferredQuery, loading, meta.skippedScanEntries])

  const colorCounts = useMemo(() => {
    if (!filterPopoverOpen) return EMPTY_COLOR_COUNTS
    void colorVersion
    const counts = { ...EMPTY_COLOR_COUNTS }
    for (const item of contextFilteredWallpapers) {
      const b = getCachedColorBucket(item)
      if (b && Object.prototype.hasOwnProperty.call(counts, b)) counts[b] += 1
    }
    return counts
  }, [colorVersion, contextFilteredWallpapers, filterPopoverOpen])

  const effectiveColorVersion = colorFilter ? colorVersion : 0
  const filteredWallpapers = useMemo(() => {
    void effectiveColorVersion
    const matched = colorFilter ? contextFilteredWallpapers.filter(it => getCachedColorBucket(it) === colorFilter) : contextFilteredWallpapers
    if (sortBy === 'size') return [...matched].sort((a, b) => (b.folderSize || b.fileSize || 0) - (a.folderSize || a.fileSize || 0))
    if (sortBy === 'resolution') {
      const px = new Map(matched.map(it => [it.id, parseResolutionPixels(it.resolution)]))
      return [...matched].sort((a, b) => (px.get(b.id) || 0) - (px.get(a.id) || 0))
    }
    if (sortBy === 'subscribed-asc') {
      return [...matched].sort((a, b) => {
        const ta = a.subscribedAt > 0 ? a.subscribedAt : Number.MAX_SAFE_INTEGER
        const tb = b.subscribedAt > 0 ? b.subscribedAt : Number.MAX_SAFE_INTEGER
        return (ta - tb) || ZH_COLLATOR.compare(a.title || '', b.title || '') || (a.id || '').localeCompare(b.id || '')
      })
    }
    if (sortBy === 'subscribed-desc') {
      return [...matched].sort((a, b) => {
        const ta = a.subscribedAt > 0 ? a.subscribedAt : 0
        const tb = b.subscribedAt > 0 ? b.subscribedAt : 0
        return (tb - ta) || ZH_COLLATOR.compare(a.title || '', b.title || '') || (a.id || '').localeCompare(b.id || '')
      })
    }
    const bm = new Map(matched.map(it => {
      const { width, height } = parseResolutionDimensions(it.resolution)
      return [it.id, width > 0 && height > 0 ? Math.round((width / height) * 20) : it.type === 'video' ? 36 : 20]
    }))
    return [...matched].sort((a, b) => ((bm.get(b.id) ?? 20) - (bm.get(a.id) ?? 20)) || ZH_COLLATOR.compare(a.title || '', b.title || '') || (a.id || '').localeCompare(b.id || ''))
  }, [colorFilter, contextFilteredWallpapers, effectiveColorVersion, sortBy])

  useEffect(() => {
    if (filter === 'favorite' && filteredWallpapers.length === 0 && selectedIds.length > 0) setSelectedIds([])
  }, [filter, filteredWallpapers.length, selectedIds.length])

  const galleryCardLayout = settings.galleryCardLayout || 'square'
  const gridLayout = useMemo(() => {
    const availH = Math.max(220, stageBounds.height - 74), availW = Math.max(0, stageBounds.width - 16)
    const isWide = galleryCardLayout === 'widescreen' || galleryCardLayout === 'adaptive'
    const cardSize = isWide ? (availH >= 610 ? 300 : availH >= 496 ? 252 : 224) : (availH >= 610 ? DEFAULT_CARD_SIZE : availH >= 496 ? 186 : Math.max(176, Math.min(DEFAULT_CARD_SIZE, availH - 72)))
    const columnGap = Math.max(42, Math.min(stageBounds.viewportWidth * 0.05, 82))
    const minCols = availW < cardSize * 2 + columnGap ? 1 : 2
    const columns = Math.max(minCols, Math.min(isWide ? 4 : 5, Math.floor((availW + columnGap) / (cardSize + columnGap))))
    return { columns, rows: availH >= 496 ? 2 : 1, cardSize, cardHeight: isWide ? Math.round(cardSize * 0.625) : cardSize, columnGap: Math.round(columnGap) }
  }, [galleryCardLayout, stageBounds.height, stageBounds.viewportWidth, stageBounds.width])

  const effectiveColumns = Math.max(1, gridLayout.columns)
  const pageSize = effectiveColumns * gridLayout.rows
  const pageCount = Math.max(1, Math.ceil(filteredWallpapers.length / pageSize))
  const safePage = Math.min(currentPage, pageCount)
  const visibleWallpapers = useMemo(() => filteredWallpapers.slice((safePage - 1) * pageSize, safePage * pageSize), [filteredWallpapers, pageSize, safePage])

  useEffect(() => {
    if (!isNative || !visibleWallpapers.length) return
    const missingIds = visibleWallpapers
      .filter(w => w.originalType === 'scene' && w.canRunOriginal && w.type !== 'video' && !w.sceneCardClipUrl)
      .map(w => w.id)
    if (missingIds.length) sendNativeMessage('wallpapers.scene-clip.prioritize', { ids: missingIds })
  }, [isNative, sendNativeMessage, visibleWallpapers])

  useEffect(() => {
    const syncHidden = () => {
      const hidden = Boolean(document.hidden || meta.windowHidden)
      document.documentElement.dataset.wpPageHidden = hidden ? '1' : '0'
      globalThis.dispatchEvent(new CustomEvent('wp-page-hidden-change', { detail: { hidden } }))
    }
    syncHidden()
    document.addEventListener('visibilitychange', syncHidden)
    return () => {
      document.removeEventListener('visibilitychange', syncHidden)
      delete document.documentElement.dataset.wpPageHidden
    }
  }, [meta.windowHidden])

  useEffect(() => {
    if (!filteredWallpapers.length) return undefined
    const cancelNext = safePage < pageCount ? preloadWallpaperBatch(filteredWallpapers, safePage * pageSize, pageSize) : null
    const cancelPrev = safePage > 1 ? preloadWallpaperBatch(filteredWallpapers, (safePage - 2) * pageSize, pageSize) : null
    const adjacent = [
      ...(safePage < pageCount ? filteredWallpapers.slice(safePage * pageSize, (safePage + 1) * pageSize) : []),
      ...(safePage > 1 ? filteredWallpapers.slice((safePage - 2) * pageSize, (safePage - 1) * pageSize) : []),
    ]
    const cancelVid = adjacent.length ? prewarmGalleryVideosIdle(adjacent) : null
    return () => { cancelNext?.(); cancelPrev?.(); cancelVid?.() }
  }, [filteredWallpapers, pageCount, pageSize, safePage])

  const prefetchPage = useCallback(targetPage => {
    if (!Number.isInteger(targetPage) || targetPage < 1 || targetPage > pageCount) return
    preloadWallpaperBatchNow(filteredWallpapers, (targetPage - 1) * pageSize, pageSize)
  }, [filteredWallpapers, pageCount, pageSize])

  const paginationItems = useMemo(() => {
    if (pageCount <= 7) return Array.from({ length: pageCount }, (_, i) => i + 1)
    const items = [1], start = Math.max(2, safePage - 1), end = Math.min(pageCount - 1, safePage + 1)
    if (start > 2) items.push('ellipsis-left')
    for (let p = start; p <= end; p += 1) items.push(p)
    if (end < pageCount - 1) items.push('ellipsis-right')
    return [...items, pageCount]
  }, [pageCount, safePage])

  useEffect(() => {
    const el = stageSectionRef.current
    if (!el) return undefined
    const measure = () => {
      if (el.clientWidth <= 0 || el.clientHeight <= 0) return
      const w = el.clientWidth, h = el.clientHeight, vw = globalThis.innerWidth || w
      setStageBounds(p => (p.width === w && p.height === h && p.viewportWidth === vw ? p : { width: w, height: h, viewportWidth: vw }))
    }
    measure()
    const ro = new ResizeObserver(measure)
    ro.observe(el)
    globalThis.addEventListener('resize', measure, { passive: true })
    return () => { ro.disconnect(); globalThis.removeEventListener('resize', measure) }
  }, [])

  const prevPageSizeRef = useRef(pageSize)
  useEffect(() => {
    if (prevPageSizeRef.current !== pageSize) {
      const prevSize = prevPageSizeRef.current
      prevPageSizeRef.current = pageSize
      setCurrentPage(p => Math.floor(Math.max(0, (p - 1) * prevSize) / pageSize) + 1)
    }
  }, [pageSize])

  const hasBlockingModal = Boolean(
    detailItem || studioState.open || dupState.open || healthState.open || toolboxOpen || localImportState.open
    || sceneRecordTarget || upscaleTarget || renameTarget || quickLookItem || updateOpen
    || deleteTargets.length > 0 || peerPickerState || pairingPromptState || frameCaptureState || cropState,
  )
  const anyModalOpen = Boolean(page !== 'library' || hasBlockingModal)
  anyModalOpenRef.current = anyModalOpen

  const closeSettings = useCallback(() => {
    setSettings(savedSettingsRef.current)
    setSparkSizeText(String(savedSettingsRef.current.sparkSizePercent ?? 0))
    setPage('library')
  }, [savedSettingsRef, setSettings, setSparkSizeText])

  const stepPage = useCallback(dir => {
    setFilterTransitionDir(dir)
    setCurrentPage(p => Math.max(1, Math.min(pageCount, Math.min(p, pageCount) + dir)))
  }, [pageCount])

  const filteredRef = useRef(filteredWallpapers)
  filteredRef.current = filteredWallpapers

  useEffect(() => {
    const onKeyDown = e => {
      if (deleteTargets.length > 0 || peerPickerState || pairingPromptState) return
      if ((e.ctrlKey || e.metaKey) && e.key === ',') {
        if (!hasBlockingModal && !hasHigherOverlayLayer(30)) {
          e.preventDefault()
          if (page === 'settings') closeSettings()
          else setPage('settings')
        }
        return
      }
      if (hasHigherOverlayLayer(95)) return
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'f') { if (page === 'library' && !anyModalOpen) { e.preventDefault(); searchInputRef.current?.focus(); searchInputRef.current?.select() } return }
      if (page !== 'library' || anyModalOpen || contextMenu || filterPopoverOpen) return
      const tag = document.activeElement?.tagName
      if (tag === 'INPUT' || tag === 'TEXTAREA' || tag === 'SELECT') { if (e.key === 'Escape' && !hasHigherOverlayLayer(0)) document.activeElement?.blur?.(); return }
      if (e.key === 'Escape' && selectedIds.length > 0 && !contextMenu && !filterPopoverOpen && !hasHigherOverlayLayer(0)) { e.preventDefault(); setSelectedIds([]); return }
      if (hasHigherOverlayLayer(0)) return
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'a') {
        if (!filteredWallpapers.length) return
        e.preventDefault()
        setSelectedIds(prev => {
          const s = new Set(prev)
          if (filteredWallpapers.every(it => s.has(it.id))) return []
          filteredWallpapers.forEach(it => s.add(it.id))
          return [...s]
        })
        return
      }
      if (e.key === 'Delete' && isNative && selectedIds.length > 0) {
        e.preventDefault()
        const picked = new Set(selectedIds), targets = displayWallpapers.filter(it => picked.has(it.id))
        if (targets.length) setDeleteTargets(targets)
        return
      }
      if (e.key === ' ' || e.code === 'Space') {
        const hovered = hoveredItemRef.current && visibleWallpapers.find(it => it.id === hoveredItemRef.current.id)
        if (!hovered && hoveredItemRef.current) hoveredItemRef.current = null
        const target = hovered
          || (selectedIds.length ? filteredRef.current.find(it => it.id === selectedIds[0]) : null)
          || visibleWallpapers[0]
        if (target) {
          e.preventDefault()
          e.stopPropagation()
          if (tag === 'BUTTON' || tag === 'A') document.activeElement?.blur?.()
          setQuickLookItem(target)
        }
        return
      }
      const activeRole = document.activeElement?.getAttribute?.('role')
      if (activeRole === 'slider' || activeRole === 'tab' || document.activeElement?.closest?.('[role="tablist"]')) return
      if (e.key === 'ArrowLeft' || e.key === 'ArrowUp') { e.preventDefault(); e.stopPropagation(); stepPage(-1) }
      else if (e.key === 'ArrowRight' || e.key === 'ArrowDown') { e.preventDefault(); e.stopPropagation(); stepPage(1) }
    }
    globalThis.addEventListener('keydown', onKeyDown, true)
    return () => globalThis.removeEventListener('keydown', onKeyDown, true)
  }, [anyModalOpen, closeSettings, contextMenu, deleteTargets.length, displayWallpapers, filterPopoverOpen, filteredWallpapers, hasBlockingModal, isNative, page, pairingPromptState, peerPickerState, selectedIds, stepPage, visibleWallpapers])

  const toggleFavorite = useCallback(id => {
    if (!id) return
    const cur = Array.isArray(savedSettingsRef.current.favoriteIds) ? savedSettingsRef.current.favoriteIds : []
    const exists = cur.includes(id)
    persistSettings({ favoriteIds: exists ? cur.filter(v => v !== id) : [...cur, id] })
    showToast(exists ? '已取消收藏' : '已加入收藏 ♥')
  }, [persistSettings, savedSettingsRef])

  const saveCustomTitle = useCallback((id, nextAlias) => {
    if (!id) return
    const prevMap = savedSettingsRef.current.customTitles && typeof savedSettingsRef.current.customTitles === 'object' ? { ...savedSettingsRef.current.customTitles } : {}
    const clean = String(nextAlias || '').trim()
    if (clean) prevMap[id] = clean
    else delete prevMap[id]
    persistSettings({ customTitles: prevMap })
    setDetailItem(prev => {
      if (!prev || prev.id !== id) return prev
      const baseOrig = prev.originalTitle || prev.title
      return clean ? { ...prev, originalTitle: baseOrig, title: clean } : { ...prev, originalTitle: undefined, title: baseOrig }
    })
    showToast(clean ? `已更新备注名：${clean}` : '已恢复原始壁纸名称')
  }, [persistSettings, savedSettingsRef])

  const toggleHiddenWallpaper = useCallback(itemOrIds => {
    const ids = Array.isArray(itemOrIds) ? itemOrIds : [itemOrIds?.id].filter(Boolean)
    if (!ids.length) return
    const cur = Array.isArray(savedSettingsRef.current.hiddenIds) ? savedSettingsRef.current.hiddenIds : []
    const curSet = new Set(cur)
    const allHidden = ids.every(id => curSet.has(id))
    const next = allHidden ? cur.filter(id => !ids.includes(id)) : [...new Set([...cur, ...ids])]
    persistSettings({ hiddenIds: next })
    setSelectedIds(prev => prev.filter(id => !ids.includes(id)))
    showToast(allHidden ? `已恢复显示 ${ids.length} 项壁纸` : `已隐藏 ${ids.length} 项壁纸（可在「筛选与排序」中随时找回）`)
  }, [persistSettings, savedSettingsRef])

  const openWorkshopHealth = useCallback((checkOnline = true) => {
    setHealthState({
      open: true,
      loading: isNative,
      error: '',
      report: isNative ? null : {
        acfFound: true,
        zombies: [
          { workshopId: '2891002311', title: '旧版测试动态壁纸（已退订残留）', directory: 'C:\\Steam\\431960\\2891002311', sizeBytes: 186_400_000, reason: '已在 Steam 退订，但本地工坊目录未被自动清理' },
        ],
        zombieTotalBytes: 186_400_000,
        delisted: [
          { id: 'demo-1', workshopId: '1000000001', title: '极光海岸 4K 动态壁纸', directory: 'C:\\Steam\\431960\\1000000001', sizeBytes: 45_200_000, isArchived: false, reason: '作者已从 Steam 创意工坊删除，本地为绝版副本' },
        ],
        onlineChecked: true,
        onlineNote: '浏览器预览模式示例体检报告',
      },
    })
    if (isNative) sendNativeMessage('wallpapers.health.scan', { checkOnline })
  }, [isNative, sendNativeMessage, setHealthState])

  const handleHoverCard = useCallback(it => {
    hoveredItemRef.current = it
    if (!it) return
    if (it.type === 'video') {
      if (it.mediaUrl) prewarmDetailVideo(it.mediaUrl, it.previewUrl, it.id)
    } else if (it.mediaUrl) {
      preloadImageUrl(it.mediaUrl, `${it.id}:${it.mediaUrl}`, true)
    }
  }, [])

  const handleOpenContextMenu = useCallback((item, x, y) => setContextMenu({ item, x, y }), [])
  const openDetails = useCallback((item, rect = null) => {
    const resolved = (item?.id && displayWallpapersRef.current.find(w => w.id === item.id)) || item
    if (resolved?.type === 'video') pauseGlobalAudio()
    setDetailOriginRect(rect)
    setDetailItem(resolved)
  }, [])
  const closeDetails = useCallback(() => { setDetailItem(null); setDetailOriginRect(null) }, [])

  const toggleSelection = useCallback((id, modifiers = {}) => {
    if (!id) return
    if (modifiers?.shiftKey && lastSelectedIdRef.current) {
      const list = filteredRef.current, s = list.findIndex(it => it.id === lastSelectedIdRef.current), e = list.findIndex(it => it.id === id)
      if (s >= 0 && e >= 0) {
        const range = list.slice(Math.min(s, e), Math.max(s, e) + 1).map(it => it.id)
        setSelectedIds(prev => [...new Set([...prev, ...range])])
        lastSelectedIdRef.current = id
        return
      }
    }
    lastSelectedIdRef.current = id
    setSelectedIds(prev => (prev.includes(id) ? prev.filter(v => v !== id) : [...prev, id]))
  }, [])

  const openLayerStudio = useCallback(item => {
    if (!isNative || !item?.id) return
    setStudioState({ open: true, loading: true, rendering: false, wallpaperId: item.id, title: item.title, baselinePreviewUrl: '', manifest: null, previewUrl: '', previewWidth: 0, previewHeight: 0, hasPixels: true })
    sendNativeMessage('wallpapers.scene-studio.open', { id: item.id })
  }, [isNative, sendNativeMessage, setStudioState])

  const closeLayerStudio = useCallback(() => { setStudioState({ open: false, loading: false, rendering: false }); if (isNative) sendNativeMessage('wallpapers.scene-studio.close', {}) }, [isNative, sendNativeMessage, setStudioState])
  const handleStudioPreviewChange = useCallback((wallpaperId, layerIndices) => { if (!isNative || !wallpaperId) return; setStudioState(p => (p.open ? { ...p, rendering: true } : p)); sendNativeMessage('wallpapers.scene-studio.preview', { id: wallpaperId, layerIndices }) }, [isNative, sendNativeMessage, setStudioState])
  const handleStudioExport = useCallback(payload => { if (isNative) sendNativeMessage('wallpapers.scene-studio.export', payload) }, [isNative, sendNativeMessage])
  const openDuplicateInspector = useCallback(() => { setDupState({ open: true, loading: isNative, error: '', result: isNative ? null : { groups: [], totalReclaimableBytes: 0, scannedCount: 0 } }); if (isNative) sendNativeMessage('wallpapers.duplicates.scan', {}) }, [isNative, sendNativeMessage, setDupState])
  const handleCaptureVideoFrame = useCallback((videoEl, item) => { try { setFrameCaptureState({ capture: captureVideoFrameToPng(videoEl), heading: `${item?.title || '视频'} · 截帧`, suggestedName: item?.title || 'wallpull-frame' }) } catch (err) { showToast(err?.message || '截取当前视频帧失败') } }, [])
  const handlePngAction = useCallback((mode, dataUrl, stem) => { if (isNative && dataUrl) sendNativeMessage('media.png-action.request', { mode, dataUrl, stem }) }, [isNative, sendNativeMessage])

  const handleCropAction = useCallback((mode, rect, stem) => {
    if (!isNative || !cropState) return
    sendNativeMessage('media.crop-action.request', {
      sourceKind: cropState.sourceKind || 'dataUrl', wallpaperId: cropState.wallpaperId ?? null,
      assetIndex: cropState.assetIndex ?? null, layerIndices: cropState.layerIndices ?? null,
      trimBounds: Boolean(cropState.trimBounds), includeBackground: Boolean(cropState.includeBackground),
      dataUrl: cropState.dataUrl ?? null, rect, mode, stem,
    })
  }, [cropState, isNative, sendNativeMessage])

  const dispatchLocalSendRequest = useCallback((msgType, payload) => {
    const peers = meta.localsendStatus?.peers ?? []
    if (peers.length <= 1) sendNativeMessage(msgType, { ...payload, peerFingerprint: peers[0]?.fingerprint ?? null })
    else setPeerPickerState({ msgType, payload })
  }, [meta.localsendStatus, sendNativeMessage])

  const cancelToolboxTask = useCallback(() => { setToolboxTask({ cancelling: true }); sendNativeMessage('toolbox.task.cancel', {}) }, [sendNativeMessage])

  const detailIndex = useMemo(() => (detailItem ? filteredWallpapers.findIndex(it => it.id === detailItem.id) : -1), [detailItem, filteredWallpapers])
  const quickLookIndex = useMemo(() => (quickLookItem ? filteredWallpapers.findIndex(it => it.id === quickLookItem.id) : -1), [quickLookItem, filteredWallpapers])
  const selectedSet = useMemo(() => new Set(selectedIds), [selectedIds])
  const selectedTotalBytes = useMemo(
    () => (selectedIds.length ? sumDistinctWorkshopBytes(wallpapers.filter(it => selectedSet.has(it.id))) : 0),
    [selectedIds.length, selectedSet, wallpapers],
  )

  const allFilteredSelected = useMemo(() => filteredWallpapers.length > 0 && filteredWallpapers.every(it => selectedSet.has(it.id)), [filteredWallpapers, selectedSet])
  const allSelectedFavorited = useMemo(() => selectedIds.length > 0 && selectedIds.every(id => favoriteSet.has(id)), [favoriteSet, selectedIds])

  const requestDeleteItems = useCallback(target => {
    if (!target) return
    if (Array.isArray(target)) { if (target.length) setDeleteTargets(target); return }
    if (selectedSet.has(target.id) && selectedIds.length > 1) {
      const picked = displayWallpapers.filter(w => selectedSet.has(w.id))
      if (picked.length) { setDeleteTargets(picked); return }
    }
    const resolved = (target.id && displayWallpapers.find(w => w.id === target.id)) || target
    setDeleteTargets([resolved])
  }, [displayWallpapers, selectedIds.length, selectedSet])

  const confirmDeleteTargets = useCallback((alsoDeleteVault = false) => {
    if (!isNative || !deleteTargets.length) { setDeleteTargets([]); return }
    const ids = deleteTargets.map(it => it.id)
    setDeleteTargets([])
    sendNativeMessage('wallpapers.recycle-workshop.request', { ids, alsoDeleteVault: Boolean(alsoDeleteVault) })
  }, [deleteTargets, isNative, sendNativeMessage])

  const activeFilterCount = (sortBy !== 'default' ? 1 : 0) + (specFilter !== 'all' ? 1 : 0) + (ratingFilter !== 'all' ? 1 : 0) + (colorFilter ? 1 : 0)
  const activeColorBucket = colorFilter ? COLOR_BUCKETS.find(b => b.value === colorFilter) ?? null : null
  const isSettingsDirty = useMemo(() => Object.keys(DEFAULT_SETTINGS).some(k => !sameValue(settings[k] ?? '', savedSettings[k] ?? '')), [savedSettings, settings])
  const isDark = settings.themeMode === 'dark'
  const sparkColor = isValidHexColor(settings.sparkColor) ? settings.sparkColor : DEFAULT_SETTINGS.sparkColor
  const sparkSize = Math.max(0, Number(settings.sparkSizePercent) || 0)
  const toasterRaised = Boolean(page === 'library' && !anyModalOpen)

  const handleAnimatedThemeSwitch = useCallback((nextMode, triggerElement = null, nextSparkHex = undefined) => {
    if (nextMode === 'keep' && nextSparkHex && !isThemeRippleActive()) {
      const liveDark = typeof document !== 'undefined' && document.documentElement.hasAttribute('data-theme')
        ? document.documentElement.getAttribute('data-theme') === 'wallpaper-vault-dark'
        : isDark
      applyAccentCssVars(document.documentElement, liveDark, nextSparkHex)
      scheduleSettingsPatch({ sparkColor: nextSparkHex })
      return
    }
    runAnimatedThemeToggle({
      triggerElement, nextThemeMode: nextMode || 'toggle', nextSparkColor: nextSparkHex,
      currentThemeMode: isDark ? 'dark' : 'light', sparkColor,
      onPreview: (mode, hex) => setSettings(p => ({ ...p, themeMode: mode, ...(hex ? { sparkColor: hex } : {}) })),
      onCommit: (mode, hex) => persistSettings({ themeMode: mode, ...(hex ? { sparkColor: hex } : {}) }),
    })
  }, [isDark, persistSettings, scheduleSettingsPatch, setSettings, sparkColor])

  useEffect(() => {
    if (isThemeRippleActive()) return
    const root = document.documentElement
    root.setAttribute('data-theme', isDark ? 'wallpaper-vault-dark' : 'wallpaper-vault')
    root.classList.toggle('dark', isDark)
    applyAccentCssVars(root, isDark, sparkColor)
  }, [isDark, sparkColor])

  useEffect(() => {
    document.documentElement.dataset.wpModalOpen = anyModalOpen ? '1' : '0'
    return () => { document.documentElement.dataset.wpModalOpen = '0' }
  }, [anyModalOpen])

  const galleryVariants = {
    enter: dir => (reduceMotion ? { opacity: 0 } : { opacity: 0, x: dir * 28 }),
    center: { opacity: 1, x: 0 },
    exit: dir => (reduceMotion ? { opacity: 0 } : { opacity: 0, x: -dir * 28, pointerEvents: 'none' }),
  }

  return (
    <MotionConfig reducedMotion="user">
      <ClickSpark sparkColor={sparkColor} sizePercent={sparkSize}>
        <TargetCursor
          targetSelector={CURSOR_TARGETS}
          cursorColor={isDark ? '#f8fafc' : '#18181b'}
          haloColor={isDark ? 'rgba(0, 0, 0, 0.72)' : 'rgba(255, 255, 255, 0.9)'}
          hoverDuration={0.14}
          size={30}
          cornerSize={10}
          thickness={2.5}
          padding={5}
          matchRadius
        />
        <WallpaperLensOverlay />
        <div className="app-shell flex h-full flex-col bg-base-100 text-base-content">
          <header className={`navbar relative ${anyModalOpen ? 'z-30' : 'z-49'} flex h-12 min-h-12 shrink-0 items-center justify-between gap-2 border-b border-transparent pl-8 pr-40`}>
            <div className="navbar-start shrink-0">
              <div className="brand-wordmark" role="img" aria-label="WallPull">
                <TechText text="WallPull" fontFamily={APP_FONT_FAMILY} fontWeight={700} fontSize={22} letterSpacing={-0.03} color="currentColor" accentColor={sparkColor} align="left" specks={8} selection sweep clickKick paused={anyModalOpen} style={{ width: '100%', height: '100%' }} />
              </div>
            </div>
            <FloatingActivityIsland
              toolboxOpen={toolboxOpen}
              upscaleOpen={Boolean(upscaleTarget)}
              sceneRecordOpen={Boolean(sceneRecordTarget)}
              modalCovered={anyModalOpen}
              onReopenTask={(...args) => { setQuickLookItem(null); reopenBackgroundTask(...args) }}
              onOpenCompleted={(...args) => { setQuickLookItem(null); openCompletedBackgroundTask(...args) }}
              onDismissCompleted={() => { clearCompletedTask(); dismissToastsByActionKind('open-upscale-result'); dismissToastsByActionKind('open-scene-record-result') }}
              onCancelToolbox={cancelToolboxTask}
            />
            <div className="navbar-end min-w-0 gap-1.5">
              <button
                type="button"
                className={`btn btn-sm ${localImportState.open ? 'bg-primary/14 text-primary-ink' : 'btn-ghost'}`}
                aria-expanded={localImportState.open}
                onClick={() => setLocalImportState(prev => ({ ...prev, open: !prev.open, error: '' }))}
              >
                <UploadSimple size={15} weight={localImportState.open ? 'fill' : 'bold'} />导入
              </button>
              <button
                type="button"
                className={`btn btn-sm ${toolboxOpen ? 'bg-primary/14 text-primary-ink' : 'btn-ghost'}`}
                aria-expanded={toolboxOpen}
                onClick={() => setToolboxOpen(p => !p)}
              >
                <Toolbox size={15} weight={toolboxOpen ? 'fill' : 'bold'} />工具箱
              </button>
              <span className="tooltip tooltip-bottom inline-flex items-center" data-tip={isDark ? '切换到浅色模式' : '切换到暗色模式'}>
                <button
                  type="button"
                  data-wp-ripple-trigger="true"
                  data-wp-theme-toggle-btn="true"
                  className="btn btn-ghost btn-sm h-8 w-8 min-w-0 rounded-full px-0"
                  aria-label={isDark ? '切换到浅色模式' : '切换到暗色模式'}
                  onPointerDown={e => { if (e.button === 0) { e.preventDefault(); handleAnimatedThemeSwitch('toggle', e.currentTarget) } }}
                  onClick={e => { if (e.detail === 0) handleAnimatedThemeSwitch('toggle', e.currentTarget) }}
                >
                  <ThemeToggleIcon size={16} />
                </button>
              </span>
              <span className="tooltip tooltip-bottom inline-flex items-center" data-tip={page === 'settings' ? '返回壁纸库' : '打开设置'}>
                <button
                  type="button"
                  className={`group btn btn-sm h-8 w-8 min-w-0 rounded-full px-0 ${page === 'settings' ? 'bg-primary/14 text-primary-ink' : 'btn-ghost'}`}
                  aria-label="打开设置" aria-expanded={page === 'settings'}
                  onClick={() => { flushThemeRippleSession(); if (page === 'settings') closeSettings(); else setPage('settings') }}
                >
                  <span className={`inline-flex transition-transform duration-300 ease-out ${page === 'settings' ? 'rotate-45' : 'group-hover:rotate-45'}`}>
                    <GearSix size={16} weight={page === 'settings' ? 'fill' : 'bold'} />
                  </span>
                </button>
              </span>
              <button
                className="group btn btn-ghost btn-sm gap-1.5"
                type="button"
                onClick={() => requestScan(true)}
                disabled={loading}
              >
                {loading ? (
                  <span className="loading loading-spinner loading-xs" />
                ) : (
                  <span className="inline-flex transition-transform duration-300 ease-out group-hover:rotate-180">
                    <ArrowsClockwise size={14} weight="bold" />
                  </span>
                )}
                重新扫描
              </button>
            </div>
            {isNative && meta.customCaptionButtons ? <WindowCaptionButtons isMaximized={meta.isMaximized} sendNativeMessage={sendNativeMessage} /> : null}
          </header>

          <div className="relative flex min-h-0 flex-1 overflow-hidden">
            <main className="library-main relative mx-auto flex min-h-0 w-full max-w-[1600px] flex-1 flex-col gap-6 px-8 py-6">
              <section className="library-heading flex shrink-0 items-end justify-between gap-6">
                <div>
                  <h1 className="wp-shiny-text inline-block text-2xl font-semibold">本机壁纸</h1>
                  <LibraryStatusBadges loading={loading} isDark={isDark} sparkColor={sparkColor} />
                </div>
                <div className="library-controls flex flex-wrap items-center justify-end gap-2.5">
                  <BlurDistanceTabs items={TYPE_FILTERS} value={filter} onChange={mediaFilter => updateFilterPreferences({ mediaFilter })} ariaLabel="壁纸类型" />
                  <SeekSearch ref={searchInputRef} value={query} onChange={setQuery} paused={anyModalOpen} placeholder="搜索标题或 ID (Ctrl+F)" ariaLabel="搜索壁纸" />
                  {activeColorBucket ? (
                    <button type="button" aria-label={`清除主色调筛选：${activeColorBucket.label}`} onClick={() => updateFilterPreferences({ colorFilter: null })} className="inline-flex h-[34px] items-center gap-1.5 rounded-full border border-base-300/80 bg-base-200/75 px-2.5 text-xs font-medium text-base-content/85 transition-colors hover:bg-base-200">
                      <span className="h-2.5 w-2.5 shrink-0 rounded-full ring-1 ring-black/15" style={{ backgroundColor: activeColorBucket.swatch }} />
                      <span>{activeColorBucket.label}</span><X size={12} weight="bold" className="text-base-content/68" />
                    </button>
                  ) : null}
                  <div ref={filterPopoverRef} className="relative">
                    <button
                      type="button" aria-expanded={filterPopoverOpen}
                      onClick={() => setFilterPopoverOpen(p => !p)}
                      className={`btn btn-sm h-[34px] min-h-[34px] gap-1.5 ${activeFilterCount > 0 ? 'bg-primary/12 text-primary-ink border border-primary/28 pr-2.5 pl-3' : filterPopoverOpen ? 'bg-base-100 text-primary-ink border border-primary/35 shadow-xs' : 'btn-ghost'}`}
                    >
                      <span className={`inline-flex transition-transform duration-200 ease-out ${filterPopoverOpen ? 'rotate-90' : ''}`}>
                        <FadersHorizontal size={15} weight="bold" />
                      </span>
                      <span>筛选与排序</span>
                      {activeFilterCount > 0 ? (
                        <span className="inline-flex h-[18px] min-w-[18px] items-center justify-center rounded-full bg-primary px-1 text-[11px] font-bold text-primary-content tabular-nums" style={{ lineHeight: 1 }}>
                          <span className="block" style={{ lineHeight: 1, transform: 'translateY(1px)', textBoxTrim: 'trim-both', textBoxEdge: 'cap alphabetic' }}>{activeFilterCount}</span>
                        </span>
                      ) : null}
                    </button>
                    {mountedFilterPopover ? (
                      <FilterPopover
                        open={filterPopoverOpen} galleryCardLayout={galleryCardLayout} sortBy={sortBy} specFilter={specFilter} ratingFilter={ratingFilter} colorFilter={colorFilter}
                        hiddenCount={hiddenCount} showHiddenOnly={showHiddenOnly} onToggleShowHidden={() => { setShowHiddenOnly(p => !p); setFilterPopoverOpen(false) }}
                        activeFilterCount={activeFilterCount} hasActiveFilter={activeFilterCount > 0} colorCounts={colorCounts} sparkColor={sparkColor}
                        onChangeCardLayout={updateGalleryCardLayout} onUpdateFilters={updateFilterPreferences}
                        onResetFilters={() => updateFilterPreferences({ sortBy: 'default', specFilter: 'all', ratingFilter: 'all', colorFilter: null })}
                        onClose={() => setFilterPopoverOpen(false)}
                      />
                    ) : null}
                  </div>
                </div>
              </section>

              {showHiddenOnly ? (
                <div className="flex shrink-0 items-center justify-between gap-3 rounded-xl border border-primary/25 bg-primary/8 px-4 py-2 text-xs">
                  <span className="inline-flex items-center gap-2 font-medium text-primary-ink">
                    <EyeSlash size={15} weight="bold" />正在查看已隐藏壁纸（共 {hiddenCount} 项）· 右键卡片可恢复显示
                  </span>
                  <button type="button" onClick={() => setShowHiddenOnly(false)} className="btn btn-xs btn-primary rounded-full px-3">
                    <Eye size={12} weight="bold" />返回壁纸库
                  </button>
                </div>
              ) : null}

              {errorMessage ? (
                <div role="alert" className="flex shrink-0 items-center justify-between gap-4 rounded-xl border border-error/25 bg-error/8 px-4 py-3 text-sm text-error">
                  <div className="flex items-center gap-2"><WarningCircle size={18} weight="fill" /><span>{errorMessage}</span></div>
                  <div className="flex items-center gap-2">
                    <button type="button" className="btn btn-sm btn-primary" onClick={() => requestScan(true)}>重试扫描</button>
                    <button type="button" className="btn btn-sm btn-ghost" onClick={() => setErrorMessage(null)}>忽略</button>
                  </div>
                </div>
              ) : null}

              <section ref={stageSectionRef} className="flex min-h-0 flex-1 flex-col">
                <div className="relative flex min-h-0 flex-1 flex-col">
                  <AnimatePresence mode="popLayout" initial={false} custom={filterTransitionDir}>
                    {visibleWallpapers.length || loading ? (
                      <motion.div key="gallery-grid" custom={filterTransitionDir} className="flex min-h-0 flex-1 flex-col" variants={galleryVariants} initial="enter" animate="center" exit="exit" transition={{ duration: 0.28, ease: [0.22, 1, 0.36, 1] }}>
                        <WallpaperGalleryGrid
                          items={visibleWallpapers} mode={settings.cardMode} dragMode={settings.cardDragMode || 'spline'} layoutMode={galleryCardLayout}
                          transitionDir={filterTransitionDir} projectPreview={projectPreview} livePreviewEnabled={isNative} ffmpegAvailable={Boolean(meta.ffmpegStatus?.available)}
                          liveSceneMode={settings.gallery2dPreviewMode || 'all'}
                          cardSize={gridLayout.cardSize} cardHeight={gridLayout.cardHeight} columnGap={gridLayout.columnGap} gridColumns={effectiveColumns}
                          selectionBorderMode={settings.selectionBorderMode} badgeScheme={settings.showArchivedBadge ? 'C' : 'B'} showSize={sortBy === 'size'} showSubscribedDate={sortBy === 'subscribed-asc' || sortBy === 'subscribed-desc'}
                          favoriteIds={favoriteIds} onToggleFavorite={toggleFavorite} onContextMenuItem={handleOpenContextMenu}
                          selectedIds={selectedIds} onToggleSelect={toggleSelection} onSelect={openDetails} onHoverItem={handleHoverCard}
                          skeletonCount={loading && wallpapers.length === 0 ? pageSize : 0} paused={Boolean(meta.windowHidden)}
                        />
                      </motion.div>
                    ) : (
                      <motion.div key="gallery-empty" custom={filterTransitionDir} className="flex min-h-0 flex-1 flex-col" variants={galleryVariants} initial="enter" animate="center" exit="exit" transition={{ duration: 0.22, ease: [0.22, 1, 0.36, 1] }}>
                        <EmptyGalleryPixelStage
                          variant={wallpapers.length > 0 || matchedSkippedEntry ? 'no-match' : 'empty-library'}
                          displayText={String(settings.localsendAlias || meta.localsendStatus?.alias || 'WallPull PC').trim() || 'WallPull PC'}
                          isDark={isDark} accentColor={sparkColor} matchedSkippedEntry={matchedSkippedEntry}
                          onOpenSkippedFolder={e => { if (e) sendNativeMessage('wallpapers.open-workshop-dir.request', { workshopId: e.workshopId, path: e.workshopDirectory || '' }) }}
                          onResetFilters={() => { setQuery(''); updateFilterPreferences({ mediaFilter: 'all', specFilter: 'all', ratingFilter: 'all', colorFilter: null }) }}
                          onOpenSettings={() => setPage('settings')} onRequestScan={() => requestScan(true)}
                        />
                      </motion.div>
                    )}
                  </AnimatePresence>
                </div>

                <div className="wp-library-footer flex min-h-12 shrink-0 flex-wrap items-center justify-between gap-x-3 gap-y-2 border-t border-base-300/60 pt-3">
                  <div className="wp-footer-lead min-w-0 flex-1">
                    <AnimatePresence mode="wait" initial={false}>
                      {selectedIds.length > 0 ? (
                        <motion.div
                          key="selection-dock"
                          className="wp-selection-dock"
                          role="toolbar"
                          aria-label="已选择壁纸操作"
                          initial={reduceMotion ? { opacity: 0 } : { opacity: 0, y: 6, scale: 0.985 }}
                          animate={{ opacity: 1, y: 0, scale: 1 }}
                          exit={reduceMotion ? { opacity: 0 } : { opacity: 0, y: 5, scale: 0.985 }}
                          transition={reduceMotion ? { duration: 0.08 } : { duration: 0.16, ease: [0.22, 1, 0.36, 1] }}
                        >
                          <div className="flex shrink-0 items-center gap-1.5 pl-1.5 pr-0.5">
                            <CheckSquare size={15} weight="fill" className="shrink-0 text-primary-ink" />
                            <span className="text-[13px] font-medium whitespace-nowrap tabular-nums">已选 <strong className="font-semibold text-primary-ink">{selectedIds.length}</strong> 项</span>
                            <span className="wp-sel-bytes text-xs text-base-content/65 tabular-nums whitespace-nowrap">· {formatBytes(selectedTotalBytes)}</span>
                          </div>
                          <span className="h-3.5 w-px shrink-0 bg-base-300/90" aria-hidden="true" />
                          <div className="flex flex-wrap items-center gap-1">
                            <button
                              type="button"
                              className="btn btn-xs btn-ghost h-7 rounded-full px-2.5 text-xs font-medium"
                              onClick={() => setSelectedIds(allFilteredSelected ? [] : [...new Set([...selectedIds, ...filteredWallpapers.map(it => it.id)])])}
                            >
                              <span className="wp-sel-full-text">{allFilteredSelected ? '全不选' : `全选当前 (${filteredWallpapers.length})`}</span>
                              <span className="wp-sel-short-text">{allFilteredSelected ? '全不选' : `全选(${filteredWallpapers.length})`}</span>
                            </button>
                            <span className="wp-sel-tip tooltip tooltip-top inline-flex" data-tip={allSelectedFavorited ? '取消收藏' : '批量收藏'}>
                              <button
                                type="button"
                                aria-label={allSelectedFavorited ? '取消收藏' : '批量收藏'}
                                className="wp-sel-icon-btn btn btn-xs btn-ghost h-7 gap-1 rounded-full px-2.5 text-xs font-medium"
                                onClick={() => {
                                  const cur = Array.isArray(savedSettingsRef.current.favoriteIds) ? savedSettingsRef.current.favoriteIds : []
                                  const rem = new Set(selectedIds)
                                  persistSettings({ favoriteIds: allSelectedFavorited ? cur.filter(id => !rem.has(id)) : [...new Set([...cur, ...selectedIds])] })
                                  showToast(allSelectedFavorited ? `已取消收藏 ${selectedIds.length} 项` : `已批量收藏 ${selectedIds.length} 项 ♥`)
                                }}
                              >
                                <Heart size={13.5} weight={allSelectedFavorited ? 'fill' : 'bold'} className={allSelectedFavorited ? 'text-rose-500' : ''} />
                                <span className="wp-sel-label">{allSelectedFavorited ? '取消收藏' : '批量收藏'}</span>
                              </button>
                            </span>
                            <span className="wp-sel-tip tooltip tooltip-top inline-flex" data-tip="另存到指定目录">
                              <button
                                type="button"
                                aria-label="另存到指定目录"
                                className="wp-sel-icon-btn btn btn-xs btn-ghost h-7 gap-1 rounded-full px-2.5 text-xs font-medium"
                                disabled={!isNative}
                                onClick={() => sendNativeMessage('wallpapers.export-as.request', { ids: selectedIds })}
                              >
                                <FolderOpen size={13.5} weight="bold" />
                                <span className="wp-sel-label">另存到…</span>
                              </button>
                            </span>
                            <span className="wp-sel-tip tooltip tooltip-top inline-flex" data-tip="删除所选壁纸">
                              <button
                                type="button"
                                aria-label="删除所选壁纸"
                                className="wp-sel-icon-btn btn btn-xs btn-ghost h-7 gap-1 rounded-full px-2.5 text-xs font-medium text-error hover:bg-error/10"
                                disabled={!isNative}
                                onClick={() => { const picked = displayWallpapers.filter(w => selectedSet.has(w.id)); if (picked.length) setDeleteTargets(picked) }}
                              >
                                <Trash size={13.5} weight="bold" />
                                <span className="wp-sel-label">删除</span>
                              </button>
                            </span>
                            <span className="wp-sel-tip tooltip tooltip-top inline-flex" data-tip="发送到 iPad">
                              <button
                                type="button"
                                aria-label="发送到 iPad"
                                className="wp-sel-icon-btn btn btn-xs btn-ghost h-7 gap-1 rounded-full px-2.5 text-xs font-medium text-primary-ink hover:bg-primary/10"
                                disabled={!isNative}
                                onClick={() => dispatchLocalSendRequest('localsend.send.request', { ids: selectedIds, targetMode: 'vault' })}
                              >
                                <PaperPlaneTilt size={13.5} weight="bold" />
                                <span className="wp-sel-label">发到 iPad</span>
                              </button>
                            </span>
                            <button
                              type="button"
                              className="btn btn-xs btn-primary h-7 gap-1 rounded-full px-3 text-xs font-semibold"
                              disabled={!isNative}
                              onClick={() => sendNativeMessage('wallpapers.export.request', { ids: selectedIds })}
                            >
                              <DownloadSimple size={13.5} weight="bold" />
                              <span>导出<span className="wp-sel-cta-suffix">全部</span></span>
                            </button>
                            <span className="tooltip tooltip-top inline-flex" data-tip="取消选择 (Esc)">
                              <button
                                type="button"
                                className="btn btn-xs btn-ghost h-7 w-7 min-w-0 rounded-full p-0"
                                aria-label="取消选择"
                                onClick={() => setSelectedIds([])}
                              >
                                <X size={13.5} weight="bold" />
                              </button>
                            </span>
                          </div>
                        </motion.div>
                      ) : (
                        <motion.span
                          key="total-count"
                          initial={reduceMotion ? { opacity: 0 } : { opacity: 0, y: -4 }}
                          animate={{ opacity: 1, y: 0 }}
                          exit={reduceMotion ? { opacity: 0 } : { opacity: 0, y: -4 }}
                          transition={{ duration: reduceMotion ? 0.06 : 0.12, ease: [0.22, 1, 0.36, 1] }}
                          className="inline-flex h-9 items-center text-sm text-base-content/68 tabular-nums"
                        >
                          共 {filteredWallpapers.length} 项
                        </motion.span>
                      )}
                    </AnimatePresence>
                  </div>
                  <div className="ml-auto shrink-0">
                    <AnimatedPagination
                      items={paginationItems}
                      currentPage={safePage}
                      pageCount={pageCount}
                      onStep={stepPage}
                      onPrefetchPage={prefetchPage}
                      onSelect={entry => { setFilterTransitionDir(entry > safePage ? 1 : -1); setCurrentPage(entry) }}
                    />
                  </div>
                </div>
              </section>
            </main>

            {mountedSettings ? (
              <SettingsPage
                visible={page === 'settings'} onClose={closeSettings}
                settings={settings} savedSettings={savedSettings} setSettings={setSettings} isDark={isDark} isDirty={isSettingsDirty}
                cacheSizeBytes={meta.cacheSizeBytes} defaultCacheDirectory={meta.defaultCacheDirectory}
                detectedWorkshopRoots={meta.detectedWorkshopRoots} cpuInfo={meta.cpuInfo} gpuAdapters={meta.gpuAdapters}
                activeHardwareAccelerationMode={meta.activeHardwareAccelerationMode}
                sparkColor={sparkColor} sparkSize={sparkSize} sparkSizeText={sparkSizeText} setSparkSizeText={setSparkSizeText}
                isNative={isNative} appVersion={meta.appVersion} checkingUpdate={checkingUpdate} localsendStatus={meta.localsendStatus}
                onRefreshLocalsend={() => sendNativeMessage('localsend.scan.request', {})}
                onRotatePin={() => sendNativeMessage('localsend.rotate-pin.request', {})}
                onUnpairAll={() => sendNativeMessage('localsend.unpair-all.request', {})}
                onCheckUpdate={checkLatestUpdate} onOpenExternalUrl={openExternalUrl}
                sendNativeMessage={sendNativeMessage} persistSettings={persistSettings}
                onSwitchThemeMode={handleAnimatedThemeSwitch} ffmpegStatus={meta.ffmpegStatus}
                bossKeyStatus={meta.bossKeyStatus}
              />
            ) : null}
          </div>

          {mountedDetail ? (
            <WallpaperDetailDialog
              item={detailItem} originRect={detailOriginRect} isDark={isDark} projectPreview={projectPreview}
              getScenePoster={getCachedScenePosterUrl}
              isFavorited={detailItem ? favoriteSet.has(detailItem.id) : false}
              hasPrev={detailIndex > 0} hasNext={detailIndex >= 0 && detailIndex < filteredWallpapers.length - 1}
              prevItem={detailIndex > 0 ? filteredWallpapers[detailIndex - 1] : null}
              nextItem={detailIndex >= 0 && detailIndex < filteredWallpapers.length - 1 ? filteredWallpapers[detailIndex + 1] : null}
              prev2Item={detailIndex > 1 ? filteredWallpapers[detailIndex - 2] : null}
              next2Item={detailIndex >= 0 && detailIndex < filteredWallpapers.length - 2 ? filteredWallpapers[detailIndex + 2] : null}
              wePropertiesState={wePropertiesState}
              onPrev={() => { if (detailIndex > 0) setDetailItem(filteredWallpapers[detailIndex - 1]) }}
              onNext={() => { if (detailIndex >= 0 && detailIndex < filteredWallpapers.length - 1) setDetailItem(filteredWallpapers[detailIndex + 1]) }}
              onToggleFavorite={toggleFavorite} isNative={isNative} sendNativeMessage={sendNativeMessage}
              onSendToTablet={(item, assetIndex) => dispatchLocalSendRequest('localsend.send.request', { ids: [item.id], assetIndex, targetMode: 'vault' })}
              onPushClipboardToTablet={(item, assetIndex) => dispatchLocalSendRequest('localsend.send.request', { ids: [item.id], assetIndex, targetMode: 'clipboard' })}
              onOpenLayerStudio={item => { setDetailItem(null); setDetailOriginRect(null); openLayerStudio(item) }}
              onRecordScene={openSceneRecordModal}
              onOpenUpscale={openUpscaleModal}
              onRename={item => setRenameTarget(item)}
              onCaptureFrame={handleCaptureVideoFrame} onOpenCrop={setCropState} onDelete={item => setDeleteTargets([item])} onClose={closeDetails}
              overlayPaused={Boolean(meta.windowHidden || upscaleTarget || sceneRecordTarget || frameCaptureState || cropState || deleteTargets.length || renameTarget || peerPickerState || pairingPromptState)}
            />
          ) : null}
          {mountedContextMenu ? (
            <CardContextMenu
              state={contextMenu} isSelected={contextMenu?.item ? selectedSet.has(contextMenu.item.id) : false}
              selectedCount={selectedIds.length} isFavorited={contextMenu?.item ? favoriteSet.has(contextMenu.item.id) : false}
              isHidden={contextMenu?.item ? hiddenSet.has(contextMenu.item.id) : false}
              isNative={isNative} onClose={() => setContextMenu(null)} onToggleSelect={toggleSelection}
              onToggleFavorite={toggleFavorite} onOpenLayerStudio={openLayerStudio}
              onRecordScene={openSceneRecordModal}
              onOpenUpscale={item => openUpscaleModal({ item, assetIndex: null, src: item.originalType === 'scene' ? (item.previewUrl || item.mediaUrl) : (item.mediaUrl || item.previewUrl) })}
              onRename={item => setRenameTarget(item)}
              onToggleHidden={item => toggleHiddenWallpaper(item)}
              onCopy={item => sendNativeMessage('wallpapers.copy.request', { id: item.id })}
              onSetDesktop={item => sendNativeMessage('wallpapers.set-desktop.request', { id: item.id })}
              onSendToTablet={item => dispatchLocalSendRequest('localsend.send.request', { ids: selectedSet.has(item.id) && selectedIds.length > 1 ? selectedIds : [item.id], targetMode: 'vault' })}
              onPushClipboardToTablet={item => dispatchLocalSendRequest('localsend.send.request', { ids: [item.id], targetMode: 'clipboard' })}
              onExport={item => sendNativeMessage('wallpapers.export.request', { ids: [item.id] })}
              onOpenFolder={item => sendNativeMessage('wallpapers.open-folder.request', { id: item.id })}
              onOpenWorkshop={item => sendNativeMessage('wallpapers.open-workshop.request', { id: item.id })}
              onDelete={requestDeleteItems}
            />
          ) : null}
          <LazyDialog mounted={mountedDelete}>
            <DeleteConfirmDialog items={deleteTargets} isNative={isNative} onOpenWorkshop={item => sendNativeMessage('wallpapers.open-workshop.request', { id: item.id })} onConfirm={confirmDeleteTargets} onCancel={() => setDeleteTargets([])} />
          </LazyDialog>
          <LazyDialog mounted={mountedStudio}>
            <SceneLayerStudioDialog open={studioState.open} state={studioState} isNative={isNative} onPreviewChange={handleStudioPreviewChange} onExport={handleStudioExport} onOpenCrop={setCropState} onSendToTablet={req => dispatchLocalSendRequest('localsend.send-studio.request', req)} onClose={closeLayerStudio} />
          </LazyDialog>
          <LazyDialog mounted={mountedDup}>
            <DuplicateInspectorDialog
              open={dupState.open} loading={dupState.loading} result={dupState.result} error={dupState.error} isNative={isNative}
              onRescan={() => { setDupState(p => ({ ...p, loading: true, error: '' })); if (isNative) sendNativeMessage('wallpapers.duplicates.scan', {}) }}
              onPreview={item => { setDupState(p => ({ ...p, open: false })); openDetails(item, null) }}
              onOpenWorkshop={item => sendNativeMessage('wallpapers.open-workshop.request', { id: item.id })}
              onRecycleIds={ids => {
                if (!isNative || !ids?.length) return
                const idSet = new Set(ids)
                const picked = displayWallpapers.filter(w => idSet.has(w.id))
                setDupState({ open: false, loading: false, result: null, error: '' })
                if (picked.some(w => w.isVaultOnly || w.isArchivedOffline)) {
                  setDeleteTargets(picked)
                } else {
                  sendNativeMessage('wallpapers.recycle-workshop.request', { ids })
                }
              }}
              onClose={() => setDupState(p => ({ ...p, open: false }))}
            />
          </LazyDialog>
          <LazyDialog mounted={mountedLocalImport}>
            <LocalImportDialog
              open={localImportState.open}
              isNative={isNative}
              importState={localImportState}
              onPickNative={() => sendNativeMessage('wallpapers.import-local.pick', {})}
              onDropFiles={files => sendNativeMessage('wallpapers.import-local.drop', { files })}
              onResetState={() => setLocalImportState(prev => ({ ...prev, importing: false, progress: null, items: [], error: '' }))}
              onOpenDetail={item => {
                setLocalImportState(prev => ({ ...prev, open: false, items: [], error: '' }))
                if (item) openDetails(item, null)
              }}
              onClose={() => setLocalImportState(prev => ({ ...prev, open: false, items: [], error: '' }))}
            />
          </LazyDialog>
          <LazyDialog mounted={mountedToolbox}>
            <SuperToolboxDialog
              open={toolboxOpen} onCancelTask={cancelToolboxTask} onClose={() => setToolboxOpen(false)}
              wallpapers={displayWallpapers} favoriteIds={favoriteIds} toolboxFiles={toolboxFiles} setToolboxFiles={setToolboxFiles}
              migrationStatus={meta.migrationStatus} settings={settings} persistSettings={persistSettings}
              isNative={isNative} sendNativeMessage={sendNativeMessage} onOpenDuplicates={openDuplicateInspector}
              onOpenWorkshopHealth={() => openWorkshopHealth(true)} upscalerState={upscalerState} ffmpegStatus={meta.ffmpegStatus}
            />
          </LazyDialog>
          <LazyDialog mounted={mountedHealth}>
            <WorkshopHealthDialog
              open={healthState.open} loading={healthState.loading} report={healthState.report} error={healthState.error}
              isNative={isNative}
              onRescan={online => openWorkshopHealth(online)}
              onCleanZombies={dirs => sendNativeMessage('wallpapers.health.clean-zombies', { dirs })}
              onArchiveDelisted={ids => sendNativeMessage('wallpapers.archive-offline.request', { ids })}
              onOpenFolder={dir => sendNativeMessage('shell.open-path.request', { path: dir })}
              onClose={() => setHealthState(prev => ({ ...prev, open: false }))}
            />
          </LazyDialog>
          <LazyDialog mounted={mountedSceneRecord}>
            <SceneRecordDialog
              item={sceneRecordTarget}
              runningItem={bgSceneRecordTarget}
              isNative={isNative}
              hasIpadPeer={(meta.localsendStatus?.peers ?? []).some(p => p.isWallpullIpad)}
              ffmpegStatus={meta.ffmpegStatus}
              sendNativeMessage={sendNativeMessage}
              result={sceneRecordResult}
              onStartRecord={req => {
                setBgSceneRecordTarget(sceneRecordTarget)
                sendNativeMessage('wallpapers.scene.record-video', req)
              }}
              onCancelRecord={cancelToolboxTask}
              onSwitchToRunning={() => { if (bgSceneRecordTargetRef.current) setSceneRecordTarget(bgSceneRecordTargetRef.current) }}
              onRevealOutput={path => sendNativeMessage('shell.open-path.request', { path })}
              onResetResult={() => setSceneRecordResult(null)}
              onClose={() => setSceneRecordTarget(null)}
            />
          </LazyDialog>
          <LazyDialog mounted={mountedUpscale}>
            <AiUpscaleDialog
              target={upscaleTarget}
              runningTarget={bgUpscaleTarget}
              isNative={isNative}
              upscalerState={upscalerState}
              onRefreshStatus={() => sendNativeMessage('upscaler.status.request', {})}
              onDownloadTargets={targets => sendNativeMessage('upscaler.download.request', { targets })}
              onCancelDownload={() => sendNativeMessage('upscaler.download.cancel', {})}
              onImportCustom={() => sendNativeMessage('upscaler.import-custom.request', {})}
              onOpenModelsDir={() => sendNativeMessage('upscaler.open-dir.request', {})}
              onRunUpscale={req => {
                const curTarget = upscaleTarget
                setBgUpscaleTarget(curTarget)
                setUpscalerState(prev => ({
                  ...prev,
                  runningMeta: {
                    wallpaperId: curTarget?.item?.id ?? req.id,
                    assetIndex: curTarget?.assetIndex ?? req.assetIndex ?? null,
                    title: curTarget?.item?.title || '',
                    modelName: req.modelName || '',
                    scale: req.scale,
                    isRife: Boolean(req.isRife),
                    isVideo: Boolean(req.isVideo),
                    isScene: Boolean(req.isScene),
                  },
                }))
                sendNativeMessage('upscaler.run.request', {
                  id: req.id,
                  assetIndex: req.assetIndex,
                  modelId: req.modelId,
                  scale: req.scale,
                  denoise: req.denoise,
                  sceneMode: req.sceneMode,
                })
              }}
              onCancelUpscale={cancelToolboxTask}
              onSwitchToRunning={() => { if (bgUpscaleTargetRef.current) setUpscaleTarget(bgUpscaleTargetRef.current) }}
              onSaveResult={req => sendNativeMessage('upscaler.save-result.request', req)}
              onRestoreScene={id => sendNativeMessage('upscaler.restore-scene.request', { id })}
              onClearResult={() => setUpscalerState(prev => ({ ...prev, result: null, error: '', downloadError: '', savingMode: null, appliedInPlace: false }))}
              onClearError={() => setUpscalerState(prev => (prev.error || prev.downloadError ? { ...prev, error: '', downloadError: '' } : prev))}
              onClose={() => setUpscaleTarget(null)}
            />
          </LazyDialog>
          <LazyDialog mounted={mountedUpdate}>
            <CloudUpdateDialog
              isNative={isNative}
              onStartDownload={startCloudUpdateDownload} onCancelDownload={cancelCloudUpdateDownload}
              onOpenReleasePage={openExternalUrl}
              onClose={() => {
                const cur = getCloudUpdateState()
                if (cur.downloading && isNative) {
                  sendNativeMessage('app.update.cancel.request', {})
                }
                setCloudUpdateState(prev => ({ ...prev, open: false, downloading: false, progress: null, error: '' }))
              }}
            />
          </LazyDialog>
          <LazyDialog mounted={mountedRename}>
            <RenameWallpaperDialog
              item={renameTarget}
              currentAlias={renameTarget ? (customTitles[renameTarget.id] || '') : ''}
              onSave={saveCustomTitle}
              onClose={() => setRenameTarget(null)}
            />
          </LazyDialog>
          {mountedQuickLook ? (
            <QuickLookOverlay
              item={quickLookItem}
              hasPrev={quickLookIndex > 0}
              hasNext={quickLookIndex >= 0 && quickLookIndex < filteredWallpapers.length - 1}
              prevItem={quickLookIndex > 0 ? filteredWallpapers[quickLookIndex - 1] : null}
              nextItem={quickLookIndex >= 0 && quickLookIndex < filteredWallpapers.length - 1 ? filteredWallpapers[quickLookIndex + 1] : null}
              isNative={isNative}
              paused={Boolean(meta.windowHidden || pairingPromptState)}
              projectPreview={projectPreview}
              getScenePoster={getCachedScenePosterUrl}
              onPrev={() => { if (quickLookIndex > 0) setQuickLookItem(filteredWallpapers[quickLookIndex - 1]) }}
              onNext={() => { if (quickLookIndex >= 0 && quickLookIndex < filteredWallpapers.length - 1) setQuickLookItem(filteredWallpapers[quickLookIndex + 1]) }}
              onSetDesktop={it => sendNativeMessage('wallpapers.set-desktop.request', { id: it.id })}
              onOpenDetail={it => { setQuickLookItem(null); openDetails(it, null) }}
              onClose={() => setQuickLookItem(null)}
            />
          ) : null}
          <LazyDialog mounted={mountedCapture}>
            <VideoFrameCaptureDialog
              open={Boolean(frameCaptureState)} capture={frameCaptureState?.capture || null}
              heading={frameCaptureState?.heading || '视频高清截帧'} suggestedName={frameCaptureState?.suggestedName || 'wallpull-frame'}
              isNative={isNative} onPngAction={handlePngAction}
              onOpenCrop={cap => {
                const suggestedName = frameCaptureState?.suggestedName || 'wallpull-frame'
                setFrameCaptureState(null)
                setCropState({ src: cap.dataUrl, heading: frameCaptureState?.suggestedName ? `${frameCaptureState.suggestedName} · 截帧比例裁切` : '视频截帧比例裁切', suggestedName, sourceKind: 'dataUrl', dataUrl: cap.dataUrl, nativeSize: cap.width > 0 && cap.height > 0 ? { w: cap.width, h: cap.height } : null })
              }}
              onClose={() => setFrameCaptureState(null)}
            />
          </LazyDialog>
          <LazyDialog mounted={mountedCrop}>
            <ImageCropDialog
              open={Boolean(cropState)} sourceKind={cropState?.sourceKind || 'dataUrl'} src={cropState?.src || ''}
              heading={cropState?.heading || '智能比例裁切台'} suggestedName={cropState?.suggestedName || 'wallpull-crop'}
              nativeSize={cropState?.nativeSize || null} actionDoneSeq={cropActionSeq} isNative={isNative}
              onCropAction={handleCropAction} onPngAction={handlePngAction} onClose={() => setCropState(null)}
            />
          </LazyDialog>
          <LazyDialog mounted={mountedLocalSend}>
            <LocalSendModals
              peerPickerState={peerPickerState} onClosePeerPicker={() => setPeerPickerState(null)}
              onRefreshPeers={() => sendNativeMessage('localsend.scan.request', {})}
              peers={meta.localsendStatus?.peers ?? []}
              onPickPeer={peer => { const req = peerPickerState; setPeerPickerState(null); if (req) sendNativeMessage(req.msgType, { ...req.payload, peerFingerprint: peer.fingerprint }) }}
              pairingPromptState={pairingPromptState}
              onClosePairing={() => { if (!pairingPromptState?.submitting) setPairingPromptState(null) }}
              onChangePin={(nextPin, preserveError) => setPairingPromptState(p => (p ? { ...p, pin: nextPin, error: preserveError ? p.error : '' } : null))}
              onSubmitPin={cleanPin => {
                if (!pairingPromptState || pairingPromptState.submitting) return
                if (cleanPin.length !== 4) { setPairingPromptState(p => (p ? { ...p, error: '请输入 4 位数字配对码' } : null)); return }
                setPairingPromptState(p => (p ? { ...p, submitting: true, error: '' } : null))
                sendNativeMessage('localsend.pair.request', { peerFingerprint: pairingPromptState.peerFingerprint, pin: cleanPin })
              }}
            />
          </LazyDialog>

          <StackedToaster
            isDark={isDark} offsetBottomClass={toasterRaised ? 'bottom-19' : 'bottom-6'}
            onAction={t => {
              if (t.actionKind === 'open-cloud-update') {
                dismissToast(t.id)
                setQuickLookItem(null)
                setCloudUpdateState(prev => ({ ...prev, open: true, error: '' }))
              } else if (t.actionKind === 'open-upscale-result') {
                dismissToast(t.id)
                clearCompletedTask('upscale')
                setQuickLookItem(null)
                if (bgUpscaleTargetRef.current) setUpscaleTarget(bgUpscaleTargetRef.current)
              } else if (t.actionKind === 'open-scene-record-result') {
                dismissToast(t.id)
                clearCompletedTask('scene-record')
                setQuickLookItem(null)
                if (bgSceneRecordTargetRef.current) setSceneRecordTarget(bgSceneRecordTargetRef.current)
              } else if (t.actionUrl) openExternalUrl({ url: t.actionUrl })
              else if (t.destination && isNative) sendNativeMessage('shell.open-path.request', { path: t.destination })
            }}
          />
        </div>
      </ClickSpark>
    </MotionConfig>
  )
}
