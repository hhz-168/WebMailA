export type ToastTone = 'success' | 'info' | 'error'

export interface ToastAction {
  label: string
  run: () => void | Promise<void>
}

export interface ToastItem {
  id: number
  message: string
  detail?: string
  tone: ToastTone
  action?: ToastAction
}

let nextId = 1
export const toastItems = $state<ToastItem[]>([])
const timers = new Map<number, ReturnType<typeof setTimeout>>()

export function dismissToast(id: number) {
  const timer = timers.get(id)
  if (timer) {
    clearTimeout(timer)
    timers.delete(id)
  }
  const idx = toastItems.findIndex((t) => t.id === id)
  if (idx >= 0) toastItems.splice(idx, 1)
}

function scheduleDismiss(id: number, ttl: number) {
  const old = timers.get(id)
  if (old) clearTimeout(old)
  timers.delete(id)
  if (ttl > 0) timers.set(id, setTimeout(() => dismissToast(id), ttl))
}

/**
 * Default lifetime: errors stay until dismissed (a failure the user
 * never saw is a failure they cannot act on), undoable toasts get a
 * generous window to click 復原, everything else is brief.
 */
export function defaultToastTtl(tone: ToastTone, hasAction: boolean): number {
  if (tone === 'error') return 0
  if (hasAction) return 10000
  return 3600
}

export function pushToast(
  message: string,
  tone: ToastTone = 'info',
  detail?: string,
  ttl?: number,
  action?: ToastAction
) {
  const lifetime = ttl ?? defaultToastTtl(tone, Boolean(action))
  // Collapse duplicate toasts so repeated clicks stay calm. A repeat
  // refreshes the detail/action and restarts the lifetime instead of
  // keeping the first copy's stale timer.
  const existing = toastItems.find((t) => t.message === message && t.tone === tone)
  if (existing) {
    existing.detail = detail
    if (action) existing.action = action
    scheduleDismiss(existing.id, lifetime)
    return existing.id
  }
  const id = nextId++
  toastItems.push({ id, message, detail, tone, action })
  // Cap the pile, evicting the least valuable first: never drop an
  // undoable or error toast while a plain info toast can go instead.
  while (toastItems.length > 4) {
    const plain = toastItems.findIndex((t) => t.id !== id && !t.action && t.tone !== 'error')
    const idx = plain >= 0 ? plain : toastItems.findIndex((t) => t.id !== id)
    if (idx < 0) break
    dismissToast(toastItems[idx].id)
  }
  scheduleDismiss(id, lifetime)
  return id
}
