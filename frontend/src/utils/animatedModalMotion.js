/**
 * AnimatedModal motion presets (3D rotateX perspective spring + blur backdrop).
 * transformPerspective lives on the panel so Chromium composites it without full-screen blur readbacks.
 */
export const ANIMATED_MODAL_BACKDROP_STYLE = { willChange: 'opacity' }

const GPU_PANEL_STYLE = {
  transformOrigin: '50% 60%',
  willChange: 'transform, opacity',
  backfaceVisibility: 'hidden',
  WebkitBackfaceVisibility: 'hidden',
  contain: 'layout style',
}

const REDUCED_FADE = {
  initial: { opacity: 0 },
  animate: { opacity: 1, transition: { duration: 0.12 } },
  exit: { opacity: 0, transition: { duration: 0.1 } },
}

export function getAnimatedBackdropMotion(reduceMotion = false) {
  if (reduceMotion) return REDUCED_FADE
  return {
    initial: { opacity: 0 },
    animate: { opacity: 1, transition: { duration: 0.34, ease: [0.22, 1, 0.36, 1] } },
    exit: { opacity: 0, transition: { duration: 0.25, ease: [0.32, 0.72, 0, 1] } },
  }
}

export function getAnimatedModalMotion(variant = 'compact', reduceMotion = false) {
  if (reduceMotion) return REDUCED_FADE
  const large = variant === 'large'
  return {
    initial: { opacity: 0, scale: large ? 0.92 : 0.88, rotateX: large ? 13 : 20, y: large ? 20 : 24, transformPerspective: 1200 },
    animate: {
      opacity: 1, scale: 1, rotateX: 0, y: 0, transformPerspective: 1200,
      transition: { type: 'spring', stiffness: large ? 140 : 155, damping: large ? 23 : 22, mass: large ? 1.08 : 1.05 },
    },
    exit: {
      opacity: 0, scale: large ? 0.95 : 0.92, rotateX: large ? 8 : 12, y: large ? 14 : 16, transformPerspective: 1200,
      transition: { duration: large ? 0.25 : 0.26, ease: [0.32, 0.72, 0, 1] },
    },
    style: GPU_PANEL_STYLE,
  }
}
