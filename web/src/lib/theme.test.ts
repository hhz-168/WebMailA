import { describe, expect, it } from 'vitest'
import { parseThemeMode, resolveTheme, THEME_CATALOG, themeMeta, themeScheme } from './theme.svelte'

describe('parseThemeMode', () => {
  it('accepts the legacy modes (stored choices are never reset)', () => {
    expect(parseThemeMode('dark')).toBe('dark')
    expect(parseThemeMode('light')).toBe('light')
    expect(parseThemeMode('system')).toBe('system')
  })
  it('accepts every catalog theme', () => {
    for (const theme of THEME_CATALOG) {
      expect(parseThemeMode(theme.id)).toBe(theme.id)
    }
  })
  it('falls back to system for junk', () => {
    expect(parseThemeMode(null)).toBe('system')
    expect(parseThemeMode(undefined)).toBe('system')
    expect(parseThemeMode('sepia')).toBe('system')
    expect(parseThemeMode('')).toBe('system')
  })
})

describe('resolveTheme', () => {
  it('explicit themes ignore the system', () => {
    expect(resolveTheme('dark', false)).toBe('dark')
    expect(resolveTheme('light', true)).toBe('light')
    expect(resolveTheme('sakura', true)).toBe('sakura')
    expect(resolveTheme('midnight', false)).toBe('midnight')
  })
  it('system follows prefers-color-scheme to the default pair', () => {
    expect(resolveTheme('system', true)).toBe('dark')
    expect(resolveTheme('system', false)).toBe('light')
  })
})

describe('THEME_CATALOG', () => {
  it('has unique ids with both schemes represented', () => {
    const ids = THEME_CATALOG.map((t) => t.id)
    expect(new Set(ids).size).toBe(ids.length)
    expect(THEME_CATALOG.some((t) => t.scheme === 'light')).toBe(true)
    expect(THEME_CATALOG.some((t) => t.scheme === 'dark')).toBe(true)
  })
  it('scheme lookup matches the catalog', () => {
    for (const theme of THEME_CATALOG) {
      expect(themeScheme(theme.id)).toBe(theme.scheme)
      expect(themeMeta(theme.id).label).toBe(theme.label)
    }
    expect(themeScheme('outlook')).toBe('light')
    expect(themeScheme('lavender')).toBe('dark')
  })
})
