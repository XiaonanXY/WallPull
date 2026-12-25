import { arcMotion } from '../components/arc/arcMotion.js'

/**
 * Unified modal motion presets (clean GPU scale + micro-lift on the shared WallPull spring).
 * Replaces the heavy 3D rotateX flip so high-frequency tool dialogs settle calmly and crisply
 * on Chromium WebView2 with pure transform + opacity compositing.
 */
export const ANIMATED_MODAL_BACKDROP_STYLE = {
  willChange: 'opacity',
}

const GPU_PANEL_STYLE = {
  transformOrigin: '50% 52%',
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
    animate: { opacity: 1, transition: { duration: 0.22, ease: arcMotion.ease.enter } },
    exit: { opacity: 0, transition: { duration: 0.15, ease: arcMotion.ease.exit } },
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
      initial: { opacity: 0, scale: 0.962, y: 12 },
      animate: {
        opacity: 1,
        scale: 1,
        y: 0,
        transition: {
          opacity: { duration: 0.18, ease: arcMotion.ease.enter },
          scale: arcMotion.spring.smooth,
          y: arcMotion.spring.smooth,
        },
      },
      exit: {
        opacity: 0,
        scale: 0.974,
        y: 6,
        transition: { duration: arcMotion.duration.exit, ease: arcMotion.ease.exit },
      },
      style: GPU_PANEL_STYLE,
    }
  }

  return {
    initial: { opacity: 0, scale: 0.952, y: 10 },
    animate: {
      opacity: 1,
      scale: 1,
      y: 0,
      transition: {
        opacity: { duration: 0.16, ease: arcMotion.ease.enter },
        scale: arcMotion.spring.snappy,
        y: arcMotion.spring.snappy,
      },
    },
    exit: {
      opacity: 0,
      scale: 0.968,
      y: 5,
      transition: { duration: arcMotion.duration.exit, ease: arcMotion.ease.exit },
    },
    style: GPU_PANEL_STYLE,
  }
}
