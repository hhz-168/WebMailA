import { describe, expect, it } from 'vitest'
import {
  countHtmlImages,
  dataUriToFile,
  htmlTextContent,
  planClipboardPaste,
  preparePastedHtml,
  resolvePastedImageToken
} from './clipboardPaste'

// 1x1 transparent PNG, plus two distinct payloads so order is checkable.
const PNG_A =
  'data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8Xw8AAwMCAO+ip1sAAAAASUVORK5CYII='
const PNG_B = 'data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII='
const JPG_C = 'data:image/jpeg;base64,/9j/4AAQSkZJRgABAQAAAQABAAD/2Q=='

const pngFile = { type: 'image/png', name: 'image.png', size: 1234 }

describe('planClipboardPaste', () => {
  it('GitNoteA multi-image copy: HTML wins over the single bitmap file', () => {
    // GitNoteA puts only the first image in image/png; text/html has
    // the text and every image as a data URI. The old files-first
    // handling pasted just that first image.
    const html =
      `<p>第一段</p><p><img src="${PNG_A}" alt="a.png"></p>` +
      `<p>第二段</p><p><img src="${PNG_B}" alt="b.png"></p>` +
      `<p><img src="${JPG_C}" alt="c.jpg"></p><p>結尾</p>`
    expect(planClipboardPaste({ files: [pngFile], html })).toBe('html')
  })

  it('multi-image HTML without text still wins over one bitmap', () => {
    const html = `<img src="${PNG_A}"><img src="${PNG_B}">`
    expect(planClipboardPaste({ files: [pngFile], html })).toBe('html')
  })

  it('lone copied image keeps the file path (upload inline, no hotlink)', () => {
    const html = `<meta charset="utf-8"><img src="https://example.com/cat.png">`
    expect(planClipboardPaste({ files: [pngFile], html })).toBe('files')
    const gitNoteSingle = `<img src="${PNG_A}" alt="a.png">`
    expect(planClipboardPaste({ files: [pngFile], html: gitNoteSingle })).toBe('files')
  })

  it('screenshot / copied files with no HTML use the file path', () => {
    expect(planClipboardPaste({ files: [pngFile], html: '' })).toBe('files')
    expect(
      planClipboardPaste({ files: [{ type: 'application/pdf', name: 'a.pdf' }], html: '' })
    ).toBe('files')
  })

  it('a copied non-image file is never shadowed by HTML', () => {
    const html = '<p>report</p><img src="https://example.com/x.png">'
    expect(
      planClipboardPaste({ files: [{ type: 'application/pdf', name: 'a.pdf' }], html })
    ).toBe('files')
  })

  it('webpage rich copy with a bitmap preview uses the HTML', () => {
    const html =
      '<p>新聞內文</p><img src="https://example.com/1.jpg"><img src="https://example.com/2.jpg">'
    expect(planClipboardPaste({ files: [pngFile], html })).toBe('html')
    expect(planClipboardPaste({ files: [], html })).toBe('html')
  })

  it('plain paste with neither files nor HTML stays default', () => {
    expect(planClipboardPaste({ files: [], html: '' })).toBe('default')
    expect(planClipboardPaste({ files: [], html: '  ' })).toBe('default')
  })

  it('several image files are not shadowed by a single-image HTML', () => {
    const html = `<img src="${PNG_A}">`
    expect(planClipboardPaste({ files: [pngFile, pngFile], html })).toBe('files')
  })
})

describe('preparePastedHtml', () => {
  it('extracts every data-URI image in order, keeping text and positions', () => {
    const html =
      `<p>第一段</p><img src="${PNG_A}" alt="a.png">` +
      `<p>第二段</p><img src="${PNG_B}" alt="b.png">` +
      `<img src="${JPG_C}" alt="c.jpg"><p>結尾</p>`
    const prepared = preparePastedHtml(html, [pngFile], 'test')
    expect(prepared.droppedImages).toBe(0)
    expect(prepared.uploads).toHaveLength(3)
    expect(prepared.uploads.map((u) => u.alt)).toEqual(['a.png', 'b.png', 'c.jpg'])
    expect(
      prepared.uploads.map((u) => (u.source.kind === 'data-uri' ? u.source.mime : ''))
    ).toEqual(['image/png', 'image/png', 'image/jpeg'])
    expect(
      prepared.uploads.map((u) => (u.source.kind === 'data-uri' ? u.source.fileName : ''))
    ).toEqual(['a.png', 'b.png', 'c.jpg'])
    // No data URI is left in the HTML; placeholders sit where the
    // images were, in the same order, around the same text.
    expect(prepared.html).not.toContain('data:image')
    const positions = prepared.uploads.map((u) => prepared.html.indexOf(u.token))
    expect(positions[0]).toBeGreaterThan(prepared.html.indexOf('第一段'))
    expect(positions[0]).toBeLessThan(prepared.html.indexOf('第二段'))
    expect(positions[1]).toBeGreaterThan(prepared.html.indexOf('第二段'))
    expect(positions[2]).toBeGreaterThan(positions[1])
    expect(positions[2]).toBeLessThan(prepared.html.indexOf('結尾'))
    expect(countHtmlImages(prepared.html)).toBe(3)
  })

  it('resolving tokens yields uploaded /api paths in the original order', () => {
    const html = `<p>x</p><img src="${PNG_A}" alt="a"><img src="${PNG_B}" alt="b"><img src="${JPG_C}" alt="c">`
    const prepared = preparePastedHtml(html, [pngFile], 'test')
    let resolved = prepared.html
    prepared.uploads.forEach((upload, i) => {
      const path = `/api/uploads/up${i + 1}`
      resolved = resolvePastedImageToken(resolved, upload.token, { src: path, dataPath: path })
    })
    expect(resolved).not.toContain('pasted-pending')
    const srcs = [...resolved.matchAll(/<img src="([^"]+)"/g)].map((m) => m[1])
    expect(srcs).toEqual(['/api/uploads/up1', '/api/uploads/up2', '/api/uploads/up3'])
    // A failed upload with no fallback removes only that image.
    const failed = resolvePastedImageToken(prepared.html, prepared.uploads[1].token, null)
    expect(countHtmlImages(failed)).toBe(2)
    expect(failed).toContain(prepared.uploads[0].token)
    expect(failed).toContain(prepared.uploads[2].token)
  })

  it('keeps http(s) and own /api images untouched (webpage paste)', () => {
    const html =
      '<p>t</p><img src="https://example.com/1.jpg" alt="one">' +
      '<img src="http://127.0.0.1:8091/api/uploads/abc" data-path="/api/uploads/abc" alt="own">'
    const prepared = preparePastedHtml(html, [], 'test')
    expect(prepared.uploads).toHaveLength(0)
    expect(prepared.droppedImages).toBe(0)
    expect(prepared.html).toBe(html)
  })

  it('maps file:/relative images to clipboard files in order, drops the rest visibly', () => {
    // Word temp-file srcs / GitNoteA relative paths when embedding
    // was skipped: only the clipboard bitmap(s) can stand in.
    const html =
      '<p>內文</p><img src="file:///C:/Temp/clip_image001.png" alt="圖一">' +
      '<img src="attachments/second.png" alt="圖二">'
    const prepared = preparePastedHtml(html, [pngFile], 'test')
    expect(prepared.uploads).toHaveLength(1)
    expect(prepared.uploads[0].source).toEqual({ kind: 'clipboard-file', fileIndex: 0 })
    expect(prepared.droppedImages).toBe(1)
    expect(prepared.html).toContain('圖二')
    expect(prepared.html).not.toContain('file:///')
    expect(prepared.html).not.toContain('attachments/second.png')
    expect(countHtmlImages(prepared.html)).toBe(1)
  })

  it('prefers a data-URI src over an unusable data-path', () => {
    const html = `<img data-path="attachments/a.png" src="${PNG_A}" alt="a">`
    const prepared = preparePastedHtml(html, [], 'test')
    expect(prepared.uploads).toHaveLength(1)
    expect(prepared.uploads[0].source.kind).toBe('data-uri')
  })

  it('tokens are unique per paste seed', () => {
    const html = `<img src="${PNG_A}">`
    const one = preparePastedHtml(html, [], 'aaa')
    const two = preparePastedHtml(html, [], 'bbb')
    expect(one.uploads[0].token).not.toBe(two.uploads[0].token)
  })
})

describe('dataUriToFile', () => {
  it('decodes base64 PNG/JPEG payloads with type and name', async () => {
    const png = dataUriToFile(PNG_A, 'a.png')
    expect(png?.type).toBe('image/png')
    expect(png?.name).toBe('a.png')
    expect(png?.size).toBeGreaterThan(0)
    const head = new Uint8Array(await png!.arrayBuffer())
    expect([...head.slice(0, 4)]).toEqual([0x89, 0x50, 0x4e, 0x47])
    const jpg = dataUriToFile(JPG_C, 'c.jpg')
    expect(jpg?.type).toBe('image/jpeg')
    const jpgHead = new Uint8Array(await jpg!.arrayBuffer())
    expect([...jpgHead.slice(0, 2)]).toEqual([0xff, 0xd8])
  })

  it('decodes a URL-encoded SVG data URI', async () => {
    const svg = dataUriToFile(
      'data:image/svg+xml;charset=utf-8,' + encodeURIComponent('<svg xmlns="http://www.w3.org/2000/svg"/>'),
      'icon.svg'
    )
    expect(svg?.type).toBe('image/svg+xml')
    expect(await svg!.text()).toContain('<svg')
  })

  it('rejects non-image and malformed data URIs', () => {
    expect(dataUriToFile('data:text/html;base64,PHNjcmlwdD4=', 'x.html')).toBeNull()
    expect(dataUriToFile('https://example.com/a.png', 'a.png')).toBeNull()
    expect(dataUriToFile('data:image/png;base64,', 'a.png')).toBeNull()
  })
})

describe('htmlTextContent', () => {
  it('ignores tags, comments and alt text', () => {
    expect(htmlTextContent(`<!--StartFragment--><p>你好 <b>世界</b></p><img alt="圖">`)).toBe(
      '你好 世界'
    )
    expect(htmlTextContent(`<img src="${PNG_A}" alt="只有 alt">`)).toBe('')
  })
})
