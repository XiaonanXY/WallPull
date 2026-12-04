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
} from '@phosphor-icons/react'
import { AnimatePresence, motion } from 'motion/react'
import WakeSlider from './reactbits/WakeSlider.jsx'
import AspectPresetSelector from './ui/AspectPresetSelector.jsx'
import CrispColorSwatches from './ui/CrispColorSwatches.jsx'
import FfmpegStatusBanner from './ui/FfmpegStatusBanner.jsx'
import LiquidToggle from './ui/LiquidToggle.jsx'
import { DotMatrixPinDisplay } from './ui/OtpPinInput.jsx'
import { AboutBrandPixelBanner } from './ui/PixelFlowShowcase.jsx'
import SegmentedControl from './ui/SegmentedControl.jsx'
import SidebarModalShell from './ui/SidebarModalShell.jsx'
import {
  APP_INFO,
  CARD_DRAG_MODES,
  CARD_MODES,
  GALLERY_CARD_LAYOUTS,
  HARDWARE_ACCELERATION_MODES,
  SELECTION_BORDER_MODES,
  THEME_COLOR_OPTIONS,
  THEME_MODES,
  formatBytes,
  isValidHexColor,
} from '../appConfig.js'

const SETTINGS_SECTIONS = [
  { id: 'general', label: '常规与目录', subtitle: '壁纸来源路径、导出目录、本地缓存与托盘行为', icon: FolderSimple },
  { id: 'appearance', label: '外观与动效', subtitle: '浅暗主题、强调色、卡片比例与交互反馈', icon: PaintBrush },
  { id: 'transfer', label: '局域网传图', subtitle: '局域网传输服务、设备配对码与在线接收端', icon: DeviceTablet },
  { id: 'performance', label: '渲染与性能', subtitle: '图形加速引擎与本机显卡状态', icon: Cpu },
  { id: 'about', label: '关于', subtitle: '版本信息、开源致谢与反馈入口', icon: Info },
]

const GALLERY_SEGMENTS = [
  { key: 'cardMode', fallback: 'tilt', label: '卡片悬浮效果', layoutId: 'settings-card-mode-pill', options: CARD_MODES },
  { key: 'cardDragMode', fallback: 'spline', label: '卡片拖拽效果', layoutId: 'settings-drag-mode-pill', options: CARD_DRAG_MODES },
  { key: 'selectionBorderMode', fallback: 'snake', label: '选中边框样式', layoutId: 'settings-border-mode-pill', options: SELECTION_BORDER_MODES },
]

const CREDITS = [
  { label: 'Apolline Scene', hint: '2D 场景壁纸实时渲染与离线录屏引擎底座 · MIT / Apache-2.0', url: 'https://github.com/Pisosenie/apolline-scene' },
  { label: 'LocalSend Protocol v2', hint: '局域网发现与文件直连传输协议参考 · Apache-2.0', url: 'https://github.com/localsend/localsend' },
  { label: 'Video2X · realcugan / upscayl', hint: '按需本地 AI 图片/视频超分与 RIFE 补帧引擎 · LGPL / MIT / AGPL', url: 'https://github.com/k4yt3x/video2x' },
  { label: 'ONNX Runtime (DirectML)', hint: 'Windows GPU 硬件加速高精度推理底座 · MIT', url: 'https://github.com/microsoft/onnxruntime' },
]

function SettingsGroup({ heading, children }) {
  return (
    <div className="space-y-1.5">
      {heading ? <h3 className="px-1 text-[11.5px] font-medium tracking-wide text-base-content/68">{heading}</h3> : null}
      <div className="divide-y divide-base-300/55 rounded-2xl border border-base-300/70 bg-base-200/38">{children}</div>
    </div>
  )
}

function SettingsRow({ label, hint = null, stacked = false, children }) {
  return (
    <div className={stacked ? 'space-y-2 px-4 py-2.5' : 'flex flex-wrap items-center justify-between gap-4 px-4 py-2.5'}>
      <div className={stacked ? 'min-w-0' : 'min-w-0 flex-1'}>
        <p className="text-[13px] font-medium text-base-content">{label}</p>
        {hint ? <p className="mt-0.5 text-[11.5px] leading-snug text-base-content/68">{hint}</p> : null}
      </div>
      {children ? (stacked ? children : <div className="shrink-0">{children}</div>) : null}
    </div>
  )
}

export default function SettingsPage({
  visible = true, onClose, settings, savedSettings = null, setSettings, isDark = false, isDirty = false,
  cacheSizeBytes = 0, defaultCacheDirectory = '', detectedWorkshopRoots = [], gpuAdapters = [],
  activeHardwareAccelerationMode = 'gpu', sparkColor, sparkSize, sparkSizeText, setSparkSizeText,
  isNative, appVersion = APP_INFO.version, checkingUpdate = false, localsendStatus = null,
  onRefreshLocalsend, onRotatePin, onUnpairAll, onCheckUpdate, onOpenExternalUrl,
  sendNativeMessage, persistSettings, onSwitchThemeMode = null, ffmpegStatus = null,
}) {
  const [activeSection, setActiveSection] = useState('general')
  const [savedNotice, setSavedNotice] = useState(false)
  const [confirmAction, setConfirmAction] = useState(null)
  const [pinCopied, setPinCopied] = useState(false)
  const [colorTouched, setColorTouched] = useState(false)
  const colorInputRef = useRef(null)
  const noticeTimerRef = useRef(null), restartTimerRef = useRef(null), pinCopyTimerRef = useRef(null)

  useEffect(() => {
    setConfirmAction(null)
  }, [activeSection, visible])

  const currentAccelMode = settings.hardwareAccelerationMode === 'cpu' ? 'cpu' : 'gpu'
  const currentThemeMode = settings.themeMode === 'dark' ? 'dark' : 'light'
  const customCacheDirectory = String(settings.customCacheDirectory || '').trim()
  const activeCacheDirectory = customCacheDirectory || defaultCacheDirectory
  const needsRestartForAccel = currentAccelMode !== activeHardwareAccelerationMode
  const hasInvalidColor = !isValidHexColor(settings.sparkColor)
  const localsendEnabled = settings.localsendEnabled !== false
  const transferAddress = !localsendEnabled
    ? '已关闭'
    : localsendStatus?.localIps?.[0]
      ? `${localsendStatus.localIps[0]}:${localsendStatus.port || 53417}`
      : `端口 ${localsendStatus?.port || 53417}`

  useEffect(() => () => {
    if (noticeTimerRef.current) globalThis.clearTimeout(noticeTimerRef.current)
    if (restartTimerRef.current) globalThis.clearTimeout(restartTimerRef.current)
    if (pinCopyTimerRef.current) globalThis.clearTimeout(pinCopyTimerRef.current)
  }, [])

  const commit = patch => persistSettings?.(patch)

  const handleSave = () => {
    if (hasInvalidColor) {
      setColorTouched(true)
      setActiveSection('appearance')
      globalThis.requestAnimationFrame(() => colorInputRef.current?.focus())
      return
    }
    setColorTouched(false)
    persistSettings(settings)
    setSavedNotice(true)
    if (noticeTimerRef.current) globalThis.clearTimeout(noticeTimerRef.current)
    noticeTimerRef.current = globalThis.setTimeout(() => setSavedNotice(false), 2000)
  }

  const saveAndRestart = () => {
    if (hasInvalidColor) {
      setColorTouched(true)
      setActiveSection('appearance')
      return
    }
    persistSettings(settings)
    if (restartTimerRef.current) globalThis.clearTimeout(restartTimerRef.current)
    restartTimerRef.current = globalThis.setTimeout(() => sendNativeMessage('app.restart.request'), 150)
  }

  return (
    <SidebarModalShell
      open={Boolean(visible)} onClose={onClose} priority={30}
      ariaLabel="设置" closeAriaLabel="关闭设置" navAriaLabel="设置分类" pillLayoutId="settings-nav-active-pill"
      backdropClassName="z-45 bg-black/42 p-4 sm:p-6 backdrop-blur-[4px]"
      panelClassName="settings-page h-[min(86vh,660px)] w-full max-w-[820px] md:grid-cols-[204px_minmax(0,1fr)]"
      sections={SETTINGS_SECTIONS} activeSection={activeSection} onSelectSection={setActiveSection}
      headerExtra={
        <AnimatePresence>
          {savedNotice ? (
            <motion.span key="saved-pill" initial={{ opacity: 0, scale: 0.92 }} animate={{ opacity: 1, scale: 1 }} exit={{ opacity: 0, scale: 0.92 }} transition={{ duration: 0.16 }} className="badge badge-success badge-sm">
              已保存
            </motion.span>
          ) : null}
        </AnimatePresence>
      }
      footer={
        <AnimatePresence initial={false}>
          {isDirty ? (
            <motion.div key="settings-save-bar" initial={{ opacity: 0, y: 12 }} animate={{ opacity: 1, y: 0 }} exit={{ opacity: 0, y: 12 }} transition={{ duration: 0.18, ease: [0.22, 1, 0.36, 1] }} className="flex shrink-0 items-center justify-end gap-3 border-t border-base-300/60 bg-base-100/95 px-6 py-3 backdrop-blur-md">
              {hasInvalidColor && colorTouched ? <span id="spark-color-error" role="alert" className="mr-auto text-xs font-medium text-error">请输入有效的 6 位十六进制色号（如 #7C3AED）</span> : null}
              <button className="btn btn-primary btn-sm px-4" type="button" onClick={handleSave}>保存设置</button>
            </motion.div>
          ) : null}
        </AnimatePresence>
      }
      sidebarHeader={
        <div className="flex items-center justify-between px-5 pt-5 pb-3">
          <h1 className="text-[18px] font-semibold tracking-tight">设置</h1>
          <span className="rounded-full bg-base-300/55 px-2 py-0.5 text-[11px] font-medium tabular-nums text-base-content/70">v{appVersion}</span>
        </div>
      }
      renderSectionAccessory={(sec, isActive) =>
        sec.id === 'transfer' && localsendEnabled ? (
          <span className={`relative z-10 h-1.5 w-1.5 rounded-full ${isActive ? 'bg-primary-content/90' : 'bg-emerald-500'}`} />
        ) : null}
    >
      {activeSection === 'general' ? (
        <div className="space-y-3.5">
          <SettingsGroup heading="目录设置">
            <SettingsRow stacked label="Wallpaper Engine 创意工坊路径" hint={detectedWorkshopRoots.length > 0 && !settings.workshopRoot ? `已自动识别：${detectedWorkshopRoots.join('；')}` : null}>
              <div className="flex items-center gap-2">
                <input type="text" className="input input-sm min-w-0 flex-1 border-base-300/85 bg-base-100" value={settings.workshopRoot ?? ''} onChange={e => setSettings(p => ({ ...p, workshopRoot: e.target.value }))} placeholder={detectedWorkshopRoots[0] || '留空时自动检测本机 Steam 库'} aria-label="Wallpaper Engine 创意工坊路径" />
                <button className="btn btn-sm wp-action-btn shrink-0" type="button" disabled={!isNative} onClick={() => sendNativeMessage('settings.detect-workshop.request')}>自动检测</button>
                <button className="btn btn-sm wp-action-btn shrink-0" type="button" disabled={!isNative} onClick={() => sendNativeMessage('settings.pick-workshop.request')}>选择</button>
              </div>
            </SettingsRow>
            <SettingsRow stacked label="默认导出路径">
              <div className="flex items-center gap-2">
                <input type="text" className="input input-sm min-w-0 flex-1 border-base-300/85 bg-base-100" value={settings.exportDirectory ?? ''} onChange={e => setSettings(p => ({ ...p, exportDirectory: e.target.value }))} aria-label="默认导出路径" />
                <button className="btn btn-sm wp-action-btn shrink-0" type="button" disabled={!isNative} onClick={() => sendNativeMessage('settings.pick-export.request')}>选择</button>
              </div>
            </SettingsRow>
          </SettingsGroup>

          <SettingsGroup heading="缓存与组件">
            <div className="space-y-2 px-4 py-2.5">
              <div className="flex flex-wrap items-start justify-between gap-3">
                <div className="min-w-0 flex-1">
                  <div className="flex flex-wrap items-center gap-2">
                    <p className="text-[13px] font-medium text-base-content">本地缓存</p>
                    <span className="badge badge-ghost badge-sm tabular-nums">{cacheSizeBytes > 0 ? formatBytes(cacheSizeBytes) : '0 B'}</span>
                    {customCacheDirectory ? <span className="badge badge-primary badge-outline badge-xs">自定义路径</span> : null}
                  </div>
                  <p className="mt-0.5 text-[11.5px] leading-snug text-base-content/68">场景包解包上限自动控制在 2 GB 内，超出按最近使用自动回收，查看时按需即时还原。</p>
                </div>
                <div className="flex shrink-0 flex-wrap items-center gap-1.5">
                  <button type="button" className="btn btn-xs wp-action-btn h-7 px-2.5" disabled={!isNative} onClick={() => sendNativeMessage('settings.pick-cache.request')}>更改位置</button>
                  {customCacheDirectory ? <button type="button" className="btn btn-xs wp-action-btn h-7 px-2.5" disabled={!isNative} onClick={() => sendNativeMessage('settings.reset-cache-dir.request')}>恢复默认</button> : null}
                  <button type="button" className="btn btn-xs wp-action-btn h-7 px-2.5" disabled={!isNative} onClick={() => sendNativeMessage('settings.open-cache-dir.request')}>打开目录</button>
                  {confirmAction === 'clear-cache' ? (
                    <>
                      <button type="button" className="btn btn-xs btn-error h-7 px-2.5" disabled={!isNative} onClick={() => { setConfirmAction(null); sendNativeMessage('settings.clear-cache.request') }}>确认清理</button>
                      <button type="button" className="btn btn-xs btn-ghost h-7 px-2" onClick={() => setConfirmAction(null)}>取消</button>
                    </>
                  ) : (
                    <button type="button" className="btn btn-xs wp-action-btn h-7 px-2.5 text-error hover:border-error/40 hover:bg-error/10 hover:text-error" disabled={!isNative} onClick={() => setConfirmAction('clear-cache')}>清理缓存</button>
                  )}
                </div>
              </div>
              {activeCacheDirectory ? <p className="select-text break-all rounded-xl border border-base-300/60 bg-base-100/80 px-3 py-1.5 text-[11.5px] leading-relaxed text-base-content/75">{activeCacheDirectory}</p> : null}
            </div>
            <div className="px-4 py-2.5">
              <FfmpegStatusBanner
                status={ffmpegStatus} isNative={isNative}
                onRefresh={() => sendNativeMessage('ffmpeg.status.request', {})}
                onOpenToolsDir={() => sendNativeMessage('ffmpeg.open-tools-dir.request', {})}
                onPickExe={() => sendNativeMessage('ffmpeg.pick-exe.request', {})}
                onClearCustom={() => sendNativeMessage('ffmpeg.clear-custom.request', {})}
              />
            </div>
          </SettingsGroup>

          <SettingsGroup heading="窗口行为">
            <SettingsRow label="关闭窗口时隐藏到托盘" hint="点击右上角关闭按钮后保留托盘图标，不退出后台服务">
              <LiquidToggle checked={Boolean(settings.closeToTray)} ariaLabel="关闭窗口时隐藏到托盘" onChange={v => commit({ closeToTray: v })} />
            </SettingsRow>
          </SettingsGroup>
        </div>
      ) : null}

      {activeSection === 'appearance' ? (
        <div className="space-y-3.5">
          <SettingsGroup heading="主题与色彩">
            <SettingsRow label="外观模式">
              <SegmentedControl
                layoutId="settings-theme-pill" ariaLabel="外观模式" options={THEME_MODES} value={currentThemeMode} pointerSelect
                className="grid w-[228px] grid-cols-2" itemClassName="w-full min-w-0 px-2"
                getItemProps={opt => ({ 'data-wp-theme-option': opt.value, 'data-wp-ripple-trigger': 'true' })}
                onChange={(val, triggerEl) => (onSwitchThemeMode ? onSwitchThemeMode(val, triggerEl) : commit({ themeMode: val }))}
              />
            </SettingsRow>
            <SettingsRow label="界面主题色">
              <div className="flex flex-col items-end gap-1">
                <div className="flex items-center gap-2.5">
                  <CrispColorSwatches
                    ariaLabel="界面主题色板" items={THEME_COLOR_OPTIONS.map(({ color, label }) => ({ value: color, color, label }))} value={sparkColor} size={22} className="py-0.5 pl-0.5"
                    onSelect={(hex, _item, triggerEl) => { setColorTouched(false); if (onSwitchThemeMode) onSwitchThemeMode('keep', triggerEl, hex); else commit({ sparkColor: hex }) }}
                  />
                  <input
                    ref={colorInputRef}
                    type="text"
                    aria-invalid={hasInvalidColor && colorTouched}
                    aria-describedby={hasInvalidColor && colorTouched ? 'spark-color-inline-error' : undefined}
                    className={`input input-sm h-8 w-24 border-base-300/85 bg-base-100 text-center text-xs tabular-nums ${hasInvalidColor && colorTouched ? 'input-error' : ''}`}
                    value={settings.sparkColor}
                    onChange={e => setSettings(p => ({ ...p, sparkColor: e.target.value }))}
                    onBlur={() => setColorTouched(true)}
                    placeholder="#7C3AED" aria-label="自定义界面主题色号"
                  />
                </div>
                {hasInvalidColor && colorTouched ? <span id="spark-color-inline-error" role="alert" className="text-[11px] font-medium text-error">格式需为 6 位十六进制，例如 #7C3AED</span> : null}
              </div>
            </SettingsRow>
          </SettingsGroup>

          <SettingsGroup heading="画廊与卡片">
            <SettingsRow label="卡片比例">
              <div className="w-[228px]">
                <AspectPresetSelector ariaLabel="卡片比例" options={GALLERY_CARD_LAYOUTS} value={settings.galleryCardLayout || 'square'} onChange={galleryCardLayout => commit({ galleryCardLayout })} />
              </div>
            </SettingsRow>
            {GALLERY_SEGMENTS.map(seg => (
              <SettingsRow key={seg.key} label={seg.label}>
                <SegmentedControl
                  layoutId={seg.layoutId} ariaLabel={seg.label} options={seg.options}
                  value={settings[seg.key] || seg.fallback}
                  className="grid w-[228px] grid-cols-2" itemClassName="w-full min-w-0 px-2"
                  onChange={val => commit({ [seg.key]: val })}
                />
              </SettingsRow>
            ))}
            <SettingsRow stacked label="点击火花大小" hint="设为 0 可关闭点击火花">
              <div className="flex items-center gap-3">
                <div className="min-w-0 flex-1">
                  <WakeSlider
                    value={Math.min(sparkSize, 100)} min={0} max={100} step={1} bars={32} height={30} restHeight={8} gap={4}
                    fillColor={sparkColor} trackColor={isDark ? '#2a2a3a' : '#e4e2ec'} crestColor="#ffffff"
                    onChange={val => { setSparkSizeText(String(val)); setSettings(p => ({ ...p, sparkSizePercent: val })) }} ariaLabel="点击火花大小滑块"
                  />
                </div>
                <input
                  className="input input-sm h-8 w-20 border-base-300/85 bg-base-100 text-center text-xs tabular-nums"
                  type="text" inputMode="numeric" pattern="[0-9]*" value={sparkSizeText}
                  onChange={e => {
                    const v = e.target.value
                    if (!/^\d*$/.test(v)) return
                    setSparkSizeText(v); setSettings(p => ({ ...p, sparkSizePercent: v === '' ? 0 : Number(v) }))
                  }}
                  aria-label="火花大小百分比"
                />
              </div>
            </SettingsRow>
          </SettingsGroup>
        </div>
      ) : null}

      {activeSection === 'transfer' ? (
        <div className="space-y-5">
          <SettingsGroup heading="传输服务">
            <SettingsRow label="局域网传输服务" hint={`当前地址：${transferAddress}`}>
              <LiquidToggle checked={localsendEnabled} ariaLabel="启用局域网传输服务" onChange={v => commit({ localsendEnabled: v })} />
            </SettingsRow>
            <SettingsRow stacked label="本机名称" hint="局域网内其他设备看到的本机名称">
              <input
                type="text" maxLength={48} className="input input-sm w-full border-base-300/85 bg-base-100"
                value={settings.localsendAlias ?? 'WallPull PC'}
                onChange={e => setSettings(p => ({ ...p, localsendAlias: e.target.value }))}
                onBlur={e => { const a = e.target.value.trim() || 'WallPull PC'; if (a !== (savedSettings?.localsendAlias || 'WallPull PC')) commit({ localsendAlias: a }) }}
                placeholder="WallPull PC" aria-label="本机名称"
              />
            </SettingsRow>
          </SettingsGroup>

          <SettingsGroup heading="设备配对">
            <SettingsRow label="配对码" hint={pinCopied ? '已复制 4 位配对码到剪贴板' : '点击点阵码可快速复制'}>
              <div className="flex flex-wrap items-center gap-2">
                <DotMatrixPinDisplay
                  pin={localsendStatus?.pairPin || '----'}
                  onCopy={() => {
                    setPinCopied(true)
                    if (pinCopyTimerRef.current) globalThis.clearTimeout(pinCopyTimerRef.current)
                    pinCopyTimerRef.current = globalThis.setTimeout(() => setPinCopied(false), 1400)
                  }}
                />
                <button type="button" className="btn btn-xs wp-action-btn h-7 px-2.5" disabled={!isNative} onClick={() => onRotatePin?.()}>换码</button>
                {(localsendStatus?.trustedCount || 0) > 0 ? (
                  confirmAction === 'unpair-all' ? (
                    <>
                      <button type="button" className="btn btn-error btn-xs h-7 px-2.5" disabled={!isNative} onClick={() => { setConfirmAction(null); onUnpairAll?.() }}>确认解除</button>
                      <button type="button" className="btn btn-ghost btn-xs h-7 px-2" onClick={() => setConfirmAction(null)}>取消</button>
                    </>
                  ) : (
                    <button type="button" className="btn btn-ghost btn-xs h-7 px-2.5 text-error hover:bg-error/10" disabled={!isNative} onClick={() => setConfirmAction('unpair-all')}>解除配对 ({localsendStatus.trustedCount})</button>
                  )
                ) : null}
              </div>
            </SettingsRow>
            <div className="px-4 py-3.5">
              <div className="flex items-start justify-between gap-3">
                <div className="min-w-0 flex-1">
                  <p className="text-[13.5px] font-medium text-base-content">在线设备{localsendStatus?.peers?.length ? `（${localsendStatus.peers.length}）` : ''}</p>
                  {localsendStatus?.peers?.length ? (
                    <div className="mt-2 flex flex-wrap items-center gap-1.5">
                      {localsendStatus.peers.map(peer => (
                        <span key={peer.fingerprint} className="inline-flex items-center gap-1.5 rounded-full border border-base-300/80 bg-base-100 px-2.5 py-1 text-xs text-base-content/85">
                          <span className={`h-1.5 w-1.5 rounded-full ${peer.isWallpullIpad ? 'bg-primary' : 'bg-success'}`} aria-hidden="true" />
                          <span className="font-medium">{peer.alias}</span>
                          {peer.isWallpullIpad ? <span className="rounded bg-primary/14 px-1 py-0.5 text-[10px] font-semibold text-primary-ink">iPad</span> : null}
                          <span className="select-text tabular-nums text-[11px] text-base-content/68">{peer.ip}</span>
                        </span>
                      ))}
                    </div>
                  ) : <p className="mt-1 text-xs text-base-content/68">暂未发现在线接收设备</p>}
                </div>
                <button type="button" className="btn btn-sm wp-action-btn shrink-0" disabled={!isNative} onClick={() => onRefreshLocalsend?.()}><ArrowsClockwise size={14} weight="bold" />刷新</button>
              </div>
            </div>
          </SettingsGroup>
        </div>
      ) : null}

      {activeSection === 'performance' ? (
        <div className="space-y-5">
          <SettingsGroup heading="图形加速">
            <SettingsRow stacked label="渲染引擎" hint="默认使用 GPU 硬件加速处理视频与 2D 场景预览；仅在显卡驱动异常时改用 CPU 兜底">
              <div className="flex flex-wrap items-center gap-2.5">
                <SegmentedControl layoutId="settings-accel-pill" ariaLabel="渲染引擎" options={HARDWARE_ACCELERATION_MODES} value={currentAccelMode} itemClassName="text-xs" onChange={val => commit({ hardwareAccelerationMode: val })} />
                {needsRestartForAccel && isNative ? <button type="button" className="btn btn-sm btn-outline btn-primary" onClick={saveAndRestart}>立即重启生效</button> : null}
              </div>
              {needsRestartForAccel ? <p className="text-xs font-medium text-primary-ink">已保存新的渲染引擎设置，重启应用后生效。</p> : null}
            </SettingsRow>
            {gpuAdapters.length > 0 ? (
              <SettingsRow stacked label="检测到的本机显卡">
                <div className="space-y-1.5">
                  {gpuAdapters.map(gpu => (
                    <div key={gpu.name} className="flex items-center justify-between gap-2 rounded-xl border border-base-300/60 bg-base-100/80 px-3 py-2 text-xs">
                      <span className="font-medium text-base-content/85">{gpu.name}</span>
                      {gpu.memoryBytes > 0 ? <span className="shrink-0 tabular-nums text-base-content/68">显存 {formatBytes(gpu.memoryBytes)}</span> : null}
                    </div>
                  ))}
                </div>
              </SettingsRow>
            ) : null}
          </SettingsGroup>
        </div>
      ) : null}

      {activeSection === 'about' ? (
        <div className="space-y-3.5">
          <AboutBrandPixelBanner isDark={isDark} accentColor={sparkColor} checkingUpdate={checkingUpdate} />
          <SettingsGroup heading="应用信息">
            <SettingsRow label="版本与协议">
              <span className="badge badge-sm border-base-300/80 bg-base-100 font-medium text-base-content/75">{APP_INFO.name} v{appVersion} · {APP_INFO.license}</span>
            </SettingsRow>
            <div className="flex flex-wrap items-center justify-between gap-3 px-4 py-2.5">
              <div className="min-w-0">
                <p className="text-[13px] font-medium text-base-content">作者：{APP_INFO.author}</p>
                <p className="mt-0.5 text-[11.5px] text-base-content/68">永久免费开源，严禁任何渠道倒卖</p>
              </div>
              <div className="flex flex-wrap items-center gap-2">
                <button type="button" className="btn btn-sm wp-action-btn" onClick={() => onOpenExternalUrl?.({ url: APP_INFO.repoUrl })}><GithubLogo size={14} weight="fill" />GitHub</button>
                <button type="button" className="btn btn-sm btn-primary" onClick={() => onOpenExternalUrl?.({ url: APP_INFO.feedbackUrl, copyText: APP_INFO.feedbackGroupNumber, toastMessage: `已复制群号：${APP_INFO.feedbackGroupNumber}` })}><ChatCircleDots size={14} weight="fill" />交流反馈</button>
                <button type="button" className="btn btn-sm wp-action-btn" disabled={checkingUpdate} onClick={() => onCheckUpdate?.()}><ArrowsClockwise size={14} weight="bold" className={checkingUpdate ? 'animate-spin' : ''} />{checkingUpdate ? '正在检查…' : '检查更新'}</button>
              </div>
            </div>
          </SettingsGroup>
          <SettingsGroup heading="开源致谢">
            {CREDITS.map(c => (
              <SettingsRow key={c.label} label={c.label} hint={c.hint}>
                <button type="button" className="btn btn-xs wp-action-btn gap-1" onClick={() => onOpenExternalUrl?.({ url: c.url })}>仓库<ArrowUpRight size={12} weight="bold" /></button>
              </SettingsRow>
            ))}
            <div className="flex items-center justify-between gap-3 px-4 py-2 text-[11.5px] text-base-content/68">
              <span className="shrink-0 font-medium text-base-content/75">核心组件</span>
              <span className="truncate text-right">Rust · WebView2 · React 19 · Tailwind CSS · DaisyUI · Motion · React Bits · MiSans</span>
            </div>
          </SettingsGroup>
        </div>
      ) : null}
    </SidebarModalShell>
  )
}
