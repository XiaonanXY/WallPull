import { useEffect, useId, useRef, useState } from 'react'
import { ArrowCounterClockwise, CheckCircle, DownloadSimple, FilmReel, FolderOpen, FolderPlus, PaperPlaneTilt, VideoCamera, X } from '@phosphor-icons/react'
import { formatBytes } from '../appConfig.js'
import { useToolboxTask } from '../hooks/useActivityStore.js'
import FfmpegStatusBanner from './ui/FfmpegStatusBanner.jsx'
import LiquidToggle from './ui/LiquidToggle.jsx'
import ModalShell from './ui/ModalShell.jsx'
import ParticleWorkStage from './ui/ParticleFileStage.jsx'
import SegmentedControl from './ui/SegmentedControl.jsx'

const DURATION_OPTIONS = [
  { value: 6, label: '6 秒' },
  { value: 10, label: '10 秒' },
  { value: 15, label: '15 秒' },
]

const FPS_OPTIONS = [
  { value: 30, label: '30 fps' },
  { value: 60, label: '60 fps' },
]

const RESOLUTION_OPTIONS = [
  { value: '1080p', label: '1080P' },
  { value: '2k', label: '2K' },
  { value: '4k', label: '4K / 原画' },
]

const DEST_OPTIONS = [
  { value: 'save-as', label: '另存 MP4', icon: DownloadSimple },
  { value: 'import-library', label: '收入壁纸库', icon: FolderPlus },
  { value: 'send-ipad', label: '直传 iPad', icon: PaperPlaneTilt },
]

export default function SceneRecordDialog({
  item = null,
  runningItem = null,
  isNative = false,
  hasIpadPeer = false,
  ffmpegStatus = null,
  sendNativeMessage = null,
  result = null,
  onStartRecord,
  onCancelRecord,
  onSwitchToRunning,
  onRevealOutput,
  onResetResult,
  onClose,
}) {
  const open = Boolean(item)
  const titleId = useId()
  const { busy, progress, cancelling } = useToolboxTask()
  const lastKindRef = useRef(null)
  if (!busy) lastKindRef.current = null
  else if (progress?.taskKind && progress.taskKind !== 'cancelling') lastKindRef.current = progress.taskKind
  const effectiveKind = progress?.taskKind === 'cancelling' ? lastKindRef.current : progress?.taskKind
  const isRecording = busy && effectiveKind === 'scene-record'
  const isRecordingThis = isRecording && (!runningItem?.id || runningItem.id === item?.id)
  const isRecordingOther = isRecording && Boolean(runningItem?.id) && runningItem.id !== item?.id
  const showDone = Boolean(result && !isRecordingThis && (!result.wallpaperId || result.wallpaperId === item?.id))

  const [durationSecs, setDurationSecs] = useState(10)
  const [fps, setFps] = useState(60)
  const [resolution, setResolution] = useState('1080p')
  const [includeAudio, setIncludeAudio] = useState(true)
  const [destination, setDestination] = useState('save-as')

  useEffect(() => {
    if (open) setIncludeAudio(Boolean(item?.hasAudio))
  }, [open, item?.hasAudio])

  useEffect(() => {
    if (!hasIpadPeer && destination === 'send-ipad') setDestination('save-as')
  }, [hasIpadPeer, destination])

  return (
    <ModalShell
      open={open}
      onClose={() => onClose?.()}
      dismissible
      priority={65}
      variant="compact"
      ariaLabelledBy={titleId}
      backdropClassName="z-65 bg-black/55 p-4 backdrop-blur-[3px]"
      panelClassName="w-full max-w-[540px] overflow-hidden rounded-[24px] border border-base-300 bg-base-100 p-6 text-base-content shadow-2xl"
    >
      <div className="flex items-center justify-between gap-3">
        <div className="flex min-w-0 items-center gap-2.5">
          <span className="inline-flex h-9 w-9 shrink-0 items-center justify-center rounded-xl bg-violet-500/14 text-violet-600 dark:text-violet-300">
            <VideoCamera size={18} weight="fill" />
          </span>
          <div className="min-w-0">
            <h2 id={titleId} className="truncate text-base font-semibold">录制 2D 动态场景视频</h2>
            {item?.title ? <p className="truncate text-xs text-base-content/65">{item.title}</p> : null}
          </div>
        </div>
        <button
          type="button"
          aria-label={isRecordingThis ? '关闭窗口并转到后台继续录制' : '关闭场景录制'}
          onClick={() => onClose?.()}
          className="btn btn-ghost btn-sm h-8 w-8 min-w-0 rounded-full px-0"
        >
          <X size={15} weight="bold" />
        </button>
      </div>

      {isRecordingOther ? (
        <div className="mt-4 flex flex-wrap items-center justify-between gap-2 rounded-2xl border border-primary/25 bg-primary/8 px-3.5 py-2.5 text-xs">
          <span className="text-base-content/85">后台正在录制「{runningItem?.title || '另一张动态壁纸'}」</span>
          {onSwitchToRunning ? (
            <button type="button" onClick={() => onSwitchToRunning()} className="btn btn-xs btn-primary h-7 shrink-0 rounded-full px-3 text-[11px]">
              查看进度
            </button>
          ) : null}
        </div>
      ) : null}

      {isRecordingThis ? (
        <div className="mt-5 space-y-2.5">
          <ParticleWorkStage
            ext="MP4"
            status="active"
            progress={progress?.overallPercent ?? null}
            heading={`正在离线逐帧渲染 ${fps}fps 动态视频…`}
            subtitle={progress?.message || '正在将 2D 实时画面无损编码为 MP4'}
            cancellable={progress?.cancellable !== false}
            cancelling={cancelling}
            onCancel={onCancelRecord}
          />
          <div className="flex flex-wrap items-center justify-between gap-2 rounded-xl border border-base-300/75 bg-base-200/45 px-3.5 py-2 text-xs text-base-content/72">
            <span>关闭后将在后台继续录制，顶部状态岛可随时查看进度</span>
            <button
              type="button"
              onClick={() => onClose?.()}
              className="btn btn-xs wp-action-btn h-7 shrink-0 rounded-full px-3 text-[11px]"
            >
              转到后台继续
            </button>
          </div>
        </div>
      ) : showDone ? (
        <div className="mt-5 space-y-4">
          <ParticleWorkStage
            ext="MP4"
            status="done"
            progress={100}
            heading="动态场景视频录制完成"
            subtitle={`${result.width || ''} × ${result.height || ''} · ${result.fps || fps} fps${result.fileSize ? ` · ${formatBytes(result.fileSize)}` : ''}`}
          />
          <div className="flex items-start gap-2.5 rounded-2xl border border-emerald-500/25 bg-emerald-500/8 px-4 py-3 text-xs">
            <CheckCircle size={16} weight="fill" className="mt-0.5 shrink-0 text-emerald-600 dark:text-emerald-400" />
            <div className="min-w-0 flex-1 space-y-1">
              <p className="font-semibold text-base-content">
                {result.destination === 'import-library'
                  ? '已自动收入本机壁纸库顶部'
                  : result.destination === 'send-ipad'
                    ? `已发送至 ${result.peerAlias || 'iPad'}`
                    : '已保存到指定位置'}
              </p>
              {result.outputPath ? (
                <p className="select-text break-all text-[11px] leading-relaxed text-base-content/68">{result.outputPath}</p>
              ) : null}
            </div>
          </div>
          <div className="flex flex-wrap items-center justify-end gap-2 pt-1">
            {result.outputPath ? (
              <button
                type="button"
                className="btn btn-sm wp-action-btn h-8 gap-1.5 rounded-full px-3.5 text-xs"
                onClick={() => onRevealOutput?.(result.outputPath)}
              >
                <FolderOpen size={14} weight="bold" />打开文件位置
              </button>
            ) : null}
            <button
              type="button"
              className="btn btn-ghost btn-sm h-8 gap-1 rounded-full px-3.5 text-xs"
              onClick={() => onResetResult?.()}
            >
              <ArrowCounterClockwise size={13} weight="bold" />再录一段
            </button>
            <button type="button" className="btn btn-primary btn-sm h-8 rounded-full px-5 text-xs" onClick={onClose}>
              完成
            </button>
          </div>
        </div>
      ) : (
        <div className="mt-5 space-y-4">
          {ffmpegStatus && !ffmpegStatus.available && sendNativeMessage ? (
            <FfmpegStatusBanner
              compact status={ffmpegStatus} isNative={isNative}
              onDownload={() => sendNativeMessage('ffmpeg.download.request', {})}
              onCancelDownload={() => sendNativeMessage('ffmpeg.download.cancel', {})}
              onRefresh={() => sendNativeMessage('ffmpeg.status.request', {})}
              onOpenToolsDir={() => sendNativeMessage('ffmpeg.open-tools-dir.request', {})}
              onPickExe={() => sendNativeMessage('ffmpeg.pick-exe.request', {})}
              onClearCustom={() => sendNativeMessage('ffmpeg.clear-custom.request', {})}
            />
          ) : null}
          <div className="space-y-3 rounded-2xl border border-base-300/80 bg-base-200/42 p-4">
            <div className="flex items-center justify-between gap-3">
              <span className="text-xs font-medium text-base-content/78">录制时长</span>
              <SegmentedControl layoutId="scene-rec-dur" ariaLabel="录制时长" options={DURATION_OPTIONS} value={durationSecs} itemClassName="text-xs" onChange={setDurationSecs} />
            </div>

            <div className="flex items-center justify-between gap-3">
              <span className="text-xs font-medium text-base-content/78">目标帧率</span>
              <SegmentedControl layoutId="scene-rec-fps" ariaLabel="目标帧率" options={FPS_OPTIONS} value={fps} itemClassName="text-xs" onChange={setFps} />
            </div>

            <div className="flex items-center justify-between gap-3">
              <span className="text-xs font-medium text-base-content/78">输出画质</span>
              <SegmentedControl layoutId="scene-rec-res" ariaLabel="输出画质" options={RESOLUTION_OPTIONS} value={resolution} itemClassName="text-xs" onChange={setResolution} />
            </div>

            {item?.hasAudio ? (
              <div className="flex items-center justify-between gap-3 border-t border-base-300/60 pt-3">
                <span className="text-xs font-medium text-base-content/78">混入场景原声配乐（自动淡入淡出）</span>
                <LiquidToggle size="sm" checked={includeAudio} ariaLabel="混入场景原声配乐" onChange={setIncludeAudio} />
              </div>
            ) : null}
          </div>

          <div className="grid grid-cols-3 gap-2">
            {DEST_OPTIONS.map(opt => {
              const Icon = opt.icon
              const active = destination === opt.value
              const disabledIpad = opt.value === 'send-ipad' && !hasIpadPeer
              return (
                <button
                  key={opt.value}
                  type="button"
                  disabled={disabledIpad}
                  onClick={() => setDestination(opt.value)}
                  className={`flex flex-col items-center justify-center gap-1.5 rounded-xl border px-3 py-2.5 text-xs font-medium transition ${
                    active
                      ? 'border-primary bg-primary/12 text-primary-ink'
                      : 'border-base-300/80 bg-base-100 hover:border-base-content/25'
                  } disabled:cursor-not-allowed disabled:opacity-45`}
                >
                  <Icon size={16} weight={active ? 'fill' : 'bold'} />
                  <span>{opt.label}</span>
                </button>
              )
            })}
          </div>

          <div className="flex items-center justify-end gap-2 pt-1">
            <button type="button" className="btn btn-ghost btn-sm rounded-full px-4 text-xs" onClick={onClose}>取消</button>
            <button
              type="button"
              disabled={!isNative || busy}
              onClick={() => onStartRecord?.({
                id: item.id,
                durationSecs,
                fps,
                resolution,
                includeAudio: Boolean(item?.hasAudio && includeAudio),
                destination,
              })}
              className="btn btn-primary btn-sm gap-1.5 rounded-full px-5 text-xs"
            >
              <FilmReel size={14} weight="fill" />
              开始录制
            </button>
          </div>
        </div>
      )}
    </ModalShell>
  )
}
