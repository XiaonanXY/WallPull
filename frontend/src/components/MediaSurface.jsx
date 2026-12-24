import { useCallback, useEffect, useLayoutEffect, useRef, useState } from 'react'
import { useIsPresent } from 'motion/react'
import { Camera, Pause, Play, SpeakerHigh, SpeakerLow, SpeakerSlash } from '@phosphor-icons/react'
import useVideoPlaybackBudget from '../hooks/useVideoPlaybackBudget.js'
import SceneLiveSurface from './SceneLiveSurface.jsx'
import { clamp, corsMode, formatClock, parseResolutionRatio } from '../appConfig.js'
import {
  getSavedVideoTime,
  isImageDecodedWarm,
  isLegacySquarePreviewUrl,
  isMediaRevealed,
  markMediaRevealed,
  saveVideoTime,
} from '../utils/mediaRevealState.js'
import {
  acquireDetailVideo,
  acquireGalleryVideo,
  releaseDetailVideo,
  releaseGalleryVideo,
} from '../utils/videoElementPool.js'

const SPEED_OPTIONS = [1, 1.5, 2, 0.5]
const PLAY_BASE_MS = 16
const PLAY_STAGGER_MS = 14
let nextGalleryVideoPlayAt = 0

function scheduleGalleryVideoPlayDelay() {
  const now = performance.now()
  if (nextGalleryVideoPlayAt < now || nextGalleryVideoPlayAt > now + 600) nextGalleryVideoPlayAt = now
  const target = Math.max(now + PLAY_BASE_MS, nextGalleryVideoPlayAt)
  nextGalleryVideoPlayAt = target + PLAY_STAGGER_MS
  return { delayMs: Math.max(0, Math.round(target - now)), scheduledEnd: nextGalleryVideoPlayAt }
}

function cancelGalleryVideoPlaySchedule(scheduledEnd) {
  const now = performance.now()
  if (nextGalleryVideoPlayAt <= now) { nextGalleryVideoPlayAt = 0; return }
  nextGalleryVideoPlayAt =
    scheduledEnd && nextGalleryVideoPlayAt === scheduledEnd
      ? Math.max(now, nextGalleryVideoPlayAt - PLAY_STAGGER_MS)
      : Math.min(nextGalleryVideoPlayAt, now + PLAY_BASE_MS)
}

function makeDragSliderHandlers(active, setActive, onPoint, bumpHud) {
  return {
    onPointerDown: e => {
      if (e.button !== 0) return
      e.stopPropagation(); e.preventDefault()
      setActive(true); bumpHud()
      try { e.currentTarget.setPointerCapture(e.pointerId) } catch { /* ignore */ }
      onPoint(e)
    },
    onPointerMove: e => { if (active) { bumpHud(); onPoint(e) } },
    onPointerUp: e => {
      if (!active) return
      onPoint(e); setActive(false); bumpHud()
      try { e.currentTarget.releasePointerCapture(e.pointerId) } catch { /* ignore */ }
    },
    onPointerCancel: () => setActive(false),
    onLostPointerCapture: () => setActive(false),
  }
}

export default function MediaSurface({
  item,
  priority = 0,
  className = '',
  fit = 'cover',
  interactive = false,
  defaultMuted = false,
  paused = false,
  resumeSavedTime = true,
  overrideImageSrc = '',
  livePreviewEnabled = false,
  ffmpegAvailable = false,
  liveOpenDelayMs = 0,
  liveRevision = 0,
  liveScene = null,
  onLiveSceneState = null,
  videoElementRef = null,
  onIntrinsicSize = null,
  onCaptureFrame = null,
  targetSize = null,
}) {
  const surfaceRootRef = useRef(null)
  const poolHostRef = useRef(null)
  const detailHostRef = useRef(null)
  const poolEntryRef = useRef(null)
  const videoRef = useRef(null)
  const imgRef = useRef(null)
  const scrubberRef = useRef(null)
  const scrubberWrapRef = useRef(null)
  const fillBarRef = useRef(null)
  const thumbDotRef = useRef(null)
  const clockCurRef = useRef(null)
  const curTimeRef = useRef(0)
  const lastSecRef = useRef(0)
  const volGroupRef = useRef(null)
  const volTrackRef = useRef(null)
  const lastNonZeroVolRef = useRef(1)
  const hideHudTimerRef = useRef(null)
  const restoredRef = useRef(false)
  const onIntrinsicSizeRef = useRef(onIntrinsicSize)
  onIntrinsicSizeRef.current = onIntrinsicSize

  const [_liveStatus, setLiveStatus] = useState('idle')
  const [imgFallbackActive, setImgFallbackActive] = useState(false)
  const isPresent = useIsPresent()
  const validPreviewUrl = item.previewUrl && !isLegacySquarePreviewUrl(item.previewUrl) ? item.previewUrl : ''
  const validCardPreviewUrl = item.cardPreviewUrl && !isLegacySquarePreviewUrl(item.cardPreviewUrl) ? item.cardPreviewUrl : ''
  const validPreviewVideoUrl = item.previewVideoUrl && !isLegacySquarePreviewUrl(item.previewVideoUrl) ? item.previewVideoUrl : ''
  const isSceneCard = !interactive && item.originalType === 'scene' && item.canRunOriginal && item.type !== 'video'
  const sceneClipUrl = isSceneCard ? (item.sceneCardClipUrl || '') : ''
  const isSceneCardClip = Boolean(sceneClipUrl && livePreviewEnabled)
  const isVideoRender = item.type === 'video' || isSceneCardClip
  const liveEligible = Boolean(
    livePreviewEnabled && liveScene && item.originalType === 'scene' && item.canRunOriginal && item.type !== 'video'
    && (interactive || (!sceneClipUrl && !ffmpegAvailable))
  )
  // Never fall back to raw unpacked scene.pkg sprite atlases/displacement textures when live GL is off;
  // always show the composed cover (-v4.jpg poster or Workshop preview.jpg) for 2D scene wallpapers.
  const isSceneItem = item.originalType === 'scene' && item.type !== 'video'
  const hasMatchedLivePoster = Boolean(validPreviewUrl && /-v[234]\.jpg(?:[?#]|$)/i.test(validPreviewUrl))
  const preferPreviewInDetail = Boolean(isSceneItem && validPreviewUrl && (!liveEligible || hasMatchedLivePoster))
  const primaryImageSrc = overrideImageSrc || (interactive ? (preferPreviewInDetail ? validPreviewUrl : item.mediaUrl || validPreviewUrl) : validCardPreviewUrl || validPreviewUrl || item.mediaUrl)
  const imageSrc = imgFallbackActive && item.mediaUrl && primaryImageSrc !== item.mediaUrl ? item.mediaUrl : primaryImageSrc
  const videoSrc = interactive ? item.mediaUrl : (isSceneCardClip ? sceneClipUrl : (validPreviewVideoUrl || item.mediaUrl))
  const revealKey = `${item.id}:${isVideoRender ? videoSrc : imageSrc}`
  const [ready, setReady] = useState(() => interactive || isMediaRevealed(revealKey))
  const [videoFrameReady, setVideoFrameReady] = useState(false)
  const [fullLoaded, setFullLoaded] = useState(() => isMediaRevealed(revealKey) || isImageDecodedWarm(imageSrc))
  const needsOffThreadDecode = Boolean(
    interactive && item.type !== 'video' && imageSrc && validPreviewUrl && imageSrc !== validPreviewUrl && !isMediaRevealed(revealKey) && !isImageDecodedWarm(imageSrc),
  )
  const [decodedSrc, setDecodedSrc] = useState('')
  const displayImageSrc = needsOffThreadDecode && decodedSrc !== imageSrc ? validPreviewUrl : imageSrc

  useEffect(() => {
    if (!needsOffThreadDecode || decodedSrc === imageSrc) return undefined
    let cancelled = false
    const pre = new Image()
    const cm = corsMode(imageSrc)
    if (cm) pre.crossOrigin = cm
    pre.decoding = 'async'
    const commit = () => { if (!cancelled) setDecodedSrc(imageSrc) }
    pre.onload = commit
    pre.onerror = commit
    pre.src = imageSrc
    if (typeof pre.decode === 'function') pre.decode().then(commit, commit)
    return () => { cancelled = true }
  }, [decodedSrc, imageSrc, needsOffThreadDecode])

  useEffect(() => { setLiveStatus('idle'); setImgFallbackActive(false) }, [item.id, validPreviewUrl])

  const handleLiveSceneStateInternal = useCallback(
    state => { if (state?.status) setLiveStatus(state.status); onLiveSceneState?.(state) },
    [onLiveSceneState],
  )

  const [isPlaying, setIsPlaying] = useState(!paused)
  const [currentTime, setCurrentTime] = useState(0)
  const [duration, setDuration] = useState(0)
  const durationRef = useRef(0)
  durationRef.current = duration

  const paintScrubberDom = useCallback((t, dur = durationRef.current) => {
    curTimeRef.current = t
    const pct = `${(dur > 0 ? clamp(t / dur, 0, 1) * 100 : 0).toFixed(2)}%`
    if (fillBarRef.current) fillBarRef.current.style.width = pct
    if (thumbDotRef.current) thumbDotRef.current.style.left = pct
    if (clockCurRef.current) clockCurRef.current.textContent = formatClock(t)
    if (scrubberWrapRef.current) scrubberWrapRef.current.setAttribute('aria-valuenow', String(Math.round(t)))
    const sec = Math.floor(t)
    if (sec !== lastSecRef.current) {
      lastSecRef.current = sec
      setCurrentTime(t)
    }
  }, [])
  const [isMuted, setIsMuted] = useState(() => !interactive || defaultMuted)
  const [volume, setVolume] = useState(1)
  const [playbackRate, setPlaybackRate] = useState(1)
  const [isScrubbing, setIsScrubbing] = useState(false)
  const [volHovered, setVolHovered] = useState(false)
  const [isDraggingVol, setIsDraggingVol] = useState(false)
  const [hudVisible, setHudVisible] = useState(true)
  const [hudPinned, setHudPinned] = useState(false)
  const sceneRatio = parseResolutionRatio(item.resolution) || 0

  const mayPlay = useVideoPlaybackBudget(
    surfaceRootRef,
    interactive ? 100 : priority,
    !paused && isPresent && (liveEligible || isVideoRender) ? item.id : '',
    liveEligible && !interactive,
  )

  const clearHideHudTimer = useCallback(() => {
    if (hideHudTimerRef.current) { globalThis.clearTimeout(hideHudTimerRef.current); hideHudTimerRef.current = null }
  }, [])

  const bumpHudVisibility = useCallback(() => {
    setHudVisible(true)
    clearHideHudTimer()
    if (interactive && item.type === 'video') hideHudTimerRef.current = globalThis.setTimeout(() => setHudVisible(false), 2400)
  }, [clearHideHudTimer, interactive, item.type])

  useEffect(() => () => clearHideHudTimer(), [clearHideHudTimer])

  useEffect(() => {
    if (!interactive || item.type !== 'video') return
    lastNonZeroVolRef.current = 1
    setIsMuted(Boolean(defaultMuted)); setVolume(1); setVolHovered(false); setIsDraggingVol(false)
    setPlaybackRate(1)
    const v = videoRef.current
    const dur = Number.isFinite(v?.duration) && v.duration > 0 ? v.duration : 0
    const cur = Number.isFinite(v?.currentTime) ? v.currentTime : 0
    curTimeRef.current = cur; lastSecRef.current = Math.floor(cur)
    setCurrentTime(cur); setDuration(dur); paintScrubberDom(cur, dur); setHudVisible(true)
    clearHideHudTimer()
    hideHudTimerRef.current = globalThis.setTimeout(() => setHudVisible(false), 2600)
  }, [clearHideHudTimer, defaultMuted, interactive, item.id, item.type, paintScrubberDom, videoSrc])

  const prevDisplaySrcRef = useRef(displayImageSrc)
  useEffect(() => {
    if (prevDisplaySrcRef.current === displayImageSrc) return
    prevDisplaySrcRef.current = displayImageSrc
    setFullLoaded(isMediaRevealed(revealKey) || isImageDecodedWarm(displayImageSrc))
  }, [displayImageSrc, revealKey])

  useEffect(() => {
    const img = imgRef.current
    if (img && img.complete && img.naturalWidth > 0) {
      if (img.naturalHeight > 0 && displayImageSrc === imageSrc) onIntrinsicSizeRef.current?.({ width: img.naturalWidth, height: img.naturalHeight })
      if (displayImageSrc === imageSrc) setFullLoaded(true)
      if (!ready) { if (displayImageSrc === imageSrc) markMediaRevealed(revealKey); setReady(true) }
    }
  }, [displayImageSrc, imageSrc, ready, revealKey])

  const markReady = () => { if (displayImageSrc === imageSrc) markMediaRevealed(revealKey); if (!ready) setReady(true) }
  const showPlaceholder = interactive && item.type !== 'video' && !fullLoaded && Boolean(validPreviewUrl) && validPreviewUrl !== displayImageSrc

  const tryRestoreSavedTime = useCallback(
    video => {
      if (!resumeSavedTime) { restoredRef.current = true; return true }
      const saved = getSavedVideoTime(item.id)
      if (saved <= 0.18) {
        if (video.readyState >= 1 && video.currentTime > 0.25) {
          try { video.currentTime = 0 } catch { return false }
        }
        const ok = !Number.isFinite(video.currentTime) || video.currentTime <= 0.45
        if (ok) restoredRef.current = true
        return ok
      }
      if (!Number.isFinite(video.duration) || video.duration <= 0) return false
      const target = saved % video.duration
      if (Math.abs(video.currentTime - target) <= 0.25) { restoredRef.current = true; return true }
      const sk = video.seekable
      if (!(sk && sk.length > 0 && sk.end(sk.length - 1) + 0.15 >= target) && video.readyState < 3) return false
      try { video.currentTime = target } catch { return false }
      const landed = Math.abs(video.currentTime - target) <= 0.45
      if (landed) restoredRef.current = true
      return landed
    },
    [item.id, resumeSavedTime],
  )

  const latestPosterRef = useRef(validPreviewUrl)
  const latestFitRef = useRef(fit)
  const latestTitleRef = useRef(item.title)
  latestPosterRef.current = validPreviewUrl
  latestFitRef.current = fit
  latestTitleRef.current = item.title
  useEffect(() => { if (videoRef.current) videoRef.current.style.objectFit = fit }, [fit])

  useLayoutEffect(() => {
    if (interactive || !isVideoRender || !videoSrc || !poolHostRef.current) return undefined
    const poolKey = `${item.id}:${videoSrc}`
    const { entry, wasWarm, ownerToken } = acquireGalleryVideo({ key: poolKey, itemId: item.id, src: videoSrc, poster: latestPosterRef.current, fit: latestFitRef.current, title: latestTitleRef.current })
    poolEntryRef.current = entry
    videoRef.current = entry.video
    restoredRef.current = entry.restored
    if (entry.video.parentNode !== poolHostRef.current) poolHostRef.current.replaceChildren(entry.video)

    const ensureRestored = () => { if (!entry.restored && tryRestoreSavedTime(entry.video)) entry.restored = true }
    const onLoadedData = () => {
      if (entry.video.videoWidth > 0 && entry.video.videoHeight > 0) {
        onIntrinsicSizeRef.current?.({ width: entry.video.videoWidth, height: entry.video.videoHeight })
      }
      ensureRestored(); markMediaRevealed(revealKey); setReady(true)
    }
    const onTimeUpdate = () => {
      if (!entry.restored) { ensureRestored(); return }
      if (entry.video.currentTime > 0.08) saveVideoTime(item.id, entry.video.currentTime)
    }
    if (wasWarm || entry.video.readyState >= 2) onLoadedData()
    const pairs = [['loadeddata', onLoadedData], ['canplay', ensureRestored], ['timeupdate', onTimeUpdate]]
    pairs.forEach(([ev, fn]) => entry.video.addEventListener(ev, fn))
    return () => {
      pairs.forEach(([ev, fn]) => entry.video.removeEventListener(ev, fn))
      releaseGalleryVideo(poolKey, ownerToken)
      poolEntryRef.current = null
      if (videoRef.current === entry.video) videoRef.current = null
    }
  }, [interactive, isVideoRender, item.id, revealKey, tryRestoreSavedTime, videoSrc])

  const togglePlayPauseRef = useRef(null)
  const isScrubbingRef = useRef(isScrubbing)
  isScrubbingRef.current = isScrubbing
  const pausedRef = useRef(paused)
  pausedRef.current = paused

  useLayoutEffect(() => {
    if (!interactive || !isPresent || item.type !== 'video' || !videoSrc || !detailHostRef.current) return undefined
    const { entry, wasWarm } = acquireDetailVideo({ src: videoSrc, poster: latestPosterRef.current, fit: latestFitRef.current, title: latestTitleRef.current, cursor: 'pointer', itemId: item.id })
    const video = entry.video
    videoRef.current = video
    const savedTime = resumeSavedTime ? getSavedVideoTime(item.id) : 0
    if (video.readyState >= 1 && (!resumeSavedTime || savedTime <= 0.18) && video.currentTime > 0.25) {
      try { video.currentTime = 0 } catch { /* ignore */ }
    }
    const alreadyAligned = resumeSavedTime && Number.isFinite(video.currentTime) && (
      savedTime <= 0.18 ? video.currentTime <= 0.25 : Math.abs(video.currentTime - savedTime) <= 0.35
    )
    restoredRef.current = !resumeSavedTime || alreadyAligned
    if (video.parentNode !== detailHostRef.current) detailHostRef.current.replaceChildren(video)

    const syncMeta = () => {
      if (video.videoWidth > 0 && video.videoHeight > 0) onIntrinsicSizeRef.current?.({ width: video.videoWidth, height: video.videoHeight })
      if (Number.isFinite(video.duration) && video.duration > 0) setDuration(video.duration)
    }
    const onReady = () => {
      syncMeta()
      if (!restoredRef.current) tryRestoreSavedTime(video)
      markMediaRevealed(revealKey); setReady(true); setVideoFrameReady(true)
    }
    const onTimeUpdateEvt = () => {
      const dur = Number.isFinite(video.duration) && video.duration > 0 ? video.duration : durationRef.current
      if (dur > 0 && Math.abs(dur - durationRef.current) > 0.2) {
        durationRef.current = dur
        setDuration(dur)
      }
      if (!isScrubbingRef.current && Number.isFinite(video.currentTime)) paintScrubberDom(video.currentTime, dur)
      if (restoredRef.current && video.currentTime > 0.08) saveVideoTime(item.id, video.currentTime)
    }
    if (wasWarm || video.readyState >= 2) {
      syncMeta()
      if (!restoredRef.current && video.readyState >= 2) tryRestoreSavedTime(video)
      markMediaRevealed(revealKey); setReady(true); setVideoFrameReady(true)
    } else {
      setVideoFrameReady(false)
      if (video.readyState >= 1) syncMeta()
    }

    const pairs = [
      ['loadedmetadata', syncMeta], ['loadeddata', onReady], ['canplay', onReady], ['playing', onReady], ['error', onReady],
      ['play', () => setIsPlaying(true)], ['pause', () => setIsPlaying(false)],
      ['timeupdate', onTimeUpdateEvt],
      ['seeked', () => { if (restoredRef.current) saveVideoTime(item.id, video.currentTime) }],
      ['click', event => togglePlayPauseRef.current?.(event)],
    ]
    pairs.forEach(([ev, fn]) => video.addEventListener(ev, fn))
    return () => {
      pairs.forEach(([ev, fn]) => video.removeEventListener(ev, fn))
      if (restoredRef.current && video.currentTime > 0.08) saveVideoTime(item.id, video.currentTime)
      releaseDetailVideo(videoSrc, entry)
      if (videoRef.current === video) videoRef.current = null
    }
  }, [interactive, isPresent, item.id, item.type, paintScrubberDom, resumeSavedTime, revealKey, tryRestoreSavedTime, videoSrc])

  useEffect(() => {
    const video = videoRef.current
    if (!video || !isVideoRender) return
    if (validPreviewUrl && video.poster !== validPreviewUrl) video.poster = validPreviewUrl
    else if (!validPreviewUrl && video.hasAttribute('poster')) video.removeAttribute('poster')
    if (video.style.objectFit !== fit) video.style.objectFit = fit
    if (item.title && video.getAttribute('aria-label') !== item.title) video.setAttribute('aria-label', item.title)
  }, [fit, isVideoRender, item.title, validPreviewUrl, videoSrc])

  useEffect(() => {
    if (!videoElementRef || !isPresent) return undefined
    const v = videoRef.current
    videoElementRef.current = v
    return () => { if (videoElementRef.current === v) videoElementRef.current = null }
  }, [isPresent, item.type, videoElementRef, videoSrc])

  useEffect(() => {
    const video = videoRef.current
    if (!video || !isVideoRender) return
    video.muted = interactive && isPresent ? isMuted : true
    const targetVolume = interactive ? volume : 0
    if (Number.isFinite(targetVolume)) video.volume = clamp(targetVolume, 0, 1)
    const targetRate = interactive ? playbackRate : 1
    if (Number.isFinite(targetRate) && video.playbackRate !== targetRate) video.playbackRate = targetRate
  }, [interactive, isMuted, isPresent, isVideoRender, item.id, playbackRate, videoSrc, volume])

  useEffect(() => {
    const video = videoRef.current
    if (!video || !isVideoRender) return undefined
    if (paused || !isPresent || (!interactive && !mayPlay)) {
      if (restoredRef.current && video.currentTime > 0.08) saveVideoTime(item.id, video.currentTime)
      video.pause()
      if (interactive) setIsPlaying(false)
      return undefined
    }
    let cancelled = false, started = false, timerId = 0, scheduledSlot = null, retryBound = false
    const poolEntry = poolEntryRef.current
    const unbindRetry = () => {
      if (!retryBound) return
      retryBound = false
      video.removeEventListener('canplay', retryGalleryPlay)
      video.removeEventListener('loadeddata', retryGalleryPlay)
    }
    const retryGalleryPlay = () => {
      unbindRetry()
      if (cancelled || pausedRef.current || interactive) return
      video.play()?.catch(() => {})
    }
    const startPlayback = () => {
      if (cancelled || pausedRef.current) return
      if (!interactive && poolEntry && !poolEntry.srcAssigned) {
        poolEntry.onSrcAssigned = startPlayback
        return
      }
      started = true
      unbindRetry()
      if (!restoredRef.current && tryRestoreSavedTime(video) && poolEntryRef.current) poolEntryRef.current.restored = true
      const p = video.play()
      if (p && typeof p.then === 'function') {
        p.then(() => { if (interactive && !cancelled) setIsPlaying(true) }).catch(() => {
          if (cancelled || pausedRef.current) return
          if (!interactive) {
            if (!retryBound) {
              retryBound = true
              video.addEventListener('canplay', retryGalleryPlay, { once: true })
              if (video.readyState < 2) video.addEventListener('loadeddata', retryGalleryPlay, { once: true })
            }
            return
          }
          video.muted = true; setIsMuted(true)
          video.play()?.then(() => { if (!cancelled) setIsPlaying(true) }).catch(() => { if (!cancelled) setIsPlaying(false) })
        })
      }
    }
    const handleForcePause = () => {
      cancelled = true
      unbindRetry()
      if (timerId) { globalThis.clearTimeout(timerId); timerId = 0 }
      if (!started && scheduledSlot !== null) { cancelGalleryVideoPlaySchedule(scheduledSlot); scheduledSlot = null }
      if (poolEntry && poolEntry.onSrcAssigned === startPlayback) poolEntry.onSrcAssigned = null
      video.removeEventListener('loadeddata', startPlayback)
      video.removeEventListener('canplay', startPlayback)
      try { video.pause() } catch { /* ignore */ }
      if (interactive) setIsPlaying(false)
    }
    const handleForceResume = () => {
      if (pausedRef.current) return
      cancelled = false
      startPlayback()
    }
    globalThis.addEventListener?.('wallpull:pause-all-media', handleForcePause)
    globalThis.addEventListener?.('wallpull:resume-all-media', handleForceResume)
    const cleanupForcePause = () => {
      unbindRetry()
      globalThis.removeEventListener?.('wallpull:pause-all-media', handleForcePause)
      globalThis.removeEventListener?.('wallpull:resume-all-media', handleForceResume)
    }
    if (interactive && video.readyState < 2) {
      video.addEventListener('loadeddata', startPlayback, { once: true })
      video.addEventListener('canplay', startPlayback, { once: true })
      return () => {
        cancelled = true
        cleanupForcePause()
        video.removeEventListener('loadeddata', startPlayback)
        video.removeEventListener('canplay', startPlayback)
      }
    }
    if (!interactive) {
      if (poolEntry?.srcAssigned && video.readyState >= 2) {
        startPlayback()
        return () => { cancelled = true; cleanupForcePause() }
      }
      const { delayMs, scheduledEnd } = scheduleGalleryVideoPlayDelay()
      scheduledSlot = scheduledEnd
      timerId = globalThis.setTimeout(startPlayback, delayMs)
      return () => {
        cancelled = true
        cleanupForcePause()
        if (poolEntry && poolEntry.onSrcAssigned === startPlayback) poolEntry.onSrcAssigned = null
        if (timerId) globalThis.clearTimeout(timerId)
        if (!started && scheduledSlot !== null) cancelGalleryVideoPlaySchedule(scheduledSlot)
      }
    }
    startPlayback()
    return () => { cancelled = true; cleanupForcePause() }
  }, [interactive, isPresent, isVideoRender, item.id, mayPlay, paused, tryRestoreSavedTime, videoSrc])

  const togglePlayPause = useCallback(
    event => {
      event?.stopPropagation?.()
      const video = videoRef.current
      if (!video || item.type !== 'video') return
      bumpHudVisibility()
      if (video.paused) { video.muted = interactive ? isMuted : true; video.play()?.then(() => setIsPlaying(true)).catch(() => {}) }
      else { video.pause(); setIsPlaying(false) }
    },
    [bumpHudVisibility, interactive, isMuted, item.type],
  )
  togglePlayPauseRef.current = togglePlayPause

  const seekToTime = useCallback(
    nextTime => {
      const video = videoRef.current
      if (!video) return
      const dur = Number.isFinite(video.duration) && video.duration > 0 ? video.duration : durationRef.current
      paintScrubberDom(nextTime, dur)
      try { video.currentTime = nextTime; saveVideoTime(item.id, nextTime) } catch { /* ignore */ }
    },
    [item.id, paintScrubberDom],
  )

  const seekToClientX = useCallback(
    clientX => {
      const video = videoRef.current, bar = scrubberRef.current
      if (!video || !bar) return
      const total = Number.isFinite(video.duration) && video.duration > 0 ? video.duration : duration
      if (!Number.isFinite(total) || total <= 0) return
      const rect = bar.getBoundingClientRect()
      seekToTime(clamp((clientX - rect.left) / Math.max(1, rect.width), 0, 1) * total)
    },
    [duration, seekToTime],
  )

  const applyVolumeLevel = useCallback(rawLevel => {
    const nextVol = clamp(Number.isFinite(rawLevel) ? rawLevel : 0, 0, 1)
    const mutedNow = nextVol <= 0.005
    if (nextVol > 0.02) lastNonZeroVolRef.current = nextVol
    setVolume(mutedNow ? 0 : nextVol); setIsMuted(mutedNow)
    if (videoRef.current) { videoRef.current.volume = mutedNow ? 0 : nextVol; videoRef.current.muted = mutedNow }
  }, [])

  const applyVolumeFromClientY = useCallback(
    clientY => {
      const track = volTrackRef.current
      if (!track) return
      const rect = track.getBoundingClientRect()
      applyVolumeLevel(1 - (clientY - rect.top) / Math.max(1, rect.height))
    },
    [applyVolumeLevel],
  )

  const showFloatingHud = interactive && item.type === 'video'
  const effectiveHudVisible = hudVisible || !isPlaying || isScrubbing || isDraggingVol || hudPinned
  const progressRatio = duration > 0 ? clamp(currentTime / duration, 0, 1) : 0
  const effectiveVolume = isMuted ? 0 : clamp(volume, 0, 1)
  const volDrawerOpen = volHovered || isDraggingVol
  const speedLabel = playbackRate === 2 ? '2.0x' : playbackRate === 1 ? '1.0x' : `${playbackRate}x`

  useEffect(() => {
    const el = volGroupRef.current
    if (!el || !showFloatingHud) return undefined
    const onNativeWheel = event => {
      if ((event.buttons & 2) !== 0) return
      event.stopPropagation(); event.preventDefault(); bumpHudVisibility()
      applyVolumeLevel((isMuted ? 0 : volume) + (event.deltaY < 0 ? 0.08 : -0.08))
    }
    el.addEventListener('wheel', onNativeWheel, { passive: false })
    return () => el.removeEventListener('wheel', onNativeWheel)
  }, [applyVolumeLevel, bumpHudVisibility, isMuted, showFloatingHud, volume])

  return (
    <div
      ref={surfaceRootRef}
      className={`media-surface ${interactive ? 'is-interactive' : ''} ${className}`}
      onMouseMove={showFloatingHud ? bumpHudVisibility : undefined}
      onMouseEnter={showFloatingHud ? bumpHudVisibility : undefined}
      onContextMenu={showFloatingHud ? event => event.preventDefault() : undefined}
    >
      <div className={`media-content-layer ${ready || isVideoRender ? 'is-ready' : ''}`}>
        {isVideoRender ? (
          interactive ? (
            <>
              {(!videoFrameReady || !isPresent) && validPreviewUrl ? (
                <img src={validPreviewUrl} crossOrigin={corsMode(validPreviewUrl)} alt="" aria-hidden="true" data-lens-ignore="true" className="fusion-image fusion-still absolute inset-0" style={{ objectFit: fit }} draggable="false" decoding="async" />
              ) : null}
              <div ref={detailHostRef} className={`relative z-[1] h-full w-full transition-opacity duration-150 ${!validPreviewUrl || videoFrameReady ? 'opacity-100' : 'opacity-0'}`} />
            </>
          ) : (
            <div ref={poolHostRef} className="h-full w-full" />
          )
        ) : (
          <>
            {showPlaceholder ? (
              <img src={validPreviewUrl} crossOrigin={corsMode(validPreviewUrl)} alt="" aria-hidden="true" className="fusion-image fusion-still absolute inset-0" style={{ objectFit: fit }} draggable="false" decoding="async" />
            ) : null}
            <img
              ref={imgRef}
              src={displayImageSrc}
              crossOrigin={corsMode(displayImageSrc)}
              alt={interactive ? item.title : ''}
              className="fusion-image fusion-still relative z-[1]"
              style={{ objectFit: fit }}
              onLoad={event => {
                const { naturalWidth, naturalHeight } = event.currentTarget
                if (naturalWidth > 0 && naturalHeight > 0 && displayImageSrc === imageSrc) onIntrinsicSizeRef.current?.({ width: naturalWidth, height: naturalHeight })
                if (displayImageSrc === imageSrc) setFullLoaded(true)
                markReady()
              }}
              onError={() => {
                if (!imgFallbackActive && item.mediaUrl && imageSrc !== item.mediaUrl) setImgFallbackActive(true)
                else markReady()
              }}
              draggable="false"
              loading="eager"
              decoding="async"
            />
          </>
        )}
      </div>

      {liveEligible ? (
        <SceneLiveSurface
          key={item.id}
          id={item.id}
          active={interactive ? !paused : mayPlay}
          suspended={paused}
          highPriority={Boolean(item.hasSceneLayers)}
          openDelayMs={interactive ? liveOpenDelayMs : 0}
          revision={liveRevision}
          fit={fit}
          ratio={sceneRatio}
          targetSize={targetSize}
          interactive={interactive}
          transport={liveScene}
          onState={handleLiveSceneStateInternal}
        />
      ) : null}

      {showFloatingHud ? (
        <div
          className={`wp-video-hud ${effectiveHudVisible ? 'is-visible' : 'is-hidden'}`}
          onClick={event => event.stopPropagation()}
          onMouseEnter={() => { setHudPinned(true); bumpHudVisibility() }}
          onMouseLeave={() => { setHudPinned(false); setVolHovered(false); bumpHudVisibility() }}
        >
          <button type="button" className="wp-video-hud__btn" aria-label={isPlaying ? '暂停视频' : '播放视频'} onClick={e => { e.currentTarget?.blur?.(); togglePlayPause(e) }}>
            {isPlaying ? <Pause size={15} weight="fill" aria-hidden="true" /> : <Play size={15} weight="fill" aria-hidden="true" style={{ transform: 'translateX(0.5px)' }} />}
          </button>

          <span ref={clockCurRef} className="wp-video-hud__clock wp-video-hud__clock--current">{formatClock(currentTime)}</span>

          <div
            ref={scrubberWrapRef}
            role="slider"
            tabIndex={0}
            aria-label="视频播放进度"
            aria-valuemin={0}
            aria-valuemax={Math.round(duration)}
            aria-valuenow={Math.round(currentTime)}
            className={`wp-video-hud__scrubber ${isScrubbing ? 'is-scrubbing' : ''}`}
            onKeyDown={e => {
              if (e.key !== 'ArrowLeft' && e.key !== 'ArrowRight') return
              e.preventDefault(); e.stopPropagation(); bumpHudVisibility()
              const v = videoRef.current
              const total = v && Number.isFinite(v.duration) && v.duration > 0 ? v.duration : duration
              if (v && total > 0) seekToTime(clamp(v.currentTime + (e.key === 'ArrowRight' ? 5 : -5), 0, total))
            }}
            {...makeDragSliderHandlers(isScrubbing, setIsScrubbing, e => seekToClientX(e.clientX), bumpHudVisibility)}
          >
            <div ref={scrubberRef} className="wp-video-hud__track">
              <div ref={fillBarRef} className="wp-video-hud__fill" style={{ width: `${(progressRatio * 100).toFixed(2)}%` }} />
              <div ref={thumbDotRef} className="wp-video-hud__thumb" style={{ left: `${(progressRatio * 100).toFixed(2)}%` }} />
            </div>
          </div>

          <span className="wp-video-hud__clock wp-video-hud__clock--total">{formatClock(duration)}</span>
          <span className="wp-video-hud__divider" aria-hidden="true" />

          <button
            type="button"
            className={`wp-video-hud__speed-btn ${playbackRate !== 1 ? 'is-active' : ''}`}
            aria-label="切换播放倍速"
            onClick={e => {
              e.stopPropagation(); e.currentTarget?.blur?.(); bumpHudVisibility()
              const nextRate = SPEED_OPTIONS[(SPEED_OPTIONS.indexOf(playbackRate) + 1) % SPEED_OPTIONS.length]
              setPlaybackRate(nextRate)
              if (videoRef.current) videoRef.current.playbackRate = nextRate
            }}
          >
            {speedLabel}
          </button>

          <div ref={volGroupRef} className="wp-video-hud__vol-group" onPointerEnter={() => setVolHovered(true)} onPointerLeave={() => { if (!isDraggingVol) setVolHovered(false) }}>
            <button
              type="button"
              className={`wp-video-hud__btn ${effectiveVolume === 0 ? 'is-muted' : ''}`}
              aria-label={effectiveVolume === 0 ? '取消静音' : '静音'}
              onClick={e => {
                e.stopPropagation(); e.currentTarget?.blur?.(); bumpHudVisibility()
                if (isMuted || volume <= 0.005) applyVolumeLevel(lastNonZeroVolRef.current > 0.02 ? lastNonZeroVolRef.current : 0.8)
                else { lastNonZeroVolRef.current = volume; setIsMuted(true); if (videoRef.current) videoRef.current.muted = true }
              }}
            >
              {effectiveVolume === 0 ? <SpeakerSlash size={15} weight="fill" aria-hidden="true" /> : effectiveVolume < 0.5 ? <SpeakerLow size={15} weight="fill" aria-hidden="true" /> : <SpeakerHigh size={15} weight="fill" aria-hidden="true" />}
            </button>

            <div className={`wp-video-hud__vol-drawer ${volDrawerOpen ? 'is-open' : ''}`}>
              <div
                role="slider"
                tabIndex={0}
                aria-label="视频音量"
                aria-orientation="vertical"
                aria-valuemin={0}
                aria-valuemax={100}
                aria-valuenow={Math.round(effectiveVolume * 100)}
                className={`wp-video-hud__vol-scrubber ${isDraggingVol ? 'is-dragging' : ''}`}
                onFocus={() => setVolHovered(true)}
                onBlur={() => { if (!isDraggingVol) setVolHovered(false) }}
                onKeyDown={e => {
                  if (!['ArrowUp', 'ArrowDown', 'ArrowLeft', 'ArrowRight'].includes(e.key)) return
                  e.preventDefault(); e.stopPropagation(); bumpHudVisibility()
                  applyVolumeLevel(effectiveVolume + (e.key === 'ArrowUp' || e.key === 'ArrowRight' ? 0.08 : -0.08))
                }}
                onClick={e => e.stopPropagation()}
                {...makeDragSliderHandlers(isDraggingVol, setIsDraggingVol, e => applyVolumeFromClientY(e.clientY), bumpHudVisibility)}
              >
                <div ref={volTrackRef} className="wp-video-hud__vol-track">
                  <div className="wp-video-hud__vol-fill" style={{ height: `${(effectiveVolume * 100).toFixed(1)}%` }} />
                  <div className="wp-video-hud__vol-thumb" style={{ bottom: `${(effectiveVolume * 100).toFixed(1)}%` }} />
                </div>
              </div>
            </div>
          </div>

          {onCaptureFrame ? (
            <button type="button" className="wp-video-hud__btn" aria-label="截取当前帧" onClick={e => { e.stopPropagation(); e.currentTarget?.blur?.(); bumpHudVisibility(); onCaptureFrame(videoRef.current) }}>
              <Camera size={15} weight="fill" aria-hidden="true" />
            </button>
          ) : null}
        </div>
      ) : null}
    </div>
  )
}
