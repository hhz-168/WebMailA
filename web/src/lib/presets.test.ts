import { describe, expect, it } from 'vitest'
import {
  MAIL_PRESETS,
  matchPreset,
  presetWouldOverwriteManualConfig,
  resolveActivePreset
} from './presets'

const gmailForm = {
  imapHost: 'imap.gmail.com',
  imapPort: 993,
  imapSecurity: 'tls',
  smtpHost: 'smtp.gmail.com',
  smtpPort: 465,
  smtpSecurity: 'tls'
}
const yahooForm = {
  imapHost: 'imap.mail.yahoo.com',
  imapPort: 993,
  imapSecurity: 'tls',
  smtpHost: 'smtp.mail.yahoo.com',
  smtpPort: 465,
  smtpSecurity: 'tls'
}
const manualForm = {
  imapHost: 'mail.example.org',
  imapPort: 1993,
  imapSecurity: 'starttls',
  smtpHost: 'relay.example.org',
  smtpPort: 2525,
  smtpSecurity: 'starttls'
}
const byId = Object.fromEntries(MAIL_PRESETS.map((p) => [p.id, p]))

describe('matchPreset', () => {
  it('host matching is case-insensitive and trims', () => {
    expect(
      matchPreset({ ...gmailForm, imapHost: ' IMAP.Gmail.COM ', smtpHost: 'SMTP.GMAIL.COM' })?.id
    ).toBe('gmail')
  })

  it('encryption is part of the match', () => {
    expect(matchPreset({ ...gmailForm, imapSecurity: 'none' })).toBeNull()
    expect(matchPreset({ ...gmailForm, smtpSecurity: 'starttls' })).toBeNull()
    expect(matchPreset(gmailForm)?.id).toBe('gmail')
  })

  it('distinguishes Outlook personal from Microsoft 365 by SMTP host', () => {
    expect(
      matchPreset({
        imapHost: 'outlook.office365.com',
        imapPort: 993,
        imapSecurity: 'tls',
        smtpHost: 'smtp-mail.outlook.com',
        smtpPort: 587,
        smtpSecurity: 'starttls'
      })?.id
    ).toBe('outlook-personal')
    expect(
      matchPreset({
        imapHost: 'outlook.office365.com',
        imapPort: 993,
        imapSecurity: 'tls',
        smtpHost: 'smtp.office365.com',
        smtpPort: 587,
        smtpSecurity: 'starttls'
      })?.id
    ).toBe('microsoft365')
  })
})

describe('resolveActivePreset', () => {
  it('exact field match wins over the last clicked chip', () => {
    // Clicked Gmail, then hand-edited hosts to Yahoo: chip/hint must
    // follow the fields, not the stale click.
    expect(resolveActivePreset('gmail', yahooForm)?.id).toBe('yahoo')
    // Clicked custom without changing fields: fields still say Gmail.
    expect(resolveActivePreset('custom', gmailForm)?.id).toBe('gmail')
  })

  it('falls back to the clicked chip while fields match nothing', () => {
    expect(resolveActivePreset('gmail', { ...gmailForm, imapPort: 143 })?.id).toBe('gmail')
    expect(resolveActivePreset('custom', manualForm)?.id).toBe('custom')
    expect(resolveActivePreset('', manualForm)).toBeNull()
  })
})

describe('presetWouldOverwriteManualConfig', () => {
  it('hand-entered servers need a confirm before a preset overwrites them', () => {
    expect(presetWouldOverwriteManualConfig(manualForm, byId['gmail'])).toBe(true)
  })

  it('switching between known presets is reversible, no confirm', () => {
    expect(presetWouldOverwriteManualConfig(gmailForm, byId['yahoo'])).toBe(false)
    expect(presetWouldOverwriteManualConfig(yahooForm, byId['outlook-personal'])).toBe(false)
  })

  it('empty form and custom never overwrite', () => {
    const empty = { imapHost: '', imapPort: 993, smtpHost: '', smtpPort: 465 }
    expect(presetWouldOverwriteManualConfig(empty, byId['gmail'])).toBe(false)
    expect(presetWouldOverwriteManualConfig(manualForm, byId['custom'])).toBe(false)
  })

  it('re-applying the same manual values is not an overwrite', () => {
    const sameAsGmailButManualSecurity = { ...gmailForm, imapSecurity: 'none' }
    // Hosts/ports already equal the target; only encryption changes.
    expect(presetWouldOverwriteManualConfig(sameAsGmailButManualSecurity, byId['gmail'])).toBe(false)
  })
})
