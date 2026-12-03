import { useEffect, useRef, useState } from 'react'
import { createPortal } from 'react-dom'
import { AnimatePresence, motion, useReducedMotion } from 'motion/react'
import {
  LENS_DEFAULTS,
  clampLensZoom,
  computeLensDiameter,
  computeLensDrawPlan,
  computeRenderedContentRect,
  intersectRects,
  pointInRect,
} from '../utils/lensMath.js'
import './WallpaperLensOverlay.css'

const MEDIA_CONTAINER_SELECTOR =
  '[data-lens-surface], .media-surface, .wp-compare-frame, [data-lens-media="true"]'
const SCENE_FRAME_SELECTOR = 'canvas.scene-live-frame'
const BUBBLE_PAD = 34
const LENS_CHANGE_EVENT = 'wp-lens-active-change'

// Cache decoded poster images so video cards with unbuffered/mock sources (videoWidth === 0)
// still work seamlessly under the magnifying lens.
const posterImageCache = new Map()

function getCachedPosterImage(url) {
  if (!url) return null
  let entry = posterImageCache.get(url)
  if (!entry) {
    const img = new Image()
    img.crossOrigin = 'anonymous'
    img.decoding = 'async'
    entry = { img, loaded: false, failed: false }
    img.onload = () => {
      entry.loaded = true
    }
    img.onerror = () => {
      entry.failed = true
    }
    img.src = url
    if (img.complete && img.naturalWidth > 0) {
      entry.loaded = true
    }
    if (posterImageCache.size > 64) {
      const oldestKey = posterImageCache.keys().next().value
      if (oldestKey) posterImageCache.delete(oldestKey)
    }
    posterImageCache.set(url, entry)
  }
  return entry.loaded && !entry.failed && entry.img.naturalWidth > 0 ? entry.img : null
}

const VERT_SRC = `
attribute vec2 pos;
varying vec2 vUv;
void main() {
  vUv = vec2(pos.x * 0.5 + 0.5, 0.5 - pos.y * 0.5);
  gl_Position = vec4(pos, 0.0, 1.0);
}`

const FRAG_SRC = `
precision highp float;
uniform sampler2D tex;
uniform sampler2D maskTex;
uniform vec2 res;
uniform vec2 c;
uniform vec2 b;
uniform float r;
uniform float ang;
uniform float bend;
uniform float fringe;
uniform float dark;
uniform vec4 validUv;
varying vec2 vUv;

vec2 rot(vec2 v, float a) {
  float cs = cos(a);
  float sn = sin(a);
  return vec2(v.x * cs - v.y * sn, v.x * sn + v.y * cs);
}

float sdf(vec2 p) {
  vec2 local = rot(p - c, -ang);
  vec2 q = abs(local) - b + vec2(r);
  return length(max(q, 0.0)) + min(max(q.x, q.y), 0.0) - r;
}

vec4 readTex(vec2 p) {
  vec2 uv = clamp(p / res, validUv.xy, validUv.zw);
  return texture2D(tex, uv);
}

void main() {
  float cardMask = texture2D(maskTex, vUv).a;
  if (cardMask <= 0.002) {
    gl_FragColor = vec4(0.0);
    return;
  }

  vec2 p = vUv * res;
  float d = sdf(p);

  // Soft cast shadow just outside the glass bubble silhouette
  float ds = sdf(p - vec2(0.0, 8.0));
  float sh = (1.0 - smoothstep(-6.0, 24.0, ds)) * mix(0.2, 0.34, dark);
  vec4 outCol = vec4(0.0, 0.0, 0.0, sh);

  if (d < 1.2) {
    float e = 1.5;
    vec2 n = normalize(vec2(
      sdf(p + vec2(e, 0.0)) - sdf(p - vec2(e, 0.0)),
      sdf(p + vec2(0.0, e)) - sdf(p - vec2(0.0, e))
    ) + 1e-5);

    float minB = min(b.x, b.y);
    float bevel = min(minB, max(18.0, minB * 0.34));
    float t = clamp(-d / bevel, 0.0, 1.0);
    float edge = pow(1.0 - t, 2.35);

    // Center keeps crisp exact zoom; outer bevel refracts outward along SDF normal
    vec2 off = n * edge * bevel * 0.86 * bend;
    vec2 q = p + off;
    vec4 mid = readTex(q);
    vec4 g = vec4(
      readTex(q + off * fringe).r,
      mid.g,
      readTex(q - off * fringe).b,
      max(mid.a, 0.98)
    );

    // Directional rim highlight + opposite caustic catchlight
    vec2 L = normalize(vec2(-0.55, -0.85));
    float rim = smoothstep(0.0, 1.6, -d) * (1.0 - smoothstep(1.6, 4.6, -d));
    float lit = max(dot(n, L), 0.0);
    float far = max(dot(n, -L), 0.0);
    g.rgb *= mix(1.025, 1.07, dark);
    float light = rim * (0.2 + 0.78 * lit) + rim * far * 0.24 + edge * mix(0.045, 0.08, dark);
    g.rgb = clamp(g.rgb + vec3(light), 0.0, 1.0);
    g.a = 1.0;

    float a = 1.0 - smoothstep(-0.7, 0.7, d);
    outCol = mix(outCol, g, a);
  }

  gl_FragColor = vec4(outCol.rgb * cardMask, outCol.a * cardMask);
}`

function clamp(v, lo, hi) {
  return Math.min(hi, Math.max(lo, v))
}

function parseRadiusPx(radiusStr) {
  if (!radiusStr || radiusStr === '0px') return 0
  const m = String(radiusStr).match(/([\d.]+)/)
  return m ? Math.max(0, Number.parseFloat(m[1]) || 0) : 0
}

function traceRoundedRect(ctx, x, y, w, h, radius) {
  const r = Math.min(Math.max(0, radius), w * 0.5, h * 0.5)
  ctx.beginPath()
  if (r <= 0.1) {
    ctx.rect(x, y, w, h)
    return
  }
  ctx.moveTo(x + r, y)
  ctx.arcTo(x + w, y, x + w, y + h, r)
  ctx.arcTo(x + w, y + h, x, y + h, r)
  ctx.arcTo(x, y + h, x, y, r)
  ctx.arcTo(x, y, x + w, y, r)
  ctx.closePath()
}

function initWebGlPipeline(canvas) {
  const g = canvas.getContext('webgl', {
    antialias: true,
    premultipliedAlpha: true,
    alpha: true,
  })
  if (!g) return null

  const compileShader = (type, src) => {
    const sh = g.createShader(type)
    if (!sh) return null
    g.shaderSource(sh, src)
    g.compileShader(sh)
    if (!g.getShaderParameter(sh, g.COMPILE_STATUS)) {
      g.deleteShader(sh)
      return null
    }
    return sh
  }

  const vs = compileShader(g.VERTEX_SHADER, VERT_SRC)
  const fs = compileShader(g.FRAGMENT_SHADER, FRAG_SRC)
  if (!vs || !fs) return null

  const prog = g.createProgram()
  if (!prog) return null
  g.attachShader(prog, vs)
  g.attachShader(prog, fs)
  g.linkProgram(prog)
  g.deleteShader(vs)
  g.deleteShader(fs)
  if (!g.getProgramParameter(prog, g.LINK_STATUS)) {
    g.deleteProgram(prog)
    return null
  }

  const buf = g.createBuffer()
  g.bindBuffer(g.ARRAY_BUFFER, buf)
  g.bufferData(g.ARRAY_BUFFER, new Float32Array([-1, -1, 1, -1, -1, 1, 1, 1]), g.STATIC_DRAW)
  const posLoc = g.getAttribLocation(prog, 'pos')
  g.enableVertexAttribArray(posLoc)
  g.vertexAttribPointer(posLoc, 2, g.FLOAT, false, 0, 0)

  const makeTex = () => {
    const t = g.createTexture()
    g.bindTexture(g.TEXTURE_2D, t)
    g.texParameteri(g.TEXTURE_2D, g.TEXTURE_MIN_FILTER, g.LINEAR)
    g.texParameteri(g.TEXTURE_2D, g.TEXTURE_MAG_FILTER, g.LINEAR)
    g.texParameteri(g.TEXTURE_2D, g.TEXTURE_WRAP_S, g.CLAMP_TO_EDGE)
    g.texParameteri(g.TEXTURE_2D, g.TEXTURE_WRAP_T, g.CLAMP_TO_EDGE)
    return t
  }

  const tex = makeTex()
  const maskTex = makeTex()

  return {
    g,
    prog,
    buf,
    tex,
    maskTex,
    uniforms: {
      tex: g.getUniformLocation(prog, 'tex'),
      maskTex: g.getUniformLocation(prog, 'maskTex'),
      res: g.getUniformLocation(prog, 'res'),
      c: g.getUniformLocation(prog, 'c'),
      b: g.getUniformLocation(prog, 'b'),
      r: g.getUniformLocation(prog, 'r'),
      ang: g.getUniformLocation(prog, 'ang'),
      bend: g.getUniformLocation(prog, 'bend'),
      fringe: g.getUniformLocation(prog, 'fringe'),
      dark: g.getUniformLocation(prog, 'dark'),
      validUv: g.getUniformLocation(prog, 'validUv'),
    },
  }
}

function paintCheckerboard(ctx, width, height) {
  const cell = 7
  ctx.fillStyle = '#20202a'
  ctx.fillRect(0, 0, width, height)
  ctx.fillStyle = 'rgba(255, 255, 255, 0.1)'
  for (let y = 0; y < height; y += cell) {
    for (let x = ((y / cell) % 2) * cell; x < width; x += cell * 2) {
      ctx.fillRect(x, y, cell, cell)
    }
  }
}

/**
 * Resolves the actual drawable source and natural dimensions for an IMG, VIDEO, or live scene CANVAS.
 * For VIDEO elements whose video stream is not yet decoded (videoWidth === 0), falls back to the
 * decoded poster image so every gallery video card works under the magnifying glass.
 */
function resolveDrawableSource(el) {
  if (!el) return null
  if (el.tagName === 'CANVAS') {
    if (el.width > 0 && el.height > 0) {
      return { source: el, width: el.width, height: el.height }
    }
    return null
  }
  if (el.tagName === 'VIDEO') {
    if (el.videoWidth > 0 && el.videoHeight > 0 && el.readyState >= 2) {
      return { source: el, width: el.videoWidth, height: el.videoHeight }
    }
    const posterUrl = el.poster || el.getAttribute('poster') || ''
    const posterImg = getCachedPosterImage(posterUrl)
    if (posterImg) {
      return { source: posterImg, width: posterImg.naturalWidth, height: posterImg.naturalHeight }
    }
    return null
  }
  if (el.tagName === 'IMG') {
    if (el.naturalWidth > 0 && el.naturalHeight > 0) {
      return { source: el, width: el.naturalWidth, height: el.naturalHeight }
    }
    return null
  }
  return null
}

function isUsableWallpaperMedia(el) {
  if (!el || !el.isConnected) return false
  const isSceneFrame = el.matches?.(SCENE_FRAME_SELECTOR)
  if (!isSceneFrame && el.tagName !== 'IMG' && el.tagName !== 'VIDEO') return false
  if (!isSceneFrame && el.getAttribute('aria-hidden') === 'true') return false
  if (el.dataset?.lensIgnore === 'true') return false
  if (!el.closest?.(MEDIA_CONTAINER_SELECTOR)) return false
  const rect = el.getBoundingClientRect()
  if (rect.width < 44 || rect.height < 44) return false
  const style = getComputedStyle(el)
  if (style.display === 'none' || style.visibility === 'hidden') return false
  if (isSceneFrame && Number.parseFloat(style.opacity) < 0.05) return false
  if (resolveDrawableSource(el)) return true
  if (el.tagName === 'VIDEO') {
    const posterUrl = el.poster || el.getAttribute('poster') || ''
    if (posterUrl) {
      getCachedPosterImage(posterUrl)
      return true
    }
  }
  return false
}

function computeWallpaperClipWindow(el) {
  if (!el || !el.isConnected) return null
  const drawable = resolveDrawableSource(el)
  const elemRect = el.getBoundingClientRect()
  const style = getComputedStyle(el)
  const objectFit = style.objectFit || 'contain'
  const mediaW = drawable?.width || elemRect.width
  const mediaH = drawable?.height || elemRect.height
  if (mediaW <= 0 || mediaH <= 0) return null
  const rendered = computeRenderedContentRect(elemRect, mediaW, mediaH, objectFit)
  if (!rendered) return null

  let clip = intersectRects(rendered, {
    left: elemRect.left,
    top: elemRect.top,
    width: elemRect.width,
    height: elemRect.height,
  })
  if (!clip) return null

  let borderRadius = style.borderRadius && style.borderRadius !== '0px' ? style.borderRadius : ''
  let node = el.parentElement
  let depth = 0
  while (node && node !== document.body && depth < 12) {
    const cs = getComputedStyle(node)
    const clipsOverflow =
      cs.overflow === 'hidden' ||
      cs.overflow === 'clip' ||
      cs.overflow === 'auto' ||
      cs.overflow === 'scroll' ||
      cs.overflowX === 'hidden' ||
      cs.overflowX === 'clip' ||
      cs.overflowY === 'hidden' ||
      cs.overflowY === 'clip'
    if (clipsOverflow) {
      const nr = node.getBoundingClientRect()
      const nextClip = intersectRects(clip, {
        left: nr.left,
        top: nr.top,
        width: nr.width,
        height: nr.height,
      })
      if (!nextClip) return null
      if (
        !borderRadius &&
        cs.borderRadius &&
        cs.borderRadius !== '0px' &&
        Math.abs(nr.width - nextClip.width) < 6 &&
        Math.abs(nr.height - nextClip.height) < 6
      ) {
        borderRadius = cs.borderRadius
      }
      clip = nextClip
    }
    node = node.parentElement
    depth += 1
  }

  return {
    ...clip,
    borderRadius: borderRadius || '0px',
  }
}

function resolveCompareFrameMedia(compareFrame, clientX) {
  const imgs = Array.from(compareFrame.querySelectorAll('img')).filter(isUsableWallpaperMedia)
  if (imgs.length < 2) return imgs[0] || null
  const afterImg = imgs[0]
  const beforeImg = imgs[1]
  const rect = compareFrame.getBoundingClientRect()

  const rawSplit = compareFrame.dataset?.compareSplit
  if (rawSplit !== undefined && rect.width > 0) {
    const frac = Number.parseFloat(rawSplit)
    if (Number.isFinite(frac)) {
      const splitX = rect.left + rect.width * clamp(frac, 0, 1)
      return clientX <= splitX ? beforeImg : afterImg
    }
  }
  return afterImg
}

function findUsableSceneFrame(container) {
  const frame = container?.querySelector(SCENE_FRAME_SELECTOR)
  return isUsableWallpaperMedia(frame) ? frame : null
}

function pickPrimaryMediaInContainer(container, probeX) {
  if (!container || !container.isConnected) return null
  const liveFrame = findUsableSceneFrame(container)
  if (liveFrame) return liveFrame
  if (container.classList?.contains('wp-compare-frame')) {
    const chosen = resolveCompareFrameMedia(container, probeX)
    if (chosen) return chosen
  }
  const candidates = container.querySelectorAll('video, img')
  for (const el of candidates) {
    if (isUsableWallpaperMedia(el)) return el
  }
  return null
}

function findLensMediaAt(clientX, clientY) {
  const stack = document.elementsFromPoint(clientX, clientY)
  const visitedContainers = new Set()

  for (const node of stack) {
    if (!(node instanceof Element)) continue
    if (node.closest?.('.wp-lens-roam-stage')) continue
    if (node.closest?.('[data-lens-ignore="true"]')) return null

    const container =
      node.closest?.('.wp-compare-frame, .media-surface, [data-lens-surface], .fusion-card') || null
    if (container && !visitedContainers.has(container)) {
      visitedContainers.add(container)
      const found = pickPrimaryMediaInContainer(container, clientX)
      if (found) {
        const clip = computeWallpaperClipWindow(found)
        if (clip && pointInRect(clientX, clientY, clip)) {
          return {
            element: found,
            container,
            clip,
            isGalleryCard: Boolean(found.closest?.('.fusion-card')),
            checkerBackdrop: Boolean(found.closest?.('[data-lens-checker="true"]')),
          }
        }
      }
    }
  }
  return null
}

/**
 * Collects all visible wallpaper targets in the same presentation layer (either the active
 * modal/dialog surface OR the gallery cards) that intersect the roaming bubble box.
 */
function collectIntersectingTargets(session, bubbleRect) {
  const results = []
  const seenElements = new Set()

  let scopeRoot = document
  if (session.modalRoot && session.modalRoot.isConnected) {
    scopeRoot = session.modalRoot
  }

  const containers = scopeRoot.querySelectorAll(
    session.isGalleryCard
      ? '.fusion-card .media-surface'
      : '.wp-compare-frame, .media-surface, [data-lens-surface]',
  )

  for (const container of containers) {
    if (session.isGalleryCard && !container.closest?.('.fusion-card')) continue
    const cr = container.getBoundingClientRect()
    if (cr.width < 44 || cr.height < 44) continue
    if (
      cr.right <= bubbleRect.left ||
      cr.left >= bubbleRect.left + bubbleRect.width ||
      cr.bottom <= bubbleRect.top ||
      cr.top >= bubbleRect.top + bubbleRect.height
    ) {
      continue
    }

    if (container.classList?.contains('wp-compare-frame')) {
      const imgs = Array.from(container.querySelectorAll('img')).filter(isUsableWallpaperMedia)
      if (imgs.length >= 2) {
        const afterImg = imgs[0]
        const beforeImg = imgs[1]
        const clip = computeWallpaperClipWindow(afterImg)
        if (clip && intersectRects(clip, bubbleRect)) {
          const rawSplit = container.dataset?.compareSplit
          const frac = rawSplit !== undefined ? clamp(Number.parseFloat(rawSplit) || 0.5, 0, 1) : 0.5
          const splitX = clip.left + clip.width * frac
          const leftClip = intersectRects(clip, {
            left: clip.left,
            top: clip.top,
            width: Math.max(0, splitX - clip.left),
            height: clip.height,
          })
          const rightClip = intersectRects(clip, {
            left: splitX,
            top: clip.top,
            width: Math.max(0, clip.left + clip.width - splitX),
            height: clip.height,
          })
          if (leftClip && intersectRects(leftClip, bubbleRect)) {
            results.push({
              element: beforeImg,
              clip: { ...leftClip, borderRadius: clip.borderRadius },
              maskClip: clip,
              checkerBackdrop: Boolean(container.closest?.('[data-lens-checker="true"]')),
            })
          }
          if (rightClip && intersectRects(rightClip, bubbleRect)) {
            results.push({
              element: afterImg,
              clip: { ...rightClip, borderRadius: clip.borderRadius },
              maskClip: clip,
              checkerBackdrop: Boolean(container.closest?.('[data-lens-checker="true"]')),
            })
          }
          continue
        }
      }
    }

    const media = pickPrimaryMediaInContainer(container, session.cx)
    if (!media || seenElements.has(media)) continue
    seenElements.add(media)
    const clip = computeWallpaperClipWindow(media)
    if (!clip || !intersectRects(clip, bubbleRect)) continue
    results.push({
      element: media,
      clip,
      maskClip: clip,
      checkerBackdrop: Boolean(media.closest?.('[data-lens-checker="true"]')),
    })
  }

  return results
}

function drawTargetIntoStage(sctx, target, bubbleLeft, bubbleTop, boxSize, sampleX, sampleY, zoom, clipToOwnRect) {
  const drawable = resolveDrawableSource(target.element)
  if (!drawable) return null
  const elemRect = target.element.getBoundingClientRect()
  const objectFit = getComputedStyle(target.element).objectFit || 'contain'
  const plan = computeLensDrawPlan({
    mediaWidth: drawable.width,
    mediaHeight: drawable.height,
    elemRect,
    objectFit,
    pointerX: sampleX,
    pointerY: sampleY,
    lensSize: boxSize,
    zoomFactor: zoom,
  })
  if (!plan) return null

  sctx.save()
  if (clipToOwnRect) {
    const c = target.clip
    traceRoundedRect(
      sctx,
      c.left - bubbleLeft,
      c.top - bubbleTop,
      c.width,
      c.height,
      parseRadiusPx(c.borderRadius),
    )
    sctx.clip()
  }
  if (target.checkerBackdrop) {
    paintCheckerboard(sctx, boxSize, boxSize)
  }
  try {
    sctx.drawImage(
      drawable.source,
      plan.sx,
      plan.sy,
      plan.sw,
      plan.sh,
      plan.dx,
      plan.dy,
      plan.dw,
      plan.dh,
    )
  } catch {
    // Transient unloaded video/canvas frame; next RAF retries cleanly.
  }
  sctx.restore()
  return plan
}

/**
 * Global roaming Bencho LiquidGlass magnifying lens.
 * - Roams continuously across the entire app window while right-click is held (zero respawning,
 *   zero snapping across cards) and reveals strictly inside visible wallpaper card silhouettes.
 * - Works uniformly on images, videos (with poster fallback if unbuffered), live 2D scenes,
 *   compare sliders, and both Magnet & HoloCard modes (flattening HoloCard tilt while active).
 */
export default function WallpaperLensOverlay() {
  const reduceMotion = Boolean(useReducedMotion())
  const reduceMotionRef = useRef(reduceMotion)
  reduceMotionRef.current = reduceMotion

  const [lensView, setLensView] = useState(null) // { size, initialX, initialY } | null
  const [zoomPill, setZoomPill] = useState({ value: LENS_DEFAULTS.defaultZoom, visible: false })
  const [webglFailed, setWebglFailed] = useState(false)

  const stageRef = useRef(null)
  const canvasRef = useRef(null)
  const zoomPillRef = useRef(null)
  const glPipeRef = useRef(null)
  const glCanvasRef = useRef(null)
  const stageCanvasRef = useRef(null)
  const maskCanvasRef = useRef(null)
  const sessionRef = useRef(null)
  const rafRef = useRef(0)
  const zoomPillTimerRef = useRef(0)
  const suppressContextUntilRef = useRef(0)

  useEffect(() => {
    const stopLoop = () => {
      if (rafRef.current) {
        globalThis.cancelAnimationFrame(rafRef.current)
        rafRef.current = 0
      }
    }

    const releaseGl = () => {
      const pipe = glPipeRef.current
      if (pipe) {
        try {
          pipe.g.deleteTexture(pipe.tex)
          pipe.g.deleteTexture(pipe.maskTex)
          pipe.g.deleteBuffer(pipe.buf)
          pipe.g.deleteProgram(pipe.prog)
        } catch {
          // ignore
        }
      }
      glPipeRef.current = null
      glCanvasRef.current = null
    }

    const notifyLensActive = active => {
      if (active) {
        document.documentElement.dataset.wpLensActive = '1'
      } else {
        delete document.documentElement.dataset.wpLensActive
      }
      globalThis.dispatchEvent(new CustomEvent(LENS_CHANGE_EVENT, { detail: { active } }))
    }

    const renderFrame = now => {
      rafRef.current = 0
      const s = sessionRef.current
      if (!s || !s.active) return

      const dt60 = s.lastNow ? clamp((now - s.lastNow) / 16.67, 0, 2.5) : 1
      s.lastNow = now

      // Continuous global spring chase across the entire window (never resets across cards!)
      if (reduceMotionRef.current) {
        s.cx = s.x
        s.cy = s.y
        s.vx = 0
        s.vy = 0
        s.pulse = 1
        s.pulseVel = 0
      } else {
        const k = 0.28
        const d = Math.pow(0.62, dt60)
        s.vx = (s.vx + (s.x - s.cx) * k * dt60) * d
        s.vy = (s.vy + (s.y - s.cy) * k * dt60) * d
        s.cx += s.vx * dt60
        s.cy += s.vy * dt60

        s.pulseVel = (s.pulseVel + (1 - s.pulse) * 0.28 * dt60) * Math.pow(0.62, dt60)
        s.pulse = clamp(s.pulse + s.pulseVel * dt60, 0.88, 1.14)
      }

      const sp = Math.hypot(s.vx, s.vy)
      const stretch = reduceMotionRef.current ? 0 : Math.min(0.16, sp * 0.013)
      if (sp > 0.2) {
        s.lastAng = Math.atan2(s.vy, s.vx)
      }

      const pad = s.webglMode ? BUBBLE_PAD : 0
      const boxSize = s.lensSize + pad * 2
      const half = boxSize * 0.5
      const bubbleLeft = s.cx - half
      const bubbleTop = s.cy - half

      const stageEl = stageRef.current
      if (stageEl) {
        stageEl.style.transform = `translate3d(${bubbleLeft.toFixed(1)}px, ${bubbleTop.toFixed(1)}px, 0)`
      }

      const bubbleRect = { left: bubbleLeft, top: bubbleTop, width: boxSize, height: boxSize }
      const targets = collectIntersectingTargets(s, bubbleRect)
      const hasTargets = targets.length > 0

      if (zoomPillRef.current) {
        const pillX = s.cx
        const pillY = s.cy + s.lensSize * 0.36
        const pillInsideCard = targets.some(t => pointInRect(pillX, pillY, t.maskClip))
        zoomPillRef.current.style.visibility = pillInsideCard ? 'visible' : 'hidden'
      }

      const canvas = canvasRef.current
      if (canvas) {
        const dpr = Math.min(globalThis.devicePixelRatio || 1, 2)
        const targetPx = Math.round(boxSize * dpr)
        if (canvas.width !== targetPx || canvas.height !== targetPx) {
          canvas.width = targetPx
          canvas.height = targetPx
        }

        if (s.webglMode && glCanvasRef.current !== canvas) {
          releaseGl()
          const pipe = initWebGlPipeline(canvas)
          if (pipe) {
            glPipeRef.current = pipe
            glCanvasRef.current = canvas
          } else {
            s.webglMode = false
            setWebglFailed(true)
          }
        }

        if (!hasTargets) {
          if (s.webglMode && glPipeRef.current) {
            const { g } = glPipeRef.current
            g.viewport(0, 0, targetPx, targetPx)
            g.clearColor(0, 0, 0, 0)
            g.clear(g.COLOR_BUFFER_BIT)
          } else if (!s.webglMode) {
            const ctx = canvas.getContext('2d')
            ctx?.clearRect(0, 0, targetPx, targetPx)
          }
          rafRef.current = globalThis.requestAnimationFrame(renderFrame)
          return
        }

        // Ensure offscreen stage & rounded-card mask canvases exist at matching pixel size
        let stage = stageCanvasRef.current
        if (!stage) {
          stage = document.createElement('canvas')
          stageCanvasRef.current = stage
        }
        if (stage.width !== targetPx || stage.height !== targetPx) {
          stage.width = targetPx
          stage.height = targetPx
        }

        let mask = maskCanvasRef.current
        if (!mask) {
          mask = document.createElement('canvas')
          maskCanvasRef.current = mask
        }
        if (mask.width !== targetPx || mask.height !== targetPx) {
          mask.width = targetPx
          mask.height = targetPx
        }

        const mctx = mask.getContext('2d')
        const sctx = stage.getContext('2d')
        if (mctx && sctx) {
          // 1. Paint exact anti-aliased rounded-rectangle mask of intersecting card(s)
          mctx.setTransform(dpr, 0, 0, dpr, 0, 0)
          mctx.clearRect(0, 0, boxSize, boxSize)
          mctx.fillStyle = '#ffffff'
          for (const t of targets) {
            const mc = t.maskClip
            traceRoundedRect(
              mctx,
              mc.left - bubbleLeft,
              mc.top - bubbleTop,
              mc.width,
              mc.height,
              parseRadiusPx(mc.borderRadius),
            )
            mctx.fill()
          }

          // 2. Paint magnified artwork for every intersecting target into stageCanvas
          sctx.setTransform(dpr, 0, 0, dpr, 0, 0)
          sctx.clearRect(0, 0, boxSize, boxSize)
          sctx.imageSmoothingEnabled = true
          sctx.imageSmoothingQuality = 'high'

          const multiTarget = targets.length > 1
          let singlePlan = null
          let anyChecker = false
          for (const t of targets) {
            if (t.checkerBackdrop) anyChecker = true
            const plan = drawTargetIntoStage(
              sctx,
              t,
              bubbleLeft,
              bubbleTop,
              boxSize,
              s.cx,
              s.cy,
              s.zoom,
              multiTarget,
            )
            if (!multiTarget && plan) singlePlan = plan
          }

          if (s.webglMode && glPipeRef.current) {
            const { g, prog, tex, maskTex, uniforms } = glPipeRef.current
            const eps = 1.5 / Math.max(1, boxSize)
            let minU = 0.002
            let minV = 0.002
            let maxU = 0.998
            let maxV = 0.998
            if (!multiTarget && !anyChecker && singlePlan) {
              minU = clamp(singlePlan.dx / boxSize + eps, 0.002, 0.49)
              minV = clamp(singlePlan.dy / boxSize + eps, 0.002, 0.49)
              maxU = clamp((singlePlan.dx + singlePlan.dw) / boxSize - eps, Math.max(minU, 0.51), 0.998)
              maxV = clamp((singlePlan.dy + singlePlan.dh) / boxSize - eps, Math.max(minV, 0.51), 0.998)
            }

            g.viewport(0, 0, targetPx, targetPx)
            g.clearColor(0, 0, 0, 0)
            g.clear(g.COLOR_BUFFER_BIT)
            g.useProgram(prog)

            g.activeTexture(g.TEXTURE0)
            g.bindTexture(g.TEXTURE_2D, tex)
            g.pixelStorei(g.UNPACK_PREMULTIPLY_ALPHA_WEBGL, true)
            g.texImage2D(g.TEXTURE_2D, 0, g.RGBA, g.RGBA, g.UNSIGNED_BYTE, stage)
            g.uniform1i(uniforms.tex, 0)

            g.activeTexture(g.TEXTURE1)
            g.bindTexture(g.TEXTURE_2D, maskTex)
            g.pixelStorei(g.UNPACK_PREMULTIPLY_ALPHA_WEBGL, false)
            g.texImage2D(g.TEXTURE_2D, 0, g.RGBA, g.RGBA, g.UNSIGNED_BYTE, mask)
            g.uniform1i(uniforms.maskTex, 1)

            const rad = (s.lensSize / 2) * s.pulse
            const rx = rad * (1 + stretch)
            const ry = rad / (1 + stretch)
            const isDarkTheme =
              document.documentElement.dataset.theme === 'wallpaper-vault-dark' ||
              document.documentElement.dataset.theme === 'dark' ||
              document.documentElement.classList.contains('dark')

            g.uniform2f(uniforms.res, targetPx, targetPx)
            g.uniform2f(uniforms.c, targetPx * 0.5, targetPx * 0.5)
            g.uniform2f(uniforms.b, rx * dpr, ry * dpr)
            g.uniform1f(uniforms.r, Math.min(rx, ry) * dpr)
            g.uniform1f(uniforms.ang, s.lastAng)
            g.uniform1f(uniforms.bend, 0.58)
            g.uniform1f(uniforms.fringe, 0.22)
            g.uniform1f(uniforms.dark, isDarkTheme ? 1 : 0)
            g.uniform4f(uniforms.validUv, minU, minV, maxU, maxV)
            g.drawArrays(g.TRIANGLE_STRIP, 0, 4)
          } else if (!s.webglMode) {
            const ctx = canvas.getContext('2d')
            if (ctx) {
              ctx.setTransform(1, 0, 0, 1, 0, 0)
              ctx.clearRect(0, 0, targetPx, targetPx)
              ctx.save()
              ctx.beginPath()
              ctx.arc(targetPx * 0.5, targetPx * 0.5, (s.lensSize * 0.5) * dpr, 0, Math.PI * 2)
              ctx.clip()
              ctx.drawImage(stage, 0, 0)
              ctx.globalCompositeOperation = 'destination-in'
              ctx.drawImage(mask, 0, 0)
              ctx.restore()
            }
          }
        }
      }

      rafRef.current = globalThis.requestAnimationFrame(renderFrame)
    }

    const activateLens = s => {
      if (!s || s.active) return
      let clip = computeWallpaperClipWindow(s.element)
      if (!clip || !pointInRect(s.x, s.y, clip)) {
        const movedHit = findLensMediaAt(s.x, s.y)
        if (!movedHit) return
        s.element = movedHit.element
        s.isGalleryCard = movedHit.isGalleryCard
        s.modalRoot = movedHit.element.closest?.('[role="dialog"], .modal-box') || null
        clip = movedHit.clip
      }

      s.active = true
      s.cx = s.x
      s.cy = s.y
      s.vx = 0
      s.vy = 0
      s.lastNow = performance.now()
      s.pulse = reduceMotionRef.current ? 1 : 0.86
      s.pulseVel = reduceMotionRef.current ? 0 : 0.14
      s.lensSize = computeLensDiameter(clip, s.isGalleryCard)
      notifyLensActive(true)
      globalThis.clearTimeout(s.holdTimer)
      suppressContextUntilRef.current = performance.now() + 900
      setWebglFailed(false)
      setZoomPill({ value: s.zoom, visible: false })
      setLensView({
        size: s.lensSize,
        initialX: s.x,
        initialY: s.y,
      })
      stopLoop()
      rafRef.current = globalThis.requestAnimationFrame(renderFrame)
    }

    const endSession = () => {
      const s = sessionRef.current
      if (!s) return
      globalThis.clearTimeout(s.holdTimer)
      globalThis.clearTimeout(zoomPillTimerRef.current)
      if (s.active) {
        suppressContextUntilRef.current = performance.now() + 500
      }
      sessionRef.current = null
      notifyLensActive(false)
      stopLoop()
      releaseGl()
      setLensView(null)
    }

    const onPointerDown = event => {
      if (event.button !== 2) {
        if (sessionRef.current?.active) endSession()
        return
      }

      const hit = findLensMediaAt(event.clientX, event.clientY)
      if (!hit) return

      endSession()
      const session = {
        pointerId: event.pointerId,
        element: hit.element,
        isGalleryCard: hit.isGalleryCard,
        modalRoot: hit.element.closest?.('[role="dialog"], .modal-box') || null,
        startX: event.clientX,
        startY: event.clientY,
        x: event.clientX,
        y: event.clientY,
        cx: event.clientX,
        cy: event.clientY,
        vx: 0,
        vy: 0,
        lastAng: 0,
        lastNow: 0,
        pulse: 1,
        pulseVel: 0,
        webglMode: true,
        zoom: hit.isGalleryCard ? LENS_DEFAULTS.galleryDefaultZoom : LENS_DEFAULTS.defaultZoom,
        lensSize: computeLensDiameter(hit.clip, hit.isGalleryCard),
        active: false,
        holdTimer: 0,
      }
      sessionRef.current = session

      if (hit.isGalleryCard) {
        session.holdTimer = globalThis.setTimeout(() => {
          if (sessionRef.current === session && !session.active) {
            activateLens(session)
          }
        }, LENS_DEFAULTS.galleryHoldMs)
      } else {
        activateLens(session)
      }
    }

    const onPointerMove = event => {
      const s = sessionRef.current
      if (!s || event.pointerId !== s.pointerId) return
      s.x = event.clientX
      s.y = event.clientY
      if (!s.active && s.isGalleryCard) {
        if (Math.hypot(s.x - s.startX, s.y - s.startY) >= LENS_DEFAULTS.galleryMoveSlopPx) {
          activateLens(s)
        }
      }
    }

    const onPointerUp = event => {
      const s = sessionRef.current
      if (!s) return
      if (event.pointerId !== undefined && event.pointerId !== s.pointerId) return
      endSession()
    }

    const onContextMenuCapture = event => {
      const s = sessionRef.current
      if (s?.active || (s && !s.isGalleryCard) || performance.now() < suppressContextUntilRef.current) {
        event.preventDefault()
        event.stopPropagation()
      }
    }

    const onWheel = event => {
      const s = sessionRef.current
      if (!s) return
      if (!s.active) {
        if ((event.buttons & 2) !== 0) {
          activateLens(s)
        } else {
          return
        }
      }
      if (!s.active) return
      event.preventDefault()
      event.stopPropagation()
      event.stopImmediatePropagation?.()
      const delta = event.deltaY < 0 ? LENS_DEFAULTS.zoomStep : -LENS_DEFAULTS.zoomStep
      const nextZoom = clampLensZoom(Math.round((s.zoom + delta) * 100) / 100)
      if (nextZoom !== s.zoom) {
        s.zoom = nextZoom
        s.pulseVel += delta > 0 ? 0.055 : -0.045
        setZoomPill({ value: nextZoom, visible: true })
        globalThis.clearTimeout(zoomPillTimerRef.current)
        zoomPillTimerRef.current = globalThis.setTimeout(() => {
          setZoomPill(prev => ({ ...prev, visible: false }))
        }, 900)
      }
    }

    const onKeyDown = event => {
      if (event.key === 'Escape' && sessionRef.current) {
        endSession()
      }
    }

    globalThis.addEventListener('pointerdown', onPointerDown, true)
    globalThis.addEventListener('pointermove', onPointerMove, true)
    globalThis.addEventListener('pointerup', onPointerUp, true)
    globalThis.addEventListener('pointercancel', onPointerUp, true)
    globalThis.addEventListener('contextmenu', onContextMenuCapture, true)
    globalThis.addEventListener('wheel', onWheel, { passive: false, capture: true })
    globalThis.addEventListener('blur', endSession)
    globalThis.addEventListener('keydown', onKeyDown)

    return () => {
      endSession()
      notifyLensActive(false)
      globalThis.removeEventListener('pointerdown', onPointerDown, true)
      globalThis.removeEventListener('pointermove', onPointerMove, true)
      globalThis.removeEventListener('pointerup', onPointerUp, true)
      globalThis.removeEventListener('pointercancel', onPointerUp, true)
      globalThis.removeEventListener('contextmenu', onContextMenuCapture, true)
      globalThis.removeEventListener('wheel', onWheel, { capture: true })
      globalThis.removeEventListener('blur', endSession)
      globalThis.removeEventListener('keydown', onKeyDown)
    }
  }, [])

  const pad = webglFailed ? 0 : BUBBLE_PAD
  const boxSize = lensView ? lensView.size + pad * 2 : 0
  const half = boxSize * 0.5
  const initX = (sessionRef.current?.cx ?? lensView?.initialX ?? 0) - half
  const initY = (sessionRef.current?.cy ?? lensView?.initialY ?? 0) - half

  return createPortal(
    <AnimatePresence>
      {lensView ? (
        <div
          key="wp-lens-roam-stage"
          ref={stageRef}
          className="wp-lens-roam-stage"
          data-lens-active="true"
          aria-hidden="true"
          style={{
            width: `${boxSize}px`,
            height: `${boxSize}px`,
            transform: `translate3d(${initX.toFixed(1)}px, ${initY.toFixed(1)}px, 0)`,
          }}
        >
          <motion.div
            className={webglFailed ? 'wp-lens-ring' : 'wp-lens-bubble-stage'}
            initial={reduceMotion ? { opacity: 0 } : { opacity: 0, scale: 0.55 }}
            animate={reduceMotion ? { opacity: 1 } : { opacity: 1, scale: 1 }}
            exit={reduceMotion ? { opacity: 0 } : { opacity: 0, scale: 0.72 }}
            transition={
              reduceMotion
                ? { duration: 0.1 }
                : { type: 'spring', stiffness: 420, damping: 24, mass: 0.75 }
            }
          >
            <canvas ref={canvasRef} className="wp-lens-canvas" />
            {webglFailed ? <div className="wp-lens-gloss" /> : null}
            <span
              ref={zoomPillRef}
              className="wp-lens-zoom-pill"
              style={{
                bottom: `${pad + 10}px`,
                opacity: zoomPill.visible ? 1 : 0,
              }}
            >
              {zoomPill.value.toFixed(1)}×
            </span>
          </motion.div>
        </div>
      ) : null}
    </AnimatePresence>,
    document.body,
  )
}
