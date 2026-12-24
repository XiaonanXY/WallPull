import { flushSync } from 'react-dom'
import { readableAccentInk, readableTextColor } from '../appConfig.js'

/**
 * Pure GPU-composited multi-wave Lake Ripple theme & accent transition for Windows WebView2:
 * - Zero `document.startViewTransition()` (never swallows rapid clicks, never freezes <video>).
 * - Zero React re-renders while waves are expanding (commits once when the final wave settles).
 * - Zero `anim.cancel()` mid-session (prevents 1-frame compositor fallback flashes when older waves finish).
 * - Zero global outside-click teardown (prevents rapid click jitter around the icon from snapping waves).
 * - `.wp-ripple-root` preserves exact `100% x 100%` viewport sizing so footer/pagination never shifts.
 * - Rounded `15.5px` SVG even-odd cutouts over visible unoccluded playing `<video>` cards so live
 *   wallpaper videos shine straight through with zero pause.
 */
const DEFAULT_RIPPLE_DURATION_MS = 500
const RIPPLE_EASING = 'cubic-bezier(0.3, 0.08, 0.22, 1)'

const activeWaves = []
let overlayContainer = null
let sessionTemplate = null
let sessionBaseMode = null
let sessionBaseSparkColor = null
let trackedTargetMode = null
let trackedSparkColor = null
let latestCommitFn = null

export function isThemeRippleActive() {
  return activeWaves.length > 0
}

export function getEffectiveThemeTarget(fallbackMode = 'light') {
  if (trackedTargetMode) {
    return trackedTargetMode
  }
  return fallbackMode === 'dark' ? 'dark' : 'light'
}

export function syncThemeRippleSpringSlots() {}

export function flushThemeRippleSession() {
  if (activeWaves.length > 0) {
    finalizeRippleSession()
  }
}

function applyAccentCssVars(targetEl, isDark, sparkColor) {
  if (!sparkColor || !targetEl?.style) return
  targetEl.style.setProperty('--color-primary', sparkColor)
  targetEl.style.setProperty('--primary', sparkColor)
  targetEl.style.setProperty('--primary-strong', sparkColor)
  targetEl.style.setProperty('--ring', sparkColor)
  targetEl.style.setProperty('--color-secondary', sparkColor)
  targetEl.style.setProperty('--color-accent', sparkColor)
  targetEl.style.setProperty('--selection-accent', sparkColor)
  targetEl.style.setProperty(
    '--primary-subtle',
    `color-mix(in oklab, ${sparkColor} ${isDark ? 18 : 10}%, transparent)`,
  )
  targetEl.style.setProperty(
    '--primary-soft',
    `color-mix(in oklab, ${sparkColor} ${isDark ? 26 : 16}%, transparent)`,
  )
  targetEl.style.setProperty('--color-primary-ink', readableAccentInk(sparkColor, isDark))
  const contentColor = readableTextColor(sparkColor)
  targetEl.style.setProperty('--color-primary-content', contentColor)
  targetEl.style.setProperty('--primary-foreground', contentColor)
  targetEl.style.setProperty('--color-secondary-content', contentColor)
  targetEl.style.setProperty('--color-accent-content', contentColor)
}

export function applyThemeDomSync(themeMode, sparkColor) {
  const isDark = themeMode === 'dark'
  const root = document.documentElement
  root.setAttribute('data-theme', isDark ? 'wallpaper-vault-dark' : 'wallpaper-vault')
  root.classList.toggle('dark', isDark)
  applyAccentCssVars(root, isDark, sparkColor)
  try {
    globalThis.dispatchEvent(new Event('wp-theme-sync'))
  } catch {
    // ignore in non-DOM test env
  }
}

export function computeThemeCircleClipPaths(cx, cy, viewportWidth, viewportHeight) {
  const vw = Math.max(1, viewportWidth)
  const vh = Math.max(1, viewportHeight)
  const x = Math.min(vw, Math.max(0, cx))
  const y = Math.min(vh, Math.max(0, cy))
  const maxRadius = Math.hypot(Math.max(x, vw - x), Math.max(y, vh - y))
  const refDiag = Math.hypot(vw, vh) / Math.SQRT2
  const xPct = `${((x / vw) * 100).toFixed(3)}%`
  const yPct = `${((y / vh) * 100).toFixed(3)}%`
  const rPct = `${((maxRadius / refDiag) * 100).toFixed(3)}%`
  return [`circle(0% at ${xPct} ${yPct})`, `circle(${rPct} at ${xPct} ${yPct})`]
}

function resolveTriggerCenter(triggerElement, vw, vh) {
  let cx = vw / 2
  let cy = vh / 2
  if (triggerElement && typeof triggerElement.getBoundingClientRect === 'function') {
    const rect = triggerElement.getBoundingClientRect()
    if (rect.width > 0 || rect.height > 0) {
      cx = rect.left + rect.width / 2
      cy = rect.top + rect.height / 2
    }
  }
  cx = Math.min(vw, Math.max(0, cx))
  cy = Math.min(vh, Math.max(0, cy))
  const maxRadius = Math.hypot(Math.max(cx, vw - cx), Math.max(cy, vh - cy)) + 12
  return { cx, cy, maxRadius }
}

function ensureOverlayContainer() {
  if (overlayContainer && overlayContainer.isConnected) {
    return overlayContainer
  }
  const el = document.createElement('div')
  el.id = 'wp-theme-ripple-overlay'
  el.setAttribute('aria-hidden', 'true')
  el.setAttribute('data-lens-ignore', 'true')
  el.setAttribute('data-spark', 'off')
  document.body.appendChild(el)
  overlayContainer = el
  return el
}

function intersectRect(a, b) {
  const left = Math.max(a.left, b.left)
  const top = Math.max(a.top, b.top)
  const right = Math.min(a.right, b.right)
  const bottom = Math.min(a.bottom, b.bottom)
  if (right - left <= 16 || bottom - top <= 16) return null
  return { left, top, width: right - left, height: bottom - top }
}

function rectsOverlap(a, b) {
  return a.left < b.right && a.right > b.left && a.top < b.bottom && a.bottom > b.top
}

function updateContainerVideoCutoutMask(container, vw, vh) {
  const rootEl = document.getElementById('root')
  if (!rootEl) {
    container.style.webkitMaskImage = ''
    container.style.maskImage = ''
    return
  }

  if (rootEl.querySelector('[role="dialog"][aria-modal="true"]')) {
    container.style.webkitMaskImage = ''
    container.style.maskImage = ''
    return
  }

  const stage = rootEl.querySelector('.fusion-stage')
  if (!stage) {
    container.style.webkitMaskImage = ''
    container.style.maskImage = ''
    return
  }

  const stageRect = stage.getBoundingClientRect()
  if (stageRect.width <= 24 || stageRect.height <= 24) {
    container.style.webkitMaskImage = ''
    container.style.maskImage = ''
    return
  }

  const occluderRects = []
  for (const occ of rootEl.querySelectorAll('.settings-page, .filter-popover, .card-context-menu')) {
    const r = occ.getBoundingClientRect()
    if (r.width > 4 && r.height > 4) {
      occluderRects.push(r)
    }
  }

  const viewportBox = { left: 0, top: 0, right: vw, bottom: vh }
  const videos = stage.querySelectorAll('video')
  const rects = []

  for (const vid of videos) {
    if (vid.paused || vid.readyState < 2) continue
    const vr = vid.getBoundingClientRect()
    if (vr.width < 24 || vr.height < 24) continue
    const clippedStage = intersectRect(vr, stageRect)
    if (!clippedStage) continue
    const clipped = intersectRect(
      {
        left: clippedStage.left,
        top: clippedStage.top,
        right: clippedStage.left + clippedStage.width,
        bottom: clippedStage.top + clippedStage.height,
      },
      viewportBox,
    )
    if (!clipped) continue

    const clipBox = {
      left: clipped.left,
      top: clipped.top,
      right: clipped.left + clipped.width,
      bottom: clipped.top + clipped.height,
    }
    if (occluderRects.some(occ => rectsOverlap(clipBox, occ))) {
      continue
    }
    rects.push(clipped)
  }

  if (rects.length === 0) {
    container.style.webkitMaskImage = ''
    container.style.maskImage = ''
    return
  }

  const holePaths = rects
    .map(r => {
      const x = r.left + 0.5
      const y = r.top + 0.5
      const w = Math.max(4, r.width - 1)
      const h = Math.max(4, r.height - 1)
      const rad = Math.min(15.5, w / 2, h / 2)
      const x0 = x.toFixed(1)
      const y0 = y.toFixed(1)
      const x1 = (x + w).toFixed(1)
      const y1 = (y + h).toFixed(1)
      const xr0 = (x + rad).toFixed(1)
      const xr1 = (x + w - rad).toFixed(1)
      const yr0 = (y + rad).toFixed(1)
      const yr1 = (y + h - rad).toFixed(1)
      const rr = rad.toFixed(1)
      return `M ${xr0} ${y0} H ${xr1} A ${rr} ${rr} 0 0 1 ${x1} ${yr0} V ${yr1} A ${rr} ${rr} 0 0 1 ${xr1} ${y1} H ${xr0} A ${rr} ${rr} 0 0 1 ${x0} ${yr1} V ${yr0} A ${rr} ${rr} 0 0 1 ${xr0} ${y0} Z`
    })
    .join(' ')
  const d = `M 0 0 H ${vw} V ${vh} H 0 Z ${holePaths}`
  const svg = `<svg xmlns="http://www.w3.org/2000/svg" width="${vw}" height="${vh}" viewBox="0 0 ${vw} ${vh}"><path fill="#000" fill-rule="evenodd" d="${d}"/></svg>`
  const maskVal = `url("data:image/svg+xml;utf8,${encodeURIComponent(svg)}")`
  container.style.webkitMaskImage = maskVal
  container.style.maskImage = maskVal
}

function copySmallCanvas(srcCanvas) {
  if (!srcCanvas || srcCanvas.width <= 0 || srcCanvas.height <= 0) return null
  const buf = document.createElement('canvas')
  buf.width = srcCanvas.width
  buf.height = srcCanvas.height
  try {
    buf.getContext('2d')?.drawImage(srcCanvas, 0, 0)
  } catch {
    return null
  }
  return buf
}

function ensureTechTextMirrors() {
  if (!globalThis.__wpTechTextMirrors) {
    globalThis.__wpTechTextMirrors = new Set()
  }
  return globalThis.__wpTechTextMirrors
}

function captureTintedWordmark(srcTech, targetInk) {
  const buf = copySmallCanvas(srcTech)
  if (!buf) return null
  if (targetInk) {
    const ctx = buf.getContext('2d')
    if (ctx) {
      ctx.globalCompositeOperation = 'source-in'
      ctx.fillStyle = targetInk
      ctx.fillRect(0, 0, buf.width, buf.height)
      ctx.globalCompositeOperation = 'source-over'
    }
  }
  return buf
}

function ensureSessionTemplate(baseMode, baseSparkColor) {
  if (sessionTemplate) return sessionTemplate
  const rootEl = document.getElementById('root')
  if (!rootEl) return null

  const tpl = rootEl.cloneNode(true)
  tpl.removeAttribute('id')
  tpl.classList.add('wp-ripple-root')

  for (const node of tpl.querySelectorAll('[id]')) {
    node.removeAttribute('id')
  }

  for (const junk of tpl.querySelectorAll(
    '.spark-canvas, .target-cursor, .wp-lens-overlay, [data-lens-active], .wp-click-pulse',
  )) {
    junk.remove()
  }

  // Strip entrance swap animations inside the wave snapshot so labels never reset to opacity: 0.
  for (const sw of tpl.querySelectorAll('.wp-lang-text-swap')) {
    sw.classList.remove('wp-lang-text-swap')
  }

  const origInputs = rootEl.querySelectorAll('input')
  const tplInputs = tpl.querySelectorAll('input')
  const inputCount = Math.min(origInputs.length, tplInputs.length)
  for (let i = 0; i < inputCount; i += 1) {
    tplInputs[i].setAttribute('value', origInputs[i].value)
    tplInputs[i].value = origInputs[i].value
  }

  const origSmallCanvases = rootEl.querySelectorAll('canvas:not(.spark-canvas):not(.tech-text-canvas)')
  const tplSmallCanvases = tpl.querySelectorAll('canvas:not(.tech-text-canvas)')
  const smallCanvasData = []
  const smallCount = Math.min(origSmallCanvases.length, tplSmallCanvases.length)
  for (let i = 0; i < smallCount; i += 1) {
    const srcC = origSmallCanvases[i]
    if (srcC.width > 0 && srcC.height > 0 && srcC.width <= 2600 && srcC.height <= 1600) {
      smallCanvasData.push({
        index: i,
        bmp: typeof srcC.__wpRepaintTheme === 'function' ? null : copySmallCanvas(srcC),
        repaint: typeof srcC.__wpRepaintTheme === 'function' ? srcC.__wpRepaintTheme : null,
      })
    }
  }

  for (const vid of tpl.querySelectorAll('video')) {
    const poster = vid.getAttribute('poster')
    if (poster) {
      const img = document.createElement('img')
      img.src = poster
      img.alt = ''
      img.className = 'fusion-image fusion-still'
      img.style.objectFit = vid.style.objectFit || 'cover'
      vid.replaceWith(img)
    } else {
      vid.remove()
    }
  }

  const scrollOffsets = []
  const origScrollers = rootEl.querySelectorAll('.fusion-stage, [class*="overflow-y-auto"]')
  for (let i = 0; i < origScrollers.length; i += 1) {
    const sc = origScrollers[i]
    if (sc.scrollTop > 0 || sc.scrollLeft > 0) {
      scrollOffsets.push({ index: i, top: sc.scrollTop, left: sc.scrollLeft })
    }
  }

  const srcTech = rootEl.querySelector('.tech-text-canvas')
  sessionTemplate = {
    rootEl,
    srcTech,
    tpl,
    smallCanvasData,
    scrollOffsets,
    baseMode,
    baseSparkColor,
  }
  return sessionTemplate
}

function instantiateWaveElement(tplState, targetMode, targetSparkColor, cx, cy) {
  const isDark = targetMode === 'dark'
  const waveInk = isDark ? '#f5f5f2' : '#0a0a0a'
  const waveEl = document.createElement('div')
  waveEl.className = `wp-ripple-wave${isDark ? ' dark' : ''}`
  waveEl.setAttribute('data-theme', isDark ? 'wallpaper-vault-dark' : 'wallpaper-vault')
  applyAccentCssVars(waveEl, isDark, targetSparkColor)

  const clone = tplState.tpl.cloneNode(true)

  const dstTech = clone.querySelector('.tech-text-canvas')
  let techMirror = null
  if (dstTech && tplState.srcTech) {
    // Seed frame 0 without mutating the live DOM theme, then mirror live animation frames!
    const seed = captureTintedWordmark(tplState.srcTech, waveInk)
    if (seed) {
      dstTech.width = seed.width
      dstTech.height = seed.height
      dstTech.getContext('2d')?.drawImage(seed, 0, 0)
    }
    techMirror = { canvas: dstTech, ink: waveInk, accent: targetSparkColor }
    ensureTechTextMirrors().add(techMirror)
  }

  if (tplState.smallCanvasData.length > 0) {
    const dstSmall = clone.querySelectorAll('canvas:not(.tech-text-canvas)')
    for (const item of tplState.smallCanvasData) {
      const dst = dstSmall[item.index]
      if (!dst) continue
      if (item.repaint) {
        item.repaint(isDark, targetSparkColor, dst)
      } else if (item.bmp) {
        dst.width = item.bmp.width
        dst.height = item.bmp.height
        dst.getContext('2d')?.drawImage(item.bmp, 0, 0)
      }
    }
  }

  for (const optBtn of clone.querySelectorAll('[data-wp-theme-option]')) {
    const active = optBtn.getAttribute('data-wp-theme-option') === targetMode
    optBtn.classList.toggle('btn-primary', active)
    optBtn.classList.toggle('btn-ghost', !active)
    optBtn.setAttribute('aria-pressed', String(active))
  }

  waveEl.style.clipPath = `circle(0px at ${cx.toFixed(1)}px ${cy.toFixed(1)}px)`
  waveEl.appendChild(clone)
  return { waveEl, clone, techMirror }
}

function applyScrollOffsets(clone, scrollOffsets) {
  if (!scrollOffsets.length) return
  const cloneScrollers = clone.querySelectorAll('.fusion-stage, [class*="overflow-y-auto"]')
  for (const entry of scrollOffsets) {
    const sc = cloneScrollers[entry.index]
    if (sc) {
      if (entry.top > 0) sc.scrollTop = entry.top
      if (entry.left > 0) sc.scrollLeft = entry.left
    }
  }
}

function finalizeRippleSession() {
  const mirrors = globalThis.__wpTechTextMirrors
  for (const w of activeWaves) {
    if (w.techMirror && mirrors) mirrors.delete(w.techMirror)
    try {
      w.anim?.cancel()
    } catch {
      // ignore
    }
    w.el.remove()
  }
  activeWaves.length = 0

  const finalMode = trackedTargetMode
  const finalSpark = trackedSparkColor
  const baseMode = sessionBaseMode
  const baseSpark = sessionBaseSparkColor
  const commit = latestCommitFn

  sessionTemplate = null
  sessionBaseMode = null
  sessionBaseSparkColor = null
  trackedTargetMode = null
  trackedSparkColor = null
  latestCommitFn = null

  const changed = finalMode && (finalMode !== baseMode || finalSpark !== baseSpark)
  if (changed) {
    const docRoot = document.documentElement
    docRoot.dataset.wpThemeFreeze = '1'
    flushSync(() => {
      applyThemeDomSync(finalMode, finalSpark)
      commit?.(finalMode, finalSpark)
    })
    if (overlayContainer) {
      overlayContainer.remove()
      overlayContainer = null
    }
    requestAnimationFrame(() => {
      delete docRoot.dataset.wpThemeFreeze
    })
  } else if (overlayContainer) {
    overlayContainer.remove()
    overlayContainer = null
  }
}

function onWaveFinished(waveEntry) {
  if (waveEntry.finished) return
  waveEntry.finished = true

  const idx = activeWaves.indexOf(waveEntry)
  if (idx === -1) return

  // IMPORTANT: Do NOT cancel `waveEntry.anim` here! `fill: 'forwards'` holds `circle(maxRadius)`
  // natively on the GPU Compositor Thread without any 1-frame fallback to `circle(0px)`.
  // Safe to prune strictly older waves underneath `waveEntry` since `waveEntry` now covers 100% of screen.
  if (idx > 0) {
    const mirrors = globalThis.__wpTechTextMirrors
    for (let i = 0; i < idx; i += 1) {
      const older = activeWaves[i]
      if (older.techMirror && mirrors) mirrors.delete(older.techMirror)
      try {
        older.anim?.cancel()
      } catch {
        // ignore
      }
      older.el.remove()
    }
    activeWaves.splice(0, idx)
  }

  if (activeWaves.every(w => w.finished)) {
    finalizeRippleSession()
  }
}

export function runAnimatedThemeToggle({
  triggerElement = null,
  nextThemeMode = 'toggle',
  nextSparkColor = undefined,
  currentThemeMode = 'light',
  sparkColor,
  onPreview,
  onCommit,
  duration = DEFAULT_RIPPLE_DURATION_MS,
}) {
  if (triggerElement instanceof HTMLElement) {
    triggerElement.blur()
  }
  const activeEl = typeof document !== 'undefined' ? document.activeElement : null
  if (activeEl instanceof HTMLButtonElement) {
    activeEl.blur()
  }

  const baseMode = sessionBaseMode ?? (currentThemeMode === 'dark' ? 'dark' : 'light')
  const baseSpark = sessionBaseSparkColor ?? sparkColor
  const effectiveCurrentMode = trackedTargetMode ?? baseMode
  const effectiveCurrentSpark = trackedSparkColor ?? baseSpark

  const resolvedTargetMode =
    nextThemeMode === 'toggle'
      ? (effectiveCurrentMode === 'dark' ? 'light' : 'dark')
      : nextThemeMode === 'keep'
        ? effectiveCurrentMode
        : (nextThemeMode === 'dark' ? 'dark' : 'light')
  const resolvedTargetSpark = nextSparkColor !== undefined ? nextSparkColor : effectiveCurrentSpark

  if (resolvedTargetMode === effectiveCurrentMode && resolvedTargetSpark === effectiveCurrentSpark) {
    return
  }

  const reduceMotion =
    typeof Element === 'undefined'
    || typeof Element.prototype.animate !== 'function'
    || globalThis.matchMedia?.('(prefers-reduced-motion: reduce)').matches

  if (reduceMotion) {
    if (activeWaves.length > 0) {
      finalizeRippleSession()
    }
    applyThemeDomSync(resolvedTargetMode, resolvedTargetSpark)
    onPreview?.(resolvedTargetMode, resolvedTargetSpark)
    onCommit?.(resolvedTargetMode, resolvedTargetSpark)
    return
  }

  const vw = Math.max(1, globalThis.innerWidth || 1)
  const vh = Math.max(1, globalThis.innerHeight || 1)
  const { cx, cy, maxRadius } = resolveTriggerCenter(triggerElement, vw, vh)

  const isFirstWaveInSession = activeWaves.length === 0
  if (isFirstWaveInSession) {
    sessionBaseMode = baseMode
    sessionBaseSparkColor = baseSpark
  }

  const tplState = ensureSessionTemplate(sessionBaseMode, sessionBaseSparkColor)
  if (!tplState) {
    applyThemeDomSync(resolvedTargetMode, resolvedTargetSpark)
    onPreview?.(resolvedTargetMode, resolvedTargetSpark)
    onCommit?.(resolvedTargetMode, resolvedTargetSpark)
    return
  }

  const container = ensureOverlayContainer()
  if (isFirstWaveInSession) {
    updateContainerVideoCutoutMask(container, vw, vh)
  }

  trackedTargetMode = resolvedTargetMode
  trackedSparkColor = resolvedTargetSpark
  latestCommitFn = onCommit ?? onPreview

  const { waveEl, clone, techMirror } = instantiateWaveElement(
    tplState,
    resolvedTargetMode,
    resolvedTargetSpark,
    cx,
    cy,
  )
  container.appendChild(waveEl)
  applyScrollOffsets(clone, tplState.scrollOffsets)

  const anim = waveEl.animate(
    [
      { clipPath: `circle(0px at ${cx.toFixed(1)}px ${cy.toFixed(1)}px)` },
      { clipPath: `circle(${maxRadius.toFixed(1)}px at ${cx.toFixed(1)}px ${cy.toFixed(1)}px)` },
    ],
    {
      duration,
      easing: RIPPLE_EASING,
      fill: 'forwards',
    },
  )

  const waveEntry = {
    el: waveEl,
    anim,
    techMirror,
    finished: false,
  }
  activeWaves.push(waveEntry)
  anim.onfinish = () => onWaveFinished(waveEntry)
}
