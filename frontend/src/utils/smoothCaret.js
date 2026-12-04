/**
 * Smooth caret for single-line text inputs.
 * Ported & distilled from dsh-claude-style (MIT License, Copyright (c) 2026 Nwflower):
 * - Hidden mirror measurement matching every font/kerning/padding property
 * - Full IME composition support (compositionstart + post-commit settle)
 * - Instant landing on first focus (zero fly-in), smooth slow glide thereafter
 * - Whole-pixel snapping + blink-only reset without interrupting transform glide
 * - Automatic fallback to native caret if measurement fails
 */
import { prefersReducedMotion } from '../appConfig.js'

const BLINK_NAME = 'wp-caret-blink'
const MIRROR_PROPS = [
  'direction', 'font-family', 'font-size', 'font-size-adjust', 'font-stretch', 'font-style',
  'font-variant', 'font-weight', 'font-feature-settings', 'font-variation-settings', 'font-kerning',
  'letter-spacing', 'word-spacing', 'line-height', 'text-align', 'text-indent', 'text-transform',
  'tab-size', 'padding-top', 'padding-right', 'padding-bottom', 'padding-left',
]

function measureInputCaret(input, hostEl, probeHome) {
  const caretAt = input.selectionEnd
  if (caretAt === null || input.selectionStart !== caretAt) return null
  const style = getComputedStyle(input)
  const mirror = document.createElement('div')
  mirror.style.cssText =
    'position:fixed;top:-9999px;left:-9999px;visibility:hidden;pointer-events:none;' +
    'margin:0;border:0;box-sizing:content-box;white-space:pre;height:auto;overflow:hidden'
  for (let i = 0; i < MIRROR_PROPS.length; i += 1) {
    mirror.style.setProperty(MIRROR_PROPS[i], style.getPropertyValue(MIRROR_PROPS[i]))
  }
  const beforeText = input.value.slice(0, caretAt)
  mirror.textContent = beforeText
  const marker = document.createElement('span')
  marker.textContent = '\u200b'
  mirror.appendChild(marker)
  probeHome.appendChild(mirror)

  const mirrorRect = mirror.getBoundingClientRect()
  const markerRect = marker.getClientRects()[0]
  mirror.remove()
  if (!markerRect) return null

  const fieldRect = input.getBoundingClientRect()
  const hostRect = hostEl.getBoundingClientRect()
  const hostStyle = getComputedStyle(hostEl)
  const scaleX = hostEl.offsetWidth > 0 ? hostRect.width / hostEl.offsetWidth : 1
  const scaleY = hostEl.offsetHeight > 0 ? hostRect.height / hostEl.offsetHeight : 1

  // Never use input.clientLeft on Chromium: Blink includes padding-left inside <input>.clientLeft,
  // which would double-count padding-left (already copied onto mirror via MIRROR_PROPS).
  const borderLeft = Number.parseFloat(style.borderLeftWidth) || 0
  const borderRight = Number.parseFloat(style.borderRightWidth) || 0
  const borderTop = Number.parseFloat(style.borderTopWidth) || 0
  const borderBottom = Number.parseFloat(style.borderBottomWidth) || 0
  const hostBorderLeft = Number.parseFloat(hostStyle.borderLeftWidth) || 0
  const hostBorderTop = Number.parseFloat(hostStyle.borderTopWidth) || 0
  const padTop = Number.parseFloat(style.paddingTop) || 0
  const padBottom = Number.parseFloat(style.paddingBottom) || 0

  const inputW = input.offsetWidth || (fieldRect.width / (scaleX || 1))
  const inputH = input.offsetHeight || (fieldRect.height / (scaleY || 1))
  const contentH = Math.max(0, inputH - borderTop - borderBottom - padTop - padBottom)
  const fontSize = Number.parseFloat(style.fontSize) || 13
  const rawH = markerRect.height > 0 ? markerRect.height : fontSize * 1.25
  const height = Math.min(Math.max(12, Math.round(rawH)), Math.max(12, Math.round(contentH || rawH)))

  const dx = markerRect.left - mirrorRect.left
  const localX = borderLeft + dx - input.scrollLeft
  if (localX < borderLeft - 1 || localX > inputW - borderRight + 1) return null

  const inputOffsetX = (fieldRect.left - hostRect.left) / (scaleX || 1) - hostBorderLeft
  const inputOffsetY = (fieldRect.top - hostRect.top) / (scaleY || 1) - hostBorderTop
  const x = Math.round(inputOffsetX + localX)
  const y = Math.round(inputOffsetY + borderTop + padTop + Math.max(0, (contentH - height) / 2))
  return { x, y, height }
}

export function attachSmoothCaret(input, hostEl) {
  if (!input || !hostEl || typeof document === 'undefined') return () => {}
  if (prefersReducedMotion()) return () => {}

  let disposed = false
  let visible = false
  let rafId = 0
  let restoreRaf = 0
  let compRaf = 0

  const caretEl = document.createElement('div')
  caretEl.className = 'wp-caret-layer'
  caretEl.setAttribute('aria-hidden', 'true')
  hostEl.appendChild(caretEl)

  const probeHome = document.createElement('div')
  probeHome.style.cssText = 'position:fixed;top:0;left:0;width:0;height:0;overflow:hidden;pointer-events:none'
  probeHome.setAttribute('aria-hidden', 'true')
  document.body.appendChild(probeHome)

  const hide = () => {
    visible = false
    caretEl.removeAttribute('data-visible')
    input.removeAttribute('data-wp-smooth-caret')
  }

  const syncNow = () => {
    rafId = 0
    if (disposed) return
    if (document.activeElement !== input || input.disabled || input.readOnly) {
      hide()
      return
    }
    const box = measureInputCaret(input, hostEl, probeHome)
    if (!box || box.height <= 0) {
      hide()
      return
    }
    const { x, y, height } = box

    const fresh = !visible
    if (fresh) caretEl.style.transitionProperty = 'none'
    caretEl.style.transform = `translate3d(${x}px, ${y}px, 0)`
    caretEl.style.height = `${height}px`
    if (fresh) {
      visible = true
      caretEl.setAttribute('data-visible', '1')
      if (restoreRaf) globalThis.cancelAnimationFrame(restoreRaf)
      restoreRaf = globalThis.requestAnimationFrame(() => {
        restoreRaf = 0
        if (!disposed) caretEl.style.transitionProperty = ''
      })
    }
    input.setAttribute('data-wp-smooth-caret', '1')

    // Restart blink cycle without touching the ongoing transform glide
    if (typeof caretEl.getAnimations === 'function') {
      for (const anim of caretEl.getAnimations()) {
        if (anim.animationName === BLINK_NAME) {
          try { anim.currentTime = 0 } catch { /* ignore */ }
        }
      }
    }
  }

  const schedule = () => {
    if (disposed || rafId) return
    rafId = globalThis.requestAnimationFrame(syncNow)
  }

  const onCompEnd = () => {
    if (compRaf) globalThis.cancelAnimationFrame(compRaf)
    compRaf = globalThis.requestAnimationFrame(() => { compRaf = 0; schedule() })
  }

  const onSelectionChange = () => {
    if (document.activeElement === input || visible) schedule()
  }

  input.addEventListener('focus', schedule)
  input.addEventListener('blur', hide)
  input.addEventListener('input', schedule)
  input.addEventListener('keydown', schedule)
  input.addEventListener('keyup', schedule)
  input.addEventListener('pointerdown', schedule)
  input.addEventListener('pointerup', schedule)
  input.addEventListener('scroll', schedule, { passive: true })
  input.addEventListener('compositionstart', schedule)
  input.addEventListener('compositionupdate', schedule)
  input.addEventListener('compositionend', onCompEnd)
  input.addEventListener('wp-caret-sync', schedule)
  document.addEventListener('selectionchange', onSelectionChange)
  globalThis.addEventListener('resize', schedule, { passive: true })

  if (document.activeElement === input) schedule()

  return () => {
    disposed = true
    if (rafId) globalThis.cancelAnimationFrame(rafId)
    if (restoreRaf) globalThis.cancelAnimationFrame(restoreRaf)
    if (compRaf) globalThis.cancelAnimationFrame(compRaf)
    input.removeEventListener('focus', schedule)
    input.removeEventListener('blur', hide)
    input.removeEventListener('input', schedule)
    input.removeEventListener('keydown', schedule)
    input.removeEventListener('keyup', schedule)
    input.removeEventListener('pointerdown', schedule)
    input.removeEventListener('pointerup', schedule)
    input.removeEventListener('scroll', schedule)
    input.removeEventListener('compositionstart', schedule)
    input.removeEventListener('compositionupdate', schedule)
    input.removeEventListener('compositionend', onCompEnd)
    input.removeEventListener('wp-caret-sync', schedule)
    document.removeEventListener('selectionchange', onSelectionChange)
    globalThis.removeEventListener('resize', schedule)
    input.removeAttribute('data-wp-smooth-caret')
    caretEl.remove()
    probeHome.remove()
  }
}
