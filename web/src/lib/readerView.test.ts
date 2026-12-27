import { describe, expect, it } from 'vitest'
import { parseReaderView } from './readerView.svelte'

describe('parseReaderView', () => {
  it('defaults to HTML when nothing is stored', () => {
    expect(parseReaderView(null)).toBe('html')
    expect(parseReaderView(undefined)).toBe('html')
    expect(parseReaderView('')).toBe('html')
    expect(parseReaderView('bogus')).toBe('html')
  })

  it('respects a stored choice', () => {
    expect(parseReaderView('markdown')).toBe('markdown')
    expect(parseReaderView('html')).toBe('html')
  })
})
