import { useEffect, useRef } from 'react'
import { clamp, prefersReducedMotion } from '../../appConfig.js'
export default function ShinyText({
  text,
  children,
  color = '#b5b5b5',
  shineColor = '#ffffff',
  speed = 2,
  delay = 0,
  angle = 120,
  shineWidth = 40,
  disabled = false,
  className = '',
  style,
}) {
  const rootRef = useRef(null)
  const content = children ?? text

  useEffect(() => {
    const el = rootRef.current
    if (!el || disabled || prefersReducedMotion() || typeof el.animate !== 'function') return undefined

    let anim = null
    let timer = 0
    let visible = true
    let alive = true
    const durMs = Math.max(200, (Number(speed) || 2) * 1000)
    const waitMs = Math.max(0, (Number(delay) || 0) * 1000)

    const stop = () => {
      globalThis.clearTimeout(timer)
      timer = 0
      if (anim) {
        anim.onfinish = null
        anim.cancel()
        anim = null
      }
    }

    const start = () => {
      if (!alive || !visible || document.hidden) return
      stop()
      anim = el.animate(
        [{ backgroundPosition: '0% 0%' }, { backgroundPosition: '100% 0%' }],
        {
          duration: durMs,
          easing: 'ease-in-out',
          iterations: waitMs <= 0 ? Infinity : 1,
          fill: 'forwards',
        },
      )
      if (waitMs > 0) {
        anim.onfinish = () => {
          anim = null
          if (!alive || !visible || document.hidden) return
          timer = globalThis.setTimeout(start, waitMs)
        }
      }
    }

    const observer = new IntersectionObserver(entries => {
      visible = entries.some(e => e.isIntersecting)
      if (visible) start()
      else stop()
    })
    const onVisibility = () => {
      if (document.hidden) stop()
      else if (visible) start()
    }
    observer.observe(el)
    document.addEventListener('visibilitychange', onVisibility)
    start()

    return () => {
      alive = false
      stop()
      observer.disconnect()
      document.removeEventListener('visibilitychange', onVisibility)
    }
  }, [delay, disabled, speed])

  const half = clamp(shineWidth, 10, 120) / 6
  const gradient = disabled
    ? `linear-gradient(${color}, ${color})`
    : `linear-gradient(${angle}deg, ${color} ${50 - half}%, ${shineColor} 50%, ${color} ${50 + half}%)`

  return (
    <span
      ref={rootRef}
      className={`shiny-text${className ? ` ${className}` : ''}`}
      style={{
        backgroundImage: gradient,
        backgroundSize: disabled ? '100% 100%' : '300% 100%',
        ...style,
      }}
    >
      {content}
    </span>
  )
}
