import { describe, expect, it } from 'vitest'
import {
  countBodySearchHits,
  countSearchHits,
  findSearchHits,
  highlightPartsForQuery,
  parseSearchHighlightTerms
} from './searchHighlight'

describe('parseSearchHighlightTerms', () => {
  it('free terms and quoted phrases highlight every field', () => {
    const terms = parseSearchHighlightTerms('預算 "quarterly report"')
    expect(terms.body).toEqual(['預算', 'quarterly report'])
    expect(terms.subject).toEqual(['預算', 'quarterly report'])
    expect(terms.sender).toEqual(['預算', 'quarterly report'])
  })

  it('field operators highlight only their own value, never the operator', () => {
    const terms = parseSearchHighlightTerms('from:maya subject:報價 to:ken 會議')
    expect(terms.sender).toEqual(['maya', '會議'])
    expect(terms.subject).toEqual(['報價', '會議'])
    expect(terms.recipient).toEqual(['ken', '會議'])
    expect(terms.body).toEqual(['會議'])
  })

  it('filter and unknown operators highlight nothing', () => {
    const terms = parseSearchHighlightTerms('tag:專案 is:unread has:attachment category:primary foo:bar')
    expect(terms).toEqual({ subject: [], sender: [], recipient: [], body: [] })
  })

  it('quoted operator-looking text is a literal phrase', () => {
    expect(parseSearchHighlightTerms('"from:maya"').body).toEqual(['from:maya'])
  })

  it('full-width operators and values normalize like the backend', () => {
    const terms = parseSearchHighlightTerms('ｆｒｏｍ：ＭＡＹＡ')
    expect(terms.sender).toEqual(['maya'])
    expect(terms.body).toEqual([])
  })
})

describe('findSearchHits', () => {
  it('counts every occurrence, case-insensitively', () => {
    expect(countSearchHits('Budget budget BUDGET', ['budget'])).toBe(3)
    expect(countSearchHits('預算預算表', ['預算'])).toBe(2)
  })

  it('single-character terms count too', () => {
    expect(countSearchHits('甲乙甲', ['甲'])).toBe(2)
  })

  it('full-width text matches half-width query with original offsets', () => {
    const hits = findSearchHits('Ｈｅｌｌｏ 世界 hello', ['hello'])
    expect(hits).toHaveLength(2)
    expect('Ｈｅｌｌｏ 世界 hello'.slice(hits[0].start, hits[0].end)).toBe('Ｈｅｌｌｏ')
  })

  it('longest term wins and hits never overlap', () => {
    const hits = findSearchHits('quarterly report quarterly', ['quarterly', 'quarterly report'])
    expect(hits.map((h) => h.term)).toEqual(['quarterly report', 'quarterly'])
    expect(countSearchHits('aaaa', ['aa'])).toBe(2)
  })

  it('regex metacharacters are literal', () => {
    expect(countSearchHits('價格 1.5 與 125', ['1.5'])).toBe(1)
    expect(countSearchHits('a+b aab', ['a+b'])).toBe(1)
  })
})

describe('highlightPartsForQuery', () => {
  it('marks only the subject value of subject:, not the operator', () => {
    const parts = highlightPartsForQuery('subject: 報價單', 'subject:報價', 'subject')
    expect(parts.filter((p) => p.hit).map((p) => p.text)).toEqual(['報價'])
  })

  it('body parts ignore from: values', () => {
    const parts = highlightPartsForQuery('maya 說會議延期', 'from:maya 會議', 'body')
    expect(parts.filter((p) => p.hit).map((p) => p.text)).toEqual(['會議'])
  })
})

describe('countBodySearchHits', () => {
  it('counts visible words, not link URLs or markup', () => {
    expect(countBodySearchHits('這是 **重要** 通知 [重要連結](https://x.example/重要)', ['重要'])).toBe(2)
    expect(countBodySearchHits('![重要圖片](/api/x.png)', ['重要'])).toBe(1)
  })
})
