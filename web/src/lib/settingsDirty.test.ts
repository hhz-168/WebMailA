import { describe, expect, it } from 'vitest'
import { changedSettingsFields, unsavedSettingsCount } from './settingsDirty'

const base = {
  name: 'Ken',
  email: 'ken@example.com',
  username: '',
  password: '',
  authMode: 'password',
  microsoftClientId: '',
  imapHost: 'imap.example.com',
  imapPort: 993,
  imapSecurity: 'tls',
  smtpHost: 'smtp.example.com',
  smtpPort: 465,
  smtpSecurity: 'tls',
  imapFolder: 'INBOX',
  imapFolders: ['INBOX'],
  syncLimit: 100,
  autoSync: true,
  pollIntervalSeconds: 120,
  remoteImagesMode: 'block',
  safeImageSenders: []
}
const baseline = JSON.stringify(base)
const current = (patch: Record<string, unknown>) => JSON.stringify({ ...base, ...patch })

describe('settingsDirty', () => {
  it('counts nothing when the form matches the baseline', () => {
    expect(unsavedSettingsCount(baseline, baseline)).toBe(0)
    expect(changedSettingsFields(baseline, baseline)).toEqual({
      account: [],
      sync: [],
      appearance: [],
      security: [],
      data: []
    })
  })

  it('groups changed backend fields by category', () => {
    const changed = changedSettingsFields(
      baseline,
      current({
        name: 'Ken2',
        syncLimit: 500,
        imapFolders: ['INBOX', 'Archive'],
        pollIntervalSeconds: 30
      })
    )
    expect(changed.account).toEqual(['name'])
    expect(changed.sync).toEqual(['imapFolders', 'syncLimit', 'pollIntervalSeconds'])
    expect(changed.appearance).toEqual([])
    expect(changed.data).toEqual([])
  })

  it('counts a typed-but-not-added safe sender as one security change', () => {
    expect(unsavedSettingsCount(baseline, baseline, 'bank@example.com')).toBe(1)
    expect(changedSettingsFields(baseline, baseline, '  ').security).toEqual([])
  })

  it('treats a masked new password as a change', () => {
    expect(changedSettingsFields(baseline, current({ password: '•' })).account).toEqual([
      'password'
    ])
  })

  it('returns zero before settings load or on malformed snapshots', () => {
    expect(unsavedSettingsCount('', current({ name: 'x' }))).toBe(0)
    expect(unsavedSettingsCount(baseline, 'not json')).toBe(0)
  })
})
