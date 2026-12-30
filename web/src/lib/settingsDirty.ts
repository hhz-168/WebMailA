/**
 * Unsaved-changes accounting for the settings dialog.
 *
 * Only backend-persisted fields count: appearance preferences
 * (language/theme/density/display/reader view) live in localStorage
 * and apply instantly, so they never appear in a category's field
 * list and never make the form dirty or light a nav dot.
 */

/** Backend-persisted form fields per settings category. */
export const SETTINGS_CATEGORY_FIELDS = {
  account: [
    'name',
    'email',
    'username',
    'password',
    'authMode',
    'microsoftClientId',
    'imapHost',
    'imapPort',
    'imapSecurity',
    'smtpHost',
    'smtpPort',
    'smtpSecurity'
  ],
  sync: ['imapFolder', 'imapFolders', 'syncLimit', 'autoSync', 'pollIntervalSeconds'],
  appearance: [],
  security: ['remoteImagesMode', 'safeImageSenders'],
  data: []
} as const

export type SettingsCategoryId = keyof typeof SETTINGS_CATEGORY_FIELDS

function parseForm(json: string): Record<string, unknown> | null {
  if (!json) return null
  try {
    const value = JSON.parse(json) as unknown
    return value && typeof value === 'object' ? (value as Record<string, unknown>) : null
  } catch {
    return null
  }
}

/**
 * Fields whose current value differs from the baseline snapshot.
 * `pendingSafeSender` is the not-yet-added safe-sender input: typing
 * one counts as one unsaved security change.
 */
export function changedSettingsFields(
  baselineJson: string,
  currentJson: string,
  pendingSafeSender = ''
): Record<SettingsCategoryId, string[]> {
  const changed: Record<SettingsCategoryId, string[]> = {
    account: [],
    sync: [],
    appearance: [],
    security: [],
    data: []
  }
  const base = parseForm(baselineJson)
  const now = parseForm(currentJson)
  if (base && now) {
    for (const category of Object.keys(SETTINGS_CATEGORY_FIELDS) as SettingsCategoryId[]) {
      for (const field of SETTINGS_CATEGORY_FIELDS[category]) {
        if (JSON.stringify(base[field]) !== JSON.stringify(now[field])) {
          changed[category].push(field)
        }
      }
    }
  }
  if (pendingSafeSender.trim()) changed.security.push('newSafeSender')
  return changed
}

/** Total unsaved backend changes across every category. */
export function unsavedSettingsCount(
  baselineJson: string,
  currentJson: string,
  pendingSafeSender = ''
): number {
  const changed = changedSettingsFields(baselineJson, currentJson, pendingSafeSender)
  return Object.values(changed).reduce((sum, fields) => sum + fields.length, 0)
}
