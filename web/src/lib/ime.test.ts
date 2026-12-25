import { describe, expect, it } from 'vitest'
import { isImeComposing } from './ime'

describe('isImeComposing', () => {
  it('detects an in-progress composition', () => {
    expect(isImeComposing({ isComposing: true })).toBe(true)
  })
  it('detects the legacy 229 process key code', () => {
    expect(isImeComposing({ keyCode: 229 })).toBe(true)
  })
  it('plain Enter is not composing', () => {
    expect(isImeComposing({ isComposing: false, keyCode: 13 })).toBe(false)
    expect(isImeComposing({})).toBe(false)
  })
})
