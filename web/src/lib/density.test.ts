import { describe, expect, it } from 'vitest'
import { parseDensityMode } from './density.svelte'

describe('parseDensityMode', () => {
  it('accepts compact, everything else is the normal default', () => {
    expect(parseDensityMode('compact')).toBe('compact')
    expect(parseDensityMode('normal')).toBe('normal')
    expect(parseDensityMode(null)).toBe('normal')
    expect(parseDensityMode(undefined)).toBe('normal')
    expect(parseDensityMode('cozy')).toBe('normal')
    expect(parseDensityMode('')).toBe('normal')
  })
})
