import { describe, expect, it } from 'vitest'
import {
  isRemoteImageUrl,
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


describe('isRemoteImageUrl', () => {
  it('flags third-party http/https/protocol-relative images', () => {
    expect(isRemoteImageUrl('https://tracker.example/pixel.gif')).toBe(true)
    expect(isRemoteImageUrl('http://example.com/a.png')).toBe(true)
    expect(isRemoteImageUrl('//cdn.example.com/a.png')).toBe(true)
  })
  it('keeps local inline (CID via /api) and data images unblocked', () => {
    expect(isRemoteImageUrl('/api/emails/e1/attachments/a1')).toBe(false)
    expect(isRemoteImageUrl('data:image/png;base64,iVBORw0KGgo=')).toBe(false)
    expect(isRemoteImageUrl('')).toBe(false)
  })
  it('treats the Tauri loopback API base as local', () => {
    expect(isRemoteImageUrl('http://127.0.0.1:54321/api/emails/e1/attachments/a1', 'http://127.0.0.1:54321')).toBe(false)
    expect(isRemoteImageUrl('http://127.0.0.1:54321.evil.example/api/x', 'http://127.0.0.1:54321')).toBe(true)
  })
})

describe.skipIf(typeof document === 'undefined')('renderMarkdown remote image blocking (DOM)', () => {
  it('parks remote images in data-remote-src and keeps local ones lazy', () => {
    const html = renderMarkdown(
      '![remote](https://example.com/a.png)\n\n![inline](/api/emails/e1/attachments/a1)',
      { blockRemoteImages: true }
    )
    expect(html).toContain('data-remote-src="https://example.com/a.png"')
    expect(html).not.toContain('data-src="https://example.com/a.png"')
    expect(html).toContain('data-src="/api/emails/e1/attachments/a1"')
  })
  it('does not block when the option is off', () => {
    const html = renderMarkdown('![remote](https://example.com/a.png)')
    expect(html).toContain('data-src="https://example.com/a.png"')
    expect(html).not.toContain('data-remote-src')
  })
})

describe.skipIf(typeof document === 'undefined')('renderMarkdown tables (DOM)', () => {
  it('drops the all-empty header row of key/value tables', () => {
    const html = renderMarkdown('|  |  |\n| --- | --- |\n| 客戶名稱：範例 | 系統通知時間：2026-12-23 |')
    expect(html).not.toContain('<thead>')
    expect(html).toContain('客戶名稱：範例')
    expect(html).toContain('md-table-wrap')
  })
  it('keeps a real header row', () => {
    const html = renderMarkdown('| 項目 | 金額 |\n| --- | --- |\n| 午餐 | 120 |')
    expect(html).toContain('<thead>')
    expect(html).toContain('項目')
  })
})
