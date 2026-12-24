import { useEffect, useId, useMemo, useState } from 'react'
import { ArrowSquareOut, FilmStrip, Trash, WarningCircle, X } from '@phosphor-icons/react'
import { corsMode, formatBytes, isLocalImportedWorkshop, sumDistinctWorkshopBytes } from '../appConfig.js'
import HoldToConfirmButton from './ui/HoldToConfirmButton.jsx'
import ModalShell from './ui/ModalShell.jsx'

export default function DeleteConfirmDialog({ items = [], isNative = false, onOpenWorkshop, onConfirm, onCancel }) {
  const open = Array.isArray(items) && items.length > 0
  const titleId = useId()
  const [alsoDeleteVault, setAlsoDeleteVault] = useState(false)
  const allVaultOnly = open && items.every(item => Boolean(item.isVaultOnly))
  const anyVaultOnly = open && items.some(item => Boolean(item.isVaultOnly))
  const anyBackedUpWorkshop = open && items.some(item => item.isArchivedOffline && !item.isVaultOnly)
  const showVaultCheckbox = !allVaultOnly && (anyBackedUpWorkshop || anyVaultOnly)

  useEffect(() => { if (open) setAlsoDeleteVault(false) }, [open])

  const single = open && items.length === 1 ? items[0] : null
  const totalBytes = useMemo(() => (open ? sumDistinctWorkshopBytes(items) : 0), [items, open])

  const thumb = single ? single.previewUrl || (single.type !== 'video' ? single.mediaUrl : '') : ''

  return (
    <ModalShell
      open={open} onClose={onCancel} priority={70} variant="compact" role="alertdialog"
      ariaLabelledBy={titleId}
      backdropClassName="z-70 bg-black/52 p-4 backdrop-blur-[3px]"
      panelClassName="w-full max-w-md overflow-hidden rounded-[22px] border border-base-300 bg-base-100 p-6 text-base-content shadow-2xl"
    >
      <div className="flex items-start justify-between gap-3">
        <div className="flex items-center gap-3">
          <span className="inline-flex h-10 w-10 shrink-0 items-center justify-center rounded-2xl bg-error/12 text-error"><Trash size={20} weight="fill" /></span>
          <h2 id={titleId} className="text-base font-semibold">{single ? '删除此壁纸？' : `删除已选 ${items.length} 项壁纸？`}</h2>
        </div>
        <button type="button" className="btn btn-ghost btn-sm h-8 w-8 min-w-0 rounded-full px-0" aria-label="取消删除" onClick={onCancel}><X size={15} weight="bold" /></button>
      </div>

      {single ? (
        <div className="mt-4 flex items-center gap-3 rounded-2xl border border-base-300/80 bg-base-200/45 p-3">
          {thumb ? <img src={thumb} crossOrigin={corsMode(thumb)} decoding="async" alt="" className="h-14 w-14 shrink-0 rounded-xl object-cover" /> : single.type === 'video' ? (
            <div className="flex h-14 w-14 shrink-0 items-center justify-center rounded-xl bg-base-300/60 text-base-content/68"><FilmStrip size={22} weight="duotone" /></div>
          ) : null}
          <div className="min-w-0 flex-1">
            <p className="break-words text-sm font-medium leading-snug">{single.title}</p>
            <p className="mt-0.5 text-xs text-base-content/68">
              {single.type === 'video' ? '视频' : '图片'}{single.resolution ? ` · ${single.resolution}` : ''}{totalBytes > 0 ? ` · 释放 ${formatBytes(totalBytes)}` : ''}
            </p>
          </div>
        </div>
      ) : (
        <div className="mt-4 rounded-2xl border border-base-300/80 bg-base-200/45 p-3.5">
          <p className="text-sm font-medium">共选中 {items.length} 项本地壁纸，可释放约 {formatBytes(totalBytes)} 磁盘空间</p>
          <p className="mt-1 break-words text-xs leading-relaxed text-base-content/68">包含：{items.slice(0, 3).map(it => it.title).join('、')}{items.length > 3 ? ` 等 ${items.length} 项` : ''}</p>
        </div>
      )}

      <div className="mt-3 flex items-start gap-2 rounded-xl bg-warning/10 px-3 py-2 text-xs leading-relaxed text-base-content/75">
        <WarningCircle size={15} weight="fill" className="mt-0.5 shrink-0 text-warning" />
        <span>
          {allVaultOnly
            ? '当前壁纸原工坊副本已离线，仅存于「离线永久保险箱」，确认后将移入 Windows 回收站（可随时从回收站还原）。'
            : '若壁纸仍在 Steam 创意工坊订阅列表中，下次 Steam 启动可能会自动重新下载；如需彻底移除请同步在 Steam 取消订阅。'}
        </span>
      </div>

      {showVaultCheckbox ? (
        <label className="mt-3 flex cursor-pointer items-center gap-2 rounded-xl border border-base-300/75 bg-base-200/45 px-3 py-2 text-xs font-medium text-base-content/85">
          <input type="checkbox" className="checkbox checkbox-xs checkbox-error" checked={alsoDeleteVault} onChange={e => setAlsoDeleteVault(e.target.checked)} />
          <span>同时移除「离线永久保险箱」备份（不勾选则保留保险箱备份与离线孤本）</span>
        </label>
      ) : null}

      <div className="mt-5 space-y-2.5">
        <HoldToConfirmButton
          fullWidth
          tone="danger"
          duration={1150}
          label="按住移入回收站"
          confirmedLabel="已移入回收站"
          disabled={!isNative}
          onConfirm={() => onConfirm?.(allVaultOnly ? true : alsoDeleteVault)}
        />
        <div className="flex flex-wrap items-center justify-between gap-2">
          {single?.workshopId && !isLocalImportedWorkshop(single.workshopId) && !single.isWeLocalProject ? (
            <button type="button" className="btn btn-ghost btn-xs gap-1 text-xs" disabled={!isNative} onClick={() => onOpenWorkshop?.(single)}><ArrowSquareOut size={13} weight="bold" />Steam 创意工坊</button>
          ) : <span />}
          <button type="button" className="btn btn-ghost btn-xs px-3 text-xs" onClick={onCancel}>取消</button>
        </div>
      </div>
    </ModalShell>
  )
}
