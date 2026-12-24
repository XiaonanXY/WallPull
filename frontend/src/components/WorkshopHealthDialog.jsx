import { useEffect, useId, useMemo, useState } from 'react'
import {
  ArrowsClockwise, Check, FolderOpen, ShieldCheck, ShieldWarning,
  Trash, Vault, WarningCircle, X,
} from '@phosphor-icons/react'
import { formatBytes } from '../appConfig.js'
import { useToolboxTask } from '../hooks/useActivityStore.js'
import HoldToConfirmButton from './ui/HoldToConfirmButton.jsx'
import ModalShell from './ui/ModalShell.jsx'

export default function WorkshopHealthDialog({
  open = false,
  loading = false,
  report = null,
  error = '',
  isNative = false,
  busy = false,
  onRescan,
  onCleanZombies,
  onArchiveDelisted,
  onOpenFolder,
  onClose,
}) {
  const titleId = useId()
  const { busy: taskBusy } = useToolboxTask()
  const isBusy = busy || taskBusy
  const [selectedDirs, setSelectedDirs] = useState([])

  const zombies = useMemo(() => report?.zombies ?? [], [report?.zombies])
  const delisted = useMemo(() => report?.delisted ?? [], [report?.delisted])
  const unarchivedDelisted = useMemo(() => delisted.filter(d => !d.isArchived), [delisted])

  useEffect(() => {
    if (open && zombies.length) {
      setSelectedDirs(zombies.map(z => z.directory))
    } else if (open) {
      setSelectedDirs([])
    }
  }, [open, zombies])

  const selectedSet = useMemo(() => new Set(selectedDirs), [selectedDirs])
  const selectedZombieBytes = useMemo(
    () => zombies.filter(z => selectedSet.has(z.directory)).reduce((sum, z) => sum + (z.sizeBytes || 0), 0),
    [selectedSet, zombies],
  )
  const allZombiesSelected = zombies.length > 0 && zombies.every(z => selectedSet.has(z.directory))

  return (
    <ModalShell
      open={open}
      onClose={onClose}
      priority={60}
      variant="large"
      ariaLabelledBy={titleId}
      backdropClassName="z-60 bg-black/55 p-4 backdrop-blur-[3px]"
      panelClassName="flex max-h-[85vh] w-full max-w-[780px] flex-col overflow-hidden rounded-[24px] border border-base-300 bg-base-100 text-base-content shadow-2xl"
    >
      <div className="flex shrink-0 items-center justify-between gap-3 border-b border-base-300/75 px-6 py-4">
        <div className="flex items-center gap-2.5">
          <span className="inline-flex h-9 w-9 shrink-0 items-center justify-center rounded-xl bg-amber-500/14 text-amber-600 dark:text-amber-300">
            <ShieldWarning size={18} weight="fill" />
          </span>
          <div>
            <h2 id={titleId} className="text-base font-semibold">Steam 工坊体检与绝版保护</h2>
            <p className="text-xs text-base-content/64">清理 Steam 退订残留僵尸目录，核验已被作者删库的绝版壁纸</p>
          </div>
        </div>
        <div className="flex items-center gap-1.5">
          <button
            type="button"
            disabled={!isNative || loading}
            onClick={() => onRescan?.(true)}
            className="btn btn-xs wp-action-btn h-7 gap-1 rounded-full px-3 text-xs"
          >
            {loading ? <span className="loading loading-spinner loading-xs" /> : <ArrowsClockwise size={12} weight="bold" />}
            <span>联网核验绝版</span>
          </button>
          <button type="button" aria-label="关闭工坊体检" onClick={onClose} className="btn btn-ghost btn-sm h-8 w-8 min-w-0 rounded-full px-0">
            <X size={15} weight="bold" />
          </button>
        </div>
      </div>

      <div className="wp-subtle-scroll min-h-0 flex-1 space-y-4 overflow-y-auto px-6 py-5">
        {error ? (
          <div role="alert" className="flex items-center gap-2 rounded-xl border border-error/25 bg-error/10 px-3.5 py-2.5 text-xs text-error">
            <WarningCircle size={15} weight="fill" className="shrink-0" />
            <span>{error}</span>
          </div>
        ) : null}

        {loading && !report ? (
          <div className="flex flex-col items-center justify-center gap-3 py-14 text-center">
            <span className="loading loading-spinner loading-md text-primary" />
            <p className="text-sm font-medium text-base-content/80">正在比对 Steam 订阅记录并核验绝版壁纸…</p>
          </div>
        ) : (
          <>
            <section className="space-y-3 rounded-2xl border border-base-300/80 bg-base-200/40 p-4">
              <div className="flex flex-wrap items-center justify-between gap-2">
                <div className="flex items-center gap-2">
                  <Trash size={16} weight="fill" className="text-error" />
                  <h3 className="text-sm font-semibold">Steam 退订僵尸残留</h3>
                  <span className="rounded-full bg-base-300/70 px-2 py-0.5 tabular-nums text-[11px] font-medium text-base-content/75">
                    {zombies.length} 个目录 · {report?.zombieTotalBytes > 0 ? formatBytes(report.zombieTotalBytes) : '0 B'}
                  </span>
                </div>
                {zombies.length > 0 ? (
                  <button
                    type="button"
                    className="btn btn-ghost btn-xs text-xs"
                    onClick={() => setSelectedDirs(allZombiesSelected ? [] : zombies.map(z => z.directory))}
                  >
                    {allZombiesSelected ? '取消全选' : '全选'}
                  </button>
                ) : null}
              </div>

              {!report?.acfFound ? (
                <p className="text-xs text-base-content/65">未找到 Steam 订阅记录，暂时无法检测残留目录。</p>
              ) : zombies.length === 0 ? (
                <div className="flex items-center gap-2 rounded-xl bg-emerald-500/10 px-3 py-2.5 text-xs text-emerald-700 dark:text-emerald-300">
                  <ShieldCheck size={15} weight="fill" />
                  <span>工坊目录非常干净，没有发现退订后残留的僵尸文件夹。</span>
                </div>
              ) : (
                <>
                  <ul className="wp-subtle-scroll max-h-48 space-y-1.5 overflow-y-auto pr-1">
                    {zombies.map(z => {
                      const checked = selectedSet.has(z.directory)
                      return (
                        <li key={z.directory} className="flex items-center justify-between gap-2 rounded-xl border border-base-300/70 bg-base-100 px-3 py-2 text-xs">
                          <button
                            type="button"
                            onClick={() => setSelectedDirs(prev => (prev.includes(z.directory) ? prev.filter(d => d !== z.directory) : [...prev, z.directory]))}
                            className="flex min-w-0 flex-1 items-center gap-2.5 text-left"
                          >
                            <span className={`inline-flex h-4 w-4 shrink-0 items-center justify-center rounded-full border transition-colors ${checked ? 'border-error bg-error text-white' : 'border-base-content/30 bg-base-100 text-transparent'}`}>
                              <Check size={10} weight="bold" />
                            </span>
                            <div className="min-w-0">
                              <p className="truncate font-medium">{z.title}</p>
                              <p className="truncate text-[11px] text-base-content/58 tabular-nums">ID {z.workshopId}</p>
                            </div>
                          </button>
                          <div className="flex shrink-0 items-center gap-2">
                            <span className="font-semibold tabular-nums text-error">{formatBytes(z.sizeBytes)}</span>
                            <button
                              type="button"
                              aria-label={`打开目录 ${z.title}`}
                              onClick={() => onOpenFolder?.(z.directory)}
                              className="inline-flex h-6 w-6 items-center justify-center rounded-full text-base-content/65 hover:bg-base-content/10 hover:text-base-content"
                            >
                              <FolderOpen size={13} weight="bold" />
                            </button>
                          </div>
                        </li>
                      )
                    })}
                  </ul>
                  <div className="pt-1">
                    <HoldToConfirmButton
                      fullWidth
                      tone="danger"
                      duration={1100}
                      disabled={!isNative || !selectedDirs.length || loading}
                      label={selectedDirs.length ? `按住清理已选 ${selectedDirs.length} 项（释放 ${formatBytes(selectedZombieBytes)}）` : '请先勾选残留目录'}
                      confirmedLabel="已移入回收站"
                      onConfirm={() => onCleanZombies?.(selectedDirs)}
                    />
                  </div>
                </>
              )}
            </section>

            <section className="space-y-3 rounded-2xl border border-base-300/80 bg-base-200/40 p-4">
              <div className="flex flex-wrap items-center justify-between gap-2">
                <div className="flex items-center gap-2">
                  <Vault size={16} weight="fill" className="text-primary-ink" />
                  <h3 className="text-sm font-semibold">绝版壁纸保护雷达</h3>
                  {delisted.length > 0 ? (
                    <span className="rounded-full bg-amber-500/15 px-2 py-0.5 tabular-nums text-[11px] font-semibold text-amber-700 dark:text-amber-300">
                      发现 {delisted.length} 项已下架
                    </span>
                  ) : null}
                </div>
                {unarchivedDelisted.length > 0 ? (
                  <button
                    type="button"
                    disabled={!isNative || isBusy}
                    onClick={() => onArchiveDelisted?.(unarchivedDelisted.map(d => d.id))}
                    className="btn btn-primary btn-xs h-7 gap-1 rounded-full px-3 text-xs"
                  >
                    <Vault size={12} weight="fill" />一键转入离线保险箱 ({unarchivedDelisted.length})
                  </button>
                ) : null}
              </div>

              {report?.onlineNote ? <p className="text-xs text-base-content/65">{report.onlineNote}</p> : null}

              {delisted.length > 0 ? (
                <ul className="wp-subtle-scroll max-h-52 space-y-1.5 overflow-y-auto pr-1">
                  {delisted.map(item => (
                    <li key={item.id} className="flex items-center justify-between gap-2 rounded-xl border border-base-300/70 bg-base-100 px-3 py-2 text-xs">
                      <div className="min-w-0 flex-1">
                        <p className="truncate font-medium">{item.title}</p>
                        <p className="truncate text-[11px] text-base-content/62">{item.reason}</p>
                      </div>
                      <div className="flex shrink-0 items-center gap-2">
                        <span className="tabular-nums text-base-content/65">{formatBytes(item.sizeBytes)}</span>
                        {item.isArchived ? (
                          <span className="inline-flex items-center gap-1 rounded-full bg-emerald-500/14 px-2 py-0.5 text-[10.5px] font-medium text-emerald-700 dark:text-emerald-300">
                            <ShieldCheck size={11} weight="fill" />已入保险箱
                          </span>
                        ) : (
                          <button
                            type="button"
                            disabled={!isNative || isBusy}
                            onClick={() => onArchiveDelisted?.([item.id])}
                            className="btn btn-xs btn-primary h-6 rounded-full px-2.5 text-[10.5px]"
                          >
                            备份防丢
                          </button>
                        )}
                      </div>
                    </li>
                  ))}
                </ul>
              ) : null}
            </section>
          </>
        )}
      </div>
    </ModalShell>
  )
}
