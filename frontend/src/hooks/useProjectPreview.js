import { useCallback, useMemo, useRef, useState } from 'react'
import { clearSceneFrameCache, evictSceneFrameCache } from '../utils/sceneFrameCache.js'

export default function useProjectPreview(sendNativeMessage) {
  const sceneListeners = useRef(new Map())
  const staticScenes = useRef(new Set())
  const [revision, setRevision] = useState(0)
  const [revisionById, setRevisionById] = useState(() => new Map())

  const reset = useCallback(() => {
    staticScenes.current.clear()
    sceneListeners.current.clear()
    clearSceneFrameCache()
    setRevisionById(new Map())
    setRevision(value => value + 1)
  }, [])

  const invalidate = useCallback(ids => {
    if (ids.length === 0) return
    const affected = new Set(ids)
    evictSceneFrameCache(affected)
    for (const id of affected) staticScenes.current.delete(id)
    for (const [lease, listener] of sceneListeners.current) {
      if (affected.has(listener.id)) sceneListeners.current.delete(lease)
    }
    setRevisionById(previous => {
      const next = new Map(previous)
      for (const id of affected) next.set(id, (next.get(id) || 0) + 1)
      return next
    })
  }, [])

  const liveScene = useMemo(() => ({
    revision,
    open(payload, onResult) {
      const { id, lease } = payload
      if (staticScenes.current.has(id)) {
        onResult({ id, lease, status: 'static' })
        return false
      }
      sceneListeners.current.set(lease, { id, onResult })
      if (sendNativeMessage('wallpapers.scene-live.open.request', payload)) return true
      sceneListeners.current.delete(lease)
      onResult({ id, lease, status: 'error' })
      return false
    },
    resize(payload) {
      sendNativeMessage('wallpapers.scene-live.resize.request', payload)
    },
    pointer(payload) {
      sendNativeMessage('wallpapers.scene-live.pointer.request', payload)
    },
    close(lease) {
      sceneListeners.current.delete(lease)
      sendNativeMessage('wallpapers.scene-live.close.request', { lease })
    },
  }), [revision, sendNativeMessage])

  const handleMessage = useCallback(({ type, payload }) => {
    if (type === 'wallpapers.scene-live.invalidate') {
      const ids = Array.isArray(payload?.ids) ? payload.ids.filter(Boolean) : []
      if (ids.length > 0) invalidate(ids)
      return true
    }
    if (type !== 'wallpapers.scene-live.result') return false
    const entry = sceneListeners.current.get(payload?.lease)
    if (entry && entry.id === payload.id) {
      if (payload.status === 'static') staticScenes.current.add(payload.id)
      entry.onResult(payload)
    }
    return true
  }, [invalidate])

  return useMemo(
    () => ({ reset, invalidate, handleMessage, liveScene, revisionById }),
    [handleMessage, invalidate, liveScene, reset, revisionById],
  )
}
