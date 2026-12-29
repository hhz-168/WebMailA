import { describe, expect, it } from 'vitest'
import { deriveSyncUi, syncTimeoutMessage, syncWaitText, SYNC_WAIT_TIMEOUT_MS } from './syncUi'
import type { SyncStatus } from './types'

function status(partial: Partial<SyncStatus>): SyncStatus {
  return {
    enabled: true,
    state: 'idle',
    folder: 'INBOX',
    lastSyncAt: '2026-12-27T05:00:00Z',
    lastAdded: 0,
    lastError: null,
    folders: [],
    ...partial
  }
}

describe('deriveSyncUi', () => {
  it('shows synced only for a healthy idle sync', () => {
    expect(deriveSyncUi({ status: status({}), pollFailed: false, connection: 'online' }).kind).toBe('ok')
  })
  it('shows syncing while syncing or connecting', () => {
    expect(deriveSyncUi({ status: status({ state: 'syncing' }), pollFailed: false, connection: 'online' }).label).toBe('同步中…')
    expect(deriveSyncUi({ status: status({ state: 'connecting' }), pollFailed: false, connection: 'online' }).kind).toBe('syncing')
  })
  it('shows the real error for error and backoff states', () => {
    const ui = deriveSyncUi({ status: status({ state: 'backoff', lastError: 'IMAP timeout' }), pollFailed: false, connection: 'online' })
    expect(ui.kind).toBe('error')
    expect(ui.detail).toContain('IMAP timeout')
    expect(deriveSyncUi({ status: status({ state: 'error' }), pollFailed: false, connection: 'online' }).kind).toBe('error')
  })
  it('surfaces a per-folder error even when overall state is idle', () => {
    const ui = deriveSyncUi({
      status: status({ folders: [{ folder: 'INBOX', state: 'error', mode: 'idle', lastSyncAt: null, lastAdded: 0, lastError: 'auth failed' }] }),
      pollFailed: false,
      connection: 'online'
    })
    expect(ui.kind).toBe('error')
    expect(ui.detail).toContain('auth failed')
  })
  it('poll failure means backend offline, never synced', () => {
    expect(deriveSyncUi({ status: status({}), pollFailed: true, connection: 'online' }).label).toBe('後端離線')
    expect(deriveSyncUi({ status: null, pollFailed: false, connection: 'offline' }).kind).toBe('offline')
  })
  it('disabled sync is local mode, not an error', () => {
    expect(deriveSyncUi({ status: status({ enabled: false, state: 'disabled' }), pollFailed: false, connection: 'online' }).kind).toBe('local')
    expect(deriveSyncUi({ status: null, pollFailed: false, connection: 'online' }).kind).toBe('local')
  })
})

describe('manual sync wait', () => {
  it('shows elapsed seconds and the folders currently syncing', () => {
    const text = syncWaitText(42, status({
      state: 'syncing',
      folders: [
        { folder: 'INBOX', state: 'syncing', mode: 'idle', lastSyncAt: null, lastAdded: 0, lastError: null },
        { folder: 'Junk', state: 'idle', mode: 'poll', lastSyncAt: null, lastAdded: 0, lastError: null }
      ]
    }))
    expect(text).toContain('已等待 42 秒')
    expect(text).toContain('INBOX')
    expect(text).not.toContain('Junk')
  })
  it('falls back to overall state and pending flag ops', () => {
    expect(syncWaitText(5, status({ pendingFlagOps: 14 }))).toContain('14 項旗標待同步')
    expect(syncWaitText(5, null)).toBe('正在同步收信…已等待 5 秒')
  })
  it('timeout message says the backend may still be syncing and the dialog can close', () => {
    expect(SYNC_WAIT_TIMEOUT_MS).toBe(180_000)
    const msg = syncTimeoutMessage(180)
    expect(msg).toContain('後端可能仍在同步')
    expect(msg).toContain('可關閉設定')
  })
})
