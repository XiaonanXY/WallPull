import { useEffect, useId, useRef, useState } from 'react'
import { ArrowCounterClockwise, PencilSimple, X } from '@phosphor-icons/react'
import { attachSmoothCaret } from '../utils/smoothCaret.js'
import ModalShell from './ui/ModalShell.jsx'

export default function RenameWallpaperDialog({
  item = null,
  currentAlias = '',
  onSave,
  onClose,
}) {
  const open = Boolean(item)
  const titleId = useId()
  const hostRef = useRef(null)
  const inputRef = useRef(null)
  const [value, setValue] = useState('')

  useEffect(() => {
    if (open) setValue(currentAlias || item?.title || '')
  }, [open, currentAlias, item?.title])

  useEffect(() => {
    if (!open) return undefined
    let cleanup = null
    let syncTimer = 0
    const frame = globalThis.requestAnimationFrame(() => {
      const input = inputRef.current
      const host = hostRef.current
      if (!input || !host) return
      cleanup = attachSmoothCaret(input, host)
      input.focus({ preventScroll: true })
      const len = input.value.length
      try { input.setSelectionRange(len, len) } catch { /* ignore */ }
      input.dispatchEvent(new Event('wp-caret-sync'))
      syncTimer = globalThis.setTimeout(() => {
        inputRef.current?.dispatchEvent(new Event('wp-caret-sync'))
      }, 220)
    })
    return () => {
      globalThis.cancelAnimationFrame(frame)
      globalThis.clearTimeout(syncTimer)
      cleanup?.()
    }
  }, [open])

  useEffect(() => {
    if (!open) return
    inputRef.current?.dispatchEvent(new Event('wp-caret-sync'))
  }, [open, value])

  const originalTitle = item?.originalTitle || item?.title || ''

  return (
    <ModalShell
      open={open}
      onClose={onClose}
      priority={68}
      variant="compact"
      ariaLabelledBy={titleId}
      asForm
      onSubmit={e => {
        e.preventDefault()
        if (!item) return
        const trimmed = value.trim()
        onSave?.(item.id, trimmed === originalTitle ? '' : trimmed)
        onClose?.()
      }}
      backdropClassName="z-68 bg-black/52 p-4 backdrop-blur-[3px]"
      panelClassName="w-full max-w-sm overflow-hidden rounded-[22px] border border-base-300 bg-base-100 p-5 text-base-content shadow-2xl"
    >
      <div className="flex items-center justify-between gap-2">
        <div className="flex items-center gap-2">
          <span className="inline-flex h-8 w-8 items-center justify-center rounded-xl bg-primary/14 text-primary-ink">
            <PencilSimple size={15} weight="bold" />
          </span>
          <h2 id={titleId} className="text-sm font-semibold">重命名壁纸备注</h2>
        </div>
        <button type="button" aria-label="取消重命名" onClick={onClose} className="btn btn-ghost btn-xs h-7 w-7 min-w-0 rounded-full px-0">
          <X size={14} weight="bold" />
        </button>
      </div>

      <div className="mt-4 space-y-2">
        <div
          ref={hostRef}
          className="relative flex items-center overflow-hidden rounded-xl border border-base-300/95 bg-base-100 transition-[border-color,box-shadow] duration-150 focus-within:border-primary/65 focus-within:shadow-[0_0_0_3px_color-mix(in_srgb,var(--color-primary)_14%,transparent)]"
        >
          <input
            ref={inputRef}
            type="text"
            maxLength={120}
            value={value}
            onChange={e => setValue(e.target.value)}
            placeholder="输入自定义备注名，留空恢复原名"
            aria-label="自定义备注名"
            className="h-9 w-full border-0 bg-transparent px-3 pr-8 text-[13px] text-base-content outline-none placeholder:text-base-content/45"
          />
          {value ? (
            <button
              type="button"
              aria-label="清空备注名"
              onMouseDown={e => e.preventDefault()}
              onClick={() => { setValue(''); inputRef.current?.focus() }}
              className="absolute right-2 inline-flex h-5 w-5 cursor-pointer items-center justify-center rounded-full text-base-content/55 transition hover:bg-base-content/10 hover:text-base-content"
            >
              <X size={11} weight="bold" />
            </button>
          ) : null}
        </div>
        {originalTitle ? (
          <p className="truncate text-[11px] text-base-content/58">原始名称：{originalTitle}</p>
        ) : null}
      </div>

      <div className="mt-4 flex items-center justify-between gap-2">
        {currentAlias ? (
          <button
            type="button"
            onClick={() => { onSave?.(item.id, ''); onClose?.() }}
            className="btn btn-ghost btn-xs gap-1 rounded-full text-xs text-base-content/72"
          >
            <ArrowCounterClockwise size={12} weight="bold" />恢复原名
          </button>
        ) : <span />}
        <div className="flex items-center gap-1.5">
          <button type="button" className="btn btn-ghost btn-xs rounded-full px-3 text-xs" onClick={onClose}>取消</button>
          <button type="submit" className="btn btn-primary btn-xs rounded-full px-4 text-xs">保存</button>
        </div>
      </div>
    </ModalShell>
  )
}
