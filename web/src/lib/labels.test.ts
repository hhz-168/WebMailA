import { describe, expect, it } from 'vitest'
import { LABEL_COLORS, exactLabel, filterLabels, nextLabelColor, safeLabelColor } from './labels'
import type { LabelInfo } from './types'

function label(name: string, color = '#1E5B48'): LabelInfo {
  return { id: name, name, color, total: 0, unread: 0 }
}

describe('label picker helpers', () => {
  it('filters by substring, case-insensitive', () => {
    const labels = [label('Work'), label('專案甲'), label('旅遊')]
    expect(filterLabels(labels, 'wo').map((l) => l.name)).toEqual(['Work'])
    expect(filterLabels(labels, '專案').map((l) => l.name)).toEqual(['專案甲'])
    expect(filterLabels(labels, '  ')).toHaveLength(3)
    expect(filterLabels(labels, '不存在')).toEqual([])
  })

  it('finds exact matches so Enter applies instead of creating a duplicate', () => {
    const labels = [label('Work'), label('專案甲')]
    expect(exactLabel(labels, ' work ')?.name).toBe('Work')
    expect(exactLabel(labels, '專案')).toBeNull()
    expect(exactLabel(labels, '')).toBeNull()
  })

  it('picks an unused palette color for a new label', () => {
    expect(nextLabelColor([])).toBe(LABEL_COLORS[0])
    expect(nextLabelColor([label('a', LABEL_COLORS[0])])).toBe(LABEL_COLORS[1])
    const all = LABEL_COLORS.map((c, i) => label(`l${i}`, c))
    expect(LABEL_COLORS).toContain(nextLabelColor(all) as (typeof LABEL_COLORS)[number])
  })

  it('only lets plain hex colors into inline styles', () => {
    expect(safeLabelColor('#2E7D5B')).toBe('#2E7D5B')
    expect(safeLabelColor(' #abc ')).toBe('#abc')
    // CSS declaration injection via a tampered color must fall back.
    expect(safeLabelColor('red; background:url(evil)')).toBe(LABEL_COLORS[0])
    expect(safeLabelColor('expression(alert(1))')).toBe(LABEL_COLORS[0])
    expect(safeLabelColor('')).toBe(LABEL_COLORS[0])
    expect(safeLabelColor(null)).toBe(LABEL_COLORS[0])
    expect(safeLabelColor(undefined)).toBe(LABEL_COLORS[0])
  })
})
