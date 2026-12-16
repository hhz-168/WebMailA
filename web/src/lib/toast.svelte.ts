export type ToastTone = 'success' | 'info' | 'error'

export interface ToastItem {
  id: number
  message: string
  detail?: string
  tone: ToastTone
}

let nextId = 1
export const toastItems = $state<ToastItem[]>([])

export function dismissToast(id: number) {
  const idx = toastItems.findIndex((t) => t.id === id)
  if (idx >= 0) toastItems.splice(idx, 1)
}

export function pushToast(message: string, tone: ToastTone = 'info', detail?: string, ttl = 3600) {
  const id = nextId++
  // Collapse duplicate toasts so repeated clicks stay calm.
  const existing = toastItems.find((t) => t.message === message && t.tone === tone)
  if (existing) {
    existing.detail = detail
    return existing.id
  }
  toastItems.push({ id, message, detail, tone })
  if (toastItems.length > 4) toastItems.shift()
  if (ttl > 0) {
    setTimeout(() => dismissToast(id), ttl)
  }
  return id
}
