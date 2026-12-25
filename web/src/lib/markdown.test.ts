import { describe, expect, it } from 'vitest'
import {
  MARKDOWN_ALLOWED_ATTR,
  MARKDOWN_ALLOWED_TAGS,
  renderMarkdown
} from './markdown'

describe('markdown sanitizer allowlists', () => {
  it('forbids eager-loading media and vector/math payloads', () => {
    for (const tag of ['source', 'video', 'audio', 'track', 'svg', 'math', 'iframe', 'form', 'style']) {
      expect(MARKDOWN_ALLOWED_TAGS).not.toContain(tag)
    }
  })

  it('forbids srcset and app hooks; only href/src carry URLs', () => {
    for (const attr of ['srcset', 'sizes', 'class', 'id', 'style', 'poster', 'background', 'data-src']) {
      expect(MARKDOWN_ALLOWED_ATTR).not.toContain(attr)
    }
    expect(MARKDOWN_ALLOWED_ATTR).toContain('src')
    expect(MARKDOWN_ALLOWED_ATTR).toContain('href')
  })
})

// DOMPurify + template post-processing need a DOM; in a plain node
// vitest environment these are skipped rather than faked.
describe.skipIf(typeof document === 'undefined')('renderMarkdown (DOM)', () => {
  it('strips srcset/video/svg/class/id and lazy-loads img src', () => {
    const html = renderMarkdown(
      '<img src="https://example.com/a.png" srcset="https://example.com/b.png 2x" class="x" id="y">' +
        '<video src="https://example.com/v.mp4"></video>' +
        '<svg><a href="https://example.com"><text>x</text></a></svg>' +
        '<p class="z" id="w">hi</p>'
    )
    expect(html).not.toContain('srcset')
    expect(html).not.toContain('<video')
    expect(html).not.toContain('<svg')
    expect(html).not.toContain('class="x"')
    expect(html).not.toContain('id="y"')
    expect(html).not.toContain('class="z"')
    // Remote image is parked in data-src until it scrolls into view.
    expect(html).toContain('data-src="https://example.com/a.png"')
    expect(html).not.toContain(' src="https://example.com/a.png"')
  })

  it('keeps code language as data-lang without keeping class', () => {
    const html = renderMarkdown('```ts\nconst a = 1\n```')
    expect(html).toContain('data-lang="TS"')
    expect(html).not.toContain('language-ts')
  })

  it('disables task-list checkboxes and drops other inputs', () => {
    const html = renderMarkdown('- [ ] todo\n\n<input type="text" value="x">')
    expect(html).toContain('type="checkbox"')
    expect(html).toContain('disabled')
    expect(html).not.toContain('type="text"')
  })

  it('neutralizes javascript: links', () => {
    const html = renderMarkdown('[x](javascript:alert(1))')
    expect(html).not.toContain('javascript:')
  })
})
