import { StopCircle } from '@phosphor-icons/react'
import { clamp, formatBytes } from '../../appConfig.js'

function formatEta(seconds) {
  if (!Number.isFinite(seconds) || seconds <= 0) return null
  const s = Math.round(seconds)
  if (s < 60) return `剩余约 ${s} 秒`
  const m = Math.floor(s / 60), rem = s % 60
  return rem > 0 ? `剩余约 ${m} 分 ${rem} 秒` : `剩余约 ${m} 分钟`
}

export default function FluxProgressBar({ progress, cancelling = false, onCancel = null, className = '' }) {
  if (!progress) return null
  const pct = Number.isFinite(progress.filePercent)
    ? clamp(progress.filePercent, 0, 100)
    : Number.isFinite(progress.overallPercent)
      ? clamp(progress.overallPercent, 0, 100)
      : null
  const etaLabel = formatEta(progress.etaSeconds)
  const savedLabel = Number(progress.savedBytes) > 0 ? formatBytes(progress.savedBytes) : null
  const showCancel = Boolean(onCancel && progress.cancellable === true)

  return (
    <div className={`rounded-xl border border-base-300/80 bg-base-100 px-3.5 py-2.5 ${className}`}>
      <div role="status" aria-live="polite" className="space-y-2">
        <div className="flex flex-wrap items-center justify-between gap-2.5">
          <div className="flex min-w-0 flex-1 items-center gap-2">
            <span className="h-2 w-2 shrink-0 rounded-full bg-primary animate-pulse" aria-hidden="true" />
            <span className="truncate text-xs font-medium text-base-content">{progress.message || '正在处理…'}</span>
            {savedLabel ? (
              <span className="shrink-0 rounded-full bg-emerald-500/12 px-2 py-0.5 text-[11px] font-semibold tabular-nums text-emerald-600 dark:text-emerald-400">已省 {savedLabel}</span>
            ) : null}
          </div>
          <div className="flex shrink-0 items-center gap-2">
            {etaLabel ? <span className="text-[11px] tabular-nums text-base-content/55">{etaLabel}</span> : null}
            {pct !== null ? <span className="text-xs font-semibold tabular-nums text-primary-ink">{Math.round(pct)}%</span> : null}
            {showCancel ? (
              <button type="button" disabled={cancelling} onClick={onCancel} className="btn btn-ghost btn-xs h-6.5 gap-1 rounded-full px-2 text-error hover:bg-error/10">
                <StopCircle size={13} weight="fill" />
                <span>{cancelling ? '正在终止…' : '停止'}</span>
              </button>
            ) : null}
          </div>
        </div>
        <div className="flux-bar-track" style={{ height: 4 }}>
          <div className={`flux-bar-fill${pct !== null ? '' : ' is-indeterminate'}`} style={pct !== null ? { width: `${pct}%` } : undefined} />
        </div>
      </div>
    </div>
  )
}
