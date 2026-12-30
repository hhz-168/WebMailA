/**
 * Mail list display mode: conversations grouped by thread (the
 * historical default) or every message as its own row.
 *
 * Mirrors density.svelte.ts / readerView.svelte.ts: persisted in
 * localStorage, applied immediately (App re-queries the list with
 * `mode=single`), and kept in sync across tabs via the storage
 * event. A missing/invalid stored value falls back to conversation
 * mode, so existing users see no change until they opt in.
 */
import { t } from './i18n.svelte'
import type { DisplayMode } from './types'

export type { DisplayMode }

export const DISPLAY_MODE_STORAGE_KEY = 'webmaila.displayMode'

export function parseDisplayMode(raw: string | null | undefined): DisplayMode {
  return raw === 'single' ? 'single' : 'thread'
}

function readStoredMode(): DisplayMode {
  try {
    return parseDisplayMode(localStorage.getItem(DISPLAY_MODE_STORAGE_KEY))
  } catch {
    return 'thread'
  }
}

export const displayModeState = $state<{ mode: DisplayMode }>({ mode: 'thread' })

export function setDisplayMode(mode: DisplayMode) {
  displayModeState.mode = mode
  try {
    localStorage.setItem(DISPLAY_MODE_STORAGE_KEY, mode)
  } catch {
    // Private mode / quota: the choice still applies for this session.
  }
}

let initialized = false

/** Call once from main.ts before mounting the app. */
export function initDisplayMode() {
  if (initialized) return
  initialized = true
  displayModeState.mode = readStoredMode()
  if (typeof window === 'undefined') return
  window.addEventListener('storage', (e) => {
    // e.key === null means localStorage.clear() in another tab.
    if (e.key === DISPLAY_MODE_STORAGE_KEY || e.key === null) {
      displayModeState.mode = parseDisplayMode(e.newValue)
    }
  })
}

/** Count wording that matches what a row is in this mode. */
export function unitCount(mode: DisplayMode, n: number): string {
  if (mode === 'single') return n === 1 ? t('1 封郵件') : t('{n} 封郵件', { n })
  return n === 1 ? t('1 個對話') : t('{n} 個對話', { n })
}
