import { useCallback, useEffect, useId, useRef, useState } from 'react'
import { useReducedMotion } from 'motion/react'
import { ArrowRight, ArrowCounterClockwise, CheckCircle, FolderOpen, Sparkle, UploadSimple, WarningCircle, X } from '@phosphor-icons/react'
import { BAYER_8X8, bakeHalftonePasses, drawBayerBar, drawHalftoneSlice } from '../utils/halftoneEngine.js'
import useIsDarkTheme from '../hooks/useIsDarkTheme.js'
import ModalShell from './ui/ModalShell.jsx'
import ParticleWorkStage from './ui/ParticleFileStage.jsx'

const STAGE_W = 680
const STAGE_H = 376
const MAX_DROP_FILE_BYTES = 48 * 1024 * 1024
const MAX_DROP_TOTAL_BYTES = 80 * 1024 * 1024

const IMAGE_EXTS = new Set(['png', 'jpg', 'jpeg', 'webp', 'bmp', 'gif', 'avif'])
const VIDEO_EXTS = new Set(['mp4', 'webm', 'mkv', 'mov', 'avi', 'm4v'])

function getFileExt(name = '') {
  const m = String(name).toLowerCase().match(/\.([a-z0-9]{2,5})$/)
  return m ? m[1] : ''
}

function readFileAsBase64(file) {
  return new Promise((resolve, reject) => {
    const reader = new FileReader()
    reader.onload = () => {
      const result = String(reader.result || '')
      const comma = result.indexOf(',')
      resolve(comma >= 0 ? result.slice(comma + 1) : result)
    }
    reader.onerror = () => reject(new Error(`读取文件失败：${file.name}`))
    reader.readAsDataURL(file)
  })
}

/**
 * Unified "Import Local Wallpaper" modal:
 * - Single image -> 5-stage 8x8 Bayer Halftone Scan Decode
 * - Video or multi-file batch -> 13x16 Pixel-Art Particle Stream Assembly
 */
export default function LocalImportDialog({
  open = false,
  isNative = false,
  importState = { importing: false, progress: null, items: [], error: '', seq: 0 },
  onPickNative,
  onDropFiles,
  onResetState,
  onOpenDetail,
  onClose,
}) {
  const titleId = useId()
  const isDark = useIsDarkTheme()
  const reduced = useReducedMotion()

  // mode: 'idle' | 'halftone' | 'particle'
  const [mode, setMode] = useState('idle')
  // halftone sub-phase: 'idle' | 'aperture' | 'decoding' | 'decoded' | 'clearing'
  const [halftonePhase, setHalftonePhase] = useState('idle')
  const [dragOver, setDragOver] = useState(false)
  const [localError, setLocalError] = useState('')
  const [halftoneMeta, setHalftoneMeta] = useState({ name: '', dims: '', progress: 0, note: '' })
  const [particlePreview, setParticlePreview] = useState({ active: false, done: false, ext: 'MP4', title: '', subtitle: '', progress: null })

  const zoneRef = useRef(null)
  const dotCanvasRef = useRef(null)
  const photoCanvasRef = useRef(null)
  const barCanvasRef = useRef(null)
  const objectUrlRef = useRef('')
  const previewTimerRef = useRef(0)

  const halftonePhaseRef = useRef('idle')
  const dragOverRef = useRef(false)
  const pointerRef = useRef({ x: STAGE_W / 2, y: STAGE_H / 2, active: false, strength: 0 })
  const originRef = useRef({ x: STAGE_W / 2, y: STAGE_H / 2 })
  const stageStartRef = useRef(0)
  const bakedRef = useRef(null)
  const dotRafRef = useRef(0)
  const decodeRafRef = useRef(0)
  const lastDotTsRef = useRef(0)
  const handledSeqRef = useRef(importState?.seq || 0)
  const awaitingDropResultRef = useRef(false)

  const isDarkRef = useRef(isDark)
  isDarkRef.current = isDark
  const reducedRef = useRef(reduced)
  reducedRef.current = reduced

  const drawMagneticDots = useCallback(now => {
    const canvas = dotCanvasRef.current
    if (!canvas) return false
    const ctx = canvas.getContext('2d')
    if (!ctx) return false

    const dpr = globalThis.devicePixelRatio || 1
    const pw = Math.max(1, Math.round(STAGE_W * dpr))
    const ph = Math.max(1, Math.round(STAGE_H * dpr))
    if (canvas.width !== pw || canvas.height !== ph) {
      canvas.width = pw
      canvas.height = ph
    }
    const dt = lastDotTsRef.current ? Math.min(80, Math.max(1, now - lastDotTsRef.current)) : 16.67
    lastDotTsRef.current = now

    const hp = pointerRef.current
    const target = dragOverRef.current ? 1 : hp.active ? 0.5 : 0
    hp.strength += (target - hp.strength) * (1 - Math.exp((-14 * dt) / 1000))
    if (Math.abs(target - hp.strength) < 0.005) hp.strength = target

    ctx.setTransform(dpr, 0, 0, dpr, 0, 0)
    ctx.clearRect(0, 0, STAGE_W, STAGE_H)

    const dark = isDarkRef.current
    const spacing = 9
    const t = now * 0.0046
    const maxR = dragOverRef.current ? 164 : 108
    const activeInk = dark ? '#eceaf5' : '#151413'
    const restInk = dark ? '#2f2f38' : '#d5d2cc'

    for (let gy = 0, y = spacing; y < STAGE_H; y += spacing, gy++) {
      for (let gx = 0, x = spacing; x < STAGE_W; x += spacing, gx++) {
        let sz = 1.5
        let lit = false
        if (hp.strength > 0.01 && !reducedRef.current) {
          const dist = Math.hypot(x - hp.x, y - hp.y)
          if (dist < maxR) {
            const norm = 1 - dist / maxR
            const wave = 0.65 + 0.35 * Math.cos(dist * 0.078 - t)
            const density = norm ** 1.25 * wave * hp.strength
            if (density > BAYER_8X8[gy & 7][gx & 7] * 0.72) {
              lit = true
              sz = 1.95 + Math.min(2.8, density * (dragOverRef.current ? 3.0 : 1.55))
            }
          }
        }
        ctx.fillStyle = lit ? activeInk : restInk
        ctx.fillRect(x - sz / 2, y - sz / 2, sz, sz)
      }
    }

    return hp.active || dragOverRef.current || hp.strength > 0.005
  }, [])

  const wakeDots = useCallback(() => {
    if (dotRafRef.current) return
    lastDotTsRef.current = performance.now()
    if (drawMagneticDots(lastDotTsRef.current)) {
      const step = () => {
        if (drawMagneticDots(performance.now())) {
          dotRafRef.current = globalThis.requestAnimationFrame(step)
        } else {
          dotRafRef.current = 0
          lastDotTsRef.current = 0
        }
      }
      dotRafRef.current = globalThis.requestAnimationFrame(step)
    } else {
      lastDotTsRef.current = 0
    }
  }, [drawMagneticDots])

  const runDecodeLoop = useCallback(() => {
    if (decodeRafRef.current) return
    const APERTURE_MS = 230
    const DECODE_MS = 1550
    const CLEAR_MS = 580
    let lastPct = -1

    const tick = () => {
      const now = performance.now()
      const curPhase = halftonePhaseRef.current
      const baked = bakedRef.current
      const pCanvas = photoCanvasRef.current

      let keep = false
      let barP = 0

      if (curPhase === 'aperture') {
        const ae = now - stageStartRef.current
        if (ae >= APERTURE_MS || reducedRef.current) {
          stageStartRef.current = now
          halftonePhaseRef.current = reducedRef.current ? 'decoded' : 'decoding'
          setHalftonePhase(halftonePhaseRef.current)
        }
        keep = true
      } else if (curPhase === 'decoding') {
        const p = Math.min(1, (now - stageStartRef.current) / DECODE_MS)
        barP = p
        const pct = Math.round(p * 100)
        if (pct !== lastPct) {
          lastPct = pct
          setHalftoneMeta(m => ({ ...m, progress: pct }))
        }
        if (p >= 1) {
          halftonePhaseRef.current = 'decoded'
          setHalftonePhase('decoded')
          setHalftoneMeta(m => ({ ...m, progress: 100 }))
        } else {
          keep = true
        }
      } else if (curPhase === 'decoded') {
        barP = 1
      } else if (curPhase === 'clearing') {
        const ct = Math.min(1, (now - stageStartRef.current) / CLEAR_MS)
        barP = 1 - ct
        if (ct >= 1 || reducedRef.current) {
          halftonePhaseRef.current = 'idle'
          bakedRef.current = null
          setHalftonePhase('idle')
          setMode('idle')
          onResetState?.()
          decodeRafRef.current = 0
          globalThis.requestAnimationFrame(() => wakeDots())
          return
        }
        keep = true
      }

      if (pCanvas && baked && curPhase !== 'idle') {
        const dpr = Math.max(2, globalThis.devicePixelRatio || 1)
        const pw = Math.max(1, Math.round(STAGE_W * dpr))
        const ph = Math.max(1, Math.round(STAGE_H * dpr))
        if (pCanvas.width !== pw || pCanvas.height !== ph) {
          pCanvas.width = pw
          pCanvas.height = ph
        }
        const ctx = pCanvas.getContext('2d')
        if (ctx) {
          ctx.setTransform(dpr, 0, 0, dpr, 0, 0)
          ctx.imageSmoothingEnabled = true
          ctx.imageSmoothingQuality = 'high'
          ctx.clearRect(0, 0, STAGE_W, STAGE_H)

          const { orig, passes } = baked
          if (curPhase === 'aperture') {
            const t = Math.min(1, (now - stageStartRef.current) / APERTURE_MS)
            const eased = 1 - (1 - t) ** 3
            const maxR = Math.hypot(STAGE_W, STAGE_H) * 0.72
            ctx.save()
            ctx.beginPath()
            ctx.arc(originRef.current.x, originRef.current.y, 18 + eased * maxR, 0, Math.PI * 2)
            ctx.clip()
            ctx.drawImage(passes[0], 0, 0, STAGE_W, STAGE_H)
            ctx.restore()
          } else if (curPhase === 'decoding') {
            const p = Math.min(1, (now - stageStartRef.current) / DECODE_MS)
            if (p < 0.25) drawHalftoneSlice(ctx, passes[1], passes[0], (p / 0.25) * STAGE_H, STAGE_W, STAGE_H)
            else if (p < 0.50) drawHalftoneSlice(ctx, passes[2], passes[1], ((p - 0.25) / 0.25) * STAGE_H, STAGE_W, STAGE_H)
            else if (p < 0.75) drawHalftoneSlice(ctx, passes[3], passes[2], ((p - 0.50) / 0.25) * STAGE_H, STAGE_W, STAGE_H)
            else drawHalftoneSlice(ctx, orig, passes[3], ((p - 0.75) / 0.25) * STAGE_H, STAGE_W, STAGE_H)
          } else if (curPhase === 'decoded') {
            ctx.drawImage(orig, 0, 0, STAGE_W, STAGE_H)
          } else if (curPhase === 'clearing') {
            const ct = Math.min(1, (now - stageStartRef.current) / CLEAR_MS)
            if (ct < 0.25) drawHalftoneSlice(ctx, passes[3], orig, STAGE_H * (1 - ct / 0.25), STAGE_W, STAGE_H)
            else if (ct < 0.55) drawHalftoneSlice(ctx, passes[2], passes[1], STAGE_H * (1 - (ct - 0.25) / 0.30), STAGE_W, STAGE_H)
            else if (ct < 0.82) ctx.drawImage(passes[0], 0, 0, STAGE_W, STAGE_H)
            else {
              ctx.save()
              ctx.globalAlpha = Math.max(0, 1 - (ct - 0.82) / 0.18)
              ctx.drawImage(passes[0], 0, 0, STAGE_W, STAGE_H)
              ctx.restore()
            }
          }
        }
      }

      if (curPhase !== 'idle') drawBayerBar(barCanvasRef.current, barP, curPhase === 'decoded', isDarkRef.current)

      if (keep) decodeRafRef.current = globalThis.requestAnimationFrame(tick)
      else decodeRafRef.current = 0
    }

    decodeRafRef.current = globalThis.requestAnimationFrame(tick)
  }, [onResetState, wakeDots])

  const startHalftoneDecode = useCallback((src, name, note = '', dropPt = null, fallbackSrc = '') => {
    const img = new Image()
    img.crossOrigin = 'anonymous'
    img.onload = () => {
      const dpr = Math.max(2, globalThis.devicePixelRatio || 1)
      const baked = bakeHalftonePasses(img, STAGE_W, STAGE_H, isDarkRef.current, dpr)
      if (!baked) return
      bakedRef.current = baked
      originRef.current = dropPt || { x: STAGE_W / 2, y: STAGE_H / 2 }
      stageStartRef.current = performance.now()
      halftonePhaseRef.current = reducedRef.current ? 'decoded' : 'aperture'
      setMode('halftone')
      setHalftonePhase(halftonePhaseRef.current)
      setHalftoneMeta({ name, dims: `${img.naturalWidth} × ${img.naturalHeight}`, progress: reducedRef.current ? 100 : 0, note })
      runDecodeLoop()
    }
    img.onerror = () => {
      if (fallbackSrc && fallbackSrc !== src) {
        startHalftoneDecode(fallbackSrc, name, note, dropPt, '')
      }
    }
    img.src = src
  }, [runDecodeLoop])

  const resetToIdle = useCallback(() => {
    setLocalError('')
    awaitingDropResultRef.current = false
    if (previewTimerRef.current) { globalThis.clearTimeout(previewTimerRef.current); previewTimerRef.current = 0 }
    if (mode === 'halftone' && halftonePhaseRef.current !== 'idle' && halftonePhaseRef.current !== 'clearing') {
      stageStartRef.current = performance.now()
      halftonePhaseRef.current = 'clearing'
      setHalftonePhase('clearing')
      runDecodeLoop()
      return
    }
    halftonePhaseRef.current = 'idle'
    bakedRef.current = null
    setHalftonePhase('idle')
    setParticlePreview({ active: false, done: false, ext: 'MP4', title: '', subtitle: '', progress: null })
    setMode('idle')
    onResetState?.()
  }, [mode, onResetState, runDecodeLoop])

  // Paint idle magnetic halftone grid whenever opened or theme changes
  useEffect(() => {
    if (open && mode === 'idle') {
      const frame = globalThis.requestAnimationFrame(() => drawMagneticDots(performance.now()))
      return () => globalThis.cancelAnimationFrame(frame)
    }
    return undefined
  }, [open, mode, isDark, drawMagneticDots])

  // React to live Rust import progress (for videos or multi-file batches)
  useEffect(() => {
    const prog = importState?.progress
    if (!open || !importState?.importing || !prog) return
    if (prog.mediaType === 'video' || (prog.total || 1) > 1) {
      setMode('particle')
      setParticlePreview({
        active: true,
        done: false,
        ext: prog.ext || (prog.mediaType === 'video' ? 'MP4' : 'IMG'),
        title: prog.total > 1 ? `正在批量导入壁纸 (${prog.current}/${prog.total})` : `正在导入 ${prog.fileName || '视频壁纸'}…`,
        subtitle: prog.fileName ? `正在解析并写入壁纸库：${prog.fileName}` : '移动鼠标可引导粒子流汇入像素文档',
        progress: Number.isFinite(prog.percent) ? prog.percent : null,
      })
    }
  }, [open, importState?.importing, importState?.progress])

  // React to Rust import completion (`wallpapers.import-local.result`)
  useEffect(() => {
    const seq = importState?.seq || 0
    if (!open || seq === handledSeqRef.current) return
    handledSeqRef.current = seq

    const items = importState?.items || []
    if (!items.length) return

    const wasDropHalftone = awaitingDropResultRef.current && mode === 'halftone'
    awaitingDropResultRef.current = false

    if (items.length === 1 && items[0].type !== 'video') {
      const item = items[0]
      if (wasDropHalftone) {
        setHalftoneMeta(m => ({ ...m, name: item.title || m.name, note: '已收入本机壁纸库' }))
      } else {
        const src = item.mediaUrl || item.previewUrl
        const fallback = item.previewUrl && item.previewUrl !== src ? item.previewUrl : ''
        if (src) {
          startHalftoneDecode(src, item.title || '本地图片壁纸', '已收入本机壁纸库', null, fallback)
        } else {
          setMode('particle')
          setParticlePreview({ active: false, done: true, ext: 'IMG', title: `已导入 ${item.title}`, subtitle: '已加入本机壁纸库顶部', progress: 100 })
        }
      }
    } else {
      const first = items[0]
      const ext = first?.type === 'video' ? 'MP4' : 'IMG'
      setMode('particle')
      setParticlePreview({
        active: false,
        done: true,
        ext,
        title: items.length === 1 ? `已导入「${first.title}」` : `已批量导入 ${items.length} 项壁纸`,
        subtitle: items.length === 1 ? '已自动加入本机壁纸库顶部，可立即预览或设为桌面' : `包含 ${items.slice(0, 2).map(it => it.title).join('、')}${items.length > 2 ? ' 等' : ''}`,
        progress: 100,
      })
    }
  }, [open, importState?.seq, importState?.items, mode, startHalftoneDecode])

  // Reset visual state cleanly when closed
  useEffect(() => {
    if (!open) {
      if (dotRafRef.current) { globalThis.cancelAnimationFrame(dotRafRef.current); dotRafRef.current = 0 }
      if (decodeRafRef.current) { globalThis.cancelAnimationFrame(decodeRafRef.current); decodeRafRef.current = 0 }
      if (previewTimerRef.current) { globalThis.clearTimeout(previewTimerRef.current); previewTimerRef.current = 0 }
      lastDotTsRef.current = 0
      dragOverRef.current = false
      pointerRef.current.active = false
      pointerRef.current.strength = 0
      halftonePhaseRef.current = 'idle'
      bakedRef.current = null
      awaitingDropResultRef.current = false
      setDragOver(false)
      setLocalError('')
      setHalftonePhase('idle')
      setMode('idle')
      setParticlePreview({ active: false, done: false, ext: 'MP4', title: '', subtitle: '', progress: null })
    }
  }, [open])

  useEffect(() => () => {
    if (dotRafRef.current) { globalThis.cancelAnimationFrame(dotRafRef.current); dotRafRef.current = 0 }
    if (decodeRafRef.current) { globalThis.cancelAnimationFrame(decodeRafRef.current); decodeRafRef.current = 0 }
    if (previewTimerRef.current) { globalThis.clearTimeout(previewTimerRef.current); previewTimerRef.current = 0 }
    if (objectUrlRef.current) { URL.revokeObjectURL(objectUrlRef.current); objectUrlRef.current = '' }
  }, [])

  const updatePointer = e => {
    const rect = zoneRef.current?.getBoundingClientRect()
    if (!rect) return { x: STAGE_W / 2, y: STAGE_H / 2 }
    const pt = {
      x: ((e.clientX - rect.left) / Math.max(1, rect.width)) * STAGE_W,
      y: ((e.clientY - rect.top) / Math.max(1, rect.height)) * STAGE_H,
    }
    pointerRef.current.x = pt.x
    pointerRef.current.y = pt.y
    return pt
  }

  const handleDropFiles = async (fileList, dropPt) => {
    setLocalError('')
    const allFiles = Array.from(fileList || [])
    const valid = allFiles.filter(f => {
      const ext = getFileExt(f.name)
      return IMAGE_EXTS.has(ext) || VIDEO_EXTS.has(ext)
    })
    if (!valid.length) {
      setLocalError('仅支持常见图片（PNG / JPG / WebP / GIF）或视频（MP4 / WebM / MOV）文件。')
      return
    }
    let totalBytes = 0
    for (const f of valid) {
      if (f.size > MAX_DROP_FILE_BYTES) {
        setLocalError(`「${f.name}」超过 48 MB 拖拽直传上限，请点下方「选择本地文件」零拷贝导入。`)
        return
      }
      totalBytes += f.size
    }
    if (totalBytes > MAX_DROP_TOTAL_BYTES) {
      setLocalError('本次拖入总大小超过 80 MB，请点下方「选择本地文件」零拷贝批量导入。')
      return
    }

    const firstExt = getFileExt(valid[0].name)
    const isSingleImage = valid.length === 1 && IMAGE_EXTS.has(firstExt)

    if (isSingleImage) {
      const file = valid[0]
      if (objectUrlRef.current) URL.revokeObjectURL(objectUrlRef.current)
      const url = URL.createObjectURL(file)
      objectUrlRef.current = url
      awaitingDropResultRef.current = isNative
      startHalftoneDecode(
        url,
        file.name,
        isNative ? '正在写入本机壁纸库…' : '预览模式 · 在桌面端中将自动收入壁纸库',
        dropPt,
      )
    } else {
      const extUpper = firstExt.toUpperCase().slice(0, 3) || 'MP4'
      setMode('particle')
      setParticlePreview({
        active: true,
        done: false,
        ext: extUpper,
        title: valid.length === 1 ? `正在导入 ${valid[0].name}…` : `正在批量导入 ${valid.length} 个文件…`,
        subtitle: '移动鼠标引导粒子流汇入像素文档',
        progress: 28,
      })
    }

    if (!isNative) {
      if (!isSingleImage) {
        previewTimerRef.current = globalThis.setTimeout(() => {
          previewTimerRef.current = 0
          setParticlePreview(prev => ({
            ...prev,
            active: false,
            done: true,
            title: valid.length === 1 ? `${valid[0].name} 预览完成` : `已演练导入 ${valid.length} 个文件`,
            subtitle: '浏览器预览模式 · 在桌面端中将自动收入壁纸库',
            progress: 100,
          }))
        }, 1200)
      }
      return
    }

    try {
      const encoded = await Promise.all(valid.map(async f => ({ name: f.name, dataBase64: await readFileAsBase64(f) })))
      onDropFiles?.(encoded)
    } catch (err) {
      awaitingDropResultRef.current = false
      setLocalError(err?.message || '读取拖入文件失败，请改用「选择本地文件」导入。')
    }
  }

  const importedItems = importState?.items || []
  const errorText = localError || importState?.error || ''
  const canOpenDetail = importedItems.length > 0 && !importState?.importing
  const isBusy = Boolean(importState?.importing)

  return (
    <ModalShell
      open={open}
      onClose={() => { if (!isBusy) onClose?.() }}
      dismissible={!isBusy}
      priority={55}
      variant="compact"
      ariaLabelledBy={titleId}
      backdropClassName="z-60 bg-black/52 p-4 backdrop-blur-[3px]"
      panelClassName="w-full max-w-[740px] overflow-hidden rounded-[24px] border border-base-300 bg-base-100 p-6 text-base-content shadow-2xl"
    >
      <div className="flex items-center justify-between gap-3">
        <div className="flex items-center gap-2.5">
          <span className="inline-flex h-9 w-9 shrink-0 items-center justify-center rounded-xl bg-primary/14 text-primary-ink">
            <UploadSimple size={18} weight="bold" />
          </span>
          <h2 id={titleId} className="text-base font-semibold tracking-tight">导入本地壁纸</h2>
        </div>
        <button
          type="button"
          disabled={isBusy}
          className="btn btn-ghost btn-sm h-8 w-8 min-w-0 rounded-full px-0 disabled:opacity-40"
          aria-label="关闭导入弹窗"
          onClick={() => onClose?.()}
        >
          <X size={15} weight="bold" />
        </button>
      </div>

      <div className="mt-4">
        {mode === 'particle' ? (
          <ParticleWorkStage
            ext={particlePreview.ext}
            status={particlePreview.done ? 'done' : 'active'}
            progress={particlePreview.progress}
            heading={particlePreview.title || '正在导入本地壁纸…'}
            subtitle={particlePreview.subtitle}
            className="min-h-[300px] flex flex-col justify-center"
          />
        ) : (
          <div
            ref={zoneRef}
            onPointerMove={e => {
              updatePointer(e)
              pointerRef.current.active = true
              if (halftonePhaseRef.current === 'idle') wakeDots()
            }}
            onPointerLeave={() => {
              pointerRef.current.active = false
              if (halftonePhaseRef.current === 'idle') wakeDots()
            }}
            onDragOver={e => {
              e.preventDefault()
              updatePointer(e)
              if (!dragOverRef.current) {
                dragOverRef.current = true
                setDragOver(true)
                wakeDots()
              }
            }}
            onDragLeave={() => {
              dragOverRef.current = false
              setDragOver(false)
              wakeDots()
            }}
            onDrop={e => {
              e.preventDefault()
              const pt = updatePointer(e)
              dragOverRef.current = false
              setDragOver(false)
              handleDropFiles(e.dataTransfer?.files, pt)
            }}
            className={`relative overflow-hidden rounded-2xl border transition-colors ${
              dragOver
                ? 'border-primary/75'
                : isDark
                  ? 'border-white/12 bg-[#141418]'
                  : 'border-base-300/95 bg-[#f7f5f0]'
            }`}
            style={{ aspectRatio: `${STAGE_W} / ${STAGE_H}` }}
          >
            <canvas ref={dotCanvasRef} className="pointer-events-none absolute inset-0 block h-full w-full" />

            {halftonePhase !== 'idle' ? (
              <canvas ref={photoCanvasRef} className="pointer-events-none absolute inset-0 z-10 block h-full w-full" />
            ) : null}

            {halftonePhase === 'idle' ? (
              <div className="relative z-20 flex h-full flex-col items-center justify-center gap-3 px-6 text-center">
                <span className={`inline-flex h-11 w-11 items-center justify-center rounded-2xl border shadow-xs ${
                  isDark ? 'border-white/12 bg-[#1c1c22]/92 text-primary-ink' : 'border-base-300/90 bg-white/92 text-primary-ink'
                }`}>
                  <Sparkle size={20} weight="duotone" />
                </span>
                <p className="text-[15px] font-semibold text-base-content">
                  {dragOver ? '松开鼠标立即导入' : '拖入图片或视频'}
                </p>
                <button
                  type="button"
                  disabled={!isNative || isBusy}
                  onClick={() => { setLocalError(''); onPickNative?.() }}
                  className="btn btn-primary btn-sm h-9 gap-1.5 rounded-full px-5 text-xs"
                >
                  <FolderOpen size={15} weight="bold" />选择本地文件
                </button>
              </div>
            ) : (
              <>
                <button
                  type="button"
                  aria-label="重置导入预览"
                  disabled={isBusy}
                  onClick={resetToIdle}
                  className="absolute top-2.5 right-2.5 z-30 inline-flex h-7 w-7 cursor-pointer items-center justify-center rounded-full bg-black/58 text-white backdrop-blur-md transition hover:scale-105 hover:bg-black/78 disabled:opacity-40"
                >
                  <X size={13} weight="bold" />
                </button>
                <div className="pointer-events-none absolute inset-x-0 bottom-0 z-20 bg-gradient-to-t from-black/82 via-black/48 to-transparent px-4 pt-6 pb-3 text-white">
                  <div className="flex items-center justify-between gap-2 text-xs">
                    <span className="flex min-w-0 items-center gap-1.5 truncate font-medium">
                      {halftonePhase === 'decoded' && canOpenDetail ? <CheckCircle size={14} weight="fill" className="shrink-0 text-emerald-400" /> : null}
                      <span className="truncate">{halftoneMeta.name}</span>
                    </span>
                    <span className="shrink-0 tabular-nums text-white/82">
                      {halftonePhase === 'decoded' ? halftoneMeta.dims : `${halftoneMeta.progress}%`}
                    </span>
                  </div>
                  <canvas ref={barCanvasRef} className="mt-1.5 block h-[5px] w-full rounded-full" />
                  {halftoneMeta.note ? <p className="mt-1 truncate text-[11px] text-white/76">{halftoneMeta.note}</p> : null}
                </div>
              </>
            )}
          </div>
        )}
      </div>

      {errorText ? (
        <div role="alert" className="mt-3 flex items-start gap-2 rounded-xl border border-error/25 bg-error/10 px-3 py-2 text-xs text-error">
          <WarningCircle size={15} weight="fill" className="mt-0.5 shrink-0" />
          <span className="leading-relaxed">{errorText}</span>
        </div>
      ) : null}

      {mode !== 'idle' ? (
        <div className="mt-4 flex flex-wrap items-center justify-between gap-2">
          <span className="text-xs text-base-content/62">
            {canOpenDetail ? `已导入 ${importedItems.length} 项` : isBusy ? '正在导入…' : ''}
          </span>
          <div className="flex items-center gap-2">
            <button type="button" disabled={isBusy} onClick={resetToIdle} className="btn btn-ghost btn-sm h-8 gap-1 rounded-full px-3 text-xs">
              <ArrowCounterClockwise size={13} weight="bold" />继续导入
            </button>
            {canOpenDetail ? (
              <button
                type="button"
                onClick={() => onOpenDetail?.(importedItems[0])}
                className="btn btn-primary btn-sm h-8 gap-1 rounded-full px-4 text-xs"
              >
                查看壁纸<ArrowRight size={13} weight="bold" />
              </button>
            ) : null}
          </div>
        </div>
      ) : null}
    </ModalShell>
  )
}
