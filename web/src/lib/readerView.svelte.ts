/**
 * Reader body view preference: original HTML for people,
 * Markdown as the hidden search/AI data layer.
 *
 * Default is HTML (Ken 2026-12-28): mail with an HTML part opens
 * in the faithful layout; Markdown stays one toggle away and is
 * what search/AI consume. A stored choice is always respected —
 * only a missing/invalid value falls back to the HTML default.
 * Plain-text mail has no HTML part and always renders Markdown
 * regardless of this preference.
 */
export type ReaderView = 'markdown' | 'html'

/** Reader surface: normal message cards vs the raw .md file on disk. */
export type ReaderTab = 'message' | 'markdown'

/**
 * The one merged display switch in the subject row. HTML/Markdown are
 * rendered-body views; 'raw' is the .md file itself (front matter
 * included). They are three distinct presentations, not two toggles.
 */
export type ReaderDisplayMode = 'html' | 'markdown' | 'raw'

export function resolveReaderDisplayMode(
  tab: ReaderTab,
  view: ReaderView,
  htmlAvailable: boolean
): ReaderDisplayMode {
  if (tab === 'markdown') return 'raw'
  // Plain-text mail has no HTML part: Markdown is the effective view
  // even when the global preference is HTML.
  return view === 'html' && htmlAvailable ? 'html' : 'markdown'
}

export const READER_VIEW_STORAGE_KEY = 'webmaila.readerView'

export function parseReaderView(raw: string | null | undefined): ReaderView {
  return raw === 'markdown' || raw === 'html' ? raw : 'html'
}

function readStoredView(): ReaderView {
  try {
    return parseReaderView(localStorage.getItem(READER_VIEW_STORAGE_KEY))
  } catch {
    return 'html'
  }
}

export const readerViewState = $state<{ view: ReaderView }>({ view: 'html' })

export function setReaderViewPref(view: ReaderView) {
  readerViewState.view = view
  try {
    localStorage.setItem(READER_VIEW_STORAGE_KEY, view)
  } catch {
    // Private mode / quota: the choice still applies this session.
  }
}

let initialized = false

/** Call once from main.ts before mounting the app. */
export function initReaderView() {
  if (initialized) return
  initialized = true
  readerViewState.view = readStoredView()
  if (typeof window === 'undefined') return
  window.addEventListener('storage', (e) => {
    if (e.key === READER_VIEW_STORAGE_KEY || e.key === null) { // null = clear() in another tab
      readerViewState.view = parseReaderView(e.newValue)
    }
  })
}
