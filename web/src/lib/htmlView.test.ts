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
  it('counts background attributes and CSS url() references', () => {
    expect(
      countRemoteImages(
        '<td background="https://a.example/bg.jpg"></td>' +
          '<div style="background:url(https://b.example/x.png)"></div>'
      )
    ).toBe(2)
  })
  it('counts unquoted, srcset, data-src, picture, poster and svg image forms', () => {
    // Every form buildHtmlSrcdoc blocks must be counted, or the
    // placeholder shows with no banner button to load it.
    expect(countRemoteImages('<img src=https://a.example/u.png>')).toBe(1)
    expect(countRemoteImages('<td background=https://a.example/bg.jpg>')).toBe(1)
    expect(countRemoteImages('<img srcset="https://a.example/a.png 1x">')).toBe(1)
    expect(countRemoteImages('<img data-src="https://a.example/lazy.png" src="data:,">')).toBe(1)
    expect(
      countRemoteImages('<picture><source srcset="https://a.example/a.webp"><img></picture>')
    ).toBe(1)
    expect(countRemoteImages('<video poster="https://a.example/p.jpg"></video>')).toBe(1)
    expect(countRemoteImages('<svg><image href="https://a.example/s.png"/></svg>')).toBe(1)
    expect(countRemoteImages('<img src="cid:logo@bank">')).toBe(0)
  })

  it('counts entity-encoded remote URLs (browser decodes them before fetching)', () => {
    expect(countRemoteImages('<img src="https&#58;//e.example/x.png">')).toBe(1)
    expect(countRemoteImages('<img src="https:&#47;&#47;e.example/x.png">')).toBe(1)
    expect(countRemoteImages('<img src="&#104;ttps://e.example/x.png">')).toBe(1)
  })
})

// DOMParser needs a DOM; skipped in plain node vitest like markdown.test.
// The same cases are exercised in a real Chrome via
// ~/workspace/webmaila-verify/probe-htmlview.mjs.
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
  it('unwraps a body-wrapping form instead of blanking the mail', () => {
    const out = buildHtmlSrcdoc(
      '<body><form name="form1"><table><tr><td>通知內容</td></tr></table></form></body>',
      opts
    )
    expect(out).toContain('通知內容')
    expect(out).not.toContain('<form')
  })
  it('keeps form-control values as text, hidden/password stay hidden', () => {
    const out = buildHtmlSrcdoc(
      '<form><input value="12345"><input type="hidden" value="SECRET">' +
        '<input type="password" value="hunter2"><button>確認付款</button>' +
        '<select><option>甲</option><option selected>乙</option></select>' +
        '<textarea>文字區域</textarea></form>',
      opts
    )
    expect(out).toContain('12345')
    expect(out).toContain('確認付款')
    expect(out).toContain('乙')
    expect(out).toContain('文字區域')
    expect(out).not.toContain('SECRET')
    expect(out).not.toContain('hunter2')
    expect(out).not.toContain('<input')
    expect(out).not.toContain('<button')
    expect(out).not.toContain('<select')
    expect(out).not.toContain('<textarea')
  })
  it('keeps fallback content and blocks every remote-media form', () => {
    const out = buildHtmlSrcdoc(
      '<template><p>TEMPLATE內容</p></template><noscript><p>NOSCRIPT內容</p></noscript>' +
        '<iframe src="https://e.example/f">IFRAME備援</iframe><object>OBJECT備援</object>' +
        '<picture><source srcset="https://e.example/a.webp"><img alt="圖"></picture>' +
        '<video src="https://e.example/v.mp4" poster="https://e.example/p.jpg">VIDEO備援</video>' +
        '<svg><image href="https://e.example/s.png"/></svg>' +
        '<map><area alt="區域" href="javascript:alert(1)"></map>',
      opts
    )
    for (const want of ['TEMPLATE內容', 'NOSCRIPT內容', 'IFRAME備援', 'OBJECT備援', 'VIDEO備援']) {
      expect(out).toContain(want)
    }
    expect(out).not.toContain('https://e.example/a.webp"')
    expect(out).not.toContain('src="https://e.example/v.mp4"')
    expect(out).not.toContain('poster="https://e.example/p.jpg"')
    expect(out).not.toContain('href="https://e.example/s.png"')
    expect(out).not.toContain('javascript:')
    expect(out).not.toContain('<iframe')
  })
  it('frameset, srcset-only, data-src, cid background and body-hiding CSS', () => {
    const frames = buildHtmlSrcdoc(
      '<frameset><frame src="https://e.example/f.html"></frameset>',
      opts
    )
    expect(frames).not.toContain('<frame')
    expect(frames).toContain('框架內容未載入')
    const srcset = buildHtmlSrcdoc('<img srcset="https://e.example/a.png 1x" alt="圖">', {
      ...opts,
      loadRemoteImages: true
    })
    expect(srcset).toContain('src="https://e.example/a.png"')
    const lazy = buildHtmlSrcdoc(
      '<img data-src="https://e.example/lazy.png" src="data:image/gif;base64,R0lGOD" alt="圖">',
      opts
    )
    expect(lazy).toContain('data-remote-src="https://e.example/lazy.png"')
    const bg = buildHtmlSrcdoc(
      '<table><tr><td background="cid:logo@bank">格</td></tr></table>',
      opts
    )
    expect(bg).toContain('/api/emails/m-1/attachments/att-1')
    const hidden = buildHtmlSrcdoc('<style>body{display:none}</style><p>內容</p>', opts)
    expect(hidden).toContain('display:block !important')
  })

  it('slice C: dialog/popover, multiple select, placeholder, srcdoc, meta refresh, base, form action', () => {
    const out = buildHtmlSrcdoc(
      '<dialog>DIALOG內容</dialog><div popover>POPOVER內容</div>' +
        '<select multiple><option selected>甲選</option><option>乙</option><option selected>丙選</option></select>' +
        '<input placeholder="請輸入驗證碼"><button value="送出按鈕值"></button>' +
        '<iframe srcdoc="<p>SRCDOC內容</p>"></iframe>',
      opts
    )
    for (const want of ['DIALOG內容', 'POPOVER內容', '甲選', '丙選', '請輸入驗證碼', '送出按鈕值', 'SRCDOC內容']) {
      expect(out).toContain(want)
    }
    expect(out).not.toContain('popover=')
    expect(out).toMatch(/<dialog[^>]*open/)
    const refresh = buildHtmlSrcdoc(
      '<html><head><meta http-equiv="refresh" content="0;url=https://bank.example/landing"></head><body><p>正在轉址</p></body></html>',
      opts
    )
    expect(refresh).toContain('href="https://bank.example/landing"')
    expect(refresh).not.toContain('http-equiv="refresh"')
    const based = buildHtmlSrcdoc(
      '<html><head><base href="https://bank.example/mail/"></head><body><a href="pay.html">付款頁</a><img src="banner.png" alt="橫幅"></body></html>',
      opts
    )
    expect(based).toContain('href="https://bank.example/mail/pay.html"')
    expect(based).toContain('data-remote-src="https://bank.example/mail/banner.png"')
    expect(based).not.toContain('<base')
    const form = buildHtmlSrcdoc(
      '<form action="https://bank.example/pay"><button>前往付款</button></form>',
      opts
    )
    expect(form).toContain('href="https://bank.example/pay"')
    expect(form).not.toContain('<form')
  })
  it('slice C security: svg xlink javascript and SMIL href animation are stripped', () => {
    const out = buildHtmlSrcdoc(
      '<svg><a xlink:href="javascript:alert(1)"><text>點我</text></a>' +
        '<animate attributeName="href" values="javascript:alert(2)"/></svg>' +
        '<p onclick="x()">hi</p><a href="JaVaScRiPt:alert(3)">bad</a>',
      opts
    )
    expect(out.toLowerCase()).not.toContain('javascript:')
    expect(out).not.toContain('<animate')
    expect(out).toContain('點我')
  })
  it('picture source promotes over a data: placeholder img', () => {
    const out = buildHtmlSrcdoc(
      '<picture><source srcset="https://e.example/a.webp"><img src="data:image/gif;base64,R0lGOD" alt="圖"></picture>',
      opts
    )
    expect(out).toContain('data-remote-src="https://e.example/a.webp"')
  })
  it('keeps remote images after opt-in', () => {
    const out = buildHtmlSrcdoc('<img src="https://cdn.example/banner.png">', {
      ...opts,
      loadRemoteImages: true
    })
    expect(out).toContain('src="https://cdn.example/banner.png"')
  })
})

describe.skipIf(typeof DOMParser === 'undefined')('/api/ allowlist narrowed to own attachments', () => {
  const att = {
    id: 'att-1',
    name: 'x.png',
    mime: 'image/png',
    size: 10,
    contentId: 'cid1'
  } as never
  it('keeps own attachment URL, blocks other /api/ URLs', () => {
    const out = buildHtmlSrcdoc(
      '<img src="/api/emails/m-1/attachments/att-1">' +
        '<img src="/api/settings">' +
        '<img src="/api/emails/other/attachments/att-9">' +
        '<img src="/api/uploads/u1">',
      { emailId: 'm-1', attachments: [att], loadRemoteImages: false }
    )
    expect(out).toContain('/api/emails/m-1/attachments/att-1')
    expect(out).not.toContain('/api/settings')
    expect(out).not.toContain('/api/emails/other')
    expect(out).not.toContain('/api/uploads/u1')
  })
})

describe.skipIf(typeof document === 'undefined')('buildHtmlSrcdoc search highlighting', () => {
  const opts = { emailId: 'm-1', attachments: [], loadRemoteImages: false }
  it('marks body hits, keeps links/images, skips hidden and attributes', () => {
    const out = buildHtmlSrcdoc(
      '<p>預算預算 <a href="https://example.com/預算">預算連結</a></p>' +
        '<div style="display:none">預算隱藏</div>' +
        '<img src="cid:x" alt="預算圖片">' +
        '<script>alert("預算")</script>',
      { ...opts, searchTerms: ['預算'] }
    )
    expect((out.match(/data-search-hit="true"/g) ?? []).length).toBe(3)
    expect(out).toContain('href="https://example.com/預算"')
    expect(out).toContain('alt="預算圖片"')
    expect(out).not.toContain('alert')
    // Only the nonce-pinned navigation script may run.
    expect(out).toContain("script-src 'nonce-")
    expect((out.match(/<script/g) ?? []).length).toBe(1)
    expect(out).toContain('src="/search-hit-nav.js"')
  })
  it('no terms or no hits: no marks, no script, no CSP', () => {
    const plain = buildHtmlSrcdoc('<p>預算</p>', opts)
    expect(plain).not.toContain('search-hit')
    expect(plain).not.toContain('<script')
    const noHit = buildHtmlSrcdoc('<p>其他</p>', { ...opts, searchTerms: ['預算'] })
    expect(noHit).not.toContain('data-search-hit')
    expect(noHit).not.toContain('<script')
  })
})
