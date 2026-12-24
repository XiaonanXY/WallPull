import { clamp } from '../../appConfig.js'

export default function ShinyText({
  text,
  children,
  color = 'var(--wp-meta-title, #18181b)',
  shineColor = 'var(--wp-meta-title-shine, #9a9ab0)',
  speed = 2.4,
  delay = 0.8,
  angle = 115,
  shineWidth = 40,
  disabled = false,
  className = '',
  style,
}) {
  const content = children ?? text
  const half = clamp(shineWidth, 10, 120) / 5
  const gradient = disabled
    ? `linear-gradient(${color}, ${color})`
    : `linear-gradient(${angle}deg, ${color} ${50 - half}%, ${shineColor} 50%, ${color} ${50 + half}%)`
  const cycleSec = Math.max(1.2, (Number(speed) || 2.4) + Math.max(0, Number(delay) || 0))

  return (
    <span
      className={`shiny-text${disabled ? '' : ' shiny-text--animated'}${className ? ` ${className}` : ''}`}
      style={{
        maxWidth: '100%',
        ...(/\bblock\b/.test(className) ? { display: 'block' } : null),
        '--wp-shine-base': color,
        '--wp-shine-duration': `${cycleSec.toFixed(2)}s`,
        backgroundImage: gradient,
        backgroundSize: disabled ? '100% 100%' : '260% 100%',
        backgroundPosition: '100% 0%',
        ...style,
      }}
    >
      {content}
    </span>
  )
}
