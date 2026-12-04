import { useEffect, useState } from 'react'
import { createPortal } from 'react-dom'
import { AnimatePresence, motion, useReducedMotion } from 'motion/react'
import { CheckCircle, DeviceTablet, MusicNotes, Pause, Play, SkipBack, SkipForward, Stop, X } from '@phosphor-icons/react'
import { clamp, formatBytes, formatClock, inferExtFromTask } from '../../appConfig.js'
import { useCompletedTask, useLocalsendProgress, useToolboxTask } from '../../hooks/useActivityStore.js'
import { closeGlobalAudio, seekGlobalAudio, stepGlobalAudioTrack, toggleGlobalAudio, useGlobalAudio } from '../../hooks/useGlobalAudio.js'
import { ParticleDocBadge } from './ParticleFileStage.jsx'
import RollingDigits from './RollingDigits.jsx'
import SpringProgressBar from './SpringProgressBar.jsx'

const METER_BARS = [['0.48s', '-0.15s'], ['0.62s', '-0.42s'], ['0.43s', '-0.08s'], ['0.57s', '-0.31s'], ['0.46s', '-0.24s'], ['0.64s', '-0.53s']]

function LevelMeter({ playing }) {
  return (
    <span aria-hidden="true" className="inline-flex h-4 items-center gap-[2px]">
      {METER_BARS.map(([dur, delay], idx) => (
        <span key={idx} className={`wp-level-bar block w-[2.5px] rounded-full bg-primary ${playing ? 'is-playing' : ''}`} style={{ height: '14px', '--wp-dur': dur, '--wp-delay': delay }} />
      ))}
    </span>
  )
}

function CircularRing({ fraction = 0, size = 24 }) {
  const r = (size - 4) / 2, circ = 2 * Math.PI * r
  return (
    <svg width={size} height={size} viewBox={`0 0 ${size} ${size}`} className="-rotate-90 shrink-0">
      <circle cx={size / 2} cy={size / 2} r={r} fill="none" stroke="currentColor" strokeOpacity="0.18" strokeWidth="2.5" />
      <circle cx={size / 2} cy={size / 2} r={r} fill="none" stroke="var(--color-primary)" strokeWidth="2.5" strokeLinecap="round" strokeDasharray={circ} strokeDashoffset={circ * (1 - clamp(fraction, 0.02, 1))} style={{ transition: 'stroke-dashoffset 160ms ease' }} />
    </svg>
  )
}

export default function FloatingActivityIsland({
  toolboxOpen = false,
  upscaleOpen = false,
  sceneRecordOpen = false,
  onReopenTask,
  onOpenCompleted,
  onDismissCompleted,
  onCancelToolbox,
  isDark = false,
  raised = false,
}) {
  const localsendProgress = useLocalsendProgress()
  const toolboxTask = useToolboxTask()
  const completedTask = useCompletedTask()
  const globalAudio = useGlobalAudio()
  const reduced = useReducedMotion()
  const [expanded, setExpanded] = useState(false)
  const [focusMode, setFocusMode] = useState('transfer')

  const taskKind = toolboxTask.progress?.taskKind
  const taskModalVisible =
    taskKind === 'upscale'
      ? upscaleOpen
      : taskKind === 'scene-record'
        ? sceneRecordOpen
        : toolboxOpen

  const hasTransfer = Boolean(localsendProgress)
  const hasToolbox = Boolean(!taskModalVisible && toolboxTask.busy && toolboxTask.progress)
  const completedModalVisible =
    completedTask?.kind === 'upscale'
      ? upscaleOpen
      : completedTask?.kind === 'scene-record'
        ? sceneRecordOpen
        : false
  const hasCompleted = Boolean(!hasToolbox && completedTask && !completedModalVisible)
  const hasAudio = Boolean(globalAudio?.track)
  const primaryWork = hasTransfer ? 'transfer' : hasToolbox ? 'toolbox' : hasCompleted ? 'completed' : null

  useEffect(() => {
    if (hasTransfer) setFocusMode('transfer')
    else if (hasToolbox) setFocusMode('toolbox')
    else if (hasCompleted) setFocusMode('completed')
    else if (hasAudio) setFocusMode('audio')
  }, [hasTransfer, hasToolbox, hasCompleted, hasAudio])

  if (typeof document === 'undefined' || (!hasTransfer && !hasToolbox && !hasCompleted && !hasAudio)) return null

  const activeKind =
    focusMode === 'transfer' && hasTransfer
      ? 'transfer'
      : focusMode === 'toolbox' && hasToolbox
        ? 'toolbox'
        : focusMode === 'completed' && hasCompleted
          ? 'completed'
          : focusMode === 'audio' && hasAudio
            ? 'audio'
            : primaryWork || 'audio'
  const secondaryKind =
    activeKind !== 'audio' && hasAudio
      ? 'audio'
      : activeKind === 'audio' && primaryWork
        ? primaryWork
        : activeKind === 'transfer' && hasToolbox
          ? 'toolbox'
          : activeKind === 'transfer' && hasCompleted
            ? 'completed'
            : null

  const transferFrac = !hasTransfer ? 0 : localsendProgress.totalBytes > 0 ? (localsendProgress.bytesSent || 0) / localsendProgress.totalBytes : localsendProgress.total > 0 ? (localsendProgress.current || 1) / localsendProgress.total : 0.05
  const tbProg = toolboxTask.progress
  const toolboxFrac = !hasToolbox ? 0 : typeof tbProg.overallPercent === 'number' ? tbProg.overallPercent / 100 : tbProg.totalCount > 0 ? tbProg.currentIndex / tbProg.totalCount : 0.08
  const surfaceClass = isDark ? 'border-white/12 bg-[#161620]/94 text-base-content' : 'border-base-300/90 bg-white/95 text-base-content'

  return createPortal(
    <div data-ripple-ignore="true" style={{ zIndex: 196 }} className={`pointer-events-none fixed right-5 flex items-end gap-2 transition-[bottom] duration-200 ${raised ? 'bottom-[84px]' : 'bottom-6'}`}>
      {secondaryKind ? (
        <motion.button
          type="button" layout={!reduced} onClick={() => setFocusMode(secondaryKind)}
          aria-label={secondaryKind === 'audio' ? '切换到后台音乐控制' : '切换到后台传输任务'}
          initial={reduced ? false : { opacity: 0, scale: 0.85 }} animate={{ opacity: 1, scale: 1 }} exit={reduced ? undefined : { opacity: 0, scale: 0.85 }}
          className={`pointer-events-auto flex h-10 w-10 items-center justify-center rounded-full border shadow-xl backdrop-blur-2xl transition hover:scale-105 ${surfaceClass}`}
        >
          {secondaryKind === 'audio' ? (
            <LevelMeter playing={Boolean(globalAudio?.playing)} />
          ) : secondaryKind === 'completed' ? (
            <CheckCircle size={18} weight="fill" className="text-emerald-500" />
          ) : (
            <CircularRing fraction={secondaryKind === 'transfer' ? transferFrac : toolboxFrac} size={22} />
          )}
        </motion.button>
      ) : null}

      <motion.div
        layout={!reduced}
        initial={reduced ? false : { opacity: 0, y: 14, scale: 0.95 }} animate={{ opacity: 1, y: 0, scale: 1 }} exit={reduced ? undefined : { opacity: 0, y: 10, scale: 0.95 }}
        transition={reduced ? { duration: 0.1 } : { type: 'spring', stiffness: 420, damping: 32 }}
        className={`pointer-events-auto overflow-hidden border shadow-2xl backdrop-blur-2xl ${expanded ? 'w-80 rounded-[22px] p-3.5' : 'rounded-full px-3.5 py-2'} ${surfaceClass}`}
      >
        {activeKind === 'transfer' && hasTransfer ? (
          <div>
            <button type="button" aria-expanded={expanded} onClick={() => setExpanded(p => !p)} className="flex w-full cursor-pointer items-center gap-2.5 bg-transparent p-0 text-left rounded-xl">
              <span className="flex h-7 w-7 shrink-0 items-center justify-center rounded-full bg-primary/14 text-primary-ink"><DeviceTablet size={14} weight="bold" /></span>
              <div className="min-w-0 flex-1">
                <p className="truncate text-xs font-semibold">{localsendProgress.title || '传输到平板'}</p>
                <p className="text-[11px] text-base-content/68">
                  {localsendProgress.stage === 'preparing' ? '视频适配转码中…' : (
                    <RollingDigits value={`${localsendProgress.current || 1}/${localsendProgress.total || 1}${(localsendProgress.bytesPerSecond || 0) >= 102400 ? ` · ${(localsendProgress.bytesPerSecond / 1048576).toFixed(1)} MB/s` : ''}`} />
                  )}
                </p>
              </div>
              <CircularRing fraction={transferFrac} size={24} />
            </button>
            {expanded ? (
              <div className="mt-2.5 flex items-center gap-2.5 border-t border-base-300/60 pt-2">
                <ParticleDocBadge ext={inferExtFromTask(localsendProgress.title, '')} progress={transferFrac * 100} done={transferFrac >= 0.995} size={32} />
                <div className="min-w-0 flex-1">
                  <SpringProgressBar value={transferFrac * 100} height={6} />
                  {localsendProgress.totalBytes > 0 ? (
                    <p className="mt-1 flex justify-between text-[11px] text-base-content/68"><RollingDigits value={formatBytes(localsendProgress.bytesSent || 0)} /><span>{formatBytes(localsendProgress.totalBytes)}</span></p>
                  ) : null}
                </div>
              </div>
            ) : null}
          </div>
        ) : null}

        {activeKind === 'toolbox' && hasToolbox ? (
          <div>
            <div className="flex items-center gap-2.5">
              <button type="button" aria-expanded={expanded} onClick={() => setExpanded(p => !p)} className="flex min-w-0 flex-1 cursor-pointer items-center gap-2.5 bg-transparent p-0 text-left rounded-xl">
                <CircularRing fraction={toolboxFrac} size={24} />
                <div className="min-w-0 flex-1">
                  <p className="truncate text-xs font-semibold">{tbProg.message || '后台处理中…'}</p>
                  {tbProg.totalCount > 0 ? <p className="text-[11px] text-base-content/68"><RollingDigits value={`${tbProg.currentIndex} / ${tbProg.totalCount}`} /></p> : null}
                </div>
              </button>
              {onReopenTask ? (
                <button
                  type="button"
                  onClick={() => onReopenTask(taskKind)}
                  aria-label="打开任务详情窗口"
                  className="btn btn-xs btn-primary btn-soft h-6 min-h-0 rounded-full px-2.5 text-[11px]"
                >
                  查看
                </button>
              ) : null}
              {tbProg.cancellable !== false && onCancelToolbox ? (
                <button type="button" disabled={toolboxTask.cancelling} onClick={onCancelToolbox} aria-label="停止后台任务" className="btn btn-xs btn-error btn-soft h-6 min-h-0 rounded-full px-2 text-[11px]">
                  <Stop size={11} weight="fill" /><span>{toolboxTask.cancelling ? '停止中' : '停止'}</span>
                </button>
              ) : null}
            </div>
            {expanded ? <SpringProgressBar value={toolboxFrac * 100} height={6} className="mt-2" /> : null}
          </div>
        ) : null}

        {activeKind === 'completed' && hasCompleted ? (
          <div className="flex items-center gap-2.5">
            <button
              type="button"
              onClick={() => onOpenCompleted?.(completedTask)}
              className="flex min-w-0 flex-1 cursor-pointer items-center gap-2.5 bg-transparent p-0 text-left rounded-xl"
            >
              <span className="flex h-7 w-7 shrink-0 items-center justify-center rounded-full bg-emerald-500/16 text-emerald-600 dark:text-emerald-400">
                <CheckCircle size={16} weight="fill" />
              </span>
              <div className="min-w-0 max-w-[200px]">
                <p className="truncate text-xs font-semibold">{completedTask.title || '后台任务已完成'}</p>
                {completedTask.subtitle ? <p className="truncate text-[11px] text-base-content/68">{completedTask.subtitle}</p> : null}
              </div>
            </button>
            <button
              type="button"
              onClick={() => onOpenCompleted?.(completedTask)}
              className="btn btn-xs btn-primary h-7 min-h-0 shrink-0 rounded-full px-3 text-[11px]"
            >
              {completedTask.actionLabel || '查看并保存'}
            </button>
            <button
              type="button"
              aria-label="关闭完成提示"
              onClick={() => onDismissCompleted?.()}
              className="inline-flex h-6 w-6 shrink-0 items-center justify-center rounded-full text-base-content/65 transition hover:bg-base-content/10 hover:text-base-content"
            >
              <X size={12} weight="bold" />
            </button>
          </div>
        ) : null}

        {activeKind === 'audio' && hasAudio ? (
          <div>
            <div className="flex items-center gap-2.5">
              <button type="button" aria-expanded={expanded} onClick={() => setExpanded(p => !p)} className="flex min-w-0 flex-1 cursor-pointer items-center gap-2.5 bg-transparent p-0 text-left rounded-xl">
                {globalAudio.item?.previewUrl ? (
                  <img src={globalAudio.item.previewUrl} alt={globalAudio.item.title} className="h-7 w-7 shrink-0 rounded-full object-cover ring-1 ring-base-300" />
                ) : (
                  <span className="flex h-7 w-7 shrink-0 items-center justify-center rounded-full bg-primary/14 text-primary-ink"><MusicNotes size={14} weight="fill" /></span>
                )}
                <div className="min-w-0 flex-1">
                  <p className="truncate text-xs font-semibold">{globalAudio.track.name}</p>
                  {expanded ? <p className="truncate text-[11px] text-base-content/68">{globalAudio.item?.title}</p> : null}
                </div>
                <LevelMeter playing={Boolean(globalAudio.playing)} />
              </button>
              <button type="button" aria-label={globalAudio.playing ? '暂停音乐' : '播放音乐'} onClick={toggleGlobalAudio} className="inline-flex h-7 w-7 shrink-0 items-center justify-center rounded-full bg-primary text-primary-content transition hover:brightness-110">
                {globalAudio.playing ? <Pause size={13} weight="fill" /> : <Play size={13} weight="fill" />}
              </button>
              <button type="button" aria-label="关闭音乐浮窗" onClick={closeGlobalAudio} className="inline-flex h-6 w-6 shrink-0 items-center justify-center rounded-full text-base-content/68 transition hover:bg-base-content/10 hover:text-base-content">
                <X size={12} weight="bold" />
              </button>
            </div>
            <AnimatePresence>
              {expanded ? (
                <motion.div initial={reduced ? false : { opacity: 0, height: 0 }} animate={{ opacity: 1, height: 'auto' }} exit={reduced ? undefined : { opacity: 0, height: 0 }} className="mt-2.5 overflow-hidden border-t border-base-300/60 pt-2.5">
                  <div className="flex items-center gap-2 text-[11px] text-base-content/68">
                    <RollingDigits value={formatClock(globalAudio.currentTime)} />
                    <input type="range" aria-label="音乐播放进度" min={0} max={globalAudio.duration || 100} step={0.1} value={Math.min(globalAudio.currentTime || 0, globalAudio.duration || 100)} disabled={!globalAudio.duration} onChange={e => seekGlobalAudio(Number(e.target.value))} className="range range-primary range-xs flex-1" />
                    <RollingDigits value={formatClock(globalAudio.duration)} />
                  </div>
                  <div className="mt-2 flex items-center justify-center gap-3">
                    <button type="button" aria-label="上一首" onClick={() => stepGlobalAudioTrack(-1)} className="btn btn-ghost btn-xs h-7 w-7 rounded-full p-0"><SkipBack size={14} weight="fill" /></button>
                    <button type="button" aria-label={globalAudio.playing ? '暂停' : '播放'} onClick={toggleGlobalAudio} className="btn btn-primary btn-xs h-8 w-8 rounded-full p-0">{globalAudio.playing ? <Pause size={15} weight="fill" /> : <Play size={15} weight="fill" />}</button>
                    <button type="button" aria-label="下一首" onClick={() => stepGlobalAudioTrack(1)} className="btn btn-ghost btn-xs h-7 w-7 rounded-full p-0"><SkipForward size={14} weight="fill" /></button>
                  </div>
                </motion.div>
              ) : null}
            </AnimatePresence>
          </div>
        ) : null}
      </motion.div>
    </div>,
    document.body,
  )
}
