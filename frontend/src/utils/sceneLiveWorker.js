import { EXPIRED_FRAME_SOURCE as EXPIRED, FRAME_HEADER_BYTES, MAX_FRAME_PIXELS, createFrameSourcePool } from './sceneFrameTransport.js'

const SNAPSHOT_MAX_EDGE = 960
const MAX_WORKER_BITMAPS = 16
const WS_CMD_SUB = 1
const WS_CMD_UNSUB = 2
const WS_CMD_ACK = 3
const WS_MSG_FRAME = 1
const WS_MSG_EXPIRED = 2
const WS_FRAME_PREFIX = 9

const VS_SRC = `#version 300 es
uniform vec2 uUvScale;
out vec2 vUv;
void main() {
  vec2 p = vec2((gl_VertexID << 1) & 2, gl_VertexID & 2);
  vUv = (p * 0.5) * uUvScale;
  gl_Position = vec4(p.x - 1.0, 1.0 - p.y, 0.0, 1.0);
}`
const FS_SRC = `#version 300 es
precision highp float;
in vec2 vUv;
uniform sampler2D uTex;
uniform vec2 uUvMax;
out vec4 fragColor;
void main() { fragColor = texture(uTex, min(vUv, uUvMax)); }`

const slots = new Map()
const framePool = createFrameSourcePool()
const bitmapCache = new Map()
let sharedCanvas = null
let sharedGl = null
let sharedProg = null
let sharedTex = null
let sharedVao = null
let sharedUvScaleLoc = null
let sharedUvMaxLoc = null
let sharedTexW = 0
let sharedTexH = 0
let lastUploadedSource = null
let lastUploadedW = 0
let lastUploadedH = 0
let glDisabled = false
let docHidden = false
let lensActive = false
let hadSharedGl = false
let glRetryAfter = 0
let fallback2dCanvas = null
let fallback2dCtx = null
let cacheEpoch = 0

let wsConn = null
let wsUrl = ''
let wsReady = false
let wsDisabledUntil = 0
let wsExpectedClose = false
const wsKeySlots = new Map()
const wsLastSerial = new Map()
const wsWaitingAck = new Map()

function parseLoopbackWsTarget(href) {
  try {
    const u = new URL(href)
    if (u.protocol !== 'http:' || u.hostname !== '127.0.0.1') return null
    const m = u.pathname.match(/^\/ls\/([0-9a-fA-F]+)\/(\d+)$/)
    if (!m) return null
    const key = Number(m[2])
    if (!Number.isSafeInteger(key) || key <= 0) return null
    return { wsUrl: `ws://127.0.0.1:${u.port}/ls/${m[1]}/ws`, key }
  } catch {
    return null
  }
}

function sendWsCmd(op, key, serial = 0) {
  if (!wsConn || wsConn.readyState !== 1) return false
  const hasSerial = op === WS_CMD_SUB || op === WS_CMD_ACK
  const buf = new ArrayBuffer(hasSerial ? 13 : 9)
  const dv = new DataView(buf)
  dv.setUint8(0, op)
  const lo = key >>> 0
  const hi = Math.floor(key / 4294967296) >>> 0
  dv.setUint32(1, lo, true)
  dv.setUint32(5, hi, true)
  if (hasSerial) dv.setUint32(9, serial >>> 0, true)
  try { wsConn.send(buf); return true } catch { return false }
}

function getActiveWsInterval(key) {
  if (docHidden) return -1
  const set = wsKeySlots.get(key)
  if (!set || set.size === 0) return -1
  let minMs = Infinity
  for (const s of set) {
    if (!s.suspended) minMs = Math.min(minMs, s.minInterval || 22)
  }
  return Number.isFinite(minMs) ? minMs : -1
}

function flushWsAck(key) {
  if (!wsReady) return
  const interval = getActiveWsInterval(key)
  if (interval < 0) { wsWaitingAck.set(key, true); return }
  wsWaitingAck.set(key, false)
  sendWsCmd(WS_CMD_ACK, key, wsLastSerial.get(key) || 0)
}

function fallbackAllWsSlotsToHttp() {
  wsReady = false
  wsWaitingAck.clear()
  for (const [key, set] of [...wsKeySlots.entries()]) {
    for (const slot of [...set]) {
      slot.wsKey = 0
      if (slot.source) scheduleSlot(slot)
    }
    wsKeySlots.delete(key)
  }
}

function closeWsCleanly() {
  wsWaitingAck.clear()
  if (wsConn) {
    wsExpectedClose = true
    const prev = wsConn
    wsConn = null
    wsReady = false
    try { prev.close(1000) } catch { /* ignore */ }
  }
}

function ensureWsConnection(targetUrl) {
  if (docHidden || typeof WebSocket === 'undefined' || performance.now() < wsDisabledUntil) return false
  if (wsConn && wsUrl === targetUrl && (wsConn.readyState === 0 || wsConn.readyState === 1)) return true
  if (wsConn) closeWsCleanly()
  wsUrl = targetUrl
  wsExpectedClose = false
  try {
    const ws = new WebSocket(targetUrl)
    ws.binaryType = 'arraybuffer'
    wsConn = ws
    ws.onopen = () => {
      if (wsConn !== ws) return
      wsReady = true
      for (const [key, set] of wsKeySlots.entries()) {
        if (set.size > 0 && getActiveWsInterval(key) >= 0) {
          sendWsCmd(WS_CMD_SUB, key, wsLastSerial.get(key) || 0)
        }
      }
    }
    ws.onmessage = ev => {
      if (wsConn !== ws || !(ev.data instanceof ArrayBuffer)) return
      const buf = ev.data
      if (buf.byteLength < WS_FRAME_PREFIX) return
      const dv = new DataView(buf)
      const msgType = dv.getUint8(0)
      const key = dv.getUint32(1, true) + dv.getUint32(5, true) * 4294967296
      const set = wsKeySlots.get(key)
      if (!set || set.size === 0) { sendWsCmd(WS_CMD_UNSUB, key); return }
      if (msgType === WS_MSG_EXPIRED) {
        wsKeySlots.delete(key)
        wsLastSerial.delete(key)
        wsWaitingAck.delete(key)
        for (const slot of [...set]) {
          slot.wsKey = 0
          globalThis.postMessage({ type: 'expired', slotId: slot.slotId, gen: slot.gen })
        }
        return
      }
      if (msgType !== WS_MSG_FRAME || buf.byteLength < WS_FRAME_PREFIX + FRAME_HEADER_BYTES) return
      const serial = dv.getUint32(WS_FRAME_PREFIX, true)
      const width = dv.getUint32(WS_FRAME_PREFIX + 4, true)
      const height = dv.getUint32(WS_FRAME_PREFIX + 8, true)
      const pixels = width * height
      if (!serial || !pixels || pixels > MAX_FRAME_PIXELS || buf.byteLength !== WS_FRAME_PREFIX + FRAME_HEADER_BYTES + pixels * 4) return
      const rgba = new Uint8Array(buf, WS_FRAME_PREFIX + FRAME_HEADER_BYTES, pixels * 4)
      // Avoid retaining ~15MB interactive detail ArrayBuffers in JS memory when snapshots are capped at 960px.
      const keepForSnap = Math.max(width, height) <= SNAPSHOT_MAX_EDGE ? { serial, width, height, rgba } : null
      wsLastSerial.set(key, serial)
      for (const slot of set) {
        if (slot.suspended || docHidden || slot.serial === serial) continue
        slot.serial = serial
        slot.lastFrame = keepForSnap
        paintSlotPixels(slot, width, height, rgba, null)
        slot.hasPixels = true
        if (!slot.reportedPlaying || width !== slot.reportedW || height !== slot.reportedH) {
          const firstPlay = !slot.reportedPlaying
          slot.reportedPlaying = true
          slot.reportedW = width
          slot.reportedH = height
          globalThis.postMessage({ type: 'playing', slotId: slot.slotId, gen: slot.gen, serial, width, height })
          if (firstPlay && keepForSnap) emitSnapshot(slot, slot.id)
        } else if (lensActive) {
          globalThis.postMessage({ type: 'serial', slotId: slot.slotId, serial })
        }
      }
      flushWsAck(key)
    }
    ws.onerror = () => {
      if (wsConn !== ws || wsExpectedClose || docHidden) return
      wsDisabledUntil = performance.now() + 4000
      fallbackAllWsSlotsToHttp()
    }
    ws.onclose = () => {
      if (wsConn !== ws) return
      wsConn = null
      wsReady = false
      if (wsExpectedClose || docHidden) { wsExpectedClose = false; return }
      wsDisabledUntil = performance.now() + 2500
      fallbackAllWsSlotsToHttp()
    }
    return true
  } catch {
    wsConn = null; wsReady = false
    wsDisabledUntil = performance.now() + 4000
    return false
  }
}

function subscribeWsSlot(slot, target) {
  if (!ensureWsConnection(target.wsUrl)) return false
  const key = target.key
  let set = wsKeySlots.get(key)
  if (!set) { set = new Set(); wsKeySlots.set(key, set) }
  const wasEmpty = set.size === 0
  set.add(slot)
  slot.wsKey = key
  if (wsReady && !slot.suspended && !docHidden) {
    if (wasEmpty) sendWsCmd(WS_CMD_SUB, key, slot.serial || 0)
    else if (wsWaitingAck.get(key)) flushWsAck(key)
  }
  return true
}

function unsubscribeWsSlot(slot) {
  const key = slot?.wsKey
  if (!key) return
  slot.wsKey = 0
  const set = wsKeySlots.get(key)
  if (!set) return
  set.delete(slot)
  if (set.size === 0) {
    wsKeySlots.delete(key)
    wsLastSerial.delete(key)
    wsWaitingAck.delete(key)
    sendWsCmd(WS_CMD_UNSUB, key)
  }
}

function ensureSharedGl(width, height) {
  if (glDisabled || typeof OffscreenCanvas === 'undefined') return null
  if (!sharedGl && glRetryAfter > 0 && performance.now() < glRetryAfter) return null
  if (!sharedGl) {
    try {
      const c = new OffscreenCanvas(Math.max(1, width), Math.max(1, height))
      const gl = c.getContext('webgl2', {
        alpha: false, antialias: false, depth: false, stencil: false,
        powerPreference: 'high-performance', preserveDrawingBuffer: false,
      })
      if (gl && typeof c.transferToImageBitmap === 'function') {
        const compile = (type, src) => {
          const s = gl.createShader(type)
          if (!s) return null
          gl.shaderSource(s, src); gl.compileShader(s)
          if (gl.getShaderParameter(s, gl.COMPILE_STATUS)) return s
          gl.deleteShader(s); return null
        }
        const vs = compile(gl.VERTEX_SHADER, VS_SRC), fs = compile(gl.FRAGMENT_SHADER, FS_SRC)
        const prog = vs && fs ? gl.createProgram() : null
        if (prog) { gl.attachShader(prog, vs); gl.attachShader(prog, fs); gl.linkProgram(prog) }
        if (vs) gl.deleteShader(vs)
        if (fs) gl.deleteShader(fs)
        const tex = prog && gl.getProgramParameter(prog, gl.LINK_STATUS) ? gl.createTexture() : null
        const vao = tex ? gl.createVertexArray() : null
        if (vao) {
          gl.bindTexture(gl.TEXTURE_2D, tex)
          gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE)
          gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE)
          gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.LINEAR)
          gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.LINEAR)
          gl.pixelStorei(gl.UNPACK_ALIGNMENT, 4)
          gl.useProgram(prog)
          gl.uniform1i(gl.getUniformLocation(prog, 'uTex'), 0)
          sharedUvScaleLoc = gl.getUniformLocation(prog, 'uUvScale')
          sharedUvMaxLoc = gl.getUniformLocation(prog, 'uUvMax')
          c.addEventListener('webglcontextlost', e => {
            e.preventDefault()
            sharedGl = sharedProg = sharedTex = sharedVao = sharedUvScaleLoc = sharedUvMaxLoc = null
            sharedCanvas = null; sharedTexW = sharedTexH = 0
            lastUploadedSource = null; lastUploadedW = lastUploadedH = 0
            glRetryAfter = performance.now() + 450
          }, { once: true })
          hadSharedGl = true
          sharedCanvas = c; sharedGl = gl; sharedProg = prog; sharedTex = tex; sharedVao = vao
        }
      }
    } catch { /* fallback to 2d */ }
    if (!sharedGl) {
      if (hadSharedGl) glRetryAfter = performance.now() + 500
      else glDisabled = true
      return null
    }
  }
  if (sharedCanvas.width !== width) sharedCanvas.width = width
  if (sharedCanvas.height !== height) sharedCanvas.height = height
  sharedGl.viewport(0, 0, width, height)
  return sharedGl
}

function renderToGpuBitmap(width, height, rgba, srcBitmap) {
  const gl = ensureSharedGl(width, height)
  if (!gl) return null
  gl.bindTexture(gl.TEXTURE_2D, sharedTex)
  if (width > sharedTexW || height > sharedTexH) {
    sharedTexW = Math.max(sharedTexW, width)
    sharedTexH = Math.max(sharedTexH, height)
    gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA8, sharedTexW, sharedTexH, 0, gl.RGBA, gl.UNSIGNED_BYTE, null)
    lastUploadedSource = null
  }
  const uploadKey = srcBitmap || rgba
  if (!uploadKey || uploadKey !== lastUploadedSource || width !== lastUploadedW || height !== lastUploadedH) {
    if (srcBitmap) gl.texSubImage2D(gl.TEXTURE_2D, 0, 0, 0, gl.RGBA, gl.UNSIGNED_BYTE, srcBitmap)
    else gl.texSubImage2D(gl.TEXTURE_2D, 0, 0, 0, width, height, gl.RGBA, gl.UNSIGNED_BYTE, rgba)
    lastUploadedSource = uploadKey
    lastUploadedW = width
    lastUploadedH = height
  }
  gl.useProgram(sharedProg)
  if (sharedUvScaleLoc) gl.uniform2f(sharedUvScaleLoc, width / sharedTexW, height / sharedTexH)
  if (sharedUvMaxLoc) gl.uniform2f(sharedUvMaxLoc, Math.max(0.5, width - 0.5) / sharedTexW, Math.max(0.5, height - 0.5) / sharedTexH)
  gl.bindVertexArray(sharedVao)
  gl.drawArrays(gl.TRIANGLE_STRIP, 0, 4)
  return sharedCanvas.transferToImageBitmap()
}

function paintSlotPixels(slot, width, height, rgba, bitmap) {
  if (slot.bmpCtx) {
    const gpuBmp = renderToGpuBitmap(width, height, rgba, bitmap)
    if (gpuBmp) { slot.bmpCtx.transferFromImageBitmap(gpuBmp); return }
    try {
      if (!fallback2dCanvas && typeof OffscreenCanvas !== 'undefined') {
        fallback2dCanvas = new OffscreenCanvas(width, height)
        fallback2dCtx = fallback2dCanvas.getContext('2d', { alpha: false })
      }
      if (fallback2dCtx && typeof fallback2dCanvas.transferToImageBitmap === 'function') {
        if (fallback2dCanvas.width !== width) fallback2dCanvas.width = width
        if (fallback2dCanvas.height !== height) fallback2dCanvas.height = height
        if (bitmap) fallback2dCtx.drawImage(bitmap, 0, 0)
        else fallback2dCtx.putImageData(new ImageData(new Uint8ClampedArray(rgba.buffer, rgba.byteOffset, rgba.byteLength), width, height), 0, 0)
        slot.bmpCtx.transferFromImageBitmap(fallback2dCanvas.transferToImageBitmap())
        return
      }
    } catch { /* ignore */ }
  }
  if (!slot.ctx2d) slot.ctx2d = slot.canvas.getContext('2d', { alpha: false })
  if (!slot.ctx2d) return
  if (slot.canvas.width !== width) slot.canvas.width = width
  if (slot.canvas.height !== height) slot.canvas.height = height
  if (bitmap) slot.ctx2d.drawImage(bitmap, 0, 0)
  else slot.ctx2d.putImageData(new ImageData(new Uint8ClampedArray(rgba.buffer, rgba.byteOffset, rgba.byteLength), width, height), 0, 0)
}

function cacheWorkerBitmap(id, bitmap, width, height) {
  const prev = bitmapCache.get(id)
  if (prev && prev.bitmap !== bitmap) try { prev.bitmap.close?.() } catch { /* ignore */ }
  bitmapCache.delete(id)
  bitmapCache.set(id, { bitmap, width, height })
  if (bitmapCache.size > MAX_WORKER_BITMAPS) {
    const oldest = bitmapCache.keys().next().value
    if (oldest !== undefined) {
      try { bitmapCache.get(oldest)?.bitmap?.close?.() } catch { /* ignore */ }
      bitmapCache.delete(oldest)
    }
  }
}

function emitSnapshot(slot, id) {
  const f = slot?.lastFrame
  if (!id || !f || slot.snapshotPending) return
  const { width: w, height: h, rgba } = f
  if (w <= 0 || h <= 0 || Math.max(w, h) > SNAPSHOT_MAX_EDGE || typeof createImageBitmap !== 'function') return
  const snapEpoch = cacheEpoch
  slot.snapshotPending = true
  const gpuBmp = renderToGpuBitmap(w, h, rgba, null)
  const seed = gpuBmp
    ? Promise.resolve(gpuBmp)
    : createImageBitmap(new ImageData(new Uint8ClampedArray(rgba.buffer, rgba.byteOffset, rgba.byteLength), w, h))
  seed
    .then(async workerBmp => {
      if (cacheEpoch !== snapEpoch) { try { workerBmp?.close?.() } catch { /* ignore */ } return }
      const mainBmp = await createImageBitmap(workerBmp)
      if (cacheEpoch !== snapEpoch) {
        try { workerBmp?.close?.(); mainBmp?.close?.() } catch { /* ignore */ }
        return
      }
      cacheWorkerBitmap(id, workerBmp, w, h)
      globalThis.postMessage({ type: 'snapshot', id, width: w, height: h, bitmap: mainBmp }, [mainBmp])
    })
    .catch(() => {})
    .finally(() => { slot.snapshotPending = false })
}

function clearSlotTimers(slot) {
  if (slot.timer) { clearTimeout(slot.timer); slot.timer = 0 }
}

function stopSlotStream(slot, snapshotId) {
  if (!slot) return
  if (snapshotId && !slot.source?.expired) emitSnapshot(slot, snapshotId)
  unsubscribeWsSlot(slot)
  slot.runToken += 1
  clearSlotTimers(slot)
  slot.fallbackHref = ''
  if (slot.source) { framePool.release(slot.source); slot.source = null }
}

function scheduleSlot(slot) {
  if (slot.wsKey) {
    if (!slot.suspended && !docHidden && wsReady) {
      if (wsWaitingAck.get(slot.wsKey)) flushWsAck(slot.wsKey)
      else sendWsCmd(WS_CMD_SUB, slot.wsKey, slot.serial || 0)
    }
    return
  }
  if (!slot.source || slot.suspended || docHidden || slot.timer || slot.inFlight) return
  const wait = Math.max(0, Math.floor(slot.dueAt - performance.now()))
  slot.timer = setTimeout(() => { slot.timer = 0; tickSlot(slot) }, wait)
}

async function tickSlot(slot) {
  if (!slot.source || slot.suspended || docHidden || slot.inFlight) return
  const now = performance.now()
  if (now < slot.dueAt - 1) { scheduleSlot(slot); return }
  slot.dueAt = now + slot.minInterval
  const token = slot.runToken, reqSrc = slot.source
  slot.inFlight = true
  try {
    const frame = await framePool.fetchFrame(reqSrc, slot.serial)
    slot.inFlight = false
    if (slot.runToken !== token || slot.source !== reqSrc) return
    if (frame === EXPIRED) { globalThis.postMessage({ type: 'expired', slotId: slot.slotId, gen: slot.gen }); return }
    if (frame && frame.serial !== slot.serial) {
      slot.serial = frame.serial
      const keepForSnap = Math.max(frame.width, frame.height) <= SNAPSHOT_MAX_EDGE ? frame : null
      slot.lastFrame = keepForSnap
      paintSlotPixels(slot, frame.width, frame.height, frame.rgba, null)
      slot.hasPixels = true
      if (!slot.reportedPlaying || frame.width !== slot.reportedW || frame.height !== slot.reportedH) {
        const firstPlay = !slot.reportedPlaying
        slot.reportedPlaying = true
        slot.reportedW = frame.width
        slot.reportedH = frame.height
        globalThis.postMessage({ type: 'playing', slotId: slot.slotId, gen: slot.gen, serial: frame.serial, width: frame.width, height: frame.height })
        if (firstPlay && keepForSnap) emitSnapshot(slot, slot.id)
      } else if (lensActive) {
        globalThis.postMessage({ type: 'serial', slotId: slot.slotId, serial: frame.serial })
      }
    } else if (!frame) {
      slot.dueAt = performance.now() + 6
    }
    scheduleSlot(slot)
  } catch {
    slot.inFlight = false
    if (slot.runToken !== token || slot.source !== reqSrc) return
    if (slot.fallbackHref && reqSrc.href !== slot.fallbackHref) {
      const fb = slot.fallbackHref
      slot.fallbackHref = ''
      framePool.release(slot.source)
      slot.source = framePool.acquire(fb)
      slot.dueAt = 0
      scheduleSlot(slot)
      return
    }
    globalThis.postMessage({ type: 'error', slotId: slot.slotId, gen: slot.gen })
  }
}

globalThis.onmessage = ({ data: msg }) => {
  if (!msg) return
  switch (msg.type) {
    case 'attach': {
      if (!msg.canvas) return
      const canBitmap = !glDisabled && typeof OffscreenCanvas !== 'undefined' && typeof OffscreenCanvas.prototype?.transferToImageBitmap === 'function'
      const bmpCtx = canBitmap ? msg.canvas.getContext('bitmaprenderer', { alpha: false }) : null
      const ctx2d = bmpCtx ? null : msg.canvas.getContext('2d', { alpha: false })
      if (!bmpCtx && !ctx2d) return
      slots.set(msg.slotId, {
        slotId: msg.slotId, canvas: msg.canvas, bmpCtx, ctx2d, lastFrame: null,
        id: '', gen: 0, runToken: 0, wsKey: 0,
        source: null, fallbackHref: '', minInterval: 22, suspended: false,
        timer: 0, inFlight: false, dueAt: 0, serial: 0, reportedPlaying: false,
        reportedW: 0, reportedH: 0, hasPixels: false, snapshotPending: false,
      })
      break
    }
    case 'paintCached': {
      const slot = slots.get(msg.slotId), hit = bitmapCache.get(msg.id)
      if (!slot || !hit?.bitmap) break
      try {
        paintSlotPixels(slot, hit.width, hit.height, null, hit.bitmap)
        slot.hasPixels = true
        globalThis.postMessage({ type: 'cachedPainted', slotId: slot.slotId, width: hit.width, height: hit.height })
      } catch { /* ignore */ }
      break
    }
    case 'start': {
      const slot = slots.get(msg.slotId)
      if (!slot) break
      stopSlotStream(slot, '')
      Object.assign(slot, {
        id: msg.id, gen: msg.gen, wsKey: 0, source: framePool.acquire(msg.frameUrl),
        fallbackHref: msg.fallbackUrl || '', minInterval: msg.minInterval || 22,
        suspended: Boolean(msg.suspended), dueAt: 0, serial: 0, reportedPlaying: false,
        reportedW: 0, reportedH: 0, lastFrame: null, hasPixels: false,
      })
      const wsTarget = parseLoopbackWsTarget(msg.frameUrl)
      if (!wsTarget || !subscribeWsSlot(slot, wsTarget)) scheduleSlot(slot)
      break
    }
    case 'stop': stopSlotStream(slots.get(msg.slotId), msg.snapshotId); break
    case 'suspend': {
      const slot = slots.get(msg.slotId)
      if (!slot) break
      slot.suspended = Boolean(msg.suspended)
      if (slot.suspended) { clearSlotTimers(slot); emitSnapshot(slot, slot.id) }
      else scheduleSlot(slot)
      break
    }
    case 'detach': {
      const slot = slots.get(msg.slotId)
      if (slot) {
        stopSlotStream(slot, msg.snapshotId)
        slot.lastFrame = null
        slots.delete(msg.slotId)
      }
      break
    }
    case 'hidden': {
      docHidden = Boolean(msg.hidden)
      if (docHidden) {
        for (const slot of slots.values()) clearSlotTimers(slot)
        closeWsCleanly()
      } else {
        if (wsKeySlots.size > 0 && wsUrl) ensureWsConnection(wsUrl)
        for (const slot of slots.values()) scheduleSlot(slot)
      }
      break
    }
    case 'lens': lensActive = Boolean(msg.active); break
    case 'evictCache': {
      cacheEpoch += 1
      lastUploadedSource = null
      const idSet = new Set(msg.ids || [])
      for (const id of idSet) {
        try { bitmapCache.get(id)?.bitmap?.close?.() } catch { /* ignore */ }
        bitmapCache.delete(id)
      }
      for (const slot of slots.values()) {
        if (idSet.has(slot.id)) slot.lastFrame = null
      }
      break
    }
    case 'clearCache':
      cacheEpoch += 1
      lastUploadedSource = null
      for (const v of bitmapCache.values()) try { v.bitmap?.close?.() } catch { /* ignore */ }
      bitmapCache.clear()
      for (const slot of slots.values()) slot.lastFrame = null
      break
  }
}
