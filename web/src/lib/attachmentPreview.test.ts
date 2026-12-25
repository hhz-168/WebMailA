import { describe, expect, it } from 'vitest'
import {
  DOCX_ALLOWED_ATTR,
  DOCX_ALLOWED_TAGS,
  parseDelimited,
  sanitizeDocxHtml
} from './attachmentPreview'

describe('docx sanitizer allowlists', () => {
  it('forbids eager-loading media and vector/math payloads', () => {
    for (const tag of ['source', 'video', 'audio', 'track', 'svg', 'math', 'iframe', 'form', 'input']) {
      expect(DOCX_ALLOWED_TAGS).not.toContain(tag)
    }
  })

  it('forbids srcset and app hooks; only href/src carry URLs', () => {
    for (const attr of ['srcset', 'sizes', 'class', 'id', 'style', 'poster', 'background']) {
      expect(DOCX_ALLOWED_ATTR).not.toContain(attr)
    }
    expect(DOCX_ALLOWED_ATTR).toContain('src')
    expect(DOCX_ALLOWED_ATTR).toContain('href')
  })
})

// DOMPurify + template post-processing need a DOM; in a plain node
// vitest environment these are skipped rather than faked.
describe.skipIf(typeof document === 'undefined')('sanitizeDocxHtml (DOM)', () => {
  it('strips srcset/video/class/id but keeps tables and data images', () => {
    const html = sanitizeDocxHtml(
      '<table class="t"><tr><td id="c">cell</td></tr></table>' +
        '<img src="data:image/png;base64,AAAA" srcset="https://example.com/b.png 2x">' +
        '<video src="https://example.com/v.mp4"></video>' +
        '<p onclick="alert(1)">hi</p>'
    )
    expect(html).toContain('<table>')
    expect(html).toContain('cell')
    expect(html).toContain('data:image/png')
    expect(html).not.toContain('srcset')
    expect(html).not.toContain('<video')
    expect(html).not.toContain('class=')
    expect(html).not.toContain('id=')
    expect(html).not.toContain('onclick')
  })

  it('drops non-http/data image sources and javascript: links', () => {
    const html = sanitizeDocxHtml(
      '<img src="file:///etc/passwd"><a href="javascript:alert(1)">x</a>'
    )
    expect(html).not.toContain('file://')
    expect(html).not.toContain('javascript:')
  })
})

describe('parseDelimited', () => {
  it('parses quoted fields and pads short rows', () => {
    const result = parseDelimited('a,"b,c"\n1\n', ',')
    expect(result.rows).toEqual([
      ['a', 'b,c'],
      ['1', '']
    ])
  })
})
