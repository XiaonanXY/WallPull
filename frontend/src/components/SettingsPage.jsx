import { useEffect, useRef, useState } from 'react'
import {
  ArrowUpRight,
  ArrowsClockwise,
  ChatCircleDots,
  Cpu,
  DeviceTablet,
  EyeSlash,
  FolderSimple,
  GithubLogo,
  Info,
  PaintBrush,
} from '@phosphor-icons/react'
import { AnimatePresence, motion } from 'motion/react'
import WakeSlider from './reactbits/WakeSlider.jsx'
import CrispColorSwatches from './ui/CrispColorSwatches.jsx'
import FfmpegStatusBanner from './ui/FfmpegStatusBanner.jsx'
import LiquidToggle from './ui/LiquidToggle.jsx'
import { DotMatrixPinDisplay } from './ui/OtpPinInput.jsx'
import { AboutBrandPixelBanner } from './ui/PixelFlowShowcase.jsx'
import SegmentedControl from './ui/SegmentedControl.jsx'
import SidebarModalShell from './ui/SidebarModalShell.jsx'
import useEscapeLayer from '../hooks/useEscapeLayer.js'
import {
  APP_INFO,
  CARD_DRAG_MODES,
  CARD_MODES,
  GALLERY_CARD_LAYOUTS,
  GALLERY_LIVE_SCENE_MODES,
  HARDWARE_ACCELERATION_MODES,
  SELECTION_BORDER_MODES,
  THEME_COLOR_OPTIONS,
  THEME_MODES,
  formatBytes,
  isValidHexColor,
} from '../appConfig.js'

const SETTINGS_SECTIONS = [
  { id: 'general', label: '常规与目录', subtitle: '壁纸来源路径、导出目录、本地缓存与托盘', icon: FolderSimple },
  { id: 'appearance', label: '外观与动效', subtitle: '浅暗主题、强调色、卡片比例与交互反馈', icon: PaintBrush },
  { id: 'transfer', label: '局域网传图', subtitle: '局域网传输服务、设备配对码与在线接收端', icon: DeviceTablet },
  { id: 'performance', label: '渲染与性能', subtitle: '图形加速引擎、2D 实时策略与本机显卡状态', icon: Cpu },
  { id: 'boss-key', label: '老板键', subtitle: '紧急切换默认壁纸、自定义全局快捷键与窗口隐身', icon: EyeSlash },
  { id: 'about', label: '关于', subtitle: '版本信息、开源致谢与反馈入口', icon: Info },
]

const GALLERY_SEGMENTS = [
  { key: 'cardMode', fallback: 'tilt', label: '卡片悬浮效果', layoutId: 'settings-card-mode-pill', options: CARD_MODES },
  { key: 'cardDragMode', fallback: 'spline', label: '卡片拖拽效果', layoutId: 'settings-drag-mode-pill', options: CARD_DRAG_MODES },
  { key: 'selectionBorderMode', fallback: 'snake', label: '选中边框样式', layoutId: 'settings-border-mode-pill', options: SELECTION_BORDER_MODES },
]

const CREDITS = [
  { label: 'Apolline Scene', hint: '2D 场景壁纸实时渲染与离线录屏引擎底座 · MIT / Apache-2.0', url: 'https://github.com/Pisosenie/apolline-scene' },
  { label: 'FFmpeg', hint: '音视频编解码与 H.265 压制内核（按需配置） · GPL-3.0', url: 'https://github.com/FFmpeg/FFmpeg' },
  { label: 'LocalSend Protocol v2', hint: '局域网发现与文件直连传输协议参考 · Apache-2.0', url: 'https://github.com/localsend/localsend' },
  { label: 'Video2X · realcugan / upscayl', hint: '按需本地 AI 图片/视频超分与 RIFE 补帧引擎 · GPL-3.0 / MIT / AGPL-3.0', url: 'https://github.com/k4yt3x/video2x' },
  { label: 'ONNX Runtime (DirectML)', hint: 'Windows GPU 硬件加速高精度推理底座 · MIT', url: 'https://github.com/microsoft/onnxruntime' },
]

const SPECIAL_HOTKEY_BY_CODE = {
  Backquote: '`', Minus: '-', Equal: '=', BracketLeft: '[', BracketRight: ']',
  Backslash: '\\', Semicolon: ';', Quote: "'", Comma: ',', Period: '.', Slash: '/',
  Space: 'Space', Tab: 'Tab', Home: 'Home', End: 'End', PageUp: 'PageUp',
  PageDown: 'PageDown', Insert: 'Insert', Delete: 'Delete', Pause: 'Pause',
}

function parseBossHotkeyEvent(event) {
  if (event.key === 'Escape') return { kind: 'cancel' }
  if (['Control', 'Shift', 'Alt', 'Meta', 'OS'].includes(event.key)) return { kind: 'modifier-only' }
  const code = String(event.code || '')
  let keyToken = null
  let standaloneAllowed = false
  if (/^Key[A-Z]$/.test(code)) {
    keyToken = code.slice(3)
  } else if (/^Digit[0-9]$/.test(code)) {
    keyToken = code.slice(5)
  } else if (/^F([1-9]|1[0-2])$/.test(code)) {
    keyToken = code.toUpperCase()
    standaloneAllowed = true
  } else if (SPECIAL_HOTKEY_BY_CODE[code]) {
    keyToken = SPECIAL_HOTKEY_BY_CODE[code]
    if (code === 'Pause') standaloneAllowed = true
  }
  if (!keyToken) return { kind: 'unsupported' }
  const mods = []
  if (event.ctrlKey) mods.push('Ctrl')
  if (event.altKey) mods.push('Alt')
  if (event.shiftKey) mods.push('Shift')
  if (event.metaKey) mods.push('Win')
  if (mods.length === 0 && !standaloneAllowed) return { kind: 'needs-modifier' }
  const shortcut = [...mods, keyToken].join('+')
  if (
    (mods.length === 1 && mods[0] === 'Ctrl' && ['A', 'C', 'F', 'S', 'V', 'W', 'X', 'Y', 'Z'].includes(keyToken)) ||
    (mods.length === 1 && mods[0] === 'Alt' && ['F4', 'Tab', 'Space'].includes(keyToken))
  ) {
    return { kind: 'reserved', shortcut }
  }
  return { kind: 'ok', shortcut }
}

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
  cacheSizeBytes = 0, defaultCacheDirectory = '', detectedWorkshopRoots = [], cpuInfo = null, gpuAdapters = [],
  activeHardwareAccelerationMode = 'gpu', sparkColor, sparkSize, sparkSizeText, setSparkSizeText,
  isNative, appVersion = APP_INFO.version, checkingUpdate = false, localsendStatus = null,
  onRefreshLocalsend, onRotatePin, onUnpairAll, onCheckUpdate, onOpenExternalUrl,
  sendNativeMessage, persistSettings, onSwitchThemeMode = null, ffmpegStatus = null,
  bossKeyStatus = null,
}) {
  const [activeSection, setActiveSection] = useState('general')
  const [savedNotice, setSavedNotice] = useState(false)
  const [confirmAction, setConfirmAction] = useState(null)
  const [pinCopied, setPinCopied] = useState(false)
  const [colorTouched, setColorTouched] = useState(false)
  const [recordingHotkey, setRecordingHotkey] = useState(false)
  const [hotkeyHintError, setHotkeyHintError] = useState('')
  const colorInputRef = useRef(null)
  const recorderBtnRef = useRef(null)
  const noticeTimerRef = useRef(null), restartTimerRef = useRef(null), pinCopyTimerRef = useRef(null)

  useEffect(() => {
    setConfirmAction(null)
    setRecordingHotkey(false)
    setHotkeyHintError('')
  }, [activeSection, visible])

  useEscapeLayer(recordingHotkey, 35, () => {
    setHotkeyHintError('')
    setRecordingHotkey(false)
  })

  useEffect(() => {
    if (!recordingHotkey) return undefined
    if (isNative) sendNativeMessage('boss-key.suspend.request', { suspended: true })
    const cancelRecording = () => {
      setHotkeyHintError('')
      setRecordingHotkey(false)
    }
    const handleVisibility = () => {
      if (globalThis.document?.hidden) cancelRecording()
    }
    const handlePointerDown = event => {
      if (!recorderBtnRef.current?.contains(event.target)) cancelRecording()
    }
    const handleKeyDown = event => {
      if (event.key === 'Escape') return
      event.preventDefault()
      event.stopPropagation()
      event.stopImmediatePropagation?.()
      const parsed = parseBossHotkeyEvent(event)
      if (parsed.kind === 'modifier-only') return
      if (parsed.kind === 'cancel') {
        cancelRecording()
        return
      }
      if (parsed.kind === 'needs-modifier') {
        setHotkeyHintError('请至少搭配 Ctrl / Alt / Shift 之一，或使用 F1–F12 功能键')
        return
      }
      if (parsed.kind === 'reserved') {
        setHotkeyHintError('不可占用系统常用复制粘贴或窗口快捷键（如 Ctrl+C/V/Z、Alt+F4）')
        return
      }
      if (parsed.kind === 'unsupported') {
        setHotkeyHintError('暂不支持该按键，请换用字母、数字、符号或 F1–F12')
        return
      }
      setHotkeyHintError('')
      setRecordingHotkey(false)
      persistSettings?.({ bossKeyShortcut: parsed.shortcut })
    }
    globalThis.addEventListener('keydown', handleKeyDown, true)
    globalThis.addEventListener('blur', cancelRecording)
    globalThis.document?.addEventListener('visibilitychange', handleVisibility)
    globalThis.document?.addEventListener('pointerdown', handlePointerDown, true)
    return () => {
      globalThis.removeEventListener('keydown', handleKeyDown, true)
      globalThis.removeEventListener('blur', cancelRecording)
      globalThis.document?.removeEventListener('visibilitychange', handleVisibility)
      globalThis.document?.removeEventListener('pointerdown', handlePointerDown, true)
      if (isNative) sendNativeMessage('boss-key.suspend.request', { suspended: false })
    }
  }, [isNative, persistSettings, recordingHotkey, sendNativeMessage])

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
      backdropClassName="z-55 bg-black/50 p-4 sm:p-6"
      panelClassName="settings-page h-[min(86vh,612px)] w-full max-w-[880px]"
      sidebarClassName="md:w-[200px]"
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
          <h1 className="text-[18px] font-semibold">设置</h1>
          <span className="rounded-full bg-base-300/55 px-2 py-0.5 text-[11px] font-medium tabular-nums text-base-content/70">v{appVersion}</span>
        </div>
      }
      renderSectionAccessory={(sec, isActive) => {
        if (sec.id === 'transfer' && localsendEnabled) {
          return <span className={`relative z-10 h-1.5 w-1.5 rounded-full ${isActive ? 'bg-primary-content/90' : 'bg-emerald-500'}`} />
        }
        if (sec.id === 'boss-key' && bossKeyStatus?.active) {
          return <span className={`relative z-10 h-1.5 w-1.5 rounded-full ${isActive ? 'bg-primary-content/90' : 'bg-amber-500'}`} />
        }
        return null
      }}
    >
      {activeSection === 'general' ? (
        <div className="space-y-3.5">
          <SettingsGroup heading="目录设置">
            <SettingsRow stacked label="Wallpaper Engine 创意工坊路径" hint={detectedWorkshopRoots.length > 0 && !settings.workshopRoot ? `已自动识别：${detectedWorkshopRoots.join('；')}` : null}>
              <div className="flex items-center gap-2">
                <input name="workshopRoot" type="text" className="input input-sm min-w-0 flex-1 border-base-300/85 bg-base-100" value={settings.workshopRoot ?? ''} onChange={e => setSettings(p => ({ ...p, workshopRoot: e.target.value }))} placeholder={detectedWorkshopRoots[0] || '留空时自动检测本机 Steam 库'} aria-label="Wallpaper Engine 创意工坊路径" />
                <button className="btn btn-sm wp-action-btn shrink-0" type="button" disabled={!isNative} onClick={() => sendNativeMessage('settings.detect-workshop.request')}>自动检测</button>
                <button className="btn btn-sm wp-action-btn shrink-0" type="button" disabled={!isNative} onClick={() => sendNativeMessage('settings.pick-workshop.request')}>选择</button>
              </div>
            </SettingsRow>
            <SettingsRow stacked label="默认导出路径">
              <div className="flex items-center gap-2">
                <input name="exportDirectory" type="text" className="input input-sm min-w-0 flex-1 border-base-300/85 bg-base-100" value={settings.exportDirectory ?? ''} onChange={e => setSettings(p => ({ ...p, exportDirectory: e.target.value }))} aria-label="默认导出路径" />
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
                onDownload={() => sendNativeMessage('ffmpeg.download.request', {})}
                onCancelDownload={() => sendNativeMessage('ffmpeg.download.cancel', {})}
                onRefresh={() => sendNativeMessage('ffmpeg.status.request', {})}
                onOpenToolsDir={() => sendNativeMessage('ffmpeg.open-tools-dir.request', {})}
                onPickExe={() => sendNativeMessage('ffmpeg.pick-exe.request', {})}
                onClearCustom={() => sendNativeMessage('ffmpeg.clear-custom.request', {})}
              />
            </div>
          </SettingsGroup>

          <SettingsGroup heading="窗口行为">
            <SettingsRow label="关闭窗口时隐藏到托盘">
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
                    name="sparkColor"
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
              <SegmentedControl
                layoutId="settings-aspect-pill" ariaLabel="卡片比例"
                options={GALLERY_CARD_LAYOUTS}
                aspectIcons
                value={settings.galleryCardLayout || 'square'}
                className="grid w-[228px] grid-cols-3" itemClassName="w-full min-w-0 px-1.5 text-xs"
                onChange={galleryCardLayout => commit({ galleryCardLayout })}
              />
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
            <SettingsRow stacked label="点击火花大小">
              <div className="flex items-center gap-3">
                <div className="min-w-0 flex-1">
                  <WakeSlider
                    value={Math.min(sparkSize, 100)} min={0} max={100} step={1} bars={32} height={30} restHeight={8} gap={4}
                    fillColor={sparkColor} trackColor={isDark ? '#2a2a3a' : '#e4e2ec'} crestColor="#ffffff"
                    onChange={val => { setSparkSizeText(String(val)); setSettings(p => ({ ...p, sparkSizePercent: val })) }} ariaLabel="点击火花大小滑块"
                  />
                </div>
                <input
                  name="sparkSizePercent"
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
            <SettingsRow stacked label="本机名称">
              <input
                name="localsendAlias"
                type="text" maxLength={48} className="input input-sm w-full border-base-300/85 bg-base-100"
                value={settings.localsendAlias ?? 'WallPull PC'}
                onChange={e => setSettings(p => ({ ...p, localsendAlias: e.target.value }))}
                onBlur={e => {
                  if (!visible || e.relatedTarget?.closest?.('[aria-label="关闭设置"], [aria-label="打开设置"]')) return
                  const a = e.target.value.trim() || 'WallPull PC'
                  if (a !== (savedSettings?.localsendAlias || 'WallPull PC')) commit({ localsendAlias: a })
                }}
                placeholder="WallPull PC" aria-label="本机名称"
              />
            </SettingsRow>
          </SettingsGroup>

          <SettingsGroup heading="设备配对">
            <SettingsRow label="配对码" hint={pinCopied ? '已复制 4 位配对码到剪贴板' : null}>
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
            <SettingsRow stacked label="渲染引擎">
              <div className="flex flex-wrap items-center gap-2.5">
                <SegmentedControl layoutId="settings-accel-pill" ariaLabel="渲染引擎" options={HARDWARE_ACCELERATION_MODES} value={currentAccelMode} itemClassName="text-xs" onChange={val => commit({ hardwareAccelerationMode: val })} />
                {needsRestartForAccel && isNative ? <button type="button" className="btn btn-sm btn-outline btn-primary" onClick={saveAndRestart}>立即重启生效</button> : null}
              </div>
              {needsRestartForAccel ? <p className="text-xs font-medium text-primary-ink">已保存新的渲染引擎设置，重启应用后生效。</p> : null}
            </SettingsRow>
            <SettingsRow stacked label="主画廊 2D 动态预览">
              <SegmentedControl
                layoutId="settings-live-scene-mode-pill"
                ariaLabel="主画廊 2D 动态预览"
                options={GALLERY_LIVE_SCENE_MODES}
                value={settings.gallery2dPreviewMode || 'all'}
                className="grid w-[290px] grid-cols-3"
                itemClassName="w-full min-w-0 px-2 text-xs"
                onChange={gallery2dPreviewMode => commit({ gallery2dPreviewMode })}
              />
            </SettingsRow>
            {cpuInfo || gpuAdapters.length > 0 ? (
              <SettingsRow stacked label="本机硬件">
                <div className="space-y-1.5">
                  {cpuInfo ? (
                    <div className="flex items-center justify-between gap-2 rounded-xl border border-base-300/60 bg-base-100/80 px-3 py-2 text-xs">
                      <div className="flex min-w-0 items-center gap-2">
                        <span className="shrink-0 text-base-content/58">处理器</span>
                        <span className="truncate font-medium text-base-content/88">{cpuInfo.name}</span>
                        {activeHardwareAccelerationMode === 'cpu' ? <span className="badge badge-primary badge-soft badge-xs shrink-0">当前渲染</span> : null}
                      </div>
                      {cpuInfo.cores > 0 && cpuInfo.threads > 0 ? (
                        <span className="shrink-0 tabular-nums text-base-content/68">{cpuInfo.cores} 核 {cpuInfo.threads} 线程</span>
                      ) : cpuInfo.threads > 0 ? (
                        <span className="shrink-0 tabular-nums text-base-content/68">{cpuInfo.threads} 线程</span>
                      ) : null}
                    </div>
                  ) : null}
                  {gpuAdapters.map(gpu => (
                    <div key={gpu.name} className="flex items-center justify-between gap-2 rounded-xl border border-base-300/60 bg-base-100/80 px-3 py-2 text-xs">
                      <div className="flex min-w-0 items-center gap-2">
                        <span className="shrink-0 text-base-content/58">显卡</span>
                        <span className="truncate font-medium text-base-content/88">{gpu.name}</span>
                        {activeHardwareAccelerationMode !== 'cpu' ? <span className="badge badge-primary badge-soft badge-xs shrink-0">当前渲染</span> : null}
                      </div>
                      {gpu.memoryBytes > 0 ? <span className="shrink-0 tabular-nums text-base-content/68">显存 {formatBytes(gpu.memoryBytes)}</span> : null}
                    </div>
                  ))}
                </div>
              </SettingsRow>
            ) : null}
          </SettingsGroup>
        </div>
      ) : null}

      {activeSection === 'boss-key' ? (
        <div className="space-y-4">
          <SettingsGroup heading="全局控制">
            <SettingsRow label="启用全局老板键">
              <LiquidToggle
                checked={settings.bossKeyEnabled !== false}
                ariaLabel="启用全局老板键"
                onChange={v => {
                  setRecordingHotkey(false)
                  setHotkeyHintError('')
                  commit({ bossKeyEnabled: v })
                }}
              />
            </SettingsRow>
            {settings.bossKeyEnabled !== false ? (
              <>
                <SettingsRow label="老板键快捷键">
                  <div className="flex flex-col items-end gap-1.5">
                    <div className="flex flex-wrap items-center justify-end gap-1.5">
                      {bossKeyStatus?.active ? (
                        <span className="badge badge-primary badge-soft badge-sm">当前为默认壁纸</span>
                      ) : null}
                      <button
                        ref={recorderBtnRef}
                        type="button"
                        aria-label="录制老板键全局快捷键"
                        onClick={() => {
                          setHotkeyHintError('')
                          setRecordingHotkey(v => !v)
                        }}
                        className={`btn btn-xs h-7 px-3 font-medium transition-colors ${
                          recordingHotkey
                            ? 'border-primary bg-primary/14 text-primary'
                            : 'wp-action-btn'
                        }`}
                      >
                        {recordingHotkey
                          ? '请按下组合键… (Esc 取消)'
                          : String(settings.bossKeyShortcut || 'Ctrl+Alt+B').replaceAll('+', ' + ')}
                      </button>
                      {(settings.bossKeyShortcut || 'Ctrl+Alt+B') !== 'Ctrl+Alt+B' && !recordingHotkey ? (
                        <button
                          type="button"
                          className="btn btn-xs btn-ghost h-7 px-2 text-base-content/70"
                          onClick={() => {
                            setHotkeyHintError('')
                            commit({ bossKeyShortcut: 'Ctrl+Alt+B' })
                          }}
                        >
                          重置
                        </button>
                      ) : null}
                      <button
                        type="button"
                        disabled={!isNative}
                        onClick={() => sendNativeMessage('boss-key.trigger.request', {})}
                        className={`btn btn-xs h-7 px-2.5 ${
                          bossKeyStatus?.active ? 'btn-primary' : 'wp-action-btn'
                        }`}
                      >
                        {bossKeyStatus?.active ? '恢复原壁纸' : '立即切换'}
                      </button>
                    </div>
                    {hotkeyHintError || bossKeyStatus?.error ? (
                      <span role="alert" className="text-[11px] font-medium text-error">
                        {hotkeyHintError || bossKeyStatus?.error}
                      </span>
                    ) : null}
                  </div>
                </SettingsRow>
                <SettingsRow label="触发快捷键时同时隐藏主窗口">
                  <LiquidToggle
                    checked={settings.bossKeyHideWindow !== false}
                    ariaLabel="触发快捷键时同时隐藏主窗口"
                    onChange={v => commit({ bossKeyHideWindow: v })}
                  />
                </SettingsRow>
              </>
            ) : bossKeyStatus?.active ? (
              <SettingsRow label="当前桌面仍处于老板键默认壁纸状态">
                <div className="flex items-center gap-2">
                  <span className="badge badge-primary badge-soft badge-sm">当前为默认壁纸</span>
                  <button
                    type="button"
                    disabled={!isNative}
                    onClick={() => sendNativeMessage('boss-key.trigger.request', {})}
                    className="btn btn-primary btn-xs h-7 px-3"
                  >
                    恢复原壁纸
                  </button>
                </div>
              </SettingsRow>
            ) : null}
          </SettingsGroup>
        </div>
      ) : null}

      {activeSection === 'about' ? (
        <div className="space-y-3">
          <AboutBrandPixelBanner isDark={isDark} accentColor={sparkColor} checkingUpdate={checkingUpdate} compact />
          <SettingsGroup heading="应用信息">
            <SettingsRow label="版本与协议">
              <span className="badge badge-sm border-base-300/80 bg-base-100 font-medium text-base-content/75">{APP_INFO.name} v{appVersion} · {APP_INFO.license}</span>
            </SettingsRow>
            <div className="flex flex-wrap items-center justify-between gap-3 px-4 py-2">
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
            <div className="grid grid-cols-1 gap-1.5 p-2.5 sm:grid-cols-2">
              {CREDITS.map(c => (
                <div
                  key={c.label}
                  className="flex items-center justify-between gap-2.5 rounded-xl border border-base-300/55 bg-base-100/75 px-3 py-2"
                >
                  <div className="min-w-0 flex-1">
                    <p className="truncate text-[12.5px] font-medium text-base-content">{c.label}</p>
                    <p className="truncate text-[11px] leading-snug text-base-content/65">{c.hint}</p>
                  </div>
                  <button type="button" className="btn btn-xs wp-action-btn h-6 min-h-0 shrink-0 gap-0.5 px-2 text-[11px]" onClick={() => onOpenExternalUrl?.({ url: c.url })}>仓库<ArrowUpRight size={11} weight="bold" /></button>
                </div>
              ))}
            </div>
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
