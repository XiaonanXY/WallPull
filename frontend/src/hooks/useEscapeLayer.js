import { useEffect, useRef } from 'react'

/**
 * Centralized LIFO + priority Escape overlay stack so Escape closes ONLY the topmost active layer.
 */
const layers = new Map()
let nextOrder = 1
let listenerAttached = false

function handleGlobalEscape(event) {
  if (event.key !== 'Escape' || layers.size === 0) return
  let top = null
  for (const entry of layers.values()) {
    if (
      !top ||
      entry.priority > top.priority ||
      (entry.priority === top.priority && entry.order > top.order)
    ) {
      top = entry
    }
  }
  if (!top) return
  event.preventDefault()
  event.stopPropagation()
  event.stopImmediatePropagation?.()
  top.onClose?.()
}

function syncListener() {
  if (typeof globalThis === 'undefined' || !globalThis.addEventListener) return
  if (layers.size > 0 && !listenerAttached) {
    globalThis.addEventListener('keydown', handleGlobalEscape, true)
    listenerAttached = true
  } else if (layers.size === 0 && listenerAttached) {
    globalThis.removeEventListener('keydown', handleGlobalEscape, true)
    listenerAttached = false
  }
}

function registerEscapeLayer(priority, onClose) {
  const id = Symbol('escape-layer')
  const entry = { priority, order: nextOrder++, onClose }
  layers.set(id, entry)
  syncListener()
  return () => {
    layers.delete(id)
    syncListener()
  }
}

export function hasHigherOverlayLayer(priority) {
  for (const entry of layers.values()) {
    if (entry.priority > priority) return true
  }
  return false
}

export default function useEscapeLayer(active, priority, onClose) {
  const onCloseRef = useRef(onClose)
  onCloseRef.current = onClose

  useEffect(() => {
    if (!active) return undefined
    return registerEscapeLayer(priority, () => onCloseRef.current?.())
  }, [active, priority])
}
