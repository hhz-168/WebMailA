import { readFileSync } from 'node:fs'
import { describe, expect, it } from 'vitest'
import { LABEL_COLORS } from './labels'
import { THEME_CATALOG } from './theme.svelte'

/**
 * WCAG AA lock for the small chips inside mail list rows / grid cards
 * (attachment, draft, important, label, thread count, match count)
 * in every theme and row state (default / hover / unread / selected /
 * selected+unread).
 *
 * The office attachment chip once hardcoded a dark-green text colour
 * (#1d4f3f) that was ~1.15:1 on selected rows in the dark-scheme
 * themes; several sibling chips were also below 4.5:1 on some state
 * (important 4.35, match-count 4.00, gold label-tag 4.40,
 * card-att-more 4.33, label-more 4.04). This test parses the real
 * declarations out of MailListView.svelte and the theme variables
 * out of app.css, composites the translucent layers (chip tint over
 * row background over the list pane) and requires >= 4.5:1
 * everywhere. Chip colours must come from theme variables so they
 * flip with the scheme.
 */
const appCss = readFileSync(new URL('../app.css', import.meta.url), 'utf8')
const listView = readFileSync(
  new URL('../components/MailListView.svelte', import.meta.url),
  'utf8'
).replace(/\/\*[\s\S]*?\*\//g, '')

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

/** Declarations of one exact selector block in MailListView.svelte. */
function decls(selector: string): Record<string, string> {
  const escaped = selector.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')
  const re = new RegExp(`(?:^|\\n)\\s*${escaped}\\s*(?:,[^{]*)?\\{([^}]*)\\}`)
  const m = listView.match(re)
  if (!m) throw new Error(`selector not found in MailListView.svelte: ${selector}`)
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
  m = value.match(/^var\((--[a-z0-9-]+)(?:,\s*(.+))?\)$/)
  if (m) return resolve(vars[m[1]] ?? m[2], vars)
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

/**
 * Background layers of one rule composited over `base`. A gradient
 * yields one entry per stop (the chip may sit on either).
 */
function backgrounds(
  d: Record<string, string>,
  vars: Record<string, string>,
  base: Rgb
): Rgb[] {
  const bg = d.background
  if (!bg || bg === 'transparent') return [base]
  if (bg.startsWith('linear-gradient(')) {
    const stops = [...bg.matchAll(/var\(--[a-z0-9-]+\)|#[0-9a-fA-F]{6}/g)].map((m) => m[0])
    if (stops.length < 2) throw new Error(`gradient without stops: ${bg}`)
    return stops.map((stop) => {
      const [rgb, alpha] = resolve(stop, vars)
      return over(rgb, alpha, base)
    })
  }
  const [rgb, alpha] = resolve(bg, vars)
  return [over(rgb, alpha, base)]
}

/** Contrast of a chip declaration block composited over a row background. */
function chipRatio(
  d: Record<string, string>,
  vars: Record<string, string>,
  rowBg: Rgb,
  tagColor?: string
): number {
  let bg = rowBg
  if (tagColor) {
    // .label-tag: color-mix(in srgb, var(--tag-color) var(--tag-tint), transparent)
    const tint = parseFloat(vars['--tag-tint']) / 100
    bg = over(hexRgb(tagColor), tint, rowBg)
  } else if (d.background) {
    bg = backgrounds(d, vars, rowBg)[0]
  }
  const [fgRgb, fgAlpha] = resolve(d.color, vars)
  return ratio(over(fgRgb, fgAlpha, bg), bg)
}

/**
 * Row backgrounds per state, from the real rules. Cascade notes:
 * .mail-row.selected is declared after .mail-row:hover at equal
 * specificity, so a hovered selected row keeps the selected
 * background; .mail-row.selected.unread outranks .unread:hover.
 * .mail-row.checked only adds an outline.
 */
function rowStates(vars: Record<string, string>): Array<[string, Rgb[]]> {
  const pane = backgrounds(decls('.list-pane'), vars, [0, 0, 0])[0]
  return [
    ['default', backgrounds(decls('.mail-row'), vars, pane)],
    ['hover', backgrounds(decls('.mail-row:hover'), vars, pane)],
    ['unread', backgrounds(decls('.mail-row.unread'), vars, pane)],
    ['selected', backgrounds(decls('.mail-row.selected'), vars, pane)],
    ['selected+unread', backgrounds(decls('.mail-row.selected.unread'), vars, pane)]
  ]
}

const ROW_CHIPS: Array<[string, Record<string, string>]> = [
  ['attachment-chip', decls('.attachment-chip')],
  [
    'attachment-chip.office',
    { ...decls('.attachment-chip'), ...decls('.attachment-chip.office') }
  ],
  ['attachment-more', decls('.attachment-more')],
  ['thread-count', decls('.thread-count')],
  ['draft-chip', decls('.draft-chip')],
  ['important-chip', decls('.important-chip')],
  ['match-count-chip', decls('.match-count-chip')],
  ['label-more', decls('.label-more')]
]

describe('list chip contrast (WCAG AA)', () => {
  it('grid card background does not change with hover/unread/selected', () => {
    // The card checks below composite over the single .mail-card
    // background; if a state rule ever repaints it, this fails first.
    for (const sel of ['.mail-card:hover', '.mail-card.unread', '.mail-card.selected']) {
      expect(decls(sel).background, sel).toBeUndefined()
    }
  })

  for (const theme of THEME_CATALOG) {
    it(`${theme.id} (${theme.label}) row chips are >= 4.5:1 in every row state`, () => {
      const vars = themeVars(theme.id)
      for (const [chip, d] of ROW_CHIPS) {
        for (const [state, rowBgs] of rowStates(vars)) {
          for (const rowBg of rowBgs) {
            expect(
              chipRatio(d, vars, rowBg),
              `${theme.id} ${chip} on ${state}`
            ).toBeGreaterThanOrEqual(4.5)
          }
        }
      }
      const labelTag = decls('.label-tag')
      for (const tagColor of LABEL_COLORS) {
        for (const [state, rowBgs] of rowStates(vars)) {
          for (const rowBg of rowBgs) {
            expect(
              chipRatio(labelTag, vars, rowBg, tagColor),
              `${theme.id} label-tag ${tagColor} on ${state}`
            ).toBeGreaterThanOrEqual(4.5)
          }
        }
      }
    })

    it(`${theme.id} (${theme.label}) card chips are >= 4.5:1`, () => {
      const vars = themeVars(theme.id)
      const pane = backgrounds(decls('.list-pane'), vars, [0, 0, 0])[0]
      const cardBg = backgrounds(decls('.mail-card'), vars, pane)[0]
      const cardAttachment = decls('.card-attachment')
      expect(
        chipRatio(cardAttachment, vars, cardBg),
        `${theme.id} card-attachment`
      ).toBeGreaterThanOrEqual(4.5)
      // .card-att-more sits inside the .card-attachment chip tint.
      const chipBg = backgrounds(cardAttachment, vars, cardBg)[0]
      expect(
        chipRatio(decls('.card-att-more'), vars, chipBg),
        `${theme.id} card-att-more`
      ).toBeGreaterThanOrEqual(4.5)
      const labelTag = decls('.label-tag')
      for (const tagColor of LABEL_COLORS) {
        expect(
          chipRatio(labelTag, vars, cardBg, tagColor),
          `${theme.id} card label-tag ${tagColor}`
        ).toBeGreaterThanOrEqual(4.5)
      }
    })
  }
})
