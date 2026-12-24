import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import { ArrowsLeftRight, Copy, Crop, DownloadSimple, FolderOpen, X } from '@phosphor-icons/react'
import { clamp, corsMode } from '../appConfig.js'
import SegmentedControl from './ui/SegmentedControl.jsx'
import ModalShell from './ui/ModalShell.jsx'

const CROP_PRESETS = [
  { id: 'free', value: 'free', kind: 'free', label: '自由', ratio: null },
  { id: '1:1', value: '1:1', kind: '1:1', label: '1:1', ratio: 1 },
  { id: '4:3', value: '4:3', kind: '4:3', label: '4:3', ratio: 4 / 3 },
  { id: '16:9', value: '16:9', kind: '16:9', label: '16:9', ratio: 16 / 9 },
  { id: '9:19.5', value: '9:19.5', kind: '9:19.5', label: '手机', ratio: 9 / 19.5 },
]

const CORNER_HANDLES = [
  { id: 'nw', label: '左上角', cls: '-top-2 -left-2 cursor-nwse-resize' },
  { id: 'ne', label: '右上角', cls: '-top-2 -right-2 cursor-nesw-resize' },
  { id: 'sw', label: '左下角', cls: '-bottom-2 -left-2 cursor-nesw-resize' },
  { id: 'se', label: '右下角', cls: '-bottom-2 -right-2 cursor-nwse-resize' },
]

const EXPORT_ACTIONS = [
  { mode: 'save-as', label: '另存为 PNG…', busy: '正在导出…', icon: FolderOpen, cls: 'btn-ghost' },
  { mode: 'save', label: '保存到导出目录', busy: '正在保存…', icon: DownloadSimple, cls: 'btn-ghost' },
  { mode: 'copy', label: '复制裁切图', busy: '正在复制…', icon: Copy, cls: 'btn-primary' },
]

function fitInitialRect(imgW, imgH, targetRatio) {
  if (!targetRatio || imgW <= 0 || imgH <= 0) return { x: 0, y: 0, w: 1, h: 1 }
  const imgRatio = imgW / imgH
  if (imgRatio > targetRatio) { const w = clamp(targetRatio / imgRatio, 0.06, 1); return { x: (1 - w) / 2, y: 0, w, h: 1 } }
  const h = clamp(imgRatio / targetRatio, 0.06, 1)
  return { x: 0, y: (1 - h) / 2, w: 1, h }
}

function computeCropRect(r0, mode, dx, dy, activeRatio, imgRatio) {
  const minF = 0.06
  if (mode === 'move') {
    return { x: clamp(r0.x + dx, 0, 1 - r0.w), y: clamp(r0.y + dy, 0, 1 - r0.h), w: r0.w, h: r0.h }
  }
  let { x, y, w, h } = r0
  if (mode.includes('e')) w = clamp(r0.w + dx, minF, 1 - r0.x)
  if (mode.includes('w')) { x = clamp(r0.x + dx, 0, r0.x + r0.w - minF); w = r0.x + r0.w - x }
  if (mode.includes('s')) h = clamp(r0.h + dy, minF, 1 - r0.y)
  if (mode.includes('n')) { y = clamp(r0.y + dy, 0, r0.y + r0.h - minF); h = r0.y + r0.h - y }
  if (activeRatio && imgRatio > 0) {
    const nr = activeRatio / imgRatio
    const aR = mode.includes('w') ? r0.x + r0.w : null, aB = mode.includes('n') ? r0.y + r0.h : null
    const maxW = aR !== null ? aR : 1 - r0.x, maxH = aB !== null ? aB : 1 - r0.y
    w = clamp(Math.abs(dx) >= Math.abs(dy) ? w : h * nr, minF, Math.min(maxW, maxH * nr))
    h = w / nr
    if (h < minF) { h = Math.min(minF, maxH); w = Math.min(h * nr, maxW); h = w / nr }
    x = aR !== null ? aR - w : r0.x; y = aB !== null ? aB - h : r0.y
  }
  return w >= minF && h >= minF ? { x: clamp(x, 0, 1 - w), y: clamp(y, 0, 1 - h), w, h } : r0
}

export default function ImageCropDialog({
  open = false, src = '', heading = '智能比例裁切台', suggestedName = 'wallpull-crop',
  nativeSize = null, sourceKind = 'dataUrl', actionDoneSeq = 0, isNative = false, onCropAction, onPngAction, onClose,
}) {
  const imgRef = useRef(null), frameRef = useRef(null), cropBoxRef = useRef(null), dimTextRef = useRef(null)
  const dragRef = useRef(null), busyTimerRef = useRef(null)
  const [imgSize, setImgSize] = useState({ w: 0, h: 0 })
  const [loadError, setLoadError] = useState('')
  const [retryKey, setRetryKey] = useState(0)
  const [presetId, setPresetId] = useState('free')
  const [swapped, setSwapped] = useState(false)
  const [cropRect, setCropRect] = useState({ x: 0, y: 0, w: 1, h: 1 })
  const cropRectRef = useRef(cropRect)
  cropRectRef.current = cropRect
  const [draggingCrop, setDraggingCrop] = useState(false)
  const [busyMode, setBusyMode] = useState(null)

  const activeRatio = useMemo(() => {
    const p = CROP_PRESETS.find(item => item.id === presetId)
    return p?.ratio ? (swapped ? 1 / p.ratio : p.ratio) : null
  }, [presetId, swapped])

  const effectiveSize = useMemo(() => {
    if (sourceKind === 'studio' && nativeSize?.w > 0 && nativeSize?.h > 0) return { w: Math.round(nativeSize.w), h: Math.round(nativeSize.h) }
    if (imgSize.w > 0 && imgSize.h > 0) return imgSize
    if (nativeSize?.w > 0 && nativeSize?.h > 0) return { w: Math.round(nativeSize.w), h: Math.round(nativeSize.h) }
    return imgSize
  }, [imgSize, nativeSize?.h, nativeSize?.w, sourceKind])

  useEffect(() => {
    if (!open) return
    dragRef.current = null
    setLoadError(''); setPresetId('free'); setSwapped(false)
    setCropRect({ x: 0, y: 0, w: 1, h: 1 }); setDraggingCrop(false); setBusyMode(null)
    if (busyTimerRef.current) { globalThis.clearTimeout(busyTimerRef.current); busyTimerRef.current = null }
    const el = imgRef.current
    if (el && el.complete && el.naturalWidth > 0 && el.naturalHeight > 0) {
      setImgSize({ w: el.naturalWidth, h: el.naturalHeight })
    } else {
      setImgSize({ w: 0, h: 0 })
    }
  }, [open, retryKey, src])

  useEffect(() => {
    if (actionDoneSeq > 0) {
      setBusyMode(null)
      if (busyTimerRef.current) { globalThis.clearTimeout(busyTimerRef.current); busyTimerRef.current = null }
    }
  }, [actionDoneSeq])

  useEffect(() => () => { if (busyTimerRef.current) globalThis.clearTimeout(busyTimerRef.current) }, [])

  const applyPreset = useCallback((nextId, nextSwapped) => {
    const p = CROP_PRESETS.find(item => item.id === nextId)
    const ratio = p?.ratio ? (nextSwapped ? 1 / p.ratio : p.ratio) : null
    if (effectiveSize.w > 0 && effectiveSize.h > 0) setCropRect(fitInitialRect(effectiveSize.w, effectiveSize.h, ratio))
  }, [effectiveSize.h, effectiveSize.w])

  useEffect(() => {
    if (!open) return undefined
    const applyLiveDom = r => {
      const boxEl = cropBoxRef.current
      if (boxEl) {
        boxEl.style.left = `${r.x * 100}%`
        boxEl.style.top = `${r.y * 100}%`
        boxEl.style.width = `${r.w * 100}%`
        boxEl.style.height = `${r.h * 100}%`
      }
      if (dimTextRef.current && effectiveSize.w > 0 && effectiveSize.h > 0) {
        const px = Math.max(0, Math.round(r.x * effectiveSize.w))
        const py = Math.max(0, Math.round(r.y * effectiveSize.h))
        const pw = Math.max(1, Math.min(effectiveSize.w - px, Math.round(r.w * effectiveSize.w)))
        const ph = Math.max(1, Math.min(effectiveSize.h - py, Math.round(r.h * effectiveSize.h)))
        dimTextRef.current.textContent = `原图 ${effectiveSize.w} × ${effectiveSize.h} → 输出 ${pw} × ${ph} px`
      }
    }
    const onPointerMove = e => {
      const drag = dragRef.current, box = frameRef.current
      if (!drag || !box) return
      if ((e.buttons & 1) === 0) { onPointerUp(); return }
      const b = drag.frameRect || (drag.frameRect = box.getBoundingClientRect())
      if (b.width <= 0 || b.height <= 0) return
      const dx = (e.clientX - drag.startX) / b.width, dy = (e.clientY - drag.startY) / b.height
      const imgRatio = effectiveSize.w > 0 && effectiveSize.h > 0 ? effectiveSize.w / effectiveSize.h : 1
      const next = computeCropRect(drag.startRect, drag.mode, dx, dy, activeRatio, imgRatio)
      drag.liveRect = next
      applyLiveDom(next)
    }
    const onPointerUp = () => {
      const drag = dragRef.current
      dragRef.current = null
      setDraggingCrop(false)
      if (drag?.liveRect) setCropRect(drag.liveRect)
    }
    const pairs = [['pointermove', onPointerMove], ['pointerup', onPointerUp], ['pointercancel', onPointerUp]]
    pairs.forEach(([ev, fn]) => globalThis.addEventListener(ev, fn))
    return () => {
      dragRef.current = null
      pairs.forEach(([ev, fn]) => globalThis.removeEventListener(ev, fn))
    }
  }, [activeRatio, effectiveSize.h, effectiveSize.w, open])

  const outputPixels = useMemo(() => {
    if (effectiveSize.w <= 0 || effectiveSize.h <= 0) return { x: 0, y: 0, w: 0, h: 0 }
    const x = Math.max(0, Math.round(cropRect.x * effectiveSize.w)), y = Math.max(0, Math.round(cropRect.y * effectiveSize.h))
    return { x, y, w: Math.max(1, Math.min(effectiveSize.w - x, Math.round(cropRect.w * effectiveSize.w))), h: Math.max(1, Math.min(effectiveSize.h - y, Math.round(cropRect.h * effectiveSize.h))) }
  }, [cropRect.h, cropRect.w, cropRect.x, cropRect.y, effectiveSize.h, effectiveSize.w])

  const exportDisabled = !isNative || Boolean(loadError) || imgSize.w <= 0 || effectiveSize.w <= 0 || Boolean(busyMode)

  const exportCroppedPng = mode => {
    if (busyMode || loadError || imgSize.w <= 0 || outputPixels.w <= 0 || outputPixels.h <= 0) return
    const stem = `${suggestedName || 'wallpull-crop'}_${outputPixels.w}x${outputPixels.h}`
    if (isNative && onCropAction) {
      setBusyMode(mode)
      if (busyTimerRef.current) globalThis.clearTimeout(busyTimerRef.current)
      busyTimerRef.current = mode !== 'save-as' ? globalThis.setTimeout(() => { setBusyMode(null); busyTimerRef.current = null }, 6000) : null
      onCropAction(mode, cropRect, stem)
      return
    }
    const img = imgRef.current
    if (!img) return
    const canvas = document.createElement('canvas')
    canvas.width = outputPixels.w; canvas.height = outputPixels.h
    canvas.getContext('2d')?.drawImage(img, outputPixels.x, outputPixels.y, outputPixels.w, outputPixels.h, 0, 0, outputPixels.w, outputPixels.h)
    try { onPngAction?.(mode, canvas.toDataURL('image/png'), stem) }
    catch { setLoadError('当前图片来源受安全策略限制，无法在画布中直接导出。') }
  }

  const startDrag = (e, mode) => {
    if (e.button !== 0) return
    e.preventDefault(); e.stopPropagation()
    const frameRect = frameRef.current?.getBoundingClientRect() || null
    dragRef.current = { mode, startX: e.clientX, startY: e.clientY, startRect: { ...cropRectRef.current }, liveRect: null, frameRect }
    setDraggingCrop(true)
  }

  const nudgeCrop = (e, mode) => {
    const step = e.shiftKey ? 0.05 : 0.01
    let dx = 0, dy = 0
    if (e.key === 'ArrowLeft') dx = -step
    else if (e.key === 'ArrowRight') dx = step
    else if (e.key === 'ArrowUp') dy = -step
    else if (e.key === 'ArrowDown') dy = step
    else return
    e.preventDefault(); e.stopPropagation()
    const imgRatio = effectiveSize.w > 0 && effectiveSize.h > 0 ? effectiveSize.w / effectiveSize.h : 1
    setCropRect(prev => computeCropRect(prev, mode, dx, dy, activeRatio, imgRatio))
  }

  return (
    <ModalShell
      open={Boolean(open && src)} onClose={onClose} priority={80} variant="large" ariaLabel="壁纸比例裁切台"
      backdropClassName="z-75 bg-black/60 p-4 backdrop-blur-[3px]"
      panelClassName="flex max-h-[90vh] w-full max-w-4xl flex-col overflow-hidden rounded-[24px] border border-base-300/85 bg-base-100 text-base-content shadow-2xl"
    >
      <header className="flex items-center justify-between gap-3 border-b border-base-300/70 px-5 py-3.5">
        <div className="flex min-w-0 flex-1 items-center gap-2.5">
          <span className="inline-flex h-8 w-8 shrink-0 items-center justify-center rounded-xl bg-primary/14 text-primary-ink"><Crop size={17} weight="bold" /></span>
          <div className="min-w-0">
            <h2 className="truncate text-sm font-semibold">{heading}</h2>
            <p ref={dimTextRef} className="text-xs text-base-content/68 tabular-nums">
              {effectiveSize.w > 0 && !loadError ? `原图 ${effectiveSize.w} × ${effectiveSize.h} → 输出 ${outputPixels.w} × ${outputPixels.h} px` : loadError ? '原图载入失败' : '正在载入原图…'}
            </p>
          </div>
        </div>
        <div className="flex shrink-0 items-center gap-2">
          <SegmentedControl
            layoutId="crop-preset-pill"
            options={CROP_PRESETS}
            aspectIcons
            swapped={swapped}
            value={presetId}
            ariaLabel="裁切比例预设"
            className="grid grid-cols-5"
            itemClassName="px-2 text-[11.5px]"
            onChange={id => { setPresetId(id); applyPreset(id, swapped) }}
          />
          <button type="button" disabled={!activeRatio} className="btn btn-ghost btn-xs h-7 gap-1 px-2.5" onClick={() => { const next = !swapped; setSwapped(next); applyPreset(presetId, next) }}><ArrowsLeftRight size={13} weight="bold" />横竖互换</button>
          <button type="button" className="btn btn-ghost btn-sm h-8 w-8 min-w-0 rounded-full px-0" aria-label="关闭比例裁切台" onClick={onClose}><X size={16} weight="bold" /></button>
        </div>
      </header>

      <div className="relative flex min-h-0 flex-1 items-center justify-center overflow-hidden bg-zinc-950/92 p-6 select-none">
        <div ref={frameRef} data-lens-surface="crop" className="relative inline-block max-h-[58vh] max-w-full">
          <img
            key={retryKey}
            ref={imgRef} src={src} crossOrigin={corsMode(src)} alt="待裁切原图" draggable={false}
            onLoad={e => { const el = e.currentTarget; if (el.naturalWidth > 0 && el.naturalHeight > 0) { setImgSize({ w: el.naturalWidth, h: el.naturalHeight }); setLoadError('') } }}
            onError={() => { setImgSize({ w: 0, h: 0 }); setLoadError('未能加载该壁纸原图，请先确认文件完整。') }}
            className="block max-h-[58vh] max-w-full object-contain"
          />
          {imgSize.w > 0 && !loadError ? (
            <div
              ref={cropBoxRef}
              role="group"
              aria-label="裁切区域"
              style={{ left: `${cropRect.x * 100}%`, top: `${cropRect.y * 100}%`, width: `${cropRect.w * 100}%`, height: `${cropRect.h * 100}%`, boxShadow: '0 0 0 9999px rgba(0, 0, 0, 0.54)' }}
              onPointerDown={e => startDrag(e, 'move')}
              onKeyDown={e => nudgeCrop(e, 'move')}
              className={`absolute cursor-move border-2 border-white shadow-sm${draggingCrop ? '' : ' wp-crop-frame--morph'}`}
            >
              <span className="pointer-events-none absolute inset-x-0 top-1/3 h-px bg-white/30" />
              <span className="pointer-events-none absolute inset-x-0 top-2/3 h-px bg-white/30" />
              <span className="pointer-events-none absolute inset-y-0 left-1/3 w-px bg-white/30" />
              <span className="pointer-events-none absolute inset-y-0 left-2/3 w-px bg-white/30" />
              {CORNER_HANDLES.map(h => (
                <button key={h.id} type="button" aria-label={`调整裁切${h.label}`} onPointerDown={e => startDrag(e, h.id)} onKeyDown={e => nudgeCrop(e, h.id)} className={`absolute h-4 w-4 rounded-full border-2 border-primary bg-white shadow ${h.cls}`} />
              ))}
            </div>
          ) : null}
        </div>
        {loadError ? (
          <div role="alert" className="absolute inset-x-6 bottom-4 flex flex-wrap items-center justify-center gap-3 rounded-xl bg-error/92 px-4 py-2.5 text-xs font-medium text-white shadow-lg">
            <span>{loadError}</span>
            <button type="button" className="btn btn-xs rounded-full border-white/30 bg-white/15 text-white hover:bg-white/25" onClick={() => { setLoadError(''); setRetryKey(k => k + 1) }}>重试加载</button>
          </div>
        ) : null}
      </div>

      <footer className="flex flex-wrap items-center justify-between gap-2.5 border-t border-base-300/70 px-5 py-3.5">
        <p className="text-xs text-base-content/68">拖动亮框或使用方向键移动位置，拖动四角圆点缩放裁切区域</p>
        <div className="flex flex-wrap items-center gap-2">
          {EXPORT_ACTIONS.map(act => {
            const Icon = act.icon
            return (
              <button key={act.mode} type="button" className={`btn ${act.cls} btn-sm gap-1.5`} disabled={exportDisabled} onClick={() => exportCroppedPng(act.mode)}>
                <Icon size={15} weight="bold" />
                {busyMode === act.mode ? act.busy : act.label}
              </button>
            )
          })}
        </div>
      </footer>
    </ModalShell>
  )
}
