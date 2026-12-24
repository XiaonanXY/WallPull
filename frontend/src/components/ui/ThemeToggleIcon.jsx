import AppIcon from './AppIcon.jsx'

/**
 * Centered dual-layer Sun/Moon icon.
 * Visibility in steady state is driven by `@scope([data-theme=...])` CSS;
 * during circular theme transitions, `themeTransition.js` drives a zero-latency
 * WAAPI cross-spin at t=0ms locked to the exact 16x16 center.
 */
export default function ThemeToggleIcon({ size = 16 }) {
  return (
    <span className="wp-ti-box" aria-hidden="true">
      <span className="wp-ti-layer wp-ti-sun">
        <AppIcon name="sun" size={size} />
      </span>
      <span className="wp-ti-layer wp-ti-moon">
        <AppIcon name="moon" size={size} />
      </span>
    </span>
  )
}
