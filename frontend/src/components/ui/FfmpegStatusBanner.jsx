import { ArrowsClockwise, CloudArrowDown, FolderOpen, FolderSimplePlus, Stop, X } from '@phosphor-icons/react'
import { formatBytes } from '../../appConfig.js'
import { useFfmpegDownloadState } from '../../hooks/useActivityStore.js'
import SpringProgressBar from './SpringProgressBar.jsx'

export default function FfmpegStatusBanner({
  status = null,
  isNative = false,
  compact = false,
  onDownload,
  onCancelDownload,
  onRefresh,
  onOpenToolsDir,
  onPickExe,
  onClearCustom,
}) {
  const dlState = useFfmpegDownloadState()
  const downloading = Boolean(dlState?.downloading)
  const dlProg = dlState?.progress
  const dlError = dlState?.error || ''
  const available = Boolean(status?.available)
  const ffprobeOk = Boolean(status?.ffprobeAvailable)
  const pathText = status?.ffmpegPath || ''
  const hasCustom = Boolean(status?.customPath)
  const needInstall = !available || !ffprobeOk

  if (downloading) {
    const sizeText = dlProg?.totalBytes > 0
      ? `${formatBytes(dlProg.downloadedBytes || 0)} / ${formatBytes(dlProg.totalBytes)}`
      : dlProg?.downloadedBytes > 0
        ? formatBytes(dlProg.downloadedBytes)
        : ''
    return (
      <div className={compact ? 'rounded-xl border border-primary/25 bg-primary/6 px-3.5 py-2.5 text-xs text-base-content' : 'space-y-2'}>
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div className="min-w-0 flex-1">
            <p className={compact ? 'truncate text-xs font-medium text-base-content' : 'text-[13px] font-medium text-base-content'}>
              {dlProg?.currentItem || '正在下载并安装 FFmpeg 9.0.2…'}
            </p>
            {sizeText ? (
              <p className="mt-0.5 text-[11px] tabular-nums text-base-content/65">{sizeText}</p>
            ) : null}
          </div>
          <div className="flex shrink-0 items-center gap-2">
            <span className="text-[11px] font-semibold tabular-nums text-primary-ink">
              {Math.round(dlProg?.percent || 4)}%
            </span>
            {onCancelDownload ? (
              <button
                type="button"
                className="btn btn-ghost btn-xs h-7 gap-1 rounded-full px-2.5 text-error hover:bg-error/10"
                disabled={!isNative}
                onClick={onCancelDownload}
              >
                <Stop size={12} weight="fill" />
                取消
              </button>
            ) : null}
          </div>
        </div>
        <SpringProgressBar value={dlProg?.percent || 4} height={5} className={compact ? 'mt-2' : ''} />
      </div>
    )
  }

  if (compact) {
    if (available) return null
    return (
      <div className="space-y-1.5 rounded-xl border border-base-300/70 bg-base-200/55 px-3.5 py-2 text-xs text-base-content">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <span className="min-w-0 flex-1 truncate text-base-content/75">
            未检测到 FFmpeg，视频转码、瘦身与动态录屏暂不可用
          </span>
          <div className="flex shrink-0 flex-wrap items-center gap-1.5">
            {onDownload ? (
              <button
                type="button"
                className="btn btn-primary btn-xs h-7 gap-1 px-2.5"
                disabled={!isNative}
                onClick={onDownload}
              >
                <CloudArrowDown size={13} weight="bold" />
                一键下载安装
              </button>
            ) : null}
            <button
              type="button"
              className={`btn btn-xs h-7 px-2.5 ${onDownload ? 'wp-action-btn' : 'btn-primary'}`}
              disabled={!isNative}
              onClick={onPickExe}
            >
              <FolderSimplePlus size={13} weight="bold" />
              指定 ffmpeg.exe
            </button>
            <button
              type="button"
              className="btn btn-ghost btn-xs h-7 px-2.5"
              disabled={!isNative}
              onClick={onOpenToolsDir}
            >
              <FolderOpen size={13} weight="bold" />
              打开 Tools
            </button>
            <button
              type="button"
              className="btn btn-ghost btn-xs h-7 w-7 min-w-0 px-0"
              aria-label="重新检测 FFmpeg"
              disabled={!isNative}
              onClick={onRefresh}
            >
              <ArrowsClockwise size={13} weight="bold" />
            </button>
          </div>
        </div>
        {dlError ? <p className="text-[11px] text-error">{dlError}</p> : null}
      </div>
    )
  }

  return (
    <div className="space-y-1.5">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div className="min-w-0 flex-1">
          <p className="text-[13px] font-medium text-base-content">FFmpeg 组件</p>
          <p className="mt-0.5 truncate text-xs text-base-content/60">
            {available
              ? `已就绪 · ${pathText}${ffprobeOk ? '' : '（缺 ffprobe）'}`
              : status
                ? '未检测到 FFmpeg'
                : '正在检测本机 FFmpeg…'}
          </p>
        </div>
        <div className="flex shrink-0 flex-wrap items-center gap-1.5">
          {needInstall && onDownload ? (
            <button
              type="button"
              className="btn btn-primary btn-xs h-7 gap-1 px-2.5"
              disabled={!isNative}
              onClick={onDownload}
            >
              <CloudArrowDown size={13} weight="bold" />
              一键下载安装
            </button>
          ) : null}
          <button
            type="button"
            className="btn btn-xs wp-action-btn h-7 px-2.5"
            disabled={!isNative}
            onClick={onOpenToolsDir}
          >
            打开 Tools
          </button>
          <button
            type="button"
            className={`btn btn-xs h-7 px-2.5 ${available || onDownload ? 'wp-action-btn' : 'btn-primary'}`}
            disabled={!isNative}
            onClick={onPickExe}
          >
            指定路径
          </button>
          {hasCustom ? (
            <button
              type="button"
              className="btn btn-xs wp-action-btn h-7 px-2 text-base-content/75"
              disabled={!isNative}
              onClick={onClearCustom}
            >
              <X size={12} weight="bold" />
              恢复自动
            </button>
          ) : null}
          <button
            type="button"
            className="btn btn-xs wp-action-btn h-7 w-7 min-w-0 px-0"
            aria-label="重新检测 FFmpeg"
            disabled={!isNative}
            onClick={onRefresh}
          >
            <ArrowsClockwise size={13} weight="bold" />
          </button>
        </div>
      </div>
      {dlError ? <p className="text-[11px] text-error">{dlError}</p> : null}
    </div>
  )
}
