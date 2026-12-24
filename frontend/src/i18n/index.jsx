import { createContext, useCallback, useContext, useMemo, useState } from 'react'
import { SUPPORTED_LANGUAGES } from './meta.js'
import { DICT, getT, setActiveLang } from './store.js'

const STORAGE_KEY = 'wp-lang'

export { SUPPORTED_LANGUAGES, getT }

const I18nContext = createContext({
  lang: 'zh',
  setLang: () => {},
  t: DICT.zh,
})

function readInitialLang() {
  try {
    const saved = globalThis.localStorage?.getItem(STORAGE_KEY)
    const next = saved && saved in DICT ? saved : 'zh'
    setActiveLang(next)
    return next
  } catch {
    return 'zh'
  }
}

export function I18nProvider({ children }) {
  const [lang, setLangState] = useState(readInitialLang)

  const setLang = useCallback(next => {
    if (!(next in DICT)) return
    setActiveLang(next)
    setLangState(next)
    try {
      globalThis.localStorage?.setItem(STORAGE_KEY, next)
    } catch { /* ignore */ }
  }, [])

  const value = useMemo(() => ({ lang, setLang, t: DICT[lang] || DICT.zh }), [lang, setLang])
  return <I18nContext.Provider value={value}>{children}</I18nContext.Provider>
}

export function useI18n() {
  return useContext(I18nContext)
}
