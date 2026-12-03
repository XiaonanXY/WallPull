export function resolvePixelFlowPalette({ isDark = false, accentColor = '#7c3aed' }) {
  const safeAccent = typeof accentColor === 'string' && /^#[0-9a-fA-F]{6}$/.test(accentColor.trim())
    ? accentColor.trim()
    : '#7c3aed'

  return isDark
    ? {
        surface: 'rgba(24, 24, 34, 0.72)',
        ink: '#f4f4fa',
        accent: safeAccent,
        ambient: 'rgba(244, 244, 250, 0.15)',
        border: 'rgba(255, 255, 255, 0.10)',
      }
    : {
        surface: 'rgba(255, 255, 255, 0.88)',
        ink: '#221c29',
        accent: safeAccent,
        ambient: 'rgba(34, 28, 41, 0.12)',
        border: 'rgba(24, 24, 34, 0.09)',
      }
}
