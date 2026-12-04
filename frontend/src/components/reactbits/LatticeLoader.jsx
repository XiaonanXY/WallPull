const PATTERNS = {
  orbit: { cells: [0, 1, 2, 7, null, 3, 6, 5, 4], loop: 8, scale: 1.2 },
  dots: { cells: [0, 1, 2, 0, 1, 2, 0, 1, 2], loop: 3, scale: 2.4 },
}

export default function LatticeLoader({
  label = '加载中',
  pattern = 'orbit',
  color = 'currentColor',
  cellSize = 4,
  gap = 2,
  fontSize = 13,
  step = 90,
  idleOpacity = 0.15,
  className = '',
  style,
}) {
  const pat = PATTERNS[pattern] || PATTERNS.orbit
  const d = step * pat.scale
  const cycle = Math.round(pat.loop * d)

  return (
    <span
      role="status"
      className={`lattice-loader${className ? ` ${className}` : ''}`}
      style={{
        '--ll-cell': `${cellSize}px`,
        '--ll-gap': `${gap}px`,
        '--ll-font': `${fontSize}px`,
        '--ll-color': color,
        '--ll-idle': idleOpacity,
        '--ll-cycle': `${cycle}ms`,
        ...style,
      }}
    >
      <span className="lattice-loader__grid" aria-hidden="true">
        {pat.cells.map((unit, i) => (
          <span
            key={i}
            className="lattice-loader__cell"
            data-hole={unit == null ? '' : undefined}
            style={unit == null ? undefined : { animationDelay: `${Math.round(unit * d)}ms` }}
          />
        ))}
      </span>
      <span className="lattice-loader__label">{label}</span>
    </span>
  )
}
