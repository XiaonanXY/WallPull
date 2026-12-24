import { useCallback, useEffect, useRef, useState } from 'react'
import { clamp } from '../appConfig.js'

/**
 * Shared zoom & pointer-pan controller with double-click open bleed guard and direct DOM pan updates.
 */
export default function usePanZoom({
  enabled = true,
  minZoom = 1,
  maxZoom = 5,
  wheelMode = 'additive',
  wheelStep = 0.22,
  doubleClickZoom = 2,
  resetKey = null,
} = {}) {
  const [zoom, setZoomState] = useState(1)
  const [pan, setPan] = useState({ x: 0, y: 0 })
  const stageRef = useRef(null)
  const panTargetRef = useRef(null)
  const zoomRef = useRef(1)
  const panRef = useRef({ x: 0, y: 0 })
  const dragRef = useRef(null)
  const stageDownCountRef = useRef(0)

  zoomRef.current = zoom
  panRef.current = pan

  const clampPan = useCallback((rawX, rawY, z = zoomRef.current) => {
    if (z <= 1) return { x: 0, y: 0 }
    const el = stageRef.current
    const w = el?.clientWidth || 0
    const h = el?.clientHeight || 0
    if (w <= 0 || h <= 0) return { x: rawX, y: rawY }
    const maxX = Math.max(0, (w * (z - 1)) / 2)
    const maxY = Math.max(0, (h * (z - 1)) / 2)
    return { x: clamp(rawX, -maxX, maxX), y: clamp(rawY, -maxY, maxY) }
  }, [])

  const applyTransform = useCallback((nextPan, z) => {
    if (!panTargetRef.current) return
    panTargetRef.current.style.transform =
      z <= 1 ? '' : `translate3d(${nextPan.x}px, ${nextPan.y}px, 0) scale(${z})`
  }, [])

  const setZoom = useCallback(
    (nextRaw, anchor = null) => {
      const prev = zoomRef.current
      const next = clamp(Number(nextRaw) || 1, minZoom, maxZoom)
      zoomRef.current = next
      setZoomState(next)
      if (next <= 1) {
        const zero = { x: 0, y: 0 }
        panRef.current = zero
        applyTransform(zero, 1)
        setPan(zero)
        return
      }
      let nextX = panRef.current.x
      let nextY = panRef.current.y
      if (anchor && stageRef.current && prev > 0) {
        const rect = stageRef.current.getBoundingClientRect()
        if (rect.width > 0 && rect.height > 0) {
          const cx = anchor.clientX - (rect.left + rect.width / 2)
          const cy = anchor.clientY - (rect.top + rect.height / 2)
          const ratio = next / prev
          nextX = cx - (cx - nextX) * ratio
          nextY = cy - (cy - nextY) * ratio
        }
      }
      const bounded = clampPan(nextX, nextY, next)
      panRef.current = bounded
      applyTransform(bounded, next)
      setPan(bounded)
    },
    [applyTransform, clampPan, maxZoom, minZoom],
  )

  const reset = useCallback(() => {
    zoomRef.current = 1
    panRef.current = { x: 0, y: 0 }
    dragRef.current = null
    stageDownCountRef.current = 0
    if (panTargetRef.current) panTargetRef.current.style.transform = ''
    setZoomState(1)
    setPan({ x: 0, y: 0 })
  }, [])

  useEffect(() => {
    if (!enabled) stageDownCountRef.current = 0
  }, [enabled])

  useEffect(() => {
    reset()
  }, [reset, resetKey])

  useEffect(() => {
    const el = stageRef.current
    if (!enabled || !el) return undefined
    const onWheel = event => {
      if ((event.buttons & 2) !== 0) return
      event.preventDefault()
      const cur = zoomRef.current
      const raw =
        wheelMode === 'multiplicative'
          ? cur * (event.deltaY < 0 ? 1.15 : 0.87)
          : cur + (event.deltaY < 0 ? wheelStep : -wheelStep)
      setZoom(Number(raw.toFixed(2)), { clientX: event.clientX, clientY: event.clientY })
    }
    el.addEventListener('wheel', onWheel, { passive: false })
    return () => el.removeEventListener('wheel', onWheel)
  }, [enabled, resetKey, setZoom, wheelMode, wheelStep])

  const onPointerDown = useCallback(
    event => {
      if (!enabled || event.button !== 0) return
      if (
        event.target instanceof Element &&
        event.target.closest('button, [role="slider"], input, select, a, .wp-ruler-root')
      ) {
        return
      }
      stageDownCountRef.current += 1
      if (zoomRef.current <= 1) return
      event.preventDefault()
      try {
        event.currentTarget.setPointerCapture(event.pointerId)
      } catch {
        // ignore synthetic capture failure
      }
      dragRef.current = {
        pointerId: event.pointerId,
        originX: event.clientX - panRef.current.x,
        originY: event.clientY - panRef.current.y,
        curX: panRef.current.x,
        curY: panRef.current.y,
        moved: false,
      }
    },
    [enabled],
  )

  const onPointerMove = useCallback(
    event => {
      const drag = dragRef.current
      if (!drag || drag.pointerId !== event.pointerId) return
      const bounded = clampPan(event.clientX - drag.originX, event.clientY - drag.originY, zoomRef.current)
      drag.curX = bounded.x
      drag.curY = bounded.y
      drag.moved = true
      applyTransform(bounded, zoomRef.current)
    },
    [applyTransform, clampPan],
  )

  const onPointerEnd = useCallback(event => {
    const drag = dragRef.current
    if (!drag) return
    if (event?.pointerId !== undefined && event.pointerId !== drag.pointerId) return
    if (event?.currentTarget?.hasPointerCapture?.(drag.pointerId)) {
      try {
        event.currentTarget.releasePointerCapture(drag.pointerId)
      } catch {
        // ignore
      }
    }
    dragRef.current = null
    if (drag.moved) {
      const next = { x: drag.curX, y: drag.curY }
      panRef.current = next
      setPan(next)
    }
  }, [])

  const onDoubleClick = useCallback(
    event => {
      if (!enabled || stageDownCountRef.current < 2) return
      if (
        event?.target instanceof Element &&
        event.target.closest('button, [role="slider"], input, select, a, .wp-ruler-root')
      ) {
        return
      }
      if (zoomRef.current > 1) reset()
      else setZoom(doubleClickZoom)
    },
    [doubleClickZoom, enabled, reset, setZoom],
  )

  const panHandlers = {
    onPointerDown,
    onPointerMove,
    onPointerUp: onPointerEnd,
    onPointerCancel: onPointerEnd,
    onLostPointerCapture: onPointerEnd,
    onDoubleClick,
  }

  return { zoom, pan, setZoom, reset, stageRef, panTargetRef, panHandlers }
}
