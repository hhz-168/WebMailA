import { apiUrl } from './api'
import { isRemoteImageUrl } from './markdown'
import type { Attachment } from './types'

export interface HtmlViewOptions {
  emailId: string
  attachments: Attachment[]
  /** User opted in to remote images for this message. */
  loadRemoteImages: boolean
}

const PLACEHOLDER_SVG =
  'data:image/svg+xml;charset=utf-8,' +
  encodeURIComponent(
    '<svg xmlns="http://www.w3.org/2000/svg" width="600" height="120">' +
      '<rect width="100%" height="100%" fill="#eef1ee"/>' +
      '<rect x="1" y="1" width="598" height="118" fill="none" stroke="#9aa79d" stroke-dasharray="6 4"/>' +
      '<text x="50%" y="52%" font-family="sans-serif" font-size="15" fill="#5b6a5f" text-anchor="middle">遠端圖片已封鎖（點上方「顯示圖片」顯示）</text>' +
      '</svg>'
  )

/** Count remote images in raw mail HTML (for the opt-in banner).
 * Covers quoted and unquoted attributes, srcset/data-src lazy
 * images, <picture>/<source>, video poster/src, SVG <image>,
 * background= and CSS url() — every form buildHtmlSrcdoc blocks,
 * so blocked content always comes with a way to load it. */
export function countRemoteImages(html: string): number {
  const remote = String.raw`(?:https?:)?//`
  const patterns = [
    // img/input/source/video/audio/track src, poster, data-src
    new RegExp(String.raw`<(?:img|input|source|video|audio|track)\b[^>]*?\b(?:src|poster|data-src|data-original|data-lazy-src)\s*=\s*["']?\s*${remote}`, 'gi'),
    // srcset candidates (img/source)
    new RegExp(String.raw`\bsrcset\s*=\s*["'][^"']*?${remote}`, 'gi'),
    new RegExp(String.raw`\bsrcset\s*=\s*${remote}`, 'gi'),
    // background= attribute, quoted or not
    new RegExp(String.raw`\bbackground\s*=\s*["']?\s*${remote}`, 'gi'),
    // CSS url() in style attributes / style elements
    new RegExp(String.raw`url\(\s*["']?\s*${remote}`, 'gi'),
    // SVG <image href=...>
    new RegExp(String.raw`<image\b[^>]*?\b(?:xlink:href|href)\s*=\s*["']?\s*${remote}`, 'gi')
  ]
  return patterns.reduce((n, re) => n + (html.match(re)?.length ?? 0), 0)
}

function decodeCid(raw: string): string {
  let cid = raw.trim()
  try {
    cid = decodeURIComponent(cid)
  } catch {
    // Keep the raw form; matching below is still case-insensitive.
  }
  return cid.trim().replace(/^<|>$/g, '').trim().toLowerCase()
}

function srcsetFirst(srcset: string): string {
  const first = srcset.split(',')[0]?.trim() ?? ''
  return first.split(/\s+/)[0] ?? ''
}

/**
 * Build a safe srcdoc document for the original-HTML view.
 * The iframe itself is sandboxed without allow-scripts /
 * allow-same-origin; this pass additionally:
 * - removes scriptable/navigational elements (script, link, meta,
 *   base) while PRESERVING readable fallback content — form
 *   controls, iframe/object/template/noscript/canvas/frameset
 *   content becomes visible text instead of blanking the mail
 *   (the <form>-wrapped bank-mail bug, generalized);
 * - strips event handlers, javascript:/data: navigation URLs,
 *   form actions and ping trackers;
 * - rewrites cid: images (img, background, CSS url, SVG image)
 *   to local attachment URLs;
 * - parks every remote-media form (img src/srcset/data-src,
 *   picture source, video/audio/source/track/poster, SVG image,
 *   background, CSS url) behind a visible placeholder until the
 *   user opts in, and never fetches relative URLs from the app
 *   origin;
 * - forces links into a new tab.
 */
export function buildHtmlSrcdoc(html: string, options: HtmlViewOptions): string {
  const doc = new DOMParser().parseFromString(html, 'text/html')
  const cidMap = new Map<string, string>()
  for (const att of options.attachments) {
    if (att.contentId) {
      cidMap.set(
        decodeCid(att.contentId),
        apiUrl(`/api/emails/${options.emailId}/attachments/${att.id}`)
      )
    }
  }
  // /api/ URLs inside mail HTML are only trusted when they point at
  // THIS message's own attachments (our cid rewrite). Anything else
  // (/api/settings, another mail's attachment, uploads) is treated
  // as untrusted and never fetched from the app origin.
  const ownAttachmentUrls = new Set(
    options.attachments.map((att) =>
      apiUrl(`/api/emails/${options.emailId}/attachments/${att.id}`)
    )
  )
  const isOwnApiUrl = (url: string): boolean => {
    const clean = url.trim().split(/[?#]/)[0]
    return ownAttachmentUrls.has(clean) || ownAttachmentUrls.has(url.trim())
  }
  const cidUrl = (raw: string): string | null => {
    if (!/^cid:/i.test(raw.trim())) return null
    return cidMap.get(decodeCid(raw.trim().slice(4))) ?? null
  }
  const blockedTitle = '遠端圖片已封鎖，點上方「顯示圖片」顯示'

  // --- Elements that never carry readable content ---
  doc.querySelectorAll('script, link, meta, base').forEach((el) => el.remove())
  // Head <title> is metadata; a body/svg <title> is visible text.
  doc.querySelectorAll('title').forEach((el) => {
    if (el.parentElement?.tagName === 'HEAD') {
      el.remove()
    } else {
      const span = doc.createElement('span')
      span.textContent = el.textContent
      el.replaceWith(span)
    }
  })

  // --- Fallback-content elements: keep the readable version ---
  const unwrap = (el: Element) => el.replaceWith(...el.childNodes)
  doc.querySelectorAll('form, fieldset').forEach(unwrap)
  // <template> content is inert/invisible; mail that wraps the
  // body in one rendered blank. Unwrap its content fragment.
  doc.querySelectorAll('template').forEach((el) => {
    el.replaceWith(...(el as HTMLTemplateElement).content.childNodes)
  })
  // Frameset mail: frame content is remote and cannot load;
  // show a placeholder per frame instead of a blank frameset.
  doc.querySelectorAll('frame').forEach((el) => {
    const src = el.getAttribute('src') ?? ''
    const div = doc.createElement('div')
    div.textContent = src
      ? `【框架內容未載入：${src}】`
      : '【框架內容未載入】'
    el.replaceWith(div)
  })
  doc.querySelectorAll('frameset').forEach(unwrap)
  if (!doc.body) {
    const body = doc.createElement('body')
    body.append(...doc.documentElement.childNodes)
    doc.documentElement.appendChild(body)
  }
  doc.querySelectorAll('iframe, object').forEach((el) => {
    const hasText = (el.textContent ?? '').trim().length > 0
    if (hasText) {
      const div = doc.createElement('div')
      div.append(...el.childNodes)
      el.replaceWith(div)
    } else {
      const src = el.getAttribute('src') ?? el.getAttribute('data') ?? ''
      const div = doc.createElement('div')
      div.textContent = src ? `【嵌入內容已封鎖：${src}】` : '【嵌入內容已封鎖】'
      el.replaceWith(div)
    }
  })
  doc.querySelectorAll('embed').forEach((el) => {
    const src = el.getAttribute('src') ?? ''
    const div = doc.createElement('div')
    div.textContent = src ? `【嵌入內容已封鎖：${src}】` : '【嵌入內容已封鎖】'
    el.replaceWith(div)
  })
  // Canvas never paints without scripts; show its fallback text.
  doc.querySelectorAll('canvas').forEach((el) => {
    if ((el.textContent ?? '').trim()) {
      const span = doc.createElement('span')
      span.append(...el.childNodes)
      el.replaceWith(span)
    } else {
      el.remove()
    }
  })
  // Closed <details> hides mail content behind a click; open it.
  doc.querySelectorAll('details').forEach((el) => el.setAttribute('open', ''))

  // --- Form controls: values are content (amounts, codes) ---
  doc.querySelectorAll('button').forEach((el) => {
    const span = doc.createElement('span')
    span.append(...el.childNodes, ' ')
    el.replaceWith(span)
  })
  doc.querySelectorAll('textarea').forEach((el) => {
    const span = doc.createElement('span')
    span.textContent = ((el as HTMLTextAreaElement).value || el.textContent || '') + ' '
    el.replaceWith(span)
  })
  doc.querySelectorAll('select').forEach((el) => {
    const select = el as HTMLSelectElement
    const chosen =
      select.querySelector('option[selected]') ?? select.querySelector('option')
    const span = doc.createElement('span')
    span.textContent = (chosen?.textContent ?? '') + ' '
    el.replaceWith(span)
  })
  doc.querySelectorAll('input, keygen').forEach((el) => {
    const input = el as HTMLInputElement
    const type = (input.getAttribute('type') ?? 'text').toLowerCase()
    if (type === 'hidden' || type === 'file') {
      el.remove()
      return
    }
    if (type === 'image') {
      const img = doc.createElement('img')
      const src = input.getAttribute('src') ?? ''
      if (src) img.setAttribute('src', src)
      img.setAttribute('alt', input.getAttribute('alt') ?? '圖片按鈕')
      el.replaceWith(img)
      return
    }
    const span = doc.createElement('span')
    if (type === 'password') {
      span.textContent = input.value ? '••••••' : ''
    } else if (type === 'checkbox' || type === 'radio') {
      const mark = input.hasAttribute('checked') ? '☑' : '☐'
      const value = input.getAttribute('value') ?? ''
      span.textContent = value && value !== 'on' ? `${mark} ${value}` : mark
    } else {
      span.textContent = (input.getAttribute('value') ?? '') + ' '
    }
    el.replaceWith(span)
  })

  // --- Attribute / CSS cleaning ---
  const cleanCssUrls = (css: string): string =>
    css
      .replace(/@import[^;]+;/gi, '')
      .replace(/expression\s*\([^)]*\)/gi, '')
      .replace(/url\(\s*(['"]?)([^'")]+)\1\s*\)/gi, (whole, _q, rawUrl: string) => {
        const url = rawUrl.trim()
        const local = cidUrl(url)
        if (local) return `url("${local}")`
        if (/^data:/i.test(url) || isOwnApiUrl(url)) return whole
        if (isRemoteImageUrl(url)) {
          return options.loadRemoteImages ? whole : 'none'
        }
        // Relative / javascript: / unknown: never fetch from the
        // app origin or execute.
        return 'none'
      })

  doc.querySelectorAll('*').forEach((el) => {
    for (const attr of [...el.attributes]) {
      const name = attr.name.toLowerCase()
      if (
        name.startsWith('on') ||
        name === 'formaction' ||
        name === 'ping' ||
        name === 'autoplay'
      ) {
        el.removeAttribute(attr.name)
      }
    }
    const style = el.getAttribute('style')
    if (style) {
      el.setAttribute('style', cleanCssUrls(style))
    }
    const bg = el.getAttribute('background')
    if (bg) {
      const local = cidUrl(bg)
      if (local) {
        el.removeAttribute('background')
        const prev = el.getAttribute('style') ?? ''
        el.setAttribute('style', `${prev};background-image:url("${local}")`)
      } else if (isRemoteImageUrl(bg) && !options.loadRemoteImages) {
        el.removeAttribute('background')
        // Visible placeholder instead of a silently blank cell.
        const prev = el.getAttribute('style') ?? ''
        el.setAttribute(
          'style',
          prev +
            ';background-image:url("' +
            PLACEHOLDER_SVG +
            '");background-size:cover;background-repeat:no-repeat;'
        )
        el.setAttribute('title', '遠端背景圖片已封鎖，點上方「顯示圖片」顯示')
      } else if (!isRemoteImageUrl(bg) && !/^data:/i.test(bg)) {
        // Relative background would fetch from the app origin.
        el.removeAttribute('background')
      }
    }
  })

  doc.querySelectorAll('style').forEach((el) => {
    el.textContent = cleanCssUrls(el.textContent ?? '')
  })

  // --- Images: img / picture / SVG image ---
  const parkRemote = (img: Element, src: string) => {
    img.setAttribute('data-remote-src', src)
    img.setAttribute('src', PLACEHOLDER_SVG)
    if (!img.getAttribute('alt')) img.setAttribute('alt', '遠端圖片已封鎖')
    img.setAttribute('title', blockedTitle)
  }
  doc.querySelectorAll('img').forEach((img) => {
    let src = (img.getAttribute('src') ?? '').trim()
    const lazy =
      img.getAttribute('data-src') ??
      img.getAttribute('data-original') ??
      img.getAttribute('data-lazy-src')
    if ((!src || /^data:/i.test(src)) && lazy?.trim()) {
      src = lazy.trim()
    }
    if (!src) {
      const srcset = img.getAttribute('srcset') ?? img.getAttribute('data-srcset')
      if (srcset) src = srcsetFirst(srcset)
    }
    if (!options.loadRemoteImages) {
      img.removeAttribute('srcset')
      img.removeAttribute('sizes')
      img.removeAttribute('data-srcset')
    }
    if (!src) return
    const local = cidUrl(src)
    if (local) {
      img.setAttribute('src', local)
      img.removeAttribute('srcset')
      return
    }
    if (/^cid:/i.test(src)) {
      img.setAttribute('src', PLACEHOLDER_SVG)
      img.setAttribute('title', '內嵌圖片找不到對應附件')
      if (!img.getAttribute('alt')) img.setAttribute('alt', '內嵌圖片找不到對應附件')
      return
    }
    if (isRemoteImageUrl(src)) {
      if (!options.loadRemoteImages) parkRemote(img, src)
      else img.setAttribute('src', src)
      return
    }
    if (/^data:/i.test(src) || isOwnApiUrl(src)) {
      img.setAttribute('src', src)
      return
    }
    // Relative/unknown scheme: would resolve against the app
    // origin inside srcdoc. Park it visibly instead.
    img.setAttribute('src', PLACEHOLDER_SVG)
    img.setAttribute('title', '圖片路徑無法載入（相對路徑）')
    if (!img.getAttribute('alt')) img.setAttribute('alt', '圖片無法載入')
  })
  // <picture><source srcset>: promote to the img when it has no
  // usable src of its own, then drop sources (their srcset would
  // bypass the remote block).
  doc.querySelectorAll('picture').forEach((picture) => {
    const img = picture.querySelector('img')
    const sources = [...picture.querySelectorAll('source')]
    if (img && !(img.getAttribute('src') ?? '').trim()) {
      for (const source of sources) {
        const candidate =
          srcsetFirst(source.getAttribute('srcset') ?? '') ||
          (source.getAttribute('src') ?? '')
        if (candidate) {
          // Re-run the img logic by parking/loading directly.
          const local = cidUrl(candidate)
          if (local) img.setAttribute('src', local)
          else if (isRemoteImageUrl(candidate) && !options.loadRemoteImages) {
            parkRemote(img, candidate)
          } else if (isRemoteImageUrl(candidate) || /^data:/i.test(candidate)) {
            img.setAttribute('src', candidate)
          }
          break
        }
      }
    }
    sources.forEach((source) => source.remove())
  })
  // SVG <image>/<use> hrefs.
  doc.querySelectorAll('image, use').forEach((el) => {
    for (const name of ['href', 'xlink:href']) {
      const value = el.getAttribute(name)
      if (!value) continue
      const local = cidUrl(value)
      if (local) {
        el.setAttribute('href', local)
        el.removeAttribute('xlink:href')
      } else if (value.startsWith('#')) {
        // Internal reference: keep.
      } else if (isRemoteImageUrl(value) && options.loadRemoteImages) {
        el.setAttribute('href', value)
        el.removeAttribute('xlink:href')
      } else {
        el.removeAttribute(name)
      }
    }
  })

  // --- Media: video/audio/source/track/poster ---
  doc.querySelectorAll('video, audio').forEach((el) => {
    el.setAttribute('controls', '')
    el.setAttribute('preload', 'none')
    const poster = el.getAttribute('poster')
    if (poster) {
      const local = cidUrl(poster)
      if (local) el.setAttribute('poster', local)
      else if (isRemoteImageUrl(poster) && !options.loadRemoteImages) {
        el.removeAttribute('poster')
        el.setAttribute('title', blockedTitle)
      } else if (!isRemoteImageUrl(poster) && !/^data:/i.test(poster)) {
        el.removeAttribute('poster')
      }
    }
  })
  doc.querySelectorAll('video[src], audio[src], source[src], track[src]').forEach((el) => {
    const src = (el.getAttribute('src') ?? '').trim()
    const local = cidUrl(src)
    if (local) {
      el.setAttribute('src', local)
    } else if (isRemoteImageUrl(src) && options.loadRemoteImages) {
      el.setAttribute('src', src)
    } else if (/^data:/i.test(src)) {
      el.setAttribute('src', src)
    } else {
      // Blocked remote (or relative) media: no fetch until opt-in.
      el.removeAttribute('src')
      if (!el.getAttribute('title')) el.setAttribute('title', blockedTitle)
    }
  })

  // --- Links (a + area) ---
  doc.querySelectorAll('a, area').forEach((a) => {
    const href = (a.getAttribute('href') ?? '').trim()
    if (/^(https?:|mailto:)/i.test(href)) {
      a.setAttribute('href', href)
      a.setAttribute('target', '_blank')
      a.setAttribute('rel', 'noopener noreferrer')
    } else if (/^(tel:|sms:|#)/i.test(href)) {
      a.setAttribute('href', href)
      a.removeAttribute('target')
    } else {
      a.removeAttribute('href')
      a.removeAttribute('target')
    }
  })

  if (!doc.head) {
    const head = doc.createElement('head')
    doc.documentElement.insertBefore(head, doc.documentElement.firstChild)
  }
  const style = doc.createElement('style')
  style.textContent =
    'html,body{display:block !important;visibility:visible !important;opacity:1 !important;' +
    'margin:0;padding:12px;background:#fff;color:#222;overflow-wrap:break-word;' +
    'font-family:-apple-system,BlinkMacSystemFont,"Segoe UI","Noto Sans TC",sans-serif;}' +
    'img,video{max-width:100%;height:auto;}table{max-width:100%;}pre{overflow-x:auto;}'
  doc.head.appendChild(style)
  return '<!doctype html>\n' + doc.documentElement.outerHTML
}
