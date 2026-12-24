import { useSyncExternalStore } from 'react'

function createStore(initialValue) {
  let state = initialValue
  const listeners = new Set()
  return {
    get: () => state,
    set: next => {
      const resolved = typeof next === 'function' ? next(state) : next
      if (Object.is(resolved, state)) return
      state = resolved
      listeners.forEach(fn => fn())
    },
    subscribe: fn => { listeners.add(fn); return () => listeners.delete(fn) },
  }
}

const toastsStore = createStore([])
const localsendProgressStore = createStore(null)
const toolboxTaskStore = createStore({ busy: false, progress: null, cancelling: false })
const completedTaskStore = createStore(null)
const scanProgressStore = createStore(null)
const libraryStatusStore = createStore('正在连接本机壁纸库…')
const colorIndexStore = createStore({ running: false, indexed: 0, total: 0 })
const cloudUpdateStore = createStore({ open: false, info: null, downloading: false, progress: null, error: '' })
const upscalerDownloadStore = createStore(null)
const ffmpegDownloadStore = createStore({ downloading: false, progress: null, error: '' })

const toastTimers = new Map()
let toastHovered = false
let nextToastId = 1

function scheduleToastDismiss(id, delayMs) {
  const existing = toastTimers.get(id)
  if (existing) globalThis.clearTimeout(existing)
  toastTimers.set(id, globalThis.setTimeout(() => {
    toastTimers.delete(id)
    if (toastHovered) { scheduleToastDismiss(id, 1200); return }
    toastsStore.set(prev => prev.filter(t => t.id !== id))
  }, delayMs))
}

export function showToast(message, options = {}) {
  if (!message) return
  const status = options.status || 'done'
  const id = nextToastId++
  const persistent = Boolean(options.persistent)
  toastsStore.set(prev => {
    if (prev.length >= 4) {
      for (const evicted of prev.slice(0, prev.length - 3)) {
        const timer = toastTimers.get(evicted.id)
        if (timer) { globalThis.clearTimeout(timer); toastTimers.delete(evicted.id) }
      }
    }
    return [...prev.slice(-3), {
      id,
      message,
      status,
      persistent,
      destination: options.destination || null,
      actionLabel: options.actionLabel || null,
      actionUrl: options.actionUrl || null,
      actionKind: options.actionKind || null,
    }]
  })
  if (!persistent && status !== 'running' && status !== 'error') {
    scheduleToastDismiss(id, options.destination || options.actionUrl || options.actionKind ? 7500 : 3200)
  }
}

export function dismissToast(id) {
  const timer = toastTimers.get(id)
  if (timer) { globalThis.clearTimeout(timer); toastTimers.delete(id) }
  toastsStore.set(prev => prev.filter(t => t.id !== id))
}

export function dismissToastsByActionKind(actionKind) {
  if (!actionKind) return
  const current = toastsStore.get()
  for (const t of current) {
    if (t.actionKind === actionKind) {
      const timer = toastTimers.get(t.id)
      if (timer) { globalThis.clearTimeout(timer); toastTimers.delete(t.id) }
    }
  }
  toastsStore.set(prev => prev.filter(t => t.actionKind !== actionKind))
}

export const setToastHovered = hovered => { toastHovered = Boolean(hovered) }
export const setLocalsendProgress = p => localsendProgressStore.set(p && typeof p === 'object' ? p : null)
export const setToolboxTask = p => toolboxTaskStore.set(prev => (typeof p === 'function' ? p(prev) : { ...prev, ...p }))
export const resetToolboxTask = () => toolboxTaskStore.set({ busy: false, progress: null, cancelling: false })
export const setCompletedTask = task => completedTaskStore.set(task && typeof task === 'object' ? task : null)
export const clearCompletedTask = (kind = null) => completedTaskStore.set(prev => (!prev || (kind && prev.kind !== kind) ? (kind ? prev : null) : null))
export const setScanProgress = p => scanProgressStore.set(p)
export const setLibraryStatus = s => libraryStatusStore.set(s)
export const setColorIndexProgress = next => colorIndexStore.set(prev => (prev.running === next.running && prev.indexed === next.indexed && prev.total === next.total ? prev : next))
export const getCloudUpdateState = () => cloudUpdateStore.get()
export const setCloudUpdateState = next => cloudUpdateStore.set(next)
export const setUpscalerDownloadProgress = next => upscalerDownloadStore.set(next && typeof next === 'object' ? next : null)
export const setFfmpegDownloadState = next => ffmpegDownloadStore.set(prev => (typeof next === 'function' ? next(prev) : { ...prev, ...next }))

export const useToasts = () => useSyncExternalStore(toastsStore.subscribe, toastsStore.get)
export const useLocalsendProgress = () => useSyncExternalStore(localsendProgressStore.subscribe, localsendProgressStore.get)
export const useToolboxTask = () => useSyncExternalStore(toolboxTaskStore.subscribe, toolboxTaskStore.get)
export const useCompletedTask = () => useSyncExternalStore(completedTaskStore.subscribe, completedTaskStore.get)
export const useScanProgress = () => useSyncExternalStore(scanProgressStore.subscribe, scanProgressStore.get)
export const useLibraryStatus = () => useSyncExternalStore(libraryStatusStore.subscribe, libraryStatusStore.get)
export const useColorIndexProgress = () => useSyncExternalStore(colorIndexStore.subscribe, colorIndexStore.get)
export const useCloudUpdateState = () => useSyncExternalStore(cloudUpdateStore.subscribe, cloudUpdateStore.get)
export const useCloudUpdateOpen = () => useSyncExternalStore(cloudUpdateStore.subscribe, () => cloudUpdateStore.get().open)
export const useUpscalerDownloadProgress = () => useSyncExternalStore(upscalerDownloadStore.subscribe, upscalerDownloadStore.get)
export const useFfmpegDownloadState = () => useSyncExternalStore(ffmpegDownloadStore.subscribe, ffmpegDownloadStore.get)
