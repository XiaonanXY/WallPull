import { useEffect, useLayoutEffect, useRef, useState } from 'react'
import { createPortal } from 'react-dom'
import { AnimatePresence, motion, useReducedMotion } from 'motion/react'
import {
  CheckCircle, Compass, Copy, Desktop, DeviceTablet, DownloadSimple, Eye, EyeSlash,
  FolderOpen, Heart, MagicWand, PaperPlaneTilt, PencilSimple, Stack, Trash, VideoCamera,
} from '@phosphor-icons/react'
import { isLocalImportedWorkshop } from '../appConfig.js'
import useEscapeLayer from '../hooks/useEscapeLayer.js'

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
    { key: 'sel', label: isSelected ? '取消多选' : '加入多选', icon: <CheckCircle size={15} weight={isSelected ? 'fill' : 'regular'} className={isSelected ? 'shrink-0 text-primary-ink' : 'shrink-0'} />, fn: () => onToggleSelect?.(item.id) },
    { key: 'fav', label: isFavorited ? '取消收藏' : '加入收藏', icon: <Heart size={15} weight={isFavorited ? 'fill' : 'regular'} className={isFavorited ? 'shrink-0 text-rose-500' : 'shrink-0'} />, fn: () => onToggleFavorite?.(item.id) },
    { key: 'copy', label: item.type === 'video' ? '复制原视频' : '复制原图', icon: <Copy size={15} className="shrink-0" />, native: true, fn: () => onCopy?.(item) },
    { key: 'desk', label: '设为桌面壁纸', icon: <Desktop size={15} className="shrink-0" />, native: true, fn: () => onSetDesktop?.(item) },
    { key: 'exp', label: '直接导出原文件', icon: <DownloadSimple size={15} className="shrink-0" />, native: true, fn: () => onExport?.(item) },
    { key: 'ipad', label: isBatch ? `发送到 iPad (${selectedCount} 项)` : '发送到 iPad', icon: <PaperPlaneTilt size={15} weight="bold" className="shrink-0" />, native: true, tone: 'text-primary-ink hover:bg-primary/10', fn: () => onSendToTablet?.(item) },
    ...(item.type === 'image' ? [{ key: 'clip', label: '推至 iPad 剪贴板', icon: <DeviceTablet size={15} weight="bold" className="shrink-0" />, native: true, fn: () => onPushClipboardToTablet?.(item) }] : []),
    ...(item.hasSceneLayers ? [{ key: 'studio', label: '图层拆解', icon: <Stack size={15} weight="bold" className="shrink-0" />, native: true, tone: 'text-primary-ink hover:bg-primary/10', fn: () => onOpenLayerStudio?.(item) }] : []),
    ...(onRecordScene && item.originalType === 'scene' && item.canRunOriginal && item.type !== 'video' ? [{ key: 'rec', label: '录制动态视频', icon: <VideoCamera size={15} weight="bold" className="shrink-0" />, native: true, tone: 'text-violet-600 dark:text-violet-300 hover:bg-violet-500/10', fn: () => onRecordScene(item) }] : []),
    ...(onOpenUpscale ? [{ key: 'upscale', label: item.type === 'video' ? 'AI 视频超分 / 补帧' : 'AI 超分修复', icon: <MagicWand size={15} weight="bold" className="shrink-0" />, fn: () => onOpenUpscale(item) }] : []),
    { sep: 's1' },
    { key: 'rename', label: '重命名备注', icon: <PencilSimple size={15} className="shrink-0" />, fn: () => onRename?.(item) },
    { key: 'hide', label: isHidden ? '取消隐藏壁纸' : '隐藏此壁纸', icon: isHidden ? <Eye size={15} className="shrink-0" /> : <EyeSlash size={15} className="shrink-0" />, fn: () => onToggleHidden?.(item) },
    { key: 'dir', label: '打开原文件位置', icon: <FolderOpen size={15} className="shrink-0" />, native: true, fn: () => onOpenFolder?.(item) },
    ...(item.workshopId && !isLocalImportedWorkshop(item.workshopId) && !item.isWeLocalProject ? [{ key: 'ws', label: 'Steam 创意工坊', icon: <Compass size={15} className="shrink-0" />, native: true, fn: () => onOpenWorkshop?.(item) }] : []),
    { sep: 's2' },
    { key: 'del', label: isBatch ? `删除已选 (${selectedCount} 项)` : '删除壁纸', icon: <Trash size={15} weight="bold" className="shrink-0" />, native: true, tone: 'text-error hover:bg-error/10', fn: () => onDelete?.(item) },
  ] : []

  const menuKey = state && item ? `${item.id}:${Math.round(state.x)}:${Math.round(state.y)}` : ''
  const estimatedHeight = rows.reduce((h, r) => h + (r.sep ? 9 : 34), 14)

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
          ref={menuRef} role="menu" aria-label="壁纸快捷操作"
          style={{ left, top, width: MENU_WIDTH, transformOrigin: `${originY} ${originX}` }}
          className="fixed z-60 flex flex-col gap-0.5 rounded-2xl border border-base-300 bg-base-100/95 p-1.5 text-sm text-base-content shadow-xl backdrop-blur-xl"
          initial={reduceMotion ? { opacity: 0 } : { opacity: 0, scale: 0.92, y: openUp ? 6 : -6 }}
          animate={reduceMotion ? { opacity: 1 } : { opacity: 1, scale: 1, y: 0 }}
          exit={reduceMotion ? { opacity: 0 } : { opacity: 0, scale: 0.96, y: openUp ? 3 : -3 }}
          transition={
            reduceMotion
              ? { duration: 0.08 }
              : {
                  opacity: { duration: 0.34, ease: 'easeOut' },
                  scale: { duration: 0.32, ease: [0.22, 1, 0.36, 1] },
                  y: { duration: 0.32, ease: [0.22, 1, 0.36, 1] },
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
