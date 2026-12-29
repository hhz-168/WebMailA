/**
 * Notification center store.
 *
 * Toasts are transient; notifications are the durable record of things
 * that happened while the user was not looking: new mail, calendar
 * invites, sync errors/recovery, send failures, system warnings.
 * Persisted in localStorage (newest first, capped) so a reload keeps
 * them. Rules that keep it quiet:
 *  - successful syncs and the user's own actions never notify;
 *  - a dedupeKey collapses repeats (same sync error, same vault
 *    warning) instead of piling up copies across polls/reloads.
 */
export type NotificationKind =
  | 'mail'
  | 'calendar'
  | 'sync-error'
  | 'sync-recovered'
  | 'send-failed'
  | 'system'

export interface AppNotification {
  id: string
  kind: NotificationKind
  title: string
  detail?: string
  createdAt: number
  read: boolean
  /** Jump target: a thread to open… */
  threadId?: string
  folder?: string
  /** …or the settings dialog. */
  action?: 'settings'
  dedupeKey?: string
}

export const NOTIFICATIONS_STORAGE_KEY = 'webmaila.notifications'
export const NOTIFICATION_CAP = 100
/** A read notification with the same dedupeKey may re-fire after this. */
export const DEDUPE_WINDOW_MS = 60 * 60 * 1000

const KINDS: NotificationKind[] = [
  'mail',
  'calendar',
  'sync-error',
  'sync-recovered',
  'send-failed',
  'system'
]

export function parseNotifications(raw: string | null | undefined): AppNotification[] {
  if (!raw) return []
  try {
    const parsed = JSON.parse(raw) as unknown
    if (!Array.isArray(parsed)) return []
    const out: AppNotification[] = []
    for (const item of parsed) {
      if (!item || typeof item !== 'object') continue
      const n = item as Partial<AppNotification>
      if (typeof n.id !== 'string' || typeof n.title !== 'string') continue
      if (!KINDS.includes(n.kind as NotificationKind)) continue
      out.push({
        id: n.id,
        kind: n.kind as NotificationKind,
        title: n.title,
        detail: typeof n.detail === 'string' ? n.detail : undefined,
        createdAt: typeof n.createdAt === 'number' ? n.createdAt : 0,
        read: n.read === true,
        threadId: typeof n.threadId === 'string' ? n.threadId : undefined,
        folder: typeof n.folder === 'string' ? n.folder : undefined,
        action: n.action === 'settings' ? 'settings' : undefined,
        dedupeKey: typeof n.dedupeKey === 'string' ? n.dedupeKey : undefined
      })
    }
    return out.slice(0, NOTIFICATION_CAP)
  } catch {
    return []
  }
}

/**
 * Insert newest-first with cap eviction. Returns the new list, or null
 * when the dedupeKey says this is a repeat of a still-relevant entry
 * (unread, or read within the dedupe window).
 */
export function insertNotification(
  list: AppNotification[],
  next: AppNotification
): AppNotification[] | null {
  if (next.dedupeKey) {
    const existing = list.find((n) => n.dedupeKey === next.dedupeKey)
    if (existing && (!existing.read || next.createdAt - existing.createdAt < DEDUPE_WINDOW_MS)) {
      return null
    }
  }
  return [next, ...list.filter((n) => n.id !== next.id)].slice(0, NOTIFICATION_CAP)
}

export function unreadCount(list: AppNotification[]): number {
  return list.reduce((sum, n) => sum + (n.read ? 0 : 1), 0)
}

let counter = 0
function nextId(now: number): string {
  counter += 1
  return `n-${now.toString(36)}-${counter.toString(36)}-${Math.random().toString(36).slice(2, 8)}`
}

function load(): AppNotification[] {
  try {
    return parseNotifications(localStorage.getItem(NOTIFICATIONS_STORAGE_KEY))
  } catch {
    return []
  }
}

export const notificationItems = $state<AppNotification[]>(load())

function persist() {
  try {
    localStorage.setItem(NOTIFICATIONS_STORAGE_KEY, JSON.stringify(notificationItems))
  } catch {
    // Quota/private mode: keep working in-memory for this session.
  }
}

export interface NewNotification {
  kind: NotificationKind
  title: string
  detail?: string
  threadId?: string
  folder?: string
  action?: 'settings'
  dedupeKey?: string
}

/** Returns the stored notification, or null when deduped away. */
export function pushNotification(input: NewNotification): AppNotification | null {
  const now = Date.now()
  const item: AppNotification = { ...input, id: nextId(now), createdAt: now, read: false }
  const next = insertNotification(notificationItems, item)
  if (!next) return null
  notificationItems.splice(0, notificationItems.length, ...next)
  persist()
  return item
}

export function markNotificationRead(id: string) {
  const item = notificationItems.find((n) => n.id === id)
  if (item && !item.read) {
    item.read = true
    persist()
  }
}

export function markAllNotificationsRead() {
  let changed = false
  for (const item of notificationItems) {
    if (!item.read) {
      item.read = true
      changed = true
    }
  }
  if (changed) persist()
}

export function clearNotifications() {
  if (notificationItems.length === 0) return
  notificationItems.splice(0, notificationItems.length)
  persist()
}

// Another tab marking things read should not leave this tab's badge
// stale. Storage events fire only in other tabs, so no echo loop.
if (typeof window !== 'undefined') {
  window.addEventListener('storage', (e) => {
    if (e.key !== NOTIFICATIONS_STORAGE_KEY && e.key !== null) return // null = clear() in another tab
    const next = parseNotifications(e.newValue)
    notificationItems.splice(0, notificationItems.length, ...next)
  })
}
