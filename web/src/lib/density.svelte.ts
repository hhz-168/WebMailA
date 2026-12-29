/**
 * UI density preference: normal (current spacing) / compact
 * (Outlook-like tighter rows, toolbars, sidebar and message header).
 *
 * Mirrors theme.svelte.ts: the choice is stamped on
 * <html data-density="normal|compact">, persisted in localStorage,
 * applied before first paint by public/theme-init.js, and kept in
 * sync across tabs via the storage event. Component styles key their
 * compact overrides off that attribute; the virtualised mail list
 * reads `densityState` for its row-height constants.
 */
export type DensityMode = 'normal' | 'compact'

export const DENSITY_STORAGE_KEY = 'webmaila.density'

export function parseDensityMode(raw: string | null | undefined): DensityMode {
  return raw === 'compact' ? 'compact' : 'normal'
}

function readStoredMode(): DensityMode {
  try {
    return parseDensityMode(localStorage.getItem(DENSITY_STORAGE_KEY))
  } catch {
    return 'normal'
  }
}

export const densityState = $state<{ mode: DensityMode }>({ mode: 'normal' })

function apply() {
  if (typeof document !== 'undefined') {
    document.documentElement.dataset.density = densityState.mode
  }
}

export function setDensityMode(mode: DensityMode) {
  densityState.mode = mode
  try {
    localStorage.setItem(DENSITY_STORAGE_KEY, mode)
  } catch {
    // Private mode / quota: the choice still applies for this session.
  }
  apply()
}

let initialized = false

/** Call once from main.ts before mounting the app. */
export function initDensity() {
  if (initialized) return
  initialized = true
  densityState.mode = readStoredMode()
  apply()
  if (typeof window === 'undefined') return
  window.addEventListener('storage', (e) => {
    // e.key === null means localStorage.clear() in another tab.
    if (e.key === DENSITY_STORAGE_KEY || e.key === null) {
      densityState.mode = parseDensityMode(e.newValue)
      apply()
    }
  })
}
