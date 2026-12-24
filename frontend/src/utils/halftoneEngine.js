import { syncCanvas2D } from './canvasKit.js'

export const BAYER_8X8 = [
  [0, 32, 8, 40, 2, 34, 10, 42], [48, 16, 56, 24, 50, 18, 58, 26], [12, 44, 4, 36, 14, 46, 6, 38], [60, 28, 52, 20, 62, 30, 54, 22],
  [3, 35, 11, 43, 1, 33, 9, 41], [51, 19, 59, 27, 49, 17, 57, 25], [15, 47, 7, 39, 13, 45, 5, 37], [63, 31, 55, 23, 61, 29, 53, 21],
].map(row => row.map(v => (v + 0.5) / 64))

const makeOffscreen = (w, h) => Object.assign(document.createElement('canvas'), { width: w, height: h })
const packABGR = (r, g, b) => (0xff000000 | ((b & 255) << 16) | ((g & 255) << 8) | (r & 255)) >>> 0

function extractPalette(data, w, h) {
  const samples = [], chroma = []
  for (let y = 2; y < h; y += 5) for (let x = 2; x < w; x += 5) {
    const i = (y * w + x) * 4, rgb = [data[i], data[i + 1], data[i + 2]]
    samples.push(rgb)
    if (Math.max(...rgb) - Math.min(...rgb) > 36) chroma.push(rgb)
  }
  if (!samples.length) return [[20, 20, 20], [235, 232, 225]]
  samples.sort((a, b) => a[0] + a[1] + a[2] - (b[0] + b[1] + b[2]))
  const pick6 = arr => Array.from({ length: 6 }, (_, i) => [...arr[Math.min(arr.length - 1, Math.floor(((i + 0.5) / 6) * arr.length))]])
  const centroids = pick6(samples)
  if (chroma.length >= 6) {
    chroma.sort((a, b) => (a[0] - a[2]) * 2 + (a[0] + a[1] + a[2]) - ((b[0] - b[2]) * 2 + (b[0] + b[1] + b[2])))
    centroids.push(...pick6(chroma))
  }
  const k = centroids.length
  for (let iter = 0; iter < 4; iter++) {
    const sums = Array.from({ length: k }, () => [0, 0, 0, 0])
    for (const p of samples) {
      let best = 0, bestD = Infinity
      for (let c = 0; c < k; c++) {
        const d = (p[0] - centroids[c][0]) ** 2 + (p[1] - centroids[c][1]) ** 2 + (p[2] - centroids[c][2]) ** 2
        if (d < bestD) { bestD = d; best = c }
      }
      const weight = Math.max(...p) - Math.min(...p) > 36 ? 4 : 1
      sums[best][0] += p[0] * weight; sums[best][1] += p[1] * weight; sums[best][2] += p[2] * weight; sums[best][3] += weight
    }
    for (let c = 0; c < k; c++) if (sums[c][3] > 0) centroids[c] = [0, 1, 2].map(j => Math.round(sums[c][j] / sums[c][3]))
  }
  return centroids
}

function renderHalftonePass(W, H, cell, paintCell) {
  const canvas = makeOffscreen(W, H), ctx = canvas.getContext('2d'), imgData = ctx.createImageData(W, H), buf = new Uint32Array(imgData.data.buffer)
  for (let r = 0, y = 0; y < H; y += cell, r++) {
    const y0 = Math.floor(y), ye = Math.min(H, Math.ceil(y + cell)), by = Math.min(H - 1, Math.floor(y + cell * 0.5))
    for (let col = 0, x = 0; x < W; x += cell, col++) {
      const col32 = paintCell(Math.min(W - 1, Math.floor(x + cell * 0.5)), by, col, r), xe = Math.min(W, Math.ceil(x + cell)), x0 = Math.floor(x)
      for (let py = y0; py < ye; py++) buf.fill(col32, py * W + x0, py * W + xe)
    }
  }
  ctx.putImageData(imgData, 0, 0)
  return canvas
}

export function bakeHalftonePasses(img, W, H, isDark, dpr = 1) {
  const sample = makeOffscreen(W, H), sctx = sample.getContext('2d')
  if (!sctx) return null
  const srcAspect = img.naturalWidth / Math.max(1, img.naturalHeight), dstAspect = W / H
  const sw = srcAspect > dstAspect ? img.naturalHeight * dstAspect : img.naturalWidth
  const sh = srcAspect > dstAspect ? img.naturalHeight : img.naturalWidth / dstAspect
  const sx = (img.naturalWidth - sw) / 2, sy = (img.naturalHeight - sh) / 2
  sctx.imageSmoothingEnabled = true; sctx.imageSmoothingQuality = 'high'
  sctx.drawImage(img, sx, sy, sw, sh, 0, 0, W, H)
  const data = sctx.getImageData(0, 0, W, H).data
  const palette = extractPalette(data, W, H), palette32 = palette.map(p => packABGR(p[0], p[1], p[2]))

  const hi = Math.max(1, Math.min(3, Number(dpr) || 1)), origW = Math.max(W, Math.round(W * hi)), origH = Math.max(H, Math.round(H * hi))
  const orig = makeOffscreen(origW, origH), octx = orig.getContext('2d')
  if (!octx) return null
  octx.imageSmoothingEnabled = true; octx.imageSmoothingQuality = 'high'
  octx.drawImage(img, sx, sy, sw, sh, 0, 0, origW, origH)

  const lumAt = (bx, by) => { const i = (by * W + bx) * 4; return (0.299 * data[i] + 0.587 * data[i + 1] + 0.114 * data[i + 2]) / 255 }
  const bg0 = isDark ? packABGR(24, 24, 28) : packABGR(244, 241, 234), fg0 = isDark ? packABGR(236, 234, 242) : packABGR(20, 20, 19)
  const p0 = renderHalftonePass(W, H, 8, (bx, by, c, r) => {
    const lum = lumAt(bx, by), m = isDark ? (lum - 0.14) / 0.68 : (0.84 - lum) / 0.62
    return Math.max(0, Math.min(1, m)) > BAYER_8X8[r & 7][c & 7] ? fg0 : bg0
  })

  const levels = isDark
    ? [packABGR(21, 21, 25), packABGR(82, 82, 92), packABGR(156, 154, 166), packABGR(238, 234, 227)]
    : [packABGR(20, 20, 19), packABGR(107, 105, 102), packABGR(177, 174, 169), packABGR(243, 240, 233)]
  const p1 = renderHalftonePass(W, H, 4, (bx, by, c, r) =>
    levels[Math.max(0, Math.min(3, Math.floor(Math.max(0, Math.min(1, (lumAt(bx, by) - 0.08) / 0.86)) * 3 + BAYER_8X8[r & 7][c & 7])))])

  const p2 = renderHalftonePass(W, H, 4, (bx, by, c, r) => {
    const i = (by * W + bx) * 4, b = (BAYER_8X8[r & 7][c & 7] - 0.5) * 42, tr = data[i] + b, tg = data[i + 1] + b, tb = data[i + 2] + b
    let best = 0, bestD = Infinity
    for (let k = 0; k < palette.length; k++) {
      const p = palette[k], d = (tr - p[0]) ** 2 * 0.3 + (tg - p[1]) ** 2 * 0.59 + (tb - p[2]) ** 2 * 0.11
      if (d < bestD) { bestD = d; best = k }
    }
    return palette32[best]
  })

  const lut = [28, 108, 184, 248]
  const p3 = renderHalftonePass(W, H, 2.5, (bx, by, c, r) => {
    const i = (by * W + bx) * 4
    const q = (ch, ro, co) => lut[Math.min(3, Math.floor((data[i + ch] / 255) * 3 + BAYER_8X8[(r + ro) & 7][(c + co) & 7]))]
    return packABGR(q(0, 0, 0), q(1, 2, 3), q(2, 5, 1))
  })
  return { orig, passes: [p0, p1, p2, p3] }
}

export function drawHalftoneSlice(ctx, topImg, botImg, splitY, W, H) {
  ctx.imageSmoothingEnabled = true; ctx.imageSmoothingQuality = 'high'
  const clipDraw = (img, y, h) => { ctx.save(); ctx.beginPath(); ctx.rect(0, y, W, h); ctx.clip(); ctx.drawImage(img, 0, 0, W, H); ctx.restore() }
  if (splitY > 0) clipDraw(topImg, 0, splitY)
  if (splitY < H) clipDraw(botImg, splitY, H - splitY)
}

export function drawBayerBar(canvas, progress, done, isDark) {
  if (!canvas) return
  const rect = canvas.getBoundingClientRect(), bw = Math.max(1, Math.round(rect.width)), bh = Math.max(1, Math.round(rect.height))
  const ctx = syncCanvas2D(canvas, bw, bh)
  if (!ctx) return
  const cell = 2.5, cols = Math.ceil(bw / cell), rows = Math.ceil(bh / cell), front = progress * cols
  const emptyCol = isDark ? '#25252d' : '#e7e4dc', solidCol = done ? (isDark ? '#4ade80' : '#16a34a') : (isDark ? '#f0eef6' : '#191817')
  const edgeCol = isDark ? '#d4d0e2' : '#3a3835'
  for (let r = 0; r < rows; r++) for (let c = 0; c < cols; c++) {
    const d = front - c
    ctx.fillStyle = d <= 0 ? emptyCol : (done || d > 5) ? solidCol : (d / 5 > BAYER_8X8[r & 7][c & 7] ? edgeCol : emptyCol)
    ctx.fillRect(c * cell, r * cell, cell - 0.5, cell - 0.5)
  }
}
