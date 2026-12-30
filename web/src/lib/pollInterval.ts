/**
 * Poll interval options for folders beyond the IDLE cap (and the IDLE
 * fallback catch-up). Mirrors the backend contract in
 * crates/webmail-core/src/settings.rs (POLL_INTERVAL_OPTIONS_SECS):
 * only these values are accepted, anything else means the 120s
 * default that pre-option settings used.
 */

export const POLL_INTERVAL_OPTIONS_SECONDS = [30, 60, 120, 300, 600] as const

export const DEFAULT_POLL_INTERVAL_SECONDS = 120

/** Coerce an API/form value to a valid option (default when unknown). */
export function normalizePollIntervalSeconds(value: unknown): number {
  const secs = Number(value)
  return (POLL_INTERVAL_OPTIONS_SECONDS as readonly number[]).includes(secs)
    ? secs
    : DEFAULT_POLL_INTERVAL_SECONDS
}

/** Traditional-Chinese source key for an option's label (i18n key). */
export function pollIntervalLabelKey(value: unknown): string {
  switch (normalizePollIntervalSeconds(value)) {
    case 30:
      return '30 秒'
    case 60:
      return '1 分鐘'
    case 300:
      return '5 分鐘'
    case 600:
      return '10 分鐘'
    default:
      return '2 分鐘（預設）'
  }
}
