import { startTransition, useCallback, useEffect, useRef, useState } from 'react'
import { APP_INFO, DEFAULT_SETTINGS, MOCK_WALLPAPERS, createRequestId, sameValue } from '../appConfig.js'
import { resetColorCache } from '../utils/colorSniffer.js'
import { resetRevealedMedia } from '../utils/mediaRevealState.js'
import { clearSceneFrameCache } from '../utils/sceneFrameCache.js'
import {
  clearCompletedTask,
  resetToolboxTask,
  setCloudUpdateState,
  setLibraryStatus,
  setLocalsendProgress,
  setScanProgress,
  setToolboxTask,
  showToast,
} from './useActivityStore.js'

const TASK_KIND_BY_TYPE = {
  'wallpapers.slim-videos.request': 'slim-videos',
  'toolbox.media.convert': 'convert',
  'wallpapers.archive-offline.request': 'archive',
  'toolbox.packages.unpack': 'unpack',
  'toolbox.migration.execute': 'migration',
  'wallpapers.scene.record-video': 'scene-record',
  'upscaler.run.request': 'upscale',
}

const MOCK_UPSCALER_STATUS = {
  toolsDir: 'C:\\Users\\Public\\AppData\\Local\\WallPull\\Tools\\upscaler',
  vulkanRealcuganReady: false,
  vulkanUpscaylReady: false,
  onnxRuntimeReady: false,
  models: [
    { id: 'vulkan:realcugan-pro', engine: 'vulkan', name: 'Real-CUGAN Pro', specialty: '二次元 / 动漫线稿', description: 'B 站开源二次元专精模型，线条锐利干净不发油，几秒出图', sizeMb: 44, nativeScale: 2, installed: false, custom: false },
    { id: 'vulkan:ultrasharp', engine: 'vulkan', name: '4x-UltraSharp', specialty: 'CG / 3D / 极致锐利', description: '社区封神超分模型，游戏 CG 与厚涂细节拉满', sizeMb: 34, nativeScale: 4, installed: false, custom: false },
    { id: 'vulkan:nomos8k', engine: 'vulkan', name: '4xNomos8kSC', specialty: '真实风景 / 摄影写真', description: '保留树叶、光影与自然纹理，真实照片放大不发塑', sizeMb: 34, nativeScale: 4, installed: false, custom: false },
    { id: 'onnx:ultrasharp-v2-lite', engine: 'onnx', name: '4x-UltraSharpV2 Lite', specialty: '新代 CG / 极速高清', description: 'RealPLKSR 新代架构，画质远超旧模型且显存占用友好', sizeMb: 30, nativeScale: 4, installed: false, custom: false },
    { id: 'onnx:animesharp', engine: 'onnx', name: '4x-AnimeSharp', specialty: '二次元厚涂 / 插画', description: '专攻现代高清二次元插画与厚涂光影，细节饱满', sizeMb: 70, nativeScale: 4, installed: false, custom: false },
    { id: 'onnx:ultrasharp-v2', engine: 'onnx', name: '4x-UltraSharpV2 满血版', specialty: 'DAT2 画质天花板', description: 'Kim2091 最新 DAT2 架构，微细节与纹理重建拉满（较慢）', sizeMb: 51, nativeScale: 4, installed: false, custom: false },
    { id: 'onnx:nomos2-hq', engine: 'onnx', name: '4xNomos2 HQ', specialty: 'DAT2 写实摄影天花板', description: 'DAT2 架构真实风景/人像旗舰模型，极致自然质感（较慢）', sizeMb: 52, nativeScale: 4, installed: false, custom: false },
  ],
}

const INITIAL_META = {
  detectedWorkshopRoots: [],
  gpuAdapters: [],
  activeHardwareAccelerationMode: 'gpu',
  cacheSizeBytes: 0,
  defaultCacheDirectory: '',
  skippedScanEntries: [],
  isMaximized: false,
  customCaptionButtons: false,
  appVersion: APP_INFO.version,
  ffmpegStatus: null,
  localsendStatus: { enabled: true, alias: 'WallPull PC', port: 53417, localIps: [], peers: [] },
  migrationStatus: null,
}

const APP_STATE_META_FIELDS = [
  ['detectedWorkshopRoots', 'detectedWorkshopRoots', Array.isArray],
  ['gpuAdapters', 'gpuAdapters', Array.isArray],
  ['activeHardwareAccelerationMode', 'activeHardwareAccelerationMode', v => typeof v === 'string'],
  ['cacheSizeBytes', 'cacheSizeBytes', v => typeof v === 'number'],
  ['defaultCacheDirectory', 'defaultCacheDirectory', v => typeof v === 'string'],
  ['maximized', 'isMaximized', v => typeof v === 'boolean'],
  ['customCaptionButtons', 'customCaptionButtons', v => typeof v === 'boolean'],
  ['appVersion', 'appVersion', v => typeof v === 'string' && v.trim(), v => v.trim()],
  ['ffmpegStatus', 'ffmpegStatus', Boolean],
]

function sameWallpaperItem(a, b) {
  if (a === b) return true
  if (!a || !b) return false
  return (
    a.id === b.id &&
    a.workshopId === b.workshopId &&
    a.title === b.title &&
    a.type === b.type &&
    a.originalType === b.originalType &&
    a.previewUrl === b.previewUrl &&
    a.mediaUrl === b.mediaUrl &&
    a.resolution === b.resolution &&
    a.duration === b.duration &&
    a.fileSize === b.fileSize &&
    a.folderSize === b.folderSize &&
    a.hasAudio === b.hasAudio &&
    a.isArchivedOffline === b.isArchivedOffline &&
    a.contentRating === b.contentRating &&
    a.customizableCount === b.customizableCount &&
    a.sceneHasLayers === b.sceneHasLayers &&
    a.sceneLayerCount === b.sceneLayerCount &&
    a.assetCount === b.assetCount &&
    a.activeAssetIndex === b.activeAssetIndex &&
    (a.audioTracks?.length ?? 0) === (b.audioTracks?.length ?? 0) &&
    (a.tags?.length ?? 0) === (b.tags?.length ?? 0)
  )
}

/** Applies either a full `items` list or an incremental `{ upserted, removedIds, orderedIds }` diff, preserving object identity for unchanged cards. */
function applyWallpaperPayload(previous, payload) {
  if (Array.isArray(payload?.items)) {
    if (!previous.length) return payload.items
    const prevById = new Map(previous.map(it => [it.id, it]))
    let changed = payload.items.length !== previous.length
    const next = payload.items.map((it, idx) => {
      const old = prevById.get(it.id)
      const keep = old && sameWallpaperItem(old, it) ? old : it
      if (!changed && previous[idx] !== keep) changed = true
      return keep
    })
    return changed ? next : previous
  }
  if (!Array.isArray(payload?.orderedIds)) return previous
  const byId = new Map(previous.map(it => [it.id, it]))
  if (Array.isArray(payload.removedIds)) {
    for (const id of payload.removedIds) byId.delete(id)
  }
  if (Array.isArray(payload.upserted)) {
    for (const it of payload.upserted) {
      const old = byId.get(it.id)
      byId.set(it.id, old && sameWallpaperItem(old, it) ? old : it)
    }
  }
  const next = []
  for (const id of payload.orderedIds) {
    const found = byId.get(id)
    if (found) next.push(found)
  }
  return next
}

/**
 * Owns native-synced application state, WebView2 IPC transport, unified settings-patch
 * queue, requestId race guards, rAF-batched preview updates, and external activity stores.
 */
export default function useNativeBridge({
  isNative,
  detailItem,
  setDetailItem,
  setDetailOriginRect,
  setSelectedIds,
  setCurrentPage,
  onHydrateFilters,
  onUpscaleCompleted,
  onSceneRecordCompleted,
  handleProjectPreviewMessage,
  resetProjectPreviews,
}) {
  const [wallpapers, setWallpapers] = useState([])
  const [settings, setSettings] = useState(DEFAULT_SETTINGS)
  const [savedSettings, setSavedSettings] = useState(DEFAULT_SETTINGS)
  const [sparkSizeText, setSparkSizeText] = useState(String(DEFAULT_SETTINGS.sparkSizePercent))
  const [meta, setMeta] = useState(INITIAL_META)
  const [loading, setLoading] = useState(true)
  const [errorMessage, setErrorMessage] = useState(null)
  const [checkingUpdate, setCheckingUpdate] = useState(false)
  const [cropActionSeq, setCropActionSeq] = useState(0)
  const [wePropertiesState, setWePropertiesState] = useState({ id: null, loading: false, properties: [], error: '' })
  const [toolboxFiles, setToolboxFiles] = useState([])
  const [studioState, setStudioState] = useState({ open: false, loading: false, rendering: false })
  const [dupState, setDupState] = useState({ open: false, loading: false, result: null, error: '' })
  const [pairingPromptState, setPairingPromptState] = useState(null)
  const [localImportState, setLocalImportState] = useState({ open: false, importing: false, progress: null, items: [], error: '', seq: 0 })
  const [upscalerState, setUpscalerState] = useState({ status: null, downloading: false, downloadProgress: null, downloadError: '', result: null, error: '' })
  const [sceneRecordResult, setSceneRecordResult] = useState(null)
  const [healthState, setHealthState] = useState({ open: false, loading: false, report: null, error: '' })

  const savedSettingsRef = useRef(savedSettings)
  savedSettingsRef.current = savedSettings
  const settingsRef = useRef(settings)
  settingsRef.current = settings
  const detailItemRef = useRef(detailItem)
  detailItemRef.current = detailItem
  const pairingPromptRef = useRef(pairingPromptState)
  pairingPromptRef.current = pairingPromptState
  const callbacksRef = useRef({ onHydrateFilters, onUpscaleCompleted, onSceneRecordCompleted, handleProjectPreviewMessage, setDetailItem, setDetailOriginRect, setSelectedIds, setCurrentPage })
  callbacksRef.current = { onHydrateFilters, onUpscaleCompleted, onSceneRecordCompleted, handleProjectPreviewMessage, setDetailItem, setDetailOriginRect, setSelectedIds, setCurrentPage }

  const reqRefs = useRef({
    scan: null, scanInFlight: false, toolbox: null, update: null,
    weProps: null, studio: null, dup: null, health: null, upscaler: null, settingsSave: null, localImport: null, hydratedFilters: false,
  })
  const pendingPatchRef = useRef({})
  const patchTimerRef = useRef(null)
  const pendingPreviewsRef = useRef(new Map())
  const previewFlushRafRef = useRef(0)

  const patchMeta = useCallback(patch => setMeta(prev => ({ ...prev, ...patch })), [])

  const mergeIncoming = useCallback(incoming => {
    const queued = pendingPatchRef.current || {}
    const entries = Object.entries(incoming || {}).filter(([k]) => !Object.prototype.hasOwnProperty.call(queued, k))
    if (!entries.length) return
    const filteredIncoming = Object.fromEntries(entries)
    const prevSaved = savedSettingsRef.current
    savedSettingsRef.current = { ...prevSaved, ...filteredIncoming }
    setSavedSettings(prev => (entries.some(([k, v]) => !sameValue(prev[k], v)) ? { ...prev, ...filteredIncoming } : prev))
    setSettings(prev => {
      let changed = false
      const next = { ...prev }
      for (const [k, v] of entries) {
        if (sameValue(prev[k], prevSaved[k]) && !sameValue(prev[k], v)) {
          next[k] = v
          changed = true
        }
      }
      if (changed) settingsRef.current = next
      return changed ? next : prev
    })
    if (!Object.prototype.hasOwnProperty.call(queued, 'sparkSizePercent') && sameValue(settingsRef.current.sparkSizePercent, prevSaved.sparkSizePercent)) {
      const nextText = String(filteredIncoming.sparkSizePercent ?? prevSaved.sparkSizePercent ?? 0)
      setSparkSizeText(prev => (prev === nextText ? prev : nextText))
    }
  }, [])

  useEffect(() => () => {
    if (patchTimerRef.current) globalThis.clearTimeout(patchTimerRef.current)
    if (previewFlushRafRef.current) globalThis.cancelAnimationFrame(previewFlushRafRef.current)
  }, [])

  const sendNativeMessage = useCallback(
    (type, payload = {}) => {
      if (!isNative) return null
      const requestId = createRequestId()
      const r = reqRefs.current
      if (type === 'wallpapers.we-properties.get') {
        r.weProps = requestId
        setWePropertiesState({ id: payload?.id ?? null, loading: true, properties: [], error: '' })
      } else if (type === 'app.check-update.request') r.update = requestId
      else if (type === 'settings.update.request') r.settingsSave = requestId
      else if (type === 'wallpapers.scene-studio.open' || type === 'wallpapers.scene-studio.preview') r.studio = requestId
      else if (type === 'wallpapers.duplicates.scan') {
        r.dup = requestId
        setDupState(prev => ({ ...prev, loading: true, error: '' }))
      } else if (type === 'wallpapers.import-local.pick') {
        r.localImport = requestId
        setLocalImportState(prev => ({ ...prev, error: '' }))
      } else if (type === 'wallpapers.import-local.drop') {
        r.localImport = requestId
        setLocalImportState(prev => ({ ...prev, importing: true, error: '' }))
      }
      else if (type === 'settings.clear-cache.request') {
        resetRevealedMedia()
        resetColorCache()
        clearSceneFrameCache()
        setWallpapers([])
        setScanProgress(null)
        setLoading(true)
        r.scanInFlight = true
        r.scan = requestId
      } else if (type === 'wallpapers.health.scan') {
        r.health = requestId
        setHealthState(prev => ({ ...prev, loading: true, error: '' }))
      } else if (type === 'upscaler.download.request') {
        setUpscalerState(prev => ({ ...prev, downloading: true, downloadError: '', downloadProgress: { stage: 'connecting', currentItem: '正在连接下载源…', completedItems: 0, totalItems: 1, downloadedBytes: 0, totalBytes: 0, percent: 2 } }))
      } else if (type === 'upscaler.run.request') {
        r.upscaler = requestId
        clearCompletedTask('upscale')
        setUpscalerState(prev => ({ ...prev, error: '', downloadError: '', result: null }))
      } else if (type === 'wallpapers.scene.record-video') {
        clearCompletedTask('scene-record')
        setSceneRecordResult(null)
      }
      if (type in TASK_KIND_BY_TYPE) {
        r.toolbox = requestId
        const opensPickerFirst =
          type === 'toolbox.packages.unpack' ||
          (type === 'wallpapers.scene.record-video' && payload?.destination === 'save-as')
        if (!opensPickerFirst) {
          setToolboxTask({
            busy: true,
            cancelling: false,
            progress: {
              taskKind: TASK_KIND_BY_TYPE[type],
              message: '正在准备任务…',
              currentIndex: 0,
              totalCount: 0,
              overallPercent: null,
              cancellable: type !== 'toolbox.migration.execute',
            },
          })
        }
      }
      globalThis.chrome.webview.postMessage({ version: 1, type, requestId, payload })
      return requestId
    },
    [isNative],
  )

  const persistSettings = useCallback(
    (patchOrFull, uiSettings = null) => {
      if (patchTimerRef.current) { globalThis.clearTimeout(patchTimerRef.current); patchTimerRef.current = null }
      const queued = pendingPatchRef.current
      pendingPatchRef.current = {}
      const base = { ...savedSettingsRef.current, ...queued }
      const nextSaved = { ...base, ...patchOrFull }
      const isPatchOnly = uiSettings === null && Object.keys(patchOrFull || {}).length < Object.keys(base || {}).length
      const nextUi = uiSettings ?? (isPatchOnly ? { ...settingsRef.current, ...queued, ...patchOrFull } : nextSaved)
      savedSettingsRef.current = nextSaved
      settingsRef.current = nextUi
      setSettings(nextUi)
      setSavedSettings(nextSaved)
      sendNativeMessage('settings.update.request', nextSaved)
    },
    [sendNativeMessage],
  )

  const scheduleSettingsPatch = useCallback(
    (patch, delayMs = 320) => {
      pendingPatchRef.current = { ...pendingPatchRef.current, ...patch }
      const nextUi = { ...settingsRef.current, ...patch }
      const nextSaved = { ...savedSettingsRef.current, ...patch }
      settingsRef.current = nextUi
      savedSettingsRef.current = nextSaved
      setSettings(nextUi)
      setSavedSettings(nextSaved)
      if (patchTimerRef.current) globalThis.clearTimeout(patchTimerRef.current)
      patchTimerRef.current = globalThis.setTimeout(() => {
        patchTimerRef.current = null
        const flush = pendingPatchRef.current
        pendingPatchRef.current = {}
        const merged = { ...savedSettingsRef.current, ...flush }
        savedSettingsRef.current = merged
        setSavedSettings(merged)
        sendNativeMessage('settings.update.request', merged)
      }, delayMs)
    },
    [sendNativeMessage],
  )

  const requestScan = useCallback(
    (force = false) => {
      resetProjectPreviews()
      resetRevealedMedia()
      if (force) {
        resetColorCache()
        clearSceneFrameCache()
      }
      setWallpapers([])
      setErrorMessage(null)
      setScanProgress(null)
      callbacksRef.current.setCurrentPage(1)
      setLoading(true)
      setLibraryStatus(force ? '正在强制重新扫描创意工坊…' : '正在解析创意工坊中的原图与原视频…')
      const requestId = sendNativeMessage('wallpapers.scan.request', { force: Boolean(force) })
      reqRefs.current.scan = requestId
      reqRefs.current.scanInFlight = Boolean(requestId)
      if (!requestId) {
        globalThis.setTimeout(() => {
          setWallpapers(MOCK_WALLPAPERS)
          setLoading(false)
          setLibraryStatus('浏览器预览模式')
        }, 250)
      }
    },
    [resetProjectPreviews, sendNativeMessage],
  )

  useEffect(() => {
    if (!isNative) {
      setWallpapers(MOCK_WALLPAPERS)
      const demo = {
        ...DEFAULT_SETTINGS,
        workshopRoot: 'C:\\Program Files (x86)\\Steam\\steamapps\\workshop\\content\\431960',
        exportDirectory: 'C:\\Users\\Public\\Pictures\\WallPull',
      }
      settingsRef.current = savedSettingsRef.current = demo
      setSettings(demo)
      setSavedSettings(demo)
      setUpscalerState(prev => ({ ...prev, status: MOCK_UPSCALER_STATUS }))
      setLoading(false)
      setLibraryStatus('浏览器预览模式')
      return undefined
    }

    const flushPreviews = () => {
      previewFlushRafRef.current = 0
      const batch = pendingPreviewsRef.current
      if (!batch.size) return
      const updates = new Map(batch)
      batch.clear()
      setWallpapers(prev => {
        let changed = false
        const next = prev.map(w => {
          const url = updates.get(w.id)
          if (url && w.previewUrl !== url) { changed = true; return { ...w, previewUrl: url } }
          return w
        })
        return changed ? next : prev
      })
      const curDetail = detailItemRef.current
      if (curDetail && updates.has(curDetail.id)) {
        const url = updates.get(curDetail.id)
        callbacksRef.current.setDetailItem(prev => (prev && prev.id === curDetail.id ? { ...prev, previewUrl: url } : prev))
      }
    }

    const reconcileDetailItem = nextList => {
      const cur = detailItemRef.current
      if (!cur) return
      const found = nextList.find(it => it.id === cur.id)
      if (!found) {
        callbacksRef.current.setDetailOriginRect(null)
        callbacksRef.current.setDetailItem(null)
      } else if (found !== cur) {
        callbacksRef.current.setDetailItem(prev => (prev && prev.id === found.id ? found : prev))
      }
    }

    const applyLibraryPayload = (payload, resetPage) => {
      const validIds = Array.isArray(payload?.orderedIds)
        ? new Set(payload.orderedIds)
        : new Set((payload?.items ?? []).map(e => e.id))
      setWallpapers(prev => {
        const next = applyWallpaperPayload(prev, payload)
        reconcileDetailItem(next)
        return next
      })
      callbacksRef.current.setSelectedIds(prev => prev.filter(id => validIds.has(id)))
      const mp = {}
      if (Array.isArray(payload?.detectedWorkshopRoots)) mp.detectedWorkshopRoots = payload.detectedWorkshopRoots
      if (typeof payload?.cacheSizeBytes === 'number') mp.cacheSizeBytes = payload.cacheSizeBytes
      if (Array.isArray(payload?.report?.entries)) {
        mp.skippedScanEntries = payload.report.entries.filter(e => e && (e.state === 'failed' || e.state === 'skipped'))
      }
      if (Object.keys(mp).length) patchMeta(mp)
      setLibraryStatus(payload?.status ?? '扫描完成')
      setScanProgress(null)
      if (resetPage) {
        setLoading(false)
        callbacksRef.current.setCurrentPage(1)
      }
    }

    const handleNativeMessage = event => {
      let message
      try { message = typeof event.data === 'string' ? JSON.parse(event.data) : event.data } catch { return }
      if (!message || message.version !== 1) return
      if (callbacksRef.current.handleProjectPreviewMessage?.(message)) return

      const { type, payload, requestId } = message
      const r = reqRefs.current
      if ((type === 'wallpapers.scan.status' || type === 'wallpapers.item' || type === 'wallpapers.list') && r.scan && requestId && requestId !== r.scan) return

      switch (type) {
        case 'app.state': {
          if (payload?.settings) {
            mergeIncoming(payload.settings)
            if (!r.hydratedFilters) {
              r.hydratedFilters = true
              callbacksRef.current.onHydrateFilters?.(payload.settings)
            }
          }
          const mp = {}
          for (const [srcKey, dstKey, guard, map] of APP_STATE_META_FIELDS) {
            const val = payload?.[srcKey]
            if (guard(val)) mp[dstKey] = map ? map(val) : val
          }
          if (Object.keys(mp).length) patchMeta(mp)
          sendNativeMessage('localsend.status.request', {})
          break
        }
        case 'ffmpeg.status': if (payload) patchMeta({ ffmpegStatus: payload }); break
        case 'window.state': if (typeof payload?.maximized === 'boolean') patchMeta({ isMaximized: payload.maximized }); break
        case 'localsend.status': if (payload) patchMeta({ localsendStatus: payload }); break
        case 'toolbox.migration.status': patchMeta({ migrationStatus: payload ?? null }); break
        case 'localsend.progress': setLocalsendProgress(payload); break
        case 'localsend.peers.dirty': sendNativeMessage('localsend.status.request', {}); break
        case 'media.crop-action.cancelled': setCropActionSeq(s => s + 1); break
        case 'toolbox.progress': setToolboxTask({ busy: true, progress: payload ?? null }); break
        case 'upscaler.status':
          if (payload) setUpscalerState(prev => ({ ...prev, status: payload }))
          break
        case 'upscaler.download.progress':
          setUpscalerState(prev => ({ ...prev, downloading: true, downloadError: '', downloadProgress: payload ?? prev.downloadProgress }))
          break
        case 'upscaler.download.result':
          setUpscalerState(prev => ({ ...prev, downloading: false, downloadProgress: null, downloadError: '', status: payload?.status ?? prev.status }))
          showToast('AI 超分模型与引擎已下载就绪')
          break
        case 'upscaler.download.cancelled':
          setUpscalerState(prev => ({ ...prev, downloading: false, downloadProgress: null }))
          showToast(payload?.message || '已取消模型下载')
          break
        case 'upscaler.download.error': {
          const msg = payload?.message || '模型下载失败，请稍后重试'
          setUpscalerState(prev => ({ ...prev, downloading: false, downloadProgress: null, downloadError: msg }))
          showToast(msg, { status: 'error' })
          break
        }
        case 'upscaler.run.result':
          if (!requestId || requestId === r.toolbox) { r.toolbox = null; resetToolboxTask() }
          if (!requestId || requestId === r.upscaler) r.upscaler = null
          setUpscalerState(prev => ({ ...prev, error: '', downloadError: '', runningMeta: null, result: payload ?? null }))
          if (callbacksRef.current.onUpscaleCompleted) {
            callbacksRef.current.onUpscaleCompleted(payload)
          } else {
            showToast(
              `AI ${payload?.isVideo ? '视频处理' : '超分'}完成：${payload?.width || ''}×${payload?.height || ''}`,
              { actionLabel: payload?.isVideo ? '查看视频' : '查看对比', actionKind: 'open-upscale-result' },
            )
          }
          break
        case 'wallpapers.scene.record-video.result':
          setSceneRecordResult(payload ?? null)
          callbacksRef.current.onSceneRecordCompleted?.(payload)
          break
        case 'wallpapers.health.result':
          if (r.health && requestId && requestId !== r.health) return
          setHealthState(prev => ({ ...prev, loading: false, error: '', report: payload ?? null }))
          break
        case 'wallpapers.import-local.progress':
          setLocalImportState(prev => ({ ...prev, importing: true, error: '', progress: payload ?? null }))
          break
        case 'wallpapers.import-local.idle':
          if (!requestId || requestId === r.localImport) {
            r.localImport = null
            setLocalImportState(prev => ({ ...prev, importing: false, progress: null }))
          }
          break
        case 'wallpapers.import-local.result': {
          if (!requestId || requestId === r.localImport) r.localImport = null
          const imported = Array.isArray(payload?.items) ? payload.items : []
          setLocalImportState(prev => ({ ...prev, importing: false, progress: null, items: imported, error: '', seq: prev.seq + 1 }))
          if (imported.length === 1) showToast(`已导入壁纸：${imported[0].title}`)
          else if (imported.length > 1) showToast(`已导入 ${imported.length} 项本地壁纸`)
          break
        }
        case 'settings.value':
          if (r.settingsSave && requestId && requestId !== r.settingsSave) return
          mergeIncoming(payload)
          break
        case 'wallpapers.preview-updated':
          if (payload?.id && payload?.previewUrl) {
            pendingPreviewsRef.current.set(payload.id, payload.previewUrl)
            if (!previewFlushRafRef.current) previewFlushRafRef.current = globalThis.requestAnimationFrame(flushPreviews)
          }
          break
        case 'wallpapers.scan.status': {
          const msg = payload?.message ?? '正在扫描…'
          setLibraryStatus(msg)
          setScanProgress({ message: msg, phase: payload?.phase ?? 'scan', current: Number(payload?.current) || 0, total: Number(payload?.total) || 0 })
          break
        }
        case 'wallpapers.item': {
          const incoming = payload?.items ?? []
          if (incoming.length) {
            startTransition(() => {
              setWallpapers(prev => {
                if (payload?.prepend) {
                  const ids = new Set(incoming.map(it => it.id))
                  return [...incoming, ...prev.filter(it => !ids.has(it.id))]
                }
                const byId = new Map(prev.map(it => [it.id, it]))
                incoming.forEach(it => byId.set(it.id, it))
                return [...byId.values()]
              })
            })
          }
          break
        }
        case 'wallpapers.list':
          r.scanInFlight = false
          applyLibraryPayload(payload, true)
          break
        case 'wallpapers.sync': {
          if (r.scanInFlight) return
          applyLibraryPayload(payload, false)
          const added = Number(payload?.addedCount) || 0
          const removed = Number(payload?.removedCount) || 0
          if (added > 0) showToast(added === 1 && payload?.firstAddedTitle ? `已自动同步新订阅：${payload.firstAddedTitle}` : `已自动同步 ${added} 个新订阅壁纸`)
          else if (removed > 0) showToast(`已同步移除 ${removed} 个已退订壁纸`)
          break
        }
        case 'localsend.pairing.required':
          if (payload?.peerFingerprint) {
            setPairingPromptState({
              peerFingerprint: payload.peerFingerprint,
              peerAlias: payload.peerAlias || 'WallPull iPad',
              pendingAction: payload,
              pin: '',
              submitting: false,
              error: '',
            })
          }
          break
        case 'localsend.pair.result':
          if (payload?.ok) {
            showToast(payload.message || '配对成功')
            const p = pairingPromptRef.current?.pendingAction
            setPairingPromptState(prev => (prev ? { ...prev, submitting: false, verified: true, error: '' } : null))
            globalThis.setTimeout(() => {
              setPairingPromptState(prev => (prev?.verified ? null : prev))
            }, 1900)
            if (p) {
              sendNativeMessage(
                p.isStudio ? 'localsend.send-studio.request' : 'localsend.send.request',
                p.isStudio
                  ? { peerFingerprint: p.peerFingerprint, visibleLayerIndices: p.visibleLayerIndices, trimBounds: p.trimBounds, includeBackground: p.includeBackground, targetMode: p.targetMode || 'vault' }
                  : { peerFingerprint: p.peerFingerprint, ids: p.ids, assetIndex: p.assetIndex, targetMode: p.targetMode || 'vault' },
              )
            }
          } else {
            setPairingPromptState(prev => (prev ? { ...prev, submitting: false, error: payload?.message || '配对码错误' } : null))
          }
          break
        case 'app.toast':
          if (r.update && requestId === r.update) { r.update = null; setCheckingUpdate(false) }
          if (payload?.message) showToast(payload.message, { status: payload.status || 'done', actionLabel: payload.actionLabel || null, actionUrl: payload.actionUrl || null })
          break
        case 'app.update.info': {
          if (r.update && (!requestId || requestId === r.update)) { r.update = null; setCheckingUpdate(false) }
          const info = payload?.info
          if (!info) break
          const silent = Boolean(payload?.silent)
          if (info.hasUpdate) {
            setCloudUpdateState(prev => ({ ...prev, info, error: '', open: silent ? prev.open : true }))
            if (silent) {
              showToast(`发现新版本 ${info.latestTag}（当前 v${info.currentVersion}）`, { actionLabel: '查看更新', actionKind: 'open-cloud-update' })
            }
          } else if (!silent) {
            showToast(`当前已是最新版本（v${info.currentVersion}）`)
          }
          break
        }
        case 'app.update.progress':
          setCloudUpdateState(prev => ({ ...prev, downloading: true, progress: payload ?? prev.progress, error: '' }))
          break
        case 'app.update.cancelled':
          setCloudUpdateState(prev => ({ ...prev, downloading: false, progress: null }))
          showToast(payload?.message || '已取消云更新下载')
          break
        case 'app.update.error': {
          const msg = payload?.message || '云更新失败，请稍后重试'
          setCloudUpdateState(prev => ({ ...prev, downloading: false, progress: null, error: msg }))
          showToast(msg, { status: 'error' })
          break
        }
        case 'wallpapers.action.result': {
          setCropActionSeq(s => s + 1)
          if (r.toolbox && requestId === r.toolbox) { r.toolbox = null; resetToolboxTask() }
          const msg = payload?.message ?? '操作完成'
          setLibraryStatus(msg)
          showToast(msg, { destination: payload?.destination || null })
          if (Array.isArray(payload?.items)) {
            const validIds = new Set(payload.items.map(it => it.id))
            setWallpapers(prev => {
              const next = applyWallpaperPayload(prev, payload)
              reconcileDetailItem(next)
              return next
            })
            callbacksRef.current.setSelectedIds(prev => prev.filter(id => validIds.has(id)))
          }
          break
        }
        case 'toolbox.idle':
          if (r.toolbox && requestId === r.toolbox) { r.toolbox = null; resetToolboxTask() }
          break
        case 'toolbox.cancelled':
          r.toolbox = null
          r.upscaler = null
          resetToolboxTask()
          setUpscalerState(prev => (prev.runningMeta ? { ...prev, runningMeta: null } : prev))
          showToast(payload?.message ?? '任务已安全停止')
          break
        case 'toolbox.media.picked': {
          const incoming = payload?.files ?? []
          if (incoming.length) {
            setToolboxFiles(prev => {
              const seen = new Set(prev.map(f => f.path))
              return [...prev, ...incoming.filter(f => !seen.has(f.path))]
            })
          }
          break
        }
        case 'wallpapers.sync-meta': {
          const archived = new Set(payload?.archivedIds ?? [])
          if (archived.size) {
            setWallpapers(prev => prev.map(w => (archived.has(w.id) ? { ...w, isArchivedOffline: true } : w)))
            callbacksRef.current.setDetailItem(prev => (prev && archived.has(prev.id) ? { ...prev, isArchivedOffline: true } : prev))
          }
          break
        }
        case 'wallpapers.we-properties.value':
          if (!r.weProps || !requestId || requestId === r.weProps) {
            setWePropertiesState({ id: payload?.id ?? null, loading: false, properties: payload?.properties ?? [], error: '' })
          }
          break
        case 'wallpapers.scene-studio.opened':
          if (r.studio && requestId && requestId !== r.studio) return
          setStudioState(prev =>
            prev.open && prev.wallpaperId === payload?.wallpaperId
              ? {
                  ...prev, loading: false, rendering: false,
                  wallpaperId: payload?.wallpaperId ?? prev.wallpaperId,
                  title: payload?.title ?? prev.title,
                  manifest: payload?.manifest ?? null,
                  previewUrl: payload?.previewUrl ?? '',
                  baselinePreviewUrl: payload?.baselinePreviewUrl || payload?.previewUrl || '',
                  previewWidth: payload?.previewWidth ?? 0,
                  previewHeight: payload?.previewHeight ?? 0,
                  hasPixels: payload?.hasPixels ?? true,
                }
              : prev,
          )
          break
        case 'wallpapers.scene-studio.preview':
          if (r.studio && requestId && requestId !== r.studio) return
          if (payload?.error) showToast(payload.error, { status: 'error' })
          setStudioState(prev =>
            prev.open && prev.wallpaperId === payload?.wallpaperId
              ? { ...prev, rendering: false, previewUrl: payload?.previewUrl ?? prev.previewUrl, previewWidth: payload?.previewWidth ?? prev.previewWidth, previewHeight: payload?.previewHeight ?? prev.previewHeight, hasPixels: payload?.hasPixels ?? prev.hasPixels }
              : prev,
          )
          break
        case 'wallpapers.duplicates.result':
          if (r.dup && requestId && requestId !== r.dup) return
          setDupState(prev => ({ ...prev, loading: false, error: '', result: payload ?? { groups: [], totalReclaimableBytes: 0, scannedCount: 0 } }))
          break
        case 'wallpapers.deleted': {
          const deletedSet = new Set(payload?.deletedIds ?? [])
          setWallpapers(prev => applyWallpaperPayload(prev, payload ?? { items: [] }))
          callbacksRef.current.setSelectedIds(prev => prev.filter(id => !deletedSet.has(id)))
          if (detailItemRef.current && deletedSet.has(detailItemRef.current.id)) {
            callbacksRef.current.setDetailOriginRect(null)
            callbacksRef.current.setDetailItem(null)
          }
          if (payload?.settings) mergeIncoming(payload.settings)
          if (typeof payload?.cacheSizeBytes === 'number') patchMeta({ cacheSizeBytes: payload.cacheSizeBytes })
          if (payload?.status) setLibraryStatus(payload.status)
          break
        }
        case 'error': {
          setCropActionSeq(s => s + 1)
          if (r.update && requestId === r.update) { r.update = null; setCheckingUpdate(false) }
          if (r.toolbox && requestId === r.toolbox) { r.toolbox = null; resetToolboxTask() }
          const msg = payload?.message ?? '操作失败'
          if (r.scan && requestId && requestId === r.scan) {
            r.scanInFlight = false
            setLibraryStatus(msg)
            setErrorMessage(msg)
            setScanProgress(null)
            setLoading(false)
          }
          showToast(msg, { status: 'error' })
          const reqId = requestId || null
          if (!reqId || reqId === r.studio) {
            if (reqId) r.studio = null
            setStudioState(prev => (prev.loading && !prev.manifest ? { open: false, loading: false, rendering: false } : { ...prev, loading: false, rendering: false }))
          }
          if (!reqId || reqId === r.dup) { if (reqId) r.dup = null; setDupState(prev => ({ ...prev, loading: false, error: msg })) }
          if (!reqId || reqId === r.health) { if (reqId) r.health = null; setHealthState(prev => ({ ...prev, loading: false, error: msg })) }
          if (!reqId || reqId === r.upscaler) { if (reqId) r.upscaler = null; setUpscalerState(prev => ({ ...prev, runningMeta: null, error: msg })) }
          if (!reqId || reqId === r.weProps) { if (reqId) r.weProps = null; setWePropertiesState(prev => ({ ...prev, loading: false, error: msg })) }
          if (reqId && reqId === r.localImport) { r.localImport = null; setLocalImportState(prev => ({ ...prev, importing: false, progress: null, error: msg })) }
          break
        }
        default: break
      }
    }

    globalThis.chrome.webview.addEventListener('message', handleNativeMessage)
    sendNativeMessage('app.ready')
    requestScan(false)
    return () => globalThis.chrome.webview.removeEventListener('message', handleNativeMessage)
  }, [isNative, mergeIncoming, patchMeta, requestScan, sendNativeMessage])

  return {
    wallpapers, settings, setSettings, savedSettings, savedSettingsRef, sparkSizeText, setSparkSizeText,
    meta, loading, errorMessage, setErrorMessage, checkingUpdate, setCheckingUpdate, cropActionSeq,
    wePropertiesState, toolboxFiles, setToolboxFiles, studioState, setStudioState, dupState, setDupState,
    pairingPromptState, setPairingPromptState, localImportState, setLocalImportState,
    upscalerState, setUpscalerState, sceneRecordResult, setSceneRecordResult, healthState, setHealthState,
    sendNativeMessage, persistSettings, scheduleSettingsPatch, requestScan,
  }
}
