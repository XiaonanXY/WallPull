import { useCallback, useEffect, useRef } from 'react'
import { prefersReducedMotion } from '../appConfig.js'
import { useLatest } from '../utils/canvasKit.js'

export default function Magnet({
  children,
  disabled = false,
  magnetStrength = 7,
  activeTransition = 'transform 180ms cubic-bezier(0.22, 1, 0.36, 1)',
  inactiveTransition = 'transform 420ms cubic-bezier(0.22, 1, 0.36, 1)',
  wrapperClassName = '',
  innerClassName = '',
  ...props
}) {
  const wrapperRef = useRef(null)
  const innerRef = useRef(null)
  const stateRef = useRef({ raf: 0, x: 0, y: 0, active: false })
  const inactiveRef = useLatest(inactiveTransition)

  const reset = useCallback(e => {
    const instant = e === true
    const st = stateRef.current, el = innerRef.current
    cancelAnimationFrame(st.raf)
    st.raf = 0; st.active = false
    if (!el) return
    el.__wpProjectedRect = null
    el.style.transition = instant ? 'none' : inactiveRef.current
    el.style.transform = 'translate3d(0px, 0px, 0px)'
  }, [inactiveRef])

  useEffect(() => {
    const st = stateRef.current, inner = innerRef.current
    const onLens = e => {
      if (e.detail?.active && (st.active || (inner?.style.transform && inner.style.transform !== 'translate3d(0px, 0px, 0px)'))) reset(true)
    }
    globalThis.addEventListener('wp-lens-active-change', onLens)
    return () => {
      globalThis.removeEventListener('wp-lens-active-change', onLens)
      cancelAnimationFrame(st.raf)
      if (inner) inner.__wpProjectedRect = null
    }
  }, [reset])

  const flush = () => {
    const st = stateRef.current, el = innerRef.current, wrap = wrapperRef.current
    st.raf = 0
    if (!el || !wrap) return
    if (document.documentElement.dataset.wpLensActive === '1' || wrap.closest('.is-spring-active')) {
      reset()
      return
    }
    const r = wrap.getBoundingClientRect()
    if (r.width <= 0 || r.height <= 0) return
    const ox = (st.x - (r.left + r.width / 2)) / magnetStrength
    const oy = (st.y - (r.top + r.height / 2)) / magnetStrength
    if (!st.active) { st.active = true; el.style.willChange = 'transform'; el.style.transition = activeTransition }
    el.style.transform = `translate3d(${ox.toFixed(2)}px, ${oy.toFixed(2)}px, 0)`
    el.__wpProjectedRect = { left: r.left + ox, top: r.top + oy, right: r.right + ox, bottom: r.bottom + oy, width: r.width, height: r.height }
  }

  const onEnd = e => {
    if (e.target === innerRef.current && !stateRef.current.active) innerRef.current.style.willChange = 'auto'
  }

  const move = e => {
    if (disabled || !wrapperRef.current || !innerRef.current || prefersReducedMotion()) return
    if (document.documentElement.dataset.wpLensActive === '1' || wrapperRef.current.closest('.is-spring-active')) {
      if (stateRef.current.active) reset()
      return
    }
    const st = stateRef.current
    st.x = e.clientX; st.y = e.clientY
    if (!st.raf) st.raf = requestAnimationFrame(flush)
  }

  return (
    <div
      ref={wrapperRef}
      className={wrapperClassName}
      onPointerEnter={move}
      onPointerMove={move}
      onPointerLeave={reset}
      onPointerCancel={reset}
      style={{ position: 'relative', display: 'inline-block' }}
      {...props}
    >
      <div ref={innerRef} className={innerClassName} onTransitionEnd={onEnd}>{children}</div>
    </div>
  )
}
