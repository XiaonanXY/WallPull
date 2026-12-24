import { useCallback, useEffect, useRef, useState } from 'react'
import { AnimatePresence, motion, useReducedMotion } from 'motion/react'
import { ArrowSquareOut, CheckCircle, DeviceTablet, MusicNotes, Pause, Play, SkipBack, SkipForward, Stop, X } from '@phosphor-icons/react'
import { clamp, corsMode, formatBytes, formatClock, inferExtFromTask } from '../../appConfig.js'
import { useCompletedTask, useLocalsendProgress, useToolboxTask } from '../../hooks/useActivityStore.js'
import useEscapeLayer from '../../hooks/useEscapeLayer.js'
import { closeGlobalAudio, seekGlobalAudio, stepGlobalAudioTrack, toggleGlobalAudio, useGlobalAudioMeta, useGlobalAudioTime } from '../../hooks/useGlobalAudio.js'
import { ParticleDocBadge } from './ParticleFileStage.jsx'
import RollingDigits from './RollingDigits.jsx'
import SpringProgressBar from './SpringProgressBar.jsx'

const METER_BARS = [['0.48s', '-0.15s'], ['0.62s', '-0.42s'], ['0.43s', '-0.08s'], ['0.57s', '-0.31s'], ['0.46s', '-0.24s'], ['0.64s', '-0.53s']]
const EASE = [0.22, 1, 0.36, 1]

const LevelMeter = ({ playing }) => (
  <span aria-hidden="true" className="inline-flex h-3.5 items-center gap-[2px]">
    {METER_BARS.map(([dur, delay], idx) => (
      <span key={idx} className={`wp-level-bar block w-[2px] rounded-full bg-primary ${playing ? 'is-playing' : ''}`} style={{ height: '12px', '--wp-dur': dur, '--wp-delay': delay }} />
    ))}
  </span>
)

function CircularRing({ fraction = 0, size = 18 }) {
  const stroke = size <= 18 ? 2.2 : 2.5, r = (size - stroke * 1.6) / 2, circ = 2 * Math.PI * r
  return (
    <svg width={size} height={size} viewBox={`0 0 ${size} ${size}`} className="-rotate-90 shrink-0" aria-hidden="true">
      <circle cx={size / 2} cy={size / 2} r={r} fill="none" stroke="currentColor" strokeOpacity="0.18" strokeWidth={stroke} />
      <circle cx={size / 2} cy={size / 2} r={r} fill="none" stroke="var(--color-primary)" strokeWidth={stroke} strokeLinecap="round" strokeDasharray={circ} strokeDashoffset={circ * (1 - clamp(fraction, 0.03, 1))} style={{ transition: 'stroke-dashoffset 160ms ease' }} />
    </svg>
  )
}

function AudioProgressRow() {
  const { currentTime, duration } = useGlobalAudioTime()
  return (
    <div className="flex items-center gap-2 text-[11px] text-base-content/68 tabular-nums">
      <RollingDigits value={formatClock(currentTime)} />
      <input type="range" name="global-audio-seek" aria-label="音乐播放进度" min={0} max={duration || 100} step={0.1} value={Math.min(currentTime || 0, duration || 100)} disabled={!duration} onChange={e => seekGlobalAudio(Number(e.target.value))} className="range range-primary range-xs flex-1" />
      <RollingDigits value={formatClock(duration)} />
    </div>
  )
}

function formatCompactToolboxTitle(tbProg, taskKind, frac) {
  const pct = `${Math.round(clamp(frac, 0, 1) * 100)}%`
  const stepPart = tbProg?.totalCount > 1 && tbProg?.currentIndex > 0 ? ` ${tbProg.currentIndex}/${tbProg.totalCount}` : ''
  return taskKind === 'upscale' ? `AI 超分${stepPart} · ${pct}` : taskKind === 'scene-record' ? `动态录制 · ${pct}` : `批量处理${stepPart} · ${pct}`
}

export default function FloatingActivityIsland({
  toolboxOpen = false, upscaleOpen = false, sceneRecordOpen = false, modalCovered = false,
  onReopenTask, onOpenCompleted, onDismissCompleted, onCancelToolbox,
}) {
  const localsendProgress = useLocalsendProgress(), toolboxTask = useToolboxTask()
  const completedTask = useCompletedTask(), globalAudio = useGlobalAudioMeta(), reduced = useReducedMotion()
  const [pinnedOpen, setPinnedOpen] = useState(false), [hoverOpen, setHoverOpen] = useState(false), [focusMode, setFocusMode] = useState('transfer')
  const rootRef = useRef(null), hoverTimerRef = useRef(0), lastTaskKindRef = useRef(null)

  const rawTaskKind = toolboxTask.progress?.taskKind
  if (rawTaskKind && rawTaskKind !== 'cancelling') lastTaskKindRef.current = rawTaskKind
  else if (!toolboxTask.busy) lastTaskKindRef.current = null
  const taskKind = rawTaskKind === 'cancelling' ? (lastTaskKindRef.current || rawTaskKind) : rawTaskKind
  const modalByKind = { upscale: upscaleOpen, 'scene-record': sceneRecordOpen }
  const taskModalVisible = taskKind in modalByKind ? modalByKind[taskKind] : toolboxOpen
  const hasTransfer = Boolean(localsendProgress)
  const hasToolbox = Boolean(!taskModalVisible && toolboxTask.busy && toolboxTask.progress)
  const hasCompleted = Boolean(!hasToolbox && completedTask && !modalByKind[completedTask.kind])
  const hasAudio = Boolean(globalAudio?.track)
  const avail = { transfer: hasTransfer, toolbox: hasToolbox, completed: hasCompleted, audio: hasAudio }
  const anyVisible = hasTransfer || hasToolbox || hasCompleted || hasAudio
  const primaryWork = hasTransfer ? 'transfer' : hasToolbox ? 'toolbox' : hasCompleted ? 'completed' : null
  const detailsOpen = pinnedOpen || hoverOpen

  const closePopover = useCallback(() => {
    globalThis.clearTimeout(hoverTimerRef.current); setPinnedOpen(false); setHoverOpen(false)
  }, [])

  useEscapeLayer(detailsOpen, 25, closePopover)
  useEffect(() => { if (modalCovered || !anyVisible) closePopover() }, [anyVisible, closePopover, modalCovered])
  useEffect(() => {
    const next = primaryWork || (hasAudio ? 'audio' : null)
    if (next) setFocusMode(next)
  }, [hasAudio, primaryWork])

  useEffect(() => {
    if (!pinnedOpen) return undefined
    const onDown = e => { if (rootRef.current && !rootRef.current.contains(e.target)) closePopover() }
    document.addEventListener('pointerdown', onDown, true)
    return () => document.removeEventListener('pointerdown', onDown, true)
  }, [closePopover, pinnedOpen])
  useEffect(() => () => globalThis.clearTimeout(hoverTimerRef.current), [])

  if (!anyVisible) return null

  const activeKind = avail[focusMode] ? focusMode : (primaryWork || 'audio')
  const secondaryKind = activeKind !== 'audio' && hasAudio ? 'audio'
    : activeKind === 'audio' && primaryWork ? primaryWork
    : activeKind === 'transfer' && (hasToolbox || hasCompleted) ? (hasToolbox ? 'toolbox' : 'completed')
    : (activeKind === 'toolbox' || activeKind === 'completed') && hasTransfer ? 'transfer' : null

  const transferFrac = !hasTransfer ? 0
    : localsendProgress.totalBytes > 0 ? (localsendProgress.bytesSent || 0) / localsendProgress.totalBytes
    : localsendProgress.total > 0 ? (localsendProgress.current || 1) / localsendProgress.total : 0.05
  const tbProg = toolboxTask.progress
  const toolboxFrac = !hasToolbox ? 0
    : typeof tbProg.overallPercent === 'number' ? tbProg.overallPercent / 100
    : tbProg.totalCount > 0 ? tbProg.currentIndex / tbProg.totalCount : 0.08
  const secondaryTip = secondaryKind === 'audio' ? '切换到后台音乐' : secondaryKind === 'transfer' ? '切换到平板传输' : secondaryKind === 'completed' ? '查看已完成任务' : '切换到后台任务'

  return (
    <div className="wp-header-island-slot pointer-events-none flex min-w-0 flex-1 items-center justify-center px-2">
      <div
        ref={rootRef}
        onMouseEnter={() => {
          globalThis.clearTimeout(hoverTimerRef.current)
          if (!hoverOpen && !pinnedOpen) hoverTimerRef.current = globalThis.setTimeout(() => setHoverOpen(true), 140)
        }}
        onMouseLeave={() => {
          globalThis.clearTimeout(hoverTimerRef.current)
          hoverTimerRef.current = globalThis.setTimeout(() => setHoverOpen(false), 150)
        }}
        className="wp-activity-island pointer-events-auto relative inline-flex max-w-full min-w-0 items-center gap-1.5"
      >
        {secondaryKind ? (
          <span className="tooltip tooltip-bottom inline-flex shrink-0" data-tip={secondaryTip}>
            <motion.button
              type="button" onClick={() => setFocusMode(secondaryKind)} aria-label={secondaryTip}
              initial={reduced ? false : { opacity: 0, scale: 0.88 }} animate={{ opacity: 1, scale: 1 }}
              exit={reduced ? undefined : { opacity: 0, scale: 0.88 }} transition={{ duration: reduced ? 0.08 : 0.16, ease: EASE }}
              className="flex h-8 w-8 shrink-0 items-center justify-center rounded-full border border-base-300/90 bg-base-100/92 text-base-content shadow-xs backdrop-blur-xl transition-colors hover:border-base-content/22 hover:bg-base-200/80"
            >
              {secondaryKind === 'audio' ? <LevelMeter playing={Boolean(globalAudio?.playing)} />
                : secondaryKind === 'completed' ? <CheckCircle size={15} weight="fill" className="text-emerald-500" />
                : <CircularRing fraction={secondaryKind === 'transfer' ? transferFrac : toolboxFrac} size={18} />}
            </motion.button>
          </span>
        ) : null}

        <motion.div
          initial={reduced ? false : { opacity: 0, y: -6, scale: 0.96 }} animate={{ opacity: 1, y: 0, scale: 1 }}
          exit={reduced ? undefined : { opacity: 0, y: -6, scale: 0.96 }} transition={{ duration: reduced ? 0.08 : 0.18, ease: EASE }}
          className="flex h-8 max-w-[min(360px,100%)] min-w-0 items-center gap-1.5 rounded-full border border-base-300/90 bg-base-100/92 px-2.5 text-base-content shadow-xs backdrop-blur-xl"
        >
          {activeKind === 'transfer' && hasTransfer ? (
            <button type="button" aria-expanded={detailsOpen} onClick={() => setPinnedOpen(p => !p)} className="flex min-w-0 flex-1 items-center gap-2 bg-transparent p-0 text-left">
              <span className="flex h-5 w-5 shrink-0 items-center justify-center rounded-full bg-primary/14 text-primary-ink"><DeviceTablet size={12} weight="bold" /></span>
              <span className="min-w-0 flex-1 truncate text-xs font-semibold tabular-nums">
                {localsendProgress.stage === 'preparing' ? '视频适配转码中…' : `传至平板 ${localsendProgress.current || 1}/${localsendProgress.total || 1} · ${Math.round(clamp(transferFrac, 0, 1) * 100)}%`}
              </span>
              <CircularRing fraction={transferFrac} size={18} />
            </button>
          ) : null}

          {activeKind === 'toolbox' && hasToolbox ? (
            <>
              <button type="button" aria-expanded={detailsOpen} onClick={() => setPinnedOpen(p => !p)} className="flex min-w-0 flex-1 items-center gap-2 bg-transparent p-0 text-left">
                <CircularRing fraction={toolboxFrac} size={18} />
                <span className="min-w-0 flex-1 truncate text-xs font-semibold tabular-nums">{formatCompactToolboxTitle(tbProg, taskKind, toolboxFrac)}</span>
              </button>
              {onReopenTask ? (
                <button type="button" onClick={() => { closePopover(); onReopenTask(taskKind) }} aria-label="打开任务详情窗口" className="inline-flex h-5.5 shrink-0 items-center rounded-full bg-primary/14 px-2 text-[11px] font-semibold text-primary-ink transition-colors hover:bg-primary/22">查看</button>
              ) : null}
              {tbProg.cancellable !== false && onCancelToolbox ? (
                <button type="button" disabled={toolboxTask.cancelling} onClick={onCancelToolbox} aria-label={toolboxTask.cancelling ? '正在停止后台任务' : '停止后台任务'} className="inline-flex h-5.5 shrink-0 items-center gap-1 rounded-full bg-error/12 px-2 text-[11px] font-semibold text-error transition-colors hover:bg-error/20">
                  <Stop size={10} weight="fill" /><span className="wp-island-stop-text">{toolboxTask.cancelling ? '停止中' : '停止'}</span>
                </button>
              ) : null}
            </>
          ) : null}

          {activeKind === 'completed' && hasCompleted ? (
            <>
              <button type="button" onClick={() => { closePopover(); onOpenCompleted?.(completedTask) }} className="flex min-w-0 flex-1 items-center gap-1.5 bg-transparent p-0 text-left">
                <CheckCircle size={15} weight="fill" className="shrink-0 text-emerald-500" />
                <span className="min-w-0 truncate text-xs font-semibold">{completedTask.title || '后台任务已完成'}</span>
              </button>
              <button type="button" onClick={() => { closePopover(); onOpenCompleted?.(completedTask) }} className="inline-flex h-5.5 shrink-0 items-center rounded-full bg-primary px-2.5 text-[11px] font-semibold text-primary-content transition-opacity hover:opacity-92">
                {completedTask.actionLabel || '查看并保存'}
              </button>
              <button type="button" aria-label="关闭完成提示" onClick={() => { closePopover(); onDismissCompleted?.() }} className="inline-flex h-5.5 w-5.5 shrink-0 items-center justify-center rounded-full text-base-content/60 transition-colors hover:bg-base-content/10 hover:text-base-content"><X size={11} weight="bold" /></button>
            </>
          ) : null}

          {activeKind === 'audio' && hasAudio ? (
            <>
              <button type="button" aria-expanded={detailsOpen} onClick={() => setPinnedOpen(p => !p)} className="flex min-w-0 flex-1 items-center gap-2 bg-transparent p-0 text-left">
                {globalAudio.item?.previewUrl ? (
                  <img src={globalAudio.item.previewUrl} crossOrigin={corsMode(globalAudio.item.previewUrl)} decoding="async" alt="" aria-hidden="true" width={20} height={20} className="h-5 w-5 shrink-0 rounded-full object-cover ring-1 ring-base-300" />
                ) : (
                  <span className="flex h-5 w-5 shrink-0 items-center justify-center rounded-full bg-primary/14 text-primary-ink"><MusicNotes size={12} weight="fill" /></span>
                )}
                <span className="min-w-0 max-w-[150px] truncate text-xs font-semibold">{globalAudio.track.name}</span>
                <LevelMeter playing={Boolean(globalAudio.playing)} />
              </button>
              <button type="button" aria-label={globalAudio.playing ? '暂停音乐' : '播放音乐'} onClick={toggleGlobalAudio} className="inline-flex h-6 w-6 shrink-0 items-center justify-center rounded-full bg-primary text-primary-content transition-opacity hover:opacity-90">
                {globalAudio.playing ? <Pause size={11} weight="fill" /> : <Play size={11} weight="fill" />}
              </button>
              <button type="button" aria-label="关闭音乐浮窗" onClick={() => { closePopover(); closeGlobalAudio() }} className="inline-flex h-5.5 w-5.5 shrink-0 items-center justify-center rounded-full text-base-content/60 transition-colors hover:bg-base-content/10 hover:text-base-content"><X size={11} weight="bold" /></button>
            </>
          ) : null}
        </motion.div>

        <AnimatePresence>
          {detailsOpen ? (
            <motion.div
              initial={reduced ? { opacity: 0 } : { opacity: 0, y: -6, scale: 0.97 }}
              animate={{ opacity: 1, y: 0, scale: 1, pointerEvents: 'auto' }}
              exit={reduced ? { opacity: 0, pointerEvents: 'none' } : { opacity: 0, y: -4, scale: 0.98, pointerEvents: 'none' }}
              transition={{ duration: reduced ? 0.08 : 0.16, ease: EASE }}
              style={{ transformOrigin: 'top center' }}
              className="wp-island-popover absolute top-[calc(100%+8px)] left-1/2 z-50 w-[328px] max-w-[calc(100vw-32px)] -translate-x-1/2 rounded-2xl border border-base-300/90 bg-base-100/96 p-3.5 text-base-content shadow-xl backdrop-blur-2xl"
            >
              {activeKind === 'transfer' && hasTransfer ? (
                <div className="space-y-2.5">
                  <div className="flex items-center gap-2.5">
                    <ParticleDocBadge ext={inferExtFromTask(localsendProgress.title, '')} progress={transferFrac * 100} done={transferFrac >= 0.995} size={32} />
                    <div className="min-w-0 flex-1">
                      <p className="truncate text-xs font-semibold">{localsendProgress.title || '传输到平板'}</p>
                      <p className="mt-0.5 text-[11px] text-base-content/68 tabular-nums">
                        {localsendProgress.stage === 'preparing' ? '正在转码为平板兼容格式…' : (
                          <RollingDigits value={`第 ${localsendProgress.current || 1}/${localsendProgress.total || 1} 项${(localsendProgress.bytesPerSecond || 0) >= 102400 ? ` · ${(localsendProgress.bytesPerSecond / 1048576).toFixed(1)} MB/s` : ''}`} />
                        )}
                      </p>
                    </div>
                  </div>
                  <SpringProgressBar value={transferFrac * 100} height={6} />
                  {localsendProgress.totalBytes > 0 ? (
                    <p className="flex justify-between text-[11px] text-base-content/68 tabular-nums">
                      <RollingDigits value={formatBytes(localsendProgress.bytesSent || 0)} /><span>{formatBytes(localsendProgress.totalBytes)}</span>
                    </p>
                  ) : null}
                </div>
              ) : null}

              {activeKind === 'toolbox' && hasToolbox ? (
                <div className="space-y-2.5">
                  <div className="flex items-start justify-between gap-2">
                    <p className="min-w-0 flex-1 text-xs font-semibold leading-snug break-words">{tbProg.message || '后台任务处理中…'}</p>
                    <span className="shrink-0 text-xs font-semibold text-primary-ink tabular-nums">{Math.round(clamp(toolboxFrac, 0, 1) * 100)}%</span>
                  </div>
                  <SpringProgressBar value={toolboxFrac * 100} height={6} />
                  <div className="flex items-center justify-between gap-2 pt-0.5">
                    <span className="text-[11px] text-base-content/65 tabular-nums">{tbProg.totalCount > 0 ? `进度 ${tbProg.currentIndex} / ${tbProg.totalCount}` : '正在后台运行'}</span>
                    <div className="flex items-center gap-1.5">
                      {onReopenTask ? <button type="button" onClick={() => { closePopover(); onReopenTask(taskKind) }} className="btn btn-xs btn-primary h-7 rounded-full px-3 text-[11.5px]"><ArrowSquareOut size={12} weight="bold" />打开窗口</button> : null}
                      {tbProg.cancellable !== false && onCancelToolbox ? <button type="button" disabled={toolboxTask.cancelling} onClick={onCancelToolbox} className="btn btn-xs btn-ghost h-7 rounded-full px-2.5 text-[11.5px] text-error hover:bg-error/12"><Stop size={11} weight="fill" />{toolboxTask.cancelling ? '停止中…' : '停止任务'}</button> : null}
                    </div>
                  </div>
                </div>
              ) : null}

              {activeKind === 'completed' && hasCompleted ? (
                <div className="space-y-2.5">
                  <div className="flex items-start gap-2">
                    <CheckCircle size={17} weight="fill" className="mt-0.5 shrink-0 text-emerald-500" />
                    <div className="min-w-0 flex-1">
                      <p className="text-xs font-semibold">{completedTask.title || '后台任务已完成'}</p>
                      {completedTask.subtitle ? <p className="mt-0.5 text-[11.5px] leading-snug text-base-content/68 break-words">{completedTask.subtitle}</p> : null}
                    </div>
                  </div>
                  <div className="flex items-center justify-end gap-1.5">
                    <button type="button" onClick={() => { closePopover(); onDismissCompleted?.() }} className="btn btn-xs btn-ghost h-7 rounded-full px-2.5 text-[11.5px]">稍后</button>
                    <button type="button" onClick={() => { closePopover(); onOpenCompleted?.(completedTask) }} className="btn btn-xs btn-primary h-7 rounded-full px-3 text-[11.5px]">{completedTask.actionLabel || '查看并保存'}</button>
                  </div>
                </div>
              ) : null}

              {activeKind === 'audio' && hasAudio ? (
                <div className="space-y-2.5">
                  <div className="min-w-0">
                    <p className="truncate text-xs font-semibold">{globalAudio.track.name}</p>
                    {globalAudio.item?.title ? <p className="mt-0.5 truncate text-[11px] text-base-content/68">{globalAudio.item.title}</p> : null}
                  </div>
                  <AudioProgressRow />
                  <div className="flex items-center justify-center gap-3">
                    <button type="button" aria-label="上一首" onClick={() => stepGlobalAudioTrack(-1)} className="btn btn-ghost btn-xs h-7 w-7 rounded-full p-0"><SkipBack size={14} weight="fill" /></button>
                    <button type="button" aria-label={globalAudio.playing ? '暂停' : '播放'} onClick={toggleGlobalAudio} className="btn btn-primary btn-xs h-8 w-8 rounded-full p-0">{globalAudio.playing ? <Pause size={15} weight="fill" /> : <Play size={15} weight="fill" />}</button>
                    <button type="button" aria-label="下一首" onClick={() => stepGlobalAudioTrack(1)} className="btn btn-ghost btn-xs h-7 w-7 rounded-full p-0"><SkipForward size={14} weight="fill" /></button>
                  </div>
                </div>
              ) : null}
            </motion.div>
          ) : null}
        </AnimatePresence>
      </div>
    </div>
  )
}
