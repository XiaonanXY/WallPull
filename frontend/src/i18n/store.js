import zh from './locales/zh.js'
import en from './locales/en.js'
import ja from './locales/ja.js'

const DICT = { zh, en, ja }
let activeLang = 'zh'

export function setActiveLang(code) {
  if (code in DICT) activeLang = code
}

export function getActiveLang() {
  return activeLang
}

export function getT() {
  return DICT[activeLang] || zh
}

export { DICT }
