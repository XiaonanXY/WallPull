import { useEffect } from 'react'
import { createPortal } from 'react-dom'
import { AnimatePresence, motion, useReducedMotion } from 'motion/react'
import useEscapeLayer from '../../hooks/useEscapeLayer.js'
import {
  ANIMATED_MODAL_BACKDROP_STYLE,
  getAnimatedBackdropMotion,
  getAnimatedModalMotion,
} from '../../utils/animatedModalMotion.js'

/**
 * Unified Portal + animated backdrop + centralized LIFO Escape layer.
 * Never steals focus or draws Tab focus rings.
 */
export default function ModalShell({
  open = false,
  onClose,
  priority = 50,
  variant = 'compact',
  backdropClassName = 'z-55 bg-black/52 p-4 backdrop-blur-[3px]',
  panelClassName = '',
  role = 'dialog',
  ariaLabel,
  ariaLabelledBy,
  asForm = false,
  onSubmit,
  dismissible = true,
  initialFocusRef = null,
  children,
}) {
  const reduceMotion = useReducedMotion()

  useEscapeLayer(Boolean(open), priority, () => {
    if (dismissible) onClose?.()
  })

  useEffect(() => {
    if (!open || !initialFocusRef) return undefined
    const frame = globalThis.requestAnimationFrame(() => {
      initialFocusRef.current?.focus?.({ preventScroll: true })
    })
    return () => globalThis.cancelAnimationFrame(frame)
  }, [initialFocusRef, open])

  if (typeof document === 'undefined') return null

  const backdropMotion = getAnimatedBackdropMotion(reduceMotion)
  const panelMotion = getAnimatedModalMotion(variant, reduceMotion)
  const PanelTag = asForm ? motion.form : motion.div

  return createPortal(
    <AnimatePresence>
      {open ? (
        <motion.div
          className={`fixed inset-0 flex items-center justify-center ${backdropClassName}`}
          style={ANIMATED_MODAL_BACKDROP_STYLE}
          {...backdropMotion}
          onMouseDown={event => {
            if (dismissible && event.target === event.currentTarget) {
              onClose?.()
            }
          }}
        >
          <PanelTag
            role={role}
            aria-modal="true"
            aria-label={ariaLabel}
            aria-labelledby={ariaLabelledBy}
            className={`outline-none ${panelClassName}`}
            onSubmit={asForm ? onSubmit : undefined}
            {...panelMotion}
          >
            {children}
          </PanelTag>
        </motion.div>
      ) : null}
    </AnimatePresence>,
    document.body,
  )
}
