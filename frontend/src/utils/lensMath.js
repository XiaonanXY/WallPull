export const LENS_DEFAULTS = {
  galleryMinSize: 104,
  galleryMaxSize: 128,
  stageMinSize: 124,
  stageMaxSize: 154,
  galleryDefaultZoom: 1.5,
  defaultZoom: 2.2,
  minZoom: 1.25,
  maxZoom: 5.0,
  zoomStep: 0.25,
  galleryHoldMs: 180,
  galleryMoveSlopPx: 6,
}

export function clampLensZoom(value) {
  if (!Number.isFinite(value)) return LENS_DEFAULTS.defaultZoom
  return Math.min(LENS_DEFAULTS.maxZoom, Math.max(LENS_DEFAULTS.minZoom, value))
}

export function computeLensDiameter(clipRect, isGalleryCard = false) {
  if (!clipRect || clipRect.width <= 0 || clipRect.height <= 0) {
    return isGalleryCard ? 116 : 142
  }
  const shortSide = Math.min(clipRect.width, clipRect.height)
  if (isGalleryCard) {
    return Math.round(
      Math.min(LENS_DEFAULTS.galleryMaxSize, Math.max(LENS_DEFAULTS.galleryMinSize, shortSide * 0.52)),
    )
  }
  return Math.round(
    Math.min(LENS_DEFAULTS.stageMaxSize, Math.max(LENS_DEFAULTS.stageMinSize, shortSide * 0.28)),
  )
}

export function intersectRects(a, b) {
  if (!a || !b) return null
  const left = Math.max(a.left, b.left)
  const top = Math.max(a.top, b.top)
  const right = Math.min(a.left + a.width, b.left + b.width)
  const bottom = Math.min(a.top + a.height, b.top + b.height)
  const width = right - left
  const height = bottom - top
  if (width <= 1 || height <= 1) return null
  return { left, top, width, height }
}

export function pointInRect(x, y, rect) {
  if (!rect) return false
  return x >= rect.left && x <= rect.left + rect.width && y >= rect.top && y <= rect.top + rect.height
}

/**
 * Compute rendered content rectangle of an <img> or <video> inside its CSS box
 * honoring object-fit: cover | contain | fill | scale-down | none.
 */
export function computeRenderedContentRect(elemRect, mediaWidth, mediaHeight, objectFit = 'contain') {
  if (
    !elemRect ||
    !Number.isFinite(elemRect.width) ||
    !Number.isFinite(elemRect.height) ||
    elemRect.width <= 0 ||
    elemRect.height <= 0 ||
    !Number.isFinite(mediaWidth) ||
    !Number.isFinite(mediaHeight) ||
    mediaWidth <= 0 ||
    mediaHeight <= 0
  ) {
    return null
  }

  const fit = String(objectFit || 'contain').trim().toLowerCase()
  let contentW = elemRect.width
  let contentH = elemRect.height

  if (fit === 'cover') {
    const scale = Math.max(elemRect.width / mediaWidth, elemRect.height / mediaHeight)
    contentW = mediaWidth * scale
    contentH = mediaHeight * scale
  } else if (fit === 'contain') {
    const scale = Math.min(elemRect.width / mediaWidth, elemRect.height / mediaHeight)
    contentW = mediaWidth * scale
    contentH = mediaHeight * scale
  } else if (fit === 'none') {
    contentW = mediaWidth
    contentH = mediaHeight
  } else if (fit === 'scale-down') {
    const scale = Math.min(1, elemRect.width / mediaWidth, elemRect.height / mediaHeight)
    contentW = mediaWidth * scale
    contentH = mediaHeight * scale
  }

  return {
    left: elemRect.left + (elemRect.width - contentW) / 2,
    top: elemRect.top + (elemRect.height - contentH) / 2,
    width: contentW,
    height: contentH,
  }
}

/**
 * Compute exact clipped drawImage(el, sx, sy, sw, sh, dx, dy, dw, dh) plan.
 * Because the circular lens itself is clipped to the exact visible wallpaper window,
 * every visible pixel inside the clipped lens maps cleanly to valid wallpaper pixels.
 */
export function computeLensDrawPlan({
  mediaWidth,
  mediaHeight,
  elemRect,
  objectFit = 'contain',
  pointerX,
  pointerY,
  lensSize = 140,
  zoomFactor = LENS_DEFAULTS.defaultZoom,
}) {
  const rendered = computeRenderedContentRect(elemRect, mediaWidth, mediaHeight, objectFit)
  if (!rendered || rendered.width <= 0 || rendered.height <= 0) return null
  const zoom = Math.max(1.05, Number(zoomFactor) || LENS_DEFAULTS.defaultZoom)
  const size = Math.max(32, Number(lensSize) || 140)

  const pxPerScreenX = mediaWidth / rendered.width
  const pxPerScreenY = mediaHeight / rendered.height
  const srcCenterX = (pointerX - rendered.left) * pxPerScreenX
  const srcCenterY = (pointerY - rendered.top) * pxPerScreenY

  const srcW = (size / zoom) * pxPerScreenX
  const srcH = (size / zoom) * pxPerScreenY
  const rawLeft = srcCenterX - srcW / 2
  const rawTop = srcCenterY - srcH / 2
  const rawRight = rawLeft + srcW
  const rawBottom = rawTop + srcH

  const clipLeft = Math.max(0, rawLeft)
  const clipTop = Math.max(0, rawTop)
  const clipRight = Math.min(mediaWidth, rawRight)
  const clipBottom = Math.min(mediaHeight, rawBottom)

  const sw = clipRight - clipLeft
  const sh = clipBottom - clipTop
  if (sw <= 0.5 || sh <= 0.5) return null

  const dx = ((clipLeft - rawLeft) / srcW) * size
  const dy = ((clipTop - rawTop) / srcH) * size
  const dw = (sw / srcW) * size
  const dh = (sh / srcH) * size

  return {
    sx: clipLeft,
    sy: clipTop,
    sw,
    sh,
    dx,
    dy,
    dw,
    dh,
  }
}
