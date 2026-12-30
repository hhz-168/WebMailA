/**
 * Theme preference: a named theme, or follow system.
 *
 * Concrete themes: light （暖紙） / outlook / sakura / seasalt (light
 * schemes) and dark （深綠夜） / midnight / graphite / lavender (dark
 * schemes). 'system' resolves to light/dark from prefers-color-scheme.
 * The resolved theme is stamped on <html data-theme="<id>"
 * data-scheme="light|dark">; app.css keys every colour variable off
 * data-theme, and scheme-only rules (e.g. toast shadows) off
 * data-scheme. theme-init.js applies the same resolution before first
 * paint (no FOUC); this module keeps it live afterwards — system
 * changes, other tabs (storage event), and the in-app switchers.
 *
 * Stored values from before multi-theme ('light' | 'dark' | 'system')
 * are still valid ids, so an existing choice is never reset.
 */
import { t } from './i18n.svelte'

export type ThemeId =
  | 'light'
  | 'outlook'
  | 'sakura'
  | 'seasalt'
  | 'dark'
  | 'midnight'
  | 'graphite'
  | 'lavender'
export type ThemeMode = ThemeId | 'system'
/** A concrete theme actually shown (system already resolved). */
export type ResolvedTheme = ThemeId
export type ThemeScheme = 'light' | 'dark'

export interface ThemeMeta {
  id: ThemeId
  label: string
  hint: string
  scheme: ThemeScheme
  /** Mini-preview colours for the settings picker / top-bar menu. */
  swatch: { sidebar: string; paper: string; card: string; accent: string; ink: string }
  /** <meta name="theme-color"> value while this theme is active. */
  metaColor: string
  /** Page background (--linen) for the pre-paint script. */
  background: string
}

/** Picker order: light schemes, then dark schemes. */
export const THEME_CATALOG: ThemeMeta[] = [
  {
    id: 'light',
    get label() {
      return t('暖紙淺色')
    },
    get hint() {
      return t('暖紙編輯風')
    },
    scheme: 'light',
    swatch: { sidebar: '#11241c', paper: '#f6f2ea', card: '#fffefb', accent: '#1e5b48', ink: '#14211a' },
    metaColor: '#132019',
    background: '#ede7db'
  },
  {
    id: 'outlook',
    get label() {
      return t('Outlook 藍')
    },
    get hint() {
      return t('白底藍色，近 Outlook')
    },
    scheme: 'light',
    swatch: { sidebar: '#0b2f52', paper: '#eaf1f8', card: '#ffffff', accent: '#0f6cbd', ink: '#12212f' },
    metaColor: '#0b2f52',
    background: '#dbe6f2'
  },
  {
    id: 'sakura',
    get label() {
      return t('櫻花粉')
    },
    get hint() {
      return t('粉白櫻色，柔和明亮')
    },
    scheme: 'light',
    swatch: { sidebar: '#4a1626', paper: '#fbeef2', card: '#fffcfd', accent: '#b03060', ink: '#33161f' },
    metaColor: '#4a1626',
    background: '#f6e3e8'
  },
  {
    id: 'seasalt',
    get label() {
      return t('海鹽青')
    },
    get hint() {
      return t('青綠海鹽，清爽淺色')
    },
    scheme: 'light',
    swatch: { sidebar: '#0a3330', paper: '#eaf5f2', card: '#fdfffe', accent: '#0e7c74', ink: '#0f2a2a' },
    metaColor: '#0a3330',
    background: '#d9ece8'
  },
  {
    id: 'dark',
    get label() {
      return t('深綠夜')
    },
    get hint() {
      return t('深綠夜間介面')
    },
    scheme: 'dark',
    swatch: { sidebar: '#0d1d15', paper: '#101c15', card: '#1a2b21', accent: '#63b696', ink: '#e9f1ea' },
    metaColor: '#0d1712',
    background: '#0c1611'
  },
  {
    id: 'midnight',
    get label() {
      return t('午夜藍')
    },
    get hint() {
      return t('深藍夜間介面')
    },
    scheme: 'dark',
    swatch: { sidebar: '#081426', paper: '#0b1728', card: '#142a47', accent: '#6cb2f0', ink: '#e6eef8' },
    metaColor: '#081426',
    background: '#070f1c'
  },
  {
    id: 'graphite',
    get label() {
      return t('石墨灰')
    },
    get hint() {
      return t('中性深灰，低彩度')
    },
    scheme: 'dark',
    swatch: { sidebar: '#0c0c0c', paper: '#161616', card: '#262626', accent: '#9fc7b8', ink: '#ececec' },
    metaColor: '#0c0c0c',
    background: '#101010'
  },
  {
    id: 'lavender',
    get label() {
      return t('薰衣草紫')
    },
    get hint() {
      return t('深紫夜間介面')
    },
    scheme: 'dark',
    swatch: { sidebar: '#171130', paper: '#1a1530', card: '#2a2350', accent: '#c0a8f0', ink: '#efeaf9' },
    metaColor: '#171130',
    background: '#130f22'
  },
]

const THEME_BY_ID = new Map(THEME_CATALOG.map((t) => [t.id, t]))

export function themeMeta(id: ThemeId): ThemeMeta {
  return THEME_BY_ID.get(id) ?? THEME_CATALOG[0]
}

export function themeScheme(id: ThemeId): ThemeScheme {
  return themeMeta(id).scheme
}

export const THEME_STORAGE_KEY = 'webmaila.theme'

export function parseThemeMode(raw: string | null | undefined): ThemeMode {
  if (raw === 'system') return 'system'
  return raw != null && THEME_BY_ID.has(raw as ThemeId) ? (raw as ThemeId) : 'system'
}

export function resolveTheme(mode: ThemeMode, systemDark: boolean): ResolvedTheme {
  if (mode === 'system') return systemDark ? 'dark' : 'light'
  return mode
}

function systemPrefersDark(): boolean {
  return (
    typeof window !== 'undefined' &&
    typeof window.matchMedia === 'function' &&
    window.matchMedia('(prefers-color-scheme: dark)').matches
  )
}

function readStoredMode(): ThemeMode {
  try {
    return parseThemeMode(localStorage.getItem(THEME_STORAGE_KEY))
  } catch {
    return 'system'
  }
}

export const themeState = $state<{ mode: ThemeMode; resolved: ResolvedTheme; scheme: ThemeScheme }>({
  mode: 'system',
  resolved: 'light',
  scheme: 'light'
})

function apply() {
  themeState.resolved = resolveTheme(themeState.mode, systemPrefersDark())
  themeState.scheme = themeScheme(themeState.resolved)
  if (typeof document !== 'undefined') {
    document.documentElement.dataset.theme = themeState.resolved
    document.documentElement.dataset.scheme = themeState.scheme
    document.documentElement.style.colorScheme = themeState.scheme
    // Keep the pre-paint inline background (theme-init.js) in sync,
    // or overscroll / rubber-banding shows the previous theme.
    document.documentElement.style.background = themeMeta(themeState.resolved).background
    const meta = document.querySelector('meta[name="theme-color"]')
    if (meta) meta.setAttribute('content', themeMeta(themeState.resolved).metaColor)
  }
}

export function setThemeMode(mode: ThemeMode) {
  themeState.mode = mode
  try {
    localStorage.setItem(THEME_STORAGE_KEY, mode)
  } catch {
    // Private mode / quota: the choice still applies for this session.
  }
  apply()
}

let initialized = false

/** Call once from main.ts before mounting the app. */
export function initTheme() {
  if (initialized) return
  initialized = true
  themeState.mode = readStoredMode()
  apply()
  if (typeof window === 'undefined') return
  const mq = window.matchMedia('(prefers-color-scheme: dark)')
  mq.addEventListener?.('change', () => {
    if (themeState.mode === 'system') apply()
  })
  window.addEventListener('storage', (e) => {
    // e.key === null means localStorage.clear() in another tab.
    if (e.key === THEME_STORAGE_KEY || e.key === null) {
      themeState.mode = parseThemeMode(e.newValue)
      apply()
    }
  })
}
