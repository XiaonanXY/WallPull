export const BAYER_8X8 = [
  [0, 32, 8, 40, 2, 34, 10, 42],
  [48, 16, 56, 24, 50, 18, 58, 26],
  [12, 44, 4, 36, 14, 46, 6, 38],
  [60, 28, 52, 20, 62, 30, 54, 22],
  [3, 35, 11, 43, 1, 33, 9, 41],
  [51, 19, 59, 27, 49, 17, 57, 25],
  [15, 47, 7, 39, 13, 45, 5, 37],
  [63, 31, 55, 23, 61, 29, 53, 21],
].map(row => row.map(v => (v + 0.5) / 64))

function extractPalette(data, w, h) {
  const samples = []
  const chroma = []
  for (let y = 2; y < h; y += 5) {
    for (let x = 2; x < w; x += 5) {
      const i = (y * w + x) * 4
      const r = data[i]
      const g = data[i + 1]
      const b = data[i + 2]
      const rgb = [r, g, b]
      samples.push(rgb)
      if (Math.max(r, g, b) - Math.min(r, g, b) > 36) chroma.push(rgb)
    }
  }
  if (!samples.length) return [[20, 20, 20], [235, 232, 225]]
  samples.sort((a, b) => a[0] + a[1] + a[2] - (b[0] + b[1] + b[2]))
  const centroids = []
  for (let i = 0; i < 6; i++) {
    const p = samples[Math.min(samples.length - 1, Math.floor(((i + 0.5) / 6) * samples.length))]
    centroids.push([p[0], p[1], p[2]])
  }
  if (chroma.length >= 6) {
    chroma.sort((a, b) => (a[0] - a[2]) * 2 + (a[0] + a[1] + a[2]) - ((b[0] - b[2]) * 2 + (b[0] + b[1] + b[2])))
    for (let i = 0; i < 6; i++) {
      const p = chroma[Math.min(chroma.length - 1, Math.floor(((i + 0.5) / 6) * chroma.length))]
      centroids.push([p[0], p[1], p[2]])
    }
  }
  const k = centroids.length
  for (let iter = 0; iter < 4; iter++) {
    const sums = Array.from({ length: k }, () => [0, 0, 0, 0])
    for (let s = 0; s < samples.length; s++) {
      const p = samples[s]
      let best = 0
      let bestD = Infinity
      for (let c = 0; c < k; c++) {
        const dr = p[0] - centroids[c][0]
        const dg = p[1] - centroids[c][1]
        const db = p[2] - centroids[c][2]
        const d = dr * dr + dg * dg + db * db
        if (d < bestD) { bestD = d; best = c }
      }
      const weight = Math.max(p[0], p[1], p[2]) - Math.min(p[0], p[1], p[2]) > 36 ? 4 : 1
      sums[best][0] += p[0] * weight
      sums[best][1] += p[1] * weight
      sums[best][2] += p[2] * weight
      sums[best][3] += weight
    }
    for (let c = 0; c < k; c++) {
      if (sums[c][3] > 0) {
        centroids[c] = [
          Math.round(sums[c][0] / sums[c][3]),
          Math.round(sums[c][1] / sums[c][3]),
          Math.round(sums[c][2] / sums[c][3]),
        ]
      }
    }
  }
  return centroids
}

function makeOffscreen(w, h) {
  const c = document.createElement('canvas')
  c.width = w
  c.height = h
  return c
}

/**
 * Pre-bakes all 4 progressive 8x8 Bayer halftone passes ONCE on image load
 * so the 60fps scan-line reveal runs in <0.3ms/frame, while keeping `orig`
 * at full HiDPI pixel resolution so the revealed preview stays razor-sharp.
 */
export function bakeHalftonePasses(img, W, H, isDark, dpr = 1) {
  const sample = makeOffscreen(W, H)
  const sctx = sample.getContext('2d')
  if (!sctx) return null
  const srcAspect = img.naturalWidth / Math.max(1, img.naturalHeight)
  const dstAspect = W / H
  let sx = 0
  let sy = 0
  let sw = img.naturalWidth
  let sh = img.naturalHeight
  if (srcAspect > dstAspect) {
    sw = img.naturalHeight * dstAspect
    sx = (img.naturalWidth - sw) / 2
  } else {
    sh = img.naturalWidth / dstAspect
    sy = (img.naturalHeight - sh) / 2
  }
  sctx.imageSmoothingEnabled = true
  sctx.imageSmoothingQuality = 'high'
  sctx.drawImage(img, sx, sy, sw, sh, 0, 0, W, H)
  const data = sctx.getImageData(0, 0, W, H).data
  const palette = extractPalette(data, W, H)

  const hiScale = Math.max(1, Math.min(3, Number(dpr) || 1))
  const origW = Math.max(W, Math.round(W * hiScale))
  const origH = Math.max(H, Math.round(H * hiScale))
  const orig = makeOffscreen(origW, origH)
  const octx = orig.getContext('2d')
  if (!octx) return null
  octx.imageSmoothingEnabled = true
  octx.imageSmoothingQuality = 'high'
  octx.drawImage(img, sx, sy, sw, sh, 0, 0, origW, origH)

  // Pass 0: 8px 1-bit coarse mono Bayer
  const p0 = makeOffscreen(W, H)
  const c0 = p0.getContext('2d')
  c0.fillStyle = isDark ? '#18181c' : '#f4f1ea'
  c0.fillRect(0, 0, W, H)
  c0.fillStyle = isDark ? '#eceaf2' : '#141413'
  const cell0 = 8
  for (let r = 0, y = 0; y < H; y += cell0, r++) {
    const by = Math.min(H - 1, Math.floor(y + cell0 * 0.5))
    for (let c = 0, x = 0; x < W; x += cell0, c++) {
      const bx = Math.min(W - 1, Math.floor(x + cell0 * 0.5))
      const i = (by * W + bx) * 4
      const lum = (0.299 * data[i] + 0.587 * data[i + 1] + 0.114 * data[i + 2]) / 255
      const metric = isDark ? Math.max(0, Math.min(1, (lum - 0.14) / 0.68)) : Math.max(0, Math.min(1, (0.84 - lum) / 0.62))
      if (metric > BAYER_8X8[r & 7][c & 7]) c0.fillRect(x, y, cell0, cell0)
    }
  }

  // Pass 1: 4px 4-level grayscale Bayer
  const p1 = makeOffscreen(W, H)
  const c1 = p1.getContext('2d')
  const levels = isDark ? ['#151519', '#52525c', '#9c9aa6', '#eeeae3'] : ['#141413', '#6b6966', '#b1aea9', '#f3f0e9']
  c1.fillStyle = levels[3]
  c1.fillRect(0, 0, W, H)
  const cell1 = 4
  for (let r = 0, y = 0; y < H; y += cell1, r++) {
    const by = Math.min(H - 1, Math.floor(y + cell1 * 0.5))
    for (let c = 0, x = 0; x < W; x += cell1, c++) {
      const bx = Math.min(W - 1, Math.floor(x + cell1 * 0.5))
      const i = (by * W + bx) * 4
      const lum = (0.299 * data[i] + 0.587 * data[i + 1] + 0.114 * data[i + 2]) / 255
      const adj = Math.max(0, Math.min(1, (lum - 0.08) / 0.86))
      const q = Math.max(0, Math.min(3, Math.floor(adj * 3 + BAYER_8X8[r & 7][c & 7])))
      if (q === 3) continue
      c1.fillStyle = levels[q]
      c1.fillRect(x, y, cell1, cell1)
    }
  }

  // Pass 2: 4px adaptive chroma-preserving palette Bayer
  const p2 = makeOffscreen(W, H)
  const c2 = p2.getContext('2d')
  const cell2 = 4
  for (let r = 0, y = 0; y < H; y += cell2, r++) {
    const by = Math.min(H - 1, Math.floor(y + cell2 * 0.5))
    for (let c = 0, x = 0; x < W; x += cell2, c++) {
      const bx = Math.min(W - 1, Math.floor(x + cell2 * 0.5))
      const i = (by * W + bx) * 4
      const bayer = (BAYER_8X8[r & 7][c & 7] - 0.5) * 42
      const tr = data[i] + bayer
      const tg = data[i + 1] + bayer
      const tb = data[i + 2] + bayer
      let best = palette[0]
      let bestD = Infinity
      for (let k = 0; k < palette.length; k++) {
        const p = palette[k]
        const dr = tr - p[0]
        const dg = tg - p[1]
        const db = tb - p[2]
        const d = dr * dr * 0.3 + dg * dg * 0.59 + db * db * 0.11
        if (d < bestD) { bestD = d; best = p }
      }
      c2.fillStyle = `rgb(${best[0]},${best[1]},${best[2]})`
      c2.fillRect(x, y, cell2, cell2)
    }
  }

  // Pass 3: 2.5px independent RGB-channel pastel Bayer
  const p3 = makeOffscreen(W, H)
  const c3 = p3.getContext('2d')
  const cell3 = 2.5
  const lut = [28, 108, 184, 248]
  for (let r = 0, y = 0; y < H; y += cell3, r++) {
    const by = Math.min(H - 1, Math.floor(y + cell3 * 0.5))
    for (let c = 0, x = 0; x < W; x += cell3, c++) {
      const bx = Math.min(W - 1, Math.floor(x + cell3 * 0.5))
      const i = (by * W + bx) * 4
      const qr = Math.min(3, Math.floor((data[i] / 255) * 3 + BAYER_8X8[r & 7][c & 7]))
      const qg = Math.min(3, Math.floor((data[i + 1] / 255) * 3 + BAYER_8X8[(r + 2) & 7][(c + 3) & 7]))
      const qb = Math.min(3, Math.floor((data[i + 2] / 255) * 3 + BAYER_8X8[(r + 5) & 7][(c + 1) & 7]))
      c3.fillStyle = `rgb(${lut[qr]},${lut[qg]},${lut[qb]})`
      c3.fillRect(x, y, cell3, cell3)
    }
  }

  return { orig, passes: [p0, p1, p2, p3] }
}

export function drawHalftoneSlice(ctx, topImg, botImg, splitY, W, H) {
  ctx.imageSmoothingEnabled = true
  ctx.imageSmoothingQuality = 'high'
  if (splitY > 0) {
    ctx.save()
    ctx.beginPath()
    ctx.rect(0, 0, W, splitY)
    ctx.clip()
    ctx.drawImage(topImg, 0, 0, W, H)
    ctx.restore()
  }
  if (splitY < H) {
    ctx.save()
    ctx.beginPath()
    ctx.rect(0, splitY, W, H - splitY)
    ctx.clip()
    ctx.drawImage(botImg, 0, 0, W, H)
    ctx.restore()
  }
}

export function drawBayerBar(canvas, progress, done, isDark) {
  if (!canvas) return
  const ctx = canvas.getContext('2d')
  if (!ctx) return
  const rect = canvas.getBoundingClientRect()
  const bw = Math.max(1, Math.round(rect.width))
  const bh = Math.max(1, Math.round(rect.height))
  const dpr = globalThis.devicePixelRatio || 1
  if (canvas.width !== bw * dpr || canvas.height !== bh * dpr) {
    canvas.width = bw * dpr
    canvas.height = bh * dpr
  }
  ctx.setTransform(dpr, 0, 0, dpr, 0, 0)
  ctx.clearRect(0, 0, bw, bh)
  const cell = 2.5
  const cols = Math.ceil(bw / cell)
  const rows = Math.ceil(bh / cell)
  const front = progress * cols
  for (let r = 0; r < rows; r++) {
    for (let c = 0; c < cols; c++) {
      const d = front - c
      if (d <= 0) {
        ctx.fillStyle = isDark ? '#25252d' : '#e7e4dc'
      } else if (done || d > 5) {
        ctx.fillStyle = done ? (isDark ? '#4ade80' : '#16a34a') : (isDark ? '#f0eef6' : '#191817')
      } else {
        const prob = d / 5
        ctx.fillStyle = prob > BAYER_8X8[r & 7][c & 7] ? (isDark ? '#d4d0e2' : '#3a3835') : (isDark ? '#25252d' : '#e7e4dc')
      }
      ctx.fillRect(c * cell, r * cell, cell - 0.5, cell - 0.5)
    }
  }
}
