import { useRef } from 'react'
import { prefersReducedMotion } from '../appConfig.js'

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
  const rectRef = useRef(null)

  const reset = () => {
    rectRef.current = null
    if (!innerRef.current) return
    innerRef.current.style.transition = inactiveTransition
    innerRef.current.style.transform = 'translate(0px, 0px)'
  }

  const move = (event, refresh = false) => {
    if (disabled || !wrapperRef.current || !innerRef.current || prefersReducedMotion()) return
    if (refresh || !rectRef.current) rectRef.current = wrapperRef.current.getBoundingClientRect()
    const rect = rectRef.current
    const offsetX = (event.clientX - (rect.left + rect.width / 2)) / magnetStrength
    const offsetY = (event.clientY - (rect.top + rect.height / 2)) / magnetStrength
    innerRef.current.style.transition = activeTransition
    innerRef.current.style.transform = `translate(${offsetX}px, ${offsetY}px)`
  }

  return (
    <div
      ref={wrapperRef}
      className={wrapperClassName}
      onPointerEnter={e => move(e, true)}
      onPointerMove={e => move(e, false)}
      onPointerLeave={reset}
      style={{ position: 'relative', display: 'inline-block' }}
      {...props}
    >
      <div ref={innerRef} className={innerClassName}>{children}</div>
    </div>
  )
}
