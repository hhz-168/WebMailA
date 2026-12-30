import { describe, expect, it } from 'vitest'
import { parseReaderView, resolveReaderDisplayMode } from './readerView.svelte'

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

describe('resolveReaderDisplayMode (merged HTML/Markdown/原始檔 switch)', () => {
  it('raw .md tab wins over the body-view preference', () => {
    expect(resolveReaderDisplayMode('markdown', 'html', true)).toBe('raw')
    expect(resolveReaderDisplayMode('markdown', 'markdown', false)).toBe('raw')
  })

  it('message tab follows the HTML/Markdown preference when HTML exists', () => {
    expect(resolveReaderDisplayMode('message', 'html', true)).toBe('html')
    expect(resolveReaderDisplayMode('message', 'markdown', true)).toBe('markdown')
  })

  it('plain-text mail effectively shows Markdown despite an HTML preference', () => {
    expect(resolveReaderDisplayMode('message', 'html', false)).toBe('markdown')
    expect(resolveReaderDisplayMode('message', 'markdown', false)).toBe('markdown')
  })
})
