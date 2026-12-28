import { describe, expect, it } from 'vitest'
import { searchQueryWarnings } from './searchQuery'

describe('searchQueryWarnings', () => {
  it('warns on unknown is:/has: values (backend matches nothing)', () => {
    expect(searchQueryWarnings('is:banana')).toHaveLength(1)
    expect(searchQueryWarnings('is:banana')[0]).toContain('is:banana')
    expect(searchQueryWarnings('has:video')).toHaveLength(1)
    expect(searchQueryWarnings('is:')).toHaveLength(1)
    expect(searchQueryWarnings('has:')).toHaveLength(1)
  })

  it('warns on empty value operators', () => {
    expect(searchQueryWarnings('from:')[0]).toContain('寄件人')
    expect(searchQueryWarnings('to: subject:')).toHaveLength(2)
    expect(searchQueryWarnings('tag:')).toHaveLength(1)
    expect(searchQueryWarnings('標籤:')).toHaveLength(1)
  })

  it('warns on unknown category; full-width colon/operators now work', () => {
    expect(searchQueryWarnings('category:banana')).toHaveLength(1)
    expect(searchQueryWarnings('標籤：工作')).toEqual([])
    expect(searchQueryWarnings('from：maya')).toEqual([])
    expect(searchQueryWarnings('ｆｒｏｍ：ｍａｙａ　ｉｓ：ｕｎｒｅａｄ')).toEqual([])
  })

  it('warns on unknown operators and keeps quoted phrases together', () => {
    expect(searchQueryWarnings('foo:bar')).toHaveLength(1)
    expect(searchQueryWarnings('"is:banana 不是條件"')).toEqual([])
    expect(searchQueryWarnings('「quarterly report」')).toEqual([])
    // Full-width quotes delimit a phrase (backend parity, slice B).
    expect(searchQueryWarnings('\uff02is:banana 不是條件\uff02')).toEqual([])
    expect(searchQueryWarnings('"from:maya"')).toEqual([])
  })

  it('stays quiet for valid operators and plain terms', () => {
    expect(searchQueryWarnings('')).toEqual([])
    expect(searchQueryWarnings('is:unread from:maya')).toEqual([])
    expect(searchQueryWarnings('is:未讀 has:附件 tag:專案 category:主要')).toEqual([])
    expect(searchQueryWarnings('subject:報價 to:ken label:工作')).toEqual([])
    // URLs are literal search terms on the backend.
    expect(searchQueryWarnings('http://example.com 會議')).toEqual([])
  })

  it('reports each bad token once alongside good ones', () => {
    const warnings = searchQueryWarnings('is:unread is:banana from:')
    expect(warnings).toHaveLength(2)
  })
})
