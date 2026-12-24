import { clamp } from '../appConfig.js'

export const LENS_DEFAULTS = {
  galleryMinSize: 104, galleryMaxSize: 128, stageMinSize: 124, stageMaxSize: 154,
  galleryDefaultZoom: 1.5, defaultZoom: 2.2, minZoom: 1.25, maxZoom: 5.0, zoomStep: 0.25,
  galleryHoldMs: 180, galleryMoveSlopPx: 6,
}

export const clampLensZoom = v => (Number.isFinite(v) ? clamp(v, LENS_DEFAULTS.minZoom, LENS_DEFAULTS.maxZoom) : LENS_DEFAULTS.defaultZoom)

export function computeLensDiameter(clipRect, isGalleryCard = false) {
  if (!clipRect || clipRect.width <= 0 || clipRect.height <= 0) return isGalleryCard ? 116 : 142
  const s = Math.min(clipRect.width, clipRect.height)
  return Math.round(isGalleryCard
    ? clamp(s * 0.52, LENS_DEFAULTS.galleryMinSize, LENS_DEFAULTS.galleryMaxSize)
    : clamp(s * 0.28, LENS_DEFAULTS.stageMinSize, LENS_DEFAULTS.stageMaxSize))
}

export function intersectRects(a, b) {
  if (!a || !b) return null
  const left = Math.max(a.left, b.left), top = Math.max(a.top, b.top)
  const width = Math.min(a.left + a.width, b.left + b.width) - left
  const height = Math.min(a.top + a.height, b.top + b.height) - top
  return width > 1 && height > 1 ? { left, top, width, height } : null
}

export const pointInRect = (x, y, r) => Boolean(r && x >= r.left && x <= r.left + r.width && y >= r.top && y <= r.top + r.height)

export function computeRenderedContentRect(elemRect, mediaWidth, mediaHeight, objectFit = 'contain') {
  if (!elemRect || !(elemRect.width > 0) || !(elemRect.height > 0) || !(mediaWidth > 0) || !(mediaHeight > 0)) return null
  const fit = String(objectFit || 'contain').trim().toLowerCase()
  const scale = fit === 'cover' ? Math.max(elemRect.width / mediaWidth, elemRect.height / mediaHeight)
    : fit === 'contain' ? Math.min(elemRect.width / mediaWidth, elemRect.height / mediaHeight)
    : fit === 'scale-down' ? Math.min(1, elemRect.width / mediaWidth, elemRect.height / mediaHeight)
    : fit === 'none' ? 1 : null
  const contentW = scale !== null ? mediaWidth * scale : elemRect.width
  const contentH = scale !== null ? mediaHeight * scale : elemRect.height
  return { left: elemRect.left + (elemRect.width - contentW) / 2, top: elemRect.top + (elemRect.height - contentH) / 2, width: contentW, height: contentH }
}

export function computeLensDrawPlan({ mediaWidth, mediaHeight, elemRect, objectFit = 'contain', pointerX, pointerY, lensSize = 140, zoomFactor = LENS_DEFAULTS.defaultZoom }) {
  const rendered = computeRenderedContentRect(elemRect, mediaWidth, mediaHeight, objectFit)
  if (!rendered || rendered.width <= 0 || rendered.height <= 0) return null
  const zoom = Math.max(1.05, Number(zoomFactor) || LENS_DEFAULTS.defaultZoom)
  const size = Math.max(32, Number(lensSize) || 140)
  const pxX = mediaWidth / rendered.width, pxY = mediaHeight / rendered.height
  const srcW = (size / zoom) * pxX, srcH = (size / zoom) * pxY
  const rawLeft = (pointerX - rendered.left) * pxX - srcW / 2, rawTop = (pointerY - rendered.top) * pxY - srcH / 2
  const sx = Math.max(0, rawLeft), sy = Math.max(0, rawTop)
  const sw = Math.min(mediaWidth, rawLeft + srcW) - sx, sh = Math.min(mediaHeight, rawTop + srcH) - sy
  if (sw <= 0.5 || sh <= 0.5) return null
  return { sx, sy, sw, sh, dx: ((sx - rawLeft) / srcW) * size, dy: ((sy - rawTop) / srcH) * size, dw: (sw / srcW) * size, dh: (sh / srcH) * size }
}
