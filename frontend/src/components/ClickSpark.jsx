import { useCallback, useEffect, useRef } from 'react'
import { prefersReducedMotion } from '../appConfig.js'

export const SPARK_EVENT = 'wallpapervault:spark'

export default function ClickSpark({
  sparkColor = '#7c3aed',
  sizePercent = 100,
  sparkCount = 8,
  duration = 520,
  children,
}) {
  const canvasRef = useRef(null)
  const sparksRef = useRef([])
  const animationRef = useRef(0)
  const sizeDirtyRef = useRef(true)
  const sparkColorRef = useRef(sparkColor)
  sparkColorRef.current = sparkColor
  const scale = Math.max(0, Number(sizePercent) || 0) / 100
  const effectiveDuration = duration * Math.max(1, Math.min(5, Math.sqrt(scale)))

  const ensureCanvasSize = useCallback(() => {
    const canvas = canvasRef.current
    if (!canvas || !sizeDirtyRef.current) return
    sizeDirtyRef.current = false
    const ratio = Math.min(globalThis.devicePixelRatio || 1, 2)
    canvas.width = Math.max(1, Math.round(globalThis.innerWidth * ratio))
    canvas.height = Math.max(1, Math.round(globalThis.innerHeight * ratio))
    canvas.style.width = `${globalThis.innerWidth}px`
    canvas.style.height = `${globalThis.innerHeight}px`
    canvas.getContext('2d')?.setTransform(ratio, 0, 0, ratio, 0, 0)
  }, [])

  const draw = useCallback(timestamp => {
    const canvas = canvasRef.current
    const context = canvas?.getContext('2d')
    if (!canvas || !context) {
      animationRef.current = 0
      return
    }

    context.clearRect(0, 0, globalThis.innerWidth, globalThis.innerHeight)
    sparksRef.current = sparksRef.current.filter(spark => {
      const elapsed = Math.max(0, timestamp - spark.startTime)
      if (elapsed >= effectiveDuration) return false

      const progress = elapsed / effectiveDuration
      const eased = progress * (2 - progress)
      const distance = eased * 46 * scale
      const lineLength = Math.max(1, 12 * scale * (1 - eased))
      const x1 = spark.x + distance * Math.cos(spark.angle)
      const y1 = spark.y + distance * Math.sin(spark.angle)
      const x2 = spark.x + (distance + lineLength) * Math.cos(spark.angle)
      const y2 = spark.y + (distance + lineLength) * Math.sin(spark.angle)

      context.globalAlpha = 1 - progress
      context.strokeStyle = sparkColorRef.current
      context.lineWidth = Math.max(1.5, Math.min(120, 2 * Math.pow(scale, 0.75)))
      context.lineCap = 'round'
      context.beginPath()
      context.moveTo(x1, y1)
      context.lineTo(x2, y2)
      context.stroke()
      return true
    })
    context.globalAlpha = 1

    if (sparksRef.current.length > 0) {
      animationRef.current = requestAnimationFrame(draw)
    } else {
      animationRef.current = 0
      canvas.style.display = 'none'
    }
  }, [effectiveDuration, scale])

  const emit = useCallback((x, y) => {
    if (scale <= 0 || prefersReducedMotion()) return
    const canvas = canvasRef.current
    if (canvas && canvas.style.display === 'none') canvas.style.display = 'block'
    ensureCanvasSize()
    const now = performance.now()
    for (let i = 0; i < sparkCount; i++) {
      sparksRef.current.push({ x, y, angle: (Math.PI * 2 * i) / sparkCount, startTime: now })
    }
    if (!animationRef.current) animationRef.current = requestAnimationFrame(draw)
  }, [draw, ensureCanvasSize, scale, sparkCount])

  useEffect(() => {
    const onResize = () => {
      sizeDirtyRef.current = true
      if (sparksRef.current.length > 0) ensureCanvasSize()
    }
    globalThis.addEventListener('resize', onResize, { passive: true })
    return () => globalThis.removeEventListener('resize', onResize)
  }, [ensureCanvasSize])

  useEffect(() => {
    const handleExternalSpark = event => {
      emit(event.detail?.x ?? 0, event.detail?.y ?? 0)
    }
    globalThis.addEventListener(SPARK_EVENT, handleExternalSpark)
    return () => globalThis.removeEventListener(SPARK_EVENT, handleExternalSpark)
  }, [emit])

  useEffect(() => () => {
    if (animationRef.current) {
      cancelAnimationFrame(animationRef.current)
      animationRef.current = 0
    }
  }, [])

  const handleClick = event => {
    if (event.detail === 0 || !(event.target instanceof Element) || event.target.closest('[data-spark="off"]')) return
    emit(event.clientX, event.clientY)
  }

  return (
    <div className="spark-root" onClickCapture={handleClick}>
      <canvas ref={canvasRef} className="spark-canvas" style={{ display: 'none' }} width={1} height={1} aria-hidden="true" />
      {children}
    </div>
  )
}
