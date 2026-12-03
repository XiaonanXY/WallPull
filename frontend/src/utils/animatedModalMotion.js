/**
 * Inspira UI / Aceternity AnimatedModal motion presets (3D rotateX perspective spring + blur backdrop).
 * Applied across every centered modal except WallpaperDetailDialog (which keeps its 3D card-flip zoom).
 *
 * Perspective is applied per-panel via `transformPerspective` rather than on the blurred backdrop
 * so Chromium WebView2 can composite the modal panel on its own GPU texture layer without forcing
 * per-frame full-screen blur + 3D readbacks.
 */
export const ANIMATED_MODAL_BACKDROP_STYLE = {
  willChange: 'opacity',
}

const GPU_PANEL_STYLE = {
  transformOrigin: '50% 60%',
  willChange: 'transform, opacity',
  backfaceVisibility: 'hidden',
  WebkitBackfaceVisibility: 'hidden',
  contain: 'layout style',
}

export function getAnimatedBackdropMotion(reduceMotion = false) {
  if (reduceMotion) {
    return {
      initial: { opacity: 0 },
      animate: { opacity: 1, transition: { duration: 0.12 } },
      exit: { opacity: 0, transition: { duration: 0.1 } },
    }
  }
  return {
    initial: { opacity: 0 },
    animate: { opacity: 1, transition: { duration: 0.34, ease: [0.22, 1, 0.36, 1] } },
    exit: { opacity: 0, transition: { duration: 0.25, ease: [0.32, 0.72, 0, 1] } },
  }
}

export function getAnimatedModalMotion(variant = 'compact', reduceMotion = false) {
  if (reduceMotion) {
    return {
      initial: { opacity: 0 },
      animate: { opacity: 1, transition: { duration: 0.12 } },
      exit: { opacity: 0, transition: { duration: 0.1 } },
    }
  }

  if (variant === 'large') {
    return {
      initial: { opacity: 0, scale: 0.92, rotateX: 13, y: 20, transformPerspective: 1200 },
      animate: {
        opacity: 1,
        scale: 1,
        rotateX: 0,
        y: 0,
        transformPerspective: 1200,
        transition: { type: 'spring', stiffness: 140, damping: 23, mass: 1.08 },
      },
      exit: {
        opacity: 0,
        scale: 0.95,
        rotateX: 8,
        y: 14,
        transformPerspective: 1200,
        transition: { duration: 0.25, ease: [0.32, 0.72, 0, 1] },
      },
      style: GPU_PANEL_STYLE,
    }
  }

  return {
    initial: { opacity: 0, scale: 0.88, rotateX: 20, y: 24, transformPerspective: 1200 },
    animate: {
      opacity: 1,
      scale: 1,
      rotateX: 0,
      y: 0,
      transformPerspective: 1200,
      transition: { type: 'spring', stiffness: 155, damping: 22, mass: 1.05 },
    },
    exit: {
      opacity: 0,
      scale: 0.92,
      rotateX: 12,
      y: 16,
      transformPerspective: 1200,
      transition: { duration: 0.26, ease: [0.32, 0.72, 0, 1] },
    },
    style: GPU_PANEL_STYLE,
  }
}
