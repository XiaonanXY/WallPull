import { flushSync } from 'react-dom'
import { applyAccentCssVars, clamp, prefersReducedMotion } from '../appConfig.js'

const RIPPLE_EASING = 'cubic-bezier(0.22, 0.08, 0.2, 1)'
const ICON_SPIN_EASING = 'cubic-bezier(0.22, 1, 0.36, 1)'
const DEFAULT_RIPPLE_DURATION = 860
const activeWaves = []
let overlayEl = null
let sessionTpl = null
let baseMode = null, baseSpark = null, reactMode = null, reactSpark = null, trackedMode = null, trackedSpark = null, commitFn = null

export const isThemeRippleActive = () => activeWaves.length > 0
export const flushThemeRippleSession = () => { if (activeWaves.length > 0) finalizeSession() }

export function applyThemeDomSync(themeMode, sparkColor) {
  const isDark = themeMode === 'dark'
  const root = document.documentElement
  root.setAttribute('data-theme', isDark ? 'wallpaper-vault-dark' : 'wallpaper-vault')
  root.classList.toggle('dark', isDark)
  applyAccentCssVars(root, isDark, sparkColor)
  try { globalThis.dispatchEvent(new Event('wp-theme-sync')) } catch { /* ignore */ }
}

function intersectBox(a, b) {
  const left = Math.max(a.left, b.left), top = Math.max(a.top, b.top)
  const right = Math.min(a.right, b.right), bottom = Math.min(a.bottom, b.bottom)
  return right - left > 16 && bottom - top > 16 ? { left, top, right, bottom, width: right - left, height: bottom - top } : null
}

function updateMediaCutoutMask(container, vw, vh) {
  const clear = () => { container.style.webkitMaskImage = container.style.maskImage = '' }
  const rootEl = document.getElementById('root')
  if (!rootEl || document.querySelector('[role="dialog"][aria-modal="true"]')) return clear()
  const stage = rootEl.querySelector('.fusion-stage')
  const stageRect = stage?.getBoundingClientRect()
  if (!stageRect || stageRect.width <= 24 || stageRect.height <= 24) return clear()

  const occluders = Array.from(document.querySelectorAll('.settings-page, .filter-popover, [role="menu"]'))
    .map(el => el.getBoundingClientRect())
    .filter(r => r.width > 4 && r.height > 4)
  const vp = { left: 0, top: 0, right: vw, bottom: vh }
  const rects = []
  for (const el of stage.querySelectorAll('video, canvas.scene-live-frame:not(.invisible)')) {
    if (el instanceof HTMLVideoElement && (el.paused || el.readyState < 2)) continue
    if (el instanceof HTMLCanvasElement && (el.width <= 0 || el.height <= 0)) continue
    const mr = el.getBoundingClientRect()
    if (mr.width < 24 || mr.height < 24) continue
    const clipped = intersectBox(intersectBox(mr, stageRect) || { left: 0, top: 0, right: 0, bottom: 0 }, vp)
    if (clipped && !occluders.some(o => clipped.left < o.right && clipped.right > o.left && clipped.top < o.bottom && clipped.bottom > o.top)) {
      rects.push(clipped)
    }
  }
  if (!rects.length) return clear()

  const holes = rects.map(r => {
    const x = r.left + 0.5, y = r.top + 0.5, w = Math.max(4, r.width - 1), h = Math.max(4, r.height - 1)
    const rad = Math.min(15.5, w / 2, h / 2).toFixed(1)
    return `M ${(x + Number(rad)).toFixed(1)} ${y.toFixed(1)} H ${(x + w - Number(rad)).toFixed(1)} A ${rad} ${rad} 0 0 1 ${(x + w).toFixed(1)} ${(y + Number(rad)).toFixed(1)} V ${(y + h - Number(rad)).toFixed(1)} A ${rad} ${rad} 0 0 1 ${(x + w - Number(rad)).toFixed(1)} ${(y + h).toFixed(1)} H ${(x + Number(rad)).toFixed(1)} A ${rad} ${rad} 0 0 1 ${x.toFixed(1)} ${(y + h - Number(rad)).toFixed(1)} V ${(y + Number(rad)).toFixed(1)} A ${rad} ${rad} 0 0 1 ${(x + Number(rad)).toFixed(1)} ${y.toFixed(1)} Z`
  }).join(' ')
  const svg = `<svg xmlns="http://www.w3.org/2000/svg" width="${vw}" height="${vh}" viewBox="0 0 ${vw} ${vh}"><path fill="#000" fill-rule="evenodd" d="M 0 0 H ${vw} V ${vh} H 0 Z ${holes}"/></svg>`
  container.style.webkitMaskImage = container.style.maskImage = `url("data:image/svg+xml;utf8,${encodeURIComponent(svg)}")`
}

const isRipplePortalEl = el =>
  el instanceof HTMLElement &&
  el.id !== 'root' &&
  el.id !== 'wp-theme-ripple-overlay' &&
  !el.hasAttribute('data-ripple-ignore') &&
  !el.matches('script, style, link, template, noscript, .spark-canvas, .target-cursor, .wp-lens-roam-stage')

function ensureTemplate(mode, spark) {
  if (sessionTpl) return sessionTpl
  const rootEl = document.getElementById('root')
  if (!rootEl) return null
  const sources = [rootEl, ...Array.from(document.body.children).filter(isRipplePortalEl)]
  const tpl = document.createElement('div')
  tpl.className = 'wp-ripple-root'
  const smallCanvasData = []
  const scrollOffsets = []
  let canvasIdx = 0
  let scrollIdx = 0

  for (let s = 0; s < sources.length; s += 1) {
    const src = sources[s]
    const cloned = src.cloneNode(true)
    if (s === 0) {
      cloned.removeAttribute('id')
      cloned.classList.add('wp-ripple-root')
    }
    const origIn = src.querySelectorAll('input')
    const tplIn = cloned.querySelectorAll('input')
    for (let i = 0; i < Math.min(origIn.length, tplIn.length); i++) {
      tplIn[i].setAttribute('value', origIn[i].value)
      tplIn[i].value = origIn[i].value
    }
    cloned.querySelectorAll('[id]').forEach(n => n.removeAttribute('id'))
    cloned.querySelectorAll('.spark-canvas, .target-cursor, .wp-lens-roam-stage, [data-lens-active], [data-ripple-ignore]').forEach(n => n.remove())

    // Never synchronously copy megabyte `.scene-live-frame` canvases (already cut out live by mask).
    const origC = src.querySelectorAll('canvas:not(.spark-canvas):not(.tech-text-canvas):not(.scene-live-frame)')
    const tplC = cloned.querySelectorAll('canvas:not(.tech-text-canvas):not(.scene-live-frame)')
    for (let i = 0; i < Math.min(origC.length, tplC.length); i++) {
      const srcC = origC[i]
      if (srcC.width > 0 && srcC.height > 0 && srcC.width <= 1600 && srcC.height <= 420) {
        const bmp = document.createElement('canvas')
        bmp.width = srcC.width; bmp.height = srcC.height
        try { bmp.getContext('2d')?.drawImage(srcC, 0, 0); smallCanvasData.push({ index: canvasIdx + i, bmp }) } catch { /* ignore */ }
      }
    }
    canvasIdx += tplC.length

    for (const vid of cloned.querySelectorAll('video')) {
      const poster = vid.getAttribute('poster')
      if (poster) {
        const img = document.createElement('img')
        img.src = poster; img.alt = ''; img.className = 'fusion-image fusion-still'; img.style.objectFit = vid.style.objectFit || 'cover'
        vid.replaceWith(img)
      } else vid.remove()
    }

    const origSc = src.querySelectorAll('.fusion-stage, [class*="overflow-y-auto"]')
    const tplSc = cloned.querySelectorAll('.fusion-stage, [class*="overflow-y-auto"]')
    origSc.forEach((sc, i) => {
      if (sc.scrollTop > 0 || sc.scrollLeft > 0) scrollOffsets.push({ index: scrollIdx + i, top: sc.scrollTop, left: sc.scrollLeft })
    })
    scrollIdx += tplSc.length

    tpl.appendChild(cloned)
  }
  return (sessionTpl = { rootEl, tpl, smallCanvasData, scrollOffsets, baseMode: mode, baseSparkColor: spark })
}

function animateWaveThemeIcon(clone, toDark) {
  const box = clone.querySelector('[data-wp-theme-toggle-btn] .wp-ti-box')
  if (!box) return []
  const sun = box.querySelector('.wp-ti-sun')
  const moon = box.querySelector('.wp-ti-moon')
  if (!sun || !moon) return []
  const incoming = toDark ? sun : moon
  const outgoing = toDark ? moon : sun
  const timing = { duration: 380, easing: ICON_SPIN_EASING, fill: 'forwards' }
  const outAnim = outgoing.animate(
    [
      { opacity: 1, transform: 'rotate(0deg) scale(1)' },
      { opacity: 0, transform: 'rotate(90deg) scale(0.78)' },
    ],
    timing,
  )
  const inAnim = incoming.animate(
    [
      { opacity: 0, transform: 'rotate(-90deg) scale(0.78)' },
      { opacity: 1, transform: 'rotate(0deg) scale(1)' },
    ],
    timing,
  )
  return [outAnim, inAnim]
}

function teardownWave(wave) {
  if (wave.wordmarkMirror) globalThis.__wpTechTextMirrors?.delete(wave.wordmarkMirror)
  if (wave.iconAnims) {
    for (const a of wave.iconAnims) { try { a.cancel() } catch { /* ignore */ } }
  }
  try { wave.anim?.cancel() } catch { /* ignore */ }
  wave.el.remove()
}

function finalizeSession() {
  activeWaves.forEach(teardownWave)
  activeWaves.length = 0
  const fm = trackedMode, fs = trackedSpark, commit = commitFn
  const changed = Boolean(fm && (fm !== baseMode || fs !== baseSpark || fm !== reactMode || fs !== reactSpark))
  sessionTpl = baseMode = baseSpark = reactMode = reactSpark = trackedMode = trackedSpark = commitFn = null
  if (changed) {
    const docRoot = document.documentElement
    docRoot.dataset.wpThemeFreeze = '1'
    flushSync(() => { applyThemeDomSync(fm, fs); commit?.(fm, fs) })
    overlayEl?.remove(); overlayEl = null
    requestAnimationFrame(() => { delete docRoot.dataset.wpThemeFreeze })
  } else if (overlayEl) {
    overlayEl.remove(); overlayEl = null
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
  duration = DEFAULT_RIPPLE_DURATION,
}) {
  if (triggerElement instanceof HTMLElement) triggerElement.blur()
  if (typeof document !== 'undefined' && document.activeElement instanceof HTMLButtonElement) document.activeElement.blur()

  const bMode = baseMode ?? (currentThemeMode === 'dark' ? 'dark' : 'light')
  const bSpark = baseSpark ?? sparkColor
  const curMode = trackedMode ?? bMode
  const curSpark = trackedSpark ?? bSpark
  const targetMode = nextThemeMode === 'toggle' ? (curMode === 'dark' ? 'light' : 'dark') : nextThemeMode === 'keep' ? curMode : nextThemeMode === 'dark' ? 'dark' : 'light'
  const targetSpark = nextSparkColor !== undefined ? nextSparkColor : curSpark
  if (targetMode === curMode && targetSpark === curSpark) return

  const instantApply = () => { applyThemeDomSync(targetMode, targetSpark); onPreview?.(targetMode, targetSpark); onCommit?.(targetMode, targetSpark) }
  if (typeof Element === 'undefined' || typeof Element.prototype.animate !== 'function' || prefersReducedMotion()) {
    if (activeWaves.length) finalizeSession()
    return instantApply()
  }

  const vw = Math.max(1, globalThis.innerWidth || 1), vh = Math.max(1, globalThis.innerHeight || 1)
  const rect = triggerElement?.getBoundingClientRect?.()
  const cx = clamp(rect && (rect.width > 0 || rect.height > 0) ? rect.left + rect.width / 2 : vw / 2, 0, vw)
  const cy = clamp(rect && (rect.width > 0 || rect.height > 0) ? rect.top + rect.height / 2 : vh / 2, 0, vh)
  const maxRadius = Math.hypot(Math.max(cx, vw - cx), Math.max(cy, vh - cy)) + 12

  if (activeWaves.length === 0) {
    baseMode = reactMode = bMode; baseSpark = reactSpark = bSpark
  } else if (activeWaves.length >= 2) {
    const oldest = activeWaves.shift()
    if (oldest) {
      document.documentElement.dataset.wpThemeFreeze = '1'
      applyThemeDomSync(oldest.targetMode, oldest.targetSparkColor)
      baseMode = oldest.targetMode; baseSpark = oldest.targetSparkColor
      if (sessionTpl) { sessionTpl.baseMode = oldest.targetMode; sessionTpl.baseSparkColor = oldest.targetSparkColor }
      teardownWave(oldest)
      requestAnimationFrame(() => { delete document.documentElement.dataset.wpThemeFreeze })
    }
  }

  const tplState = ensureTemplate(baseMode, baseSpark)
  if (!tplState) return instantApply()

  if (!overlayEl?.isConnected) {
    overlayEl = document.createElement('div')
    overlayEl.id = 'wp-theme-ripple-overlay'
    overlayEl.setAttribute('aria-hidden', 'true')
    overlayEl.setAttribute('data-lens-ignore', 'true')
    overlayEl.setAttribute('data-spark', 'off')
    document.body.appendChild(overlayEl)
  }
  updateMediaCutoutMask(overlayEl, vw, vh)

  const modeFlipped = targetMode !== curMode
  trackedMode = targetMode; trackedSpark = targetSpark; commitFn = onCommit ?? onPreview

  const isDark = targetMode === 'dark'
  const waveEl = document.createElement('div')
  waveEl.className = `wp-ripple-wave${isDark ? ' dark' : ''}`
  waveEl.setAttribute('data-theme', isDark ? 'wallpaper-vault-dark' : 'wallpaper-vault')
  applyAccentCssVars(waveEl, isDark, targetSpark)

  const clone = tplState.tpl.cloneNode(true)
  const dstTech = clone.querySelector('.tech-text-canvas')
  let wordmarkMirror = null
  if (dstTech) {
    if (!globalThis.__wpTechTextMirrors) globalThis.__wpTechTextMirrors = new Set()
    wordmarkMirror = { canvas: dstTech, ink: isDark ? '#f4f4f8' : '#18181b', accent: targetSpark || '#7c3aed' }
    globalThis.__wpTechTextMirrors.add(wordmarkMirror)
    const srcTech = tplState.rootEl?.querySelector('.tech-text-canvas')
    if (srcTech?.width > 0 && srcTech?.height > 0) {
      dstTech.width = srcTech.width; dstTech.height = srcTech.height
      const dCtx = dstTech.getContext('2d')
      if (dCtx) {
        dCtx.drawImage(srcTech, 0, 0)
        if (targetMode !== tplState.baseMode) {
          dCtx.globalCompositeOperation = 'source-in'
          dCtx.fillStyle = wordmarkMirror.ink
          dCtx.fillRect(0, 0, dstTech.width, dstTech.height)
          dCtx.globalCompositeOperation = 'source-over'
        }
      }
    }
  }
  if (tplState.smallCanvasData.length > 0) {
    const dstSmall = clone.querySelectorAll('canvas:not(.tech-text-canvas):not(.scene-live-frame)')
    for (const item of tplState.smallCanvasData) {
      const dst = dstSmall[item.index]
      if (dst && item.bmp) { dst.width = item.bmp.width; dst.height = item.bmp.height; dst.getContext('2d')?.drawImage(item.bmp, 0, 0) }
    }
  }
  clone.querySelectorAll('[data-wp-theme-option]').forEach(btn => btn.setAttribute('aria-pressed', String(btn.getAttribute('data-wp-theme-option') === targetMode)))
  waveEl.style.clipPath = `circle(0px at ${cx.toFixed(1)}px ${cy.toFixed(1)}px)`
  waveEl.appendChild(clone)
  overlayEl.appendChild(waveEl)

  if (tplState.scrollOffsets.length > 0) {
    const scs = clone.querySelectorAll('.fusion-stage, [class*="overflow-y-auto"]')
    for (const { index, top, left } of tplState.scrollOffsets) {
      if (scs[index]) { if (top > 0) scs[index].scrollTop = top; if (left > 0) scs[index].scrollLeft = left }
    }
  }

  const iconAnims = modeFlipped ? animateWaveThemeIcon(clone, isDark) : []
  const anim = waveEl.animate(
    [
      { clipPath: `circle(0px at ${cx.toFixed(1)}px ${cy.toFixed(1)}px)` },
      { clipPath: `circle(${maxRadius.toFixed(1)}px at ${cx.toFixed(1)}px ${cy.toFixed(1)}px)` },
    ],
    { duration, easing: RIPPLE_EASING, fill: 'forwards' },
  )
  const waveEntry = { el: waveEl, anim, iconAnims, finished: false, targetMode, targetSparkColor: targetSpark, wordmarkMirror }
  activeWaves.push(waveEntry)
  anim.onfinish = () => {
    if (waveEntry.finished) return
    waveEntry.finished = true
    const idx = activeWaves.indexOf(waveEntry)
    if (idx > 0) { activeWaves.slice(0, idx).forEach(teardownWave); activeWaves.splice(0, idx) }
    if (activeWaves.every(w => w.finished)) finalizeSession()
  }
}
