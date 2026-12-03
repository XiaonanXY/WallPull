import { useEffect, useRef, useState } from 'react'
import {
  ArrowUpRight,
  ArrowsClockwise,
  ChatCircleDots,
  Cpu,
  DeviceTablet,
  FolderSimple,
  GithubLogo,
  Info,
  PaintBrush,
  X,
} from '@phosphor-icons/react'
import { AnimatePresence, motion, useReducedMotion } from 'motion/react'
import WakeSlider from './reactbits/WakeSlider.jsx'
import CrispColorSwatches from './ui/CrispColorSwatches.jsx'
import AspectPresetSelector from './ui/AspectPresetSelector.jsx'
import LiquidToggle from './ui/LiquidToggle.jsx'
import FfmpegStatusBanner from './ui/FfmpegStatusBanner.jsx'
import { AboutBrandPixelBanner } from './ui/PixelFlowShowcase.jsx'
import { ANIMATED_MODAL_BACKDROP_STYLE, getAnimatedBackdropMotion, getAnimatedModalMotion } from '../utils/animatedModalMotion.js'
import {
  APP_INFO,
  CARD_DRAG_MODES,
  CARD_MODES,
  GALLERY_CARD_LAYOUTS,
  HARDWARE_ACCELERATION_MODES,
  SELECTION_BORDER_MODES,
  THEME_COLORS,
  THEME_MODES,
  formatBytes,
  isValidHexColor,
} from '../appConfig.js'

const SETTINGS_SECTIONS = [
  {
    id: 'general',
    label: '常规与目录',
    subtitle: '壁纸来源路径、导出目录、本地缓存与托盘行为',
    icon: FolderSimple,
  },
  {
    id: 'appearance',
    label: '外观与动效',
    subtitle: '浅暗主题、强调色、卡片比例与交互反馈',
    icon: PaintBrush,
  },
  {
    id: 'transfer',
    label: '局域网传图',
    subtitle: '局域网传输服务、设备配对码与在线接收端',
    icon: DeviceTablet,
  },
  {
    id: 'performance',
    label: '渲染与性能',
    subtitle: '图形加速引擎与本机显卡状态',
    icon: Cpu,
  },
  {
    id: 'about',
    label: '关于',
    subtitle: '版本信息、开源致谢与反馈入口',
    icon: Info,
  },
]

function SettingsGroup({ heading, children }) {
  return (
    <div className="space-y-1.5">
      {heading ? (
        <h3 className="px-1 text-[11.5px] font-medium tracking-wide text-base-content/55">
          {heading}
        </h3>
      ) : null}
      <div className="divide-y divide-base-300/55 rounded-2xl border border-base-300/70 bg-base-200/38">
        {children}
      </div>
    </div>
  )
}

function SettingsRow({ label, hint = null, stacked = false, children }) {
  if (stacked) {
    return (
      <div className="space-y-2 px-4 py-2.5">
        <div className="min-w-0">
          <p className="text-[13px] font-medium text-base-content">{label}</p>
          {hint ? (
            <p className="mt-0.5 text-[11.5px] leading-snug text-base-content/55">{hint}</p>
          ) : null}
        </div>
        {children}
      </div>
    )
  }

  return (
    <div className="flex flex-wrap items-center justify-between gap-4 px-4 py-2.5">
      <div className="min-w-0 flex-1">
        <p className="text-[13px] font-medium text-base-content">{label}</p>
        {hint ? (
          <p className="mt-0.5 text-[11.5px] leading-snug text-base-content/55">{hint}</p>
        ) : null}
      </div>
      {children ? <div className="shrink-0">{children}</div> : null}
    </div>
  )
}

export default function SettingsPage({
  visible = true,
  onClose,
  settings,
  savedSettings = null,
  setSettings,
  isDark = false,
  isDirty = false,
  cacheSizeBytes = 0,
  defaultCacheDirectory = '',
  detectedWorkshopRoots = [],
  gpuAdapters = [],
  activeHardwareAccelerationMode = 'gpu',
  sparkColor,
  sparkSize,
  sparkSizeText,
  setSparkSizeText,
  isNative,
  appVersion = APP_INFO.version,
  checkingUpdate = false,
  localsendStatus = null,
  onRefreshLocalsend,
  onRotatePin,
  onUnpairAll,
  suppressEscape = false,
  onCheckUpdate,
  onOpenExternalUrl,
  sendNativeMessage,
  persistSettings,
  onSwitchThemeMode = null,
  ffmpegStatus = null,
}) {
  const [activeSection, setActiveSection] = useState('general')
  const [savedNotice, setSavedNotice] = useState(false)
  const reduceMotion = useReducedMotion()
  const noticeTimerRef = useRef(null)
  const restartTimerRef = useRef(null)
  const sliderMax = 100
  const currentAccelMode = settings.hardwareAccelerationMode === 'cpu' ? 'cpu' : 'gpu'
  const currentThemeMode = settings.themeMode === 'dark' ? 'dark' : 'light'
  const customCacheDirectory = String(settings.customCacheDirectory || '').trim()
  const activeCacheDirectory = customCacheDirectory || defaultCacheDirectory
  const needsRestartForAccel = currentAccelMode !== activeHardwareAccelerationMode
  const hasInvalidColor = !isValidHexColor(settings.sparkColor)
  const currentSectionMeta =
    SETTINGS_SECTIONS.find(item => item.id === activeSection) || SETTINGS_SECTIONS[0]
  const localsendEnabled = settings.localsendEnabled !== false
  const transferAddress = !localsendEnabled
    ? '已关闭'
    : localsendStatus?.localIps?.[0]
      ? `${localsendStatus.localIps[0]}:${localsendStatus.port || 53417}`
      : `端口 ${localsendStatus?.port || 53417}`

  useEffect(() => () => {
    if (noticeTimerRef.current) globalThis.clearTimeout(noticeTimerRef.current)
    if (restartTimerRef.current) globalThis.clearTimeout(restartTimerRef.current)
  }, [])

  useEffect(() => {
    if (!visible || suppressEscape) return undefined
    const handleEscape = event => {
      if (event.key === 'Escape') {
        event.preventDefault()
        onClose?.()
      }
    }
    globalThis.addEventListener('keydown', handleEscape)
    return () => globalThis.removeEventListener('keydown', handleEscape)
  }, [onClose, suppressEscape, visible])

  const commitSettingPatch = patch => {
    if (savedSettings) {
      persistSettings?.({ ...savedSettings, ...patch }, { ...settings, ...patch })
    } else {
      persistSettings?.({ ...settings, ...patch })
    }
  }

  const handleSave = () => {
    if (hasInvalidColor) return
    persistSettings(settings)
    setSavedNotice(true)
    if (noticeTimerRef.current) globalThis.clearTimeout(noticeTimerRef.current)
    noticeTimerRef.current = globalThis.setTimeout(() => setSavedNotice(false), 2000)
  }

  const saveAndRestart = () => {
    if (hasInvalidColor) return
    persistSettings(settings)
    if (restartTimerRef.current) globalThis.clearTimeout(restartTimerRef.current)
    restartTimerRef.current = globalThis.setTimeout(() => {
      sendNativeMessage('app.restart.request')
    }, 150)
  }

  const renderSectionContent = () => {
    if (activeSection === 'general') {
      return (
        <div className="space-y-3.5">
          <SettingsGroup heading="目录设置">
            <SettingsRow
              stacked
              label="Wallpaper Engine 创意工坊路径"
              hint={
                detectedWorkshopRoots.length > 0 && !settings.workshopRoot
                  ? `已自动识别：${detectedWorkshopRoots.join('；')}`
                  : null
              }
            >
              <div className="flex items-center gap-2">
                <input
                  type="text"
                  className="input input-sm min-w-0 flex-1 border-base-300/85 bg-base-100"
                  value={settings.workshopRoot ?? ''}
                  onChange={event =>
                    setSettings(previous => ({ ...previous, workshopRoot: event.target.value }))}
                  placeholder={detectedWorkshopRoots[0] || '留空时自动检测本机 Steam 库'}
                  aria-label="Wallpaper Engine 创意工坊路径"
                />
                <button
                  className="btn btn-sm wp-action-btn shrink-0"
                  type="button"
                  disabled={!isNative}
                  onClick={() => sendNativeMessage('settings.detect-workshop.request')}
                >
                  自动检测
                </button>
                <button
                  className="btn btn-sm wp-action-btn shrink-0"
                  type="button"
                  disabled={!isNative}
                  onClick={() => sendNativeMessage('settings.pick-workshop.request')}
                >
                  选择
                </button>
              </div>
            </SettingsRow>

            <SettingsRow stacked label="默认导出路径">
              <div className="flex items-center gap-2">
                <input
                  type="text"
                  className="input input-sm min-w-0 flex-1 border-base-300/85 bg-base-100"
                  value={settings.exportDirectory ?? ''}
                  onChange={event =>
                    setSettings(previous => ({ ...previous, exportDirectory: event.target.value }))}
                  aria-label="默认导出路径"
                />
                <button
                  className="btn btn-sm wp-action-btn shrink-0"
                  type="button"
                  disabled={!isNative}
                  onClick={() => sendNativeMessage('settings.pick-export.request')}
                >
                  选择
                </button>
              </div>
            </SettingsRow>
          </SettingsGroup>

          <SettingsGroup heading="缓存与组件">
            <div className="space-y-2 px-4 py-2.5">
              <div className="flex flex-wrap items-start justify-between gap-3">
                <div className="min-w-0 flex-1">
                  <div className="flex flex-wrap items-center gap-2">
                    <p className="text-[13px] font-medium text-base-content">本地缓存</p>
                    <span className="badge badge-ghost badge-sm tabular-nums">
                      {cacheSizeBytes > 0 ? formatBytes(cacheSizeBytes) : '0 B'}
                    </span>
                    {customCacheDirectory ? (
                      <span className="badge badge-primary badge-outline badge-xs">自定义路径</span>
                    ) : null}
                  </div>
                  <p className="mt-0.5 text-[11.5px] leading-snug text-base-content/55">
                    场景包解包上限自动控制在 2 GB 内，超出按最近使用自动回收，查看时按需即时还原。
                  </p>
                </div>
                <div className="flex flex-wrap items-center gap-1.5 shrink-0">
                  <button
                    type="button"
                    className="btn btn-xs wp-action-btn h-7 px-2.5"
                    disabled={!isNative}
                    onClick={() => sendNativeMessage('settings.pick-cache.request')}
                  >
                    更改位置
                  </button>
                  {customCacheDirectory ? (
                    <button
                      type="button"
                      className="btn btn-xs wp-action-btn h-7 px-2.5"
                      disabled={!isNative}
                      onClick={() => sendNativeMessage('settings.reset-cache-dir.request')}
                    >
                      恢复默认
                    </button>
                  ) : null}
                  <button
                    type="button"
                    className="btn btn-xs wp-action-btn h-7 px-2.5"
                    disabled={!isNative}
                    onClick={() => sendNativeMessage('settings.open-cache-dir.request')}
                  >
                    打开目录
                  </button>
                  <button
                    type="button"
                    className="btn btn-xs wp-action-btn h-7 px-2.5 text-error hover:border-error/40 hover:bg-error/10 hover:text-error"
                    disabled={!isNative}
                    onClick={() => sendNativeMessage('settings.clear-cache.request')}
                  >
                    清理缓存
                  </button>
                </div>
              </div>
              {activeCacheDirectory ? (
                <p className="truncate rounded-xl border border-base-300/60 bg-base-100/80 px-3 py-1 text-[11.5px] text-base-content/70">
                  {activeCacheDirectory}
                </p>
              ) : null}
            </div>

            <div className="px-4 py-2.5">
              <FfmpegStatusBanner
                status={ffmpegStatus}
                isNative={isNative}
                onRefresh={() => sendNativeMessage('ffmpeg.status.request', {})}
                onOpenToolsDir={() => sendNativeMessage('ffmpeg.open-tools-dir.request', {})}
                onPickExe={() => sendNativeMessage('ffmpeg.pick-exe.request', {})}
                onClearCustom={() => sendNativeMessage('ffmpeg.clear-custom.request', {})}
              />
            </div>
          </SettingsGroup>

          <SettingsGroup heading="窗口行为">
            <SettingsRow
              label="关闭窗口时隐藏到托盘"
              hint="点击右上角关闭按钮后保留托盘图标，不退出后台服务"
            >
              <LiquidToggle
                checked={Boolean(settings.closeToTray)}
                ariaLabel="关闭窗口时隐藏到托盘"
                onChange={nextVal => commitSettingPatch({ closeToTray: nextVal })}
              />
            </SettingsRow>
          </SettingsGroup>
        </div>
      )
    }

    if (activeSection === 'appearance') {
      return (
        <div className="space-y-3.5">
          <SettingsGroup heading="主题与色彩">
            <SettingsRow label="外观模式">
              <div className="wv-segmented grid w-[228px] grid-cols-2" role="group" aria-label="外观模式">
                {THEME_MODES.map(item => {
                  const isActive = currentThemeMode === item.value
                  return (
                    <button
                      key={item.value}
                      type="button"
                      data-wp-theme-option={item.value}
                      data-wp-ripple-trigger="true"
                      className="wv-segmented__item w-full min-w-0 px-2"
                      aria-pressed={isActive}
                      onPointerDown={event => {
                        if (event.button !== 0) return
                        event.preventDefault()
                        if (onSwitchThemeMode) {
                          onSwitchThemeMode(item.value, event.currentTarget)
                        } else {
                          commitSettingPatch({ themeMode: item.value })
                        }
                      }}
                      onClick={event => {
                        if (event.detail !== 0) return
                        if (onSwitchThemeMode) {
                          onSwitchThemeMode(item.value, event.currentTarget)
                        } else {
                          commitSettingPatch({ themeMode: item.value })
                        }
                      }}
                    >
                      {isActive ? (
                        <motion.span
                          layoutId="settings-theme-pill"
                          className="wv-segmented__pill"
                          transition={{ type: 'spring', duration: 0.28, bounce: 0 }}
                        />
                      ) : null}
                      <span className="relative z-10">{item.label}</span>
                    </button>
                  )
                })}
              </div>
            </SettingsRow>

            <SettingsRow label="界面主题色">
              <div className="flex items-center gap-2.5">
                <CrispColorSwatches
                  ariaLabel="界面主题色板"
                  items={THEME_COLORS.map(color => ({ value: color, color, label: color }))}
                  value={sparkColor}
                  size={22}
                  className="py-0.5 pl-0.5"
                  onSelect={(hex, _item, triggerEl) => {
                    if (onSwitchThemeMode) {
                      onSwitchThemeMode('keep', triggerEl, hex)
                    } else {
                      commitSettingPatch({ sparkColor: hex })
                    }
                  }}
                />
                <input
                  type="text"
                  className={`input input-sm h-8 w-24 border-base-300/85 bg-base-100 text-center text-xs tabular-nums ${
                    isValidHexColor(settings.sparkColor) ? '' : 'input-error'
                  }`}
                  value={settings.sparkColor}
                  onChange={event =>
                    setSettings(previous => ({ ...previous, sparkColor: event.target.value }))}
                  placeholder="#7C3AED"
                  aria-label="自定义界面主题色号"
                />
              </div>
            </SettingsRow>
          </SettingsGroup>

          <SettingsGroup heading="画廊与卡片">
            <SettingsRow label="卡片比例">
              <div className="w-[228px]">
                <AspectPresetSelector
                  ariaLabel="卡片比例"
                  options={GALLERY_CARD_LAYOUTS}
                  value={settings.galleryCardLayout || 'square'}
                  onChange={nextLayout => commitSettingPatch({ galleryCardLayout: nextLayout })}
                />
              </div>
            </SettingsRow>

            <SettingsRow label="卡片悬浮效果">
              <div className="wv-segmented grid w-[228px] grid-cols-2" role="group" aria-label="卡片悬浮效果">
                {CARD_MODES.map(item => {
                  const isActive = (settings.cardMode || 'tilt') === item.value
                  return (
                    <button
                      key={item.value}
                      type="button"
                      className="wv-segmented__item w-full min-w-0 px-2"
                      aria-pressed={isActive}
                      onClick={() => commitSettingPatch({ cardMode: item.value })}
                    >
                      {isActive ? (
                        <motion.span
                          layoutId="settings-card-mode-pill"
                          className="wv-segmented__pill"
                          transition={{ type: 'spring', duration: 0.28, bounce: 0 }}
                        />
                      ) : null}
                      <span className="relative z-10">{item.label}</span>
                    </button>
                  )
                })}
              </div>
            </SettingsRow>

            <SettingsRow label="卡片拖拽效果">
              <div className="wv-segmented grid w-[228px] grid-cols-2" role="group" aria-label="卡片拖拽效果">
                {CARD_DRAG_MODES.map(item => {
                  const isActive = (settings.cardDragMode || 'spline') === item.value
                  return (
                    <button
                      key={item.value}
                      type="button"
                      className="wv-segmented__item w-full min-w-0 px-2"
                      aria-pressed={isActive}
                      onClick={() => commitSettingPatch({ cardDragMode: item.value })}
                    >
                      {isActive ? (
                        <motion.span
                          layoutId="settings-drag-mode-pill"
                          className="wv-segmented__pill"
                          transition={{ type: 'spring', duration: 0.28, bounce: 0 }}
                        />
                      ) : null}
                      <span className="relative z-10">{item.label}</span>
                    </button>
                  )
                })}
              </div>
            </SettingsRow>

            <SettingsRow label="选中边框样式">
              <div className="wv-segmented grid w-[228px] grid-cols-2" role="group" aria-label="选中边框样式">
                {SELECTION_BORDER_MODES.map(item => {
                  const isActive = settings.selectionBorderMode === item.value
                  return (
                    <button
                      key={item.value}
                      type="button"
                      className="wv-segmented__item w-full min-w-0 px-2"
                      aria-pressed={isActive}
                      onClick={() => commitSettingPatch({ selectionBorderMode: item.value })}
                    >
                      {isActive ? (
                        <motion.span
                          layoutId="settings-border-mode-pill"
                          className="wv-segmented__pill"
                          transition={{ type: 'spring', duration: 0.28, bounce: 0 }}
                        />
                      ) : null}
                      <span className="relative z-10">{item.label}</span>
                    </button>
                  )
                })}
              </div>
            </SettingsRow>

            <SettingsRow stacked label="点击火花大小" hint="设为 0 可关闭点击火花">
              <div className="flex items-center gap-3">
                <div className="min-w-0 flex-1">
                  <WakeSlider
                    value={Math.min(sparkSize, sliderMax)}
                    min={0}
                    max={sliderMax}
                    step={1}
                    bars={32}
                    height={30}
                    restHeight={8}
                    gap={4}
                    fillColor={sparkColor}
                    trackColor={isDark ? '#2a2a3a' : '#e4e2ec'}
                    crestColor="#ffffff"
                    onChange={value => {
                      setSparkSizeText(String(value))
                      setSettings(previous => ({
                        ...previous,
                        sparkSizePercent: value,
                      }))
                    }}
                    ariaLabel="点击火花大小滑块"
                  />
                </div>
                <input
                  className="input input-sm h-8 w-20 border-base-300/85 bg-base-100 text-center text-xs tabular-nums"
                  type="text"
                  inputMode="numeric"
                  pattern="[0-9]*"
                  value={sparkSizeText}
                  onChange={event => {
                    const value = event.target.value
                    if (!/^\d*$/.test(value)) return
                    setSparkSizeText(value)
                    setSettings(previous => ({
                      ...previous,
                      sparkSizePercent: value === '' ? 0 : Number(value),
                    }))
                  }}
                  aria-label="火花大小百分比"
                />
              </div>
            </SettingsRow>
          </SettingsGroup>
        </div>
      )
    }

    if (activeSection === 'transfer') {
      return (
        <div className="space-y-5">
          <SettingsGroup heading="传输服务">
            <SettingsRow
              label="局域网传输服务"
              hint={`当前地址：${transferAddress}`}
            >
              <LiquidToggle
                checked={localsendEnabled}
                ariaLabel="启用局域网传输服务"
                onChange={nextVal => commitSettingPatch({ localsendEnabled: nextVal })}
              />
            </SettingsRow>

            <SettingsRow stacked label="本机名称" hint="局域网内其他设备看到的本机名称">
              <input
                type="text"
                maxLength={48}
                className="input input-sm w-full border-base-300/85 bg-base-100"
                value={settings.localsendAlias ?? 'WallPull PC'}
                onChange={event => setSettings(prev => ({ ...prev, localsendAlias: event.target.value }))}
                onBlur={event => {
                  const nextAlias = event.target.value.trim() || 'WallPull PC'
                  const savedAlias = savedSettings?.localsendAlias || 'WallPull PC'
                  if (nextAlias !== savedAlias) {
                    commitSettingPatch({ localsendAlias: nextAlias })
                  }
                }}
                placeholder="WallPull PC"
                aria-label="本机名称"
              />
            </SettingsRow>
          </SettingsGroup>

          <SettingsGroup heading="设备配对">
            <SettingsRow label="配对码">
              <div className="flex flex-wrap items-center gap-2">
                <span className="badge badge-sm border-base-300/80 bg-base-100 tabular-nums text-xs font-bold tracking-widest text-primary">
                  {localsendStatus?.pairPin || '----'}
                </span>
                <button
                  type="button"
                  className="btn btn-xs wp-action-btn h-7 px-2.5"
                  disabled={!isNative}
                  onClick={() => onRotatePin?.()}
                >
                  换码
                </button>
                {(localsendStatus?.trustedCount || 0) > 0 ? (
                  <button
                    type="button"
                    className="btn btn-ghost btn-xs h-7 px-2.5 text-error hover:bg-error/10"
                    disabled={!isNative}
                    onClick={() => onUnpairAll?.()}
                  >
                    解除配对 ({localsendStatus.trustedCount})
                  </button>
                ) : null}
              </div>
            </SettingsRow>

            <div className="px-4 py-3.5">
              <div className="flex items-start justify-between gap-3">
                <div className="min-w-0 flex-1">
                  <p className="text-[13.5px] font-medium text-base-content">
                    在线设备{localsendStatus?.peers?.length ? `（${localsendStatus.peers.length}）` : ''}
                  </p>
                  {localsendStatus?.peers?.length ? (
                    <div className="mt-2 flex flex-wrap items-center gap-1.5">
                      {localsendStatus.peers.map(peer => (
                        <span
                          key={peer.fingerprint}
                          className="inline-flex items-center gap-1.5 rounded-full border border-base-300/80 bg-base-100 px-2.5 py-1 text-xs text-base-content/85"
                        >
                          <span className={`h-1.5 w-1.5 rounded-full ${peer.isWallpullIpad ? 'bg-primary' : 'bg-success'}`} />
                          <span className="font-medium">{peer.alias}</span>
                          <span className="tabular-nums text-[11px] text-base-content/50">{peer.ip}</span>
                        </span>
                      ))}
                    </div>
                  ) : (
                    <p className="mt-1 text-xs text-base-content/55">暂未发现在线接收设备</p>
                  )}
                </div>
                <button
                  type="button"
                  className="btn btn-sm wp-action-btn shrink-0"
                  disabled={!isNative}
                  onClick={() => onRefreshLocalsend?.()}
                >
                  <ArrowsClockwise size={14} weight="bold" />
                  刷新
                </button>
              </div>
            </div>
          </SettingsGroup>
        </div>
      )
    }

    if (activeSection === 'performance') {
      return (
        <div className="space-y-5">
          <SettingsGroup heading="图形加速">
            <SettingsRow
              stacked
              label="渲染引擎"
              hint="默认使用 GPU 硬件加速处理视频与 2D 场景预览；仅在显卡驱动异常时改用 CPU 兜底"
            >
              <div className="flex flex-wrap items-center gap-2.5">
                <div className="wv-segmented" role="group" aria-label="渲染引擎">
                  {HARDWARE_ACCELERATION_MODES.map(item => {
                    const isActive = currentAccelMode === item.value
                    return (
                      <button
                        key={item.value}
                        type="button"
                        className={`wv-segmented__item text-xs ${isActive ? 'font-semibold text-base-content' : 'text-base-content/65'}`}
                        aria-pressed={isActive}
                        onClick={() => commitSettingPatch({ hardwareAccelerationMode: item.value })}
                      >
                        {isActive ? (
                          <motion.span
                            layoutId="settings-accel-pill"
                            className="wv-segmented__pill"
                            transition={{ type: 'spring', duration: 0.28, bounce: 0 }}
                          />
                        ) : null}
                        <span className="relative z-10">{item.label}</span>
                      </button>
                    )
                  })}
                </div>
                {needsRestartForAccel && isNative ? (
                  <button
                    type="button"
                    className="btn btn-sm btn-outline btn-primary"
                    onClick={saveAndRestart}
                  >
                    立即重启生效
                  </button>
                ) : null}
              </div>
              {needsRestartForAccel ? (
                <p className="text-xs text-primary">
                  已保存新的渲染引擎设置，重启应用后生效。
                </p>
              ) : null}
            </SettingsRow>

            {gpuAdapters.length > 0 ? (
              <SettingsRow
                stacked
                label="检测到的本机显卡"
              >
                <div className="space-y-1.5">
                  {gpuAdapters.map(gpu => (
                    <div
                      key={gpu.name}
                      className="flex items-center justify-between gap-2 rounded-xl border border-base-300/60 bg-base-100/80 px-3 py-2 text-xs"
                    >
                      <span className="font-medium text-base-content/85">{gpu.name}</span>
                      {gpu.memoryBytes > 0 ? (
                        <span className="shrink-0 tabular-nums text-base-content/55">
                          显存 {formatBytes(gpu.memoryBytes)}
                        </span>
                      ) : null}
                    </div>
                  ))}
                </div>
              </SettingsRow>
            ) : null}
          </SettingsGroup>
        </div>
      )
    }

    return (
      <div className="space-y-3.5">
        <AboutBrandPixelBanner
          isDark={isDark}
          accentColor={sparkColor}
          checkingUpdate={checkingUpdate}
        />

        <SettingsGroup heading="应用信息">
          <SettingsRow label="版本与协议">
            <span className="badge badge-sm border-base-300/80 bg-base-100 font-medium text-base-content/75">
              {APP_INFO.name} v{appVersion} · {APP_INFO.license}
            </span>
          </SettingsRow>

          <div className="flex flex-wrap items-center justify-between gap-3 px-4 py-2.5">
            <div className="min-w-0">
              <p className="text-[13px] font-medium text-base-content">
                作者：{APP_INFO.author}
              </p>
              <p className="mt-0.5 text-[11.5px] text-base-content/55">
                永久免费开源，严禁任何渠道倒卖
              </p>
            </div>
            <div className="flex flex-wrap items-center gap-2">
              <button
                type="button"
                className="btn btn-sm wp-action-btn"
                onClick={() => onOpenExternalUrl?.({ url: APP_INFO.repoUrl })}
              >
                <GithubLogo size={14} weight="fill" />
                GitHub
              </button>
              <button
                type="button"
                className="btn btn-sm btn-primary"
                onClick={() => onOpenExternalUrl?.({
                  url: APP_INFO.feedbackUrl,
                  copyText: APP_INFO.feedbackGroupNumber,
                  toastMessage: `已复制群号：${APP_INFO.feedbackGroupNumber}`,
                })}
              >
                <ChatCircleDots size={14} weight="fill" />
                交流反馈
              </button>
              <button
                type="button"
                className="btn btn-sm wp-action-btn"
                disabled={checkingUpdate}
                onClick={() => onCheckUpdate?.()}
              >
                <ArrowsClockwise
                  size={14}
                  weight="bold"
                  className={checkingUpdate ? 'animate-spin' : ''}
                />
                {checkingUpdate ? '正在检查…' : '检查更新'}
              </button>
            </div>
          </div>
        </SettingsGroup>

        <SettingsGroup heading="开源致谢">
          <SettingsRow
            label="Apolline Scene"
            hint="2D 场景壁纸实时渲染引擎底座 · MIT / Apache-2.0"
          >
            <button
              type="button"
              className="btn btn-xs wp-action-btn gap-1"
              onClick={() => onOpenExternalUrl?.({ url: 'https://github.com/Pisosenie/apolline-scene' })}
            >
              仓库
              <ArrowUpRight size={12} weight="bold" />
            </button>
          </SettingsRow>

          <SettingsRow
            label="LocalSend Protocol v2"
            hint="局域网发现与文件直连传输协议参考 · Apache-2.0"
          >
            <button
              type="button"
              className="btn btn-xs wp-action-btn gap-1"
              onClick={() => onOpenExternalUrl?.({ url: 'https://github.com/localsend/localsend' })}
            >
              仓库
              <ArrowUpRight size={12} weight="bold" />
            </button>
          </SettingsRow>

          <div className="flex items-center justify-between gap-3 px-4 py-2 text-[11.5px] text-base-content/55">
            <span className="shrink-0 font-medium text-base-content/70">核心组件</span>
            <span className="truncate text-right">
              Rust · WebView2 · React 19 · Tailwind CSS · DaisyUI · Motion · React Bits · MiSans
            </span>
          </div>
        </SettingsGroup>
      </div>
    )
  }

  const backdropMotion = getAnimatedBackdropMotion(reduceMotion)
  const panelMotion = getAnimatedModalMotion('large', reduceMotion)

  return (
    <AnimatePresence>
      {visible ? (
        <motion.div
          key="settings-modal-backdrop"
          className="fixed inset-0 z-45 flex items-center justify-center bg-black/42 p-4 sm:p-6 backdrop-blur-[4px]"
          style={ANIMATED_MODAL_BACKDROP_STYLE}
          {...backdropMotion}
          onMouseDown={event => {
            if (event.target === event.currentTarget) onClose?.()
          }}
        >
          <motion.div
            role="dialog"
            aria-modal="true"
            aria-label="设置"
            className="settings-page grid h-[min(86vh,660px)] w-full max-w-[820px] grid-cols-1 overflow-hidden rounded-[22px] border border-base-300/80 bg-base-100 text-base-content shadow-2xl md:grid-cols-[204px_minmax(0,1fr)]"
            {...panelMotion}
          >
            {/* Left Apple-style Sidebar Rail */}
            <aside className="flex shrink-0 flex-col border-b border-base-300/60 bg-base-200/48 md:border-r md:border-b-0">
              <div className="flex items-center justify-between px-5 pt-5 pb-3">
                <h1 className="text-[18px] font-semibold tracking-tight">设置</h1>
                <span className="rounded-full bg-base-300/55 px-2 py-0.5 text-[11px] font-medium tabular-nums text-base-content/60">
                  v{appVersion}
                </span>
              </div>

              <nav
                className="flex flex-row gap-1 overflow-x-auto px-3 pb-3 md:flex-1 md:flex-col md:overflow-x-visible md:overflow-y-auto md:pb-4"
                role="tablist"
                aria-label="设置分类"
              >
                {SETTINGS_SECTIONS.map(sec => {
                  const Icon = sec.icon
                  const isActive = activeSection === sec.id
                  return (
                    <button
                      key={sec.id}
                      type="button"
                      role="tab"
                      aria-selected={isActive}
                      onClick={() => setActiveSection(sec.id)}
                      className={`relative flex shrink-0 items-center justify-between gap-2 rounded-xl px-3 py-2 text-left text-[13.5px] font-medium transition-colors ${
                        isActive
                          ? 'text-primary-content'
                          : 'text-base-content/72 hover:bg-base-content/6 hover:text-base-content'
                      }`}
                    >
                      {isActive ? (
                        <motion.span
                          layoutId="settings-nav-active-pill"
                          className="absolute inset-0 rounded-xl bg-primary shadow-xs"
                          transition={
                            reduceMotion
                              ? { duration: 0.08 }
                              : { type: 'spring', stiffness: 420, damping: 34 }
                          }
                        />
                      ) : null}
                      <span className="relative z-10 flex items-center gap-2.5">
                        <Icon size={16} weight={isActive ? 'fill' : 'regular'} />
                        <span>{sec.label}</span>
                      </span>
                      {sec.id === 'transfer' ? (
                        <span
                          className={`relative z-10 h-1.5 w-1.5 rounded-full ${
                            localsendEnabled
                              ? (isActive ? 'bg-primary-content/85' : 'bg-emerald-500')
                              : (isActive ? 'bg-primary-content/35' : 'bg-base-content/25')
                          }`}
                          aria-hidden="true"
                        />
                      ) : null}
                    </button>
                  )
                })}
              </nav>
            </aside>

            {/* Right Detail Pane */}
            <div className="flex min-h-0 flex-1 flex-col">
              <header className="flex shrink-0 items-center justify-between gap-4 border-b border-base-300/55 px-6 py-3.5">
                <div className="min-w-0">
                  <h2 className="text-[16px] font-semibold tracking-tight text-base-content">
                    {currentSectionMeta.label}
                  </h2>
                  <p className="mt-0.5 truncate text-xs text-base-content/55">
                    {currentSectionMeta.subtitle}
                  </p>
                </div>
                <div className="flex shrink-0 items-center gap-2">
                  <AnimatePresence>
                    {savedNotice ? (
                      <motion.span
                        key="saved-pill"
                        initial={{ opacity: 0, scale: 0.92 }}
                        animate={{ opacity: 1, scale: 1 }}
                        exit={{ opacity: 0, scale: 0.92 }}
                        transition={{ duration: 0.16 }}
                        className="badge badge-success badge-sm"
                      >
                        已保存
                      </motion.span>
                    ) : null}
                  </AnimatePresence>
                  <button
                    type="button"
                    className="btn btn-ghost btn-sm h-8 w-8 min-w-0 rounded-full px-0"
                    aria-label="关闭设置"
                    onClick={onClose}
                  >
                    <X size={16} weight="bold" />
                  </button>
                </div>
              </header>

              <div className="wp-subtle-scroll flex min-h-0 flex-1 flex-col overflow-y-auto px-6 py-4">
                <AnimatePresence mode="wait" initial={false}>
                  <motion.div
                    key={activeSection}
                    className="flex min-h-full flex-col"
                    initial={reduceMotion ? { opacity: 0 } : { opacity: 0, y: 8 }}
                    animate={{ opacity: 1, y: 0 }}
                    exit={reduceMotion ? { opacity: 0 } : { opacity: 0, y: -6 }}
                    transition={{ duration: 0.18, ease: [0.22, 1, 0.36, 1] }}
                  >
                    {renderSectionContent()}
                  </motion.div>
                </AnimatePresence>
              </div>

              <AnimatePresence initial={false}>
                {isDirty ? (
                  <motion.div
                    key="settings-save-bar"
                    initial={{ opacity: 0, y: 12 }}
                    animate={{ opacity: 1, y: 0 }}
                    exit={{ opacity: 0, y: 12 }}
                    transition={{ duration: 0.18, ease: [0.22, 1, 0.36, 1] }}
                    className="flex shrink-0 items-center justify-end gap-3 border-t border-base-300/60 bg-base-100/95 px-6 py-3 backdrop-blur-md"
                  >
                    {hasInvalidColor ? (
                      <span className="mr-auto text-xs text-error">
                        请输入有效的 6 位十六进制色号（如 #7C3AED）
                      </span>
                    ) : null}
                    <button
                      className="btn btn-primary btn-sm px-4"
                      type="button"
                      disabled={hasInvalidColor}
                      onClick={handleSave}
                    >
                      保存设置
                    </button>
                  </motion.div>
                ) : null}
              </AnimatePresence>
            </div>
          </motion.div>
        </motion.div>
      ) : null}
    </AnimatePresence>
  )
}
