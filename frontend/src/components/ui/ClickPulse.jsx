import { useEffect } from 'react'

/**
 * Zero-rAF pure CSS click echo matching the geometric white cursor family.
 * Spawns a single GPU-composited expanding ring at the click point and cleans up on animationend.
 */
export default function ClickPulse() {
  useEffect(() => {
    const mq = globalThis.matchMedia?.('(prefers-reduced-motion: reduce)')
    const onDown = e => {
      if (e.button !== 0 || mq?.matches) return
      if (document.documentElement.dataset.wpLensActive === '1') return
      const el = document.createElement('span')
      el.className = 'wp-click-pulse'
      el.setAttribute('aria-hidden', 'true')
      el.style.left = `${e.clientX}px`
      el.style.top = `${e.clientY}px`
      el.addEventListener('animationend', () => el.remove(), { once: true })
      document.body.appendChild(el)
    }
    window.addEventListener('pointerdown', onDown, { passive: true, capture: true })
    return () => window.removeEventListener('pointerdown', onDown, { capture: true })
  }, [])

  return null
}
