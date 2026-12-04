import { useSyncExternalStore } from 'react'

/** Isolated external store + single shared HTMLAudioElement for background BGM. */
let state = null, audioEl = null, pendingAutoPlay = false, detailAutoAudioId = null
const listeners = new Set()

const update = updater => {
  const next = typeof updater === 'function' ? updater(state) : updater
  if (Object.is(next, state)) return
  state = next
  listeners.forEach(fn => fn())
}

function ensureAudioElement() {
  if (audioEl || typeof Audio === 'undefined') return audioEl
  const el = new Audio()
  el.preload = 'metadata'
  el.addEventListener('canplay', () => { if (pendingAutoPlay) { pendingAutoPlay = false; el.play()?.catch(() => {}) } })
  el.addEventListener('loadedmetadata', () => update(p => (p ? { ...p, duration: Number.isFinite(el.duration) ? el.duration : 0 } : null)))
  el.addEventListener('timeupdate', () => update(p => (p ? { ...p, currentTime: Number.isFinite(el.currentTime) ? el.currentTime : 0, duration: Number.isFinite(el.duration) ? el.duration : p.duration } : null)))
  el.addEventListener('play', () => update(p => (p ? { ...p, playing: true } : null)))
  el.addEventListener('pause', () => update(p => (p ? { ...p, playing: false } : null)))
  el.addEventListener('ended', () => stepGlobalAudioTrack(1))
  return (audioEl = el)
}

export function playGlobalAudioTrack(targetItem, idx = 0) {
  const tracks = targetItem?.audioTracks
  if (!Array.isArray(tracks) || !tracks.length) return
  const safeIdx = ((idx % tracks.length) + tracks.length) % tracks.length
  const track = tracks[safeIdx], el = track?.url && ensureAudioElement()
  if (!el) return
  if (state?.track?.url === track.url) {
    pendingAutoPlay = false
    el.play()?.catch(() => {})
    update(p => (p ? { ...p, item: targetItem, trackIndex: safeIdx, track, playing: true } : { item: targetItem, trackIndex: safeIdx, track, playing: true, currentTime: 0, duration: 0 }))
    return
  }
  pendingAutoPlay = true
  el.src = track.url
  el.load()
  update({ item: targetItem, trackIndex: safeIdx, track, playing: true, currentTime: 0, duration: 0 })
}

export function toggleGlobalAudio() {
  const el = ensureAudioElement()
  if (!el || !state?.track?.url) return
  if (el.paused && !pendingAutoPlay) el.play()?.then(() => update(p => (p ? { ...p, playing: true } : null))).catch(() => {})
  else { pendingAutoPlay = false; el.pause(); update(p => (p ? { ...p, playing: false } : null)) }
}

export function pauseGlobalAudio() {
  pendingAutoPlay = false
  if (audioEl && !audioEl.paused) { audioEl.pause(); update(p => (p ? { ...p, playing: false } : null)) }
  else if (state?.playing) update(p => (p ? { ...p, playing: false } : null))
}

export function seekGlobalAudio(sec) {
  if (!audioEl || !Number.isFinite(sec)) return
  const clamped = Math.max(0, sec)
  audioEl.currentTime = clamped
  update(p => (p ? { ...p, currentTime: clamped } : null))
}

export function stepGlobalAudioTrack(delta) {
  const item = state?.item, tracks = item?.audioTracks
  if (!Array.isArray(tracks) || !tracks.length) return
  const step = delta >= 0 ? 1 : -1
  for (let o = 1; o <= tracks.length; o += 1) {
    const idx = (((state.trackIndex + step * o) % tracks.length) + tracks.length) % tracks.length
    if (tracks[idx]?.url && tracks[idx].url !== item.mediaUrl) { playGlobalAudioTrack(item, idx); return }
  }
}

export function closeGlobalAudio() {
  if (audioEl) { audioEl.pause(); audioEl.currentTime = 0; audioEl.removeAttribute('src'); audioEl.load() }
  pendingAutoPlay = false
  detailAutoAudioId = null
  update(null)
}

export function syncDetailAutoAudio(detailItem) {
  if (!detailItem) {
    if (detailAutoAudioId && state?.item?.id === detailAutoAudioId) closeGlobalAudio()
    detailAutoAudioId = null
    return
  }
  if (detailItem.type === 'video') { detailAutoAudioId = null; pauseGlobalAudio(); return }
  const isLive2dScene = Boolean(detailItem.originalType === 'scene' && detailItem.canRunOriginal)
  const tracks = Array.isArray(detailItem.audioTracks) ? detailItem.audioTracks : []
  const firstIdx = tracks.findIndex(t => t?.url && t.url !== detailItem.mediaUrl)
  if (isLive2dScene && firstIdx >= 0) {
    if (detailAutoAudioId !== detailItem.id) { detailAutoAudioId = detailItem.id; playGlobalAudioTrack(detailItem, firstIdx) }
  } else if (detailAutoAudioId && state?.item?.id === detailAutoAudioId) closeGlobalAudio()
  else detailAutoAudioId = null
}

export function useGlobalAudio() {
  return useSyncExternalStore(fn => { listeners.add(fn); return () => listeners.delete(fn) }, () => state)
}
