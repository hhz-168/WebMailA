import { t } from './i18n.svelte'

/**
 * App-wide replacement for window.confirm: a styled, focus-trapped
 * dialog (ConfirmDialog.svelte, mounted once in App) with the same
 * call shape — `if (!(await confirmDialog('…'))) return`.
 *
 * Requests queue: a second confirm asked while one is open waits its
 * turn instead of replacing (and silently resolving) the first.
 */

export interface ConfirmOptions {
  title?: string
  message: string
  confirmLabel?: string
  cancelLabel?: string
  /** Destructive action: red confirm button, initial focus on 取消. */
  danger?: boolean
}

export interface ConfirmRequest extends Required<Omit<ConfirmOptions, 'danger'>> {
  danger: boolean
}

interface Queued {
  request: ConfirmRequest
  resolve: (ok: boolean) => void
}

export const confirmState = $state<{ current: ConfirmRequest | null }>({ current: null })

const queue: Queued[] = []
let active: Queued | null = null

export function confirmDialog(options: ConfirmOptions | string): Promise<boolean> {
  const opts = typeof options === 'string' ? { message: options } : options
  const request: ConfirmRequest = {
    title: opts.title ?? t('請確認'),
    message: opts.message,
    confirmLabel: opts.confirmLabel ?? t('確定'),
    cancelLabel: opts.cancelLabel ?? t('取消'),
    danger: opts.danger ?? false
  }
  return new Promise<boolean>((resolve) => {
    queue.push({ request, resolve })
    pump()
  })
}

function pump() {
  if (active || queue.length === 0) return
  active = queue.shift()!
  confirmState.current = active.request
}

/** Called by ConfirmDialog when the user picks 確定/取消/Esc/backdrop. */
export function settleConfirm(ok: boolean) {
  if (!active) return
  const done = active
  active = null
  confirmState.current = null
  done.resolve(ok)
  pump()
}
