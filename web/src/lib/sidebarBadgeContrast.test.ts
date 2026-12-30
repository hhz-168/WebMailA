import { readFileSync } from 'node:fs'
import { describe, expect, it } from 'vitest'
import { THEME_CATALOG } from './theme.svelte'

/**
 * WCAG AA lock for the sidebar count badges (unread / total / label
 * total) in every theme and row state (default / hover / active).
 *
 * The sidebar band is dark in every theme and the active row is a light
 * cream pill in every theme, so badge colours must NOT come from the
 * ink/muted variables: those flip to near-white in the dark-scheme
 * themes, which once made the active Drafts (total) badge ~1.2:1.
 * This test parses the real declarations out of Sidebar.svelte and the
 * theme variables out of app.css, composites the translucent layers
 * (badge over hover wash over sidebar gradient/glow, badge over the
 * cream pill) and requires >= 4.5:1 everywhere.
 */
const appCss = readFileSync(new URL('../app.css', import.meta.url), 'utf8')
const sidebar = readFileSync(
  new URL('../components/Sidebar.svelte', import.meta.url),
  'utf8'
)

type Rgb = [number, number, number]

function blockVars(selector: string): Record<string, string> {
  const start = appCss.indexOf(selector + ' {')
  if (start < 0) return {}
  const end = appCss.indexOf('\n}', start)
  const vars: Record<string, string> = {}
  for (const m of appCss.slice(start, end).matchAll(/(--[a-z0-9-]+):\s*([^;]+);/g)) {
    vars[m[1]] = m[2].trim()
  }
  return vars
}

const rootVars = blockVars(':root')

function themeVars(id: string): Record<string, string> {
  return { ...rootVars, ...blockVars(`:root[data-theme='${id}']`) }
}

/** Declarations of one exact selector block in Sidebar.svelte. */
function decls(selector: string): Record<string, string> {
  const escaped = selector.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')
  const re = new RegExp(`(?:^|\\n)\\s*${escaped}\\s*(?:,[^{]*)?\\{([^}]*)\\}`)
  const m = sidebar.match(re)
  if (!m) throw new Error(`selector not found in Sidebar.svelte: ${selector}`)
  const out: Record<string, string> = {}
  for (const d of m[1].matchAll(/([a-z-]+):\s*([^;]+);/g)) out[d[1]] = d[2].trim()
  return out
}

function hexRgb(hex: string): Rgb {
  return [1, 3, 5].map((i) => parseInt(hex.slice(i, i + 2), 16)) as Rgb
}

/** Resolve a colour value to [rgb, alpha] under one theme's variables. */
function resolve(value: string, vars: Record<string, string>): [Rgb, number] {
  let m = value.match(/^#([0-9a-fA-F]{6})$/)
  if (m) return [hexRgb('#' + m[1]), 1]
  m = value.match(/^var\((--[a-z0-9-]+)\)$/)
  if (m) return resolve(vars[m[1]], vars)
  m = value.match(/^rgba\(\s*(\d+),\s*(\d+),\s*(\d+),\s*([\d.]+)\s*\)$/)
  if (m) return [[+m[1], +m[2], +m[3]], +m[4]]
  m = value.match(/^rgba\(\s*var\((--[a-z0-9-]+)\),\s*([\d.]+)\s*\)$/)
  if (m) {
    const triplet = vars[m[1]].split(',').map((n) => parseInt(n, 10)) as Rgb
    return [triplet, +m[2]]
  }
  throw new Error(`unresolvable colour value: ${value}`)
}

function over(fg: Rgb, alpha: number, bg: Rgb): Rgb {
  return fg.map((c, i) => c * alpha + bg[i] * (1 - alpha)) as Rgb
}

function luminance(rgb: Rgb): number {
  const channel = (c: number) => {
    const s = c / 255
    return s <= 0.03928 ? s / 12.92 : Math.pow((s + 0.055) / 1.055, 2.4)
  }
  return 0.2126 * channel(rgb[0]) + 0.7152 * channel(rgb[1]) + 0.0722 * channel(rgb[2])
}

function ratio(fg: Rgb, bg: Rgb): number {
  const [hi, lo] = [luminance(fg), luminance(bg)].sort((a, b) => b - a)
  return (hi + 0.05) / (lo + 0.05)
}

/** Contrast of a badge declaration block composited over a row background. */
function badgeRatio(
  d: Record<string, string>,
  vars: Record<string, string>,
  rowBg: Rgb
): number {
  let bg = rowBg
  if (d.background) {
    const [rgb, alpha] = resolve(d.background, vars)
    bg = over(rgb, alpha, rowBg)
  }
  const [fgRgb, fgAlpha] = resolve(d.color, vars)
  return ratio(over(fgRgb, fgAlpha, bg), bg)
}

// Active-row cream pill gradient stops, parsed from the real rule.
const creamStops = [...decls('.nav-item.active').background.matchAll(/#[0-9a-fA-F]{6}/g)].map(
  (m) => hexRgb(m[0])
)

const INACTIVE_BADGES: Array<[string, string]> = [
  ['unread', '.nav-count'],
  ['total', '.nav-count.total'],
  ['label-total', '.label-total']
]
const ACTIVE_BADGES: Array<[string, string]> = [
  ['unread-active', '.nav-item.active .nav-count'],
  ['total-active', '.nav-item.active .nav-count.total'],
  ['label-total-active', '.nav-item.active .label-total'],
  ['tree-unread-active', '.tree-row.active .nav-count']
]

describe('sidebar badge contrast (WCAG AA)', () => {
  it('active row is still the light cream pill the badge colours assume', () => {
    expect(creamStops.length).toBeGreaterThanOrEqual(2)
    for (const stop of creamStops) expect(luminance(stop)).toBeGreaterThan(0.7)
  })

  for (const theme of THEME_CATALOG) {
    it(`${theme.id} (${theme.label}) badges are >= 4.5:1 in default/hover/active`, () => {
      const vars = themeVars(theme.id)
      const sidebar1 = hexRgb(vars['--sidebar-1'])
      const sidebar3 = hexRgb(vars['--sidebar-3'])
      const bandGlow = vars['--band-glow-rgb'].split(',').map(Number) as Rgb
      const ember = vars['--ember-rgb'].split(',').map(Number) as Rgb
      // Worst-case row backgrounds on the dark band: lightest gradient
      // stop, that stop under the top glow, darkest stop under the
      // bottom ember glow. Hover adds the white row wash on top.
      const bases = [sidebar1, over(bandGlow, 0.1, sidebar1), over(ember, 0.14, sidebar3)]
      const states: Array<[string, Rgb[]]> = [
        ['default', bases],
        ['hover', bases.map((b) => over([255, 255, 255], 0.075, b))]
      ]
      for (const [badge, selector] of INACTIVE_BADGES) {
        const d = decls(selector)
        for (const [state, rowBgs] of states) {
          for (const rowBg of rowBgs) {
            expect(
              badgeRatio(d, vars, rowBg),
              `${theme.id} ${badge}-${state}`
            ).toBeGreaterThanOrEqual(4.5)
          }
        }
      }
      for (const [badge, selector] of ACTIVE_BADGES) {
        const d = decls(selector)
        for (const cream of creamStops) {
          expect(badgeRatio(d, vars, cream), `${theme.id} ${badge}`).toBeGreaterThanOrEqual(4.5)
        }
      }
      // Drag drop-target row: dark ember wash even when it was active.
      const drop = decls('.nav-item.drop-target .nav-count')
      for (const base of bases) {
        const rowBg = over(ember, 0.28, base)
        expect(badgeRatio(drop, vars, rowBg), `${theme.id} drop-target`).toBeGreaterThanOrEqual(
          4.5
        )
      }
    })
  }
})
