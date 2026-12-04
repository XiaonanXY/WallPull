import { ArrowRight, ArrowSquareOut, CloudArrowDown, ShieldCheck, StopCircle, WarningCircle, X } from '@phosphor-icons/react'
import { APP_INFO, formatBytes } from '../appConfig.js'
import { useCloudUpdateState } from '../hooks/useActivityStore.js'
import ModalShell from './ui/ModalShell.jsx'
import SpringProgressBar, { SpringPercentText } from './ui/SpringProgressBar.jsx'

function formatDate(iso) {
  if (!iso) return ''
  const d = new Date(iso)
  return Number.isNaN(d.getTime()) ? '' : d.toLocaleDateString('zh-CN', { year: 'numeric', month: '2-digit', day: '2-digit' })
}

export default function CloudUpdateDialog({
  open: openProp,
  state: stateProp,
  isNative,
  onStartDownload,
  onCancelDownload,
  onOpenReleasePage,
  onClose,
}) {
  const storeState = useCloudUpdateState()
  const state = stateProp ?? storeState
  const open = openProp ?? state?.open
  const info = state?.info ?? null
  const downloading = Boolean(state?.downloading)
  const progress = state?.progress ?? null
  const error = state?.error || ''
  const canAutoUpdate = Boolean(isNative && info?.canSelfReplace && info?.downloadUrl)
  const applying = progress?.stage === 'applying' || progress?.stage === 'verifying'
  const pct = Number.isFinite(progress?.percent) ? Math.max(0, Math.min(100, progress.percent)) : null
  const releaseUrl = info?.htmlUrl || APP_INFO.releasesUrl
  const published = formatDate(info?.publishedAt)

  return (
    <ModalShell
      open={Boolean(open && info)}
      onClose={() => { if (!applying) onClose?.() }}
      priority={65}
      variant="compact"
      ariaLabel="GitHub 云更新"
      backdropClassName="z-65 bg-black/58 p-4 backdrop-blur-[4px]"
      panelClassName="flex w-full max-w-lg flex-col overflow-hidden rounded-[22px] border border-base-300 bg-base-100 text-base-content shadow-2xl"
    >
      <header className="flex items-center justify-between gap-3 border-b border-base-300/70 px-5 py-4">
        <div className="flex min-w-0 items-center gap-3">
          <div className="flex h-10 w-10 shrink-0 items-center justify-center rounded-2xl bg-primary/14 text-primary-ink">
            <CloudArrowDown size={21} weight="bold" />
          </div>
          <div className="min-w-0">
            <h2 className="truncate text-base font-semibold tracking-tight">发现新版本 · 云更新</h2>
            <div className="mt-0.5 flex flex-wrap items-center gap-1.5 text-xs text-base-content/68">
              <span className="tabular-nums">v{info?.currentVersion || APP_INFO.version}</span>
              <ArrowRight size={11} weight="bold" />
              <span className="rounded-full bg-primary/14 px-2 py-0.5 font-semibold text-primary-ink tabular-nums">{info?.latestTag}</span>
              {info?.assetSize ? <span className="tabular-nums">· {formatBytes(info.assetSize)}</span> : null}
              {published ? <span className="tabular-nums">· {published}</span> : null}
            </div>
          </div>
        </div>
        <button
          type="button"
          className="btn btn-ghost btn-sm h-8 w-8 min-w-0 px-0"
          disabled={applying}
          aria-label="关闭云更新弹窗"
          onClick={onClose}
        >
          <X size={16} weight="bold" />
        </button>
      </header>

      <div className="space-y-3.5 px-5 py-4">
        <div className="wp-subtle-scroll max-h-56 overflow-y-auto rounded-2xl border border-base-300/70 bg-base-200/45 p-3.5 text-xs leading-relaxed text-base-content/80 whitespace-pre-wrap">
          {info?.notes?.trim()
            ? info.notes.trim()
            : '已通过 GitHub Releases 检测到最新稳定版本。点击下方「立即云更新并重启」即可自动下载并完成原地无缝升级。'}
        </div>

        {info?.sha256Url ? (
          <div className="flex items-center gap-2 rounded-xl bg-emerald-500/10 px-3 py-2 text-xs text-emerald-700 dark:text-emerald-300">
            <ShieldCheck size={16} weight="fill" className="shrink-0" />
            <span>本次发布附带官方 SHA-256 校验文件，下载完成后将自动核验完整性再替换。</span>
          </div>
        ) : null}

        {!canAutoUpdate && info ? (
          <div className="flex items-start gap-2 rounded-xl bg-amber-500/10 px-3 py-2 text-xs text-amber-700 dark:text-amber-300">
            <WarningCircle size={16} weight="fill" className="mt-0.5 shrink-0" />
            <span>
              {!isNative
                ? '浏览器预览模式不支持自动替换主程序，请在 Windows 客户端内更新或前往 GitHub 下载。'
                : info.cannotReplaceReason || '该 GitHub Release 未附带独立的 Windows 可执行程序，请前往发布页手动下载。'}
            </span>
          </div>
        ) : null}

        {downloading && progress ? (
          <div className="space-y-2 rounded-2xl border border-primary/25 bg-primary/6 px-3.5 py-3">
            <div className="flex items-center justify-between gap-2 text-xs">
              <span className="truncate font-medium text-base-content">{progress.message || '正在下载更新…'}</span>
              <SpringPercentText value={pct} className="shrink-0 font-semibold text-primary-ink" />
            </div>
            <SpringProgressBar value={pct} height={6} />
            <div className="flex items-center justify-between text-[11px] text-base-content/68 tabular-nums">
              <span>
                {progress.downloadedBytes > 0
                  ? `${formatBytes(progress.downloadedBytes)}${progress.totalBytes > 0 ? ` / ${formatBytes(progress.totalBytes)}` : ''}`
                  : '正在建立安全连接…'}
              </span>
              <span>{progress.bytesPerSecond > 0 ? `${formatBytes(progress.bytesPerSecond)}/s` : ''}</span>
            </div>
          </div>
        ) : null}

        {error ? (
          <div role="alert" className="flex items-start gap-2 rounded-xl border border-error/25 bg-error/10 px-3 py-2 text-xs text-error">
            <WarningCircle size={16} weight="fill" className="mt-0.5 shrink-0" />
            <span>{error}</span>
          </div>
        ) : null}
      </div>

      <footer className="flex items-center justify-between gap-2 border-t border-base-300/70 bg-base-200/30 px-5 py-3.5">
        <button
          type="button"
          className="btn btn-ghost btn-sm gap-1.5"
          disabled={applying}
          onClick={() => onOpenReleasePage?.({ url: releaseUrl })}
        >
          <ArrowSquareOut size={14} weight="bold" />
          <span>GitHub 发布页</span>
        </button>

        <div className="flex items-center gap-2">
          {downloading ? (
            <button
              type="button"
              className="btn btn-ghost btn-sm gap-1.5 text-error hover:bg-error/10"
              disabled={applying}
              onClick={onCancelDownload}
            >
              <StopCircle size={15} weight="fill" />
              <span>{applying ? '正在替换重启…' : '取消下载'}</span>
            </button>
          ) : (
            <>
              <button type="button" className="btn btn-ghost btn-sm" onClick={onClose}>稍后再说</button>
              {canAutoUpdate ? (
                <button type="button" className="btn btn-primary btn-sm gap-1.5" onClick={onStartDownload}>
                  <CloudArrowDown size={15} weight="bold" />
                  <span>立即云更新并重启</span>
                </button>
              ) : null}
            </>
          )}
        </div>
      </footer>
    </ModalShell>
  )
}
