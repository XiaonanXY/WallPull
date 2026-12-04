import { useCallback, useEffect, useLayoutEffect, useRef, useState } from 'react'
import { useIsPresent } from 'motion/react'
import { Camera, Pause, Play, SpeakerHigh, SpeakerLow, SpeakerSlash } from '@phosphor-icons/react'
import useVideoPlaybackBudget from '../hooks/useVideoPlaybackBudget.js'
import SceneLiveSurface from './SceneLiveSurface.jsx'
import { clamp, formatClock, parseResolutionRatio } from '../appConfig.js'
import {
  getSavedVideoTime,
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
const PLAY_BASE_MS = 140
const PLAY_STAGGER_MS = 38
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
  paused = false,
  resumeSavedTime = true,
  overrideImageSrc = '',
  livePreviewEnabled = false,
  liveRevision = 0,
  liveScene = null,
  liveCanvasRef = null,
  onLiveSceneState = null,
  videoElementRef = null,
  onIntrinsicSize = null,
  onCaptureFrame = null,
}) {
  const surfaceRootRef = useRef(null)
  const poolHostRef = useRef(null)
  const detailHostRef = useRef(null)
  const poolEntryRef = useRef(null)
  const videoRef = useRef(null)
  const imgRef = useRef(null)
  const scrubberRef = useRef(null)
  const volGroupRef = useRef(null)
  const volTrackRef = useRef(null)
  const lastNonZeroVolRef = useRef(1)
  const hideHudTimerRef = useRef(null)
  const restoredRef = useRef(false)
  const onIntrinsicSizeRef = useRef(onIntrinsicSize)
  onIntrinsicSizeRef.current = onIntrinsicSize

  const [liveStatus, setLiveStatus] = useState('idle')
  const [imgFallbackActive, setImgFallbackActive] = useState(false)
  const isPresent = useIsPresent()
  const validPreviewUrl = item.previewUrl && !isLegacySquarePreviewUrl(item.previewUrl) ? item.previewUrl : ''
  const validPreviewVideoUrl = item.previewVideoUrl && !isLegacySquarePreviewUrl(item.previewVideoUrl) ? item.previewVideoUrl : ''
  const liveEligible = Boolean(livePreviewEnabled && liveScene && item.originalType === 'scene' && item.canRunOriginal && item.type !== 'video')
  const preferLivePosterInDetail = liveEligible && Boolean(item.hasSceneLayers) && liveStatus !== 'static' && liveStatus !== 'error' && Boolean(validPreviewUrl)
  const primaryImageSrc = overrideImageSrc || (interactive ? (preferLivePosterInDetail ? validPreviewUrl : item.mediaUrl || validPreviewUrl) : validPreviewUrl || item.mediaUrl)
  const imageSrc = imgFallbackActive && item.mediaUrl && primaryImageSrc !== item.mediaUrl ? item.mediaUrl : primaryImageSrc
  const videoSrc = interactive ? item.mediaUrl : validPreviewVideoUrl || item.mediaUrl
  const revealKey = `${item.id}:${item.type === 'video' ? videoSrc : imageSrc}`
  const [ready, setReady] = useState(() => interactive || isMediaRevealed(revealKey))
  const [fullLoaded, setFullLoaded] = useState(false)

  useEffect(() => { setLiveStatus('idle'); setImgFallbackActive(false) }, [item.id, validPreviewUrl])

  const handleLiveSceneStateInternal = useCallback(
    state => { if (state?.status) setLiveStatus(state.status); onLiveSceneState?.(state) },
    [onLiveSceneState],
  )

  const [isPlaying, setIsPlaying] = useState(!paused)
  const [currentTime, setCurrentTime] = useState(0)
  const [duration, setDuration] = useState(0)
  const [isMuted, setIsMuted] = useState(() => !interactive)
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
    !paused && isPresent && (liveEligible || item.type === 'video') ? item.id : '',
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
    setIsMuted(false); setVolume(1); setVolHovered(false); setIsDraggingVol(false)
    setPlaybackRate(1); setCurrentTime(0); setDuration(0); setHudVisible(true)
    clearHideHudTimer()
    hideHudTimerRef.current = globalThis.setTimeout(() => setHudVisible(false), 2600)
  }, [clearHideHudTimer, interactive, item.id, item.type, videoSrc])

  useEffect(() => { setFullLoaded(false) }, [imageSrc])

  useEffect(() => {
    const img = imgRef.current
    if (img && img.complete && img.naturalWidth > 0) {
      if (img.naturalHeight > 0) onIntrinsicSizeRef.current?.({ width: img.naturalWidth, height: img.naturalHeight })
      setFullLoaded(true)
      if (!ready) { markMediaRevealed(revealKey); setReady(true) }
    }
  }, [imageSrc, ready, revealKey])

  const markReady = () => { markMediaRevealed(revealKey); if (!ready) setReady(true) }
  const showPlaceholder = interactive && item.type !== 'video' && !fullLoaded && Boolean(validPreviewUrl) && validPreviewUrl !== imageSrc

  const tryRestoreSavedTime = useCallback(
    video => {
      if (!resumeSavedTime) { restoredRef.current = true; return true }
      const saved = getSavedVideoTime(item.id)
      if (saved <= 0.18) { restoredRef.current = true; return true }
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

  // Pooled warm <video> for gallery cards (!interactive) — keyed ONLY on video source so poster/title updates never pause or rewind playback.
  const latestPosterRef = useRef(validPreviewUrl)
  const latestFitRef = useRef(fit)
  const latestTitleRef = useRef(item.title)
  latestPosterRef.current = validPreviewUrl
  latestFitRef.current = fit
  latestTitleRef.current = item.title
  useEffect(() => { if (videoRef.current) videoRef.current.style.objectFit = fit }, [fit])

  useLayoutEffect(() => {
    if (interactive || item.type !== 'video' || !videoSrc || !poolHostRef.current) return undefined
    const poolKey = `${item.id}:${videoSrc}`
    const { entry, wasWarm } = acquireGalleryVideo({ key: poolKey, itemId: item.id, src: videoSrc, poster: latestPosterRef.current, fit: latestFitRef.current, title: latestTitleRef.current })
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
      releaseGalleryVideo(poolKey)
      poolEntryRef.current = null
      if (videoRef.current === entry.video) videoRef.current = null
    }
  }, [interactive, item.id, item.type, revealKey, tryRestoreSavedTime, videoSrc])

  // Prewarmed interactive detail dialog <video>
  const togglePlayPauseRef = useRef(null)
  const isScrubbingRef = useRef(isScrubbing)
  isScrubbingRef.current = isScrubbing

  useLayoutEffect(() => {
    if (!interactive || item.type !== 'video' || !videoSrc || !detailHostRef.current) return undefined
    const { entry, wasWarm } = acquireDetailVideo({ src: videoSrc, poster: latestPosterRef.current, fit: latestFitRef.current, title: latestTitleRef.current, cursor: 'pointer' })
    const video = entry.video
    videoRef.current = video
    restoredRef.current = !resumeSavedTime || getSavedVideoTime(item.id) <= 0.18
    if (video.parentNode !== detailHostRef.current) detailHostRef.current.replaceChildren(video)

    const syncMeta = () => {
      if (video.videoWidth > 0 && video.videoHeight > 0) onIntrinsicSizeRef.current?.({ width: video.videoWidth, height: video.videoHeight })
      if (Number.isFinite(video.duration) && video.duration > 0) setDuration(video.duration)
    }
    const onReady = () => {
      syncMeta()
      if (!restoredRef.current) tryRestoreSavedTime(video)
      markMediaRevealed(revealKey); setReady(true)
    }
    const onTimeUpdateEvt = () => {
      if (!isScrubbingRef.current && Number.isFinite(video.currentTime)) setCurrentTime(video.currentTime)
      if (Number.isFinite(video.duration) && video.duration > 0) setDuration(prev => (Math.abs(video.duration - prev) > 0.2 ? video.duration : prev))
      if (restoredRef.current && video.currentTime > 0.08) saveVideoTime(item.id, video.currentTime)
    }
    if (wasWarm || video.readyState >= 2) {
      syncMeta()
      if (!restoredRef.current && video.readyState >= 3) tryRestoreSavedTime(video)
      markMediaRevealed(revealKey); setReady(true)
    } else if (video.readyState >= 1) syncMeta()

    const pairs = [
      ['loadedmetadata', syncMeta], ['loadeddata', onReady], ['canplay', onReady], ['error', onReady],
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
  }, [interactive, item.id, item.type, resumeSavedTime, revealKey, tryRestoreSavedTime, videoSrc])

  // Sync poster / objectFit / aria-label in-place without releasing or rewinding the pooled <video>.
  useEffect(() => {
    const video = videoRef.current
    if (!video || item.type !== 'video') return
    if (validPreviewUrl && video.poster !== validPreviewUrl) video.poster = validPreviewUrl
    else if (!validPreviewUrl && video.hasAttribute('poster')) video.removeAttribute('poster')
    if (video.style.objectFit !== fit) video.style.objectFit = fit
    if (item.title && video.getAttribute('aria-label') !== item.title) video.setAttribute('aria-label', item.title)
  }, [fit, item.title, item.type, validPreviewUrl, videoSrc])

  // Mirror our local <video> into caller's videoElementRef ONLY while present so exiting popLayout slides never clobber it.
  useEffect(() => {
    if (!videoElementRef || !isPresent) return undefined
    const v = videoRef.current
    videoElementRef.current = v
    return () => { if (videoElementRef.current === v) videoElementRef.current = null }
  }, [isPresent, item.type, videoElementRef, videoSrc])

  useEffect(() => {
    const video = videoRef.current
    if (!video || item.type !== 'video') return
    video.muted = interactive && isPresent ? isMuted : true
    const targetVolume = interactive ? volume : 0
    if (Number.isFinite(targetVolume)) video.volume = clamp(targetVolume, 0, 1)
    const targetRate = interactive ? playbackRate : 1
    if (Number.isFinite(targetRate) && video.playbackRate !== targetRate) video.playbackRate = targetRate
  }, [interactive, isMuted, isPresent, item.type, playbackRate, volume])

  useEffect(() => {
    const video = videoRef.current
    if (!video || item.type !== 'video') return undefined
    if (paused || !isPresent || (!interactive && !mayPlay)) {
      if (restoredRef.current && video.currentTime > 0.08) saveVideoTime(item.id, video.currentTime)
      video.pause()
      if (interactive) setIsPlaying(false)
      return undefined
    }
    let cancelled = false, started = false
    const startPlayback = () => {
      if (cancelled) return
      started = true
      if (!restoredRef.current && tryRestoreSavedTime(video) && poolEntryRef.current) poolEntryRef.current.restored = true
      const p = video.play()
      if (p && typeof p.then === 'function') {
        p.then(() => { if (interactive && !cancelled) setIsPlaying(true) }).catch(() => {
          if (!interactive || cancelled) return
          video.muted = true; setIsMuted(true)
          video.play()?.then(() => { if (!cancelled) setIsPlaying(true) }).catch(() => { if (!cancelled) setIsPlaying(false) })
        })
      }
    }
    if (interactive && video.readyState < 3) {
      video.addEventListener('canplay', startPlayback, { once: true })
      return () => { cancelled = true; video.removeEventListener('canplay', startPlayback) }
    }
    if (!interactive) {
      const { delayMs, scheduledEnd } = scheduleGalleryVideoPlayDelay()
      const timerId = globalThis.setTimeout(startPlayback, delayMs)
      return () => { cancelled = true; globalThis.clearTimeout(timerId); if (!started) cancelGalleryVideoPlaySchedule(scheduledEnd) }
    }
    startPlayback()
    return () => { cancelled = true }
  }, [interactive, isPresent, item.id, item.type, mayPlay, paused, tryRestoreSavedTime, videoSrc])

  const togglePlayPause = useCallback(
    event => {
      event?.stopPropagation?.()
      const video = videoRef.current
      if (!video || item.type !== 'video') return
      bumpHudVisibility()
      if (video.paused) { video.muted = interactive ? isMuted : true; video.play()?.then(() => setIsPlaying(true)).catch(() => {}) }
      else { video.pause(); setIsPlaying(false) }
    },
    [bumpHudVisibility, interactive, isMuted, item.type, videoRef],
  )
  togglePlayPauseRef.current = togglePlayPause

  const seekToTime = useCallback(
    nextTime => {
      const video = videoRef.current
      if (!video) return
      setCurrentTime(nextTime)
      try { video.currentTime = nextTime; saveVideoTime(item.id, nextTime) } catch { /* ignore */ }
    },
    [item.id, videoRef],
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
    [duration, seekToTime, videoRef],
  )

  const applyVolumeLevel = useCallback(
    rawLevel => {
      const nextVol = clamp(Number.isFinite(rawLevel) ? rawLevel : 0, 0, 1)
      const mutedNow = nextVol <= 0.005
      if (nextVol > 0.02) lastNonZeroVolRef.current = nextVol
      setVolume(mutedNow ? 0 : nextVol); setIsMuted(mutedNow)
      if (videoRef.current) { videoRef.current.volume = mutedNow ? 0 : nextVol; videoRef.current.muted = mutedNow }
    },
    [videoRef],
  )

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
      <div className={`media-content-layer ${ready || item.type === 'video' ? 'is-ready' : ''}`}>
        {item.type === 'video' ? (
          interactive ? (
            <>
              {!ready && validPreviewUrl ? (
                <img src={validPreviewUrl} alt="" aria-hidden="true" data-lens-ignore="true" className="fusion-image fusion-still absolute inset-0" style={{ objectFit: fit }} draggable="false" decoding="async" />
              ) : null}
              <div ref={detailHostRef} className="relative z-[1] h-full w-full" />
            </>
          ) : (
            <div ref={poolHostRef} className="h-full w-full" />
          )
        ) : (
          <>
            {showPlaceholder ? (
              <img src={validPreviewUrl} alt="" aria-hidden="true" className="fusion-image fusion-still absolute inset-0" style={{ objectFit: fit }} draggable="false" decoding="async" />
            ) : null}
            <img
              ref={imgRef}
              src={imageSrc}
              alt={interactive ? item.title : ''}
              className="fusion-image fusion-still relative z-[1]"
              style={{ objectFit: fit }}
              onLoad={event => {
                const { naturalWidth, naturalHeight } = event.currentTarget
                if (naturalWidth > 0 && naturalHeight > 0) onIntrinsicSizeRef.current?.({ width: naturalWidth, height: naturalHeight })
                setFullLoaded(true); markReady()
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
          revision={liveRevision}
          fit={fit}
          ratio={sceneRatio}
          interactive={interactive}
          transport={liveScene}
          canvasRef={liveCanvasRef}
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

          <span className="wp-video-hud__clock wp-video-hud__clock--current">{formatClock(currentTime)}</span>

          <div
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
              <div className="wp-video-hud__fill" style={{ width: `${(progressRatio * 100).toFixed(2)}%` }} />
              <div className="wp-video-hud__thumb" style={{ left: `${(progressRatio * 100).toFixed(2)}%` }} />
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
