import { useEffect, useLayoutEffect, useRef, useState } from 'react'
import { createPortal } from 'react-dom'
import { AnimatePresence, motion, useReducedMotion } from 'motion/react'
import { MagicWand } from '@phosphor-icons/react'
import { isLocalImportedWorkshop } from '../appConfig.js'
import useEscapeLayer from '../hooks/useEscapeLayer.js'
import { useI18n } from '../i18n/index.jsx'
import { arcMotion } from './arc/arcMotion.js'
import AppIcon from './ui/AppIcon.jsx'

const ITEM_CLS = 'flex h-8 w-full items-center gap-2.5 rounded-xl px-3 text-left font-medium whitespace-nowrap disabled:opacity-45'
const MENU_WIDTH = 208
const VIEWPORT_PAD = 12

export default function CardContextMenu({
  state, isSelected = false, selectedCount = 0, isFavorited = false, isHidden = false, isNative = false,
  onClose, onToggleSelect, onOpenLayerStudio, onRecordScene = null, onOpenUpscale = null, onRename, onToggleHidden,
  onCopy, onSetDesktop, onSendToTablet, onPushClipboardToTablet, onExport, onToggleFavorite, onOpenFolder, onOpenWorkshop, onDelete,
}) {
  const menuRef = useRef(null)
  const reduceMotion = useReducedMotion()
  const { t } = useI18n()
  const [measured, setMeasured] = useState({ key: '', height: 0 })

  useEscapeLayer(Boolean(state), 60, onClose)

  useEffect(() => {
    if (!state) return undefined
    const close = () => onClose?.()
    const onDown = e => { if (!menuRef.current?.contains(e.target)) close() }
    globalThis.addEventListener('pointerdown', onDown)
    globalThis.addEventListener('scroll', close, { capture: true, passive: true })
    globalThis.addEventListener('resize', close, { passive: true })
    return () => {
      globalThis.removeEventListener('pointerdown', onDown)
      globalThis.removeEventListener('scroll', close, { capture: true })
      globalThis.removeEventListener('resize', close)
    }
  }, [onClose, state])

  const item = state?.item
  const isBatch = isSelected && selectedCount > 1

  const rows = item ? [
    { key: 'sel', label: isSelected ? t.cmUnselect : t.cmSelect, icon: <AppIcon name="checkCircle" size={16} className={isSelected ? 'shrink-0 text-primary-ink' : 'shrink-0'} />, fn: () => onToggleSelect?.(item.id) },
    { key: 'fav', label: isFavorited ? t.removeFav : t.addFav, icon: <AppIcon name="heart" size={16} className={isFavorited ? 'shrink-0 text-rose-500' : 'shrink-0'} />, fn: () => onToggleFavorite?.(item.id) },
    { key: 'copy', label: item.type === 'video' ? t.cmCopyVideo : t.cmCopyImage, icon: <AppIcon name="copy" size={16} className="shrink-0" />, native: true, fn: () => onCopy?.(item) },
    { key: 'desk', label: t.cmSetDesktop, icon: <AppIcon name="monitor" size={16} className="shrink-0" />, native: true, fn: () => onSetDesktop?.(item) },
    { key: 'exp', label: t.cmExportRaw, icon: <AppIcon name="download" size={16} className="shrink-0" />, native: true, fn: () => onExport?.(item) },
    { key: 'ipad', label: isBatch ? t.cmSendIpadBatch(selectedCount) : t.cmSendIpad, icon: <AppIcon name="tablet" size={16} className="shrink-0" />, native: true, fn: () => onSendToTablet?.(item) },
    ...(item.type === 'image' ? [{ key: 'clip', label: t.cmPushClip, icon: <AppIcon name="phone" size={16} className="shrink-0" />, native: true, fn: () => onPushClipboardToTablet?.(item) }] : []),
    ...(item.hasSceneLayers ? [{ key: 'studio', label: t.cmLayerStudio, icon: <AppIcon name="layers" size={16} className="shrink-0" />, native: true, fn: () => onOpenLayerStudio?.(item) }] : []),
    ...(onRecordScene && item.originalType === 'scene' && item.canRunOriginal && item.type !== 'video' ? [{ key: 'rec', label: t.cmRecordVideo, icon: <AppIcon name="video" size={16} className="shrink-0" />, native: true, fn: () => onRecordScene(item) }] : []),
    ...(onOpenUpscale ? [{ key: 'upscale', label: item.type === 'video' ? t.cmUpscaleVideo : t.cmUpscaleImage, icon: <MagicWand size={15} className="shrink-0" />, fn: () => onOpenUpscale(item) }] : []),
    { sep: 's1' },
    { key: 'rename', label: t.cmRename, icon: <AppIcon name="edit" size={16} className="shrink-0" />, fn: () => onRename?.(item) },
    { key: 'hide', label: isHidden ? t.cmUnhide : t.cmHide, icon: <AppIcon name={isHidden ? 'eye' : 'eyeClosed'} size={16} className="shrink-0" />, fn: () => onToggleHidden?.(item) },
    { key: 'dir', label: t.cmOpenFolder, icon: <AppIcon name="folderOpen" size={16} className="shrink-0" />, native: true, fn: () => onOpenFolder?.(item) },
    ...(item.workshopId && !isLocalImportedWorkshop(item.workshopId) && !item.isWeLocalProject ? [{ key: 'ws', label: t.cmWorkshop, icon: <AppIcon name="compass" size={16} className="shrink-0" />, native: true, fn: () => onOpenWorkshop?.(item) }] : []),
    { sep: 's2' },
    { key: 'del', label: isBatch ? t.cmDeleteBatch(selectedCount) : t.cmDelete, icon: <AppIcon name="trash" size={16} className="shrink-0" />, native: true, tone: 'text-error hover:bg-error/10', fn: () => onDelete?.(item) },
  ] : []

  const menuKey = state && item ? `${item.id}:${Math.round(state.x)}:${Math.round(state.y)}` : ''
  // Match rendered row geometry (h-8 + gap-0.5 = 34px, sep = 5px, p-1.5 + border = 14px) to prevent first-frame jump
  const estimatedHeight = rows.reduce((h, r) => h + (r.sep ? 5 : 34), 14)

  useLayoutEffect(() => {
    if (!state || !menuRef.current) return
    const h = menuRef.current.offsetHeight
    if (h > 0) setMeasured(prev => (prev.key === menuKey && prev.height === h ? prev : { key: menuKey, height: h }))
  }, [menuKey, state])

  const menuHeight = measured.key === menuKey && measured.height > 0 ? measured.height : estimatedHeight
  const vw = globalThis.innerWidth || 1280
  const vh = globalThis.innerHeight || 860
  const openLeft = state ? state.x + MENU_WIDTH + VIEWPORT_PAD > vw : false
  const openUp = state ? state.y + menuHeight + VIEWPORT_PAD > vh : false
  const rawLeft = state ? (openLeft ? state.x - MENU_WIDTH : state.x) : 0
  const rawTop = state ? (openUp ? state.y - menuHeight : state.y) : 0
  const left = Math.max(VIEWPORT_PAD, Math.min(rawLeft, vw - MENU_WIDTH - VIEWPORT_PAD))
  const top = Math.max(VIEWPORT_PAD, Math.min(rawTop, vh - menuHeight - VIEWPORT_PAD))
  const originX = openLeft ? 'right' : 'left'
  const originY = openUp ? 'bottom' : 'top'

  return createPortal(
    <AnimatePresence>
      {item ? (
        <motion.div
          key={menuKey}
          ref={menuRef} role="menu" aria-label={t.cmAria}
          style={{ left, top, width: MENU_WIDTH, transformOrigin: `${originY} ${originX}` }}
          className="fixed z-60 flex flex-col gap-0.5 rounded-2xl border border-base-300/75 bg-base-100/97 p-1.5 text-sm text-base-content shadow-[0_2px_6px_rgba(15,23,42,0.06),0_14px_34px_-6px_rgba(15,23,42,0.16)] backdrop-blur-md"
          initial={reduceMotion ? { opacity: 0 } : { opacity: 0, scale: 0.94, y: openUp ? 5 : -5 }}
          animate={reduceMotion ? { opacity: 1 } : { opacity: 1, scale: 1, y: 0 }}
          exit={reduceMotion ? { opacity: 0 } : { opacity: 0, scale: 0.96, y: openUp ? 3 : -3 }}
          transition={
            reduceMotion
              ? { duration: 0.08 }
              : {
                  opacity: { duration: 0.16, ease: arcMotion.ease.enter },
                  scale: arcMotion.spring.snappy,
                  y: arcMotion.spring.snappy,
                }
          }
        >
          {rows.map(r =>
            r.sep ? <div key={r.sep} className="my-0.5 h-px bg-base-300/70" /> : (
              <button key={r.key} type="button" role="menuitem" disabled={r.native && !isNative} className={`${ITEM_CLS} ${r.tone || 'hover:bg-base-content/7'}`} onClick={() => { r.fn(); onClose?.() }}>
                {r.icon}<span>{r.label}</span>
              </button>
            ),
          )}
        </motion.div>
      ) : null}
    </AnimatePresence>,
    document.body,
  )
}
