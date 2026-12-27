/**
 * Theme preference: dark / light / follow system.
 *
 * The resolved theme is stamped on <html data-theme="dark|light">;
 * app.css keys every colour variable off that attribute. An inline
 * script in index.html applies the same resolution before first paint
 * (no FOUC); this module keeps it live afterwards — system changes,
 * other tabs (storage event), and the in-app switchers.
 */
export type ThemeMode = 'dark' | 'light' | 'system'
export type ResolvedTheme = 'dark' | 'light'

export const THEME_STORAGE_KEY = 'webmaila.theme'

export function parseThemeMode(raw: string | null | undefined): ThemeMode {
  return raw === 'dark' || raw === 'light' || raw === 'system' ? raw : 'system'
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

export const themeState = $state<{ mode: ThemeMode; resolved: ResolvedTheme }>({
  mode: 'system',
  resolved: 'light'
})

function apply() {
  themeState.resolved = resolveTheme(themeState.mode, systemPrefersDark())
  if (typeof document !== 'undefined') {
    document.documentElement.dataset.theme = themeState.resolved
    document.documentElement.style.colorScheme = themeState.resolved
    const meta = document.querySelector('meta[name="theme-color"]')
    if (meta) meta.setAttribute('content', themeState.resolved === 'dark' ? '#0d1712' : '#132019')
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
    if (e.key === THEME_STORAGE_KEY) {
      themeState.mode = parseThemeMode(e.newValue)
      apply()
    }
  })
}
