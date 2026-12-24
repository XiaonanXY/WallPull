import { useEffect, useMemo, useState } from 'react'
import { ArrowsClockwise, Check, Columns, Compass, Eye, MagnifyingGlass, WarningCircle, X } from '@phosphor-icons/react'
import { clamp, corsMode, formatBytes, isLocalImportedWorkshop, parseResolutionDimensions, sumDistinctWorkshopBytes } from '../appConfig.js'
import HoldToConfirmButton from './ui/HoldToConfirmButton.jsx'
import ImageCompareSlider from './ui/ImageCompareSlider.jsx'
import ModalShell from './ui/ModalShell.jsx'
import RollingDigits from './ui/RollingDigits.jsx'

export default function DuplicateInspectorDialog({ open, loading, result, error = '', isNative, onRescan, onPreview, onOpenWorkshop, onRecycleIds, onClose }) {
  const [selectedIds, setSelectedIds] = useState(() => new Set())
  const [compareState, setCompareState] = useState(null)

  const groups = useMemo(() => result?.groups ?? [], [result])
  const suggestedIds = useMemo(
    () => groups.flatMap(g => g.members.filter(m => !m.recommendedKeep && m.item?.id && !m.item?.isVaultOnly && !m.item?.isWeLocalProject).map(m => m.item.id)),
    [groups],
  )

  useEffect(() => { if (!open) setCompareState(null) }, [open])
  useEffect(() => { setSelectedIds(new Set(suggestedIds)); setCompareState(null) }, [suggestedIds])

  const selectedBytes = useMemo(
    () => sumDistinctWorkshopBytes(groups.flatMap(g => g.members.map(m => m.item)).filter(it => it && selectedIds.has(it.id))),
    [groups, selectedIds],
  )

  const toggleId = id => setSelectedIds(prev => { const n = new Set(prev); if (n.has(id)) n.delete(id); else n.add(id); return n })

  return (
    <ModalShell
      open={Boolean(open)} onClose={onClose} priority={50} variant="large" ariaLabel="相似与重复壁纸智能体检"
      backdropClassName="z-55 bg-black/58 p-4 backdrop-blur-[3px]"
      panelClassName="flex max-h-[86vh] w-full max-w-5xl flex-col overflow-hidden rounded-[22px] border border-base-300 bg-base-100 text-base-content shadow-2xl"
    >
      <header className="flex shrink-0 items-center justify-between gap-4 border-b border-base-300/70 px-6 py-4">
        <div className="flex items-center gap-3">
          <div className="flex h-9 w-9 shrink-0 items-center justify-center rounded-xl bg-primary/14 text-primary-ink"><MagnifyingGlass size={19} weight="bold" /></div>
          <div>
            <h2 className="text-base font-semibold">相似与重复壁纸体检</h2>
            {loading || result ? (
              <p className="text-xs text-base-content/68">
                {loading ? '正在比对全库壁纸…' : `共检测 ${result.scannedCount} 个 · 发现 ${groups.length} 组重复 · 可释放 ${result.totalReclaimableBytes > 0 ? formatBytes(result.totalReclaimableBytes) : '0 B'}`}
              </p>
            ) : null}
          </div>
        </div>
        <div className="flex items-center gap-2">
          <button type="button" className="btn btn-ghost btn-sm" disabled={loading || !isNative} onClick={onRescan}><ArrowsClockwise size={14} weight="bold" className={loading ? 'animate-spin' : ''} />重新检测</button>
          <button type="button" className="btn btn-ghost btn-sm h-8 w-8 min-w-0 px-0" aria-label="关闭体检中心" onClick={onClose}><X size={16} weight="bold" /></button>
        </div>
      </header>

      <div className="wp-subtle-scroll flex-1 space-y-4 overflow-y-auto p-6">
        {loading ? (
          <div className="flex flex-col items-center justify-center gap-3 py-16 text-base-content/75">
            <span className="loading loading-spinner loading-md text-primary-ink" />
            <p className="text-sm">正在比对壁纸画面特征…</p>
          </div>
        ) : error ? (
          <div role="alert" className="flex flex-col items-center justify-center gap-3 rounded-2xl border border-error/25 bg-error/8 py-14 text-center">
            <WarningCircle size={34} weight="fill" className="text-error" />
            <div className="space-y-1 px-6">
              <p className="text-base font-semibold">重复检测未能完成</p>
              <p className="text-xs text-base-content/70 select-text">{error}</p>
            </div>
            <button type="button" className="btn btn-primary btn-sm rounded-full" disabled={!isNative} onClick={onRescan}>
              <ArrowsClockwise size={14} weight="bold" />重试检测
            </button>
          </div>
        ) : !groups.length ? (
          <div className="flex flex-col items-center justify-center gap-2 rounded-2xl border border-base-300/70 bg-base-200/35 py-14 text-center">
            <Check size={34} weight="bold" className="text-success" />
            <p className="text-base font-semibold">壁纸库非常干净，未发现重复壁纸</p>
          </div>
        ) : (
          groups.map((group, groupIdx) => {
            const imgMembers = group.members.filter(m => m.item?.type !== 'video' && (m.item?.mediaUrl || m.item?.previewUrl))
            const keepMember = imgMembers.find(m => m.recommendedKeep) || imgMembers[0]
            const cands = imgMembers.filter(m => m.item?.id !== keepMember?.item?.id)
            const isComparing = compareState?.groupId === group.groupId && Boolean(keepMember && cands.length)
            const candIdx = isComparing ? Math.min(compareState.candidateIdx ?? 0, cands.length - 1) : 0
            const activeCand = isComparing ? cands[candIdx] : null

            return (
              <section key={group.groupId} className="rounded-2xl border border-base-300/80 bg-base-200/30 p-4">
                <div className="mb-3 flex flex-wrap items-center justify-between gap-2">
                  <div className="flex items-center gap-2">
                    <span className="badge badge-sm badge-neutral">第 {groupIdx + 1} 组</span>
                    <span className="text-sm font-semibold">{group.members.length} 项画面相似</span>
                    {keepMember && cands.length > 0 ? (
                      <button type="button" className={`btn btn-xs rounded-full ${isComparing ? 'btn-primary' : 'btn-ghost'}`} onClick={() => setCompareState(isComparing ? null : { groupId: group.groupId, candidateIdx: 0 })}>
                        <Columns size={13} weight="bold" /><span>{isComparing ? '收起对比' : '像素对比'}</span>
                      </button>
                    ) : null}
                  </div>
                  <span className="text-xs font-medium text-base-content/65">清理可节省约 <RollingDigits value={formatBytes(group.reclaimableBytes)} /></span>
                </div>

                {isComparing && keepMember && activeCand ? (
                  <div className="mb-4 rounded-2xl border border-base-300/70 bg-base-100/80 p-3">
                    {cands.length > 1 ? (
                      <div className="mb-2.5 flex flex-wrap items-center gap-1.5">
                        <span className="text-[11px] font-medium text-base-content/60">对比目标：</span>
                        {cands.map((cm, cIdx) => (
                          <button key={cm.item.id} type="button" onClick={() => setCompareState({ groupId: group.groupId, candidateIdx: cIdx })} className={`btn btn-xs rounded-full ${cIdx === candIdx ? 'btn-primary' : 'btn-ghost'}`}>{cm.item.title}</button>
                        ))}
                      </div>
                    ) : null}
                    {(() => {
                      const d = parseResolutionDimensions(keepMember.item.resolution)
                      const ar = d.width > 0 && d.height > 0 ? `${d.width} / ${d.height}` : '16 / 9'
                      const ratioNum = d.width > 0 && d.height > 0 ? clamp(d.width / d.height, 0.25, 4.5) : 16 / 9
                      return (
                        <div className="mx-auto w-full" style={{ maxWidth: `min(100%, calc(20rem * ${ratioNum.toFixed(4)}))` }}>
                          <ImageCompareSlider
                            beforeSrc={keepMember.item.mediaUrl || keepMember.item.previewUrl}
                            afterSrc={activeCand.item.mediaUrl || activeCand.item.previewUrl}
                            beforeLabel={`保留最优 · ${keepMember.item.resolution || ''}`}
                            afterLabel={`候选 · ${activeCand.item.resolution || ''}`}
                            aspectRatio={ar}
                            interactiveZoom
                          />
                        </div>
                      )
                    })()}
                  </div>
                ) : null}

                <div className="grid grid-cols-1 gap-3 md:grid-cols-2 lg:grid-cols-3">
                  {group.members.map(member => {
                    const item = member.item, checked = selectedIds.has(item.id)
                    const thumb = item.previewUrl || (item.type !== 'video' ? item.mediaUrl : '')
                    const isLocal = isLocalImportedWorkshop(item.workshopId)
                    const sourceLabel = item.isVaultOnly
                      ? `离线永久保险箱 (${item.workshopId})`
                      : item.isWeLocalProject
                        ? 'WE 本地自建项目'
                        : isLocal
                          ? '本地跨端入库'
                          : `工坊 ID: ${item.workshopId}`
                    return (
                      <div key={item.id} className={`flex flex-col justify-between rounded-2xl border p-3 transition-colors ${member.recommendedKeep ? 'border-emerald-500/40 bg-emerald-500/6' : checked ? 'border-rose-500/50 bg-rose-500/7' : 'border-base-300/70 bg-base-100'}`}>
                        <div>
                          <div data-lens-surface="duplicate" className="relative aspect-video w-full overflow-hidden rounded-xl bg-base-300/40">
                            {thumb ? <img src={thumb} crossOrigin={corsMode(thumb)} alt={item.title} className="h-full w-full object-cover" /> : <div className="flex h-full w-full items-center justify-center text-xs text-base-content/68">视频壁纸</div>}
                            <span className={`absolute top-2 left-2 rounded-full px-2 py-0.5 text-[11px] font-semibold text-white backdrop-blur-md ${member.recommendedKeep ? 'bg-emerald-600/88' : 'bg-black/58'}`}>{member.matchReason}</span>
                            {!member.recommendedKeep ? <input type="checkbox" className="checkbox checkbox-sm checkbox-error absolute top-2 right-2 bg-base-100/90" checked={checked} onChange={() => toggleId(item.id)} aria-label={`选择清理 ${item.title}`} /> : null}
                          </div>
                          <p className="mt-2.5 truncate text-sm font-semibold">{item.title}</p>
                          <p className="mt-0.5 text-xs text-base-content/68">{item.type === 'video' ? '视频' : '图片'} · {item.resolution || '未知分辨率'} · {formatBytes(item.folderSize || item.fileSize || 0)}</p>
                          <p className="text-[11px] text-base-content/65">{sourceLabel}</p>
                        </div>
                        <div className="mt-2.5 flex items-center justify-between gap-1.5 border-t border-base-300/50 pt-2">
                          <button type="button" className="btn btn-xs btn-ghost" onClick={() => onPreview?.(item)}><Eye size={13} weight="bold" />对比大图</button>
                          {!isLocal && !item.isVaultOnly && !item.isWeLocalProject ? <button type="button" className="btn btn-xs btn-ghost" disabled={!isNative} onClick={() => onOpenWorkshop?.(item)}><Compass size={13} weight="bold" />工坊退订</button> : null}
                          {!member.recommendedKeep
                            ? <button type="button" className={`btn btn-xs ${checked ? 'btn-error btn-soft' : 'btn-ghost'}`} onClick={() => toggleId(item.id)}>{checked ? '已选清理' : '保留此项'}</button>
                            : <span className="px-2 text-[11px] font-semibold text-emerald-700 dark:text-emerald-300">保留最优</span>}
                        </div>
                      </div>
                    )
                  })}
                </div>
              </section>
            )
          })
        )}
      </div>

      <footer className="flex shrink-0 flex-wrap items-center justify-between gap-3 border-t border-base-300/70 bg-base-100 px-6 py-3.5">
        <div className="flex flex-wrap items-center gap-2 text-xs text-base-content/65">
          {groups.length > 0 ? (
            <>
              <button type="button" className="btn btn-xs btn-ghost" onClick={() => setSelectedIds(new Set(suggestedIds))}>选中全部冗余推荐 ({suggestedIds.length})</button>
              <button type="button" className="btn btn-xs btn-ghost" onClick={() => setSelectedIds(new Set())}>全部取消</button>
            </>
          ) : null}
          <span>删除仅移入 Windows 回收站，可随时还原；若开启 Steam 云同步请顺手退订。</span>
        </div>
        <HoldToConfirmButton tone="danger" duration={850} disabled={!isNative || !selectedIds.size || loading} label={`按住移入回收站 (${selectedIds.size} 项 · ${selectedBytes > 0 ? formatBytes(selectedBytes) : '0 B'})`} confirmedLabel="已移入回收站" onConfirm={() => onRecycleIds?.([...selectedIds])} />
      </footer>
    </ModalShell>
  )
}
