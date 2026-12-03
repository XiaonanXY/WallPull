import { useCallback, useEffect, useLayoutEffect, useRef, useState } from 'react'
import { useIsPresent } from 'motion/react'
import { Camera, Pause, Play, SpeakerHigh, SpeakerLow, SpeakerSlash } from '@phosphor-icons/react'
import useVideoPlaybackBudget from '../hooks/useVideoPlaybackBudget.js'
import SceneLiveSurface from './SceneLiveSurface.jsx'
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
import './MediaSurface.css'

const SPEED_OPTIONS = [1, 1.5, 2, 0.5]
const GALLERY_VIDEO_PLAY_BASE_MS = 140
const GALLERY_VIDEO_PLAY_STAGGER_MS = 38
let nextGalleryVideoPlayAt = 0

function scheduleGalleryVideoPlayDelay() {
  const now = performance.now()
  const target = Math.max(now + GALLERY_VIDEO_PLAY_BASE_MS, nextGalleryVideoPlayAt)
  nextGalleryVideoPlayAt = target + GALLERY_VIDEO_PLAY_STAGGER_MS
  return Math.max(0, Math.round(target - now))
}

function formatVideoClock(seconds) {
  if (!Number.isFinite(seconds) || seconds <= 0) return '0:00'
  const total = Math.floor(seconds)
  const mins = Math.floor(total / 60)
  const secs = total % 60
  return `${mins}:${String(secs).padStart(2, '0')}`
}

function parseSceneRatio(resolution) {
  if (typeof resolution !== 'string') return 0
  const m = resolution.match(/(\d+)\s*[×xX]\s*(\d+)/)
  if (!m) return 0
  const w = Number(m[1])
  const h = Number(m[2])
  return w > 0 && h > 0 ? w / h : 0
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
  const internalVideoRef = useRef(null)
  const videoRef = videoElementRef || internalVideoRef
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
  const liveEligible = Boolean(
    livePreviewEnabled
      && liveScene
      && item.originalType === 'scene'
      && item.canRunOriginal
      && item.type !== 'video',
  )
  // For multi-layer live 2D scenes, show the complete composited poster while the live canvas boots;
  // for static 2D scenes and single-layer scenes in detail view, always show the crisp full-res original.
  const preferLivePosterInDetail =
    liveEligible
    && Boolean(item.hasSceneLayers)
    && liveStatus !== 'static'
    && liveStatus !== 'error'
    && Boolean(validPreviewUrl)
  const primaryImageSrc = overrideImageSrc || (interactive
    ? (preferLivePosterInDetail ? validPreviewUrl : (item.mediaUrl || validPreviewUrl))
    : (validPreviewUrl || item.mediaUrl))
  const imageSrc = imgFallbackActive && item.mediaUrl && primaryImageSrc !== item.mediaUrl
    ? item.mediaUrl
    : primaryImageSrc
  const videoSrc = interactive ? item.mediaUrl : (validPreviewVideoUrl || item.mediaUrl)
  const revealKey = `${item.id}:${item.type === 'video' ? videoSrc : imageSrc}`
  const [ready, setReady] = useState(() => interactive || isMediaRevealed(revealKey))
  const [fullLoaded, setFullLoaded] = useState(false)

  useEffect(() => {
    setLiveStatus('idle')
    setImgFallbackActive(false)
  }, [item.id, validPreviewUrl])

  const handleLiveSceneStateInternal = useCallback(state => {
    if (state?.status) setLiveStatus(state.status)
    onLiveSceneState?.(state)
  }, [onLiveSceneState])

  // Custom HUD state (active only when interactive && item.type === 'video')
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
  const sceneRatio = parseSceneRatio(item.resolution)

  const mayPlay = useVideoPlaybackBudget(
    surfaceRootRef,
    interactive ? 100 : priority,
    !paused && isPresent && (liveEligible || item.type === 'video') ? item.id : '',
    liveEligible && !interactive,
  )

  const clearHideHudTimer = useCallback(() => {
    if (hideHudTimerRef.current) {
      globalThis.clearTimeout(hideHudTimerRef.current)
      hideHudTimerRef.current = null
    }
  }, [])

  const bumpHudVisibility = useCallback(() => {
    setHudVisible(true)
    clearHideHudTimer()
    if (!interactive || item.type !== 'video') return
    hideHudTimerRef.current = globalThis.setTimeout(() => {
      setHudVisible(false)
    }, 2400)
  }, [clearHideHudTimer, interactive, item.type])

  useEffect(() => () => clearHideHudTimer(), [clearHideHudTimer])

  useEffect(() => {
    if (!interactive || item.type !== 'video') return
    lastNonZeroVolRef.current = 1
    setIsMuted(false)
    setVolume(1)
    setVolHovered(false)
    setIsDraggingVol(false)
    setPlaybackRate(1)
    setCurrentTime(0)
    setDuration(0)
    setHudVisible(true)
    clearHideHudTimer()
    hideHudTimerRef.current = globalThis.setTimeout(() => {
      setHudVisible(false)
    }, 2600)
  }, [clearHideHudTimer, interactive, item.id, item.type, videoSrc])

  useEffect(() => {
    setFullLoaded(false)
  }, [imageSrc])

  useEffect(() => {
    const img = imgRef.current
    if (img && img.complete && img.naturalWidth > 0) {
      if (img.naturalHeight > 0) {
        onIntrinsicSizeRef.current?.({ width: img.naturalWidth, height: img.naturalHeight })
      }
      setFullLoaded(true)
      if (!ready) {
        markMediaRevealed(revealKey)
        setReady(true)
      }
    }
  }, [imageSrc, ready, revealKey])

  const markReady = () => {
    markMediaRevealed(revealKey)
    if (!ready) setReady(true)
  }

  const showPlaceholder = interactive &&
    item.type !== 'video' &&
    !fullLoaded &&
    Boolean(validPreviewUrl) &&
    validPreviewUrl !== imageSrc

  const tryRestoreSavedTime = useCallback(video => {
    if (!resumeSavedTime) {
      restoredRef.current = true
      return true
    }
    const saved = getSavedVideoTime(item.id)
    if (saved <= 0.18) {
      restoredRef.current = true
      return true
    }
    if (!Number.isFinite(video.duration) || video.duration <= 0) {
      return false
    }
    const target = saved % video.duration
    if (Math.abs(video.currentTime - target) <= 0.25) {
      restoredRef.current = true
      return true
    }
    // Verify seekable range covers target so non-Range virtual-host streams don't clamp to 0 and wipe saved time
    let canReachTarget = false
    const seekable = video.seekable
    if (seekable && seekable.length > 0) {
      const maxEnd = seekable.end(seekable.length - 1)
      canReachTarget = maxEnd + 0.15 >= target
    }
    if (!canReachTarget && video.readyState < 3) {
      return false
    }
    try {
      video.currentTime = target
    } catch {
      return false
    }
    const landed = Math.abs(video.currentTime - target) <= 0.45
    if (landed) {
      restoredRef.current = true
    }
    return landed
  }, [item.id, resumeSavedTime])

  // Pooled warm <video> lifecycle for gallery cards (!interactive): zero teardown across page & filter switches
  useLayoutEffect(() => {
    if (interactive || item.type !== 'video' || !videoSrc) return undefined
    const host = poolHostRef.current
    if (!host) return undefined

    const poolKey = `${item.id}:${videoSrc}`
    const { entry, wasWarm } = acquireGalleryVideo({
      key: poolKey,
      itemId: item.id,
      src: videoSrc,
      poster: validPreviewUrl,
      fit,
      title: item.title,
    })
    poolEntryRef.current = entry
    videoRef.current = entry.video
    restoredRef.current = entry.restored

    if (entry.video.parentNode !== host) {
      host.replaceChildren(entry.video)
    }

    const reportSize = () => {
      if (entry.video.videoWidth > 0 && entry.video.videoHeight > 0) {
        onIntrinsicSizeRef.current?.({
          width: entry.video.videoWidth,
          height: entry.video.videoHeight,
        })
      }
    }

    const onLoadedData = () => {
      reportSize()
      if (!entry.restored && tryRestoreSavedTime(entry.video)) {
        entry.restored = true
      }
      markMediaRevealed(revealKey)
      setReady(true)
    }

    const onCanPlay = () => {
      if (!entry.restored && tryRestoreSavedTime(entry.video)) {
        entry.restored = true
      }
    }

    const onTimeUpdate = () => {
      if (!entry.restored) {
        if (tryRestoreSavedTime(entry.video)) {
          entry.restored = true
        }
        return
      }
      if (entry.video.currentTime > 0.08) {
        saveVideoTime(item.id, entry.video.currentTime)
      }
    }

    if (wasWarm || entry.video.readyState >= 2) {
      reportSize()
      if (!entry.restored && tryRestoreSavedTime(entry.video)) {
        entry.restored = true
      }
      markMediaRevealed(revealKey)
      setReady(true)
    }

    entry.video.addEventListener('loadeddata', onLoadedData)
    entry.video.addEventListener('canplay', onCanPlay)
    entry.video.addEventListener('timeupdate', onTimeUpdate)

    return () => {
      entry.video.removeEventListener('loadeddata', onLoadedData)
      entry.video.removeEventListener('canplay', onCanPlay)
      entry.video.removeEventListener('timeupdate', onTimeUpdate)
      releaseGalleryVideo(poolKey)
      poolEntryRef.current = null
    }
  }, [fit, interactive, item.id, item.title, item.type, revealKey, tryRestoreSavedTime, validPreviewUrl, videoRef, videoSrc])

  // Prewarmed interactive detail dialog <video> lifecycle: attaches warm decoded element before paint
  const togglePlayPauseRef = useRef(null)
  const isScrubbingRef = useRef(isScrubbing)
  isScrubbingRef.current = isScrubbing

  useLayoutEffect(() => {
    if (!interactive || item.type !== 'video' || !videoSrc) return undefined
    const host = detailHostRef.current
    if (!host) return undefined

    const { entry, wasWarm } = acquireDetailVideo({
      src: videoSrc,
      poster: validPreviewUrl,
      fit,
      title: item.title,
      cursor: 'pointer',
    })
    const video = entry.video
    videoRef.current = video
    restoredRef.current = !resumeSavedTime || getSavedVideoTime(item.id) <= 0.18

    if (video.parentNode !== host) {
      host.replaceChildren(video)
    }

    const syncMeta = () => {
      if (video.videoWidth > 0 && video.videoHeight > 0) {
        onIntrinsicSizeRef.current?.({ width: video.videoWidth, height: video.videoHeight })
      }
      if (Number.isFinite(video.duration) && video.duration > 0) {
        setDuration(video.duration)
      }
    }

    const onReady = () => {
      syncMeta()
      if (!restoredRef.current) {
        tryRestoreSavedTime(video)
      }
      markMediaRevealed(revealKey)
      setReady(true)
    }

    const onPlayEvt = () => setIsPlaying(true)
    const onPauseEvt = () => setIsPlaying(false)
    const onTimeUpdateEvt = () => {
      if (!isScrubbingRef.current && Number.isFinite(video.currentTime)) {
        setCurrentTime(video.currentTime)
      }
      if (Number.isFinite(video.duration) && video.duration > 0) {
        setDuration(prev => (Math.abs(video.duration - prev) > 0.2 ? video.duration : prev))
      }
      if (restoredRef.current && video.currentTime > 0.08) {
        saveVideoTime(item.id, video.currentTime)
      }
    }
    const onSeekedEvt = () => {
      if (restoredRef.current) {
        saveVideoTime(item.id, video.currentTime)
      }
    }
    const onClickEvt = event => {
      togglePlayPauseRef.current?.(event)
    }

    if (wasWarm || video.readyState >= 2) {
      syncMeta()
      if (!restoredRef.current && video.readyState >= 3) {
        tryRestoreSavedTime(video)
      }
      markMediaRevealed(revealKey)
      setReady(true)
    } else if (video.readyState >= 1) {
      syncMeta()
    }

    video.addEventListener('loadedmetadata', syncMeta)
    video.addEventListener('loadeddata', onReady)
    video.addEventListener('canplay', onReady)
    video.addEventListener('error', onReady)
    video.addEventListener('play', onPlayEvt)
    video.addEventListener('pause', onPauseEvt)
    video.addEventListener('timeupdate', onTimeUpdateEvt)
    video.addEventListener('seeked', onSeekedEvt)
    video.addEventListener('click', onClickEvt)

    return () => {
      video.removeEventListener('loadedmetadata', syncMeta)
      video.removeEventListener('loadeddata', onReady)
      video.removeEventListener('canplay', onReady)
      video.removeEventListener('error', onReady)
      video.removeEventListener('play', onPlayEvt)
      video.removeEventListener('pause', onPauseEvt)
      video.removeEventListener('timeupdate', onTimeUpdateEvt)
      video.removeEventListener('seeked', onSeekedEvt)
      video.removeEventListener('click', onClickEvt)
      if (restoredRef.current && video.currentTime > 0.08) {
        saveVideoTime(item.id, video.currentTime)
      }
      releaseDetailVideo(videoSrc, entry)
    }
  }, [fit, interactive, item.id, item.title, item.type, resumeSavedTime, revealKey, tryRestoreSavedTime, validPreviewUrl, videoRef, videoSrc])

  useEffect(() => {
    const video = videoRef.current
    if (!video || item.type !== 'video') return
    const targetMuted = interactive ? isMuted : true
    const targetVolume = interactive ? volume : 0
    const targetRate = interactive ? playbackRate : 1
    video.muted = targetMuted
    if (Number.isFinite(targetVolume)) {
      video.volume = Math.max(0, Math.min(1, targetVolume))
    }
    if (Number.isFinite(targetRate) && video.playbackRate !== targetRate) {
      video.playbackRate = targetRate
    }
  }, [interactive, isMuted, item.type, playbackRate, videoRef, volume])

  useEffect(() => {
    const video = videoRef.current
    if (!video || item.type !== 'video') return undefined
    if (paused || (!interactive && !mayPlay)) {
      if (restoredRef.current && video.currentTime > 0.08) {
        saveVideoTime(item.id, video.currentTime)
      }
      video.pause()
      if (interactive) setIsPlaying(false)
      return undefined
    }

    let cancelled = false
    const startPlayback = () => {
      if (cancelled) return
      if (!restoredRef.current) {
        const ok = tryRestoreSavedTime(video)
        if (ok && poolEntryRef.current) {
          poolEntryRef.current.restored = true
        }
      }
      const playPromise = video.play()
      if (playPromise && typeof playPromise.then === 'function') {
        playPromise.then(() => {
          if (interactive && !cancelled) setIsPlaying(true)
        }).catch(() => {
          if (!interactive || cancelled) return
          video.muted = true
          setIsMuted(true)
          video.play()?.then(() => {
            if (!cancelled) setIsPlaying(true)
          }).catch(() => {
            if (!cancelled) setIsPlaying(false)
          })
        })
      }
    }

    // For interactive full-res videos, wait until enough frames are buffered (canplay) before starting
    // so arrow-switching never plays 1 frame, freezes to buffer, and plays again.
    if (interactive && video.readyState < 3) {
      const onReadyToPlay = () => startPlayback()
      video.addEventListener('canplay', onReadyToPlay, { once: true })
      return () => {
        cancelled = true
        video.removeEventListener('canplay', onReadyToPlay)
      }
    }

    if (!interactive) {
      const delayMs = scheduleGalleryVideoPlayDelay()
      const timerId = globalThis.setTimeout(() => startPlayback(), delayMs)
      return () => {
        cancelled = true
        globalThis.clearTimeout(timerId)
      }
    }

    startPlayback()
    return () => {
      cancelled = true
    }
  }, [interactive, item.id, item.type, mayPlay, paused, tryRestoreSavedTime, videoRef, videoSrc])

  const togglePlayPause = useCallback(event => {
    event?.stopPropagation?.()
    const video = videoRef.current
    if (!video || item.type !== 'video') return
    bumpHudVisibility()
    if (video.paused) {
      video.muted = interactive ? isMuted : true
      video.play()?.then(() => setIsPlaying(true)).catch(() => {})
    } else {
      video.pause()
      setIsPlaying(false)
    }
  }, [bumpHudVisibility, interactive, isMuted, item.type, videoRef])
  togglePlayPauseRef.current = togglePlayPause

  const seekToClientX = useCallback(clientX => {
    const video = videoRef.current
    const bar = scrubberRef.current
    if (!video || !bar) return
    const total = Number.isFinite(video.duration) && video.duration > 0 ? video.duration : duration
    if (!Number.isFinite(total) || total <= 0) return
    const rect = bar.getBoundingClientRect()
    const ratio = Math.max(0, Math.min(1, (clientX - rect.left) / Math.max(1, rect.width)))
    const nextTime = ratio * total
    setCurrentTime(nextTime)
    try {
      video.currentTime = nextTime
      saveVideoTime(item.id, nextTime)
    } catch {
      // ignore if media not yet seekable
    }
  }, [duration, item.id, videoRef])

  const applyVolumeLevel = useCallback(rawLevel => {
    const nextVol = Math.max(0, Math.min(1, Number.isFinite(rawLevel) ? rawLevel : 0))
    const mutedNow = nextVol <= 0.005
    if (nextVol > 0.02) {
      lastNonZeroVolRef.current = nextVol
    }
    setVolume(mutedNow ? 0 : nextVol)
    setIsMuted(mutedNow)
    if (videoRef.current) {
      videoRef.current.volume = mutedNow ? 0 : nextVol
      videoRef.current.muted = mutedNow
    }
  }, [videoRef])

  const applyVolumeFromClientY = useCallback(clientY => {
    const track = volTrackRef.current
    if (!track) return
    const rect = track.getBoundingClientRect()
    const nextVol = 1 - (clientY - rect.top) / Math.max(1, rect.height)
    applyVolumeLevel(nextVol)
  }, [applyVolumeLevel])

  const seekBySeconds = useCallback(deltaSec => {
    const video = videoRef.current
    if (!video) return
    const total = Number.isFinite(video.duration) && video.duration > 0 ? video.duration : duration
    if (!Number.isFinite(total) || total <= 0) return
    const nextTime = Math.max(0, Math.min(total, video.currentTime + deltaSec))
    setCurrentTime(nextTime)
    try {
      video.currentTime = nextTime
      saveVideoTime(item.id, nextTime)
    } catch {
      // ignore
    }
  }, [duration, item.id, videoRef])

  const cyclePlaybackRate = event => {
    event.stopPropagation()
    event.currentTarget?.blur?.()
    bumpHudVisibility()
    const curIdx = SPEED_OPTIONS.indexOf(playbackRate)
    const nextRate = SPEED_OPTIONS[(curIdx + 1) % SPEED_OPTIONS.length]
    setPlaybackRate(nextRate)
    if (videoRef.current) {
      videoRef.current.playbackRate = nextRate
    }
  }

  const toggleMute = event => {
    event.stopPropagation()
    event.currentTarget?.blur?.()
    bumpHudVisibility()
    const currentlyMuted = isMuted || volume <= 0.005
    if (currentlyMuted) {
      const restoredVol = lastNonZeroVolRef.current > 0.02 ? lastNonZeroVolRef.current : 0.8
      setIsMuted(false)
      setVolume(restoredVol)
      if (videoRef.current) {
        videoRef.current.muted = false
        videoRef.current.volume = restoredVol
      }
    } else {
      lastNonZeroVolRef.current = volume
      setIsMuted(true)
      if (videoRef.current) {
        videoRef.current.muted = true
      }
    }
  }

  const showFloatingHud = interactive && item.type === 'video'
  const effectiveHudVisible = hudVisible || !isPlaying || isScrubbing || isDraggingVol || hudPinned
  const progressRatio = duration > 0 ? Math.max(0, Math.min(1, currentTime / duration)) : 0
  const effectiveVolume = isMuted ? 0 : Math.max(0, Math.min(1, volume))
  const volDrawerOpen = volHovered || isDraggingVol
  const speedLabel = playbackRate === 2 ? '2.0x' : playbackRate === 1 ? '1.0x' : `${playbackRate}x`

  useEffect(() => {
    const el = volGroupRef.current
    if (!el || !showFloatingHud) return undefined
    const onNativeWheel = event => {
      if ((event.buttons & 2) !== 0) return
      event.stopPropagation()
      event.preventDefault()
      bumpHudVisibility()
      const delta = event.deltaY < 0 ? 0.08 : -0.08
      const base = isMuted ? 0 : volume
      applyVolumeLevel(base + delta)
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
                <img
                  src={validPreviewUrl}
                  alt=""
                  aria-hidden="true"
                  data-lens-ignore="true"
                  className="fusion-image fusion-still absolute inset-0"
                  style={{ objectFit: fit }}
                  draggable="false"
                  decoding="async"
                />
              ) : null}
              <div ref={detailHostRef} className="relative z-[1] h-full w-full" />
            </>
          ) : (
            <div ref={poolHostRef} className="h-full w-full" />
          )
        ) : (
          <>
            {showPlaceholder ? (
              <img
                src={validPreviewUrl}
                alt=""
                aria-hidden="true"
                className="fusion-image fusion-still absolute inset-0"
                style={{ objectFit: fit }}
                draggable="false"
                decoding="async"
              />
            ) : null}
            <img
              ref={imgRef}
              src={imageSrc}
              alt={interactive ? item.title : ''}
              className="fusion-image fusion-still relative z-[1]"
              style={{ objectFit: fit }}
              onLoad={event => {
                const { naturalWidth, naturalHeight } = event.currentTarget
                if (naturalWidth > 0 && naturalHeight > 0) {
                  onIntrinsicSizeRef.current?.({ width: naturalWidth, height: naturalHeight })
                }
                setFullLoaded(true)
                markReady()
              }}
              onError={() => {
                if (!imgFallbackActive && item.mediaUrl && imageSrc !== item.mediaUrl) {
                  setImgFallbackActive(true)
                } else {
                  markReady()
                }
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
          onMouseEnter={() => {
            setHudPinned(true)
            bumpHudVisibility()
          }}
          onMouseLeave={() => {
            setHudPinned(false)
            setVolHovered(false)
            bumpHudVisibility()
          }}
        >
          <button
            type="button"
            className="wp-video-hud__btn"
            aria-label={isPlaying ? '暂停视频' : '播放视频'}
            onClick={event => {
              event.currentTarget?.blur?.()
              togglePlayPause(event)
            }}
          >
            {isPlaying ? (
              <Pause size={15} weight="fill" aria-hidden="true" />
            ) : (
              <Play size={15} weight="fill" aria-hidden="true" style={{ transform: 'translateX(0.5px)' }} />
            )}
          </button>

          <span className="wp-video-hud__clock wp-video-hud__clock--current">{formatVideoClock(currentTime)}</span>

          <div
            role="slider"
            tabIndex={0}
            aria-label="视频播放进度"
            aria-valuemin={0}
            aria-valuemax={Math.round(duration)}
            aria-valuenow={Math.round(currentTime)}
            className={`wp-video-hud__scrubber ${isScrubbing ? 'is-scrubbing' : ''}`}
            onKeyDown={event => {
              if (event.key === 'ArrowLeft' || event.key === 'ArrowRight') {
                event.preventDefault()
                event.stopPropagation()
                bumpHudVisibility()
                seekBySeconds(event.key === 'ArrowRight' ? 5 : -5)
              }
            }}
            onPointerDown={event => {
              event.stopPropagation()
              event.preventDefault()
              setIsScrubbing(true)
              bumpHudVisibility()
              try {
                event.currentTarget.setPointerCapture(event.pointerId)
              } catch {
                // ignore
              }
              seekToClientX(event.clientX)
            }}
            onPointerMove={event => {
              if (!isScrubbing) return
              bumpHudVisibility()
              seekToClientX(event.clientX)
            }}
            onPointerUp={event => {
              if (!isScrubbing) return
              seekToClientX(event.clientX)
              setIsScrubbing(false)
              bumpHudVisibility()
              try {
                event.currentTarget.releasePointerCapture(event.pointerId)
              } catch {
                // ignore
              }
            }}
            onPointerCancel={() => setIsScrubbing(false)}
            onLostPointerCapture={() => setIsScrubbing(false)}
          >
            <div ref={scrubberRef} className="wp-video-hud__track">
              <div
                className="wp-video-hud__fill"
                style={{ width: `${(progressRatio * 100).toFixed(2)}%` }}
              />
              <div
                className="wp-video-hud__thumb"
                style={{ left: `${(progressRatio * 100).toFixed(2)}%` }}
              />
            </div>
          </div>

          <span className="wp-video-hud__clock wp-video-hud__clock--total">{formatVideoClock(duration)}</span>

          <span className="wp-video-hud__divider" aria-hidden="true" />

          <button
            type="button"
            className={`wp-video-hud__speed-btn ${playbackRate !== 1 ? 'is-active' : ''}`}
            aria-label="切换播放倍速"
            onClick={cyclePlaybackRate}
          >
            {speedLabel}
          </button>

          <div
            ref={volGroupRef}
            className="wp-video-hud__vol-group"
            onPointerEnter={() => setVolHovered(true)}
            onPointerLeave={() => {
              if (!isDraggingVol) setVolHovered(false)
            }}
          >
            <button
              type="button"
              className={`wp-video-hud__btn ${effectiveVolume === 0 ? 'is-muted' : ''}`}
              aria-label={effectiveVolume === 0 ? '取消静音' : '静音'}
              onClick={toggleMute}
            >
              {effectiveVolume === 0 ? (
                <SpeakerSlash size={15} weight="fill" aria-hidden="true" />
              ) : effectiveVolume < 0.5 ? (
                <SpeakerLow size={15} weight="fill" aria-hidden="true" />
              ) : (
                <SpeakerHigh size={15} weight="fill" aria-hidden="true" />
              )}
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
                onBlur={() => {
                  if (!isDraggingVol) setVolHovered(false)
                }}
                onKeyDown={event => {
                  if (event.key === 'ArrowUp' || event.key === 'ArrowDown' || event.key === 'ArrowLeft' || event.key === 'ArrowRight') {
                    event.preventDefault()
                    event.stopPropagation()
                    bumpHudVisibility()
                    const step = event.key === 'ArrowUp' || event.key === 'ArrowRight' ? 0.08 : -0.08
                    applyVolumeLevel(effectiveVolume + step)
                  }
                }}
                onClick={event => event.stopPropagation()}
                onPointerDown={event => {
                  event.stopPropagation()
                  event.preventDefault()
                  setIsDraggingVol(true)
                  bumpHudVisibility()
                  try {
                    event.currentTarget.setPointerCapture(event.pointerId)
                  } catch {
                    // ignore
                  }
                  applyVolumeFromClientY(event.clientY)
                }}
                onPointerMove={event => {
                  if (!isDraggingVol) return
                  bumpHudVisibility()
                  applyVolumeFromClientY(event.clientY)
                }}
                onPointerUp={event => {
                  if (!isDraggingVol) return
                  applyVolumeFromClientY(event.clientY)
                  setIsDraggingVol(false)
                  bumpHudVisibility()
                  try {
                    event.currentTarget.releasePointerCapture(event.pointerId)
                  } catch {
                    // ignore
                  }
                }}
                onPointerCancel={() => setIsDraggingVol(false)}
                onLostPointerCapture={() => setIsDraggingVol(false)}
              >
                <div ref={volTrackRef} className="wp-video-hud__vol-track">
                  <div
                    className="wp-video-hud__vol-fill"
                    style={{ height: `${(effectiveVolume * 100).toFixed(1)}%` }}
                  />
                  <div
                    className="wp-video-hud__vol-thumb"
                    style={{ bottom: `${(effectiveVolume * 100).toFixed(1)}%` }}
                  />
                </div>
              </div>
            </div>
          </div>

          {onCaptureFrame ? (
            <button
              type="button"
              className="wp-video-hud__btn"
              aria-label="截取当前帧"
              onClick={event => {
                event.stopPropagation()
                event.currentTarget?.blur?.()
                bumpHudVisibility()
                onCaptureFrame(videoRef.current)
              }}
            >
              <Camera size={15} weight="fill" aria-hidden="true" />
            </button>
          ) : null}
        </div>
      ) : null}
    </div>
  )
}
