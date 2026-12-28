/**
 * Sync-folder picker state machine.
 *
 * - unconfigured: account/server/credential incomplete → disabled,
 *   "先完成帳號設定並測試連線成功"
 * - untested: configured but folder list never loaded for this
 *   account identity → disabled until 測試連線/重新整理 succeeds
 * - loading: fetching the list → disabled with spinner
 * - ready: list loaded for the current account identity → checkable
 * - error: load failed → disabled, error + retry, existing checks kept
 * - stale: account/server fields changed after a successful load →
 *   old list is invalid, must retest; existing checks kept
 */
export type FolderPickerState =
  | 'unconfigured'
  | 'untested'
  | 'loading'
  | 'ready'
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
  if (!input.configured) return 'unconfigured'
  if (input.loading) return 'loading'
  if (input.error) return 'error'
  if (!input.loadedKey) return 'untested'
  if (input.loadedKey !== input.currentKey) return 'stale'
  return input.hasFolders ? 'ready' : 'untested'
}

export function folderPickerMessage(state: FolderPickerState): string {
  switch (state) {
    case 'unconfigured':
      return '先完成帳號設定並測試連線成功，才能勾選同步資料夾。'
    case 'untested':
      return '尚未測試連線：先按「測試連線」或「重新整理清單」成功載入資料夾後，才能勾選。'
    case 'loading':
      return '正在向伺服器查詢資料夾清單…'
    case 'error':
      return '資料夾清單載入失敗，已勾選的資料夾會保留；修正帳號設定後重試。'
    case 'stale':
      return '帳號或伺服器設定已變更，舊資料夾清單已失效；請重新測試連線載入新清單（已勾選項目先保留）。'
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
