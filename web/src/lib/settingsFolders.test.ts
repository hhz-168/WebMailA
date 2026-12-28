import { describe, expect, it } from 'vitest'
import {
  accountIdentityKey,
  foldFoldersIntoBaseline,
  folderPickerMessage,
  folderPickerState,
  orphanSelectedFolders,
  preserveDirtyFields
} from './settingsFolders'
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
  it('covers unconfigured/untested/loading/ready/error/stale/empty', () => {
    expect(folderPickerState({ ...base, configured: false, loadedKey: '' })).toBe('unconfigured')
    expect(folderPickerState({ ...base, loadedKey: '' })).toBe('untested')
    expect(folderPickerState({ ...base, loading: true })).toBe('loading')
    expect(folderPickerState(base)).toBe('ready')
    // Error only blocks when there is no valid list for this identity.
    expect(folderPickerState({ ...base, loadedKey: '', error: 'boom' })).toBe('error')
    expect(folderPickerState({ ...base, currentKey: 'k2', error: 'boom' })).toBe('error')
    expect(folderPickerState({ ...base, currentKey: 'k2' })).toBe('stale')
    expect(folderPickerState({ ...base, hasFolders: false })).toBe('empty')
  })

  it('a failed refresh keeps a still-valid loaded list checkable', () => {
    // Regression: refresh hiccup disabled every checkbox of a
    // connected account, and editing away and back stayed in error.
    expect(folderPickerState({ ...base, error: 'network down' })).toBe('ready')
    expect(folderPickerState({ ...base, error: 'network down', hasFolders: false })).toBe('empty')
  })

  it('loading wins over a transient unconfigured while fields are edited', () => {
    expect(folderPickerState({ ...base, configured: false, loading: true })).toBe('loading')
  })

  it('every state has a message except ready', () => {
    for (const state of ['unconfigured', 'untested', 'loading', 'empty', 'error', 'stale'] as const) {
      expect(folderPickerMessage(state).length).toBeGreaterThan(5)
    }
    expect(folderPickerMessage('ready')).toBe('')
    expect(folderPickerMessage('empty')).toContain('未回傳')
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
    expect(accountIdentityKey(form)).not.toBe(
      accountIdentityKey({ ...form, imapPort: 143 })
    )
    expect(accountIdentityKey(form)).not.toBe(
      accountIdentityKey({ ...form, authMode: 'microsoftOAuth2' })
    )
    expect(accountIdentityKey(form)).toBe(
      accountIdentityKey({ ...form, email: ' A@Example.com ' })
    )
  })
})

describe('foldFoldersIntoBaseline', () => {
  it('folds only the folder selection, keeping other edits dirty', () => {
    const baseline = JSON.stringify({ name: 'Old', imapFolders: [], syncLimit: 100 })
    const folded = foldFoldersIntoBaseline(baseline, ['INBOX', 'Sent'])
    expect(JSON.parse(folded)).toEqual({
      name: 'Old',
      imapFolders: ['INBOX', 'Sent'],
      syncLimit: 100
    })
    // A name edited while folders loaded must not compare clean.
    const form = { name: 'Edited while loading', imapFolders: ['INBOX', 'Sent'], syncLimit: 100 }
    expect(JSON.stringify(form)).not.toBe(folded)
  })

  it('tolerates empty/invalid baselines', () => {
    expect(foldFoldersIntoBaseline('', ['INBOX'])).toBe('')
    expect(foldFoldersIntoBaseline('not json', ['INBOX'])).toBe('not json')
  })
})

describe('preserveDirtyFields', () => {
  const baseline = JSON.stringify({
    name: 'Old',
    email: 'a@example.com',
    password: '',
    imapFolders: ['INBOX'],
    syncLimit: 100
  })
  const fresh = {
    name: 'Old',
    email: 'a@example.com',
    password: '',
    imapFolders: ['INBOX'],
    syncLimit: 100
  }

  it('keeps unsaved edits across a background hydrate', () => {
    const current = { ...fresh, name: 'Edited', syncLimit: 200, imapFolders: ['INBOX', 'Sent'] }
    expect(preserveDirtyFields(baseline, current, fresh)).toEqual(current)
  })

  it('keeps a typed password but not an empty one', () => {
    expect(preserveDirtyFields(baseline, { ...fresh, password: 'typed' }, fresh).password).toBe('typed')
    expect(preserveDirtyFields(baseline, fresh, { ...fresh, password: '' }).password).toBe('')
  })

  it('clean form hydrates to the fresh values', () => {
    const next = { ...fresh, email: 'b@example.com' }
    expect(preserveDirtyFields(baseline, fresh, next)).toEqual(next)
    expect(preserveDirtyFields('', fresh, next)).toEqual(next)
  })
})

describe('orphanSelectedFolders', () => {
  it('surfaces selections missing from the server list', () => {
    expect(
      orphanSelectedFolders(['INBOX', 'Gone', 'Work'], ['INBOX', 'Work', 'Sent'])
    ).toEqual(['Gone'])
  })

  it('INBOX folds case, other folders are exact', () => {
    expect(orphanSelectedFolders(['inbox'], ['INBOX'])).toEqual([])
    expect(orphanSelectedFolders(['work'], ['Work'])).toEqual(['work'])
    expect(orphanSelectedFolders([], ['INBOX'])).toEqual([])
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

  it('every preset states host/port/encryption/auth explicitly', () => {
    for (const p of MAIL_PRESETS) {
      if (p.id === 'custom') continue
      expect(p.imapHost).toContain('.')
      expect(p.smtpHost).toContain('.')
      expect(p.imapPort).toBe(993)
      expect(['tls', 'starttls']).toContain(p.imapSecurity)
      expect(['tls', 'starttls']).toContain(p.smtpSecurity)
      // Port/encryption pairing must be the documented one.
      if (p.smtpSecurity === 'tls') expect(p.smtpPort).toBe(465)
      if (p.smtpSecurity === 'starttls') expect(p.smtpPort).toBe(587)
      expect(p.authMode).toBeTruthy()
    }
    const byId = Object.fromEntries(MAIL_PRESETS.map((p) => [p.id, p]))
    // Providers that reject the account password must say so.
    for (const id of ['gmail', 'yahoo', 'icloud', 'qq', '163', '126']) {
      expect(byId[id].hint).toMatch(/應用程式密碼|App 專用密碼|授權碼/)
    }
    expect(byId['outlook-personal'].hint).toContain('OAuth2')
    expect(byId['microsoft365'].hint).toContain('尚不支援')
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
