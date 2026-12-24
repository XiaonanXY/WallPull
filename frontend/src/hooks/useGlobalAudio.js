import { useSyncExternalStore } from 'react'

/** Isolated external store + single shared HTMLAudioElement for background BGM. */
let state = null
let audioEl = null
let pendingAutoPlay = false
let detailAutoAudioId = null
let playGen = 0
let timeState = { currentTime: 0, duration: 0 }
const listeners = new Set()
const timeListeners = new Set()

const update = updater => {
  const next = typeof updater === 'function' ? updater(state) : updater
  if (Object.is(next, state)) return
  state = next
  listeners.forEach(fn => fn())
}

const updateTime = (currentTime, duration) => {
  const nextCur = Number.isFinite(currentTime) ? currentTime : 0
  const nextDur = Number.isFinite(duration) ? duration : timeState.duration
  if (timeState.currentTime === nextCur && timeState.duration === nextDur) return
  timeState = { currentTime: nextCur, duration: nextDur }
  timeListeners.forEach(fn => fn())
}

function ensureAudioElement() {
  if (audioEl || typeof Audio === 'undefined') return audioEl
  const el = new Audio()
  el.preload = 'metadata'
  el.addEventListener('canplay', () => {
    if (!pendingAutoPlay) return
    pendingAutoPlay = false
    const gen = playGen
    el.play()?.catch(() => { if (gen === playGen) update(p => (p ? { ...p, playing: false } : null)) })
  })
  el.addEventListener('loadedmetadata', () => {
    const dur = Number.isFinite(el.duration) ? el.duration : 0
    updateTime(el.currentTime, dur)
    update(p => (p && p.duration !== dur ? { ...p, duration: dur } : p))
  })
  el.addEventListener('timeupdate', () => {
    const dur = Number.isFinite(el.duration) ? el.duration : timeState.duration
    updateTime(el.currentTime, dur)
  })
  el.addEventListener('play', () => update(p => (p && !p.playing ? { ...p, playing: true } : p)))
  el.addEventListener('pause', () => update(p => (p && p.playing ? { ...p, playing: false } : p)))
  el.addEventListener('error', () => { pendingAutoPlay = false; update(p => (p && p.playing ? { ...p, playing: false } : p)) })
  el.addEventListener('ended', () => stepGlobalAudioTrack(1))
  return (audioEl = el)
}

export function playGlobalAudioTrack(targetItem, idx = 0) {
  const tracks = targetItem?.audioTracks
  if (!Array.isArray(tracks) || !tracks.length) return
  const safeIdx = ((idx % tracks.length) + tracks.length) % tracks.length
  const track = tracks[safeIdx]
  const el = track?.url && ensureAudioElement()
  if (!el) return
  const gen = ++playGen
  if (state?.track?.url === track.url) {
    pendingAutoPlay = false
    el.play()?.catch(() => { if (gen === playGen) update(p => (p ? { ...p, playing: false } : null)) })
    update(p => (p ? { ...p, item: targetItem, trackIndex: safeIdx, track, playing: true } : { item: targetItem, trackIndex: safeIdx, track, playing: true, duration: timeState.duration }))
    return
  }
  pendingAutoPlay = true
  el.src = track.url
  el.load()
  updateTime(0, 0)
  update({ item: targetItem, trackIndex: safeIdx, track, playing: true, duration: 0 })
}

export function toggleGlobalAudio() {
  const el = ensureAudioElement()
  if (!el || !state?.track?.url) return
  if (el.paused && !pendingAutoPlay) {
    const gen = ++playGen
    el.play()
      ?.then(() => { if (gen === playGen) update(p => (p ? { ...p, playing: true } : null)) })
      .catch(() => { if (gen === playGen) update(p => (p ? { ...p, playing: false } : null)) })
  } else {
    playGen += 1
    pendingAutoPlay = false
    el.pause()
    update(p => (p ? { ...p, playing: false } : null))
  }
}

export function pauseGlobalAudio() {
  playGen += 1
  pendingAutoPlay = false
  if (audioEl && !audioEl.paused) {
    audioEl.pause()
    update(p => (p ? { ...p, playing: false } : null))
  } else if (state?.playing) {
    update(p => (p ? { ...p, playing: false } : null))
  }
}

export function seekGlobalAudio(sec) {
  if (!audioEl || !Number.isFinite(sec)) return
  const clamped = Math.max(0, sec)
  audioEl.currentTime = clamped
  updateTime(clamped, timeState.duration)
}

export function stepGlobalAudioTrack(delta) {
  const item = state?.item
  const tracks = item?.audioTracks
  if (!Array.isArray(tracks) || !tracks.length) return
  const step = delta >= 0 ? 1 : -1
  for (let o = 1; o <= tracks.length; o += 1) {
    const idx = (((state.trackIndex + step * o) % tracks.length) + tracks.length) % tracks.length
    if (tracks[idx]?.url && tracks[idx].url !== item.mediaUrl) {
      playGlobalAudioTrack(item, idx)
      return
    }
  }
}

export function closeGlobalAudio() {
  playGen += 1
  if (audioEl) {
    audioEl.pause()
    audioEl.currentTime = 0
    audioEl.removeAttribute('src')
    audioEl.load()
  }
  pendingAutoPlay = false
  detailAutoAudioId = null
  updateTime(0, 0)
  update(null)
}

export function syncDetailAutoAudio(detailItem) {
  if (!detailItem) {
    if (detailAutoAudioId && state?.item?.id === detailAutoAudioId) closeGlobalAudio()
    detailAutoAudioId = null
    return
  }
  if (detailItem.type === 'video') {
    if (detailAutoAudioId && state?.item?.id === detailAutoAudioId) closeGlobalAudio()
    else pauseGlobalAudio()
    detailAutoAudioId = null
    return
  }
  const isLive2dScene = Boolean(detailItem.originalType === 'scene' && detailItem.canRunOriginal)
  const tracks = Array.isArray(detailItem.audioTracks) ? detailItem.audioTracks : []
  const firstIdx = tracks.findIndex(t => t?.url && t.url !== detailItem.mediaUrl)
  if (isLive2dScene && firstIdx >= 0) {
    if (detailAutoAudioId !== detailItem.id) {
      detailAutoAudioId = detailItem.id
      playGlobalAudioTrack(detailItem, firstIdx)
    }
  } else if (detailAutoAudioId && state?.item?.id === detailAutoAudioId) {
    closeGlobalAudio()
  } else {
    detailAutoAudioId = null
  }
}

export function useGlobalAudioMeta() {
  return useSyncExternalStore(fn => { listeners.add(fn); return () => listeners.delete(fn) }, () => state)
}

export function useGlobalAudioTime() {
  return useSyncExternalStore(fn => { timeListeners.add(fn); return () => timeListeners.delete(fn) }, () => timeState)
}

export function useGlobalAudio() {
  const meta = useGlobalAudioMeta()
  const time = useGlobalAudioTime()
  return meta ? { ...meta, currentTime: time.currentTime, duration: time.duration || meta.duration || 0 } : null
}
