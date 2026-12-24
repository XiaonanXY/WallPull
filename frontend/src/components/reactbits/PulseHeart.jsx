import { useEffect, useRef, useState } from 'react'
import { prefersReducedMotion } from '../../appConfig.js'

const HEART_PATH =
  'M2 8.69444C2 13.0348 7.58942 17.858 10.4107 19.9677C11.3601 20.6776 12.6399 20.6776 13.5893 19.9677C16.4106 17.858 22 13.0348 22 8.69444C22 5.82563 19.8947 3.5 17 3.5C15.5 3.5 14 4 12 6C10 4 8.5 3.5 7 3.5C4.10526 3.5 2 5.82563 2 8.69444Z'
const OUT = 0.4

const swellOf = (t, c) => {
  if (t <= 0) return 0
  if (t < OUT) return 1 - (1 - t / OUT) ** 3
  const u = (t - OUT) / (1 - OUT) - 1
  return -(c + 1) * u ** 3 - c * u ** 2
}

export default function PulseHeart({
  liked: likedProp = false,
  onChange,
  size = 18,
  corner = 999,
  likedColor = '#ff4d6d',
  idleColor = '#8b8b93',
  pillColor = 'rgba(15, 15, 22, 0.78)',
  duration = 520,
  disabled = false,
  label = '收藏',
  className = '',
}) {
  const [shown, setShown] = useState(likedProp)
  const rootRef = useRef(null)
  const pillRef = useRef(null)
  const glyphRef = useRef(null)
  const rafRef = useRef(0)
  const viaPointerRef = useRef(false)
  const latestLikedRef = useRef(likedProp)
  latestLikedRef.current = likedProp

  useEffect(() => {
    if (!rafRef.current) setShown(likedProp)
  }, [likedProp])

  useEffect(() => () => cancelAnimationFrame(rafRef.current), [])

  const runBurst = nextLiked => {
    const root = rootRef.current
    const pill = pillRef.current
    const glyph = glyphRef.current
    if (!root || !pill || !glyph) return
    root.dataset.running = ''
    let swapped = false
    let prev = 0
    const t0 = performance.now()
    const tick = now => {
      const t = Math.min(1, (now - t0) / duration)
      const step = prev ? now - prev : 16.67
      prev = now
      const s = swellOf(t, 1.7)
      const k = 1 - 0.7 * s
      glyph.setAttribute('transform', `translate(12 12) scale(${k}) translate(-12 -12)`)
      pill.style.transform = `scale(${1 - 0.03 * s})`
      if (!swapped && t + step / 2 / duration >= OUT) {
        swapped = true
        root.dataset.liked = String(nextLiked)
        setShown(nextLiked)
      }
      if (t < 1) {
        rafRef.current = requestAnimationFrame(tick)
        return
      }
      rafRef.current = 0
      glyph.removeAttribute('transform')
      pill.style.transform = ''
      delete root.dataset.running
      setShown(latestLikedRef.current)
    }
    rafRef.current = requestAnimationFrame(tick)
  }

  return (
    <button
      ref={rootRef}
      type="button"
      aria-pressed={likedProp}
      aria-label={label}
      disabled={disabled}
      data-liked={String(shown)}
      data-no-count=""
      className={`pulse-heart${className ? ` ${className}` : ''}`}
      style={{
        '--ph-size': `${size}px`,
        '--ph-corner': `${corner}px`,
        '--ph-pill': pillColor,
        '--ph-idle': idleColor,
        '--ph-liked': likedColor,
        '--ph-stroke': `${(1.5 * size) / 24}px`,
      }}
      onPointerDown={e => {
        if (e.button !== 0 || disabled) return
        viaPointerRef.current = true
        if (!prefersReducedMotion() && rootRef.current) rootRef.current.dataset.pressed = ''
      }}
      onPointerUp={() => { if (rootRef.current) delete rootRef.current.dataset.pressed }}
      onPointerLeave={() => { if (rootRef.current) delete rootRef.current.dataset.pressed }}
      onPointerCancel={() => {
        viaPointerRef.current = false
        if (rootRef.current) delete rootRef.current.dataset.pressed
      }}
      onKeyDown={() => { viaPointerRef.current = false }}
      onClick={e => {
        if (disabled || rafRef.current) return
        const pointer = viaPointerRef.current && e.detail !== 0
        viaPointerRef.current = false
        const next = !likedProp
        onChange?.(next)
        if (pointer && !prefersReducedMotion()) runBurst(next)
        else setShown(next)
      }}
    >
      <span ref={pillRef} className="pulse-heart__pill">
        <span className="pulse-heart__heart" aria-hidden="true">
          <svg viewBox="0 0 24 24">
            <g ref={glyphRef}>
              <path d={HEART_PATH} vectorEffect="non-scaling-stroke" />
            </g>
          </svg>
        </span>
      </span>
    </button>
  )
}
