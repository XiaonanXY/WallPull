import { useEffect, useRef } from 'react'
import { APP_FONT_FAMILY, clamp, prefersReducedMotion } from '../../appConfig.js'
const SPRING = 320
const INHERIT = /^(currentcolor|inherit)$/i
const KICK_DECAY = 0.62
const approach = (cur, target, dt, sec) => cur + (target - cur) * (1 - Math.exp(-dt / sec))

function noise(...values) {
  let h = 2166136261
  for (const v of values) {
    h = Math.imul(h ^ (v | 0), 16777619)
    h ^= h >>> 13
    h = Math.imul(h, 0x5bd1e995)
    h ^= h >>> 15
  }
  return (h >>> 0) / 4294967296
}

export default function TechText({
  text = 'WallPull',
  fontFamily = APP_FONT_FAMILY,
  fontWeight = 700,
  fontSize = 22,
  letterSpacing = -0.03,
  color = 'currentColor',
  accentColor = 'currentColor',
  align = 'left',
  specks = 8,
  selection = true,
  sweep = true,
  clickKick = true,
  paused = false,
  className = '',
  style,
}) {
  const containerRef = useRef(null)
  const canvasRef = useRef(null)
  const settingsRef = useRef(null)
  const wakeRef = useRef(() => {})

  settingsRef.current = { text, fontFamily, fontWeight, fontSize, letterSpacing, color, accentColor, align, specks, selection, sweep, clickKick, paused }

  useEffect(() => {
    wakeRef.current()
  }, [text, fontFamily, fontWeight, fontSize, letterSpacing, color, accentColor, align, specks, selection, sweep, paused])

  useEffect(() => {
    const container = containerRef.current
    const canvas = canvasRef.current
    let ctx = canvas?.getContext('2d')
    const scratchCtx = document.createElement('canvas').getContext('2d')
    if (!container || !canvas || !ctx || !scratchCtx) return undefined

    let width = 1, height = 1, dpr = 1, raf = 0, last = performance.now()
    let visible = false, alive = true, layoutKey = '', sizeDirty = true, requestedFont = ''
    let word = null, glyphs = [], clock = 0, pulse = 0, placed = false, cursor = ''
    const kicks = []
    const press = { x: 0, y: 0, time: 0, index: -1 }
    const pointer = { x: 0, y: 0, inside: false }
    const lens = { x: 0, y: 0 }
    const frame = { x1: 0, y1: 0, x2: 0, y2: 0, alpha: 0, index: -1 }

    let cachedColor = '#000000'
    let cachedFontFamily = APP_FONT_FAMILY
    const refreshStyles = () => {
      const cs = getComputedStyle(container)
      cachedColor = cs.color || '#000000'
      cachedFontFamily = cs.fontFamily || APP_FONT_FAMILY
    }
    refreshStyles()
    const invalidateLayout = () => { refreshStyles(); layoutKey = ''; wakeRef.current() }

    const fontFor = (s, size) => `${s.fontWeight} ${size}px ${s.fontFamily || cachedFontFamily}`
    const setFont = (t, s, size) => {
      t.font = fontFor(s, size)
      if ('letterSpacing' in t) t.letterSpacing = `${s.letterSpacing * size}px`
      t.textAlign = 'left'
      t.textBaseline = 'alphabetic'
    }

    const makeSprite = (s, view, glyph, stroke, ink) => {
      const pad = 7
      const left = glyph.box.x1 - pad
      const top = glyph.box.y1 - pad
      const image = document.createElement('canvas')
      image.width = Math.max(1, Math.ceil((glyph.box.x2 - glyph.box.x1 + pad * 2) * dpr))
      image.height = Math.max(1, Math.ceil((glyph.box.y2 - glyph.box.y1 + pad * 2) * dpr))
      const c = image.getContext('2d')
      if (!c) return { image, left, top }
      c.setTransform(dpr, 0, 0, dpr, -left * dpr, -top * dpr)
      setFont(c, s, view.size)
      if (stroke) {
        c.lineJoin = 'round'
        c.lineWidth = 3
        c.lineCap = 'butt'
        c.strokeStyle = ink
        c.setLineDash([4, 2])
        c.strokeText(glyph.char, glyph.x, view.baseline)
        c.setLineDash([])
        c.globalCompositeOperation = 'destination-out'
        c.fillStyle = '#000000'
        c.fillText(glyph.char, glyph.x, view.baseline)
        c.globalCompositeOperation = 'source-over'
      } else {
        c.fillStyle = ink
        c.fillText(glyph.char, glyph.x, view.baseline)
      }
      return { image, left, top }
    }

    const ensureLayout = (s, ink) => {
      const key = `${s.text}|${s.fontFamily || cachedFontFamily}|${s.fontWeight}|${s.fontSize}|${s.letterSpacing}|${s.align}|${ink}|${width}|${height}|${dpr}`
      if (key === layoutKey && word) return word
      layoutKey = key
      const wanted = fontFor(s, 64)
      if (document.fonts && wanted !== requestedFont) {
        requestedFont = wanted
        document.fonts.load(wanted, s.text).then(invalidateLayout, invalidateLayout)
      }
      setFont(scratchCtx, s, s.fontSize)
      let m = scratchCtx.measureText(s.text)
      const fit = Math.min(1, (width * 0.9) / Math.max(m.actualBoundingBoxLeft + m.actualBoundingBoxRight, 1), (height * 0.66) / Math.max(m.actualBoundingBoxAscent + m.actualBoundingBoxDescent, 1))
      const size = s.fontSize * fit
      setFont(scratchCtx, s, size)
      m = scratchCtx.measureText(s.text)
      const inkW = m.actualBoundingBoxLeft + m.actualBoundingBoxRight
      const inkH = m.actualBoundingBoxAscent + m.actualBoundingBoxDescent
      const start = s.align === 'left' ? width * 0.05 : s.align === 'right' ? width * 0.95 - inkW : (width - inkW) / 2
      const x = start + m.actualBoundingBoxLeft
      const baseline = (height - inkH) / 2 + m.actualBoundingBoxAscent
      word = { size, baseline, left: x - m.actualBoundingBoxLeft, right: x + m.actualBoundingBoxRight, top: baseline - m.actualBoundingBoxAscent, bottom: baseline + m.actualBoundingBoxDescent }

      const prev = glyphs
      glyphs = []
      let prefix = ''
      Array.from(s.text).forEach((char, i) => {
        prefix += char
        const own = scratchCtx.measureText(char)
        const gx = x + scratchCtx.measureText(prefix).width - own.width
        if (!char.trim()) return
        const base = { char, x: gx, box: { x1: gx - own.actualBoundingBoxLeft, y1: baseline - own.actualBoundingBoxAscent, x2: gx + own.actualBoundingBoxRight, y2: baseline + own.actualBoundingBoxDescent } }
        const kept = prev[glyphs.length]
        const same = kept?.char === char && kept.index === i
        glyphs.push({
          ...base,
          offset: same ? kept.offset : { x: 0, y: 0 },
          velocity: same ? kept.velocity : { x: 0, y: 0 },
          outline: same ? kept.outline : 0,
          index: i,
          fill: makeSprite(s, word, base, false, ink),
          dashes: makeSprite(s, word, base, true, ink),
        })
      })
      if (frame.index >= 0 && glyphs[frame.index]?.char !== prev[frame.index]?.char) frame.index = -1
      return word
    }

    const glyphAt = (x, y) => {
      if (!word || y < word.top - 24 || y > word.bottom + 24) return -1
      let best = -1, bestDist = Infinity
      glyphs.forEach((g, i) => {
        const x1 = g.box.x1 + g.offset.x, x2 = g.box.x2 + g.offset.x
        const d = x < x1 ? x1 - x : x > x2 ? x - x2 : 0
        if (d < bestDist) { bestDist = d; best = i }
      })
      return bestDist < 28 ? best : -1
    }

    const crisp = v => (Math.round(v * dpr) + 0.5) / dpr
    const perimeterPoint = (dist, w, h) => {
      let d = ((dist % (2 * (w + h))) + 2 * (w + h)) % (2 * (w + h))
      if (d < w) return [frame.x1 + d, frame.y1, 0, -1]
      if ((d -= w) < h) return [frame.x2, frame.y1 + d, 1, 0]
      if ((d -= h) < w) return [frame.x2 - d, frame.y2, 0, 1]
      return [frame.x1, frame.y2 - (d - w), -1, 0]
    }

    const drawFrame = (s, accent) => {
      if (!glyphs[frame.index] || frame.alpha < 0.01) return
      const a = frame.alpha, x1 = crisp(frame.x1), y1 = crisp(frame.y1), x2 = crisp(frame.x2), y2 = crisp(frame.y2)
      ctx.setTransform(dpr, 0, 0, dpr, 0, 0)
      ctx.fillStyle = ctx.strokeStyle = accent
      ctx.lineWidth = 1
      ctx.globalAlpha = 0.5 * a
      ctx.strokeRect(x1, y1, x2 - x1, y2 - y1)
      ctx.globalAlpha = 0.95 * a
      for (const [cx, cy] of [[x1, y1], [x2, y1], [x2, y2], [x1, y2]]) ctx.fillRect(Math.round(cx) - 2, Math.round(cy) - 2, 5, 5)

      const w = frame.x2 - frame.x1, h = frame.y2 - frame.y1
      if (s.specks > 0 && w >= 2 && h >= 2) {
        const perim = 2 * (w + h), seed = frame.index + 1
        for (let k = 0; k < s.specks; k++) {
          const t = pulse / (0.5 + noise(seed, k, 11) * 1.2) + noise(seed, k, 17)
          const cycle = Math.floor(t), life = t - cycle
          if (life > 0.7) continue
          const [px, py, nx, ny] = perimeterPoint(noise(seed, k, cycle) * perim, w, h)
          const pick = noise(seed, k, cycle, 2)
          const sz = pick < 0.46 ? 2 : pick < 0.7 ? 3 : pick < 0.84 ? 5 : pick < 0.94 ? 8 : 11
          const out = (sz >= 8 ? 9 : 4) + Math.floor(noise(seed, k, cycle, 1) * 5) * 3
          const sx = frame.x1 + Math.round((px + nx * out - frame.x1) / 3) * 3
          const sy = frame.y1 + Math.round((py + ny * out - frame.y1) / 3) * 3
          const tone = noise(seed, k, cycle, 3)
          const blink = life < 0.06 || (life > 0.32 && life < 0.36) ? 0.35 : 1
          ctx.globalAlpha = a * (0.3 + (sz >= 8 ? 0.4 : 0.6) * tone) * blink
          const lx = Math.round(sx - sz / 2), ly = Math.round(sy - sz / 2)
          if (tone < 0.26 || (sz >= 8 && tone < 0.78)) ctx.strokeRect(lx + 0.5, ly + 0.5, sz, sz)
          else ctx.fillRect(lx, ly, sz, sz)
        }
        for (let j = 0; j < 2; j++) {
          const head = (pulse * 0.42 + j * 0.5) * perim
          for (let i = 0; i < 4; i++) {
            const [cx, cy] = perimeterPoint(head - i * 6, w, h)
            const sz = i === 0 ? 3 : 2
            ctx.globalAlpha = a * [0.95, 0.55, 0.32, 0.16][i]
            ctx.fillRect(Math.round(cx - sz / 2), Math.round(cy - sz / 2), sz, sz)
          }
        }
      }
      ctx.globalAlpha = 1
    }

    let paintedAccent = ''
    const tick = (now, forceSync = false) => {
      raf = 0
      const s = settingsRef.current
      if (!s || !alive) return
      const reduced = prefersReducedMotion()
      const idleOnly = !pointer.inside && kicks.length === 0 && glyphs.every(g => Math.abs(g.offset.y) < 0.05 && Math.abs(g.velocity.y) < 0.5)
      const dirty = sizeDirty || !layoutKey || String(s.accentColor || '') !== paintedAccent
      if (!forceSync && (document.hidden || (s.paused && !dirty && idleOnly))) return
      // Full native display refresh rate (no 30fps cap) so the logo sweep stays silky on 120/180Hz screens.
      paintedAccent = String(s.accentColor || '')

      if (sizeDirty) {
        sizeDirty = false
        width = Math.max(1, container.clientWidth)
        height = Math.max(1, container.clientHeight)
        dpr = Math.min(window.devicePixelRatio || 1, 2)
        const pw = Math.round(width * dpr), ph = Math.round(height * dpr)
        if (canvas.width !== pw) canvas.width = pw
        if (canvas.height !== ph) canvas.height = ph
      }

      const dt = clamp((now - last) / 1000, 0.001, 0.05)
      last = now
      const pickColor = v => (!v || INHERIT.test(String(v).trim()) ? cachedColor : v)
      const ink = pickColor(s.color), accent = pickColor(s.accentColor)
      const view = ensureLayout(s, ink)
      const damping = 2 * Math.sqrt(SPRING) * 0.616

      const sweeping = s.sweep && !reduced && !pointer.inside && !s.paused && !document.hidden
      if (sweeping) clock += dt
      pulse += dt

      const targetX = sweeping ? view.left + (view.right - view.left) * (0.5 - 0.5 * Math.cos(clock * 0.45)) : pointer.x
      const targetY = sweeping ? view.top + (view.bottom - view.top) * (0.45 + 0.1 * Math.sin(clock * 0.8)) : pointer.y
      const active = pointer.inside || sweeping
      if (active && !placed) { lens.x = targetX; lens.y = targetY }
      if (active) {
        const lag = pointer.inside ? 0.05 : 0.22
        lens.x = approach(lens.x, targetX, dt, lag)
        lens.y = approach(lens.y, targetY, dt, lag)
      }
      placed = active

      for (let k = kicks.length - 1; k >= 0; k--) {
        if (kicks[k].at > pulse) continue
        const g = glyphs[kicks[k].index]
        if (g) g.velocity.y -= kicks[k].velocity
        kicks.splice(k, 1)
      }

      let moving = false
      for (const g of glyphs) {
        if (Math.abs(g.offset.x) < 0.05 && Math.abs(g.offset.y) < 0.05 && Math.hypot(g.velocity.x, g.velocity.y) < 0.5) {
          g.offset.x = g.offset.y = g.velocity.x = g.velocity.y = 0
        } else {
          g.velocity.x += (-SPRING * g.offset.x - damping * g.velocity.x) * dt
          g.velocity.y += (-SPRING * g.offset.y - damping * g.velocity.y) * dt
          g.offset.x += g.velocity.x * dt
          g.offset.y += g.velocity.y * dt
          moving = true
        }
      }

      const focus = active ? glyphAt(lens.x, lens.y) : -1
      if (focus >= 0 && s.selection) {
        const g = glyphs[focus]
        const bx1 = g.box.x1 + g.offset.x - 6, by1 = g.box.y1 + g.offset.y - 6
        const bx2 = g.box.x2 + g.offset.x + 6, by2 = g.box.y2 + g.offset.y + 6
        if (frame.index < 0 || frame.alpha < 0.02) { frame.x1 = bx1; frame.y1 = by1; frame.x2 = bx2; frame.y2 = by2 }
        frame.x1 = approach(frame.x1, bx1, dt, 0.08)
        frame.y1 = approach(frame.y1, by1, dt, 0.08)
        frame.x2 = approach(frame.x2, bx2, dt, 0.08)
        frame.y2 = approach(frame.y2, by2, dt, 0.08)
        frame.index = focus
      }
      frame.alpha = approach(frame.alpha, focus >= 0 && s.selection ? 1 : 0, dt, 0.1)

      glyphs.forEach((g, i) => {
        const tgt = i === focus ? 1 : 0
        g.outline = approach(g.outline, tgt, dt, 0.09)
        if (Math.abs(g.outline - tgt) > 0.002) moving = true
        else g.outline = tgt
      })

      const nextCursor = focus >= 0 && pointer.inside && s.clickKick ? 'pointer' : ''
      if (nextCursor !== cursor) { cursor = nextCursor; container.style.cursor = nextCursor }

      ctx.setTransform(1, 0, 0, 1, 0, 0)
      ctx.globalCompositeOperation = 'source-over'
      ctx.globalAlpha = 1
      ctx.clearRect(0, 0, canvas.width, canvas.height)
      for (const g of glyphs) {
        const moved = Math.hypot(g.offset.x, g.offset.y)
        if (moved > 1) {
          ctx.globalAlpha = Math.min(1, moved / 24) * 0.55
          ctx.drawImage(g.dashes.image, Math.round(g.dashes.left * dpr), Math.round(g.dashes.top * dpr))
          ctx.globalAlpha = 1
        }
      }
      for (const g of glyphs) {
        if (g.outline < 0.999) {
          ctx.globalAlpha = 1 - g.outline
          ctx.drawImage(g.fill.image, Math.round((g.fill.left + g.offset.x) * dpr), Math.round((g.fill.top + g.offset.y) * dpr))
        }
        if (g.outline > 0.001) {
          ctx.globalAlpha = g.outline
          ctx.drawImage(g.dashes.image, Math.round((g.dashes.left + g.offset.x) * dpr), Math.round((g.dashes.top + g.offset.y) * dpr))
        }
        ctx.globalAlpha = 1
      }

      const mirrors = globalThis.__wpTechTextMirrors
      if (mirrors?.size > 0) {
        const mainCtx = ctx
        for (const mirror of mirrors) {
          const mc = mirror?.canvas
          if (!mc?.isConnected) continue
          if (mc.width !== canvas.width) mc.width = canvas.width
          if (mc.height !== canvas.height) mc.height = canvas.height
          const mCtx = mc.getContext('2d')
          if (!mCtx) continue
          mCtx.setTransform(1, 0, 0, 1, 0, 0)
          mCtx.globalCompositeOperation = 'source-over'
          mCtx.globalAlpha = 1
          mCtx.clearRect(0, 0, mc.width, mc.height)
          mCtx.drawImage(canvas, 0, 0)
          if (mirror.ink && mirror.ink !== ink) {
            mCtx.globalCompositeOperation = 'source-in'
            mCtx.fillStyle = mirror.ink
            mCtx.fillRect(0, 0, mc.width, mc.height)
            mCtx.globalCompositeOperation = 'source-over'
          }
          ctx = mCtx
          drawFrame(s, mirror.accent || accent)
        }
        ctx = mainCtx
      }
      drawFrame(s, accent)

      const settling = moving || kicks.length > 0 || (frame.alpha > 0.01 && frame.alpha < 0.99)
      if ((active || settling) && visible && alive && !document.hidden && (!s.paused || settling)) {
        raf = requestAnimationFrame(tick)
      }
    }

    const wake = () => {
      if (raf || !visible || !alive || document.hidden) return
      last = performance.now()
      raf = requestAnimationFrame(tick)
    }
    wakeRef.current = wake

    const resize = () => { sizeDirty = true; wake() }
    const locate = e => { const r = container.getBoundingClientRect(); pointer.x = e.clientX - r.left; pointer.y = e.clientY - r.top }
    const onMove = e => { locate(e); pointer.inside = true; wake() }
    const onLeave = () => { pointer.inside = false; wake() }
    const onDown = e => {
      if (e.pointerType === 'mouse' && e.button !== 0) return
      locate(e)
      pointer.inside = true
      press.x = pointer.x; press.y = pointer.y; press.time = performance.now(); press.index = glyphAt(pointer.x, pointer.y)
      wake()
    }
    const onUp = e => {
      if (e.type === 'pointerup' && press.index >= 0 && settingsRef.current?.clickKick && !prefersReducedMotion() && performance.now() - press.time < 450) {
        const r = container.getBoundingClientRect()
        if (Math.hypot(e.clientX - r.left - press.x, e.clientY - r.top - press.y) < 6) {
          const strength = (word ? word.size : 120) * 11
          kicks.push({ index: press.index, at: pulse, velocity: strength })
          for (let d = 1; d < glyphs.length; d++) {
            const v = strength * Math.pow(KICK_DECAY, d)
            if (v < 30) break
            for (const j of [press.index - d, press.index + d]) if (j >= 0 && j < glyphs.length) kicks.push({ index: j, at: pulse + d * 0.055, velocity: v })
          }
        }
      }
      press.index = -1
      wake()
    }
    const onVis = () => { if (!document.hidden) wake() }
    const onSyncPaint = () => { if (alive && visible) { refreshStyles(); cancelAnimationFrame(raf); raf = 0; tick(performance.now(), true); wake() } }

    const cListeners = [['pointermove', onMove, { passive: true }], ['pointerenter', onMove, { passive: true }], ['pointerdown', onDown, { passive: true }], ['pointerup', onUp, { passive: true }], ['pointercancel', onUp, { passive: true }], ['pointerleave', onLeave, { passive: true }]]
    cListeners.forEach(([ev, fn, opts]) => container.addEventListener(ev, fn, opts))
    canvas.addEventListener('contextrestored', invalidateLayout)
    const ro = new ResizeObserver(resize)
    ro.observe(container)
    const io = new IntersectionObserver(([e]) => { visible = Boolean(e?.isIntersecting); if (visible) wake() })
    io.observe(container)
    const mo = new MutationObserver(() => { refreshStyles(); wake() })
    mo.observe(document.documentElement, { attributes: true, attributeFilter: ['class', 'style', 'data-theme'] })
    window.addEventListener('resize', resize, { passive: true })
    window.addEventListener('wp-theme-sync', onSyncPaint)
    document.addEventListener('visibilitychange', onVis)
    document.fonts?.ready?.then(invalidateLayout, invalidateLayout)
    resize()

    return () => {
      alive = false
      cancelAnimationFrame(raf)
      wakeRef.current = () => {}
      window.removeEventListener('wp-theme-sync', onSyncPaint)
      window.removeEventListener('resize', resize)
      document.removeEventListener('visibilitychange', onVis)
      ro.disconnect(); io.disconnect(); mo.disconnect()
      container.style.cursor = ''
      cListeners.forEach(([ev, fn]) => container.removeEventListener(ev, fn))
      canvas.removeEventListener('contextrestored', invalidateLayout)
    }
  }, [])

  return (
    <div ref={containerRef} className={`tech-text ${className}`.trim()} style={style} role="img" aria-label={text}>
      <canvas ref={canvasRef} className="tech-text-canvas" />
    </div>
  )
}
