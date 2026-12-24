import { useEffect, useId, useMemo, useRef, useState } from 'react'
import {
  ArrowCounterClockwise, CheckCircle, CloudArrowDown, Copy, Desktop, DownloadSimple, FilmStrip,
  FolderOpen, FolderPlus, Lightning, MagicWand, Plus, Sparkle, Stack, Stop, WarningCircle, X,
} from '@phosphor-icons/react'
import { clamp, formatBytes, parseResolutionDimensions } from '../appConfig.js'
import { useToolboxTask, useUpscalerDownloadProgress } from '../hooks/useActivityStore.js'
import { useLatest } from '../utils/canvasKit.js'
import { releaseDetailVideoUrl } from '../utils/videoElementPool.js'
import MediaSurface from './MediaSurface.jsx'
import ImageCompareSlider from './ui/ImageCompareSlider.jsx'
import ModalShell from './ui/ModalShell.jsx'
import ParticleWorkStage from './ui/ParticleFileStage.jsx'
import SegmentedControl from './ui/SegmentedControl.jsx'
import SpringProgressBar from './ui/SpringProgressBar.jsx'

const IMAGE_ENGINE_OPTIONS = [{ value: 'vulkan', label: 'Vulkan 极速引擎' }, { value: 'onnx', label: 'DirectML 高画质引擎' }]
const VIDEO_ENGINE_OPTIONS = [{ value: 'vfast', label: '极速流畅引擎' }, { value: 'vhq', label: '高画质专精引擎' }]
const VIDEO_FAST_IDS = new Set(['video2x:anime4k-fast', 'video2x:anime4k-gan', 'vonnx:liveaction-span', 'vonnx:nomos-compact', 'video2x:rife-2x'])
const VIDEO_HQ_IDS = new Set(['video2x:realesr-animevideo', 'video2x:realcugan', 'vonnx:animevideo-v3', 'vonnx:clear-reality-span'])
const SCALE_OPTIONS = [{ value: 2, label: '2× 清晰' }, { value: 4, label: '4× 极致' }]
const IMAGE_DENOISE_OPTIONS = [{ value: -1, label: '无降噪' }, { value: 0, label: '保守' }, { value: 2, label: '中度' }, { value: 3, label: '强力去噪' }]
const VIDEO_DENOISE_OPTIONS = [{ value: 0, label: '保守' }, { value: 1, label: '轻度' }, { value: 2, label: '中度' }, { value: 3, label: '强力去噪' }]
const VIDEO_DENOISE_4X_OPTIONS = [{ value: 0, label: '保守' }, { value: 3, label: '强力去噪' }]
const VIDEO_RESULT_VIEW_OPTIONS = [{ value: 'video', label: '超分视频播放' }, { value: 'compare', label: '首帧画质对比' }]
const SCENE_MODE_OPTIONS = [{ value: 'scene-layers', label: '2D 逐层动态超分' }, { value: 'snapshot', label: '单帧静态超清图' }]
const COMPARE_ZOOM_OPTIONS = [{ value: 1, label: '1× 全图' }, { value: 2, label: '2× 细节' }, { value: 4, label: '4× 微距' }]
const ENGINE_PILL = {
  vulkan: 'bg-sky-500/14 text-sky-700 dark:text-sky-300',
  video2x: 'bg-amber-500/14 text-amber-700 dark:text-amber-300',
}

export default function AiUpscaleDialog({
  target = null, runningTarget = null, isNative = false,
  upscalerState = { status: null, downloading: false, downloadProgress: null, downloadError: '', result: null, error: '', runningMeta: null },
  onRefreshStatus, onDownloadTargets, onCancelDownload, onImportCustom, onOpenModelsDir,
  onRunUpscale, onCancelUpscale, onSwitchToRunning, onSaveResult, onRestoreScene, onClearResult, onClearError, onClose,
}) {
  const item = target?.item, open = Boolean(item), isVideo = item?.type === 'video'
  const isSceneLayerCapable = Boolean(!isVideo && String(item?.originalType || '').toLowerCase() === 'scene' && target?.assetIndex == null)
  const origDims = parseResolutionDimensions(item?.resolution)
  const isAlready4kVideo = Boolean(isVideo && Math.max(origDims.width || 0, origDims.height || 0) >= 3840)
  const titleId = useId()
  const { busy, progress: taskProgress, cancelling } = useToolboxTask()
  const targetAssetIdx = target?.assetIndex ?? null
  const runningItemId = runningTarget?.item?.id ?? upscalerState?.runningMeta?.wallpaperId ?? null
  const runningAssetIdx = runningTarget ? (runningTarget.assetIndex ?? null) : (upscalerState?.runningMeta?.assetIndex ?? null)
  const isRunning = busy && (taskProgress?.taskKind === 'upscale' || (taskProgress?.taskKind === 'cancelling' && Boolean(runningItemId || upscalerState?.runningMeta)))
  const isRunningThis = isRunning && (!runningItemId || (runningItemId === item?.id && runningAssetIdx === targetAssetIdx))
  const isRunningOther = isRunning && Boolean(runningItemId) && !isRunningThis

  const [engineTab, setEngineTab] = useState(isVideo ? 'vfast' : 'vulkan')
  const [selectedModelId, setSelectedModelId] = useState(isVideo ? 'video2x:anime4k-fast' : 'vulkan:realcugan-pro')
  const [sceneMode, setSceneMode] = useState('scene-layers')
  const [scale, setScale] = useState(isVideo || isSceneLayerCapable ? 2 : 4)
  const [denoise, setDenoise] = useState(isVideo ? 0 : -1)
  const [videoResultView, setVideoResultView] = useState('video')
  const [compareZoomLevel, setCompareZoomLevel] = useState(1)
  const dlStreamProg = useUpscalerDownloadProgress()
  const onRefreshStatusRef = useLatest(onRefreshStatus), lastInitKeyRef = useRef('')

  useEffect(() => {
    if (!open) return
    if (isNative) onRefreshStatusRef.current?.()
    const initKey = `${item?.id ?? ''}:${target?.assetIndex ?? ''}`
    if (lastInitKeyRef.current === initKey) return
    lastInitKeyRef.current = initKey
    setEngineTab(isVideo ? 'vfast' : 'vulkan')
    setSelectedModelId(isVideo ? 'video2x:anime4k-fast' : 'vulkan:realcugan-pro')
    setSceneMode('scene-layers')
    setScale(isVideo || isSceneLayerCapable ? 2 : 4)
    setDenoise(isVideo ? 0 : -1)
    setVideoResultView('video')
    setCompareZoomLevel(1)
  }, [open, isVideo, isSceneLayerCapable, item?.id, target?.assetIndex, isNative, onRefreshStatusRef])

  const allModels = useMemo(() => upscalerState?.status?.models ?? [], [upscalerState?.status?.models])
  const scopedModels = useMemo(() => allModels.filter(m => (isVideo ? m.mediaKind === 'video' : m.mediaKind !== 'video')), [allModels, isVideo])
  const engineModels = useMemo(() => {
    if (!isVideo) return scopedModels.filter(m => m.engine === engineTab)
    const set = engineTab === 'vhq' ? VIDEO_HQ_IDS : VIDEO_FAST_IDS
    return scopedModels.filter(m => set.has(m.id))
  }, [scopedModels, engineTab, isVideo])
  const [engineAKey, engineBKey] = isVideo ? ['video2x', 'vonnx'] : ['vulkan', 'onnx']
  const groupAModels = useMemo(() => scopedModels.filter(m => m.engine === engineAKey && !m.custom), [scopedModels, engineAKey])
  const groupBModels = useMemo(() => scopedModels.filter(m => m.engine === engineBKey && !m.custom), [scopedModels, engineBKey])
  const allAInstalled = groupAModels.length > 0 && groupAModels.every(m => m.installed)
  const allBInstalled = groupBModels.length > 0 && groupBModels.every(m => m.installed)
  const allInstalled = allAInstalled && allBInstalled

  useEffect(() => {
    if (!engineModels.length || engineModels.some(m => m.id === selectedModelId)) return
    setSelectedModelId((engineModels.find(m => m.installed) || engineModels[0]).id)
  }, [engineModels, selectedModelId])

  const activeModel = scopedModels.find(m => m.id === selectedModelId) || engineModels[0] || null
  const isRifeModel = activeModel?.id === 'video2x:rife-2x'
  const showImageDenoise = activeModel?.id === 'vulkan:realcugan-pro', showVideoDenoise = activeModel?.id === 'video2x:realcugan'
  const effectiveDenoise = showVideoDenoise ? (scale >= 4 ? (denoise >= 2 ? 3 : 0) : Math.max(0, denoise)) : denoise

  const rawResult = upscalerState?.result
  const result = rawResult
    && (!rawResult.wallpaperId || (rawResult.wallpaperId === item?.id && (rawResult.assetIndex ?? null) === targetAssetIdx))
    ? rawResult
    : null
  const videoPreviewUrl = open && result?.isVideo && result?.previewUrl ? result.previewUrl : ''
  useEffect(() => {
    if (!videoPreviewUrl) return undefined
    return () => { releaseDetailVideoUrl(videoPreviewUrl) }
  }, [videoPreviewUrl])
  const runMeta = upscalerState?.runningMeta, downloading = Boolean(upscalerState?.downloading)
  const dlProg = dlStreamProg || upscalerState?.downloadProgress, errText = upscalerState?.downloadError || upscalerState?.error || ''
  const savingMode = upscalerState?.savingMode || null, appliedInPlace = Boolean(upscalerState?.appliedInPlace)
  const hasSceneBackup = Boolean(isSceneLayerCapable && item?.workshopId && (upscalerState?.status?.backedUpSceneIds ?? []).includes(String(item.workshopId)))

  const mediaRatio = result?.width > 0 && result?.height > 0 ? clamp(result.width / result.height, 0.25, 4.5) : 16 / 9
  const adaptiveStageStyle = { maxWidth: `min(100%, calc(${mediaRatio < 0.85 ? 'min(54vh, 470px)' : 'min(50vh, 430px)'} * ${mediaRatio.toFixed(4)}))` }
  const canVideoCompare = Boolean(result?.isVideo && result?.beforeFrameUrl && result?.afterFrameUrl)
  const isSceneLayerMode = isSceneLayerCapable && sceneMode === 'scene-layers'
  const runIsRife = runMeta ? Boolean(runMeta.isRife) : isRifeModel, runIsScene = runMeta ? Boolean(runMeta.isScene) : isSceneLayerMode
  const runModelName = runMeta?.modelName || activeModel?.name || (runIsRife ? 'RIFE' : 'AI 引擎'), runScale = runMeta?.scale || scale

  const saveActions = !result ? [] : result.isScene ? [
    { mode: 'open-folder', cls: 'btn-ghost px-2.5', icon: <FolderOpen size={13} weight="bold" />, text: '打开位置', withId: true },
    { mode: 'save-as', cls: 'btn-ghost px-2.5', icon: <DownloadSimple size={13} weight="bold" />, text: '导出目录', withId: true },
    { mode: 'import-library', cls: 'btn-ghost px-3', icon: <FolderPlus size={13} weight="bold" />, text: savingMode === 'import-library' ? '正在另存…' : '另存为新壁纸', withId: true },
    { mode: 'set-desktop', cls: 'wp-action-btn px-3.5', icon: <Desktop size={13} weight="bold" />, text: savingMode === 'set-desktop' ? '正在应用…' : '升级并设为动态桌面', withId: true },
  ] : result.isVideo ? [
    { mode: 'open-folder', cls: 'btn-ghost px-3', icon: <FolderOpen size={13} weight="bold" />, text: '打开文件位置' },
    { mode: 'import-library', cls: 'wp-action-btn px-3.5', icon: <FolderPlus size={13} weight="bold" />, text: savingMode === 'import-library' ? '正在入库…' : '收入壁纸库' },
    { mode: 'save-as', cls: 'btn-primary px-4', icon: <DownloadSimple size={13} weight="bold" />, text: '另存为 MP4' },
  ] : [
    { mode: 'copy', cls: 'btn-ghost px-3', icon: <Copy size={13} weight="bold" />, text: '复制高清图' },
    { mode: 'set-desktop', cls: 'btn-ghost px-3', icon: <Desktop size={13} weight="bold" />, text: savingMode === 'set-desktop' ? '正在应用…' : '设为桌面' },
    { mode: 'import-library', cls: 'wp-action-btn px-3.5', icon: <FolderPlus size={13} weight="bold" />, text: savingMode === 'import-library' ? '正在入库…' : '收入壁纸库' },
    { mode: 'save-as', cls: 'btn-primary px-4', icon: <DownloadSimple size={13} weight="bold" />, text: '另存为 PNG' },
  ]

  return (
    <ModalShell
      open={open} onClose={() => onClose?.()} dismissible priority={82} variant="large" ariaLabelledBy={titleId}
      backdropClassName="z-80 bg-black/58 p-4 backdrop-blur-[3px]"
      panelClassName="flex max-h-[88vh] w-full max-w-[920px] flex-col overflow-hidden rounded-[24px] border border-base-300 bg-base-100 text-base-content shadow-2xl"
    >
      <div className="flex shrink-0 items-center justify-between gap-3 border-b border-base-300/75 px-6 py-4">
        <div className="flex min-w-0 items-center gap-2.5">
          <span className="inline-flex h-9 w-9 shrink-0 items-center justify-center rounded-xl bg-primary/14 text-primary-ink">
            {isVideo ? <FilmStrip size={18} weight="fill" /> : <MagicWand size={18} weight="fill" />}
          </span>
          <div className="min-w-0">
            <h2 id={titleId} className="truncate text-base font-semibold">{isVideo ? '双引擎 AI 视频超分与补帧' : '双引擎 AI 专精超分修复'}</h2>
            {item?.title ? (
              <p className="truncate text-xs text-base-content/65">
                {item.title}
                {isSceneLayerCapable ? (isSceneLayerMode ? ' · 2D 动态场景逐层贴图超分（保持 2D 动态）' : ' · 2D 动态场景单帧高清静图') : item.resolution ? ` · 原始 ${item.resolution}` : ''}
                {isVideo && item.duration ? ` · ${item.duration}` : ''}
              </p>
            ) : null}
          </div>
        </div>
        <div className="flex shrink-0 items-center gap-1.5">
          {!isVideo ? <button type="button" disabled={!isNative || downloading} onClick={() => onImportCustom?.()} className="btn btn-ghost btn-xs h-7 gap-1 rounded-full px-2.5 text-xs"><Plus size={12} weight="bold" />导入自定义模型</button> : null}
          <button type="button" disabled={!isNative} onClick={() => onOpenModelsDir?.()} className="btn btn-ghost btn-xs h-7 gap-1 rounded-full px-2.5 text-xs"><FolderOpen size={12} weight="bold" />模型目录</button>
          <button type="button" aria-label={isRunningThis ? '关闭窗口并转到后台继续' : '关闭 AI 超分'} onClick={() => onClose?.()} className="btn btn-ghost btn-sm h-8 w-8 min-w-0 rounded-full px-0"><X size={15} weight="bold" /></button>
        </div>
      </div>

      <div className="wp-subtle-scroll min-h-0 flex-1 space-y-4 overflow-y-auto px-6 py-5">
        {downloading ? (
          <div className="rounded-2xl border border-primary/25 bg-primary/8 p-4">
            <div className="flex items-center justify-between gap-3">
              <div className="min-w-0">
                <p className="truncate text-xs font-semibold text-base-content">
                  {dlProg?.currentItem || '正在连接下载源…'}{dlProg?.totalItems > 1 ? ` (${(dlProg.completedItems || 0) + 1}/${dlProg.totalItems})` : ''}
                </p>
                <p className="mt-0.5 tabular-nums text-[11px] text-base-content/68">
                  {dlProg?.totalBytes > 0 ? `${dlProg.downloadedBytes > 0 ? formatBytes(dlProg.downloadedBytes) : '0 B'} / ${formatBytes(dlProg.totalBytes)} · ${Math.round(dlProg.percent || 0)}%` : `${Math.round(dlProg?.percent || 0)}%`}
                </p>
              </div>
              <button type="button" onClick={() => onCancelDownload?.()} className="btn btn-xs btn-error btn-soft h-7 gap-1 rounded-full px-3 text-xs"><Stop size={11} weight="fill" />取消下载</button>
            </div>
            <SpringProgressBar value={dlProg?.percent || 4} height={6} className="mt-2.5" />
          </div>
        ) : null}

        {errText ? (
          <div role="alert" className="flex flex-wrap items-center justify-between gap-2.5 rounded-xl border border-error/25 bg-error/10 px-3.5 py-2.5 text-xs text-error">
            <div className="flex min-w-0 flex-1 items-start gap-2"><WarningCircle size={15} weight="fill" className="mt-0.5 shrink-0" /><span className="leading-relaxed">{errText}</span></div>
            {isSceneLayerCapable && isSceneLayerMode && !result && !upscalerState?.downloadError ? (
              <button
                type="button" disabled={!isNative || isRunning || busy || downloading}
                onClick={() => {
                  onClearError?.(); setSceneMode('snapshot'); setScale(4)
                  if (activeModel?.installed) onRunUpscale?.({ id: item.id, assetIndex: target?.assetIndex ?? null, modelId: activeModel.id, modelName: activeModel.name, isRife: false, isVideo: false, isScene: false, sceneMode: 'snapshot', scale: 4, denoise })
                }}
                className="btn btn-xs btn-primary h-7 shrink-0 gap-1 rounded-full px-3 text-[11px]"
              >
                <Sparkle size={11} weight="fill" /><span>{activeModel?.installed ? '切换单帧超清图并立即超分' : '切换为单帧超清图模式'}</span>
              </button>
            ) : null}
          </div>
        ) : null}

        {hasSceneBackup && !isRunningThis ? (
          <div className="flex flex-wrap items-center justify-between gap-2.5 rounded-2xl border border-emerald-500/25 bg-emerald-500/8 px-4 py-2.5 text-xs">
            <div className="flex min-w-0 items-center gap-2 text-emerald-800 dark:text-emerald-200">
              <CheckCircle size={15} weight="fill" className="shrink-0 text-emerald-600 dark:text-emerald-400" />
              <span className="leading-relaxed">当前壁纸已原地升级 2D 超清版，原版场景包已无损备份（换模型重跑会自动基于原版计算）</span>
            </div>
            <button type="button" disabled={!isNative || Boolean(savingMode)} onClick={() => onRestoreScene?.(item?.id)} className="btn btn-xs wp-action-btn h-7 shrink-0 gap-1 rounded-full px-3 text-[11.5px]">
              <ArrowCounterClockwise size={12} weight="bold" />{savingMode === 'restore' ? '正在还原原版…' : '一键还原原版'}
            </button>
          </div>
        ) : null}

        {isRunningOther ? (
          <div className="flex flex-wrap items-center justify-between gap-2.5 rounded-2xl border border-primary/25 bg-primary/8 px-4 py-3 text-xs">
            <span className="text-base-content/85">后台正在处理「{runningTarget?.item?.title || upscalerState?.runningMeta?.title || '另一张壁纸'}」，完成后即可开始新的超分任务</span>
            {runningTarget && onSwitchToRunning ? <button type="button" onClick={() => onSwitchToRunning()} className="btn btn-xs btn-primary h-7 shrink-0 rounded-full px-3 text-[11px]">查看当前进度</button> : null}
          </div>
        ) : null}

        {isRunningThis ? (
          <div className="space-y-3">
            <ParticleWorkStage
              ext={isVideo ? 'MP4' : runIsScene ? 'PKG' : 'PNG'} badgeLabel={runIsRife ? '2X FPS' : `${runScale}X`} status="active" progress={taskProgress?.overallPercent ?? null}
              heading={runIsRife ? `正在使用 ${runModelName} 进行 2× AI 补帧…` : runIsScene ? `正在使用 ${runModelName} 逐层超分 2D 动态壁纸 (${runScale}×)…` : `正在使用 ${runModelName} 进行 ${runScale}× ${isVideo ? '高清视频渲染' : '超分重建'}…`}
              subtitle={taskProgress?.message || '显卡加速渲染中，你可以随时关闭窗口去浏览其他壁纸'}
              cancellable={taskProgress?.cancellable !== false} cancelling={cancelling} onCancel={onCancelUpscale}
            />
            <div className="flex flex-wrap items-center justify-between gap-2 rounded-xl border border-base-300/75 bg-base-200/45 px-3.5 py-2 text-xs text-base-content/72">
              <span>关闭窗口不会中断渲染，顶部状态岛会实时显示进度并在完成后常驻提醒</span>
              <button type="button" onClick={() => onClose?.()} className="btn btn-xs wp-action-btn h-7 shrink-0 rounded-full px-3 text-[11px]">转到后台继续</button>
            </div>
          </div>
        ) : (result?.previewUrl || result?.isScene) ? (
          <div className="space-y-3.5 rounded-2xl border border-base-300/80 bg-base-200/42 p-4">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <div className="flex min-w-0 flex-wrap items-center gap-2 text-xs">
                <span className="inline-flex shrink-0 items-center gap-1 rounded-full bg-emerald-500/14 px-2.5 py-0.5 font-semibold text-emerald-700 dark:text-emerald-300">
                  <CheckCircle size={13} weight="fill" />{result.isVideo ? '视频处理完成' : result.isScene ? '2D 逐层超分完成' : '超分完成'}
                </span>
                <span className="font-medium tabular-nums">
                  {result.isScene && result.upscaledLayers ? `已超分 ${result.upscaledLayers} 张图层 · ` : ''}{result.origWidth} × {result.origHeight} → {result.width} × {result.height}
                </span>
                <span className="text-base-content/62 tabular-nums">
                  · {result.engineLabel} · {result.modelName}{result.fps ? ` · ${result.fps}fps` : ''}{Number.isFinite(result.elapsedMs) ? ` · ${(result.elapsedMs / 1000).toFixed(1)}s` : ''}{result.fileSize ? ` · ${result.isScene ? '场景包 ' : ''}${formatBytes(result.fileSize)}` : ''}
                </span>
              </div>
              <div className="flex flex-wrap items-center gap-2">
                {!result.isVideo || videoResultView === 'compare' ? (
                  <SegmentedControl layoutId="upscaler-compare-zoom" ariaLabel="切换全图或细节微距对比" options={COMPARE_ZOOM_OPTIONS} value={compareZoomLevel >= 3.2 ? 4 : compareZoomLevel >= 1.5 ? 2 : 1} itemClassName="text-[11px]" onChange={v => setCompareZoomLevel(Number(v) || 1)} />
                ) : null}
                {canVideoCompare ? (
                  <SegmentedControl layoutId="upscaler-video-result-view" ariaLabel="切换视频播放或首帧对比" options={VIDEO_RESULT_VIEW_OPTIONS} value={videoResultView} itemClassName="text-[11px]" onChange={setVideoResultView} />
                ) : null}
              </div>
            </div>

            {result.previewUrl ? (
              <div className="flex w-full justify-center">
                <div className="w-full" style={adaptiveStageStyle}>
                  {result.isVideo && videoResultView === 'video' ? (
                    <div
                      style={{ aspectRatio: `${result.width || 16} / ${result.height || 9}` }}
                      className="w-full overflow-hidden rounded-2xl border border-base-300/80 bg-black shadow-sm"
                    >
                      <MediaSurface
                        key={result.previewUrl}
                        item={{
                          id: `upscale-result:${result.previewUrl}`,
                          title: item?.title || 'AI 超分视频预览',
                          type: 'video',
                          mediaUrl: result.previewUrl,
                          previewUrl: result.afterFrameUrl || item?.previewUrl || '',
                          resolution: result.width && result.height ? `${result.width} × ${result.height}` : '',
                        }}
                        priority={12}
                        fit="contain"
                        interactive
                        defaultMuted
                        resumeSavedTime={false}
                      />
                    </div>
                  ) : (
                    <ImageCompareSlider
                      beforeSrc={result.isVideo ? result.beforeFrameUrl : (result.origPreviewUrl || target?.src || item?.mediaUrl || item?.previewUrl)}
                      afterSrc={result.isVideo ? result.afterFrameUrl : result.previewUrl}
                      beforeLabel={result.isScene ? `原 2D 画面 ${result.origWidth}×${result.origHeight}` : `原图 ${result.origWidth}×${result.origHeight}`}
                      afterLabel={result.isScene ? `2D 逐层超分 ${result.width}×${result.height}` : `AI 超分 ${result.width}×${result.height}`}
                      aspectRatio={`${result.width || 16} / ${result.height || 9}`}
                      zoom={compareZoomLevel} interactiveZoom onZoomChange={setCompareZoomLevel} surfaceClassName="border-base-300/80 bg-base-200/50"
                    />
                  )}
                </div>
              </div>
            ) : null}

            <div className="flex flex-wrap items-center justify-between gap-2 pt-0.5">
              <button type="button" onClick={() => onClearResult?.()} className="btn btn-ghost btn-sm h-8 gap-1 rounded-full px-3 text-xs"><ArrowCounterClockwise size={13} weight="bold" />换模型重跑</button>
              <div className="flex flex-wrap items-center justify-end gap-2">
                {saveActions.map(act => (
                  <button
                    key={act.mode} type="button" disabled={Boolean(savingMode)} className={`btn btn-sm h-8 gap-1 rounded-full text-xs ${act.cls}`}
                    onClick={() => onSaveResult?.({ ...(act.withId ? { id: item?.id } : {}), outputPath: result.outputPath, mode: act.mode, title: item?.title })}
                  >
                    {act.icon}{act.text}
                  </button>
                ))}
                {result.isScene ? (
                  <button
                    type="button" disabled={Boolean(savingMode) || appliedInPlace}
                    className={`btn btn-sm h-8 gap-1 rounded-full px-4 text-xs ${appliedInPlace ? 'btn-success text-white' : 'btn-primary'}`}
                    onClick={() => onSaveResult?.({ id: item?.id, outputPath: result.outputPath, mode: 'replace-in-place', title: item?.title })}
                  >
                    {appliedInPlace ? <><CheckCircle size={14} weight="fill" />已原地升级生效</> : <><Lightning size={13} weight="fill" />{savingMode === 'replace-in-place' ? '正在原地升级…' : '一键升级当前壁纸（自动备份原版）'}</>}
                  </button>
                ) : null}
              </div>
            </div>
          </div>
        ) : (
          <>
            {isSceneLayerCapable ? (
              <div className="flex flex-wrap items-center justify-between gap-2.5 rounded-2xl border border-primary/20 bg-primary/6 px-4 py-2.5">
                <div className="flex min-w-0 items-center gap-2 text-xs">
                  <Stack size={15} weight="duotone" className="shrink-0 text-primary-ink" />
                  <span className="truncate font-medium text-base-content/82">2D 场景超分模式</span>
                </div>
                <SegmentedControl layoutId="upscaler-scene-mode" ariaLabel="选择 2D 场景超分模式" options={SCENE_MODE_OPTIONS} value={sceneMode} itemClassName="text-xs" onChange={v => { onClearError?.(); setSceneMode(v); setScale(v === 'scene-layers' ? 2 : 4) }} />
              </div>
            ) : null}

            <div className="flex flex-wrap items-center justify-between gap-3 rounded-2xl border border-base-300/75 bg-base-200/38 px-4 py-3">
              <SegmentedControl layoutId={isVideo ? 'upscaler-video-engine-tab' : 'upscaler-engine-tab'} ariaLabel="选择超分引擎" options={isVideo ? VIDEO_ENGINE_OPTIONS : IMAGE_ENGINE_OPTIONS} value={engineTab} itemClassName="text-xs" onChange={v => { onClearError?.(); setEngineTab(v) }} />
              <div className="flex flex-wrap items-center gap-1.5">
                {!allAInstalled ? <button type="button" disabled={!isNative || downloading} onClick={() => onDownloadTargets?.([isVideo ? 'engine:video2x' : 'engine:vulkan'])} className="btn btn-xs wp-action-btn h-7 gap-1 rounded-full px-3 text-[11px]"><CloudArrowDown size={13} weight="bold" />{isVideo ? '仅下 Video2X 引擎' : '仅下 Vulkan 套件'}</button> : null}
                {!allBInstalled ? <button type="button" disabled={!isNative || downloading} onClick={() => onDownloadTargets?.([isVideo ? 'engine:vonnx' : 'engine:onnx'])} className="btn btn-xs wp-action-btn h-7 gap-1 rounded-full px-3 text-[11px]"><CloudArrowDown size={13} weight="bold" />{isVideo ? '仅下 ONNX 视频套件' : '仅下 ONNX 套件'}</button> : null}
                {!allInstalled ? (
                  <button type="button" disabled={!isNative || downloading} onClick={() => onDownloadTargets?.([isVideo ? 'video:all' : 'all'])} className="btn btn-primary btn-xs h-7 gap-1 rounded-full px-3 text-[11px]"><Sparkle size={12} weight="fill" />{isVideo ? '两个视频引擎全部下载' : '两个引擎全部下载'}</button>
                ) : (
                  <span className="inline-flex items-center gap-1 rounded-full bg-emerald-500/12 px-2.5 py-1 text-[11px] font-medium text-emerald-700 dark:text-emerald-300"><CheckCircle size={12} weight="fill" />{isVideo ? '双视频引擎已全部就绪' : '双引擎专精模型已全部就绪'}</span>
                )}
              </div>
            </div>

            <div className="grid grid-cols-1 gap-2.5 sm:grid-cols-2">
              {engineModels.map(m => {
                const active = m.id === selectedModelId, pillClass = ENGINE_PILL[m.engine] || 'bg-violet-500/14 text-violet-700 dark:text-violet-300'
                return (
                  <div key={m.id} className={`relative flex flex-col justify-between gap-2.5 rounded-2xl border p-3.5 text-left transition ${active ? 'border-primary bg-primary/8' : 'border-base-300/80 bg-base-100 hover:border-base-content/25'}`}>
                    <button type="button" aria-pressed={active} aria-label={`选择模型：${m.name}`} onClick={() => { onClearError?.(); setSelectedModelId(m.id); if (m.id === 'video2x:realcugan' && denoise < 0) setDenoise(0) }} className="absolute inset-0 z-0 rounded-2xl bg-transparent" />
                    <div className="pointer-events-none relative z-10 space-y-1">
                      <div className="flex items-center justify-between gap-2">
                        <div className="flex min-w-0 items-center gap-1.5">
                          <span className="truncate text-sm font-semibold">{m.name}</span>
                          <span className={`shrink-0 rounded-md px-1.5 py-0.5 text-[10px] font-semibold ${pillClass}`}>{m.specialty}</span>
                        </div>
                        {m.installed ? (
                          <span className="inline-flex shrink-0 items-center gap-1 text-[11px] font-medium text-emerald-600 dark:text-emerald-400"><CheckCircle size={13} weight="fill" />已就绪</span>
                        ) : (
                          <button type="button" disabled={!isNative || downloading} onClick={e => { e.stopPropagation(); onDownloadTargets?.([m.id]) }} className="pointer-events-auto btn btn-xs btn-primary h-7 shrink-0 gap-1 rounded-full px-2.5 text-[11px]">
                            <CloudArrowDown size={11} weight="bold" />下载 ({m.sizeMb}MB)
                          </button>
                        )}
                      </div>
                    </div>
                  </div>
                )
              })}
            </div>

            <div className="flex flex-wrap items-center gap-3 rounded-2xl border border-base-300/75 bg-base-200/42 px-4 py-3">
              <div className="flex flex-wrap items-center gap-3">
                {isRifeModel ? (
                  <span className="inline-flex items-center gap-1.5 rounded-full bg-amber-500/12 px-3 py-1 text-xs font-medium text-amber-700 dark:text-amber-300">自动 2× 光流补帧 · 保持原始画幅与音频</span>
                ) : (
                  <div className="flex items-center gap-2">
                    <span className="shrink-0 text-xs font-medium text-base-content/75">放大倍率</span>
                    <SegmentedControl layoutId="upscaler-scale" ariaLabel="放大倍率" options={SCALE_OPTIONS} value={scale} itemClassName="text-xs" onChange={setScale} />
                    {isVideo && isAlready4kVideo ? <span className="text-[11px] text-base-content/55">保持 4K 重绘降噪</span> : null}
                  </div>
                )}

                {showImageDenoise || showVideoDenoise ? (
                  <div className="flex items-center gap-2">
                    <span className="shrink-0 text-xs font-medium text-base-content/75">降噪强度</span>
                    <SegmentedControl
                      layoutId="upscaler-denoise" ariaLabel="降噪强度"
                      options={showVideoDenoise ? (scale >= 4 ? VIDEO_DENOISE_4X_OPTIONS : VIDEO_DENOISE_OPTIONS) : IMAGE_DENOISE_OPTIONS}
                      value={effectiveDenoise} itemClassName="text-xs" onChange={setDenoise}
                    />
                  </div>
                ) : null}
              </div>

              <div className="ml-auto flex shrink-0 justify-end">
                <button
                  type="button" disabled={!isNative || isRunning || busy || downloading || !activeModel}
                  onClick={() => {
                    onClearError?.()
                    if (!activeModel?.installed) { onDownloadTargets?.([activeModel.id]); return }
                    onRunUpscale?.({
                      id: item.id, assetIndex: target?.assetIndex ?? null, modelId: activeModel.id, modelName: activeModel.name,
                      isRife: isRifeModel, isVideo, isScene: isSceneLayerMode, sceneMode: isSceneLayerCapable ? sceneMode : 'snapshot',
                      scale: isRifeModel ? 1 : scale, denoise: effectiveDenoise,
                    })
                  }}
                  className="btn btn-primary btn-sm h-9 shrink-0 gap-1.5 rounded-full px-5 text-xs"
                >
                  {activeModel?.installed ? <Lightning size={15} weight="fill" /> : <CloudArrowDown size={15} weight="bold" />}
                  <span>
                    {activeModel?.installed
                      ? isRifeModel ? `使用 ${activeModel.name} 开始 2× 补帧` : isSceneLayerMode ? `使用 ${activeModel.name} 逐层超分 2D (${scale}×)` : `使用 ${activeModel.name} 开始 ${scale}× 超分`
                      : `下载 ${activeModel?.name || '模型'} 后开始`}
                  </span>
                </button>
              </div>
            </div>
          </>
        )}
      </div>
    </ModalShell>
  )
}
