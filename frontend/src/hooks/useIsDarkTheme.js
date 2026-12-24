import { useEffect, useState } from 'react'

function readIsDark() {
  if (typeof document === 'undefined') return false
  const el = document.documentElement
  return el.dataset.theme === 'wallpaper-vault-dark' || el.classList.contains('dark')
}

export default function useIsDarkTheme() {
  const [isDark, setIsDark] = useState(readIsDark)

  useEffect(() => {
    if (typeof document === 'undefined' || typeof MutationObserver === 'undefined') return undefined
    const el = document.documentElement
    const sync = () => setIsDark(readIsDark())
    sync()
    const observer = new MutationObserver(sync)
    observer.observe(el, { attributes: true, attributeFilter: ['data-theme', 'class'] })
    globalThis.addEventListener('wp-theme-sync', sync)
    return () => {
      observer.disconnect()
      globalThis.removeEventListener('wp-theme-sync', sync)
    }
  }, [])

  return isDark
}
