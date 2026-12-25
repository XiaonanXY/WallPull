/**
 * Unified WallPull motion tokens.
 * Subtle damped cushion springs (small bounce, zero cartoon wobble) paired with
 * crisp enter/exit easings so every control, menu, pill, and modal shares one physical feel.
 */
export const arcMotion = {
  duration: {
    instant: 0.12,
    fast: 0.16,
    exit: 0.15,
    standard: 0.22,
  },
  ease: {
    enter: [0.22, 1, 0.36, 1],
    exit: [0.4, 0, 1, 1],
    standard: [0.22, 1, 0.36, 1],
  },
  spring: {
    snappy: { type: 'spring', visualDuration: 0.24, bounce: 0.08 },
    smooth: { type: 'spring', visualDuration: 0.3, bounce: 0.05 },
    morph: { type: 'spring', visualDuration: 0.3, bounce: 0.08 },
    soft: { type: 'spring', visualDuration: 0.32, bounce: 0.12 },
  },
  blur: {
    subtle: 2,
    soft: 4,
  },
}
