import { describe, expect, it } from 'vitest'
import {
  LOCALES,
  localeState,
  matchBrowserLanguage,
  parseLocaleMode,
  setLocaleMode,
  t,
  translateServerError
} from './i18n.svelte'
import { enApp } from './locales/en-app'
import { enCompose } from './locales/en-compose'
import { enLib } from './locales/en-lib'
import { enReader } from './locales/en-reader'
import { enSettings } from './locales/en-settings'
import { zhCN } from './locales/zh-CN'
import { ja } from './locales/ja'
import { ko } from './locales/ko'
import { th } from './locales/th'
import { vi } from './locales/vi'
import { de } from './locales/de'
import { fr } from './locales/fr'
import { es } from './locales/es'
import { it as itDict } from './locales/it'
import { id } from './locales/id'

const EN = { ...enLib, ...enApp, ...enReader, ...enCompose, ...enSettings }
const DICTS: Record<string, Record<string, string>> = {
  'zh-CN': zhCN,
  ja,
  ko,
  th,
  vi,
  de,
  fr,
  es,
  it: itDict,
  id
}

describe('i18n', () => {
  it('offers 12 locales', () => {
    expect(LOCALES).toHaveLength(12)
    expect(new Set(LOCALES.map((l) => l.id)).size).toBe(12)
  })

  it('parses stored mode, defaulting to auto', () => {
    expect(parseLocaleMode('en')).toBe('en')
    expect(parseLocaleMode('zh-TW')).toBe('zh-TW')
    expect(parseLocaleMode('zh-CN')).toBe('zh-CN')
    expect(parseLocaleMode('fr')).toBe('fr')
    expect(parseLocaleMode('ja')).toBe('ja')
    expect(parseLocaleMode('auto')).toBe('auto')
    expect(parseLocaleMode('pt')).toBe('auto')
    expect(parseLocaleMode(null)).toBe('auto')
  })

  it('maps browser languages to supported locales', () => {
    expect(matchBrowserLanguage('zh-TW')).toBe('zh-TW')
    expect(matchBrowserLanguage('zh-HK')).toBe('zh-TW')
    expect(matchBrowserLanguage('zh-Hant-HK')).toBe('zh-TW')
    expect(matchBrowserLanguage('zh-CN')).toBe('zh-CN')
    expect(matchBrowserLanguage('zh-SG')).toBe('zh-CN')
    expect(matchBrowserLanguage('zh-Hans-CN')).toBe('zh-CN')
    expect(matchBrowserLanguage('zh')).toBe('zh-TW')
    expect(matchBrowserLanguage('ja-JP')).toBe('ja')
    expect(matchBrowserLanguage('de-DE')).toBe('de')
    expect(matchBrowserLanguage('pt-BR')).toBeNull()
  })

  it('translates and interpolates in English, source in zh-TW', async () => {
    await setLocaleMode('en')
    expect(localeState.current).toBe('en')
    expect(t('收件匣')).toBe('Inbox')
    expect(t('刪除的郵件')).toBe('Deleted Items')
    expect(t('命中 {n} 處', { n: 3 })).toContain('3')
    expect(t('未收錄的字串')).toBe('未收錄的字串')
    await setLocaleMode('zh-TW')
    expect(t('收件匣')).toBe('收件匣')
    expect(t('命中 {n} 處', { n: 3 })).toBe('命中 3 處')
  })

  it('translates system folders in every language', async () => {
    for (const meta of LOCALES) {
      await setLocaleMode(meta.id)
      expect(localeState.current).toBe(meta.id)
      expect(t('收件匣').trim().length, meta.id).toBeGreaterThan(0)
      expect(t('刪除的郵件').trim().length, meta.id).toBeGreaterThan(0)
    }
    await setLocaleMode('ja')
    expect(t('收件匣')).toBe('受信トレイ')
    await setLocaleMode('de')
    expect(t('刪除的郵件')).toBe('Gelöschte Elemente')
    await setLocaleMode('zh-TW')
  })

  it('translates known server errors outside zh-TW only', async () => {
    await setLocaleMode('en')
    expect(translateServerError('Markdown 已同步')).toBe('Markdown synced')
    await setLocaleMode('zh-TW')
    expect(translateServerError('Markdown 已同步')).toBe('Markdown 已同步')
  })

  it('every dictionary covers the English key set with matching placeholders', () => {
    const enKeys = Object.keys(EN)
    for (const [code, dict] of Object.entries(DICTS)) {
      expect(Object.keys(dict).length, code).toBe(enKeys.length)
      for (const zh of enKeys) {
        const value = dict[zh]
        expect(value?.trim().length, `${code}: ${zh}`).toBeGreaterThan(0)
        const a = [...zh.matchAll(/\{(\w+)\}/g)].map((m) => m[1]).sort()
        const b = [...value.matchAll(/\{(\w+)\}/g)].map((m) => m[1]).sort()
        expect(b, `${code}: ${zh}`).toEqual(a)
      }
    }
    for (const dict of [enApp, enCompose, enLib, enReader, enSettings]) {
      for (const [zh, en] of Object.entries(dict)) {
        expect(en.trim().length, zh).toBeGreaterThan(0)
      }
    }
  })
})
