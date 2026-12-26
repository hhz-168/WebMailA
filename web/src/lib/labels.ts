import type { LabelInfo } from './types'

/** Preset palette offered when creating / recoloring a label. */
export const LABEL_COLORS = [
  '#1E5B48',
  '#2E7D5B',
  '#3E7CB1',
  '#5B6ABF',
  '#8B6FB0',
  '#C24B7A',
  '#D64545',
  '#F26B3A',
  '#C4952B',
  '#7A6A53'
] as const

/** First palette color not already used, so new labels look distinct. */
export function nextLabelColor(labels: LabelInfo[]): string {
  const used = new Set(labels.map((l) => l.color.toUpperCase()))
  return LABEL_COLORS.find((c) => !used.has(c)) ?? LABEL_COLORS[labels.length % LABEL_COLORS.length]
}

/** Case-insensitive substring filter for the label picker search box. */
export function filterLabels(labels: LabelInfo[], query: string): LabelInfo[] {
  const q = query.trim().toLowerCase()
  if (!q) return labels
  return labels.filter((l) => l.name.toLowerCase().includes(q))
}

/** Exact (case-insensitive) name match, so Enter applies instead of duplicating. */
export function exactLabel(labels: LabelInfo[], name: string): LabelInfo | null {
  const n = name.trim().toLowerCase()
  if (!n) return null
  return labels.find((l) => l.name.toLowerCase() === n) ?? null
}

/**
 * Label colors land in inline `style` attributes (`--tag-color:${color}`),
 * so only plain hex colors may pass: anything else (a hand-edited vault /
 * settings file, a future import) falls back to the default instead of
 * injecting extra CSS declarations into the row.
 */
export function safeLabelColor(color: string | null | undefined): string {
  return color && /^#[0-9a-fA-F]{3,8}$/.test(color.trim()) ? color.trim() : LABEL_COLORS[0]
}
