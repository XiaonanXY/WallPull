import { useEffect, useMemo, useRef, useState } from 'react'
import { AnimatePresence, LayoutGroup, motion } from 'motion/react'
import {
  ArrowsLeftRight, Check, CheckCircle, CloudArrowDown, FilmStrip, FolderOpen, HardDrive, Image as ImageIcon,
  Lightning, MagicWand, MagnifyingGlass, MusicNotes, Package, Plus, ShieldWarning, SlidersHorizontal,
  Sparkle, Stop, StopCircle, Toolbox, Trash, Vault, X,
} from '@phosphor-icons/react'
import { clamp, formatBytes, getMediaFormatTone, inferExtFromTask, isLocalImportedWorkshop } from '../appConfig.js'
import { useToolboxTask, useUpscalerDownloadProgress } from '../hooks/useActivityStore.js'
import { useI18n } from '../i18n/index.jsx'
import { arcMotion } from './arc/arcMotion.js'
import FfmpegStatusBanner from './ui/FfmpegStatusBanner.jsx'
import ParticleWorkStage from './ui/ParticleFileStage.jsx'
import SegmentedControl from './ui/SegmentedControl.jsx'
import SidebarModalShell from './ui/SidebarModalShell.jsx'
import SpringProgressBar from './ui/SpringProgressBar.jsx'

export default function SuperToolboxDialog({
  open, onCancelTask, onClose, wallpapers = [], favoriteIds = [], toolboxFiles = [], setToolboxFiles,
  migrationStatus = null, settings = {}, persistSettings, isNative, sendNativeMessage,
  onOpenDuplicates, onOpenWorkshopHealth, upscalerState = null, ffmpegStatus = null,
}) {
  const { t } = useI18n()
  const { busy, progress: taskProgress, cancelling } = useToolboxTask()
  const dlStreamProg = useUpscalerDownloadProgress()
  const [sidebarTab, setSidebarTab] = useState('format')
  const [upscalerKindTab, setUpscalerKindTab] = useState('video')
  const [targetFormat, setTargetFormat] = useState('png')
  const [selectedVideoIds, setSelectedVideoIds] = useState([])
  const [recentDoneKind, setRecentDoneKind] = useState(null)
  const prevTaskRef = useRef({ kind: null, cancelling: false })

  useEffect(() => {
    if (open && isNative) {
      sendNativeMessage('toolbox.migration.status', {})
      sendNativeMessage('upscaler.status.request', {})
    }
  }, [isNative, open, sendNativeMessage])

  const archivableIds = useMemo(
    () => new Set(wallpapers.filter(w => !isLocalImportedWorkshop(w.workshopId) && !w.isWeLocalProject).map(w => w.id)),
    [wallpapers],
  )
  const liveFavoriteIds = useMemo(() => favoriteIds.filter(id => archivableIds.has(id)), [archivableIds, favoriteIds])
  const archivedSet = useMemo(() => new Set(wallpapers.filter(w => w.isArchivedOffline || w.isVaultOnly).map(w => w.id)), [wallpapers])
  const unarchivedFavoriteIds = useMemo(() => liveFavoriteIds.filter(id => !archivedSet.has(id)), [archivedSet, liveFavoriteIds])
  const archivedFavoriteCount = liveFavoriteIds.length - unarchivedFavoriteIds.length
  const lastKindRef = useRef(null)
  if (!busy) lastKindRef.current = null
  else if (taskProgress?.taskKind && taskProgress.taskKind !== 'cancelling') lastKindRef.current = taskProgress.taskKind
  const activeTaskKind = busy ? (taskProgress?.taskKind === 'cancelling' ? lastKindRef.current : taskProgress?.taskKind) || null : null

  useEffect(() => {
    const prev = prevTaskRef.current
    prevTaskRef.current = { kind: activeTaskKind, cancelling }
    if (open && !activeTaskKind && (prev.kind === 'convert' || prev.kind === 'unpack') && !prev.cancelling) {
      setRecentDoneKind(prev.kind)
      const timer = globalThis.setTimeout(() => setRecentDoneKind(cur => (cur === prev.kind ? null : cur)), 2800)
      return () => globalThis.clearTimeout(timer)
    }
    if (activeTaskKind) setRecentDoneKind(null)
    return undefined
  }, [activeTaskKind, cancelling, open])

  useEffect(() => { if (!open) setRecentDoneKind(null) }, [open])

  const suppressTopBanner =
    (sidebarTab === 'unpack' && activeTaskKind === 'unpack') ||
    (sidebarTab === 'format' && activeTaskKind === 'convert')

  const largeVideos = useMemo(
    () =>
      wallpapers
        .filter(w => w.type === 'video' && (w.fileSize || 0) >= 35 * 1024 * 1024 && (typeof w.isSlimmableMp4 === 'boolean' ? w.isSlimmableMp4 : (w.mediaUrl || '').split('?')[0].toLowerCase().endsWith('.mp4')))
        .sort((a, b) => (b.fileSize || 0) - (a.fileSize || 0))
        .slice(0, 12),
    [wallpapers],
  )

  const activeVideoIds = useMemo(() => {
    const valid = new Set(largeVideos.map(v => v.id))
    return selectedVideoIds.filter(id => valid.has(id))
  }, [largeVideos, selectedVideoIds])
  const allVideosSelected = largeVideos.length > 0 && largeVideos.every(v => activeVideoIds.includes(v.id))

  const localizedSections = useMemo(() => ([
    { id: 'format', label: t.tbFormatLabel, subtitle: t.tbFormatSub, icon: ArrowsLeftRight },
    { id: 'cleanup', label: t.tbCleanupLabel, subtitle: t.tbCleanupSub, icon: SlidersHorizontal },
    { id: 'archive', label: t.tbArchiveLabel, subtitle: t.tbArchiveSub, icon: Vault },
    { id: 'unpack', label: t.tbUnpackLabel, subtitle: t.tbUnpackSub, icon: Package },
    { id: 'upscaler', label: t.tbUpscalerLabel, subtitle: t.tbUpscalerSub, icon: MagicWand },
  ]), [t])

  const localizedFormatGroups = useMemo(() => ([
    { heading: t.tbFmtImage, items: [{ value: 'png', label: 'PNG' }, { value: 'jpg', label: 'JPG' }, { value: 'webp', label: 'WebP' }, { value: 'avif', label: 'AVIF' }, { value: 'ico', label: 'ICO' }] },
    { heading: t.tbFmtVideo, items: [{ value: 'mp4', label: 'MP4 H.264' }, { value: 'mp4-h265', label: 'MP4 H.265' }, { value: 'gif', label: 'GIF' }, { value: 'mute-mp4', label: 'Mute MP4' }] },
    { heading: t.tbFmtAudio, items: [{ value: 'mp3', label: 'MP3' }, { value: 'flac', label: 'FLAC' }, { value: 'wav', label: 'WAV' }, { value: 'ogg', label: 'OGG' }] },
  ]), [t])

  const archiveButtonLabel =
    activeTaskKind === 'archive' ? t.tbArchiveRunning
      : liveFavoriteIds.length > 0 && unarchivedFavoriteIds.length === 0 ? t.tbArchiveAllDone
      : archivedFavoriteCount > 0 ? t.tbArchiveNew(unarchivedFavoriteIds.length)
      : t.tbArchiveAll(liveFavoriteIds.length)

  return (
    <SidebarModalShell
      open={Boolean(open)} onClose={onClose} priority={50}
      ariaLabel={t.tbTitle} closeAriaLabel={t.tbCloseAria} navAriaLabel={t.tbNavAria} pillLayoutId="toolbox-sidebar-active-pill"
      panelClassName="h-[min(86vh,556px)] w-full max-w-[880px]" sidebarClassName="md:w-[200px]" bodyClassName="px-6 py-4"
      sections={localizedSections} activeSection={sidebarTab} onSelectSection={setSidebarTab}
      topBanner={
        <>
          {ffmpegStatus && !ffmpegStatus.available ? (
            <div className="shrink-0 border-b border-base-300/60 px-6 py-2.5">
              <FfmpegStatusBanner
                compact status={ffmpegStatus} isNative={isNative}
                onDownload={() => sendNativeMessage('ffmpeg.download.request', {})}
                onCancelDownload={() => sendNativeMessage('ffmpeg.download.cancel', {})}
                onRefresh={() => sendNativeMessage('ffmpeg.status.request', {})}
                onOpenToolsDir={() => sendNativeMessage('ffmpeg.open-tools-dir.request', {})}
                onPickExe={() => sendNativeMessage('ffmpeg.pick-exe.request', {})}
                onClearCustom={() => sendNativeMessage('ffmpeg.clear-custom.request', {})}
              />
            </div>
          ) : null}
          <AnimatePresence initial={false}>
            {busy && taskProgress && !suppressTopBanner ? (() => {
              const pct = Number.isFinite(taskProgress.filePercent)
                ? clamp(taskProgress.filePercent, 0, 100)
                : Number.isFinite(taskProgress.overallPercent)
                  ? clamp(taskProgress.overallPercent, 0, 100)
                  : null
              const savedLabel = Number(taskProgress.savedBytes) > 0 ? formatBytes(taskProgress.savedBytes) : null
              const etaSecs = Number.isFinite(taskProgress.etaSeconds) && taskProgress.etaSeconds > 0 ? Math.round(taskProgress.etaSeconds) : 0
              const etaLabel = etaSecs > 0 ? (etaSecs < 60 ? `剩余约 ${etaSecs} 秒` : `剩余约 ${Math.floor(etaSecs / 60)} 分${etaSecs % 60 > 0 ? ` ${etaSecs % 60} 秒` : '钟'}`) : null
              return (
                <motion.div initial={{ opacity: 0, height: 0 }} animate={{ opacity: 1, height: 'auto' }} exit={{ opacity: 0, height: 0 }} transition={{ duration: 0.2, ease: [0.22, 1, 0.36, 1] }} className="shrink-0 overflow-hidden border-b border-base-300/60 bg-base-200/35 px-6">
                  <div className="py-3">
                    <div className="rounded-xl border border-base-300/80 bg-base-100 px-3.5 py-2.5">
                      <div role="status" aria-live="polite" className="space-y-2">
                        <div className="flex flex-wrap items-center justify-between gap-2.5">
                          <div className="flex min-w-0 flex-1 items-center gap-2">
                            <span className="h-2 w-2 shrink-0 rounded-full bg-primary animate-pulse" aria-hidden="true" />
                            <span className="truncate text-xs font-medium text-base-content">{taskProgress.message || t.tbProcessing}</span>
                            {savedLabel ? <span className="shrink-0 rounded-full bg-emerald-500/12 px-2 py-0.5 text-[11px] font-semibold tabular-nums text-emerald-600 dark:text-emerald-400">{t.tbSavedSpace(savedLabel)}</span> : null}
                          </div>
                          <div className="flex shrink-0 items-center gap-2">
                            {etaLabel ? <span className="text-[11px] tabular-nums text-base-content/55">{etaLabel}</span> : null}
                            {pct !== null ? <span className="text-xs font-semibold tabular-nums text-primary-ink">{Math.round(pct)}%</span> : null}
                            {onCancelTask && taskProgress.cancellable === true ? (
                              <button type="button" disabled={cancelling} onClick={onCancelTask} className="btn btn-ghost btn-xs h-6.5 gap-1 rounded-full px-2 text-error hover:bg-error/10">
                                <StopCircle size={13} weight="fill" />
                                <span>{cancelling ? t.tbStopping : t.tbStop}</span>
                              </button>
                            ) : null}
                          </div>
                        </div>
                        <SpringProgressBar value={pct} height={4} />
                      </div>
                    </div>
                  </div>
                </motion.div>
              )
            })() : null}
          </AnimatePresence>
        </>
      }
      sidebarHeader={
        <div className="flex items-center gap-2.5 px-5 pt-5 pb-3">
          <span className="inline-flex h-7 w-7 items-center justify-center rounded-lg bg-primary/14 text-primary-ink"><Toolbox size={16} weight="fill" /></span>
          <h2 className="text-[17px] font-semibold">{t.tbTitle}</h2>
        </div>
      }
      renderSectionAccessory={(sec, active) => {
        const count = sec.id === 'archive' ? liveFavoriteIds.length : sec.id === 'cleanup' ? largeVideos.length : sec.id === 'format' ? toolboxFiles.length : 0
        return count > 0 ? <span className={`relative z-10 rounded-full px-1.5 py-0.5 text-[11px] leading-none tabular-nums ${active ? 'bg-primary-content/20 text-primary-content' : 'bg-base-300/75 text-base-content/70'}`}>{count}</span> : null
      }}
    >
      {sidebarTab === 'format' ? (
        <div className="space-y-3.5 rounded-2xl border border-base-300/75 bg-base-200/42 p-5">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <h3 className="flex items-center gap-2 text-sm font-semibold"><ArrowsLeftRight size={16} weight="bold" className="text-primary-ink" />{t.tbFmtBatchTitle}</h3>
            <div className="flex items-center gap-1.5">
              {toolboxFiles.length > 0 ? <button type="button" className="btn btn-ghost btn-xs" onClick={() => setToolboxFiles([])}><Trash size={13} />{t.tbClear}</button> : null}
              <button type="button" className="btn btn-primary btn-xs rounded-full px-3" disabled={!isNative} onClick={() => sendNativeMessage('toolbox.media.pick', {})}><FolderOpen size={13} weight="bold" />{t.tbAddFiles}</button>
            </div>
          </div>

          <div className="grid grid-cols-1 gap-3.5 lg:grid-cols-12">
            <div className="lg:col-span-4">
              {activeTaskKind === 'convert' || recentDoneKind === 'convert' ? (
                <ParticleWorkStage
                  compact
                  ext={inferExtFromTask(taskProgress?.message, 'convert', targetFormat)}
                  status={activeTaskKind === 'convert' ? 'active' : 'done'}
                  progress={activeTaskKind === 'convert' ? taskProgress?.overallPercent ?? null : 100}
                  heading={activeTaskKind === 'convert' ? t.tbConverting : t.tbConverted}
                  subtitle={activeTaskKind === 'convert'
                    ? (taskProgress?.message || t.tbConvertingSub)
                    : t.tbConvertedSub}
                  cancellable={taskProgress?.cancellable !== false}
                  cancelling={cancelling}
                  onCancel={onCancelTask}
                />
              ) : !toolboxFiles.length ? (
                <div className="flex h-full min-h-40 flex-col items-center justify-center gap-3 rounded-xl border border-dashed border-base-300 bg-base-100/65 px-3 py-5 text-center">
                  <div className="flex items-center justify-center gap-1 whitespace-nowrap">
                    <span className="inline-flex shrink-0 items-center gap-1 rounded-full bg-sky-500/12 px-2 py-1 text-[11px] font-medium whitespace-nowrap text-sky-600 dark:text-sky-300"><ImageIcon size={12} weight="duotone" />{t.mediaImage}</span>
                    <span className="inline-flex shrink-0 items-center gap-1 rounded-full bg-violet-500/12 px-2 py-1 text-[11px] font-medium whitespace-nowrap text-violet-600 dark:text-violet-300"><FilmStrip size={12} weight="duotone" />{t.mediaVideo}</span>
                    <span className="inline-flex shrink-0 items-center gap-1 rounded-full bg-rose-500/12 px-2 py-1 text-[11px] font-medium whitespace-nowrap text-rose-600 dark:text-rose-300"><MusicNotes size={12} weight="duotone" />{t.mediaAudio}</span>
                  </div>
                  <div className="space-y-0.5">
                    <p className="text-xs font-semibold text-base-content">{t.tbAddLocal}</p>
                    <p className="text-[11px] text-base-content/62">{t.tbAddLocalSub}</p>
                  </div>
                  <button type="button" disabled={!isNative} onClick={() => sendNativeMessage('toolbox.media.pick', {})} className="btn btn-xs wp-action-btn h-7 gap-1 rounded-full px-3 text-[11px]">
                    <FolderOpen size={12} weight="bold" />{t.tbPickLocal}
                  </button>
                </div>
              ) : (
                <div className="min-h-48 rounded-xl border border-dashed border-base-300 bg-base-100/60 p-3">
                  <ul className="wp-subtle-scroll max-h-48 space-y-1.5 overflow-y-auto pr-1">
                    {toolboxFiles.map(file => {
                      const extTone = getMediaFormatTone(file.ext)
                      return (
                        <li key={file.path} className="flex items-center justify-between gap-2 rounded-lg border border-base-300/70 bg-base-100 px-3 py-1.5 text-xs">
                          <span className="truncate font-medium">{file.name}</span>
                          <div className="flex shrink-0 items-center gap-2 text-base-content/68">
                            <span className={`rounded-md px-1.5 py-0.5 text-[10px] font-semibold uppercase ${extTone.badgeClass}`}>{file.ext}</span>
                            <span className="tabular-nums">{formatBytes(file.size)}</span>
                            <button type="button" aria-label={`移除 ${file.name}`} onClick={() => setToolboxFiles(prev => prev.filter(f => f.path !== file.path))} className="inline-flex h-5 w-5 items-center justify-center rounded-full text-base-content/68 hover:bg-base-content/10 hover:text-error"><X size={11} weight="bold" /></button>
                          </div>
                        </li>
                      )
                    })}
                  </ul>
                </div>
              )}
            </div>

            <div className="space-y-3 lg:col-span-8">
              <LayoutGroup id="toolbox-format-pill">
                <div className="space-y-2.5 rounded-xl border border-base-300/70 bg-base-100/60 p-3">
                  {localizedFormatGroups.map(group => (
                    <div key={group.heading} className="space-y-1.5">
                      <p className="text-[11px] font-semibold text-base-content/68">{group.heading}</p>
                      <div className="wv-segmented w-fit max-w-full flex-nowrap overflow-x-auto" role="group" aria-label={group.heading}>
                        {group.items.map(opt => {
                          const active = targetFormat === opt.value
                          return (
                            <button
                              key={opt.value}
                              type="button"
                              aria-pressed={active}
                              onClick={() => setTargetFormat(opt.value)}
                              className="wv-segmented__item px-2.5 text-xs"
                            >
                              {active ? (
                                <motion.span
                                  layoutId="toolbox-format-pill"
                                  transition={arcMotion.spring.snappy}
                                  aria-hidden="true"
                                  className="wv-segmented__pill"
                                />
                              ) : null}
                              <span className="relative z-10 whitespace-nowrap">{opt.label}</span>
                            </button>
                          )
                        })}
                      </div>
                    </div>
                  ))}
                </div>
              </LayoutGroup>
              <div className="flex items-center justify-end gap-2">
                <button
                  type="button" className="btn btn-primary btn-sm gap-1.5 px-5" disabled={!isNative || busy || !toolboxFiles.length}
                  onClick={() => sendNativeMessage('toolbox.media.convert', { paths: toolboxFiles.map(f => f.path), targetFormat, stripMetadata: true, trimTransparency: false })}
                >
                  {activeTaskKind === 'convert' ? <span className="loading loading-spinner loading-xs" /> : <Lightning size={15} weight="fill" />}
                  {activeTaskKind === 'convert' ? t.tbConvertingBtn : t.tbStartConvert(toolboxFiles.length)}
                </button>
              </div>
            </div>
          </div>
        </div>
      ) : null}

      {sidebarTab === 'upscaler' ? (() => {
        const models = upscalerState?.status?.models ?? []
        const downloading = Boolean(upscalerState?.downloading)
        const dlProg = dlStreamProg || upscalerState?.downloadProgress
        const isVideoKind = upscalerKindTab === 'video'
        const imgVk = models.filter(m => m.engine === 'vulkan')
        const imgOnnx = models.filter(m => m.engine === 'onnx')
        const vidV2x = models.filter(m => m.engine === 'video2x')
        const vidOnnx = models.filter(m => m.engine === 'vonnx')
        const vidAll = models.filter(m => m.mediaKind === 'video')
        const vidFastIds = new Set(['video2x:anime4k-fast', 'video2x:anime4k-gan', 'vonnx:liveaction-span', 'vonnx:nomos-compact', 'video2x:rife-2x'])
        const vidFast = vidAll.filter(m => vidFastIds.has(m.id))
        const vidHq = vidAll.filter(m => !vidFastIds.has(m.id))

        const groups = isVideoKind
          ? [
              { heading: t.tbFastGroup, list: vidFast, pill: 'bg-amber-500/14 text-amber-700 dark:text-amber-300' },
              { heading: t.tbHqGroup, list: vidHq, pill: 'bg-violet-500/14 text-violet-700 dark:text-violet-300' },
            ]
          : [
              { heading: t.tbVulkanGroup, list: imgVk, pill: 'bg-sky-500/14 text-sky-700 dark:text-sky-300' },
              { heading: t.tbOnnxGroup, list: imgOnnx, pill: 'bg-violet-500/14 text-violet-700 dark:text-violet-300' },
            ]

        const grpA = (isVideoKind ? vidV2x : imgVk).filter(m => !m.custom)
        const grpB = (isVideoKind ? vidOnnx : imgOnnx).filter(m => !m.custom)
        const allAReady = grpA.length > 0 && grpA.every(m => m.installed)
        const allBReady = grpB.length > 0 && grpB.every(m => m.installed)
        const allReady = allAReady && allBReady
        return (
          <div className="space-y-3">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <SegmentedControl
                layoutId="toolbox-upscaler-kind"
                ariaLabel={t.tbUpscalerLabel}
                options={[{ value: 'video', label: t.tbUpscalerVideoTab }, { value: 'image', label: t.tbUpscalerImageTab }]}
                value={upscalerKindTab}
                itemClassName="text-xs"
                onChange={setUpscalerKindTab}
              />
              <div className="flex items-center gap-1.5">
                {!isVideoKind ? (
                  <button type="button" disabled={!isNative || downloading} onClick={() => sendNativeMessage('upscaler.import-custom.request', {})} className="btn btn-ghost btn-xs h-7 gap-1 rounded-full px-2.5 text-xs">
                    <Plus size={12} weight="bold" />{t.tbImportModel}
                  </button>
                ) : null}
                <button type="button" disabled={!isNative} onClick={() => sendNativeMessage('upscaler.open-dir.request', {})} className="btn btn-ghost btn-xs h-7 gap-1 rounded-full px-2.5 text-xs">
                  <FolderOpen size={12} weight="bold" />{t.tbDirBtn}
                </button>
              </div>
            </div>

            {downloading ? (
              <div className="rounded-2xl border border-primary/25 bg-primary/8 p-4">
                <div className="flex items-center justify-between gap-2">
                  <div className="min-w-0">
                    <p className="truncate text-xs font-semibold">{dlProg?.currentItem || t.tbDownloadingModels}</p>
                    <p className="mt-0.5 tabular-nums text-[11px] text-base-content/68">
                      {dlProg?.totalBytes > 0 ? `${dlProg.downloadedBytes > 0 ? formatBytes(dlProg.downloadedBytes) : '0 B'} / ${formatBytes(dlProg.totalBytes)}` : `${Math.round(dlProg?.percent || 0)}%`}
                    </p>
                  </div>
                  <button type="button" onClick={() => sendNativeMessage('upscaler.download.cancel', {})} className="btn btn-xs btn-error btn-soft h-7 gap-1 rounded-full px-3 text-xs">
                    <Stop size={11} weight="fill" />{t.cancel}
                  </button>
                </div>
                <SpringProgressBar value={dlProg?.percent || 5} height={6} className="mt-2.5" />
              </div>
            ) : null}

            <div className="flex flex-wrap items-center justify-between gap-2 rounded-2xl border border-base-300/75 bg-base-200/42 px-4 py-2.5">
              <div className="flex flex-wrap items-center gap-1.5">
                {allReady ? (
                  <span className="inline-flex items-center gap-1.5 rounded-full bg-emerald-500/12 px-3 py-1 text-xs font-medium text-emerald-700 dark:text-emerald-300">
                    <CheckCircle size={14} weight="fill" />{isVideoKind ? t.tbVideoAllReady : t.tbImageAllReady}
                  </span>
                ) : (
                  <>
                    {!allAReady ? (
                      <button
                        type="button"
                        disabled={!isNative || downloading}
                        onClick={() => sendNativeMessage('upscaler.download.request', { targets: [isVideoKind ? 'engine:video2x' : 'engine:vulkan'] })}
                        className="btn btn-xs wp-action-btn h-7 gap-1 rounded-full px-3 text-xs"
                      >
                        <CloudArrowDown size={13} weight="bold" />{isVideoKind ? t.tbDlVideo2x : t.tbDlVulkan}
                      </button>
                    ) : null}
                    {!allBReady ? (
                      <button
                        type="button"
                        disabled={!isNative || downloading}
                        onClick={() => sendNativeMessage('upscaler.download.request', { targets: [isVideoKind ? 'engine:vonnx' : 'engine:onnx'] })}
                        className="btn btn-xs wp-action-btn h-7 gap-1 rounded-full px-3 text-xs"
                      >
                        <CloudArrowDown size={13} weight="bold" />{isVideoKind ? t.tbDlVonnx : t.tbDlOnnx}
                      </button>
                    ) : null}
                    <button
                      type="button"
                      disabled={!isNative || downloading}
                      onClick={() => sendNativeMessage('upscaler.download.request', { targets: [isVideoKind ? 'video:all' : 'all'] })}
                      className="btn btn-primary btn-xs h-7 gap-1 rounded-full px-3 text-xs"
                    >
                      <Sparkle size={12} weight="fill" />{isVideoKind ? t.tbDlBothVideo : t.tbDlBothImage}
                    </button>
                  </>
                )}
              </div>
            </div>

            {groups.map(group => (
              <div key={group.heading} className="space-y-2 rounded-2xl border border-base-300/75 bg-base-200/38 p-3.5">
                <h3 className="text-xs font-semibold text-base-content/80">{group.heading}</h3>
                <div className="grid grid-cols-1 gap-2 sm:grid-cols-2">
                  {group.list.map(m => (
                    <div key={m.id} className="flex items-center justify-between gap-2 rounded-xl border border-base-300/70 bg-base-100 px-3 py-2.5">
                      <div className="flex min-w-0 items-center gap-1.5">
                        <span className="truncate text-xs font-semibold">{m.name}</span>
                        <span className={`shrink-0 rounded px-1.5 py-0.5 text-[10px] font-semibold ${group.pill}`}>{m.specialty}</span>
                      </div>
                      {m.installed ? (
                        <span className="inline-flex shrink-0 items-center gap-1 text-[11px] font-medium text-emerald-600 dark:text-emerald-400">
                          <CheckCircle size={13} weight="fill" />{t.tbReady}
                        </span>
                      ) : (
                        <button
                          type="button"
                          disabled={!isNative || downloading}
                          onClick={() => sendNativeMessage('upscaler.download.request', { targets: [m.id] })}
                          className="btn btn-xs btn-primary h-6 shrink-0 gap-1 rounded-full px-2.5 text-[10.5px]"
                        >
                          <CloudArrowDown size={11} weight="bold" />{m.sizeMb}MB
                        </button>
                      )}
                    </div>
                  ))}
                </div>
              </div>
            ))}
          </div>
        )
      })() : null}

      {sidebarTab === 'cleanup' ? (
        <div className="space-y-4">
          <div className="grid grid-cols-1 items-stretch gap-3.5 md:grid-cols-3">
            <div className="flex h-full flex-col justify-between rounded-2xl border border-base-300/75 bg-base-200/42 p-4">
              <h3 className="flex items-center gap-2 text-sm font-semibold"><MagnifyingGlass size={16} weight="bold" className="shrink-0 text-primary-ink" />{t.tbDupTitle}</h3>
              <div className="mt-4">
                <button type="button" className="btn btn-sm wp-action-btn" disabled={!isNative} onClick={() => { onClose?.(); onOpenDuplicates?.() }}>{t.tbDupBtn}</button>
              </div>
            </div>

            <div className="flex h-full flex-col justify-between rounded-2xl border border-base-300/75 bg-base-200/42 p-4">
              <h3 className="flex items-center gap-2 text-sm font-semibold"><ShieldWarning size={16} weight="fill" className="shrink-0 text-amber-500" />{t.tbHealthTitle}</h3>
              <div className="mt-4">
                <button type="button" className="btn btn-sm wp-action-btn" onClick={() => { onClose?.(); onOpenWorkshopHealth?.() }}>{t.tbHealthBtn}</button>
              </div>
            </div>

            <div className="flex h-full flex-col justify-between rounded-2xl border border-base-300/75 bg-base-200/42 p-4">
              <div>
                <h3 className="flex items-center gap-2 text-sm font-semibold"><HardDrive size={16} weight="fill" className="shrink-0 text-primary-ink" />{t.tbMigrateTitle}</h3>
                <p className="mt-1 select-text break-all text-xs leading-relaxed text-base-content/68">
                  {migrationStatus?.workshopRoot ? t.tbMigrateCurrent(migrationStatus.workshopRoot, migrationStatus.totalBytes > 0 ? formatBytes(migrationStatus.totalBytes) : '0 B') : t.tbMigrateDetecting}
                </p>
              </div>
              {migrationStatus?.isJunction ? (
                <div className="mt-4 flex flex-wrap items-center justify-between gap-2 rounded-xl bg-emerald-500/12 px-3 py-2 text-xs font-medium text-emerald-700 dark:text-emerald-300">
                  <span className="min-w-0 truncate">{t.tbMigrateMapped(migrationStatus.linkTarget)}</span>
                  <button type="button" className="btn btn-ghost btn-xs shrink-0 gap-1" disabled={!isNative || !migrationStatus.linkTarget} onClick={() => sendNativeMessage('shell.open-path.request', { path: migrationStatus.linkTarget })}><FolderOpen size={13} weight="bold" />{t.spOpenDir}</button>
                </div>
              ) : (
                <div className="mt-4">
                  <button type="button" className="btn btn-outline btn-primary btn-sm" disabled={!isNative || busy || !migrationStatus?.workshopRoot} onClick={() => sendNativeMessage('toolbox.migration.execute', {})}>
                    {activeTaskKind === 'migration' ? <span className="loading loading-spinner loading-xs" /> : null}
                    {activeTaskKind === 'migration' ? t.tbMigrateRunning : t.tbMigrateBtn}
                  </button>
                </div>
              )}
            </div>
          </div>

          <div className="rounded-2xl border border-base-300/75 bg-base-200/42 p-5">
            <div className="flex flex-wrap items-center justify-between gap-2.5">
              <h3 className="flex items-center gap-2 text-sm font-semibold"><FilmStrip size={16} weight="fill" className="shrink-0 text-primary-ink" />{t.tbSlimTitle}</h3>
              <div className="flex items-center gap-1.5">
                {largeVideos.length > 0 ? <button type="button" className="btn btn-ghost btn-sm" onClick={() => setSelectedVideoIds(allVideosSelected ? [] : largeVideos.map(v => v.id))}>{allVideosSelected ? t.tbClearSel : t.tbSelectAll}</button> : null}
                <button
                  type="button" className="btn btn-primary btn-sm" disabled={!isNative || busy || (!activeVideoIds.length && !largeVideos.length)}
                  onClick={() => sendNativeMessage('wallpapers.slim-videos.request', { ids: activeVideoIds.length ? activeVideoIds : largeVideos.map(v => v.id) })}
                >
                  {activeTaskKind === 'slim-videos' ? <span className="loading loading-spinner loading-xs" /> : null}
                  {activeTaskKind === 'slim-videos' ? t.tbSlimming : activeVideoIds.length > 0 ? t.tbSlimSelected(activeVideoIds.length) : t.tbSlimAll(largeVideos.length)}
                </button>
              </div>
            </div>
            {largeVideos.length > 0 ? (
              <div className="wp-subtle-scroll mt-3 grid max-h-56 grid-cols-1 gap-2 overflow-y-auto pr-1 sm:grid-cols-2">
                {largeVideos.map(video => {
                  const checked = activeVideoIds.includes(video.id)
                  return (
                    <button
                      key={video.id} type="button" aria-pressed={checked}
                      onClick={() => setSelectedVideoIds(prev => (prev.includes(video.id) ? prev.filter(x => x !== video.id) : [...prev, video.id]))}
                      className={`flex w-full items-center justify-between gap-2.5 rounded-xl border px-3 py-2 text-left text-xs transition-colors ${checked ? 'border-primary bg-primary/10' : 'border-base-300/75 bg-base-100/80 hover:border-base-content/25'}`}
                    >
                      <span className="flex min-w-0 items-center gap-2.5">
                        <span className={`inline-flex h-4 w-4 shrink-0 items-center justify-center rounded-full border transition-colors ${checked ? 'border-primary bg-primary text-primary-content' : 'border-base-content/30 bg-base-100 text-transparent'}`}><Check size={10} weight="bold" /></span>
                        <span className="truncate font-medium">{video.title}</span>
                      </span>
                      <span className="shrink-0 font-semibold tabular-nums text-primary-ink">{formatBytes(video.fileSize)}</span>
                    </button>
                  )
                })}
              </div>
            ) : <p className="mt-3 text-xs text-base-content/68">{t.tbNoLargeVideo}</p>}
          </div>
        </div>
      ) : null}

      {sidebarTab === 'archive' ? (
        <div className="rounded-2xl border border-base-300/75 bg-base-200/42 p-5">
          <div className="flex flex-wrap items-center gap-2">
            <Vault size={17} weight="fill" className="shrink-0 text-primary-ink" />
            <h3 className="text-sm font-semibold">{t.tbArchiveTitle}</h3>
            <span className="rounded-full bg-base-300/60 px-2.5 py-0.5 text-[11px] font-medium text-base-content/75 tabular-nums">{t.tbArchiveStats(liveFavoriteIds.length, archivedFavoriteCount)}</span>
          </div>
          {migrationStatus?.archiveDirectory ? <p className="mt-2 select-text break-all text-xs text-base-content/68">{t.tbArchiveDir(migrationStatus.archiveDirectory)}</p> : null}
          <div className="mt-4 flex flex-wrap items-center justify-between gap-3">
            <div className="flex flex-wrap items-center gap-2">
              <button type="button" className="btn btn-primary btn-sm" disabled={!isNative || busy || !unarchivedFavoriteIds.length} onClick={() => sendNativeMessage('wallpapers.archive-offline.request', { ids: unarchivedFavoriteIds })}>
                {activeTaskKind === 'archive' ? <span className="loading loading-spinner loading-xs" /> : null}{archiveButtonLabel}
              </button>
              <button type="button" className="btn btn-sm wp-action-btn gap-1.5" disabled={!isNative} onClick={() => sendNativeMessage('wallpapers.open-archive-dir.request', {})}><FolderOpen size={15} weight="bold" />{t.spOpenDir}</button>
            </div>
            <div className="flex flex-wrap items-center gap-2">
              <span className="text-xs text-base-content/65">{t.tbArchiveBadgeLabel}</span>
              <SegmentedControl layoutId="archive-badge-pill" ariaLabel={t.tbArchiveBadgeLabel} options={[{ value: false, label: t.tbBadgeHide }, { value: true, label: t.tbBadgeShow }]} value={Boolean(settings?.showArchivedBadge)} itemClassName="text-xs" onChange={showArchivedBadge => persistSettings?.({ showArchivedBadge })} />
            </div>
          </div>
        </div>
      ) : null}

      {sidebarTab === 'unpack' ? (
        <ParticleWorkStage
          ext={inferExtFromTask(taskProgress?.message, 'unpack')}
          status={activeTaskKind === 'unpack' ? 'active' : recentDoneKind === 'unpack' ? 'done' : 'idle'}
          progress={activeTaskKind === 'unpack' ? taskProgress?.overallPercent ?? null : recentDoneKind === 'unpack' ? 100 : 0}
          heading={activeTaskKind === 'unpack' ? t.tbUnpackActive : recentDoneKind === 'unpack' ? t.tbUnpackDone : t.tbUnpackIdle}
          subtitle={activeTaskKind === 'unpack'
            ? (taskProgress?.message || t.tbUnpackActiveSub)
            : recentDoneKind === 'unpack'
              ? t.tbUnpackDoneSub
              : t.tbUnpackIdleSub}
          cancellable={taskProgress?.cancellable !== false}
          cancelling={cancelling}
          onCancel={onCancelTask}
          action={
            <button
              type="button"
              disabled={!isNative || busy}
              onClick={() => sendNativeMessage('toolbox.packages.unpack', {})}
              className="btn btn-primary btn-sm h-8 gap-1.5 rounded-full px-4"
            >
              {activeTaskKind === 'unpack' ? <span className="loading loading-spinner loading-xs" /> : <Package size={14} weight="bold" />}
              <span>{activeTaskKind === 'unpack' ? t.tbUnpackRunningBtn : t.tbUnpackBtn}</span>
            </button>
          }
        />
      ) : null}
    </SidebarModalShell>
  )
}
