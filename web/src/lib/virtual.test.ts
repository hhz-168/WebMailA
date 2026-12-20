import { describe, expect, it } from 'vitest'
import { computeGridMetrics, computeVirtualGrid, computeVirtualWindow, nextIndex } from './virtual'

describe('computeVirtualWindow', () => {
  it('returns an empty window for an empty collection', () => {
    const win = computeVirtualWindow({ scrollTop: 0, viewportHeight: 600, itemHeight: 100, itemCount: 0 })
    expect(win.start).toBe(0)
    expect(win.end).toBe(0)
    expect(win.totalHeight).toBe(0)
    expect(win.topPad).toBe(0)
  })

  it('renders only the visible rows plus overscan', () => {
    const win = computeVirtualWindow({
      scrollTop: 0,
      viewportHeight: 400,
      itemHeight: 100,
      gap: 10,
      itemCount: 1000,
      overscan: 2
    })
    // 4 visible rows + 2 overscan rows below, nothing above the top.
    expect(win.start).toBe(0)
    expect(win.end).toBe(6)
    expect(win.rowCount).toBe(1000)
    expect(win.totalHeight).toBe(1000 * 110 - 10)
  })

  it('keeps overscan above and below when scrolled into the middle', () => {
    const win = computeVirtualWindow({
      scrollTop: 5500,
      viewportHeight: 400,
      itemHeight: 100,
      gap: 10,
      itemCount: 1000,
      overscan: 3
    })
    const firstVisible = Math.floor(5500 / 110)
    expect(win.start).toBe(firstVisible - 3)
    expect(win.end).toBe(firstVisible + 4 + 3)
    expect(win.topPad).toBe(win.start * 110)
  })

  it('never renders past the last item when scrolled to the bottom', () => {
    const win = computeVirtualWindow({
      scrollTop: 999_999,
      viewportHeight: 400,
      itemHeight: 100,
      gap: 10,
      itemCount: 25,
      overscan: 4
    })
    expect(win.end).toBe(25)
    expect(win.start).toBeLessThanOrEqual(win.end)
    expect(win.totalHeight).toBe(25 * 110 - 10)
  })

  it('renders the tail instead of an empty window when scrollTop is stale', () => {
    const win = computeVirtualWindow({
      scrollTop: 50_000,
      viewportHeight: 400,
      itemHeight: 100,
      gap: 10,
      itemCount: 12,
      overscan: 1
    })
    expect(win.end).toBe(12)
    expect(win.start).toBeLessThan(12)
    expect(win.end - win.start).toBeGreaterThan(0)
  })

  it('handles negative scroll positions and fractional gaps safely', () => {
    const win = computeVirtualWindow({ scrollTop: -200, viewportHeight: 250, itemHeight: 80.5, itemCount: 40, gap: 9.5, overscan: 1 })
    expect(win.start).toBe(0)
    expect(win.end).toBeGreaterThan(0)
    expect(win.topPad).toBe(0)
  })
})

describe('computeGridMetrics', () => {
  it('fits as many columns as possible within the usable width', () => {
    const m = computeGridMetrics(1200, 280, 16, 18)
    expect(m.columns).toBe(3)
    expect(m.cardWidth).toBeGreaterThan(280)
    expect(m.cardWidth).toBeLessThanOrEqual(400)
    // Wider container fits another column instead of stretching cards forever.
    expect(computeGridMetrics(1400, 280, 16, 18).columns).toBe(4)
  })

  it('always yields at least one column in a narrow viewport', () => {
    const m = computeGridMetrics(240, 268, 16, 18)
    expect(m.columns).toBe(1)
    expect(m.cardWidth).toBe(204)
  })

  it('returns zero card width when padding exceeds the container', () => {
    const m = computeGridMetrics(10, 200, 12, 18)
    expect(m.columns).toBe(1)
    expect(m.cardWidth).toBe(0)
  })
})

describe('computeVirtualGrid', () => {
  it('maps row windows back to item index ranges', () => {
    const win = computeVirtualGrid({
      scrollTop: 700,
      viewportHeight: 660,
      itemCount: 1000,
      columns: 4,
      rowHeight: 326,
      gap: 16,
      overscan: 1
    })
    const stride = 342
    const firstRow = Math.floor(700 / stride)
    expect(win.start).toBe(firstRow - 1)
    expect(win.startIndex).toBe(win.start * 4)
    expect(win.endIndex).toBe(win.end * 4)
    expect(win.columns).toBe(4)
  })

  it('clamps the final row of a partially filled grid', () => {
    const columns = 5
    const itemCount = 43 // 9 rows, last row has 3 cards
    const win = computeVirtualGrid({
      scrollTop: 999_999,
      viewportHeight: 500,
      itemCount,
      columns,
      rowHeight: 300,
      gap: 10,
      overscan: 2
    })
    expect(win.end).toBe(Math.ceil(itemCount / columns))
    expect(win.endIndex).toBe(itemCount)
  })

  it('virtualizes a huge grid to a small constant number of DOM cards', () => {
    const win = computeVirtualGrid({
      scrollTop: 500_000,
      viewportHeight: 900,
      itemCount: 50_000,
      columns: 6,
      rowHeight: 320,
      gap: 16,
      overscan: 1
    })
    const rendered = win.endIndex - win.startIndex
    // 900px viewport / 336px rows ≈ 3-4 rows + 2 overscan rows → under 40 cards out of 50k.
    expect(rendered).toBeLessThan(40)
    expect(rendered).toBeGreaterThan(0)
  })

  it('supports zero columns defensively', () => {
    const win = computeVirtualGrid({ scrollTop: 0, viewportHeight: 400, itemCount: 10, columns: 0, rowHeight: 200 })
    expect(win.columns).toBe(1)
    expect(win.endIndex).toBeLessThanOrEqual(10)
  })
})

describe('nextIndex', () => {
  it('handles boundaries and empty lists', () => {
    expect(nextIndex(0, 1, 0)).toBe(-1)
    expect(nextIndex(-1, 1, 5)).toBe(0)
    expect(nextIndex(-1, -1, 5)).toBe(4)
    expect(nextIndex(4, 1, 5)).toBe(4)
    expect(nextIndex(0, -1, 5)).toBe(0)
    expect(nextIndex(2, 1, 5)).toBe(3)
  })
})
