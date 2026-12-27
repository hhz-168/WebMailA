import { describe, expect, it } from 'vitest'
import { parseThemeMode, resolveTheme } from './theme.svelte'

describe('parseThemeMode', () => {
  it('accepts the three modes', () => {
    expect(parseThemeMode('dark')).toBe('dark')
    expect(parseThemeMode('light')).toBe('light')
    expect(parseThemeMode('system')).toBe('system')
  })
  it('falls back to system for junk', () => {
    expect(parseThemeMode(null)).toBe('system')
    expect(parseThemeMode(undefined)).toBe('system')
    expect(parseThemeMode('sepia')).toBe('system')
  })
})

describe('resolveTheme', () => {
  it('explicit modes ignore the system', () => {
    expect(resolveTheme('dark', false)).toBe('dark')
    expect(resolveTheme('light', true)).toBe('light')
  })
  it('system follows prefers-color-scheme', () => {
    expect(resolveTheme('system', true)).toBe('dark')
    expect(resolveTheme('system', false)).toBe('light')
  })
})
