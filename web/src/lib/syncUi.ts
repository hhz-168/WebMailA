import type { SyncStatus } from './types'

/**
 * Truthful sync pill state. The TopBar used to show "Markdown 已同步"
 * whenever the bootstrap had loaded, even while IMAP sync was erroring,
 * backing off, or the status poll itself was failing. This maps the
 * real sync state (plus poll failure) to what the pill may claim.
 */
export type SyncUiKind = 'ok' | 'syncing' | 'error' | 'offline' | 'local'

export interface SyncUi {
  kind: SyncUiKind
  label: string
  detail: string
}

export function deriveSyncUi(input: {
  status: SyncStatus | null
  pollFailed: boolean
  connection: 'online' | 'offline'
}): SyncUi {
  const { status, pollFailed, connection } = input
  if (pollFailed || connection === 'offline') {
    return { kind: 'offline', label: '後端離線', detail: '無法連線到 WebMailA 後端，同步狀態未知' }
  }
  if (!status || !status.enabled || status.state === 'disabled') {
    return { kind: 'local', label: 'Markdown 已同步', detail: '本機模式：郵件以 Markdown 存在郵件庫（尚未設定 IMAP 同步）' }
  }
  switch (status.state) {
    case 'syncing':
    case 'connecting':
      return { kind: 'syncing', label: '同步中…', detail: '正在與郵件伺服器同步' }
    case 'error':
    case 'backoff': {
      const folderError = status.folders?.find((f) => f.lastError)?.lastError
      return {
        kind: 'error',
        label: '同步錯誤',
        detail: status.lastError || folderError || '同步失敗，稍後會自動重試'
      }
    }
    default: {
      // idle (or an unknown future state): only claim synced when no
      // error is recorded; a stale lastError with idle means the last
      // attempt failed and nothing has succeeded since.
      const folderError = status.folders?.find(
        (f) => f.state === 'error' || f.state === 'backoff'
      )
      if (folderError) {
        return {
          kind: 'error',
          label: '同步錯誤',
          detail: folderError.lastError || status.lastError || '同步失敗，稍後會自動重試'
        }
      }
      return {
        kind: 'ok',
        label: 'Markdown 已同步',
        detail: status.lastSyncAt ? `上次同步：${status.lastSyncAt}` : 'IMAP 同步正常'
      }
    }
  }
}

/** How long the settings dialog waits for a manual sync before it
 * stops waiting (the backend sync itself keeps running). */
export const SYNC_WAIT_TIMEOUT_MS = 180_000

const SYNC_STATE_LABELS: Record<string, string> = {
  syncing: '同步中',
  connecting: '連線中',
  idle: '已連線，等待新信',
  backoff: '連線失敗，稍後自動重連',
  error: '同步錯誤',
  disabled: '即時推播已停用'
}

/**
 * Progress line while waiting for a manual sync: elapsed seconds plus
 * which folders the backend currently reports as syncing (from the
 * existing 5s status poll), so a long multi-folder sync never looks
 * like a hang.
 */
export function syncWaitText(elapsedSec: number, status: SyncStatus | null): string {
  const base = `正在同步收信…已等待 ${Math.max(0, Math.floor(elapsedSec))} 秒`
  const active = (status?.folders ?? [])
    .filter((f) => f.state === 'syncing' || f.state === 'connecting')
    .map((f) => f.folder)
  if (active.length > 0) return `${base}，同步中：${active.join('、')}`
  if (status) {
    const label = SYNC_STATE_LABELS[status.state] ?? status.state
    const pending =
      (status.pendingFlagOps ?? 0) > 0 ? `，${status.pendingFlagOps} 項旗標待同步` : ''
    return `${base}，目前狀態：${label}${pending}`
  }
  return base
}

/** Shown when the dialog stops waiting for a manual sync. */
export function syncTimeoutMessage(timeoutSec: number): string {
  return `等待同步超過 ${timeoutSec} 秒，已停止等待；後端可能仍在同步，狀態會自動更新，可關閉設定`
}
