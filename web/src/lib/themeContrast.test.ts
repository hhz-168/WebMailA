import { readFileSync } from 'node:fs'
import { describe, expect, it } from 'vitest'
import { THEME_CATALOG } from './theme.svelte'

/**
 * WCAG AA lock for every theme: parse the semantic variables out of
 * app.css (:root = light, [data-theme='<id>'] blocks override) and
 * require >= 4.5:1 for the text/background pairs the UI actually uses.
 */
const css = readFileSync(new URL('../app.css', import.meta.url), 'utf8')

function blockVars(selector: string): Record<string, string> {
  const start = css.indexOf(selector + ' {')
  if (start < 0) return {}
  const end = css.indexOf('\n}', start)
  const vars: Record<string, string> = {}
  for (const m of css.slice(start, end).matchAll(/(--[a-z0-9-]+):\s*(#[0-9a-fA-F]{6})\s*;/g)) {
    vars[m[1]] = m[2]
  }
  return vars
}

function luminance(hex: string): number {
  const channel = (i: number) => {
    const c = parseInt(hex.slice(i, i + 2), 16) / 255
    return c <= 0.03928 ? c / 12.92 : Math.pow((c + 0.055) / 1.055, 2.4)
  }
  return 0.2126 * channel(1) + 0.7152 * channel(3) + 0.0722 * channel(5)
}

function ratio(fg: string, bg: string): number {
  const [hi, lo] = [luminance(fg), luminance(bg)].sort((a, b) => b - a)
  return (hi + 0.05) / (lo + 0.05)
}

const rootVars = blockVars(':root')

// [label, foreground var (or literal), background var]
const PAIRS: Array<[string, string, string]> = [
  ['ink/surface', '--ink', '--surface'],
  ['ink/card', '--ink', '--card'],
  ['ink/paper', '--ink', '--paper'],
  ['ink-2/surface', '--ink-2', '--surface'],
  ['muted/surface', '--muted', '--surface'],
  ['muted/card', '--muted', '--card'],
  ['faint/surface', '--faint', '--surface'],
  ['faint/card', '--faint', '--card'],
  ['faint/paper', '--faint', '--paper'],
  ['forest-link/surface', '--forest', '--surface'],
  ['forest-link/card', '--forest', '--card'],
  ['forest/forest-soft', '--forest', '--forest-soft'],
  ['ember-deep/surface', '--ember-deep', '--surface'],
  ['ember-deep/ember-soft', '--ember-deep', '--ember-soft'],
  ['danger/surface', '--danger', '--surface'],
  ['danger/danger-bg', '--danger', '--danger-bg'],
  ['warn-text/warn-bg', '--warn-text', '--warn-bg'],
  ['success/surface', '--success', '--surface'],
  ['md-text/card', '--md-text', '--card'],
  ['md-code-text/card', '--md-code-text', '--card'],
  ['button-text/forest-solid', '#fffaf3', '--forest-solid'],
  ['button-text/ember-solid', '#fffaf3', '--ember-solid'],
  ['button-text/rose-solid', '#fffaf3', '--rose-solid'],
  ['button-text/btn-ember-top', '#fffaf3', '--btn-ember-top'],
  ['button-text/btn-ember-bottom', '#fffaf3', '--btn-ember-bottom'],
  ['button-text/btn-primary-top', '#fffaf3', '--btn-primary-top'],
  ['button-text/btn-primary-hover-top', '#fffaf3', '--btn-primary-hover-top'],
  ['button-text/btn-primary-hover-bottom', '#fffaf3', '--btn-primary-hover-bottom'],
  ['sidebar-text/sidebar-2', '#f4eee2', '--sidebar-2']
]

describe('theme contrast (WCAG AA)', () => {
  for (const theme of THEME_CATALOG) {
    it(`${theme.id} (${theme.label}) text pairs are >= 4.5:1`, () => {
      const vars = { ...rootVars, ...blockVars(`:root[data-theme='${theme.id}']`) }
      for (const [label, fg, bg] of PAIRS) {
        const fgHex = fg.startsWith('#') ? fg : vars[fg]
        const bgHex = vars[bg]
        expect(fgHex, `${theme.id} ${label}: missing ${fg}`).toBeTruthy()
        expect(bgHex, `${theme.id} ${label}: missing ${bg}`).toBeTruthy()
        expect(ratio(fgHex, bgHex), `${theme.id} ${label} ${fgHex} on ${bgHex}`).toBeGreaterThanOrEqual(4.5)
      }
    })
  }
})
