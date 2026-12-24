export const APP_FONT_FAMILY = '"MiSans VF", "Segoe UI Variable Text", "Microsoft YaHei UI", system-ui, sans-serif'

export const TYPE_FILTERS = [
  { value: 'all', label: '全部' },
  { value: 'image', label: '图片' },
  { value: 'video', label: '视频' },
  { value: 'favorite', label: '♥ 收藏' },
]

export const SPEC_FILTERS = [
  { value: 'all', label: '全部规格' },
  { value: '4k', label: '4K 及以上' },
  { value: 'landscape', label: '横屏' },
  { value: 'portrait', label: '竖屏' },
  { value: 'audio', label: '含配乐' },
  { value: 'layered', label: '可拆图层' },
]

export const COLOR_BUCKETS = [
  { value: 'dark', label: '深色', swatch: '#23232f' },
  { value: 'light', label: '浅白', swatch: '#f1f1f7' },
  { value: 'blue', label: '蓝色', swatch: '#3b82f6' },
  { value: 'purple', label: '紫粉', swatch: '#a855f7' },
  { value: 'green', label: '绿色', swatch: '#10b981' },
  { value: 'warm', label: '暖色', swatch: '#f97316' },
]

export const SORT_MODES = [
  { value: 'default', label: '默认排序' },
  { value: 'size', label: '占用空间优先' },
  { value: 'resolution', label: '分辨率优先' },
  { value: 'subscribed-asc', label: '按订阅时间' },
]

export const SUBSCRIBED_SORT_DIRECTIONS = [
  { value: 'subscribed-asc', label: '最早订阅' },
  { value: 'subscribed-desc', label: '最新订阅' },
]

export const RATING_FILTERS = [
  { value: 'all', label: '全部分级' },
  { value: 'everyone', label: '全年龄安全' },
  { value: 'mature', label: '擦边 / 限制级' },
]

export const THEME_MODES = [{ value: 'light', label: '浅色' }, { value: 'dark', label: '暗色' }]
export const CARD_MODES = [{ value: 'magnet', label: '磁吸跟随' }, { value: 'tilt', label: '3D 倾斜' }]
export const CARD_DRAG_MODES = [{ value: 'spline', label: '自由拖拽' }, { value: 'slingshot', label: '台球弹射' }]
export const SELECTION_BORDER_MODES = [{ value: 'snake', label: '流光边框' }, { value: 'orbit', label: '旋转边框' }]
export const GALLERY_CARD_LAYOUTS = [{ value: 'square', label: '1:1' }, { value: 'widescreen', label: '16:10' }, { value: 'adaptive', label: '原图' }]
export const THEME_COLOR_OPTIONS = [
  { color: '#7c3aed', label: '极光紫' },
  { color: '#2563eb', label: '钴蓝' },
  { color: '#00bfe8', label: '青蓝' },
  { color: '#ff1744', label: '绯红' },
  { color: '#ff2d8d', label: '玫粉' },
  { color: '#ffd500', label: '琥珀金' },
]

export const IMAGE_EXPORT_FORMATS = [
  { value: 'original', label: '原格式', tag: '无损' },
  { value: 'png', label: 'PNG', tag: '无损' },
  { value: 'jpg', label: 'JPG', tag: '轻量' },
  { value: 'webp', label: 'WebP', tag: '高压缩' },
]

export const VIDEO_EXPORT_FORMATS = [
  { value: 'original', label: '原格式', tag: '直拷' },
  { value: 'mp4', label: 'MP4', tag: 'H.264' },
  { value: 'webm', label: 'WebM', tag: 'VP9' },
  { value: 'gif', label: 'GIF', tag: '动图' },
]

export const HARDWARE_ACCELERATION_MODES = [
  { value: 'gpu', label: 'GPU 硬件加速', description: '默认调用显卡进行界面渲染、视频解码与特效合成。' },
  { value: 'cpu', label: 'CPU 软件渲染', description: '关闭 GPU 加速与显存占用，仅在显卡驱动异常时用于兼容兜底。' },
]

export const GALLERY_LIVE_SCENE_MODES = [
  { value: 'all', label: '全页动态' },
  { value: 'hover', label: '悬停播放' },
  { value: 'detail', label: '仅详情页' },
]

export const APP_INFO = {
  name: 'WallPull',
  version: '1.0.8',
  author: 'Xiaonan',
  license: 'GNU GPL-3.0',
  repoUrl: 'https://github.com/XiaonanXY/WallPull',
  releasesUrl: 'https://github.com/XiaonanXY/WallPull/releases',
  feedbackUrl: 'https://qm.qq.com/q/aYrBqaDlDi',
  feedbackGroupNumber: '471426180',
}

export const DEFAULT_CARD_SIZE = 230

export const DEFAULT_SETTINGS = {
  workshopRoot: '', exportDirectory: '', customCacheDirectory: '',
  cardMode: 'tilt', cardDragMode: 'spline', sparkSizePercent: 100, sparkColor: '#7c3aed',
  selectionBorderMode: 'snake', hardwareAccelerationMode: 'gpu', themeMode: 'light',
  closeToTray: false,
  bossKeyEnabled: true, bossKeyShortcut: 'Ctrl+Alt+B', bossKeyHideWindow: true,
  showArchivedBadge: false,
  favoriteIds: [], localsendEnabled: true, localsendAlias: 'WallPull PC',
  mediaFilter: 'all', specFilter: 'all', ratingFilter: 'all', sortBy: 'default', colorFilter: null,
  customFfmpegPath: null, galleryCardLayout: 'square', gallery2dPreviewMode: 'all', enable2dLiveRender: false, customTitles: {}, hiddenIds: [],
}

export const MOCK_WALLPAPERS = Array.from({ length: 18 }, (_, i) => ({
  id: `demo-${i + 1}`, workshopId: `${1000000001 + i}`,
  title: i === 0 ? '极光海岸 4K 动态壁纸' : `创意工坊示例壁纸 ${i + 1}`,
  type: i % 3 === 2 ? 'video' : 'image',
  originalType: i % 2 === 0 ? 'scene' : i % 3 === 2 ? 'video' : 'image',
  canRunOriginal: i % 2 === 0 && i % 3 !== 2,
  previewUrl: '/demo-preview.svg', mediaUrl: '/demo-preview.svg',
  resolution: i === 0 ? '3840 × 2160' : '1920 × 1080',
  duration: i % 3 === 2 ? '0:24' : null, fileSize: 12_500_000, folderSize: 45_200_000,
  hasAudio: i === 0, audioTracks: i === 0 ? [{ name: 'Theme BGM', url: '', size: 4_200_000 }] : [],
  contentRating: 'Everyone', tags: ['Landscape'], customizableCount: i === 0 ? 3 : 0, isArchivedOffline: i === 1,
  subscribedAt: Math.floor(Date.now() / 1000) - (i + 1) * 86400 * 42,
}))

export function formatShortDate(unixSecs) {
  const n = Number(unixSecs)
  if (!Number.isFinite(n) || n < 1_262_304_000) return ''
  const d = new Date(n * 1000)
  return `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, '0')}-${String(d.getDate()).padStart(2, '0')}`
}

const IMAGE_FORMAT_SET = new Set(['PNG', 'JPG', 'JPE', 'JPEG', 'WEB', 'WEBP', 'AVF', 'AVIF', 'BMP', 'GIF', 'ICO', 'TEX', 'IMG', 'SVG'])
const VIDEO_FORMAT_SET = new Set(['MP4', 'MOV', 'MKV', 'WEBM', 'AVI', 'M4V', 'VID'])
const AUDIO_FORMAT_SET = new Set(['MP3', 'FLA', 'FLAC', 'WAV', 'OGG', 'AAC', 'M4A', 'PDF'])
const PACKAGE_FORMAT_SET = new Set(['PKG', 'ZIP', 'TAR', 'RAR', '7Z', 'BAK'])

export function getMediaFormatTone(ext = '') {
  const e = String(ext || '').replace(/^\./, '').toUpperCase()
  const e3 = e.slice(0, 3)
  if (e === 'AVI') {
    return { group: 'video', badgeClass: 'bg-violet-500/14 text-violet-600 dark:text-violet-300', label: '视频' }
  }
  if (IMAGE_FORMAT_SET.has(e) || IMAGE_FORMAT_SET.has(e3)) {
    return { group: 'image', badgeClass: 'bg-sky-500/14 text-sky-600 dark:text-sky-300', label: '图片' }
  }
  if (VIDEO_FORMAT_SET.has(e) || VIDEO_FORMAT_SET.has(e3)) {
    return { group: 'video', badgeClass: 'bg-violet-500/14 text-violet-600 dark:text-violet-300', label: '视频' }
  }
  if (AUDIO_FORMAT_SET.has(e) || AUDIO_FORMAT_SET.has(e3)) {
    return { group: 'audio', badgeClass: 'bg-rose-500/14 text-rose-600 dark:text-rose-300', label: '音频' }
  }
  if (PACKAGE_FORMAT_SET.has(e) || PACKAGE_FORMAT_SET.has(e3)) {
    return { group: 'package', badgeClass: 'bg-amber-500/14 text-amber-600 dark:text-amber-300', label: '素材包' }
  }
  return { group: 'video', badgeClass: 'bg-violet-500/14 text-violet-600 dark:text-violet-300', label: '文件' }
}

const TARGET_FORMAT_EXT = {
  png: 'PNG', jpg: 'JPG', webp: 'WEB', avif: 'AVF', ico: 'ICO',
  mp4: 'MP4', 'mp4-h265': 'MP4', 'mute-mp4': 'MP4', gif: 'GIF',
  mp3: 'MP3', flac: 'FLA', wav: 'WAV', ogg: 'OGG',
}

export function inferExtFromTask(label = '', taskKind = '', targetFormat = '') {
  if (targetFormat && TARGET_FORMAT_EXT[targetFormat]) return TARGET_FORMAT_EXT[targetFormat]
  const m = String(label || '').match(/\.([a-zA-Z0-9]{2,4})\b/)
  if (m) return m[1].toUpperCase().slice(0, 3)
  if (taskKind === 'unpack') return 'PKG'
  if (taskKind === 'slim-videos' || taskKind === 'scene-record') return 'MP4'
  if (taskKind === 'archive') return 'BAK'
  if (taskKind === 'convert' || taskKind === 'upscale') return 'PNG'
  return 'MP4'
}

export const clamp = (v, min, max) => (v < min ? min : v > max ? max : v)
export const corsMode = url => (url && !url.startsWith('data:') && !url.startsWith('blob:') ? 'anonymous' : undefined)
export const isValidHexColor = v => /^#[0-9a-f]{6}$/i.test(v)
export const createRequestId = () => globalThis.crypto?.randomUUID?.() ?? `${Date.now()}-${Math.random()}`
export const isLocalImportedWorkshop = wid => { const s = String(wid || ''); return s.startsWith('99') && s.length >= 15 }

export function formatClock(seconds) {
  if (!Number.isFinite(seconds) || seconds <= 0) return '0:00'
  const total = Math.floor(seconds)
  return `${Math.floor(total / 60)}:${String(total % 60).padStart(2, '0')}`
}

export function sameValue(a, b) {
  if (a === b) return true
  if (Array.isArray(a) && Array.isArray(b)) return a.length === b.length && a.every((v, idx) => v === b[idx])
  if (a && b && typeof a === 'object' && typeof b === 'object' && !Array.isArray(a) && !Array.isArray(b)) {
    const ka = Object.keys(a), kb = Object.keys(b)
    return ka.length === kb.length && ka.every(k => Object.prototype.hasOwnProperty.call(b, k) && a[k] === b[k])
  }
  return false
}

export function parseResolutionDimensions(resolution) {
  const m = resolution && String(resolution).match(/(\d+)\s*[×xX]\s*(\d+)/)
  return m ? { width: Number(m[1]) || 0, height: Number(m[2]) || 0 } : { width: 0, height: 0 }
}

export function parseResolutionPixels(resolution) {
  const { width, height } = parseResolutionDimensions(resolution)
  return width * height
}

export function parseResolutionRatio(resolution) {
  const { width, height } = parseResolutionDimensions(resolution)
  return width > 0 && height > 0 ? width / height : null
}

function parseSemverTuple(raw) {
  const cleaned = String(raw || '').trim().replace(/^[vV]/, '').split(/[-+]/)[0]
  if (!cleaned) return null
  const [maj, min = '0', pat = '0'] = cleaned.split('.')
  const parts = [Number.parseInt(maj, 10), Number.parseInt(min, 10), Number.parseInt(pat, 10)]
  return parts.some(n => Number.isNaN(n) || n < 0) ? null : parts
}

export function isNewerVersion(latest, current) {
  const l = parseSemverTuple(latest), c = parseSemverTuple(current)
  if (!l || !c) return false
  for (let i = 0; i < 3; i += 1) if (l[i] !== c[i]) return l[i] > c[i]
  return false
}

export function formatBytes(value) {
  if (!Number.isFinite(value) || value <= 0) return '未知大小'
  const units = ['B', 'KB', 'MB', 'GB']
  let size = value, unit = 0
  while (size >= 1024 && unit < units.length - 1) { size /= 1024; unit += 1 }
  return `${size >= 10 || unit === 0 ? size.toFixed(0) : size.toFixed(1)} ${units[unit]}`
}

/** Sums distinct Workshop folders so multi-asset items from the same folder are never double-counted. */
export function sumDistinctWorkshopBytes(items) {
  const seen = new Map()
  for (const item of items || []) {
    if (!item) continue
    const key = item.workshopId || item.id
    const bytes = item.folderSize || item.fileSize || 0
    seen.set(key, Math.max(seen.get(key) ?? 0, bytes))
  }
  let total = 0
  for (const bytes of seen.values()) total += bytes
  return total
}

const parseHexChannels = hex => [1, 3, 5].map(o => Number.parseInt(hex.slice(o, o + 2), 16))
const linearLuminance = ch => {
  const lin = ch.map(v => { const c = v / 255; return c <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4 })
  return lin[0] * 0.2126 + lin[1] * 0.7152 + lin[2] * 0.0722
}

export function readableTextColor(hex) {
  const lum = linearLuminance(parseHexChannels(hex))
  return (lum + 0.05) / 0.051 >= 1.05 / (lum + 0.05) ? '#18181b' : '#ffffff'
}

export function readableAccentInk(hex, isDark = false) {
  let ch = parseHexChannels(hex)
  for (let i = 0; i < 20; i += 1) {
    const lum = linearLuminance(ch)
    if (isDark ? (lum + 0.05) / 0.092 >= 4.8 : 0.95 / (lum + 0.05) >= 4.6) break
    ch = ch.map(v => (isDark ? Math.min(255, Math.round(v + (255 - v) * 0.16)) : Math.max(0, Math.round(v * 0.88))))
  }
  return `#${ch.map(v => v.toString(16).padStart(2, '0')).join('')}`
}

const PRIMARY_COLOR_VARS = ['--color-primary', '--color-secondary', '--color-accent', '--selection-accent']
const PRIMARY_CONTENT_VARS = ['--color-primary-content', '--color-secondary-content', '--color-accent-content']

export function applyAccentCssVars(targetEl, isDark, sparkColor) {
  if (!sparkColor || !targetEl?.style) return
  const s = targetEl.style, contentColor = readableTextColor(sparkColor)
  PRIMARY_COLOR_VARS.forEach(k => s.setProperty(k, sparkColor))
  PRIMARY_CONTENT_VARS.forEach(k => s.setProperty(k, contentColor))
  s.setProperty('--color-primary-ink', readableAccentInk(sparkColor, isDark))
}

let reducedMotionCached = false
if (typeof globalThis !== 'undefined' && typeof globalThis.matchMedia === 'function') {
  const mq = globalThis.matchMedia('(prefers-reduced-motion: reduce)')
  reducedMotionCached = mq.matches
  mq.addEventListener?.('change', e => { reducedMotionCached = e.matches })
}
export const prefersReducedMotion = () => reducedMotionCached
