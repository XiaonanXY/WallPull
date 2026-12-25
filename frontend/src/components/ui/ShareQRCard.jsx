import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import qrcode from 'qrcode-generator'
import AppIcon from './AppIcon.jsx'
import LiquidToggle from './LiquidToggle.jsx'
import { DotMatrixPinDisplay } from './OtpPinInput.jsx'
import { useI18n } from '../../i18n/index.jsx'

function hash2D(r, c, salt = 0) {
  let n = Math.imul(r + 13, 374761393) ^ Math.imul(c + 29, 668265263) ^ Math.imul(salt + 7, 1274126177)
  n = Math.imul(n ^ (n >>> 13), 1274126177)
  return ((n ^ (n >>> 16)) >>> 0) / 4294967295
}

function springEase(t) {
  if (t <= 0) return 0
  if (t >= 1) return 1
  return 1 - Math.exp(-6.2 * t) * Math.cos(11.4 * t)
}

function easeOutCubic(t) {
  return 1 - Math.pow(1 - Math.max(0, Math.min(1, t)), 3)
}

function parseCssColorRgb(str, fallback = [124, 58, 237]) {
  if (typeof str !== 'string') return fallback
  const hex = str.trim()
  if (/^#[0-9a-fA-F]{6}$/.test(hex)) {
    return [parseInt(hex.slice(1, 3), 16), parseInt(hex.slice(3, 5), 16), parseInt(hex.slice(5, 7), 16)]
  }
  const m = hex.match(/rgb\((\d+),\s*(\d+),\s*(\d+)\)/)
  if (m) return [Number(m[1]), Number(m[2]), Number(m[3])]
  return fallback
}

function lerpColor(a, b, t) {
  const k = Math.max(0, Math.min(1, t))
  return `rgb(${Math.round(a[0] + (b[0] - a[0]) * k)}, ${Math.round(a[1] + (b[1] - a[1]) * k)}, ${Math.round(a[2] + (b[2] - a[2]) * k)})`
}

function buildQrData(text) {
  let size = 21
  let rows = Array.from({ length: 21 }, () => '0'.repeat(21))
  try {
    const q = qrcode(0, 'M')
    q.addData(String(text || 'http://127.0.0.1:53417'))
    q.make()
    size = q.getModuleCount()
    rows = []
    for (let r = 0; r < size; r += 1) {
      let s = ''
      for (let c = 0; c < size; c += 1) s += q.isDark(r, c) ? '1' : '0'
      rows.push(s)
    }
  } catch { /* fallback empty matrix */ }

  const finders = [
    { x: 0, y: 0, startX: 0, startY: -5.4, delay: 0.0 },
    { x: size - 7, y: 0, startX: size - 7, startY: -4.6, delay: 0.08 },
    { x: 0, y: size - 7, startX: 0, startY: 2.2, delay: 0.13 },
  ]
  const alignCoord = size >= 25 ? size - 9 : -1
  const align = alignCoord >= 0
    ? { x: alignCoord, y: alignCoord, startX: alignCoord + 2.2, startY: Math.max(8, alignCoord - 6.8), delay: 0.2 }
    : null

  const inFinder = (r, c) => (r < 7 && c < 7) || (r < 7 && c >= size - 7) || (r >= size - 7 && c < 7)
  const inAlign = (r, c) => align && r >= align.y && r < align.y + 5 && c >= align.x && c < align.x + 5

  const dataModules = []
  for (let r = 0; r < size; r += 1) {
    for (let c = 0; c < size; c += 1) {
      if (rows[r][c] !== '1' || inFinder(r, c) || inAlign(r, c)) continue
      const j = hash2D(r, c, 1)
      const j2 = hash2D(r, c, 2)
      const j3 = hash2D(r, c, 3)
      const distCenter = Math.hypot(c - (size - 1) / 2, r - (size - 1) / 2)
      dataModules.push({
        r, c,
        inDelay: 0.34 + (c / Math.max(1, size - 1)) * 1.12 + (j - 0.5) * 0.22,
        outDelay: j2 * 0.28 + (distCenter / size) * 0.09,
        scatterX: (j2 - 0.5) * 1.9,
        scatterY: -1.4 - j3 * 1.8,
        outScatterX: (j - 0.5) * 1.6,
        outScatterY: (j3 - 0.5) * 1.8,
      })
    }
  }
  return { size, rows, finders, align, dataModules }
}

/**
 * Unified LAN pairing card combining the choreographed QR code and the 4-digit pairing PIN.
 * - Freezes the exact previously visible QR matrix during exit animation so turning the switch OFF
 *   smoothly erases the current QR instead of morphing into a different code first.
 * - Inline PIN display + Copy (dashed underline) + Rotate PIN + Unpair controls keep the whole tab compact.
 */
export default function ShareQRCard({
  enabled = true,
  address = 'http://127.0.0.1:53417',
  pairPin = '----',
  trustedCount = 0,
  peerCount = 0,
  accentColor = '#7c3aed',
  isDark = false,
  isNative = false,
  onToggle,
  onRotatePin,
  onUnpairAll,
  onPinCopied,
}) {
  const { t } = useI18n()
  const canvasRef = useRef(null)
  const frameRef = useRef(null)
  const reducedMotion = typeof globalThis !== 'undefined' && globalThis.matchMedia?.('(prefers-reduced-motion: reduce)').matches
  const modeRef = useRef(enabled ? (reducedMotion ? 'on' : 'entering') : 'off')
  const modeStartRef = useRef(0)
  const mountedRef = useRef(false)
  const pulseStartRef = useRef(null)
  const rafRef = useRef(0)
  const copyTimerRef = useRef(0)
  const prevPeersRef = useRef(peerCount)
  const prevEnabledRef = useRef(enabled)

  const [copied, setCopied] = useState(false)
  const [confirmUnpair, setConfirmUnpair] = useState(false)
  const [showOffLabel, setShowOffLabel] = useState(!enabled)
  const offLabelTimerRef = useRef(0)

  // Only update live QR data while enabled; keep the exact prior matrix frozen during exit animation!
  const lastValidAddressRef = useRef(address)
  const lastValidPinRef = useRef(pairPin)
  if (enabled && address) {
    lastValidAddressRef.current = address
  }
  if (enabled && pairPin && pairPin !== '----') {
    lastValidPinRef.current = pairPin
  }
  const activeAddress = enabled ? (address || lastValidAddressRef.current) : lastValidAddressRef.current
  const activePin = enabled ? (pairPin && pairPin !== '----' ? pairPin : lastValidPinRef.current) : lastValidPinRef.current
  const qrPayload = useMemo(() => {
    const raw = String(activeAddress || '').trim()
    const base = /^https?:\/\//i.test(raw) ? raw : `http://${raw || '127.0.0.1:53417'}`
    const pin = String(activePin || '').trim()
    return pin && pin !== '----' && !/[?&]pin=/.test(base)
      ? `${base}${base.includes('?') ? '&' : '?'}pin=${encodeURIComponent(pin)}`
      : base
  }, [activeAddress, activePin])
  const qrData = useMemo(() => buildQrData(qrPayload), [qrPayload])
  const frozenQrRef = useRef(qrData)
  const prevQrPayloadRef = useRef(qrPayload)
  const morphOldQrRef = useRef(null)
  if (enabled && modeRef.current !== 'exiting') {
    frozenQrRef.current = qrData
  }

  const drawRef = useRef(null)

  const renderCanvas = useCallback(nowMs => {
    const canvas = canvasRef.current
    const frameEl = frameRef.current
    if (!canvas || !frameEl) return
    const ctx = canvas.getContext('2d')
    if (!ctx) return

    const qr = modeRef.current === 'exiting' ? frozenQrRef.current : qrData
    const cssW = Math.max(120, Math.round(frameEl.clientWidth || 152))
    const dpr = Math.max(Math.min(globalThis.devicePixelRatio || 1, 2), 2)
    const px = Math.round(cssW * dpr)
    if (canvas.width !== px || canvas.height !== px) {
      canvas.width = px
      canvas.height = px
    }

    const n = qr.size
    const quiet = cssW * 0.085
    const cell = (cssW - quiet * 2) / n
    const nowSec = nowMs / 1000
    const elapsed = nowSec - modeStartRef.current
    const bgHex = isDark ? '#1a1a1a' : '#f3f3f3'
    const ghostHex = isDark ? '#323232' : '#dedede'
    const inkRgb = isDark ? [245, 245, 245] : [17, 17, 17]
    const inkCss = isDark ? '#f5f5f5' : '#111111'
    const accentRgb = parseCssColorRgb(accentColor)
    const trailRgb = isDark ? [220, 220, 220] : [Math.round(accentRgb[0] * 0.35), Math.round(accentRgb[1] * 0.35), Math.round(accentRgb[2] * 0.35)]
    const center = (n - 1) / 2

    const waveAt = (r, c) => {
      if (pulseStartRef.current === null || reducedMotion) return { scale: 1, color: inkCss, active: false }
      const wt = nowSec - pulseStartRef.current
      if (wt > 1.25) return { scale: 1, color: inkCss, active: false }
      const dist = Math.hypot(c - center, r - center)
      const radius = wt * (n * 0.78)
      const delta = dist - radius
      const width = 4.2
      if (Math.abs(delta) > width) return { scale: 1, color: inkCss, active: true }
      const crest = Math.pow(1 - Math.abs(delta) / width, 1.35)
      return {
        scale: 1 - crest * 0.4,
        color: delta >= 0 ? lerpColor(inkRgb, accentRgb, crest) : lerpColor(trailRgb, accentRgb, crest),
        active: true,
      }
    }

    const drawCell = (x, y, sz, scale, color, alpha = 1) => {
      if (scale <= 0.02 || alpha <= 0.01) return
      ctx.globalAlpha = alpha
      ctx.fillStyle = color
      if (scale >= 0.99 && alpha >= 0.99) {
        const x0 = Math.floor(x * dpr) / dpr
        const y0 = Math.floor(y * dpr) / dpr
        const x1 = Math.ceil((x + sz) * dpr) / dpr
        const y1 = Math.ceil((y + sz) * dpr) / dpr
        ctx.fillRect(x0, y0, x1 - x0, y1 - y0)
      } else {
        const ds = sz * scale
        const off = (sz - ds) / 2
        ctx.fillRect(x + off, y + off, ds, ds)
      }
    }

    const drawGhosts = alpha => {
      if (alpha <= 0.01) return
      ctx.globalAlpha = alpha
      ctx.fillStyle = ghostHex
      for (const f of qr.finders) {
        const fx = quiet + f.x * cell
        const fy = quiet + f.y * cell
        ctx.fillRect(fx, fy, 7 * cell, cell)
        ctx.fillRect(fx, fy + 6 * cell, 7 * cell, cell)
        ctx.fillRect(fx, fy, cell, 7 * cell)
        ctx.fillRect(fx + 6 * cell, fy, cell, 7 * cell)
        ctx.fillRect(fx + 2 * cell, fy + 2 * cell, 3 * cell, 3 * cell)
      }
    }

    const drawPattern = (px0, py0, szMod, ox, oy, sc, alpha, r0, c0, useWave) => {
      if (alpha <= 0.01 || sc <= 0.02) return
      for (let lr = 0; lr < szMod; lr += 1) {
        for (let lc = 0; lc < szMod; lc += 1) {
          if (qr.rows[r0 + lr][c0 + lc] !== '1') continue
          const w = useWave ? waveAt(r0 + lr, c0 + lc) : { scale: 1, color: inkCss }
          drawCell(quiet + (px0 + ox + lc) * cell, quiet + (py0 + oy + lr) * cell, cell, sc * w.scale, w.color, alpha)
        }
      }
    }

    ctx.save()
    ctx.scale(dpr, dpr)
    ctx.globalAlpha = 1
    ctx.fillStyle = bgHex
    ctx.fillRect(0, 0, cssW, cssW)

    let keep = false
    const mode = modeRef.current
    if (mode === 'off') {
      drawGhosts(1)
    } else if (mode === 'entering' && !reducedMotion) {
      drawGhosts(Math.max(0, 1 - elapsed / 0.48))
      for (const f of qr.finders) {
        const p = (elapsed - f.delay) / 0.42
        if (p < 1) keep = true
        if (p <= 0) continue
        const e = springEase(Math.min(1, p))
        drawPattern(f.x, f.y, 7, (f.startX - f.x) * (1 - e), (f.startY - f.y) * (1 - e), 1, Math.min(1, p * 3.2), f.y, f.x, false)
      }
      if (qr.align) {
        const a = qr.align
        const ap = (elapsed - a.delay) / 0.4
        if (ap < 1) keep = true
        if (ap > 0) {
          const e = springEase(Math.min(1, ap))
          drawPattern(a.x, a.y, 5, (a.startX - a.x) * (1 - e), (a.startY - a.y) * (1 - e), 1, Math.min(1, ap * 3.5), a.y, a.x, false)
        }
      }
      for (const m of qr.dataModules) {
        const mp = (elapsed - m.inDelay) / 0.3
        if (mp < 1) keep = true
        if (mp <= 0) continue
        const e = springEase(Math.min(1, mp))
        drawCell(quiet + (m.c + m.scatterX * (1 - e)) * cell, quiet + (m.r + m.scatterY * (1 - e)) * cell, cell, mp < 1 ? Math.min(1.06, 0.3 + e * 0.72) : 1, inkCss, Math.min(1, mp * 2.8))
      }
      if (!keep) modeRef.current = 'on'
    } else if (mode === 'exiting' && !reducedMotion) {
      drawGhosts(easeOutCubic(Math.min(1, elapsed / 0.4)))
      for (const m of qr.dataModules) {
        const t = Math.max(0, Math.min(1, (elapsed - m.outDelay) / 0.28))
        if (t < 1) keep = true
        drawCell(quiet + (m.c + m.outScatterX * t * t) * cell, quiet + (m.r + m.outScatterY * t * t) * cell, cell, 1 - t * 0.92, inkCss, 1 - easeOutCubic(t))
      }
      for (let i = 0; i < qr.finders.length; i += 1) {
        const f = qr.finders[i]
        const t = Math.max(0, Math.min(1, (elapsed - 0.12 - i * 0.04) / 0.26))
        if (t < 1) keep = true
        const sc = 1 - t * 0.16
        drawPattern(f.x, f.y, 7, (1 - sc) * 3.5, (1 - sc) * 3.5, sc, 1 - easeOutCubic(t), f.y, f.x, false)
      }
      if (qr.align) {
        const a = qr.align
        const t = Math.max(0, Math.min(1, (elapsed - 0.08) / 0.24))
        if (t < 1) keep = true
        const sc = 1 - t * 0.28
        drawPattern(a.x, a.y, 5, (1 - sc) * 2.5, (1 - sc) * 2.5, sc, 1 - easeOutCubic(t), a.y, a.x, false)
      }
      if (!keep) modeRef.current = 'off'
    } else {
      modeRef.current = enabled ? 'on' : 'off'
      if (enabled) {
        const oldQr = morphOldQrRef.current
        const wt = pulseStartRef.current === null ? 999 : nowSec - pulseStartRef.current
        const morphing = Boolean(oldQr && !reducedMotion && wt <= 1.25)
        const radius = wt * (n * 0.78)
        for (const f of qr.finders) drawPattern(f.x, f.y, 7, 0, 0, 1, 1, f.y, f.x, true)
        if (qr.align) drawPattern(qr.align.x, qr.align.y, 5, 0, 0, 1, 1, qr.align.y, qr.align.x, true)
        if (morphing) {
          keep = true
          const oldN = oldQr.size
          const inFixed = (r, c, sz, align) =>
            (r < 7 && c < 7) || (r < 7 && c >= sz - 7) || (r >= sz - 7 && c < 7)
            || (align && r >= align.y && r < align.y + 5 && c >= align.x && c < align.x + 5)
          for (let r = 0; r < n; r += 1) {
            for (let c = 0; c < n; c += 1) {
              if (inFixed(r, c, n, qr.align)) continue
              const dist = Math.hypot(c - center, r - center)
              const useNew = dist <= radius
              const isDarkCell = useNew
                ? qr.rows[r]?.[c] === '1'
                : (r < oldN && c < oldN && !inFixed(r, c, oldN, oldQr.align) && oldQr.rows[r]?.[c] === '1')
              if (!isDarkCell) continue
              const w = waveAt(r, c)
              drawCell(quiet + c * cell, quiet + r * cell, cell, w.scale, w.color, 1)
            }
          }
        } else {
          if (oldQr) morphOldQrRef.current = null
          for (const m of qr.dataModules) {
            const w = waveAt(m.r, m.c)
            if (w.active) keep = true
            drawCell(quiet + m.c * cell, quiet + m.r * cell, cell, w.scale, w.color, 1)
          }
        }
        if (!keep) {
          pulseStartRef.current = null
          morphOldQrRef.current = null
        }
      } else {
        drawGhosts(1)
      }
    }

    ctx.restore()
    if (keep) rafRef.current = globalThis.requestAnimationFrame(t => drawRef.current?.(t))
    else rafRef.current = 0
  }, [accentColor, enabled, isDark, qrData, reducedMotion])

  drawRef.current = renderCanvas

  const kickLoop = useCallback(() => {
    if (rafRef.current) globalThis.cancelAnimationFrame(rafRef.current)
    rafRef.current = globalThis.requestAnimationFrame(t => drawRef.current?.(t))
  }, [])

  const triggerPulse = useCallback(() => {
    if (!enabled) return
    pulseStartRef.current = performance.now() / 1000
    kickLoop()
  }, [enabled, kickLoop])

  useEffect(() => {
    if (!mountedRef.current) {
      mountedRef.current = true
      if (enabled && !reducedMotion) {
        modeRef.current = 'entering'
        modeStartRef.current = performance.now() / 1000
      }
      kickLoop()
      return
    }
    if (prevEnabledRef.current !== enabled) {
      prevEnabledRef.current = enabled
      morphOldQrRef.current = null
      // On exit, keep frozenQrRef untouched so the exact QR currently on screen scatters away cleanly!
      if (enabled) frozenQrRef.current = qrData
      prevQrPayloadRef.current = qrPayload
      modeRef.current = enabled ? 'entering' : 'exiting'
      modeStartRef.current = performance.now() / 1000
      if (!enabled) {
        pulseStartRef.current = null
        setCopied(false)
        globalThis.clearTimeout(offLabelTimerRef.current)
        offLabelTimerRef.current = globalThis.setTimeout(() => setShowOffLabel(true), 220)
      } else {
        globalThis.clearTimeout(offLabelTimerRef.current)
        setShowOffLabel(false)
      }
      kickLoop()
    } else if (enabled) {
      const changed = prevQrPayloadRef.current !== qrPayload
      if (changed) {
        const prior = prevQrPayloadRef.current
        prevQrPayloadRef.current = qrPayload
        // Morph old matrix -> new matrix behind ONE radial ripple crest (no clunky restart!).
        if (prior && modeRef.current !== 'entering' && modeRef.current !== 'exiting' && !reducedMotion) {
          morphOldQrRef.current = buildQrData(prior)
          modeRef.current = 'on'
          pulseStartRef.current = performance.now() / 1000
        } else {
          morphOldQrRef.current = null
        }
      }
      frozenQrRef.current = qrData
      kickLoop()
    }
  }, [enabled, kickLoop, qrData, qrPayload, reducedMotion])

  useEffect(() => {
    if (peerCount > prevPeersRef.current && enabled) {
      triggerPulse()
    }
    prevPeersRef.current = peerCount
  }, [enabled, peerCount, triggerPulse])

  useEffect(() => () => {
    if (rafRef.current) globalThis.cancelAnimationFrame(rafRef.current)
    globalThis.clearTimeout(copyTimerRef.current)
    globalThis.clearTimeout(offLabelTimerRef.current)
  }, [])

  const copyPin = async () => {
    const text = String(pairPin || '').trim()
    if (!text || text === '----') return
    let ok = false
    try {
      await navigator.clipboard.writeText(text)
      ok = true
    } catch {
      const ta = Object.assign(document.createElement('textarea'), { value: text })
      ta.setAttribute('readonly', '')
      ta.style.cssText = 'position:fixed;top:0;opacity:0'
      document.body.append(ta)
      ta.select()
      try { ok = document.execCommand('copy') } finally { ta.remove() }
    }
    if (!ok) return
    setCopied(true)
    onPinCopied?.()
    globalThis.clearTimeout(copyTimerRef.current)
    copyTimerRef.current = globalThis.setTimeout(() => setCopied(false), 2400)
  }

  return (
    <div
      className="wp-qr-card flex flex-col gap-3.5 rounded-2xl border border-base-300/65 bg-base-100 p-4 shadow-[0_1px_2px_rgba(0,0,0,0.03)]"
      data-shared={enabled ? 'true' : 'false'}
      data-copied={copied ? 'true' : 'false'}
    >
      <div className="flex items-center justify-between gap-4">
        <div className="min-w-0 flex-1">
          <p className="text-[14.5px] font-semibold tracking-tight text-base-content">{t.qrTitle}</p>
          <p className="wp-qr-subtitle relative mt-0.5 h-[18px] overflow-hidden text-xs font-medium" aria-live="polite">
            <span className="wp-qr-sub-text wp-qr-sub-off text-base-content/58">{t.qrOffSub}</span>
            <span className="wp-qr-sub-text wp-qr-sub-on" style={{ color: accentColor }}>{t.qrOnSub}</span>
          </p>
        </div>
        <LiquidToggle checked={enabled} ariaLabel={t.qrTitle} onChange={v => onToggle?.(v)} />
      </div>

      <div className="flex flex-col items-center gap-4 sm:flex-row sm:items-center">
        <div className="relative shrink-0">
          <button
            ref={frameRef}
            type="button"
            onClick={() => (enabled ? triggerPulse() : onToggle?.(true))}
            className="relative block h-[142px] w-[142px] overflow-hidden rounded-[18px] bg-base-200 p-0 cursor-pointer ring-1 ring-black/5"
            aria-label={t.qrTitle}
          >
            <canvas ref={canvasRef} className="block h-full w-full" />
            <span
              className={`wp-qr-off-label pointer-events-none absolute inset-0 grid place-items-center text-[11.5px] font-medium text-base-content/55 ${
                !enabled && showOffLabel ? 'is-shown' : ''
              }`}
            >
              {t.qrOffLabel}
            </span>
          </button>
        </div>

        <div className="flex min-w-0 flex-1 flex-col gap-3">
          <div
            className="flex flex-wrap items-center justify-between gap-2.5 rounded-xl border bg-base-200/75 px-3.5 py-2.5 transition-colors duration-250"
            style={{ borderColor: copied ? accentColor : 'transparent' }}
          >
            <div className="relative flex items-center gap-2 pb-0.5">
              <DotMatrixPinDisplay
                pin={pairPin}
                onCopy={() => {
                  setCopied(true)
                  onPinCopied?.()
                  globalThis.clearTimeout(copyTimerRef.current)
                  copyTimerRef.current = globalThis.setTimeout(() => setCopied(false), 2400)
                }}
              />
              <span
                aria-hidden="true"
                className="pointer-events-none absolute right-0 -bottom-0.5 left-0 h-[2px] rounded-full transition-[clip-path,opacity] duration-350"
                style={{
                  backgroundImage: `repeating-linear-gradient(to right, ${accentColor} 0 3px, transparent 3px 6px)`,
                  clipPath: copied ? 'inset(0 0 0 0)' : 'inset(0 100% 0 0)',
                  opacity: copied ? 1 : 0,
                }}
              />
            </div>

            <button
              type="button"
              disabled={!pairPin || pairPin === '----'}
              onClick={copyPin}
              className="wp-qr-copy-btn inline-flex h-8 shrink-0 items-center justify-center gap-1.5 rounded-lg px-3 text-xs font-semibold text-white transition-all duration-200 active:scale-95 disabled:opacity-50"
              style={{ backgroundColor: copied ? accentColor : enabled ? '#111111' : '#888888' }}
            >
              <span className="wp-qr-copy-icon" aria-hidden="true">
                <svg className="wp-icon-copy" viewBox="0 0 20 20" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round">
                  <rect x="7.5" y="7.5" width="9" height="9" rx="2" />
                  <path d="M12.5 7.5V5.5a2 2 0 0 0-2-2h-5a2 2 0 0 0-2 2v5a2 2 0 0 0 2 2h2" />
                </svg>
                <svg className="wp-icon-check" viewBox="0 0 20 20" fill="none" stroke="currentColor" strokeWidth="2.4" strokeLinecap="round" strokeLinejoin="round">
                  <path className="wp-check-path" d="M4.2 10.4 8.2 14.3 15.8 6.1" />
                </svg>
              </span>
              <span>{copied ? t.copied : t.copy}</span>
            </button>
          </div>

          <div className="flex flex-wrap items-center gap-2">
            <button
              type="button"
              className="btn btn-xs wp-action-btn h-7 gap-1 px-2.5"
              disabled={!isNative}
              onClick={() => onRotatePin?.()}
            >
              <AppIcon name="refresh" size={13} />
              <span>{t.rotatePin}</span>
            </button>
            {trustedCount > 0 ? (
              confirmUnpair ? (
                <>
                  <button
                    type="button"
                    className="btn btn-error btn-xs h-7 px-2.5"
                    disabled={!isNative}
                    onClick={() => { setConfirmUnpair(false); onUnpairAll?.() }}
                  >
                    {t.confirmUnpair}
                  </button>
                  <button type="button" className="btn btn-ghost btn-xs h-7 px-2" onClick={() => setConfirmUnpair(false)}>
                    {t.cancel}
                  </button>
                </>
              ) : (
                <button
                  type="button"
                  className="btn btn-ghost btn-xs h-7 px-2.5 text-error hover:bg-error/10"
                  disabled={!isNative}
                  onClick={() => setConfirmUnpair(true)}
                >
                  {t.unpair(trustedCount)}
                </button>
              )
            ) : null}
          </div>
        </div>
      </div>
    </div>
  )
}
