import { useCallback, useEffect, useRef, useState } from 'react'
import { clamp } from '../appConfig.js'

/**
 * Shared zoom & pointer-pan controller for WallpaperDetailDialog & SceneLayerStudioDialog.
 * Computes zoom/pan updates cleanly outside React state updaters and mutates DOM transform
 * directly during drag for zero per-frame React re-renders.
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

  zoomRef.current = zoom
  panRef.current = pan

  const setZoom = useCallback(
    nextRaw => {
      const next = clamp(Number(nextRaw) || 1, minZoom, maxZoom)
      zoomRef.current = next
      setZoomState(next)
      if (next <= 1) {
        panRef.current = { x: 0, y: 0 }
        setPan({ x: 0, y: 0 })
      }
    },
    [maxZoom, minZoom],
  )

  const reset = useCallback(() => {
    zoomRef.current = 1
    panRef.current = { x: 0, y: 0 }
    dragRef.current = null
    setZoomState(1)
    setPan({ x: 0, y: 0 })
  }, [])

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
      setZoom(Number(raw.toFixed(2)))
    }
    el.addEventListener('wheel', onWheel, { passive: false })
    return () => el.removeEventListener('wheel', onWheel)
  }, [enabled, resetKey, setZoom, wheelMode, wheelStep])

  const onPointerDown = useCallback(
    event => {
      if (!enabled || zoomRef.current <= 1 || event.button !== 0) return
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

  const onPointerMove = useCallback(event => {
    const drag = dragRef.current
    if (!drag || drag.pointerId !== event.pointerId) return
    const nextX = event.clientX - drag.originX
    const nextY = event.clientY - drag.originY
    drag.curX = nextX
    drag.curY = nextY
    drag.moved = true
    if (panTargetRef.current) {
      panTargetRef.current.style.transform = `translate3d(${nextX}px, ${nextY}px, 0) scale(${zoomRef.current})`
    }
  }, [])

  const onPointerEnd = useCallback(event => {
    const drag = dragRef.current
    if (!drag) return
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

  const onDoubleClick = useCallback(() => {
    if (!enabled) return
    if (zoomRef.current > 1) reset()
    else setZoom(doubleClickZoom)
  }, [doubleClickZoom, enabled, reset, setZoom])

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
