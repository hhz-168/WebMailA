/**
 * Sync-folder picker state machine.
 *
 * - unconfigured: account/server/credential incomplete → disabled,
 *   "先完成帳號設定並測試連線成功"
 * - untested: configured but folder list never loaded for this
 *   account identity → disabled until 測試連線/重新整理 succeeds
 * - loading: fetching the list → disabled with spinner
 * - ready: list loaded for the current account identity → checkable.
 *   A failed *refresh* of a still-valid list stays ready (the error is
 *   shown as a banner); disabling every checkbox because a re-query
 *   hiccuped would strand a connected account.
 * - empty: load succeeded for the current identity but the server
 *   returned no folders → disabled with an explicit message, not
 *   "untested" (which would loop test → still untested forever)
 * - error: load failed and no valid list for the current identity →
 *   disabled, error + retry, existing checks kept
 * - stale: account/server fields changed after a successful load →
 *   old list is invalid, must retest; existing checks kept
 */
import { t } from './i18n.svelte'

export type FolderPickerState =
  | 'unconfigured'
  | 'untested'
  | 'loading'
  | 'ready'
  | 'empty'
  | 'error'
  | 'stale'

export interface FolderPickerInput {
  configured: boolean
  loading: boolean
  error: string
  /** Account identity the loaded list belongs to ('' = never loaded). */
  loadedKey: string
  /** Current account identity from the form. */
  currentKey: string
  hasFolders: boolean
}

export function folderPickerState(input: FolderPickerInput): FolderPickerState {
  if (input.loading) return 'loading'
  if (!input.configured) return 'unconfigured'
  const listIsCurrent = input.loadedKey !== '' && input.loadedKey === input.currentKey
  if (listIsCurrent) return input.hasFolders ? 'ready' : 'empty'
  if (input.error) return 'error'
  if (!input.loadedKey) return 'untested'
  return 'stale'
}

export function folderPickerMessage(state: FolderPickerState): string {
  switch (state) {
    case 'unconfigured':
      return t('先完成帳號設定並測試連線成功，才能勾選同步資料夾。')
    case 'untested':
      return t('尚未測試連線：先按「測試連線」或「重新整理清單」成功載入資料夾後，才能勾選。')
    case 'loading':
      return t('正在向伺服器查詢資料夾清單…')
    case 'empty':
      return t('伺服器未回傳任何資料夾，無法勾選同步資料夾；請確認帳號的 IMAP 存取已開啟後重新整理清單。')
    case 'error':
      return t('資料夾清單載入失敗，已勾選的資料夾會保留；修正帳號設定後重試。')
    case 'stale':
      return t('帳號或伺服器設定已變更，舊資料夾清單已失效；請重新測試連線載入新清單（已勾選項目先保留）。')
    case 'ready':
      return ''
  }
}

/** Identity that invalidates a loaded folder list when it changes. */
export function accountIdentityKey(form: {
  email: string
  username: string
  imapHost: string
  imapPort: number
  imapSecurity: string
  authMode: string
  microsoftClientId: string
}): string {
  return [
    form.email.trim().toLowerCase(),
    form.username.trim().toLowerCase(),
    form.imapHost.trim().toLowerCase(),
    Number(form.imapPort) || 0,
    form.imapSecurity,
    form.authMode,
    form.microsoftClientId.trim()
  ].join('|')
}

/**
 * Fold adopted default folders into the dirty-check baseline without
 * absorbing any other unsaved edits. The previous behaviour replaced
 * the whole baseline with the current form, so edits made while the
 * folder list was loading silently became "saved" and closing the
 * dialog discarded them without a prompt.
 */
export function foldFoldersIntoBaseline(
  baselineJson: string,
  folders: string[]
): string {
  if (!baselineJson) return baselineJson
  try {
    const base = JSON.parse(baselineJson) as Record<string, unknown>
    base.imapFolders = [...folders]
    return JSON.stringify(base)
  } catch {
    return baselineJson
  }
}

/**
 * Re-apply unsaved edits on top of a freshly hydrated form. Used when
 * a background completion (OAuth grant landing, disconnect, login
 * start) refreshes settings from the server: fields the user changed
 * since the baseline must survive instead of being silently reset.
 * `password` in the baseline JSON is masked, so a typed password is
 * detected by its presence in the current form, not by comparison.
 */
export function preserveDirtyFields<T extends Record<string, unknown>>(
  baselineJson: string,
  current: T,
  fresh: T
): T {
  if (!baselineJson) return fresh
  let base: Record<string, unknown>
  try {
    base = JSON.parse(baselineJson) as Record<string, unknown>
  } catch {
    return fresh
  }
  const merged: Record<string, unknown> = { ...fresh }
  for (const key of Object.keys(current)) {
    if (key === 'password') {
      if (typeof current.password === 'string' && current.password !== '') {
        merged.password = current.password
      }
      continue
    }
    if (JSON.stringify(base[key]) !== JSON.stringify(current[key])) {
      merged[key] = current[key]
    }
  }
  return merged as T
}

/**
 * Selected folders that no longer exist in the loaded server list
 * (deleted/renamed on the server, or left over from another account).
 * They have no checkbox row, so without surfacing them they would be
 * saved forever with no way to uncheck. INBOX compares
 * case-insensitively, mirroring the backend; other names are exact.
 */
export function orphanSelectedFolders(
  selected: string[],
  serverFolderNames: string[]
): string[] {
  const known = new Set(serverFolderNames)
  const hasInbox = serverFolderNames.some((n) => n.toUpperCase() === 'INBOX')
  return selected.filter(
    (name) =>
      !known.has(name) && !(hasInbox && name.toUpperCase() === 'INBOX')
  )
}
