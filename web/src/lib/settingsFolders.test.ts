import { describe, expect, it } from 'vitest'
import { accountIdentityKey, folderPickerState } from './settingsFolders'
import { MAIL_PRESETS, matchPreset } from './presets'

const base = {
  configured: true,
  loading: false,
  error: '',
  loadedKey: 'k1',
  currentKey: 'k1',
  hasFolders: true
}

describe('folderPickerState', () => {
  it('covers unconfigured/untested/loading/ready/error/stale', () => {
    expect(folderPickerState({ ...base, configured: false })).toBe('unconfigured')
    expect(folderPickerState({ ...base, loadedKey: '' })).toBe('untested')
    expect(folderPickerState({ ...base, loading: true })).toBe('loading')
    expect(folderPickerState(base)).toBe('ready')
    expect(folderPickerState({ ...base, error: 'boom' })).toBe('error')
    expect(folderPickerState({ ...base, currentKey: 'k2' })).toBe('stale')
  })

  it('identity changes with server/account but not display name', () => {
    const form = {
      email: 'a@example.com',
      username: '',
      imapHost: 'imap.example.com',
      imapPort: 993,
      imapSecurity: 'tls',
      authMode: 'password',
      microsoftClientId: ''
    }
    expect(accountIdentityKey(form)).not.toBe(
      accountIdentityKey({ ...form, imapHost: 'imap.other.com' })
    )
    expect(accountIdentityKey(form)).toBe(
      accountIdentityKey({ ...form, email: ' A@Example.com ' })
    )
  })
})

describe('MAIL_PRESETS', () => {
  it('has verified hosts for every provider incl 126/263/custom', () => {
    const byId = Object.fromEntries(MAIL_PRESETS.map((p) => [p.id, p]))
    expect(byId['gmail'].imapHost).toBe('imap.gmail.com')
    expect(byId['outlook-personal'].smtpHost).toBe('smtp-mail.outlook.com')
    expect(byId['outlook-personal'].authMode).toBe('microsoftOAuth2')
    expect(byId['microsoft365'].smtpHost).toBe('smtp.office365.com')
    expect(byId['microsoft365'].hint).toContain('僅支援個人帳號')
    expect(byId['126'].imapHost).toBe('imap.126.com')
    expect(byId['263-cn'].imapHost).toBe('imap.263.net')
    expect(byId['263-global'].imapHost).toBe('imapw.263.net')
    expect(byId['263-global'].smtpHost).toBe('smtpw.263.net')
    expect(byId['custom']).toBeTruthy()
    for (const p of MAIL_PRESETS) expect(p.hint.length).toBeGreaterThan(10)
  })

  it('matches a filled form back to its preset', () => {
    expect(
      matchPreset({
        imapHost: 'imap.qq.com',
        imapPort: 993,
        smtpHost: 'smtp.qq.com',
        smtpPort: 465
      })?.id
    ).toBe('qq')
    expect(
      matchPreset({ imapHost: '', imapPort: 993, smtpHost: '', smtpPort: 465 })
    ).toBeNull()
  })
})
