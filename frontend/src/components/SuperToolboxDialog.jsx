import { useEffect, useMemo, useState } from 'react'
import { createPortal } from 'react-dom'
import { AnimatePresence, motion, useReducedMotion } from 'motion/react'
import { ANIMATED_MODAL_BACKDROP_STYLE, getAnimatedBackdropMotion, getAnimatedModalMotion } from '../utils/animatedModalMotion.js'
import {
  ArrowsLeftRight,
  Check,
  FileZip,
  FilmStrip,
  FolderOpen,
  HardDrive,
  Lightning,
  MagnifyingGlass,
  Package,
  SlidersHorizontal,
  Sparkle,
  Toolbox,
  Trash,
  Vault,
  X,
} from '@phosphor-icons/react'
import { formatBytes } from '../appConfig.js'
import FfmpegStatusBanner from './ui/FfmpegStatusBanner.jsx'
import FluxProgressBar from './reactbits/FluxProgressBar.jsx'

const SIDEBAR_SECTIONS = [
  { id: 'format', label: '格式转换', subtitle: '批量转换本地图片、视频与常见音频格式', icon: ArrowsLeftRight },
  { id: 'cleanup', label: '空间整理', subtitle: '查找重复壁纸、迁移工坊目录与压缩大体积视频', icon: SlidersHorizontal },
  { id: 'archive', label: '离线备份', subtitle: '把收藏的壁纸备份到本地目录，脱机也能保留', icon: Vault },
  { id: 'unpack', label: '文件解包', subtitle: '解包 Wallpaper Engine 的 .pkg 与 .tex 素材文件', icon: Package },
]

const FORMAT_GROUPS = [
  {
    title: '图片格式',
    items: [
      { value: 'png', label: 'PNG 无损' },
      { value: 'jpg', label: 'JPG' },
      { value: 'webp', label: 'WebP' },
      { value: 'avif', label: 'AVIF' },
      { value: 'ico', label: 'ICO 图标' },
    ],
  },
  {
    title: '视频处理',
    items: [
      { value: 'mp4', label: 'MP4 (H.264)' },
      { value: 'mp4-h265', label: 'MP4 (H.265 压缩)' },
      { value: 'gif', label: 'GIF 动图' },
      { value: 'mute-mp4', label: '静音视频' },
    ],
  },
  {
    title: '音频提取与转换',
    items: [
      { value: 'mp3', label: 'MP3' },
      { value: 'flac', label: 'FLAC 无损' },
      { value: 'wav', label: 'WAV' },
      { value: 'ogg', label: 'OGG' },
    ],
  },
]

const BADGE_OPTIONS = [
  { value: false, label: '隐藏角标' },
  { value: true, label: '显示角标' },
]

export default function SuperToolboxDialog({
  open,
  busy = false,
  taskProgress = null,
  cancelling = false,
  onCancelTask,
  onClose,
  wallpapers = [],
  favoriteIds = [],
  toolboxFiles = [],
  setToolboxFiles,
  migrationStatus = null,
  settings = {},
  persistSettings,
  isNative,
  sendNativeMessage,
  onOpenDuplicates,
  ffmpegStatus = null,
}) {
  const [sidebarTab, setSidebarTab] = useState('format')
  const [targetFormat, setTargetFormat] = useState('png')
  const [selectedVideoIds, setSelectedVideoIds] = useState([])

  useEffect(() => {
    if (!open || !isNative) return
    sendNativeMessage('toolbox.migration.status', {})
  }, [isNative, open, sendNativeMessage])

  useEffect(() => {
    if (!open) return undefined
    const onKeyDown = e => {
      if (e.key === 'Escape') onClose?.()
    }
    globalThis.addEventListener('keydown', onKeyDown)
    return () => globalThis.removeEventListener('keydown', onKeyDown)
  }, [onClose, open])

  const liveIds = useMemo(() => new Set(wallpapers.map(w => w.id)), [wallpapers])
  const liveFavoriteIds = useMemo(() => favoriteIds.filter(id => liveIds.has(id)), [favoriteIds, liveIds])
  const archivedSet = useMemo(
    () => new Set(wallpapers.filter(w => w.isArchivedOffline).map(w => w.id)),
    [wallpapers],
  )
  const unarchivedFavoriteIds = useMemo(
    () => liveFavoriteIds.filter(id => !archivedSet.has(id)),
    [archivedSet, liveFavoriteIds],
  )
  const archivedFavoriteCount = liveFavoriteIds.length - unarchivedFavoriteIds.length
  const showArchivedBadge = Boolean(settings?.showArchivedBadge)
  const activeTaskKind = busy ? (taskProgress?.taskKind || null) : null
  const activeSectionMeta =
    SIDEBAR_SECTIONS.find(sec => sec.id === sidebarTab) || SIDEBAR_SECTIONS[0]

  const largeVideos = useMemo(
    () =>
      wallpapers
        .filter(w => {
          if (w.type !== 'video' || (w.fileSize || 0) < 35 * 1024 * 1024) return false
          if (typeof w.isSlimmableMp4 === 'boolean') return w.isSlimmableMp4
          const cleanUrl = (w.mediaUrl || '').split('?')[0].toLowerCase()
          return cleanUrl.endsWith('.mp4')
        })
        .sort((a, b) => (b.fileSize || 0) - (a.fileSize || 0))
        .slice(0, 12),
    [wallpapers],
  )

  const toggleVideoId = id => {
    setSelectedVideoIds(prev => (prev.includes(id) ? prev.filter(x => x !== id) : [...prev, id]))
  }

  const activeVideoIds = useMemo(() => {
    const valid = new Set(largeVideos.map(v => v.id))
    return selectedVideoIds.filter(id => valid.has(id))
  }, [largeVideos, selectedVideoIds])

  const allVideosSelected =
    largeVideos.length > 0 && largeVideos.every(v => activeVideoIds.includes(v.id))

  const toggleAllVideos = () => {
    if (allVideosSelected) {
      setSelectedVideoIds([])
    } else {
      setSelectedVideoIds(largeVideos.map(v => v.id))
    }
  }

  const archiveButtonLabel = activeTaskKind === 'archive'
    ? '正在备份…'
    : liveFavoriteIds.length > 0 && unarchivedFavoriteIds.length === 0
      ? '已全部备份'
      : archivedFavoriteCount > 0
        ? `备份新增收藏 (${unarchivedFavoriteIds.length})`
        : `备份全部收藏 (${liveFavoriteIds.length})`

  const renderArchiveCard = () => (
    <div className="rounded-2xl border border-base-300/75 bg-base-200/42 p-5">
      <div className="flex flex-wrap items-start justify-between gap-2.5">
        <div className="min-w-0 flex-1">
          <div className="flex flex-wrap items-center gap-2">
            <Vault size={17} weight="fill" className="shrink-0 text-primary" />
            <h3 className="text-sm font-semibold">收藏离线备份</h3>
            <span className="rounded-full bg-base-300/60 px-2.5 py-0.5 text-[11px] font-medium text-base-content/75 tabular-nums">
              已收藏 {liveFavoriteIds.length} 项 · 已备份 {archivedFavoriteCount} 项
            </span>
          </div>
        </div>
      </div>

      {migrationStatus?.archiveDirectory ? (
        <p className="mt-2 truncate text-xs text-base-content/55">
          备份目录：{migrationStatus.archiveDirectory}
        </p>
      ) : null}

      <div className="mt-4 flex flex-wrap items-center justify-between gap-3">
        <div className="flex flex-wrap items-center gap-2">
          <button
            type="button"
            className="btn btn-primary btn-sm"
            disabled={!isNative || busy || unarchivedFavoriteIds.length === 0}
            onClick={() =>
              sendNativeMessage('wallpapers.archive-offline.request', {
                ids: unarchivedFavoriteIds,
              })
            }
          >
            {activeTaskKind === 'archive' ? <span className="loading loading-spinner loading-xs" /> : null}
            {archiveButtonLabel}
          </button>
          <button
            type="button"
            className="btn btn-sm wp-action-btn gap-1.5"
            disabled={!isNative}
            onClick={() => sendNativeMessage('wallpapers.open-archive-dir.request', {})}
          >
            <FolderOpen size={15} weight="bold" />
            打开目录
          </button>
        </div>

        <div className="flex flex-wrap items-center gap-2">
          <span className="text-xs text-base-content/65">卡片备份角标</span>
          <div className="wv-segmented" role="group" aria-label="卡片备份角标显示方式">
            {BADGE_OPTIONS.map(opt => {
              const active = showArchivedBadge === opt.value
              return (
                <button
                  key={String(opt.value)}
                  type="button"
                  className="wv-segmented__item text-xs"
                  aria-pressed={active}
                  onClick={() =>
                    persistSettings?.({ showArchivedBadge: opt.value })
                  }
                >
                  {active ? (
                    <motion.span
                      layoutId="archive-badge-pill"
                      className="wv-segmented__pill"
                      transition={{ type: 'spring', duration: 0.28, bounce: 0 }}
                    />
                  ) : null}
                  <span className="relative z-10">{opt.label}</span>
                </button>
              )
            })}
          </div>
        </div>
      </div>
    </div>
  )

  const renderDuplicateCard = () => (
    <div className="flex h-full flex-col justify-between rounded-2xl border border-base-300/75 bg-base-200/42 p-5">
      <div>
        <h3 className="flex items-center gap-2 text-sm font-semibold">
          <MagnifyingGlass size={16} weight="bold" className="shrink-0 text-primary" />
          重复壁纸
        </h3>
        <p className="mt-1 text-xs leading-relaxed text-base-content/60">
          按画面特征找出内容重复的壁纸，快速释放重复占用的空间。
        </p>
      </div>
      <div className="mt-4">
        <button
          type="button"
          className="btn btn-sm wp-action-btn"
          disabled={!isNative}
          onClick={() => {
            onClose?.()
            onOpenDuplicates?.()
          }}
        >
          扫描重复壁纸
        </button>
      </div>
    </div>
  )

  const renderMigrationCard = () => (
    <div className="flex h-full flex-col justify-between rounded-2xl border border-base-300/75 bg-base-200/42 p-5">
      <div>
        <h3 className="flex items-center gap-2 text-sm font-semibold">
          <HardDrive size={16} weight="fill" className="shrink-0 text-primary" />
          目录迁移
        </h3>
        <p className="mt-1 break-all text-xs leading-relaxed text-base-content/60">
          {migrationStatus?.workshopRoot
            ? `当前目录：${migrationStatus.workshopRoot}（${formatBytes(migrationStatus.totalBytes)}）`
            : '正在检测工坊目录…'}
        </p>
      </div>
      {migrationStatus?.isJunction ? (
        <div className="mt-4 flex flex-wrap items-center justify-between gap-2 rounded-xl bg-emerald-500/12 px-3 py-2 text-xs font-medium text-emerald-600 dark:text-emerald-400">
          <span className="min-w-0 truncate">已映射至：{migrationStatus.linkTarget}</span>
          <button
            type="button"
            className="btn btn-ghost btn-xs shrink-0 gap-1"
            disabled={!isNative || !migrationStatus.linkTarget}
            onClick={() =>
              sendNativeMessage('shell.open-path.request', {
                path: migrationStatus.linkTarget,
              })
            }
          >
            <FolderOpen size={13} weight="bold" />
            打开目录
          </button>
        </div>
      ) : (
        <div className="mt-4">
          <button
            type="button"
            className="btn btn-outline btn-primary btn-sm"
            disabled={!isNative || busy || !migrationStatus?.workshopRoot}
            onClick={() => sendNativeMessage('toolbox.migration.execute', {})}
          >
            {activeTaskKind === 'migration' ? <span className="loading loading-spinner loading-xs" /> : null}
            {activeTaskKind === 'migration' ? '正在迁移…' : '迁移到其他磁盘'}
          </button>
        </div>
      )}
    </div>
  )

  const renderVideoSlimCard = () => (
    <div className="rounded-2xl border border-base-300/75 bg-base-200/42 p-5">
      <div className="flex flex-wrap items-center justify-between gap-2.5">
        <div>
          <h3 className="flex items-center gap-2 text-sm font-semibold">
            <FilmStrip size={16} weight="fill" className="shrink-0 text-primary" />
            视频压缩
          </h3>
        </div>
        <div className="flex items-center gap-1.5">
          {largeVideos.length > 0 ? (
            <button
              type="button"
              className="btn btn-ghost btn-sm"
              onClick={toggleAllVideos}
            >
              {allVideosSelected ? '清空选择' : '全选'}
            </button>
          ) : null}
          <button
            type="button"
            className="btn btn-primary btn-sm"
            disabled={
              !isNative ||
              busy ||
              (activeVideoIds.length === 0 && largeVideos.length === 0)
            }
            onClick={() =>
              sendNativeMessage('wallpapers.slim-videos.request', {
                ids:
                  activeVideoIds.length > 0
                    ? activeVideoIds
                    : largeVideos.map(v => v.id),
              })
            }
          >
            {activeTaskKind === 'slim-videos' ? <span className="loading loading-spinner loading-xs" /> : null}
            {activeTaskKind === 'slim-videos'
              ? '正在压缩…'
              : activeVideoIds.length > 0
                ? `压缩已选 (${activeVideoIds.length})`
                : `全部压缩 (${largeVideos.length})`}
          </button>
        </div>
      </div>

      {largeVideos.length > 0 ? (
        <div className="mt-3 grid grid-cols-1 gap-2 sm:grid-cols-2">
          {largeVideos.map(video => {
            const checked = activeVideoIds.includes(video.id)
            return (
              <button
                key={video.id}
                type="button"
                aria-pressed={checked}
                onClick={() => toggleVideoId(video.id)}
                className={`flex w-full items-center justify-between gap-2.5 rounded-xl border px-3 py-2 text-left text-xs transition-colors ${
                  checked
                    ? 'border-primary bg-primary/10'
                    : 'border-base-300/75 bg-base-100/80 hover:border-base-content/25'
                }`}
              >
                <span className="flex min-w-0 items-center gap-2.5">
                  <span
                    className={`inline-flex h-4 w-4 shrink-0 items-center justify-center rounded-full border transition-colors ${
                      checked
                        ? 'border-primary bg-primary text-primary-content'
                        : 'border-base-content/30 bg-base-100 text-transparent'
                    }`}
                  >
                    <Check size={10} weight="bold" />
                  </span>
                  <span className="truncate font-medium">{video.title}</span>
                </span>
                <span className="shrink-0 font-semibold tabular-nums text-primary">
                  {formatBytes(video.fileSize)}
                </span>
              </button>
            )
          })}
        </div>
      ) : (
        <p className="mt-3 text-xs text-base-content/55">
          当前壁纸库内暂无超过 35 MB 的大体积视频文件。
        </p>
      )}
    </div>
  )

  const renderFormatCard = () => (
    <div className="space-y-3.5 rounded-2xl border border-base-300/75 bg-base-200/42 p-5">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <h3 className="flex items-center gap-2 text-sm font-semibold">
          <ArrowsLeftRight size={16} weight="bold" className="text-primary" />
          批量格式转换
        </h3>
        <div className="flex items-center gap-1.5">
          {toolboxFiles.length > 0 ? (
            <button
              type="button"
              className="btn btn-ghost btn-xs"
              onClick={() => setToolboxFiles([])}
            >
              <Trash size={13} />
              清空
            </button>
          ) : null}
          <button
            type="button"
            className="btn btn-primary btn-xs rounded-full px-3"
            disabled={!isNative}
            onClick={() => sendNativeMessage('toolbox.media.pick', {})}
          >
            <FolderOpen size={13} weight="bold" />
            添加文件…
          </button>
        </div>
      </div>

      <div className="grid grid-cols-1 gap-3.5 lg:grid-cols-12">
        <div className="min-h-48 rounded-xl border border-dashed border-base-300 bg-base-100/60 p-3 lg:col-span-5">
          {toolboxFiles.length === 0 ? (
            <div className="flex h-40 flex-col items-center justify-center gap-1.5 text-center">
              <Sparkle size={20} weight="duotone" className="text-primary/75" />
              <p className="text-xs text-base-content/70">
                支持图片、视频与常见音频文件
              </p>
              <button
                type="button"
                className="btn btn-ghost btn-xs"
                disabled={!isNative}
                onClick={() => sendNativeMessage('toolbox.media.pick', {})}
              >
                选择本地文件
              </button>
            </div>
          ) : (
            <ul className="max-h-48 space-y-1.5 overflow-y-auto pr-1">
              {toolboxFiles.map(file => (
                <li
                  key={file.path}
                  className="flex items-center justify-between gap-2 rounded-lg border border-base-300/70 bg-base-100 px-3 py-1.5 text-xs"
                >
                  <span className="truncate font-medium">{file.name}</span>
                  <div className="flex shrink-0 items-center gap-2 text-base-content/55">
                    <span className="badge badge-xs uppercase">{file.ext}</span>
                    <span className="tabular-nums">{formatBytes(file.size)}</span>
                    <button
                      type="button"
                      aria-label={`移除 ${file.name}`}
                      onClick={() =>
                        setToolboxFiles(prev => prev.filter(f => f.path !== file.path))
                      }
                      className="inline-flex h-5 w-5 items-center justify-center rounded-full text-base-content/50 hover:bg-base-content/10 hover:text-error"
                    >
                      <X size={11} weight="bold" />
                    </button>
                  </div>
                </li>
              ))}
            </ul>
          )}
        </div>

        <div className="space-y-3 lg:col-span-7">
          <div className="space-y-2.5 rounded-xl border border-base-300/70 bg-base-100/60 p-3">
            {FORMAT_GROUPS.map(group => (
              <div key={group.title} className="space-y-1">
                <p className="text-[11px] font-semibold text-base-content/55">
                  {group.title}
                </p>
                <div className="flex flex-wrap gap-1.5">
                  {group.items.map(opt => (
                    <button
                      key={opt.value}
                      type="button"
                      onClick={() => setTargetFormat(opt.value)}
                      className={`btn btn-xs h-7 px-3 ${
                        targetFormat === opt.value
                          ? 'btn-primary'
                          : 'btn-ghost bg-base-200/70'
                      }`}
                    >
                      {opt.label}
                    </button>
                  ))}
                </div>
              </div>
            ))}
          </div>

          <div className="flex items-center justify-end gap-2">
            <button
              type="button"
              className="btn btn-primary btn-sm gap-1.5 px-5"
              disabled={!isNative || busy || toolboxFiles.length === 0}
              onClick={() =>
                sendNativeMessage('toolbox.media.convert', {
                  paths: toolboxFiles.map(f => f.path),
                  targetFormat,
                  stripMetadata: true,
                  trimTransparency: false,
                })
              }
            >
              {activeTaskKind === 'convert' ? (
                <span className="loading loading-spinner loading-xs" />
              ) : (
                <Lightning size={15} weight="fill" />
              )}
              {activeTaskKind === 'convert' ? '正在转换…' : `开始转换 (${toolboxFiles.length})`}
            </button>
          </div>
        </div>
      </div>
    </div>
  )

  const renderUnpackCard = () => (
    <div className="flex flex-col items-center justify-center rounded-2xl border border-base-300/75 bg-base-200/42 p-6 py-12 text-center">
      <span className="flex h-14 w-14 shrink-0 items-center justify-center rounded-2xl bg-primary/14 text-primary">
        <FileZip size={28} weight="duotone" />
      </span>
      <div className="mt-4 max-w-md space-y-1">
        <h3 className="text-sm font-semibold">解包 .pkg / .tex 文件</h3>
        <p className="text-xs leading-relaxed text-base-content/55">
          直接选取本地场景资源包或贴图文件，将里面的图片与素材还原导出到指定目录。
        </p>
      </div>
      <button
        type="button"
        className="btn btn-primary btn-sm mt-5 shrink-0 gap-2 px-6"
        disabled={!isNative || busy}
        onClick={() => sendNativeMessage('toolbox.packages.unpack', {})}
      >
        {activeTaskKind === 'unpack' ? (
          <span className="loading loading-spinner loading-xs" />
        ) : (
          <Package size={15} weight="bold" />
        )}
        {activeTaskKind === 'unpack' ? '正在解包…' : '选择文件解包'}
      </button>
    </div>
  )

  const reduceMotion = useReducedMotion()
  const backdropMotion = getAnimatedBackdropMotion(reduceMotion)
  const panelMotion = getAnimatedModalMotion('large', reduceMotion)

  return createPortal(
    <AnimatePresence>
      {open ? (
        <motion.div
          key="super-toolbox-backdrop"
          className="fixed inset-0 z-55 flex items-center justify-center bg-black/44 p-4 sm:p-6 backdrop-blur-[4px]"
          style={ANIMATED_MODAL_BACKDROP_STYLE}
          {...backdropMotion}
          onMouseDown={event => {
            if (event.target === event.currentTarget) onClose?.()
          }}
        >
          <motion.div
            role="dialog"
            aria-modal="true"
            aria-label="工具箱"
            className="grid h-[min(82vh,640px)] w-full max-w-[920px] grid-cols-1 overflow-hidden rounded-[22px] border border-base-300/80 bg-base-100 text-base-content shadow-2xl md:grid-cols-[200px_minmax(0,1fr)]"
            {...panelMotion}
          >
            {/* Left Sidebar Rail */}
            <aside className="flex shrink-0 flex-col border-b border-base-300/60 bg-base-200/48 md:border-r md:border-b-0">
              <div className="flex items-center gap-2.5 px-5 pt-5 pb-3">
                <span className="inline-flex h-7 w-7 items-center justify-center rounded-lg bg-primary/14 text-primary">
                  <Toolbox size={16} weight="fill" />
                </span>
                <h2 className="text-[17px] font-semibold tracking-tight">工具箱</h2>
              </div>

              <nav
                className="flex flex-row gap-1 overflow-x-auto px-3 pb-3 md:flex-1 md:flex-col md:overflow-x-visible md:overflow-y-auto md:pb-4"
                role="tablist"
                aria-label="工具箱功能分类"
              >
                {SIDEBAR_SECTIONS.map(sec => {
                  const Icon = sec.icon
                  const active = sidebarTab === sec.id
                  const countText =
                    sec.id === 'archive'
                      ? liveFavoriteIds.length
                      : sec.id === 'cleanup'
                        ? largeVideos.length
                        : sec.id === 'format'
                          ? toolboxFiles.length
                          : null
                  return (
                    <button
                      key={sec.id}
                      type="button"
                      role="tab"
                      aria-selected={active}
                      onClick={() => setSidebarTab(sec.id)}
                      className={`relative flex shrink-0 items-center justify-between gap-2 rounded-xl px-3 py-2 text-left text-[13.5px] font-medium transition-colors ${
                        active
                          ? 'text-primary-content'
                          : 'text-base-content/72 hover:bg-base-content/6 hover:text-base-content'
                      }`}
                    >
                      {active ? (
                        <motion.span
                          layoutId="toolbox-sidebar-active-pill"
                          className="absolute inset-0 rounded-xl bg-primary shadow-xs"
                          transition={
                            reduceMotion
                              ? { duration: 0.08 }
                              : { type: 'spring', stiffness: 420, damping: 34 }
                          }
                        />
                      ) : null}
                      <span className="relative z-10 flex items-center gap-2.5">
                        <Icon size={16} weight={active ? 'fill' : 'regular'} />
                        <span>{sec.label}</span>
                      </span>
                      {countText !== null && countText > 0 ? (
                        <span
                          className={`relative z-10 rounded-full px-1.5 py-0.5 text-[11px] leading-none tabular-nums ${
                            active
                              ? 'bg-primary-content/20 text-primary-content'
                              : 'bg-base-300/75 text-base-content/70'
                          }`}
                        >
                          {countText}
                        </span>
                      ) : null}
                    </button>
                  )
                })}
              </nav>
            </aside>

            {/* Right Pane */}
            <div className="flex min-h-0 flex-1 flex-col">
              <header className="flex shrink-0 items-center justify-between gap-4 border-b border-base-300/55 px-6 py-4">
                <div className="min-w-0">
                  <h3 className="text-[16px] font-semibold tracking-tight text-base-content">
                    {activeSectionMeta.label}
                  </h3>
                  <p className="mt-0.5 truncate text-xs text-base-content/55">
                    {activeSectionMeta.subtitle}
                  </p>
                </div>
                <button
                  type="button"
                  className="btn btn-ghost btn-sm h-8 w-8 min-w-0 shrink-0 rounded-full px-0"
                  onClick={onClose}
                  aria-label="关闭工具箱"
                >
                  <X size={16} weight="bold" />
                </button>
              </header>

              {ffmpegStatus && !ffmpegStatus.available ? (
                <div className="shrink-0 border-b border-base-300/60 px-6 py-2.5">
                  <FfmpegStatusBanner
                    compact
                    status={ffmpegStatus}
                    isNative={isNative}
                    onRefresh={() => sendNativeMessage('ffmpeg.status.request', {})}
                    onOpenToolsDir={() => sendNativeMessage('ffmpeg.open-tools-dir.request', {})}
                    onPickExe={() => sendNativeMessage('ffmpeg.pick-exe.request', {})}
                    onClearCustom={() => sendNativeMessage('ffmpeg.clear-custom.request', {})}
                  />
                </div>
              ) : null}

              <AnimatePresence initial={false}>
                {busy && taskProgress ? (
                  <motion.div
                    initial={{ opacity: 0, height: 0 }}
                    animate={{ opacity: 1, height: 'auto' }}
                    exit={{ opacity: 0, height: 0 }}
                    transition={{ duration: 0.2, ease: [0.22, 1, 0.36, 1] }}
                    className="shrink-0 overflow-hidden border-b border-base-300/60 bg-base-200/35 px-6"
                  >
                    <div className="py-3">
                      <FluxProgressBar
                        progress={taskProgress}
                        cancelling={cancelling}
                        onCancel={onCancelTask}
                      />
                    </div>
                  </motion.div>
                ) : null}
              </AnimatePresence>

              <div className="wp-subtle-scroll min-h-0 flex-1 overflow-y-auto px-6 py-5">
                <AnimatePresence mode="wait" initial={false}>
                  <motion.div
                    key={sidebarTab}
                    initial={reduceMotion ? { opacity: 0 } : { opacity: 0, y: 8 }}
                    animate={{ opacity: 1, y: 0 }}
                    exit={reduceMotion ? { opacity: 0 } : { opacity: 0, y: -6 }}
                    transition={{ duration: 0.18, ease: [0.22, 1, 0.36, 1] }}
                  >
                    {sidebarTab === 'archive' ? renderArchiveCard() : null}
                    {sidebarTab === 'cleanup' ? (
                      <div className="space-y-4">
                        <div className="grid grid-cols-1 items-stretch gap-4 md:grid-cols-2">
                          {renderDuplicateCard()}
                          {renderMigrationCard()}
                        </div>
                        {renderVideoSlimCard()}
                      </div>
                    ) : null}
                    {sidebarTab === 'format' ? renderFormatCard() : null}
                    {sidebarTab === 'unpack' ? renderUnpackCard() : null}
                  </motion.div>
                </AnimatePresence>
              </div>
            </div>
          </motion.div>
        </motion.div>
      ) : null}
    </AnimatePresence>,
    document.body,
  )
}
