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
      '<text x="50%" y="52%" font-family="sans-serif" font-size="15" fill="#5b6a5f" text-anchor="middle">遠端圖片已封鎖（點上方「載入遠端圖片」顯示）</text>' +
      '</svg>'
  )

/** Count remote images in raw mail HTML (for the opt-in banner). */
export function countRemoteImages(html: string): number {
  const matches = html.match(/<img[^>]+src\s*=\s*["']\s*(?:https?:)?\/\//gi)
  return matches ? matches.length : 0
}

/**
 * Build a safe srcdoc document for the original-HTML view.
 * The iframe itself is sandboxed without allow-scripts /
 * allow-same-origin; this pass additionally removes scriptable /
 * navigational elements, event handlers and javascript: URLs,
 * rewrites cid: images to local attachment URLs, parks remote
 * images behind a visible placeholder until opt-in, strips
 * remote CSS url() references while blocked, and forces links
 * into a new tab.
 */
export function buildHtmlSrcdoc(html: string, options: HtmlViewOptions): string {
  const doc = new DOMParser().parseFromString(html, 'text/html')
  const cidMap = new Map<string, string>()
  for (const att of options.attachments) {
    if (att.contentId) {
      cidMap.set(
        att.contentId.trim().replace(/^<|>$/g, '').toLowerCase(),
        apiUrl(`/api/emails/${options.emailId}/attachments/${att.id}`)
      )
    }
  }

  doc
    .querySelectorAll('script, iframe, object, embed, form, base, link, meta[http-equiv="refresh" i], title')
    .forEach((el) => el.remove())

  doc.querySelectorAll('*').forEach((el) => {
    for (const attr of [...el.attributes]) {
      const name = attr.name.toLowerCase()
      if (name.startsWith('on') || name === 'formaction' || name === 'xlink:href') {
        el.removeAttribute(attr.name)
      }
    }
    const style = el.getAttribute('style')
    if (style && !options.loadRemoteImages) {
      // No remote CSS fetches (background tracking) while blocked.
      el.setAttribute('style', style.replace(/url\(\s*(['"]?)(?:https?:)?\/\/[^)]*\)/gi, 'none'))
    }
    const bg = el.getAttribute('background')
    if (bg && !options.loadRemoteImages && isRemoteImageUrl(bg)) {
      el.removeAttribute('background')
    }
  })

  if (!options.loadRemoteImages) {
    doc.querySelectorAll('style').forEach((el) => {
      el.textContent = (el.textContent ?? '')
        .replace(/@import[^;]+;/gi, '')
        .replace(/url\(\s*(['"]?)(?:https?:)?\/\/[^)]*\)/gi, 'none')
    })
  }

  doc.querySelectorAll('img').forEach((img) => {
    img.removeAttribute('srcset')
    img.removeAttribute('sizes')
    const src = (img.getAttribute('src') ?? '').trim()
    if (/^cid:/i.test(src)) {
      const cid = src.slice(4).trim().replace(/^<|>$/g, '').toLowerCase()
      const local = cidMap.get(cid)
      if (local) {
        img.setAttribute('src', local)
      } else {
        img.setAttribute('src', PLACEHOLDER_SVG)
        img.setAttribute('title', '內嵌圖片找不到對應附件')
      }
      return
    }
    if (isRemoteImageUrl(src) && !options.loadRemoteImages) {
      img.setAttribute('data-remote-src', src)
      img.setAttribute('src', PLACEHOLDER_SVG)
      if (!img.getAttribute('alt')) img.setAttribute('alt', '遠端圖片已封鎖')
      img.setAttribute('title', '遠端圖片已封鎖，點上方「載入遠端圖片」顯示')
    }
  })

  doc.querySelectorAll('a').forEach((a) => {
    const href = a.getAttribute('href') ?? ''
    if (!/^(https?:|mailto:)/i.test(href)) {
      a.removeAttribute('href')
    }
    a.setAttribute('target', '_blank')
    a.setAttribute('rel', 'noopener noreferrer')
  })

  const style = doc.createElement('style')
  style.textContent =
    'html,body{margin:0;padding:12px;background:#fff;color:#222;' +
    'font-family:-apple-system,BlinkMacSystemFont,"Segoe UI","Noto Sans TC",sans-serif;}' +
    'img{max-width:100%;height:auto;}table{max-width:100%;}'
  doc.head.appendChild(style)
  return '<!doctype html>\n' + doc.documentElement.outerHTML
}
