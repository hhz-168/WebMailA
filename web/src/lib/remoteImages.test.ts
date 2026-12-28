import { describe, expect, it } from 'vitest'
import {
  countRemoteImagesInMarkdown,
  decideRemoteImages,
  isSafeImageSender,
  normalizeSafeImageSender
} from './remoteImages'

const base = {
  mode: 'block' as const,
  safeSenders: [] as string[],
  fromEmail: 'news@bank.example',
  folder: 'inbox',
  shownOnce: false
}

describe('decideRemoteImages (Outlook-style)', () => {
  it('blocks by default, show-once loads', () => {
    expect(decideRemoteImages(base)).toEqual({ load: false, reason: 'blocked' })
    expect(decideRemoteImages({ ...base, shownOnce: true }).load).toBe(true)
  })
  it('safe sender (address and domain) auto-loads in block mode', () => {
    expect(
      decideRemoteImages({ ...base, safeSenders: ['news@bank.example'] })
    ).toEqual({ load: true, reason: 'safe-sender' })
    expect(decideRemoteImages({ ...base, safeSenders: ['@bank.example'] }).load).toBe(true)
    expect(
      decideRemoteImages({ ...base, safeSenders: ['other@bank.example'] }).load
    ).toBe(false)
  })
  it('global always loads, junk never auto-loads', () => {
    expect(decideRemoteImages({ ...base, mode: 'always' }).load).toBe(true)
    expect(
      decideRemoteImages({ ...base, mode: 'always', folder: 'junk' })
    ).toEqual({ load: false, reason: 'junk' })
    expect(
      decideRemoteImages({ ...base, safeSenders: ['@bank.example'], folder: 'junk' }).load
    ).toBe(false)
    // Show-once in junk still works (Outlook Show content).
    expect(
      decideRemoteImages({ ...base, folder: 'junk', shownOnce: true }).load
    ).toBe(true)
  })
  it('removing the safe sender restores blocking', () => {
    const trusted = { ...base, safeSenders: ['news@bank.example'] }
    expect(decideRemoteImages(trusted).load).toBe(true)
    expect(decideRemoteImages({ ...trusted, safeSenders: [] }).load).toBe(false)
  })
})

describe('safe sender normalization', () => {
  it('canonicalizes address/domain and rejects junk', () => {
    expect(normalizeSafeImageSender(' News@Bank.Example ')).toBe('news@bank.example')
    expect(normalizeSafeImageSender('bank.example')).toBe('@bank.example')
    expect(normalizeSafeImageSender('@bank.example')).toBe('@bank.example')
    expect(normalizeSafeImageSender('not an address')).toBeNull()
    expect(normalizeSafeImageSender('a@b@c')).toBeNull()
    expect(normalizeSafeImageSender('')).toBeNull()
  })
  it('matches case-insensitively, domain is exact', () => {
    expect(isSafeImageSender(['@bank.example'], 'X@BANK.example')).toBe(true)
    expect(isSafeImageSender(['@bank.example'], 'x@sub.bank.example')).toBe(false)
  })
  it('counts markdown remote images', () => {
    expect(
      countRemoteImagesInMarkdown('![a](https://e.example/1.png) ![b](/api/x) ![c](//e.example/2.png)')
    ).toBe(2)
  })
})

describe('auth-fail safe sender', () => {
  it('auth fail blocks safe-sender and global-always auto-load', () => {
    expect(
      decideRemoteImages({ ...base, safeSenders: ['news@bank.example'], authFailed: true })
    ).toEqual({ load: false, reason: 'auth-fail' })
    expect(decideRemoteImages({ ...base, mode: 'always', authFailed: true }).load).toBe(false)
    expect(decideRemoteImages({ ...base, authFailed: true, shownOnce: true }).load).toBe(true)
  })
})
