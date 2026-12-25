import { useEffect, useRef, useState } from 'react'
import { AnimatePresence, motion, useReducedMotion } from 'motion/react'
import { SUPPORTED_LANGUAGES, useI18n } from '../../i18n/index.jsx'
import { arcMotion } from '../arc/arcMotion.js'
import AppIcon from './AppIcon.jsx'

function VehicleSprite({ type }) {
  if (type === 'taxi') {
    return (
      <svg viewBox="0 0 68 28" fill="none" className="block h-full w-full" aria-hidden="true">
        <rect x="26" y="1" width="12" height="5" rx="1.5" fill="#F9C632" stroke="#1E1E1E" strokeWidth="1.2" />
        <path d="M5 19v-5.2c0-1.1.8-2 1.9-2.2l9.2-1.2 6.8-5.7c.9-.7 2-.9 3.1-.9h16.4c1.3 0 2.5.6 3.3 1.6l5.6 5.2 9.4 1.3c1.6.2 2.8 1.6 2.8 3.2V19c0 1.4-1.1 2.5-2.5 2.5H7.5A2.5 2.5 0 0 1 5 19Z" fill="#F9C22B" stroke="#222" strokeWidth="1.4" />
        <path d="M23.5 6.8h8.5v4.6H18.2l5.3-4.6Zm11.2 0h7.8l4.4 4.6H34.7V6.8Z" fill="#7D98A8" stroke="#222" strokeWidth="1.1" />
        <rect x="5" y="15.1" width="58.5" height="2" fill="#272727" opacity="0.22" />
        <rect x="17" y="15.1" width="2.4" height="1.8" fill="#1E1E1E" />
        <rect x="21.5" y="15.1" width="2.4" height="1.8" fill="#1E1E1E" />
        <rect x="26" y="15.1" width="2.4" height="1.8" fill="#1E1E1E" />
        <rect x="30.5" y="15.1" width="2.4" height="1.8" fill="#1E1E1E" />
        <circle cx="62" cy="14.5" r="1.4" fill="#FFF7D1" />
        <circle cx="16.8" cy="21.6" r="4.6" fill="#2A2B2E" stroke="#161616" strokeWidth="1.1" />
        <circle cx="16.8" cy="21.6" r="2.1" fill="#D7D9DC" />
        <circle cx="51.2" cy="21.6" r="4.6" fill="#2A2B2E" stroke="#161616" strokeWidth="1.1" />
        <circle cx="51.2" cy="21.6" r="2.1" fill="#D7D9DC" />
      </svg>
    )
  }
  if (type === 'shinkansen') {
    return (
      <svg viewBox="0 0 220 32" fill="none" className="block h-full w-full" aria-hidden="true">
        <path d="M2 28V10h168c16 0 31 5 44 12.5 2.4 1.4 3.4 3.5 3 5.5H2Z" fill="#F8FAFC" stroke="#2D3748" strokeWidth="1.3" />
        <path d="M2 21h212.5" stroke="#1D4ED8" strokeWidth="2.4" />
        <path d="M2 24.4h214" stroke="#2563EB" strokeWidth="1.1" />
        <path d="M168 12.8c8.5.4 16 2.8 21.5 6.4l-13.5 1.1-8-7.5Z" fill="#1F2937" />
        {[14, 28, 42, 56, 75, 89, 103, 117, 131, 145].map(x => (
          <rect key={x} x={x} y="14" width="9" height="4.4" rx="1" fill="#334155" />
        ))}
        <rect x="69.5" y="10.2" width="1.2" height="17.8" fill="#CBD5E1" />
        <circle cx="209" cy="22.8" r="1.4" fill="#FEF3C7" />
      </svg>
    )
  }
  return (
    <svg viewBox="0 0 228 32" fill="none" className="block h-full w-full" aria-hidden="true">
      <path d="M2 28V10h176c16.5 0 32 5 44 12.2 2.4 1.5 3.6 3.8 3.2 5.8H2Z" fill="#FAF8F5" stroke="#2D3138" strokeWidth="1.3" />
      <path d="M2 20.6h218.5" stroke="#B91C1C" strokeWidth="2.5" />
      <path d="M2 24.3h220" stroke="#C89B3C" strokeWidth="1.3" />
      <path d="M174 12.6c9 .5 17 3 22 6.5l-13.5 1.1-8.5-7.6Z" fill="#1E2430" />
      {[14, 29, 44, 59, 80, 95, 110, 125, 140, 155].map(x => (
        <rect key={x} x={x} y="14" width="10" height="4.3" rx="1" fill="#2A313D" />
      ))}
      <rect x="74" y="10.2" width="1.2" height="17.8" fill="#D1C7B7" />
      <circle cx="216" cy="22.8" r="1.4" fill="#FEF3C7" />
    </svg>
  )
}

function BirdSvg({ stroke = '#5E646C' }) {
  return (
    <svg viewBox="0 0 18 10" fill="none" className="block w-full" aria-hidden="true">
      <path d="M1.5 6.5Q5 1.8 9 5.5Q13 1.8 16.5 6.5" stroke={stroke} strokeWidth="1.5" strokeLinecap="round" fill="none" />
    </svg>
  )
}

function LanternSvg() {
  return (
    <svg viewBox="0 0 18 26" fill="none" className="block w-full" aria-hidden="true">
      <line x1="9" y1="0" x2="9" y2="4" stroke="#8C6D3F" strokeWidth="0.9" />
      <rect x="6" y="3.5" width="6" height="2" rx="0.5" fill="#C99738" />
      <ellipse cx="9" cy="11.5" rx="6.2" ry="6.8" fill="#C9453B" />
      <ellipse cx="9" cy="11.5" rx="3" ry="6.6" fill="#E05A47" opacity="0.7" />
      <rect x="6.5" y="17.8" width="5" height="1.8" rx="0.5" fill="#C99738" />
      <line x1="9" y1="19.6" x2="9" y2="24" stroke="#C9453B" strokeWidth="1.2" strokeLinecap="round" />
    </svg>
  )
}

const EN_BIRDS = [
  { top: '12px', sc: 0.72, dur: '9.5s', delay: '-1.5s', y0: '4px' },
  { top: '22px', sc: 0.56, dur: '11.2s', delay: '-5.2s', y0: '10px' },
  { top: '17px', sc: 0.64, dur: '10.4s', delay: '-7.6s', y0: '0px' },
  { top: '30px', sc: 0.5, dur: '12.5s', delay: '-2.8s', y0: '6px' },
]

const JA_PETALS = ['#F9C6D0', '#F4A5B5', '#FCDCE3', '#F5B2C0']
const ZH_PETALS = ['#F9C9CE', '#F2A6AE', '#FCE0DE']

function SceneDecor({ code }) {
  if (code === 'en') {
    return (
      <>
        <span className="wp-lang-vehicle wp-lang-vehicle--taxi-a"><VehicleSprite type="taxi" /></span>
        <span className="wp-lang-vehicle wp-lang-vehicle--taxi-b"><VehicleSprite type="taxi" /></span>
        {EN_BIRDS.map((b, i) => (
          <span
            key={i}
            className="wp-lang-bird"
            style={{ width: 15, top: b.top, '--sc': b.sc, '--dur': b.dur, '--delay': b.delay, '--y0': b.y0 }}
          >
            <BirdSvg stroke="#5E646C" />
          </span>
        ))}
      </>
    )
  }
  if (code === 'ja') {
    return (
      <>
        <span className="wp-lang-vehicle wp-lang-vehicle--shinkansen"><VehicleSprite type="shinkansen" /></span>
        {Array.from({ length: 11 }, (_, i) => {
          const size = 4.6 + (i % 3) * 1.2
          return (
            <span
              key={i}
              className="wp-lang-petal"
              style={{
                left: `${8 + i * 8.4}%`,
                width: size,
                height: size * 0.72,
                background: JA_PETALS[i % JA_PETALS.length],
                '--dur': `${6.0 + (i % 4) * 1.3}s`,
                '--delay': `-${(i * 0.92).toFixed(2)}s`,
                '--sway': `${10 + (i % 3) * 7}px`,
              }}
            />
          )
        })}
      </>
    )
  }
  return (
    <>
      <span className="wp-lang-vehicle wp-lang-vehicle--fuxing"><VehicleSprite type="fuxing" /></span>
      {Array.from({ length: 8 }, (_, i) => {
        const size = 4.2 + (i % 3) * 1.15
        return (
          <span
            key={i}
            className="wp-lang-petal"
            style={{
              left: `${12 + i * 10.6}%`,
              width: size,
              height: size * 0.7,
              background: ZH_PETALS[i % ZH_PETALS.length],
              '--dur': `${6.6 + (i % 4) * 1.25}s`,
              '--delay': `-${(i * 1.08).toFixed(2)}s`,
              '--sway': `${9 + (i % 3) * 6}px`,
            }}
          />
        )
      })}
      <span className="wp-lang-lantern" style={{ width: 10, right: 20, top: 34, '--dur': '8.4s', '--delay': '-1.2s' }}>
        <LanternSvg />
      </span>
      <span className="wp-lang-lantern" style={{ width: 8.5, right: 196, top: 44, '--dur': '10.0s', '--delay': '-4.8s' }}>
        <LanternSvg />
      </span>
    </>
  )
}

/**
 * Pure, zero-lag language switcher modeled on the reference Video 2 interaction:
 * - Unmounted when closed (0% CPU, 0 running animations, 0 skyline fetches during browsing).
 * - Uses tiny pre-resized WebP landmark skylines (19-26 KB each) and GPU transform motion.
 * - Switches between 简体中文 / English / 日本語 with skyline rise, moving vehicle,
 *   morphing dropdown, gliding hover pill, and 3D spinning wireframe globe.
 */
export default function LanguageMenu() {
  const reduced = Boolean(useReducedMotion())
  const { lang, setLang, t } = useI18n()
  const [open, setOpen] = useState(false)
  const [dropdownOpen, setDropdownOpen] = useState(false)
  const [hoverIdx, setHoverIdx] = useState(-1)
  const rootRef = useRef(null)
  const globeARef = useRef(null)
  const globeBRef = useRef(null)
  const globeRafRef = useRef(0)

  const currentLang = SUPPORTED_LANGUAGES.find(l => l.code === lang) || SUPPORTED_LANGUAGES[0]

  useEffect(() => {
    if (!open) return undefined
    const onDown = e => {
      if (rootRef.current && !rootRef.current.contains(e.target)) {
        setOpen(false)
        setDropdownOpen(false)
      }
    }
    const onKey = e => {
      if (e.key !== 'Escape') return
      if (dropdownOpen) setDropdownOpen(false)
      else setOpen(false)
    }
    document.addEventListener('pointerdown', onDown, true)
    document.addEventListener('keydown', onKey)
    return () => {
      document.removeEventListener('pointerdown', onDown, true)
      document.removeEventListener('keydown', onKey)
    }
  }, [dropdownOpen, open])

  useEffect(() => () => {
    if (globeRafRef.current) globalThis.cancelAnimationFrame(globeRafRef.current)
  }, [])

  const spinGlobe = () => {
    if (reduced) return
    if (globeRafRef.current) globalThis.cancelAnimationFrame(globeRafRef.current)
    const start = performance.now()
    const duration = 640
    const step = now => {
      const p = Math.min(1, (now - start) / duration)
      const eased = 1 - Math.pow(1 - p, 3)
      const angle = eased * Math.PI * 2
      if (globeARef.current) globeARef.current.setAttribute('rx', Math.max(0.25, Math.abs(Math.cos(angle)) * 6.8).toFixed(2))
      if (globeBRef.current) {
        globeBRef.current.setAttribute('rx', Math.max(0.25, Math.abs(Math.sin(angle)) * 6.8).toFixed(2))
        globeBRef.current.setAttribute('opacity', (Math.abs(Math.sin(angle)) * 0.72).toFixed(2))
      }
      if (p < 1) {
        globeRafRef.current = globalThis.requestAnimationFrame(step)
      } else {
        if (globeARef.current) globeARef.current.setAttribute('rx', '2.9')
        if (globeBRef.current) globeBRef.current.setAttribute('opacity', '0')
        globeRafRef.current = 0
      }
    }
    globeRafRef.current = globalThis.requestAnimationFrame(step)
  }

  const selectLanguage = code => {
    setDropdownOpen(false)
    if (code === lang) return
    setLang(code)
    spinGlobe()
  }

  return (
    <div ref={rootRef} className="relative">
      <button
        type="button"
        aria-label={t.language}
        aria-expanded={open}
        onClick={() => setOpen(p => {
          const next = !p
          if (!next) setDropdownOpen(false)
          return next
        })}
        className={`btn btn-sm h-8 w-8 min-w-0 rounded-full px-0 ${open ? 'bg-base-200 text-base-content' : 'btn-ghost'}`}
      >
        <svg className="h-[17px] w-[17px]" viewBox="0 0 20 20" fill="none" stroke="currentColor" strokeWidth="1.55" aria-hidden="true">
          <circle cx="10" cy="10" r="6.8" />
          <line x1="3.4" y1="10" x2="16.6" y2="10" />
          <ellipse cx="10" cy="10" rx="2.9" ry="6.8" />
        </svg>
      </button>

      <AnimatePresence>
        {open ? (
          <motion.div
            role="dialog"
            aria-label={t.language}
            initial={reduced ? { opacity: 0 } : { opacity: 0, scale: 0.95, y: -6 }}
            animate={{ opacity: 1, scale: 1, y: 0 }}
            exit={reduced ? { opacity: 0 } : { opacity: 0, scale: 0.96, y: -4 }}
            transition={reduced ? { duration: 0.1 } : { opacity: { duration: 0.15, ease: arcMotion.ease.enter }, scale: arcMotion.spring.snappy, y: arcMotion.spring.snappy }}
            className="wp-lang-menu absolute top-[calc(100%+10px)] right-0 z-55 w-[276px] overflow-hidden rounded-[22px] border border-base-300/80 bg-base-100 text-base-content shadow-[0_2px_6px_rgba(0,0,0,0.04),0_16px_36px_-8px_rgba(0,0,0,0.14)]"
            style={{ transformOrigin: 'top right' }}
          >
            {/* Pure Full-Width Panoramic Landmark Illustration */}
            <div className={`relative h-[138px] overflow-hidden wp-lang-stage--${lang}`} aria-hidden="true">
              {SUPPORTED_LANGUAGES.map(item => {
                const active = item.code === lang
                return (
                  <div
                    key={item.code}
                    className={`wp-lang-scene wp-lang-scene--${item.code} ${active ? 'is-active' : ''}`}
                  >
                    <img
                      src={item.scene}
                      alt=""
                      decoding="async"
                      className="wp-lang-skyline"
                    />
                    <div className={`wp-lang-ground wp-lang-ground--${item.ground}`} />
                    {active ? <SceneDecor code={item.code} /> : null}
                  </div>
                )
              })}
            </div>

            <div className="h-px bg-base-300/75" role="separator" />

            {/* Pure Language Selector Row */}
            <div className="relative px-3.5 py-3">
              <div className="flex items-center justify-between gap-3">
                <span key={`lg-${lang}`} className="wp-lang-text-swap text-[13.5px] font-medium text-base-content/68">{t.language}</span>
                <button
                  type="button"
                  aria-haspopup="listbox"
                  aria-expanded={dropdownOpen}
                  onClick={() => {
                    const idx = SUPPORTED_LANGUAGES.findIndex(l => l.code === lang)
                    setHoverIdx(idx >= 0 ? idx : 0)
                    setDropdownOpen(p => !p)
                  }}
                  className="inline-flex h-8 shrink-0 items-center gap-2 rounded-full bg-base-200 px-3 text-[12.5px] font-medium whitespace-nowrap text-base-content transition-transform active:scale-95"
                >
                  <span key={currentLang.code} className="wp-lang-text-swap whitespace-nowrap">{currentLang.name}</span>
                  <svg className="h-[15px] w-[15px] shrink-0" viewBox="0 0 20 20" fill="none" stroke="currentColor" strokeWidth="1.5" aria-hidden="true">
                    <circle cx="10" cy="10" r="6.8" />
                    <line x1="3.4" y1="10" x2="16.6" y2="10" />
                    <ellipse ref={globeARef} cx="10" cy="10" rx="2.9" ry="6.8" />
                    <ellipse ref={globeBRef} cx="10" cy="10" rx="5.6" ry="6.8" opacity="0" />
                  </svg>
                </button>
              </div>

              {/* Morphing Language Dropdown anchored to bottom-right pill */}
              <div
                role="listbox"
                aria-label={t.language}
                className={`wp-lang-dropdown absolute right-2.5 bottom-2.5 z-20 w-[148px] rounded-[16px] border border-base-300/80 bg-base-100 p-1.5 shadow-[0_4px_14px_rgba(0,0,0,0.06),0_16px_34px_-6px_rgba(0,0,0,0.16)] ${
                  dropdownOpen ? 'is-open' : ''
                }`}
                onPointerLeave={() => setHoverIdx(-1)}
              >
                <span
                  aria-hidden="true"
                  className="wp-lang-hover-pill"
                  style={{
                    opacity: hoverIdx >= 0 ? 1 : 0,
                    transform: `translateY(${Math.max(0, hoverIdx) * 34}px)`,
                  }}
                />
                {SUPPORTED_LANGUAGES.map((opt, idx) => {
                  const selected = opt.code === lang
                  return (
                    <button
                      key={opt.code}
                      type="button"
                      role="option"
                      aria-selected={selected}
                      onPointerEnter={() => setHoverIdx(idx)}
                      onClick={() => selectLanguage(opt.code)}
                      className="relative z-10 flex h-[34px] w-full items-center justify-between rounded-[10px] px-2.5 text-left text-[13px] font-medium whitespace-nowrap text-base-content"
                    >
                      <span>{opt.name}</span>
                      {selected ? <AppIcon name="check" size={14} /> : null}
                    </button>
                  )
                })}
              </div>
            </div>
          </motion.div>
        ) : null}
      </AnimatePresence>
    </div>
  )
}
