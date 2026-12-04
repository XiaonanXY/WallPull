import { useEffect, useId, useMemo, useRef, useState } from 'react'
import {
  ArrowCounterClockwise, CheckCircle, CloudArrowDown, Copy, Desktop, DownloadSimple, FilmStrip,
  FolderOpen, FolderPlus, Lightning, MagicWand, Plus, Sparkle, Stop, WarningCircle, X,
} from '@phosphor-icons/react'
import { clamp, formatBytes } from '../appConfig.js'
import { useToolboxTask } from '../hooks/useActivityStore.js'
import ImageCompareSlider from './ui/ImageCompareSlider.jsx'
import ModalShell from './ui/ModalShell.jsx'
import ParticleWorkStage from './ui/ParticleFileStage.jsx'
import SegmentedControl from './ui/SegmentedControl.jsx'
import SpringProgressBar from './ui/SpringProgressBar.jsx'

const IMAGE_ENGINE_OPTIONS = [
  { value: 'vulkan', label: 'Vulkan 极速引擎' },
  { value: 'onnx', label: 'DirectML 高画质引擎' },
]

const VIDEO_ENGINE_OPTIONS = [
  { value: 'vfast', label: '极速流畅引擎' },
  { value: 'vhq', label: '高画质专精引擎' },
]

const VIDEO_FAST_IDS = new Set([
  'video2x:anime4k-fast',
  'video2x:anime4k-gan',
  'vonnx:liveaction-span',
  'vonnx:nomos-compact',
  'video2x:rife-2x',
])

const VIDEO_HQ_IDS = new Set([
  'video2x:realesr-animevideo',
  'video2x:realcugan',
  'vonnx:animevideo-v3',
  'vonnx:clear-reality-span',
])

const SCALE_OPTIONS = [
  { value: 2, label: '2× 清晰' },
  { value: 4, label: '4× 极致' },
]

const IMAGE_DENOISE_OPTIONS = [
  { value: -1, label: '无降噪' },
  { value: 0, label: '保守' },
  { value: 2, label: '中度' },
  { value: 3, label: '强力去噪' },
]

const VIDEO_DENOISE_OPTIONS = [
  { value: 0, label: '保守' },
  { value: 1, label: '轻度' },
  { value: 2, label: '中度' },
  { value: 3, label: '强力去噪' },
]

const VIDEO_DENOISE_4X_OPTIONS = [
  { value: 0, label: '保守' },
  { value: 3, label: '强力去噪' },
]

const VIDEO_RESULT_VIEW_OPTIONS = [
  { value: 'video', label: '超分视频播放' },
  { value: 'compare', label: '首帧画质对比' },
]

export default function AiUpscaleDialog({
  target = null, // { item, assetIndex, src }
  runningTarget = null,
  isNative = false,
  upscalerState = { status: null, downloading: false, downloadProgress: null, downloadError: '', result: null, error: '', runningMeta: null },
  onRefreshStatus,
  onDownloadTargets,
  onCancelDownload,
  onImportCustom,
  onOpenModelsDir,
  onRunUpscale,
  onCancelUpscale,
  onSwitchToRunning,
  onSaveResult,
  onClearResult,
  onClearError,
  onClose,
}) {
  const item = target?.item
  const open = Boolean(item)
  const isVideo = item?.type === 'video'
  const titleId = useId()
  const { busy, progress: taskProgress, cancelling } = useToolboxTask()
  const isRunning = busy && taskProgress?.taskKind === 'upscale'
  const runningItemId = runningTarget?.item?.id ?? upscalerState?.runningMeta?.wallpaperId ?? null
  const isRunningThis = isRunning && (!runningItemId || runningItemId === item?.id)
  const isRunningOther = isRunning && Boolean(runningItemId) && runningItemId !== item?.id

  const [engineTab, setEngineTab] = useState(isVideo ? 'vfast' : 'vulkan')
  const [selectedModelId, setSelectedModelId] = useState(isVideo ? 'video2x:anime4k-fast' : 'vulkan:realcugan-pro')
  const [scale, setScale] = useState(isVideo ? 2 : 4)
  const [denoise, setDenoise] = useState(isVideo ? 0 : -1)
  const [videoResultView, setVideoResultView] = useState('video')

  const onRefreshStatusRef = useRef(onRefreshStatus)
  onRefreshStatusRef.current = onRefreshStatus
  const lastInitKeyRef = useRef('')

  // Sync defaults only when switching to a DIFFERENT wallpaper (never reset when reopening the same backgrounded job!)
  useEffect(() => {
    if (!open) return
    if (isNative) onRefreshStatusRef.current?.()
    const initKey = `${item?.id ?? ''}:${target?.assetIndex ?? ''}`
    if (lastInitKeyRef.current === initKey) return
    lastInitKeyRef.current = initKey
    setEngineTab(isVideo ? 'vfast' : 'vulkan')
    setSelectedModelId(isVideo ? 'video2x:anime4k-fast' : 'vulkan:realcugan-pro')
    setScale(isVideo ? 2 : 4)
    setDenoise(isVideo ? 0 : -1)
    setVideoResultView('video')
  }, [open, isVideo, item?.id, target?.assetIndex, isNative])

  const allModels = useMemo(() => upscalerState?.status?.models ?? [], [upscalerState?.status?.models])
  const scopedModels = useMemo(
    () => allModels.filter(m => (isVideo ? m.mediaKind === 'video' : m.mediaKind !== 'video')),
    [allModels, isVideo],
  )
  const engineModels = useMemo(() => {
    if (!isVideo) return scopedModels.filter(m => m.engine === engineTab)
    const set = engineTab === 'vhq' ? VIDEO_HQ_IDS : VIDEO_FAST_IDS
    return scopedModels.filter(m => set.has(m.id))
  }, [scopedModels, engineTab, isVideo])
  const engineAKey = isVideo ? 'video2x' : 'vulkan'
  const engineBKey = isVideo ? 'vonnx' : 'onnx'
  const groupAModels = useMemo(() => scopedModels.filter(m => m.engine === engineAKey && !m.custom), [scopedModels, engineAKey])
  const groupBModels = useMemo(() => scopedModels.filter(m => m.engine === engineBKey && !m.custom), [scopedModels, engineBKey])

  const allAInstalled = groupAModels.length > 0 && groupAModels.every(m => m.installed)
  const allBInstalled = groupBModels.length > 0 && groupBModels.every(m => m.installed)
  const allInstalled = allAInstalled && allBInstalled

  // Keep selectedModelId aligned with the active engine tab
  useEffect(() => {
    if (!engineModels.length) return
    const cur = engineModels.find(m => m.id === selectedModelId)
    if (!cur) {
      const firstInstalled = engineModels.find(m => m.installed) || engineModels[0]
      setSelectedModelId(firstInstalled.id)
    }
  }, [engineModels, selectedModelId])

  const activeModel = scopedModels.find(m => m.id === selectedModelId) || engineModels[0] || null
  const isRifeModel = activeModel?.id === 'video2x:rife-2x'
  const showImageDenoise = activeModel?.id === 'vulkan:realcugan-pro'
  const showVideoDenoise = activeModel?.id === 'video2x:realcugan'

  const rawResult = upscalerState?.result
  const result = rawResult && (!rawResult.wallpaperId || rawResult.wallpaperId === item?.id) ? rawResult : null
  const runMeta = upscalerState?.runningMeta
  const downloading = Boolean(upscalerState?.downloading)
  const dlProg = upscalerState?.downloadProgress
  const errText = upscalerState?.downloadError || upscalerState?.error || ''

  // Universal aspect-ratio fitting for EVERY wallpaper ratio (16:9, 16:10, 21:9, 32:9, 4:3, 1:1, 3:4, 9:16, 9:21)
  const mediaRatio = result?.width > 0 && result?.height > 0 ? clamp(result.width / result.height, 0.25, 4.5) : 16 / 9
  const maxPreviewH = mediaRatio < 0.85 ? 'min(54vh, 470px)' : 'min(50vh, 430px)'
  const adaptiveStageStyle = { maxWidth: `min(100%, calc(${maxPreviewH} * ${mediaRatio.toFixed(4)}))` }
  const canVideoCompare = Boolean(result?.isVideo && result?.beforeFrameUrl && result?.afterFrameUrl)
  const runIsRife = runMeta ? Boolean(runMeta.isRife) : isRifeModel
  const runModelName = runMeta?.modelName || activeModel?.name || (runIsRife ? 'RIFE' : 'AI 引擎')
  const runScale = runMeta?.scale || scale

  return (
    <ModalShell
      open={open}
      onClose={() => onClose?.()}
      dismissible
      priority={65}
      variant="wide"
      ariaLabelledBy={titleId}
      backdropClassName="z-65 bg-black/58 p-4 backdrop-blur-[3px]"
      panelClassName="flex max-h-[88vh] w-full max-w-[920px] flex-col overflow-hidden rounded-[24px] border border-base-300 bg-base-100 text-base-content shadow-2xl"
    >
      {/* Header */}
      <div className="flex shrink-0 items-center justify-between gap-3 border-b border-base-300/75 px-6 py-4">
        <div className="flex min-w-0 items-center gap-2.5">
          <span className="inline-flex h-9 w-9 shrink-0 items-center justify-center rounded-xl bg-primary/14 text-primary-ink">
            {isVideo ? <FilmStrip size={18} weight="fill" /> : <MagicWand size={18} weight="fill" />}
          </span>
          <div className="min-w-0">
            <h2 id={titleId} className="truncate text-base font-semibold tracking-tight">
              {isVideo ? '双引擎 AI 视频超分与补帧' : '双引擎 AI 专精超分修复'}
            </h2>
            {item?.title ? (
              <p className="truncate text-xs text-base-content/65">
                {item.title}
                {!isVideo && String(item?.originalType || '').toLowerCase() === 'scene' && target?.assetIndex == null
                  ? ' · 2D 动态场景实时合成帧'
                  : item.resolution ? ` · 原始 ${item.resolution}` : ''}
                {isVideo && item.duration ? ` · ${item.duration}` : ''}
              </p>
            ) : null}
          </div>
        </div>
        <div className="flex shrink-0 items-center gap-1.5">
          {!isVideo ? (
            <button
              type="button"
              disabled={!isNative || downloading}
              onClick={() => onImportCustom?.()}
              className="btn btn-ghost btn-xs h-7 gap-1 rounded-full px-2.5 text-xs"
            >
              <Plus size={12} weight="bold" />导入自定义模型
            </button>
          ) : null}
          <button
            type="button"
            disabled={!isNative}
            onClick={() => onOpenModelsDir?.()}
            className="btn btn-ghost btn-xs h-7 gap-1 rounded-full px-2.5 text-xs"
          >
            <FolderOpen size={12} weight="bold" />模型目录
          </button>
          <button
            type="button"
            aria-label={isRunningThis ? '关闭窗口并转到后台继续' : '关闭 AI 超分'}
            onClick={() => onClose?.()}
            className="btn btn-ghost btn-sm h-8 w-8 min-w-0 rounded-full px-0"
          >
            <X size={15} weight="bold" />
          </button>
        </div>
      </div>

      {/* Body */}
      <div className="wp-subtle-scroll min-h-0 flex-1 space-y-4 overflow-y-auto px-6 py-5">
        {/* Download Progress Banner */}
        {downloading ? (
          <div className="rounded-2xl border border-primary/25 bg-primary/8 p-4">
            <div className="flex items-center justify-between gap-3">
              <div className="min-w-0">
                <p className="truncate text-xs font-semibold text-base-content">
                  {dlProg?.currentItem || '正在连接下载源…'}
                  {dlProg?.totalItems > 1 ? ` (${(dlProg.completedItems || 0) + 1}/${dlProg.totalItems})` : ''}
                </p>
                <p className="mt-0.5 tabular-nums text-[11px] text-base-content/68">
                  {dlProg?.totalBytes > 0
                    ? `${formatBytes(dlProg.downloadedBytes)} / ${formatBytes(dlProg.totalBytes)} · ${Math.round(dlProg.percent || 0)}%`
                    : `${Math.round(dlProg?.percent || 0)}%`}
                </p>
              </div>
              <button
                type="button"
                onClick={() => onCancelDownload?.()}
                className="btn btn-xs btn-error btn-soft h-7 gap-1 rounded-full px-3 text-xs"
              >
                <Stop size={11} weight="fill" />取消下载
              </button>
            </div>
            <SpringProgressBar value={dlProg?.percent || 4} height={6} className="mt-2.5" />
          </div>
        ) : null}

        {errText ? (
          <div role="alert" className="flex items-start gap-2 rounded-xl border border-error/25 bg-error/10 px-3.5 py-2.5 text-xs text-error">
            <WarningCircle size={15} weight="fill" className="mt-0.5 shrink-0" />
            <span className="leading-relaxed">{errText}</span>
          </div>
        ) : null}

        {/* Result Compare / Video Playback Stage OR Active Particle Upscale Stage */}
        {isRunningOther ? (
          <div className="flex flex-wrap items-center justify-between gap-2.5 rounded-2xl border border-primary/25 bg-primary/8 px-4 py-3 text-xs">
            <span className="text-base-content/85">
              后台正在处理「{runningTarget?.item?.title || upscalerState?.runningMeta?.title || '另一张壁纸'}」，完成后即可开始新的超分任务
            </span>
            {runningTarget && onSwitchToRunning ? (
              <button
                type="button"
                onClick={() => onSwitchToRunning()}
                className="btn btn-xs btn-primary h-7 shrink-0 rounded-full px-3 text-[11px]"
              >
                查看当前进度
              </button>
            ) : null}
          </div>
        ) : null}

        {isRunningThis ? (
          <div className="space-y-3">
            <ParticleWorkStage
              ext={isVideo ? 'MP4' : 'PNG'}
              badgeLabel={runIsRife ? '2X FPS' : `${runScale}X`}
              status="active"
              progress={taskProgress?.overallPercent ?? null}
              heading={
                runIsRife
                  ? `正在使用 ${runModelName} 进行 2× AI 补帧…`
                  : `正在使用 ${runModelName} 进行 ${runScale}× ${isVideo ? '高清视频渲染' : '超分重建'}…`
              }
              subtitle={taskProgress?.message || '显卡加速渲染中，你可以随时关闭窗口去浏览其他壁纸'}
              cancellable={taskProgress?.cancellable !== false}
              cancelling={cancelling}
              onCancel={onCancelUpscale}
            />
            <div className="flex flex-wrap items-center justify-between gap-2 rounded-xl border border-base-300/75 bg-base-200/45 px-3.5 py-2 text-xs text-base-content/72">
              <span>关闭窗口不会中断渲染，右下角会实时显示进度并在完成后常驻提醒</span>
              <button
                type="button"
                onClick={() => onClose?.()}
                className="btn btn-xs wp-action-btn h-7 shrink-0 rounded-full px-3 text-[11px]"
              >
                转到后台继续
              </button>
            </div>
          </div>
        ) : result?.previewUrl ? (
          <div className="space-y-3.5 rounded-2xl border border-base-300/80 bg-base-200/42 p-4">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <div className="flex min-w-0 flex-wrap items-center gap-2 text-xs">
                <span className="inline-flex shrink-0 items-center gap-1 rounded-full bg-emerald-500/14 px-2.5 py-0.5 font-semibold text-emerald-700 dark:text-emerald-300">
                  <CheckCircle size={13} weight="fill" />{result.isVideo ? '视频处理完成' : '超分完成'}
                </span>
                <span className="font-medium tabular-nums">
                  {result.origWidth} × {result.origHeight} → {result.width} × {result.height}
                </span>
                <span className="text-base-content/62 tabular-nums">
                  · {result.engineLabel} · {result.modelName}
                  {result.fps ? ` · ${result.fps}fps` : ''}
                  {` · ${(result.elapsedMs / 1000).toFixed(1)}s · ${formatBytes(result.fileSize)}`}
                </span>
              </div>
              {canVideoCompare ? (
                <SegmentedControl
                  layoutId="upscaler-video-result-view"
                  ariaLabel="切换视频播放或首帧对比"
                  options={VIDEO_RESULT_VIEW_OPTIONS}
                  value={videoResultView}
                  itemClassName="text-[11px]"
                  onChange={setVideoResultView}
                />
              ) : null}
            </div>

            {/* Universal aspect-ratio adaptive stage (zero black pillarbox for ANY aspect ratio!) */}
            <div className="flex w-full justify-center">
              <div className="w-full" style={adaptiveStageStyle}>
                {result.isVideo && videoResultView === 'video' ? (
                  <video
                    key={result.previewUrl}
                    src={result.previewUrl}
                    controls
                    autoPlay
                    loop
                    muted
                    playsInline
                    style={{ aspectRatio: `${result.width || 16} / ${result.height || 9}` }}
                    className="block w-full rounded-2xl border border-base-300/80 bg-black object-contain shadow-sm"
                  />
                ) : (
                  <ImageCompareSlider
                    beforeSrc={
                      result.isVideo
                        ? result.beforeFrameUrl
                        : (result.origPreviewUrl || target?.src || item?.mediaUrl || item?.previewUrl)
                    }
                    afterSrc={result.isVideo ? result.afterFrameUrl : result.previewUrl}
                    beforeLabel={`原图 ${result.origWidth}×${result.origHeight}`}
                    afterLabel={`AI 超分 ${result.width}×${result.height}`}
                    aspectRatio={`${result.width || 16} / ${result.height || 9}`}
                    surfaceClassName="border-base-300/80 bg-base-200/50"
                  />
                )}
              </div>
            </div>

            <div className="flex flex-wrap items-center justify-between gap-2 pt-0.5">
              <button
                type="button"
                onClick={() => onClearResult?.()}
                className="btn btn-ghost btn-sm h-8 gap-1 rounded-full px-3 text-xs"
              >
                <ArrowCounterClockwise size={13} weight="bold" />换模型重跑
              </button>
              <div className="flex flex-wrap items-center justify-end gap-2">
                {result.isVideo ? (
                  <>
                    <button type="button" className="btn btn-ghost btn-sm h-8 gap-1 rounded-full px-3 text-xs" onClick={() => onSaveResult?.({ outputPath: result.outputPath, mode: 'open-folder', title: item?.title })}>
                      <FolderOpen size={13} weight="bold" />打开文件位置
                    </button>
                    <button type="button" className="btn btn-sm wp-action-btn h-8 gap-1 rounded-full px-3.5 text-xs" onClick={() => onSaveResult?.({ outputPath: result.outputPath, mode: 'import-library', title: item?.title })}>
                      <FolderPlus size={13} weight="bold" />收入壁纸库
                    </button>
                    <button type="button" className="btn btn-primary btn-sm h-8 gap-1 rounded-full px-4 text-xs" onClick={() => onSaveResult?.({ outputPath: result.outputPath, mode: 'save-as', title: item?.title })}>
                      <DownloadSimple size={13} weight="bold" />另存为 MP4
                    </button>
                  </>
                ) : (
                  <>
                    <button type="button" className="btn btn-ghost btn-sm h-8 gap-1 rounded-full px-3 text-xs" onClick={() => onSaveResult?.({ outputPath: result.outputPath, mode: 'copy', title: item?.title })}>
                      <Copy size={13} weight="bold" />复制高清图
                    </button>
                    <button type="button" className="btn btn-ghost btn-sm h-8 gap-1 rounded-full px-3 text-xs" onClick={() => onSaveResult?.({ outputPath: result.outputPath, mode: 'set-desktop', title: item?.title })}>
                      <Desktop size={13} weight="bold" />设为桌面
                    </button>
                    <button type="button" className="btn btn-sm wp-action-btn h-8 gap-1 rounded-full px-3.5 text-xs" onClick={() => onSaveResult?.({ outputPath: result.outputPath, mode: 'import-library', title: item?.title })}>
                      <FolderPlus size={13} weight="bold" />收入壁纸库
                    </button>
                    <button type="button" className="btn btn-primary btn-sm h-8 gap-1 rounded-full px-4 text-xs" onClick={() => onSaveResult?.({ outputPath: result.outputPath, mode: 'save-as', title: item?.title })}>
                      <DownloadSimple size={13} weight="bold" />另存为 PNG
                    </button>
                  </>
                )}
              </div>
            </div>
          </div>
        ) : (
          <>
            {/* Engine Switcher + Batch Download Choice */}
            <div className="flex flex-wrap items-center justify-between gap-3 rounded-2xl border border-base-300/75 bg-base-200/38 px-4 py-3">
              <SegmentedControl
                layoutId={isVideo ? 'upscaler-video-engine-tab' : 'upscaler-engine-tab'}
                ariaLabel="选择超分引擎"
                options={isVideo ? VIDEO_ENGINE_OPTIONS : IMAGE_ENGINE_OPTIONS}
                value={engineTab}
                itemClassName="text-xs"
                onChange={v => { onClearError?.(); setEngineTab(v) }}
              />

              <div className="flex flex-wrap items-center gap-1.5">
                {!allAInstalled ? (
                  <button
                    type="button"
                    disabled={!isNative || downloading}
                    onClick={() => onDownloadTargets?.([isVideo ? 'engine:video2x' : 'engine:vulkan'])}
                    className="btn btn-xs wp-action-btn h-7 gap-1 rounded-full px-3 text-[11px]"
                  >
                    <CloudArrowDown size={13} weight="bold" />{isVideo ? '仅下 Video2X 引擎' : '仅下 Vulkan 套件'}
                  </button>
                ) : null}
                {!allBInstalled ? (
                  <button
                    type="button"
                    disabled={!isNative || downloading}
                    onClick={() => onDownloadTargets?.([isVideo ? 'engine:vonnx' : 'engine:onnx'])}
                    className="btn btn-xs wp-action-btn h-7 gap-1 rounded-full px-3 text-[11px]"
                  >
                    <CloudArrowDown size={13} weight="bold" />{isVideo ? '仅下 ONNX 视频套件' : '仅下 ONNX 套件'}
                  </button>
                ) : null}
                {!allInstalled ? (
                  <button
                    type="button"
                    disabled={!isNative || downloading}
                    onClick={() => onDownloadTargets?.([isVideo ? 'video:all' : 'all'])}
                    className="btn btn-primary btn-xs h-7 gap-1 rounded-full px-3 text-[11px]"
                  >
                    <Sparkle size={12} weight="fill" />{isVideo ? '两个视频引擎全部下载' : '两个引擎全部下载'}
                  </button>
                ) : (
                  <span className="inline-flex items-center gap-1 rounded-full bg-emerald-500/12 px-2.5 py-1 text-[11px] font-medium text-emerald-700 dark:text-emerald-300">
                    <CheckCircle size={12} weight="fill" />{isVideo ? '双视频引擎已全部就绪' : '双引擎专精模型已全部就绪'}
                  </span>
                )}
              </div>
            </div>

            {/* Specialist Model Cards Grid */}
            <div className="grid grid-cols-1 gap-2.5 sm:grid-cols-2">
              {engineModels.map(m => {
                const active = m.id === selectedModelId
                const pillClass =
                  m.engine === 'vulkan'
                    ? 'bg-sky-500/14 text-sky-700 dark:text-sky-300'
                    : m.engine === 'video2x'
                      ? 'bg-amber-500/14 text-amber-700 dark:text-amber-300'
                      : 'bg-violet-500/14 text-violet-700 dark:text-violet-300'
                return (
                  <div
                    key={m.id}
                    role="button"
                    tabIndex={0}
                    onClick={() => {
                      onClearError?.()
                      setSelectedModelId(m.id)
                      if (m.id === 'video2x:realcugan' && denoise < 0) setDenoise(0)
                    }}
                    onKeyDown={e => {
                      if (e.key === 'Enter' || e.key === ' ') {
                        e.preventDefault()
                        onClearError?.()
                        setSelectedModelId(m.id)
                        if (m.id === 'video2x:realcugan' && denoise < 0) setDenoise(0)
                      }
                    }}
                    className={`flex cursor-pointer flex-col justify-between gap-2.5 rounded-2xl border p-3.5 text-left transition ${
                      active
                        ? 'border-primary bg-primary/8'
                        : 'border-base-300/80 bg-base-100 hover:border-base-content/25'
                    }`}
                  >
                    <div className="space-y-1">
                      <div className="flex items-center justify-between gap-2">
                        <div className="flex min-w-0 items-center gap-1.5">
                          <span className="truncate text-sm font-semibold">{m.name}</span>
                          <span className={`shrink-0 rounded-md px-1.5 py-0.5 text-[10px] font-semibold ${pillClass}`}>
                            {m.specialty}
                          </span>
                        </div>
                        {m.installed ? (
                          <span className="inline-flex shrink-0 items-center gap-1 text-[11px] font-medium text-emerald-600 dark:text-emerald-400">
                            <CheckCircle size={13} weight="fill" />已就绪
                          </span>
                        ) : (
                          <button
                            type="button"
                            disabled={!isNative || downloading}
                            onClick={e => { e.stopPropagation(); onDownloadTargets?.([m.id]) }}
                            className="btn btn-xs btn-primary h-6 shrink-0 gap-1 rounded-full px-2.5 text-[10.5px]"
                          >
                            <CloudArrowDown size={11} weight="bold" />下载 ({m.sizeMb}MB)
                          </button>
                        )}
                      </div>
                      <p className="text-xs leading-relaxed text-base-content/66">{m.description}</p>
                    </div>
                  </div>
                )
              })}
            </div>

            {/* Scale / Denoise Options + Run CTA (CTA always anchored bottom-right) */}
            <div className="flex flex-wrap items-center gap-3 rounded-2xl border border-base-300/75 bg-base-200/42 px-4 py-3">
              <div className="flex flex-wrap items-center gap-3">
                {isRifeModel ? (
                  <span className="inline-flex items-center gap-1.5 rounded-full bg-amber-500/12 px-3 py-1 text-xs font-medium text-amber-700 dark:text-amber-300">
                    自动 2× 光流补帧 · 保持原始画幅与音频
                  </span>
                ) : (
                  <div className="flex items-center gap-2">
                    <span className="shrink-0 text-xs font-medium text-base-content/75">放大倍率</span>
                    <SegmentedControl
                      layoutId="upscaler-scale"
                      ariaLabel="放大倍率"
                      options={SCALE_OPTIONS}
                      value={scale}
                      itemClassName="text-xs"
                      onChange={setScale}
                    />
                    {isVideo ? (
                      <span className="text-[11px] text-base-content/55">最高自动约束 4K</span>
                    ) : null}
                  </div>
                )}

                {showImageDenoise || showVideoDenoise ? (
                  <div className="flex items-center gap-2">
                    <span className="shrink-0 text-xs font-medium text-base-content/75">降噪强度</span>
                    <SegmentedControl
                      layoutId="upscaler-denoise"
                      ariaLabel="降噪强度"
                      options={showVideoDenoise ? (scale >= 4 ? VIDEO_DENOISE_4X_OPTIONS : VIDEO_DENOISE_OPTIONS) : IMAGE_DENOISE_OPTIONS}
                      value={showVideoDenoise ? (scale >= 4 ? (denoise >= 2 ? 3 : 0) : Math.max(0, denoise)) : denoise}
                      itemClassName="text-xs"
                      onChange={setDenoise}
                    />
                  </div>
                ) : null}
              </div>

              <div className="ml-auto flex shrink-0 justify-end">
                <button
                  type="button"
                  disabled={!isNative || isRunning || busy || downloading || !activeModel}
                  onClick={() => {
                    onClearError?.()
                    if (!activeModel?.installed) {
                      onDownloadTargets?.([activeModel.id])
                      return
                    }
                    onRunUpscale?.({
                      id: item.id,
                      assetIndex: target?.assetIndex ?? null,
                      modelId: activeModel.id,
                      modelName: activeModel.name,
                      isRife: isRifeModel,
                      isVideo,
                      scale: isRifeModel ? 1 : scale,
                      denoise: showVideoDenoise ? (scale >= 4 ? (denoise >= 2 ? 3 : 0) : Math.max(0, denoise)) : denoise,
                    })
                  }}
                  className="btn btn-primary btn-sm h-9 shrink-0 gap-1.5 rounded-full px-5 text-xs"
                >
                  {activeModel?.installed ? <Lightning size={15} weight="fill" /> : <CloudArrowDown size={15} weight="bold" />}
                  <span>
                    {activeModel?.installed
                      ? isRifeModel
                        ? `使用 ${activeModel.name} 开始 2× 补帧`
                        : `使用 ${activeModel.name} 开始 ${scale}× 超分`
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
