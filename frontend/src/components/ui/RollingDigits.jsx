import { AnimatePresence, motion, useReducedMotion } from 'motion/react'

const DIGITS = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9]

function tokenizeRollingText(text) {
  const tokens = []
  const re = /\d+(?:\.\d+)?/g
  let last = 0, numIdx = 0, txtIdx = 0
  let m
  while ((m = re.exec(text)) !== null) {
    if (m.index > last) {
      const seg = text.slice(last, m.index)
      ;[...seg].forEach((ch, i) => tokens.push({ key: `t-${txtIdx}-${i}`, ch, isDigit: false }))
      txtIdx += 1
    }
    const raw = m[0]
    const dotPos = raw.indexOf('.')
    const intPart = dotPos >= 0 ? raw.slice(0, dotPos) : raw
    const fracPart = dotPos >= 0 ? raw.slice(dotPos + 1) : ''
    const intChars = [...intPart]
    intChars.forEach((ch, idx) => {
      const place = intChars.length - 1 - idx
      tokens.push({ key: `n-${numIdx}-i-${place}`, ch, isDigit: true })
    })
    if (dotPos >= 0) {
      tokens.push({ key: `n-${numIdx}-dot`, ch: '.', isDigit: false })
      ;[...fracPart].forEach((ch, idx) => tokens.push({ key: `n-${numIdx}-f-${idx}`, ch, isDigit: true }))
    }
    numIdx += 1
    last = m.index + raw.length
  }
  if (last < text.length) {
    ;[...text.slice(last)].forEach((ch, i) => tokens.push({ key: `t-${txtIdx}-${i}`, ch, isDigit: false }))
  }
  return tokens
}

export default function RollingDigits({ value, className = '' }) {
  const reduced = useReducedMotion()
  const text = String(value ?? '')
  const items = tokenizeRollingText(text)
  const transition = reduced
    ? { duration: 0 }
    : { type: 'spring', stiffness: 420, damping: 34, mass: 0.7 }

  return (
    <span className={`inline-flex items-baseline tabular-nums ${className}`}>
      <span className="sr-only">{text}</span>
      <span aria-hidden="true" className="inline-flex items-baseline select-none">
        <AnimatePresence initial={false} mode="popLayout">
          {items.map(({ key, ch, isDigit }) => (
            <motion.span
              key={key}
              initial={reduced ? false : { opacity: 0, width: 0 }}
              animate={{ opacity: 1, width: 'auto' }}
              exit={reduced ? undefined : { opacity: 0, width: 0 }}
              transition={transition}
              className="relative inline-block overflow-hidden align-baseline"
              style={isDigit ? { height: '1.15em', lineHeight: '1.15em' } : undefined}
            >
              {isDigit ? (
                <>
                  <span className="invisible select-none">0</span>
                  <span
                    className="absolute top-0 left-0 flex flex-col transition-transform duration-200 ease-out"
                    style={{
                      transform: `translateY(${-Number(ch) * 10}%)`,
                      transitionDuration: reduced ? '0ms' : '220ms',
                    }}
                  >
                    {DIGITS.map(d => (
                      <span key={d} className="block text-center" style={{ height: '1.15em', lineHeight: '1.15em' }}>
                        {d}
                      </span>
                    ))}
                  </span>
                </>
              ) : (
                <span>{ch}</span>
              )}
            </motion.span>
          ))}
        </AnimatePresence>
      </span>
    </span>
  )
}
