/**
 * Cross-tab mutation sync.
 *
 * Two tabs on the same mailbox used to diverge silently: tab A deletes
 * or moves a thread, tab B keeps showing (and operating on) the stale
 * copy until a manual refresh or the next IDLE poll noticed. Every
 * successful mutating API call now broadcasts a tiny "mailbox changed"
 * note; other tabs debounce-refresh their list/reader from it.
 *
 * Transport is BroadcastChannel where available, plus a localStorage
 * write as fallback (older webviews). Both can fire for the same
 * message in a receiving tab, so receivers dedupe by message id, and
 * the sender never receives its own note (BroadcastChannel does not
 * echo to the sender, and `storage` events do not fire in the tab
 * that wrote). The sender id is still checked defensively.
 */

export type MutationKind =
  | 'bulk'
  | 'move'
  | 'label'
  | 'folder'
  | 'settings'
  | 'send'
  | 'draft'
  | 'sync'
  | 'mail'

export interface MutationNote {
  id: string
  sender: string
  kind: MutationKind
  at: number
}

const CHANNEL_NAME = 'webmaila.mutations'
const STORAGE_KEY = 'webmaila.mutation'

const tabId =
  typeof crypto !== 'undefined' && 'randomUUID' in crypto
    ? crypto.randomUUID()
    : `tab-${Math.random().toString(36).slice(2)}-${Date.now()}`

export function ownTabId(): string {
  return tabId
}

/**
 * Classify an API request: returns the mutation kind for calls that
 * change mailbox state, or null for reads and for calls that must not
 * trigger a refresh elsewhere (connection test, folder discovery).
 */
export function mutationKindFor(method: string | undefined, path: string): MutationKind | null {
  const verb = (method ?? 'GET').toUpperCase()
  if (verb === 'GET' || verb === 'HEAD') return null
  const clean = path.split('?')[0]
  if (clean === '/api/emails/bulk' || clean === '/api/emails/bulk-query') return 'bulk'
  if (clean === '/api/emails/move-to-folder') return 'move'
  if (clean === '/api/emails/send' || clean.endsWith('/forward-original')) return 'send'
  if (clean === '/api/emails/draft') return 'draft'
  if (clean.endsWith('/rsvp')) return 'mail'
  if (clean.startsWith('/api/labels')) return 'label'
  // POST /api/imap/folders alone is read-only discovery; only the
  // create/rename/delete sub-paths mutate.
  if (/^\/api\/imap\/folders\/(create|rename|delete)$/.test(clean)) return 'folder'
  if (clean === '/api/settings') return 'settings'
  if (clean === '/api/sync') return 'sync'
  return null
}

let channel: BroadcastChannel | null | undefined

function getChannel(): BroadcastChannel | null {
  if (channel !== undefined) return channel
  try {
    channel = typeof BroadcastChannel !== 'undefined' ? new BroadcastChannel(CHANNEL_NAME) : null
  } catch {
    channel = null
  }
  return channel
}

/** Announce a completed mutation to other tabs. Never throws. */
export function broadcastMutation(kind: MutationKind): void {
  const note: MutationNote = {
    id: `${tabId}:${Date.now()}:${Math.random().toString(36).slice(2, 8)}`,
    sender: tabId,
    kind,
    at: Date.now()
  }
  try {
    getChannel()?.postMessage(note)
  } catch {
    // channel closed mid-teardown; the storage fallback below still runs
  }
  try {
    localStorage.setItem(STORAGE_KEY, JSON.stringify(note))
  } catch {
    // storage unavailable (private mode quota etc.): BroadcastChannel
    // alone still covers modern browsers
  }
}

export function parseMutationNote(raw: unknown): MutationNote | null {
  if (!raw || typeof raw !== 'object') return null
  const note = raw as Partial<MutationNote>
  if (typeof note.id !== 'string' || typeof note.sender !== 'string') return null
  if (typeof note.kind !== 'string') return null
  return note as MutationNote
}

/**
 * Coalesces a burst of notes into one callback after `delayMs` of
 * quiet, deduping ids already seen (the same note can arrive via
 * both transports). Pure apart from the injected timers, so the
 * debounce/dedupe behaviour is unit-testable.
 */
export function createMutationCoalescer(
  delayMs: number,
  onFlush: (kinds: MutationKind[]) => void,
  timers: {
    setTimeout: (fn: () => void, ms: number) => unknown
    clearTimeout: (handle: unknown) => void
  } = {
    setTimeout: (fn, ms) => setTimeout(fn, ms),
    clearTimeout: (handle) => clearTimeout(handle as ReturnType<typeof setTimeout>)
  }
): { push: (note: MutationNote) => void; dispose: () => void } {
  const seen = new Set<string>()
  let pending: MutationKind[] = []
  let handle: unknown = null

  function flush() {
    handle = null
    const kinds = [...new Set(pending)]
    pending = []
    if (kinds.length > 0) onFlush(kinds)
  }

  return {
    push(note) {
      if (note.sender === tabId) return
      if (seen.has(note.id)) return
      seen.add(note.id)
      // Bound the dedupe memory; ids are unique per mutation and a
      // redelivery only happens within milliseconds via the 2nd transport.
      if (seen.size > 200) seen.clear()
      pending.push(note.kind)
      if (handle !== null) timers.clearTimeout(handle)
      handle = timers.setTimeout(flush, delayMs)
    },
    dispose() {
      if (handle !== null) timers.clearTimeout(handle)
      handle = null
      pending = []
    }
  }
}

/**
 * Subscribe to mutations from other tabs. The handler receives the
 * coalesced kinds once per burst. Returns an unsubscribe function.
 */
export function subscribeMutations(
  onMutations: (kinds: MutationKind[]) => void,
  delayMs = 300
): () => void {
  const coalescer = createMutationCoalescer(delayMs, onMutations)
  const ch = getChannel()
  const onMessage = (event: MessageEvent) => {
    const note = parseMutationNote(event.data)
    if (note) coalescer.push(note)
  }
  const onStorage = (event: StorageEvent) => {
    if (event.key !== STORAGE_KEY || !event.newValue) return
    try {
      const note = parseMutationNote(JSON.parse(event.newValue))
      if (note) coalescer.push(note)
    } catch {
      // malformed payload from an older build; ignore
    }
  }
  ch?.addEventListener('message', onMessage)
  if (typeof window !== 'undefined') window.addEventListener('storage', onStorage)
  return () => {
    coalescer.dispose()
    ch?.removeEventListener('message', onMessage)
    if (typeof window !== 'undefined') window.removeEventListener('storage', onStorage)
  }
}
