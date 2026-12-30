/**
 * UI language: 12 locales. Traditional Chinese is the source text and
 * the message key: `t('收件匣')` returns the source in zh-TW and the
 * dictionary entry in other languages. Dictionaries live under
 * lib/locales/ (English in per-area fragments, other languages one
 * file each) and are lazy-loaded per language so the initial bundle
 * only carries the active language. Interpolation: `t('已選 {n} 封',
 * { n })` — placeholders are replaced after translation, so word
 * order may differ per language. A missing entry falls back to the
 * Chinese source (never a raw key); i18n.test.ts checks every
 * dictionary covers the English key set with matching placeholders.
 *
 * Preference: 'auto' follows the browser language list; an explicit
 * choice is stored and synced across tabs.
 */

export type LocaleId =
  | 'zh-TW'
  | 'zh-CN'
  | 'en'
  | 'ja'
  | 'ko'
  | 'th'
  | 'vi'
  | 'de'
  | 'fr'
  | 'es'
  | 'it'
  | 'id'
export type LocaleMode = LocaleId | 'auto'

export interface LocaleMeta {
  id: LocaleId
  /** Native name, shown in the language picker in every language. */
  label: string
  /** English name, shown as the picker hint. */
  hint: string
  /** BCP-47 tag for <html lang> and Intl date formatting. */
  tag: string
}

export const LOCALES: LocaleMeta[] = [
  { id: 'zh-TW', label: '繁體中文', hint: 'Traditional Chinese', tag: 'zh-Hant-TW' },
  { id: 'zh-CN', label: '简体中文', hint: 'Simplified Chinese', tag: 'zh-Hans-CN' },
  { id: 'en', label: 'English', hint: '英文', tag: 'en' },
  { id: 'ja', label: '日本語', hint: 'Japanese', tag: 'ja' },
  { id: 'ko', label: '한국어', hint: 'Korean', tag: 'ko' },
  { id: 'th', label: 'ไทย', hint: 'Thai', tag: 'th' },
  { id: 'vi', label: 'Tiếng Việt', hint: 'Vietnamese', tag: 'vi' },
  { id: 'de', label: 'Deutsch', hint: 'German', tag: 'de' },
  { id: 'fr', label: 'Français', hint: 'French', tag: 'fr' },
  { id: 'es', label: 'Español', hint: 'Spanish', tag: 'es' },
  { id: 'it', label: 'Italiano', hint: 'Italian', tag: 'it' },
  { id: 'id', label: 'Bahasa Indonesia', hint: 'Indonesian', tag: 'id' }
]

const LOADERS: Record<Exclude<LocaleId, 'zh-TW'>, () => Promise<Record<string, string>>> = {
  'zh-CN': () => import('./locales/zh-CN').then((m) => m.zhCN),
  en: () =>
    Promise.all([
      import('./locales/en-lib'),
      import('./locales/en-app'),
      import('./locales/en-reader'),
      import('./locales/en-compose'),
      import('./locales/en-settings')
    ]).then(([lib, app, reader, compose, settings]) => ({
      ...lib.enLib,
      ...app.enApp,
      ...reader.enReader,
      ...compose.enCompose,
      ...settings.enSettings
    })),
  ja: () => import('./locales/ja').then((m) => m.ja),
  ko: () => import('./locales/ko').then((m) => m.ko),
  th: () => import('./locales/th').then((m) => m.th),
  vi: () => import('./locales/vi').then((m) => m.vi),
  de: () => import('./locales/de').then((m) => m.de),
  fr: () => import('./locales/fr').then((m) => m.fr),
  es: () => import('./locales/es').then((m) => m.es),
  it: () => import('./locales/it').then((m) => m.it),
  id: () => import('./locales/id').then((m) => m.id)
}

const cache = new Map<LocaleId, Record<string, string>>()

export const LOCALE_STORAGE_KEY = 'webmaila.locale'

export function parseLocaleMode(raw: string | null | undefined): LocaleMode {
  if (raw === 'auto') return 'auto'
  return LOCALES.some((l) => l.id === raw) ? (raw as LocaleId) : 'auto'
}

/** Map one BCP-47 browser language to a supported locale, if any. */
export function matchBrowserLanguage(lang: string): LocaleId | null {
  const lower = lang.toLowerCase()
  if (lower.startsWith('zh')) {
    // zh-CN / zh-SG / zh-Hans -> Simplified; zh-TW / zh-HK / zh-MO /
    // zh-Hant and bare zh -> Traditional (the source language).
    return /-(cn|sg|hans)\b/.test(lower) ? 'zh-CN' : 'zh-TW'
  }
  const base = lower.split('-')[0]
  const hit = LOCALES.find((l) => l.id === base)
  return hit ? hit.id : null
}

export function browserLocale(): LocaleId {
  const langs =
    typeof navigator !== 'undefined' ? (navigator.languages?.length ? navigator.languages : [navigator.language]) : []
  for (const lang of langs) {
    if (!lang) continue
    const hit = matchBrowserLanguage(lang)
    if (hit) return hit
  }
  return 'en'
}

export function resolveLocale(mode: LocaleMode): LocaleId {
  return mode === 'auto' ? browserLocale() : mode
}

export const localeState = $state<{
  mode: LocaleMode
  current: LocaleId
  dict: Record<string, string> | null
}>({
  mode: 'auto',
  current: 'zh-TW',
  dict: null
})

let applySeq = 0

async function apply(): Promise<void> {
  const seq = ++applySeq
  const target = resolveLocale(localeState.mode)
  if (target === 'zh-TW') {
    localeState.current = 'zh-TW'
    localeState.dict = null
  } else {
    let dict = cache.get(target)
    if (!dict) {
      try {
        dict = await LOADERS[target]()
        cache.set(target, dict)
      } catch {
        // Chunk failed to load (offline dev server etc.): keep the
        // previous language rather than showing raw source strings
        // under a foreign locale id.
        return
      }
    }
    if (seq !== applySeq) return // a newer switch superseded this one
    localeState.current = target
    localeState.dict = dict
  }
  if (typeof document !== 'undefined') {
    document.documentElement.lang = LOCALES.find((l) => l.id === localeState.current)?.tag ?? 'zh-Hant-TW'
  }
}

export function setLocaleMode(mode: LocaleMode): Promise<void> {
  localeState.mode = mode
  try {
    localStorage.setItem(LOCALE_STORAGE_KEY, mode)
  } catch {
    // Private mode / quota: the choice still applies for this session.
  }
  return apply()
}

/** Current locale; reading it in a component tracks language switches. */
export function currentLocale(): LocaleId {
  return localeState.current
}

/** BCP-47 tag of the active locale, for Intl formatting. */
export function intlLocale(): string {
  return LOCALES.find((l) => l.id === localeState.current)?.tag ?? 'zh-Hant-TW'
}

/** List separator: CJK locales use 、, others use a comma. */
export function listSeparator(): string {
  return localeState.current === 'zh-TW' || localeState.current === 'zh-CN' || localeState.current === 'ja'
    ? '、'
    : ', '
}

export function t(source: string, vars?: Record<string, string | number>): string {
  let text = localeState.dict?.[source] ?? source
  if (vars) {
    for (const [key, value] of Object.entries(vars)) {
      text = text.split(`{${key}}`).join(String(value))
    }
  }
  return text
}

/** Translate a server error message (Chinese) for display. Exact
 * dictionary hit first, then known-prefix mapping for messages with
 * variable tails; unknown text passes through unchanged. */
export function translateServerError(message: string): string {
  const dict = localeState.dict
  if (!dict || !message) return message
  const exact = dict[message]
  if (exact) return exact
  for (const [zh, translated] of Object.entries(dict)) {
    if (zh.length >= 6 && message.startsWith(zh)) {
      return translated + message.slice(zh.length)
    }
  }
  return message
}

let initialized = false

/** Call once from main.ts before mounting the app. */
export function initLocale() {
  if (initialized) return
  initialized = true
  try {
    localeState.mode = parseLocaleMode(localStorage.getItem(LOCALE_STORAGE_KEY))
  } catch {
    localeState.mode = 'auto'
  }
  void apply()
  if (typeof window === 'undefined') return
  window.addEventListener('storage', (e) => {
    if (e.key === LOCALE_STORAGE_KEY || e.key === null) {
      localeState.mode = parseLocaleMode(e.newValue)
      void apply()
    }
  })
  window.addEventListener('languagechange', () => {
    if (localeState.mode === 'auto') void apply()
  })
}
