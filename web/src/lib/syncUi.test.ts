import { describe, expect, it } from 'vitest'
import { deriveSyncUi } from './syncUi'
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
