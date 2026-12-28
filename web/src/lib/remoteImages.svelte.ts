/**
 * Shared remote-image settings state (mode + safe senders),
 * loaded from /api/settings and kept in sync when the reader
 * trusts a sender or the settings page saves. Persisted on the
 * server in settings.json; this module is only the live copy.
 */
import { api } from './api'
import { parseRemoteImagesMode, type RemoteImagesMode } from './remoteImages'
import type { SettingsPublic } from './types'

export const remoteImageState = $state<{
  mode: RemoteImagesMode
  safeSenders: string[]
  loaded: boolean
}>({ mode: 'block', safeSenders: [], loaded: false })

export function applyRemoteImageSettings(settings: SettingsPublic) {
  remoteImageState.mode = parseRemoteImagesMode(settings.remoteImagesMode)
  remoteImageState.safeSenders = [...(settings.safeImageSenders ?? [])]
  remoteImageState.loaded = true
}

let loading: Promise<void> | null = null

export function ensureRemoteImageSettings(): Promise<void> {
  if (remoteImageState.loaded) return Promise.resolve()
  if (!loading) {
    loading = api
      .getSettings()
      .then(applyRemoteImageSettings)
      .catch(() => {
        // Keep the safe default (block) if settings cannot load.
        remoteImageState.loaded = true
      })
      .finally(() => {
        loading = null
      })
  }
  return loading
}

/** Persist a new safe-sender list (trust from the reader banner). */
export async function saveSafeImageSenders(safeSenders: string[]): Promise<void> {
  const saved = await api.saveSettings({ safeImageSenders: safeSenders })
  applyRemoteImageSettings(saved)
}
