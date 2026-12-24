import { useEffect, useRef, useState } from 'react'

const MAX_PLAYING_VIDEOS = 16
const entries = new Map()
let sequence = 0

const observer = typeof IntersectionObserver === 'undefined'
  ? null
  : new IntersectionObserver(changes => {
      changes.forEach(change => {
        const entry = entries.get(change.target)
        if (!entry) return
        entry.visible = change.isIntersecting && change.intersectionRatio >= 0.15
        entry.ratio = change.intersectionRatio
      })
      schedulePlaybackBudget()
    }, { threshold: [0, 0.15, 0.5, 0.9] })

let budgetQueued = false
function schedulePlaybackBudget() {
  if (budgetQueued) return
  budgetQueued = true
  queueMicrotask(() => {
    budgetQueued = false
    updatePlaybackBudget()
  })
}

function updatePlaybackBudget() {
  const allowed = new Set(
    [...entries.entries()]
      .filter(([, entry]) => entry.visible)
      .sort(([, left], [, right]) =>
        right.priority - left.priority || right.ratio - left.ratio || left.order - right.order)
      .slice(0, MAX_PLAYING_VIDEOS)
      .map(([element]) => element),
  )

  entries.forEach((entry, element) => {
    const next = allowed.has(element)
    entry.setAllowed(prev => (prev === next ? prev : next))
  })
}

export default function useVideoPlaybackBudget(surfaceRef, priority = 0, identity = '', waitForVisibility = false) {
  const [allowed, setAllowed] = useState(() => Boolean(identity) && !waitForVisibility)
  const priorityRef = useRef(priority)
  priorityRef.current = priority

  useEffect(() => {
    const element = surfaceRef.current
    if (!element || !identity) {
      setAllowed(false)
      return undefined
    }
    const initiallyVisible = observer === null ? true : !waitForVisibility
    const entry = {
      order: sequence++,
      priority: priorityRef.current,
      ratio: initiallyVisible ? 1 : 0,
      visible: initiallyVisible,
      setAllowed,
    }
    entries.set(element, entry)
    observer?.observe(element)
    schedulePlaybackBudget()
    return () => {
      observer?.unobserve(element)
      entries.delete(element)
      schedulePlaybackBudget()
    }
  }, [identity, surfaceRef, waitForVisibility])

  useEffect(() => {
    const element = surfaceRef.current
    const entry = element ? entries.get(element) : null
    if (!entry || entry.priority === priority) return
    entry.priority = priority
    schedulePlaybackBudget()
  }, [priority, surfaceRef])

  return allowed
}
