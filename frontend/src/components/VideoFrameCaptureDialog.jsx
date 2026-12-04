import { useCallback, useEffect, useRef, useState } from 'react'
import { Camera, Copy, Crop, DownloadSimple, FolderOpen, X } from '@phosphor-icons/react'
import { formatCaptureTimestamp } from '../utils/videoFrameCapture.js'
import ModalShell from './ui/ModalShell.jsx'

const ACTIONS = [
  { mode: 'save-as', label: '另存为 PNG…', busy: '处理中…', icon: FolderOpen, cls: 'btn-ghost' },
  { mode: 'save', label: '保存到导出目录', busy: '保存中…', icon: DownloadSimple, cls: 'btn-ghost' },
  { mode: 'copy', label: '复制原图', busy: '复制中…', icon: Copy, cls: 'btn-primary' },
]

export default function VideoFrameCaptureDialog({
  open = false, capture = null, heading = '视频高清截帧', suggestedName = 'wallpull-frame',
  isNative = false, onPngAction, onOpenCrop, onClose,
}) {
  const [busyAction, setBusyAction] = useState(null)
  const busyTimerRef = useRef(null)

  const triggerPngAction = useCallback(mode => {
    if (!capture?.dataUrl || busyAction) return
    setBusyAction(mode)
    if (busyTimerRef.current) globalThis.clearTimeout(busyTimerRef.current)
    busyTimerRef.current = globalThis.setTimeout(() => { setBusyAction(null); busyTimerRef.current = null }, 800)
    onPngAction?.(mode, capture.dataUrl, `${suggestedName || 'wallpull-frame'}_frame`)
  }, [busyAction, capture?.dataUrl, onPngAction, suggestedName])

  useEffect(() => {
    if (!open) { if (busyTimerRef.current) { globalThis.clearTimeout(busyTimerRef.current); busyTimerRef.current = null } setBusyAction(null) }
    return () => { if (busyTimerRef.current) globalThis.clearTimeout(busyTimerRef.current) }
  }, [open])

  return (
    <ModalShell
      open={Boolean(open && capture)} onClose={onClose} priority={70} variant="compact" ariaLabel="视频当前帧高清截图"
      backdropClassName="z-70 bg-black/58 p-4 backdrop-blur-[3px]"
      panelClassName="flex max-h-[88vh] w-full max-w-3xl flex-col overflow-hidden rounded-[24px] border border-base-300/85 bg-base-100 text-base-content shadow-2xl"
    >
      {capture ? (
        <>
          <header className="flex items-center justify-between gap-3 border-b border-base-300/70 px-5 py-3.5">
            <div className="flex min-w-0 items-center gap-2.5">
              <span className="inline-flex h-8 w-8 shrink-0 items-center justify-center rounded-xl bg-primary/14 text-primary-ink"><Camera size={17} weight="fill" /></span>
              <div className="min-w-0">
                <h2 className="truncate text-sm font-semibold">{heading}</h2>
                <p className="text-xs text-base-content/68 tabular-nums">原生帧 {capture.width} × {capture.height} · 时间点 {formatCaptureTimestamp(capture.timestampSec)}</p>
              </div>
            </div>
            <button type="button" className="btn btn-ghost btn-sm h-8 w-8 min-w-0 rounded-full px-0" aria-label="关闭截帧预览" onClick={onClose}><X size={16} weight="bold" /></button>
          </header>
          <div data-lens-surface="frame-capture" className="flex min-h-0 flex-1 items-center justify-center overflow-hidden bg-black/82 p-4">
            <img src={capture.dataUrl} alt="视频当前帧截图预览" className="max-h-[56vh] max-w-full rounded-xl object-contain shadow-lg" />
          </div>
          <footer className="flex flex-wrap items-center justify-between gap-2.5 border-t border-base-300/70 px-5 py-3.5">
            <button type="button" className="btn btn-outline btn-primary btn-sm gap-1.5" onClick={() => onOpenCrop?.(capture)}><Crop size={15} weight="bold" />进入比例裁切</button>
            <div className="flex flex-wrap items-center gap-2">
              {ACTIONS.map(a => {
                const Icon = a.icon
                return (
                  <button key={a.mode} type="button" className={`btn ${a.cls} btn-sm gap-1.5`} disabled={!isNative || Boolean(busyAction)} onClick={() => triggerPngAction(a.mode)}>
                    <Icon size={15} weight="bold" />{busyAction === a.mode ? a.busy : a.label}
                  </button>
                )
              })}
            </div>
          </footer>
        </>
      ) : null}
    </ModalShell>
  )
}
