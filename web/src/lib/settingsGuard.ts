/**
 * Save-time guard for the settings dialog: if the most recent
 * connection test failed, saving must warn first instead of silently
 * persisting a configuration that is known not to work. Pure logic so
 * the stale/acknowledged transitions are unit-testable.
 */

import { currentLocale, t, translateServerError } from './i18n.svelte'

export interface ProtocolCheckLike {
  ok: boolean
  skipped?: boolean
  message: string
}

export interface TestGuardState {
  /** Result of the last completed test, if any. */
  result: { imap: ProtocolCheckLike; smtp: ProtocolCheckLike } | null
  /** The last test attempt threw instead of returning a result. */
  testError: string
  /** Form fields changed after that test, so its result is stale. */
  stale: boolean
  /** User already confirmed saving despite this exact failure. */
  acknowledged: boolean
}

/** Labels of the protocols that failed (skipped does not count). */
export function failedProtocols(
  result: TestGuardState['result']
): Array<{ label: string; message: string }> {
  if (!result) return []
  const failed: Array<{ label: string; message: string }> = []
  if (!result.imap.ok && !result.imap.skipped)
    failed.push({ label: t('IMAP 收信'), message: translateServerError(result.imap.message) })
  if (!result.smtp.ok && !result.smtp.skipped)
    failed.push({ label: t('SMTP 寄信'), message: translateServerError(result.smtp.message) })
  return failed
}

export function testFailed(state: TestGuardState): boolean {
  return failedProtocols(state.result).length > 0 || state.testError.length > 0
}

/**
 * Confirmation text to show before saving, or null when saving may
 * proceed without asking (no test yet, test passed, or the user
 * already confirmed this failure and nothing changed since).
 */
export function saveWarning(state: TestGuardState): string | null {
  if (state.acknowledged || !testFailed(state)) return null
  const failed = failedProtocols(state.result)
  const cjk = ['zh-TW', 'zh-CN', 'ja'].includes(currentLocale())
  const bullet = cjk ? '・' : '- '
  const colon = cjk ? '：' : ': '
  const detail =
    failed.length > 0
      ? failed.map((f) => `${bullet}${f.label}${colon}${f.message}`).join('\n')
      : `${bullet}${translateServerError(state.testError)}`
  if (state.stale) {
    return (
      t('上次連線測試失敗，之後你又改了設定，但還沒有重新測試：') +
      `\n${detail}\n\n` +
      t('建議先按「測試連線」確認新設定。仍要直接儲存嗎？')
    )
  }
  return (
    t('最近一次連線測試失敗：') +
    `\n${detail}\n\n` +
    t('儲存後收信／寄信可能無法正常運作。仍要儲存這組設定嗎？')
  )
}
