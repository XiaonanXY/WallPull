import { useEffect, useRef, useState } from 'react'
import { createPortal } from 'react-dom'
import { AnimatePresence, motion, useReducedMotion } from 'motion/react'
import { clamp, corsMode } from '../appConfig.js'
import useEscapeLayer from '../hooks/useEscapeLayer.js'
import {
  LENS_DEFAULTS,
  clampLensZoom,
  computeLensDiameter,
  computeLensDrawPlan,
  computeRenderedContentRect,
  intersectRects,
  pointInRect,
} from '../utils/lensMath.js'

const MEDIA_CONTAINER_SELECTOR = '[data-lens-surface], .media-surface, .wp-compare-frame, [data-lens-media="true"]'
const SCENE_FRAME_SELECTOR = 'canvas.scene-live-frame'
const BUBBLE_PAD = 34
const LENS_CHANGE_EVENT = 'wp-lens-active-change'

const posterImageCache = new Map()

function getCachedPosterImage(url, onLoad) {
  if (!url) return null
  let entry = posterImageCache.get(url)
  if (!entry) {
    const img = new Image()
    const cm = corsMode(url)
    if (cm) img.crossOrigin = cm
    img.decoding = 'async'
    entry = { img, loaded: false }
    img.onload = () => { entry.loaded = true; onLoad?.() }
    img.onerror = () => { posterImageCache.delete(url) }
    img.src = url
    if (img.complete && img.naturalWidth > 0) entry.loaded = true
    if (posterImageCache.size > 64) posterImageCache.delete(posterImageCache.keys().next().value)
    posterImageCache.set(url, entry)
  }
  return entry.loaded && entry.img.naturalWidth > 0 ? entry.img : null
}

const VERT_SRC = `attribute vec2 pos; varying vec2 vUv;
void main(){ vUv = vec2(pos.x*0.5+0.5, 0.5-pos.y*0.5); gl_Position = vec4(pos,0.0,1.0); }`

const FRAG_SRC = `precision highp float;
uniform sampler2D tex, maskTex; uniform vec2 res, c, b;
uniform float r, ang, bend, fringe, dark; uniform vec4 validUv; varying vec2 vUv;
vec2 rot(vec2 v, float a){ float cs=cos(a), sn=sin(a); return vec2(v.x*cs-v.y*sn, v.x*sn+v.y*cs); }
float sdf(vec2 p){ vec2 q = abs(rot(p-c,-ang)) - b + vec2(r); return length(max(q,0.0)) + min(max(q.x,q.y),0.0) - r; }
vec4 readTex(vec2 p){ return texture2D(tex, clamp(p/res, validUv.xy, validUv.zw)); }
void main(){
  float cm = texture2D(maskTex, vUv).a;
  if (cm <= 0.002) { gl_FragColor = vec4(0.0); return; }
  vec2 p = vUv * res;
  float d = sdf(p), ds = sdf(p - vec2(0.0, 8.0));
  vec4 outCol = vec4(0.0, 0.0, 0.0, (1.0 - smoothstep(-4.0, 18.0, ds)) * mix(0.12, 0.34, dark));
  if (d < 1.2) {
    float e = 1.5;
    vec2 n = normalize(vec2(sdf(p+vec2(e,0.0))-sdf(p-vec2(e,0.0)), sdf(p+vec2(0.0,e))-sdf(p-vec2(0.0,e))) + 1e-5);
    float minB = min(b.x, b.y), bevel = min(minB, max(18.0, minB*0.34));
    float edge = pow(1.0 - clamp(-d/bevel, 0.0, 1.0), 2.35);
    vec2 off = n * edge * bevel * 0.86 * bend, q = p + off;
    vec4 mid = readTex(q);
    vec4 gR = readTex(q + off * fringe);
    vec4 gB = readTex(q - off * fringe);
    float safeA = max(mid.a, 0.004);
    vec3 midRgb = mid.rgb / safeA;
    float rCh = gR.a > 0.02 ? gR.r / gR.a : midRgb.r;
    float bCh = gB.a > 0.02 ? gB.b / gB.a : midRgb.b;
    vec4 g = vec4(rCh, midRgb.g, bCh, 1.0);
    vec2 L = normalize(vec2(-0.55, -0.85));
    float rim = smoothstep(0.0, 1.6, -d) * (1.0 - smoothstep(1.6, 4.6, -d));
    float light = rim*(0.2 + 0.78*max(dot(n,L),0.0)) + rim*max(dot(n,-L),0.0)*0.24 + edge*mix(0.045,0.08,dark);
    g.rgb = clamp(g.rgb * mix(1.025, 1.07, dark) + vec3(light), 0.0, 1.0);
    float glassAlpha = (1.0 - smoothstep(-0.7, 0.7, d)) * smoothstep(0.02, 0.25, mid.a);
    outCol = mix(outCol, g, glassAlpha);
  }
  gl_FragColor = vec4(outCol.rgb * cm, outCol.a * cm);
}`

function parseRadiusPx(radiusStr) {
  if (!radiusStr || radiusStr === '0px') return 0
  const m = String(radiusStr).match(/([\d.]+)/)
  return m ? Math.max(0, Number.parseFloat(m[1]) || 0) : 0
}

function traceRoundedRect(ctx, x, y, w, h, radius) {
  const r = Math.min(Math.max(0, radius), w * 0.5, h * 0.5)
  ctx.beginPath()
  if (r <= 0.1) { ctx.rect(x, y, w, h); return }
  ctx.moveTo(x + r, y)
  ctx.arcTo(x + w, y, x + w, y + h, r)
  ctx.arcTo(x + w, y + h, x, y + h, r)
  ctx.arcTo(x, y + h, x, y, r)
  ctx.arcTo(x, y, x + w, y, r)
  ctx.closePath()
}

function initWebGlPipeline(canvas) {
  const g = canvas.getContext('webgl', { antialias: true, premultipliedAlpha: true, alpha: true })
  if (!g) return null
  const compile = (type, src) => {
    const sh = g.createShader(type)
    if (!sh) return null
    g.shaderSource(sh, src); g.compileShader(sh)
    if (!g.getShaderParameter(sh, g.COMPILE_STATUS)) { g.deleteShader(sh); return null }
    return sh
  }
  const vs = compile(g.VERTEX_SHADER, VERT_SRC), fs = compile(g.FRAGMENT_SHADER, FRAG_SRC)
  if (!vs || !fs) return null
  const prog = g.createProgram()
  if (!prog) return null
  g.attachShader(prog, vs); g.attachShader(prog, fs); g.linkProgram(prog)
  g.deleteShader(vs); g.deleteShader(fs)
  if (!g.getProgramParameter(prog, g.LINK_STATUS)) { g.deleteProgram(prog); return null }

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
  const names = ['tex', 'maskTex', 'res', 'c', 'b', 'r', 'ang', 'bend', 'fringe', 'dark', 'validUv']
  return { g, prog, buf, tex: makeTex(), maskTex: makeTex(), uniforms: Object.fromEntries(names.map(n => [n, g.getUniformLocation(prog, n)])) }
}

function paintCheckerboard(ctx, width, height) {
  const cell = 7
  ctx.fillStyle = '#20202a'
  ctx.fillRect(0, 0, width, height)
  ctx.fillStyle = 'rgba(255, 255, 255, 0.1)'
  for (let y = 0; y < height; y += cell) {
    for (let x = ((y / cell) % 2) * cell; x < width; x += cell * 2) ctx.fillRect(x, y, cell, cell)
  }
}

function resolveDrawableSource(el, onPosterLoad) {
  if (!el) return null
  if (el.tagName === 'CANVAS') {
    const w = Number(el.dataset?.sceneWidth) || el.width
    const h = Number(el.dataset?.sceneHeight) || el.height
    if (w <= 0 || h <= 0) return null
    const serial = el.dataset?.sceneSerial
    return { source: el, width: w, height: h, dynamic: true, token: serial ? `c:${serial}` : `c:${performance.now()}` }
  }
  if (el.tagName === 'VIDEO') {
    if (el.videoWidth > 0 && el.videoHeight > 0 && el.readyState >= 2) {
      return { source: el, width: el.videoWidth, height: el.videoHeight, dynamic: !el.paused, token: `v:${el.currentTime.toFixed(3)}` }
    }
    const posterImg = getCachedPosterImage(el.poster || el.getAttribute('poster') || '', onPosterLoad)
    return posterImg ? { source: posterImg, width: posterImg.naturalWidth, height: posterImg.naturalHeight, dynamic: !el.paused, token: 'p' } : null
  }
  if (el.tagName === 'IMG' && el.naturalWidth > 0 && el.naturalHeight > 0) return { source: el, width: el.naturalWidth, height: el.naturalHeight, dynamic: false, token: 'i' }
  return null
}

function isUsableWallpaperMedia(el) {
  if (!el?.isConnected) return false
  const isSceneFrame = el.matches?.(SCENE_FRAME_SELECTOR)
  if (!isSceneFrame && el.tagName !== 'IMG' && el.tagName !== 'VIDEO') return false
  if (!isSceneFrame && el.getAttribute('aria-hidden') === 'true') return false
  if (el.dataset?.lensIgnore === 'true' || !el.closest?.(MEDIA_CONTAINER_SELECTOR)) return false
  const rect = el.getBoundingClientRect()
  if (rect.width < 44 || rect.height < 44) return false
  const style = getComputedStyle(el)
  if (style.display === 'none' || style.visibility === 'hidden') return false
  if (isSceneFrame && Number.parseFloat(style.opacity) < 0.05) return false
  if (resolveDrawableSource(el)) return true
  if (el.tagName === 'VIDEO') {
    const posterUrl = el.poster || el.getAttribute('poster') || ''
    if (posterUrl) { getCachedPosterImage(posterUrl); return true }
  }
  return false
}

function computeWallpaperClipWindow(el) {
  if (!el?.isConnected) return null
  const drawable = resolveDrawableSource(el)
  const elemRect = el.getBoundingClientRect()
  const style = getComputedStyle(el)
  const objectFit = style.objectFit || 'contain'
  const mediaW = drawable?.width || elemRect.width, mediaH = drawable?.height || elemRect.height
  if (mediaW <= 0 || mediaH <= 0) return null
  const rendered = computeRenderedContentRect(elemRect, mediaW, mediaH, objectFit)
  if (!rendered) return null
  let clip = intersectRects(rendered, { left: elemRect.left, top: elemRect.top, width: elemRect.width, height: elemRect.height })
  if (!clip) return null

  let borderRadius = style.borderRadius && style.borderRadius !== '0px' ? style.borderRadius : ''
  let node = el.parentElement
  for (let depth = 0; node && node !== document.body && depth < 12; depth += 1, node = node.parentElement) {
    const cs = getComputedStyle(node)
    if (!['hidden', 'clip', 'auto', 'scroll'].includes(cs.overflow) && !['hidden', 'clip'].includes(cs.overflowX) && !['hidden', 'clip'].includes(cs.overflowY)) continue
    const nr = node.getBoundingClientRect()
    const nextClip = intersectRects(clip, { left: nr.left, top: nr.top, width: nr.width, height: nr.height })
    if (!nextClip) return null
    if (!borderRadius && cs.borderRadius && cs.borderRadius !== '0px' && Math.abs(nr.width - nextClip.width) < 6 && Math.abs(nr.height - nextClip.height) < 6) {
      borderRadius = cs.borderRadius
    }
    clip = nextClip
  }
  return { ...clip, borderRadius: borderRadius || '0px', elemRect, objectFit }
}

function pickPrimaryMediaInContainer(container, probeX) {
  if (!container?.isConnected) return null
  const frame = container.querySelector(SCENE_FRAME_SELECTOR)
  if (isUsableWallpaperMedia(frame)) return frame
  if (container.classList?.contains('wp-compare-frame')) {
    const imgs = Array.from(container.querySelectorAll('img')).filter(isUsableWallpaperMedia)
    if (imgs.length >= 2) {
      const rect = container.getBoundingClientRect()
      const frac = Number.parseFloat(container.dataset?.compareSplit)
      return Number.isFinite(frac) && rect.width > 0 && probeX <= rect.left + rect.width * clamp(frac, 0, 1) ? imgs[1] : imgs[0]
    }
    if (imgs[0]) return imgs[0]
  }
  for (const el of container.querySelectorAll('video, img')) if (isUsableWallpaperMedia(el)) return el
  return null
}

function findLensMediaAt(clientX, clientY) {
  const visited = new Set()
  for (const node of document.elementsFromPoint(clientX, clientY)) {
    if (!(node instanceof Element) || node.closest?.('.wp-lens-roam-stage')) continue
    if (node.closest?.('[data-lens-ignore="true"]')) return null
    const container = node.closest?.('.wp-compare-frame, .media-surface, [data-lens-surface], .fusion-card') || null
    if (!container || visited.has(container)) continue
    visited.add(container)
    const found = pickPrimaryMediaInContainer(container, clientX)
    const clip = found && computeWallpaperClipWindow(found)
    if (clip && pointInRect(clientX, clientY, clip)) {
      return { element: found, container, clip, isGalleryCard: Boolean(found.closest?.('.fusion-card')) }
    }
  }
  return null
}

function buildSessionEntries(session) {
  const entries = [], seen = new Set()
  const scopeRoot = session.modalRoot?.isConnected ? session.modalRoot : document
  const selector = session.isGalleryCard ? '.fusion-card .media-surface' : '.wp-compare-frame, .media-surface, [data-lens-surface]'
  let entryId = 1
  for (const container of scopeRoot.querySelectorAll(selector)) {
    if (session.isGalleryCard && !container.closest?.('.fusion-card')) continue
    const cr = container.getBoundingClientRect()
    if (cr.width < 44 || cr.height < 44) continue
    if (container.classList?.contains('wp-compare-frame')) {
      const imgs = Array.from(container.querySelectorAll('img')).filter(isUsableWallpaperMedia)
      const clip = imgs.length >= 2 && computeWallpaperClipWindow(imgs[0])
      if (clip) {
        entries.push({ id: entryId++, kind: 'compare', container, beforeImg: imgs[1], afterImg: imgs[0], clip, checkerBackdrop: Boolean(container.closest?.('[data-lens-checker="true"]')) })
        continue
      }
    }
    const media = pickPrimaryMediaInContainer(container, session.cx)
    if (!media || seen.has(media)) continue
    seen.add(media)
    const clip = computeWallpaperClipWindow(media)
    if (clip) entries.push({ id: entryId++, kind: 'single', element: media, clip, checkerBackdrop: Boolean(media.closest?.('[data-lens-checker="true"]')) })
  }
  session.cachedEntries = entries
  session.cacheDirty = false
}

function collectIntersectingTargets(session, bubbleRect) {
  if (!session.cachedEntries || session.cacheDirty) buildSessionEntries(session)
  const results = []
  for (const entry of session.cachedEntries) {
    const clip = entry.clip
    if (clip.left + clip.width <= bubbleRect.left || clip.left >= bubbleRect.left + bubbleRect.width || clip.top + clip.height <= bubbleRect.top || clip.top >= bubbleRect.top + bubbleRect.height) continue
    if (entry.kind === 'compare') {
      const rawFrac = Number.parseFloat(entry.container.dataset?.compareSplit)
      const frac = clamp(Number.isFinite(rawFrac) ? rawFrac : 0.5, 0, 1)
      const cr = entry.container.getBoundingClientRect()
      const rawSplitX = cr.width > 0 ? cr.left + cr.width * frac : clip.left + clip.width * frac
      const splitX = clamp(rawSplitX, clip.left, clip.left + clip.width)
      const halves = [
        ['L', entry.beforeImg, intersectRects(clip, { left: clip.left, top: clip.top, width: Math.max(0, splitX - clip.left), height: clip.height })],
        ['R', entry.afterImg, intersectRects(clip, { left: splitX, top: clip.top, width: Math.max(0, clip.left + clip.width - splitX), height: clip.height })],
      ]
      for (const [side, el, subClip] of halves) {
        if (subClip && intersectRects(subClip, bubbleRect)) {
          results.push({ id: `${entry.id}${side}`, element: el, clip: { ...subClip, borderRadius: clip.borderRadius }, maskClip: clip, elemRect: clip.elemRect, objectFit: clip.objectFit, checkerBackdrop: entry.checkerBackdrop })
        }
      }
    } else {
      results.push({ id: String(entry.id), element: entry.element, clip, maskClip: clip, elemRect: clip.elemRect, objectFit: clip.objectFit, checkerBackdrop: entry.checkerBackdrop })
    }
  }
  return results
}

function drawTargetIntoStage(sctx, target, drawable, bubbleLeft, bubbleTop, boxSize, sampleX, sampleY, zoom, clipToOwnRect) {
  if (!drawable) return null
  const plan = computeLensDrawPlan({ mediaWidth: drawable.width, mediaHeight: drawable.height, elemRect: target.elemRect, objectFit: target.objectFit, pointerX: sampleX, pointerY: sampleY, lensSize: boxSize, zoomFactor: zoom })
  if (!plan) return null
  sctx.save()
  if (clipToOwnRect) {
    const c = target.clip
    traceRoundedRect(sctx, c.left - bubbleLeft, c.top - bubbleTop, c.width, c.height, parseRadiusPx(c.borderRadius))
    sctx.clip()
  }
  if (target.checkerBackdrop) paintCheckerboard(sctx, boxSize, boxSize)
  try {
    if (!target.checkerBackdrop && (plan.dx > 0 || plan.dy > 0 || plan.dx + plan.dw < boxSize || plan.dy + plan.dh < boxSize)) {
      const sxL = Math.min(Math.max(0, drawable.width - 1), plan.sx)
      const sxR = Math.min(Math.max(0, drawable.width - 1), plan.sx + plan.sw - 1)
      const syT = Math.min(Math.max(0, drawable.height - 1), plan.sy)
      const syB = Math.min(Math.max(0, drawable.height - 1), plan.sy + plan.sh - 1)
      const topGap = plan.dy > 0, botGap = plan.dy + plan.dh < boxSize
      const leftGap = plan.dx > 0, rightGap = plan.dx + plan.dw < boxSize
      if (topGap && leftGap) sctx.drawImage(drawable.source, sxL, syT, 1, 1, 0, 0, plan.dx + 1, plan.dy + 1)
      if (topGap && rightGap) sctx.drawImage(drawable.source, sxR, syT, 1, 1, plan.dx + plan.dw - 1, 0, boxSize - (plan.dx + plan.dw) + 1, plan.dy + 1)
      if (botGap && leftGap) sctx.drawImage(drawable.source, sxL, syB, 1, 1, 0, plan.dy + plan.dh - 1, plan.dx + 1, boxSize - (plan.dy + plan.dh) + 1)
      if (botGap && rightGap) sctx.drawImage(drawable.source, sxR, syB, 1, 1, plan.dx + plan.dw - 1, plan.dy + plan.dh - 1, boxSize - (plan.dx + plan.dw) + 1, boxSize - (plan.dy + plan.dh) + 1)
      if (topGap) sctx.drawImage(drawable.source, plan.sx, syT, plan.sw, 1, plan.dx - 0.5, 0, plan.dw + 1, plan.dy + 1)
      if (botGap) sctx.drawImage(drawable.source, plan.sx, syB, plan.sw, 1, plan.dx - 0.5, plan.dy + plan.dh - 1, plan.dw + 1, boxSize - (plan.dy + plan.dh) + 1)
      if (leftGap) sctx.drawImage(drawable.source, sxL, plan.sy, 1, plan.sh, 0, plan.dy - 0.5, plan.dx + 1, plan.dh + 1)
      if (rightGap) sctx.drawImage(drawable.source, sxR, plan.sy, 1, plan.sh, plan.dx + plan.dw - 1, plan.dy - 0.5, boxSize - (plan.dx + plan.dw) + 1, plan.dh + 1)
    }
    sctx.drawImage(drawable.source, plan.sx, plan.sy, plan.sw, plan.sh, plan.dx, plan.dy, plan.dw, plan.dh)
  } catch { /* transient frame */ }
  sctx.restore()
  return { plan, dynamic: drawable.dynamic }
}

export default function WallpaperLensOverlay() {
  const reduceMotion = Boolean(useReducedMotion())
  const reduceMotionRef = useRef(reduceMotion)
  reduceMotionRef.current = reduceMotion

  const [lensView, setLensView] = useState(null)
  const [zoomPill, setZoomPill] = useState({ value: LENS_DEFAULTS.defaultZoom, visible: false })
  const [webglFailed, setWebglFailed] = useState(false)

  const stageRef = useRef(null), canvasRef = useRef(null), zoomPillRef = useRef(null)
  const glPipeRef = useRef(null), glCanvasRef = useRef(null), stageCanvasRef = useRef(null), maskCanvasRef = useRef(null)
  const sessionRef = useRef(null), rafRef = useRef(0), zoomPillTimerRef = useRef(0), suppressContextUntilRef = useRef(0)
  const endSessionRef = useRef(null), wakeLoopRef = useRef(null)

  useEscapeLayer(Boolean(lensView), 100, () => endSessionRef.current?.())

  useEffect(() => {
    if (webglFailed && sessionRef.current?.active) {
      sessionRef.current.dirty = true
      sessionRef.current.lastMaskKey = ''
      sessionRef.current.lastTexKey = ''
      wakeLoopRef.current?.()
    }
  }, [webglFailed])

  useEffect(() => {
    const stopLoop = () => { if (rafRef.current) { globalThis.cancelAnimationFrame(rafRef.current); rafRef.current = 0 } }
    const releaseGl = () => {
      const pipe = glPipeRef.current
      if (pipe) {
        try { pipe.g.deleteTexture(pipe.tex); pipe.g.deleteTexture(pipe.maskTex); pipe.g.deleteBuffer(pipe.buf); pipe.g.deleteProgram(pipe.prog) } catch { /* ignore */ }
      }
      glPipeRef.current = glCanvasRef.current = null
    }
    const notifyLensActive = active => {
      if (active) document.documentElement.dataset.wpLensActive = '1'
      else delete document.documentElement.dataset.wpLensActive
      globalThis.dispatchEvent(new CustomEvent(LENS_CHANGE_EVENT, { detail: { active } }))
    }
    const ensureOffscreen = (ref, px, onResize) => {
      let c = ref.current
      if (!c) ref.current = c = document.createElement('canvas')
      if (c.width !== px || c.height !== px) { c.width = px; c.height = px; onResize?.() }
      return c
    }

    const wakeLoop = () => {
      const s = sessionRef.current
      if (!s?.active || rafRef.current) return
      s.lastNow = performance.now()
      rafRef.current = globalThis.requestAnimationFrame(renderFrame)
    }
    wakeLoopRef.current = wakeLoop

    const renderFrame = now => {
      rafRef.current = 0
      const s = sessionRef.current
      if (!s?.active) return
      const dt60 = s.lastNow ? clamp((now - s.lastNow) / 16.67, 0, 2.5) : 1
      s.lastNow = now

      if (reduceMotionRef.current) {
        s.cx = s.x; s.cy = s.y; s.vx = s.vy = s.pulseVel = 0; s.pulse = 1
      } else {
        const d = Math.pow(0.62, dt60)
        s.vx = (s.vx + (s.x - s.cx) * 0.28 * dt60) * d
        s.vy = (s.vy + (s.y - s.cy) * 0.28 * dt60) * d
        s.cx += s.vx * dt60; s.cy += s.vy * dt60
        s.pulseVel = (s.pulseVel + (1 - s.pulse) * 0.28 * dt60) * d
        s.pulse = clamp(s.pulse + s.pulseVel * dt60, 0.88, 1.14)
      }

      const sp = Math.hypot(s.vx, s.vy)
      const stretch = reduceMotionRef.current ? 0 : Math.min(0.16, sp * 0.013)
      if (sp > 0.2) s.lastAng = Math.atan2(s.vy, s.vx)

      const pad = s.webglMode ? BUBBLE_PAD : 0
      const boxSize = s.lensSize + pad * 2
      const bubbleLeft = s.cx - boxSize * 0.5, bubbleTop = s.cy - boxSize * 0.5
      if (stageRef.current) stageRef.current.style.transform = `translate3d(${bubbleLeft.toFixed(1)}px, ${bubbleTop.toFixed(1)}px, 0)`

      const settlingBounds = s.activatedAt > 0 && now - s.activatedAt < 220
      if (settlingBounds) s.cacheDirty = true
      const hitSize = s.lensSize + 12
      const targets = collectIntersectingTargets(s, { left: s.cx - hitSize * 0.5, top: s.cy - hitSize * 0.5, width: hitSize, height: hitSize })
      if (zoomPillRef.current) {
        zoomPillRef.current.style.visibility = targets.some(t => pointInRect(s.cx, s.cy + s.lensSize * 0.36, t.maskClip)) ? 'visible' : 'hidden'
      }

      let hasDynamicTarget = false
      const canvas = canvasRef.current
      if (canvas) {
        const dpr = Math.min(globalThis.devicePixelRatio || 1, 2)
        const targetPx = Math.round(boxSize * dpr)
        if (canvas.width !== targetPx || canvas.height !== targetPx) { canvas.width = canvas.height = targetPx; s.lastMaskKey = ''; s.lastTexKey = '' }

        if (s.webglMode && glCanvasRef.current !== canvas) {
          releaseGl()
          const pipe = initWebGlPipeline(canvas)
          if (pipe) { glPipeRef.current = pipe; glCanvasRef.current = canvas }
          else { s.webglMode = false; setWebglFailed(true); return }
        }

        if (!targets.length) {
          s.lastTexKey = ''
          if (s.webglMode && glPipeRef.current) {
            const { g } = glPipeRef.current
            g.viewport(0, 0, targetPx, targetPx); g.clearColor(0, 0, 0, 0); g.clear(g.COLOR_BUFFER_BIT)
          } else if (!s.webglMode) canvas.getContext('2d')?.clearRect(0, 0, targetPx, targetPx)
        } else {
          const stage = ensureOffscreen(stageCanvasRef, targetPx, () => { s.lastTexKey = '' })
          const mask = ensureOffscreen(maskCanvasRef, targetPx, () => { s.lastMaskKey = '' })
          const mctx = mask.getContext('2d'), sctx = stage.getContext('2d')
          if (mctx && sctx) {
            const maskKey = `${Math.round(bubbleLeft * 2)}:${Math.round(bubbleTop * 2)}:${targets.map(t => {
              const mc = t.maskClip
              return `${t.id}@${Math.round(mc.left * 2)},${Math.round(mc.top * 2)},${Math.round(mc.width * 2)},${Math.round(mc.height * 2)}`
            }).join(',')}`
            const maskChanged = maskKey !== s.lastMaskKey
            if (maskChanged) {
              s.lastMaskKey = maskKey
              mctx.setTransform(dpr, 0, 0, dpr, 0, 0); mctx.clearRect(0, 0, boxSize, boxSize); mctx.fillStyle = '#ffffff'
              for (const t of targets) {
                const mc = t.maskClip
                traceRoundedRect(mctx, mc.left - bubbleLeft, mc.top - bubbleTop, mc.width, mc.height, parseRadiusPx(mc.borderRadius))
                mctx.fill()
              }
            }

            const resolved = targets.map(t => ({ t, d: resolveDrawableSource(t.element, wakeLoop) }))
            const texKey = `${maskKey}:${s.zoom.toFixed(2)}:${resolved.map(({ d }) => d?.token || 'x').join('|')}`
            const texChanged = s.dirty || texKey !== s.lastTexKey
            for (const { t, d } of resolved) {
              if (d ? d.dynamic : (t.element.tagName === 'VIDEO' || t.element.tagName === 'CANVAS')) hasDynamicTarget = true
            }

            const multiTarget = targets.length > 1
            let singlePlan = s.lastSinglePlan ?? null
            let anyChecker = Boolean(s.lastAnyChecker)
            if (texChanged) {
              s.lastTexKey = texKey
              sctx.setTransform(dpr, 0, 0, dpr, 0, 0); sctx.clearRect(0, 0, boxSize, boxSize)
              sctx.imageSmoothingEnabled = true; sctx.imageSmoothingQuality = 'high'
              singlePlan = null
              anyChecker = false
              for (const { t, d } of resolved) {
                if (t.checkerBackdrop) anyChecker = true
                const drawn = drawTargetIntoStage(sctx, t, d, bubbleLeft, bubbleTop, boxSize, s.cx, s.cy, s.zoom, multiTarget)
                if (drawn && !multiTarget) singlePlan = drawn.plan
              }
              s.lastSinglePlan = singlePlan
              s.lastAnyChecker = anyChecker
            }

            if (s.webglMode && glPipeRef.current) {
              const { g, prog, tex, maskTex, uniforms } = glPipeRef.current
              const eps = 2.0 / Math.max(1, boxSize)
              let minU = 0.002, minV = 0.002, maxU = 0.998, maxV = 0.998
              if (!multiTarget && !anyChecker && singlePlan) {
                const rawMinU = clamp(singlePlan.dx / boxSize + eps, 0.001, 0.999)
                const rawMaxU = clamp((singlePlan.dx + singlePlan.dw) / boxSize - eps, 0.001, 0.999)
                const rawMinV = clamp(singlePlan.dy / boxSize + eps, 0.001, 0.999)
                const rawMaxV = clamp((singlePlan.dy + singlePlan.dh) / boxSize - eps, 0.001, 0.999)
                if (rawMinU <= rawMaxU) { minU = rawMinU; maxU = rawMaxU } else { minU = maxU = (rawMinU + rawMaxU) * 0.5 }
                if (rawMinV <= rawMaxV) { minV = rawMinV; maxV = rawMaxV } else { minV = maxV = (rawMinV + rawMaxV) * 0.5 }
              }
              g.viewport(0, 0, targetPx, targetPx); g.clearColor(0, 0, 0, 0); g.clear(g.COLOR_BUFFER_BIT); g.useProgram(prog)
              g.activeTexture(g.TEXTURE0); g.bindTexture(g.TEXTURE_2D, tex)
              if (texChanged) {
                try {
                  g.pixelStorei(g.UNPACK_PREMULTIPLY_ALPHA_WEBGL, true)
                  g.texImage2D(g.TEXTURE_2D, 0, g.RGBA, g.RGBA, g.UNSIGNED_BYTE, stage)
                } catch {
                  stageCanvasRef.current = null
                  releaseGl()
                  s.webglMode = false
                  setWebglFailed(true)
                  return
                }
              }
              g.uniform1i(uniforms.tex, 0)

              g.activeTexture(g.TEXTURE1); g.bindTexture(g.TEXTURE_2D, maskTex)
              if (maskChanged) {
                g.pixelStorei(g.UNPACK_PREMULTIPLY_ALPHA_WEBGL, false)
                g.texImage2D(g.TEXTURE_2D, 0, g.RGBA, g.RGBA, g.UNSIGNED_BYTE, mask)
              }
              g.uniform1i(uniforms.maskTex, 1)

              const rad = (s.lensSize / 2) * s.pulse, rx = rad * (1 + stretch), ry = rad / (1 + stretch)
              const isDarkTheme = document.documentElement.dataset.theme === 'wallpaper-vault-dark' || document.documentElement.classList.contains('dark')
              g.uniform2f(uniforms.res, targetPx, targetPx); g.uniform2f(uniforms.c, targetPx * 0.5, targetPx * 0.5)
              g.uniform2f(uniforms.b, rx * dpr, ry * dpr); g.uniform1f(uniforms.r, Math.min(rx, ry) * dpr)
              g.uniform1f(uniforms.ang, s.lastAng); g.uniform1f(uniforms.bend, 0.58); g.uniform1f(uniforms.fringe, 0.12)
              g.uniform1f(uniforms.dark, isDarkTheme ? 1 : 0); g.uniform4f(uniforms.validUv, minU, minV, maxU, maxV)
              g.drawArrays(g.TRIANGLE_STRIP, 0, 4)
            } else if (!s.webglMode) {
              const ctx = canvas.getContext('2d')
              if (ctx) {
                ctx.setTransform(1, 0, 0, 1, 0, 0); ctx.clearRect(0, 0, targetPx, targetPx); ctx.save()
                ctx.beginPath(); ctx.arc(targetPx * 0.5, targetPx * 0.5, s.lensSize * 0.5 * dpr, 0, Math.PI * 2); ctx.clip()
                ctx.drawImage(stage, 0, 0)
                ctx.globalCompositeOperation = 'destination-in'
                ctx.drawImage(mask, 0, 0)
                ctx.restore()
              }
            }
          }
        }
      }

      s.dirty = false
      const stillMoving = Math.abs(s.x - s.cx) > 0.2 || Math.abs(s.y - s.cy) > 0.2 || sp > 0.1 || Math.abs(1 - s.pulse) > 0.004 || Math.abs(s.pulseVel) > 0.004
      if (!canvas || stillMoving || hasDynamicTarget || settlingBounds) rafRef.current = globalThis.requestAnimationFrame(renderFrame)
    }

    const activateLens = s => {
      if (!s || s.active) return
      let clip = computeWallpaperClipWindow(s.element)
      if (!clip || !pointInRect(s.x, s.y, clip)) {
        const movedHit = findLensMediaAt(s.x, s.y)
        if (!movedHit) return
        s.element = movedHit.element; s.isGalleryCard = movedHit.isGalleryCard
        s.modalRoot = movedHit.element.closest?.('[role="dialog"], .modal-box') || null
        clip = movedHit.clip
      }
      const now = performance.now()
      Object.assign(s, {
        active: true, cx: s.x, cy: s.y, vx: 0, vy: 0, lastNow: now, activatedAt: now,
        pulse: reduceMotionRef.current ? 1 : 0.86, pulseVel: reduceMotionRef.current ? 0 : 0.14,
        lensSize: computeLensDiameter(clip, s.isGalleryCard), cacheDirty: true, lastMaskKey: '', lastTexKey: '', dirty: true,
      })
      notifyLensActive(true)
      globalThis.clearTimeout(s.holdTimer)
      suppressContextUntilRef.current = performance.now() + 900
      setWebglFailed(false); setZoomPill({ value: s.zoom, visible: false })
      setLensView({ size: s.lensSize, initialX: s.x, initialY: s.y })
      stopLoop()
      rafRef.current = globalThis.requestAnimationFrame(renderFrame)
    }

    const endSession = () => {
      const s = sessionRef.current
      if (!s) return
      globalThis.clearTimeout(s.holdTimer); globalThis.clearTimeout(zoomPillTimerRef.current)
      if (s.active) suppressContextUntilRef.current = performance.now() + 500
      sessionRef.current = null
      notifyLensActive(false); stopLoop(); releaseGl(); setLensView(null)
    }
    endSessionRef.current = endSession

    const invalidateCache = () => {
      const s = sessionRef.current
      if (!s?.active) return
      s.cacheDirty = true; s.lastMaskKey = ''; s.lastTexKey = ''; s.dirty = true; wakeLoop()
    }

    const onPointerDown = event => {
      if (event.button !== 2) { if (sessionRef.current) endSession(); return }
      const hit = findLensMediaAt(event.clientX, event.clientY)
      if (!hit) return
      endSession()
      const session = {
        pointerId: event.pointerId, element: hit.element, isGalleryCard: hit.isGalleryCard,
        modalRoot: hit.element.closest?.('[role="dialog"], .modal-box') || null,
        startX: event.clientX, startY: event.clientY, x: event.clientX, y: event.clientY, cx: event.clientX, cy: event.clientY,
        vx: 0, vy: 0, lastAng: 0, lastNow: 0, pulse: 1, pulseVel: 0, webglMode: true,
        zoom: hit.isGalleryCard ? LENS_DEFAULTS.galleryDefaultZoom : LENS_DEFAULTS.defaultZoom,
        lensSize: computeLensDiameter(hit.clip, hit.isGalleryCard),
        active: false, holdTimer: 0, cachedEntries: null, cacheDirty: true, lastMaskKey: '', lastTexKey: '', dirty: true,
      }
      sessionRef.current = session
      if (hit.isGalleryCard) {
        session.holdTimer = globalThis.setTimeout(() => { if (sessionRef.current === session && !session.active) activateLens(session) }, LENS_DEFAULTS.galleryHoldMs)
      } else activateLens(session)
    }
    const onPointerMove = event => {
      const s = sessionRef.current
      if (!s || event.pointerId !== s.pointerId) return
      s.x = event.clientX; s.y = event.clientY
      if (!s.active && s.isGalleryCard) { if (Math.hypot(s.x - s.startX, s.y - s.startY) >= LENS_DEFAULTS.galleryMoveSlopPx) activateLens(s) }
      else if (s.active) wakeLoop()
    }
    const onPointerUp = event => { const s = sessionRef.current; if (s && (event.pointerId === undefined || event.pointerId === s.pointerId)) endSession() }
    const onContextMenuCapture = event => {
      const s = sessionRef.current
      if (s?.active || (s && !s.isGalleryCard) || performance.now() < suppressContextUntilRef.current) { event.preventDefault(); event.stopPropagation() }
    }
    const onWheel = event => {
      const s = sessionRef.current
      if (!s) return
      if (!s.active) { if ((event.buttons & 2) !== 0) activateLens(s); else return }
      if (!s.active) return
      event.preventDefault(); event.stopPropagation(); event.stopImmediatePropagation?.()
      const delta = event.deltaY < 0 ? LENS_DEFAULTS.zoomStep : -LENS_DEFAULTS.zoomStep
      const nextZoom = clampLensZoom(Math.round((s.zoom + delta) * 100) / 100)
      if (nextZoom !== s.zoom) {
        s.zoom = nextZoom; s.pulseVel += delta > 0 ? 0.055 : -0.045; s.dirty = true; wakeLoop()
        setZoomPill({ value: nextZoom, visible: true })
        globalThis.clearTimeout(zoomPillTimerRef.current)
        zoomPillTimerRef.current = globalThis.setTimeout(() => setZoomPill(prev => ({ ...prev, visible: false })), 900)
      }
    }

    const listeners = [
      ['pointerdown', onPointerDown, true], ['pointermove', onPointerMove, true],
      ['pointerup', onPointerUp, true], ['pointercancel', onPointerUp, true],
      ['contextmenu', onContextMenuCapture, true], ['wheel', onWheel, { passive: false, capture: true }],
      ['scroll', invalidateCache, { passive: true, capture: true }], ['resize', invalidateCache, { passive: true }], ['blur', endSession, false],
    ]
    listeners.forEach(([ev, fn, opts]) => globalThis.addEventListener(ev, fn, opts))
    return () => {
      endSession(); notifyLensActive(false)
      listeners.forEach(([ev, fn, opts]) => globalThis.removeEventListener(ev, fn, typeof opts === 'boolean' ? opts : Boolean(opts?.capture)))
    }
  }, [])

  const pad = webglFailed ? 0 : BUBBLE_PAD
  const boxSize = lensView ? lensView.size + pad * 2 : 0
  const initX = (lensView?.initialX ?? 0) - boxSize * 0.5
  const initY = (lensView?.initialY ?? 0) - boxSize * 0.5

  return createPortal(
    <AnimatePresence>
      {lensView ? (
        <div
          key="wp-lens-roam-stage"
          ref={stageRef}
          className="wp-lens-roam-stage"
          data-lens-active="true"
          aria-hidden="true"
          style={{ width: `${boxSize}px`, height: `${boxSize}px`, transform: `translate3d(${initX.toFixed(1)}px, ${initY.toFixed(1)}px, 0)` }}
        >
          <motion.div
            className={webglFailed ? 'wp-lens-ring' : 'wp-lens-bubble-stage'}
            initial={reduceMotion ? { opacity: 0 } : { opacity: 0, scale: 0.55 }}
            animate={reduceMotion ? { opacity: 1 } : { opacity: 1, scale: 1 }}
            exit={reduceMotion ? { opacity: 0 } : { opacity: 0, scale: 0.72 }}
            transition={reduceMotion ? { duration: 0.1 } : { type: 'spring', stiffness: 420, damping: 24, mass: 0.75 }}
          >
            <canvas key={webglFailed ? '2d' : 'gl'} ref={canvasRef} className="wp-lens-canvas" />
            {webglFailed ? <div className="wp-lens-gloss" /> : null}
            <span ref={zoomPillRef} className="wp-lens-zoom-pill" style={{ bottom: `${pad + 10}px`, opacity: zoomPill.visible ? 1 : 0 }}>
              {zoomPill.value.toFixed(1)}×
            </span>
          </motion.div>
        </div>
      ) : null}
    </AnimatePresence>,
    document.body,
  )
}
