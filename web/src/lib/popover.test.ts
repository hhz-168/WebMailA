import { describe, expect, it } from 'vitest'
import { computePopoverPosition } from './popover'

const viewport = { width: 1200, height: 800 }

describe('computePopoverPosition', () => {
  it('places below the anchor when there is room', () => {
    const pos = computePopoverPosition(
      { left: 100, right: 140, top: 200, bottom: 230, width: 40, height: 30 },
      { width: 248, height: 180 },
      viewport
    )
    expect(pos.placement).toBe('bottom')
    expect(pos.left).toBe(100)
    expect(pos.top).toBe(237)
    expect(pos.maxHeight).toBe(800 - 8 - 237)
  })

  it('flips above when below is too tight (anchor near window bottom)', () => {
    const pos = computePopoverPosition(
      { left: 100, right: 140, top: 700, bottom: 730, width: 40, height: 30 },
      { width: 248, height: 180 },
      viewport
    )
    expect(pos.placement).toBe('top')
    expect(pos.top).toBe(700 - 7 - 180)
    expect(pos.top + 180).toBeLessThanOrEqual(700 - 7)
  })

  it('clamps horizontally inside the viewport (narrow sidebar / right edge)', () => {
    const pos = computePopoverPosition(
      { left: 1100, right: 1140, top: 200, bottom: 230, width: 40, height: 30 },
      { width: 248, height: 180 },
      viewport
    )
    expect(pos.left).toBe(1200 - 8 - 248)
    const leftEdge = computePopoverPosition(
      { left: 2, right: 42, top: 200, bottom: 230, width: 40, height: 30 },
      { width: 248, height: 180 },
      viewport
    )
    expect(leftEdge.left).toBe(8)
  })

  it('aligns to the anchor right edge when align=end', () => {
    const pos = computePopoverPosition(
      { left: 900, right: 1000, top: 200, bottom: 230, width: 100, height: 30 },
      { width: 248, height: 180 },
      viewport,
      { align: 'end' }
    )
    expect(pos.left).toBe(1000 - 248)
  })

  it('caps maxHeight/maxWidth to the viewport on short windows', () => {
    const short = { width: 360, height: 320 }
    const pos = computePopoverPosition(
      { left: 20, right: 60, top: 140, bottom: 170, width: 40, height: 30 },
      { width: 400, height: 400 },
      short
    )
    expect(pos.maxWidth).toBe(360 - 16)
    expect(pos.left).toBeGreaterThanOrEqual(8)
    expect(pos.left + Math.min(400, pos.maxWidth)).toBeLessThanOrEqual(360 - 8)
    expect(pos.top).toBeGreaterThanOrEqual(8)
    expect(pos.top + pos.maxHeight).toBeLessThanOrEqual(320 - 8 + 1)
  })
})
