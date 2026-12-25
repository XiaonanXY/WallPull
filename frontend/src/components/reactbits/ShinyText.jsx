export default function ShinyText({
  text,
  children,
  color = 'var(--wp-meta-title, #18181b)',
  className = '',
  style,
}) {
  const content = children ?? text

  return (
    <span
      className={`shiny-text${className ? ` ${className}` : ''}`}
      style={{
        maxWidth: '100%',
        ...(/\bblock\b/.test(className) ? { display: 'block' } : null),
        '--wp-shine-base': color,
        color,
        ...style,
      }}
    >
      {content}
    </span>
  )
}
