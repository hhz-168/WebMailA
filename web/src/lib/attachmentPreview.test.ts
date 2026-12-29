import { describe, expect, it } from 'vitest'
import {
  DOCX_ALLOWED_ATTR,
  DOCX_ALLOWED_TAGS,
  parseDelimited,
  previewModeFor,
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

describe('executable attachments never preview', () => {
  it('ignores a lying kind/MIME for executable extensions', () => {
    expect(previewModeFor('invoice.pdf.exe', 'pdf')).toBe('none')
    expect(previewModeFor('archive.zip.exe', 'other')).toBe('none')
    expect(previewModeFor('run.bat', 'text')).toBe('none')
    expect(previewModeFor('invoice.exe.pdf', 'pdf')).toBe('pdf')
    expect(previewModeFor('photo.png', 'image')).toBe('image')
  })
})

import { attachmentChipAction, pdfPasswordPrompt } from './attachmentPreview'

describe('attachment chip primary action', () => {
  it('previews previewable files, opens Office for non-previewable Office, else downloads', () => {
    expect(attachmentChipAction({ previewable: true, office: true })).toBe('preview')
    expect(attachmentChipAction({ previewable: true, office: false })).toBe('preview')
    expect(attachmentChipAction({ previewable: false, office: true })).toBe('office')
    expect(attachmentChipAction({ previewable: false, office: false })).toBe('download')
  })
})

describe('pdf password prompt reason', () => {
  it('marks only pdf.js INCORRECT_PASSWORD (2) as a wrong-password retry', () => {
    expect(pdfPasswordPrompt(1)).toEqual({ incorrect: false })
    expect(pdfPasswordPrompt(2)).toEqual({ incorrect: true })
    expect(pdfPasswordPrompt(undefined)).toEqual({ incorrect: false })
    expect(pdfPasswordPrompt('2')).toEqual({ incorrect: false })
  })
})

describe('previewModeFor non-previewable images', () => {
  it('HEIC/TIFF download instead of a broken image preview', () => {
    for (const name of ['photo.heic', 'photo.HEIF', 'scan.tiff', 'scan.tif']) {
      expect(previewModeFor(name, 'image')).toBe('none')
    }
    expect(previewModeFor('photo.jpg', 'image')).toBe('image')
    expect(previewModeFor('photo.png')).toBe('image')
  })
})
