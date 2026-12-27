import { describe, expect, it } from 'vitest'
import { trapTargetIndex } from './modal'

describe('modal focus trap wrap-around', () => {
  it('wraps forward from the last element to the first', () => {
    expect(trapTargetIndex(4, 3, false)).toBe(0)
  })
  it('wraps backward from the first element to the last', () => {
    expect(trapTargetIndex(4, 0, true)).toBe(3)
  })
  it('lets the browser move focus naturally in the middle', () => {
    expect(trapTargetIndex(4, 1, false)).toBeNull()
    expect(trapTargetIndex(4, 2, true)).toBeNull()
  })
  it('pulls focus back inside when it escaped the dialog', () => {
    expect(trapTargetIndex(4, -1, false)).toBe(0)
    expect(trapTargetIndex(4, -1, true)).toBe(3)
  })
  it('does nothing when the dialog has no focusable elements', () => {
    expect(trapTargetIndex(0, -1, false)).toBeNull()
  })
  it('keeps a single focusable element focused both ways', () => {
    expect(trapTargetIndex(1, 0, false)).toBe(0)
    expect(trapTargetIndex(1, 0, true)).toBe(0)
  })
})
