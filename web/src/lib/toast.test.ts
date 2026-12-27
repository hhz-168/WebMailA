import { describe, expect, it } from 'vitest'
import { defaultToastTtl } from './toast.svelte'

describe('defaultToastTtl', () => {
  it('error toasts do not auto-dismiss', () => {
    expect(defaultToastTtl('error', false)).toBe(0)
    expect(defaultToastTtl('error', true)).toBe(0)
  })
  it('undoable toasts get a long window', () => {
    expect(defaultToastTtl('success', true)).toBeGreaterThanOrEqual(8000)
  })
  it('plain toasts stay brief', () => {
    expect(defaultToastTtl('info', false)).toBe(3600)
    expect(defaultToastTtl('success', false)).toBe(3600)
  })
})
