import { describe, expect, it } from 'vitest'
import { parseDisplayMode, unitCount } from './displayMode.svelte'

describe('parseDisplayMode', () => {
  it('accepts single, everything else is the conversation default', () => {
    expect(parseDisplayMode('single')).toBe('single')
    expect(parseDisplayMode('thread')).toBe('thread')
    expect(parseDisplayMode(null)).toBe('thread')
    expect(parseDisplayMode(undefined)).toBe('thread')
    expect(parseDisplayMode('singel')).toBe('thread')
    expect(parseDisplayMode('')).toBe('thread')
  })
})

describe('unitCount', () => {
  it('counts conversations in thread mode and messages in single mode', () => {
    expect(unitCount('thread', 3)).toBe('3 個對話')
    expect(unitCount('single', 3)).toBe('3 封郵件')
    expect(unitCount('single', 0)).toBe('0 封郵件')
  })
})
