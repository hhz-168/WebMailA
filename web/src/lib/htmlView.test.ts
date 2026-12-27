import { describe, expect, it } from 'vitest'
import { buildHtmlSrcdoc, countRemoteImages } from './htmlView'

describe('countRemoteImages', () => {
  it('counts http/https/protocol-relative img sources', () => {
    expect(
      countRemoteImages(
        '<img src="https://a.example/x.png"><img src=\'//b.example/y.png\'><img src="cid:z">'
      )
    ).toBe(2)
  })
})

// DOMParser needs a DOM; skipped in plain node vitest like markdown.test.
describe.skipIf(typeof document === 'undefined')('buildHtmlSrcdoc (DOM)', () => {
  const opts = {
    emailId: 'm-1',
    attachments: [
      { id: 'att-1', name: 'logo.png', mime: 'image/png', size: 3, kind: 'image' as const, office: false, contentId: 'logo@bank' }
    ],
    loadRemoteImages: false
  }
  it('strips scripts/handlers, rewrites cid, blocks remote, new-tab links', () => {
    const out = buildHtmlSrcdoc(
      '<script>alert(1)</script><p onclick="x()">hi</p>' +
        '<img src="cid:logo@bank"><img src="https://cdn.example/banner.png">' +
        '<a href="https://example.com">go</a><a href="javascript:alert(1)">bad</a>',
      opts
    )
    expect(out).not.toContain('<script')
    expect(out).not.toContain('onclick')
    expect(out).toContain('/api/emails/m-1/attachments/att-1')
    expect(out).not.toContain('src="https://cdn.example/banner.png"')
    expect(out).toContain('data-remote-src="https://cdn.example/banner.png"')
    expect(out).toContain('target="_blank"')
    expect(out).not.toContain('javascript:')
  })
  it('keeps remote images after opt-in', () => {
    const out = buildHtmlSrcdoc('<img src="https://cdn.example/banner.png">', {
      ...opts,
      loadRemoteImages: true
    })
    expect(out).toContain('src="https://cdn.example/banner.png"')
  })
})
