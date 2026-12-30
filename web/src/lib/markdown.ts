import { Marked } from 'marked'
import DOMPurify from 'dompurify'
import { apiUrl, getApiBase } from './api'
import { t } from './i18n.svelte'

const marked = new Marked({
  gfm: true,
  breaks: true
})

/** Raw HTML from Markdown. Always pass through `renderMarkdown` before inserting into the page. */
export function markdownToHtml(md: string): string {
  if (!md) return ''
  return marked.parse(md, { async: false }) as string
}

function absolutizeMedia(raw: string): string {
  if (!raw) return raw
  if (raw.startsWith('/api/')) return apiUrl(raw)
  return raw
}

/**
 * Explicit allowlists for rendered mail Markdown. Anything not listed is
 * dropped, so raw HTML in a message cannot smuggle in media that loads
 * eagerly (`srcset`, `source`, `video`, `audio`, `track`), vector/math
 * payloads (`svg`, `math`), or hooks into app CSS/JS (`class`, `id`,
 * `style`, `data-*`). The only URL-bearing attributes left are `a[href]`
 * and `img[src]`; images are then rewritten to `data-src` below so the
 * viewport IntersectionObserver decides when they are fetched.
 * (`input` stays for GFM task-list checkboxes and is forced to a
 * disabled checkbox in post-processing.)
 */
export const MARKDOWN_ALLOWED_TAGS = [
  'a', 'abbr', 'article', 'aside', 'b', 'blockquote', 'br', 'caption', 'cite',
  'code', 'dd', 'del', 'details', 'dfn', 'div', 'dl', 'dt', 'em', 'figcaption',
  'figure', 'footer', 'h1', 'h2', 'h3', 'h4', 'h5', 'h6', 'header', 'hr', 'i',
  'img', 'input', 'kbd', 'li', 'main', 'mark', 'nav', 'ol', 'p', 'pre', 'q',
  's', 'section', 'small', 'span', 'strong', 'sub', 'summary', 'sup', 'table',
  'tbody', 'td', 'tfoot', 'th', 'thead', 'time', 'tr', 'u', 'ul'
]

export const MARKDOWN_ALLOWED_ATTR = [
  'href', 'src', 'alt', 'title', 'type', 'checked', 'disabled',
  'align', 'colspan', 'rowspan', 'scope', 'start'
]

/**
 * True for images that would contact a third-party server when loaded
 * (http/https/protocol-relative), i.e. tracking pixels and remote
 * illustrations in incoming mail. Local inline (CID) images are served
 * from `/api/…` by our own backend and are NOT remote; `data:` images
 * are already inline. The Tauri loopback API base counts as local too.
 */
export function isRemoteImageUrl(raw: string, apiBase = ''): boolean {
  const src = raw.trim()
  if (!src) return false
  if (src.startsWith('/api/') || src.startsWith('data:') || src.startsWith('blob:')) return false
  if (apiBase && src.startsWith(`${apiBase}/api/`)) return false
  return /^https?:\/\//i.test(src) || src.startsWith('//')
}

/**
 * Sanitize Markdown → HTML for the reading pane / composer preview. Images are rewritten to
 * `data-src` so the viewport IntersectionObserver decides when to fetch them; nothing is
 * requested for illustrations that are still outside the visible reading area.
 *
 * With `blockRemoteImages`, remote (third-party) images are parked in
 * `data-remote-src` with no `src`/`data-src` at all, so neither the
 * browser nor the lazy loader can fetch them until the user opts in
 * for that message. Local `/api/` inline images load as before.
 */
export function renderMarkdown(
  md: string,
  options?: { lazyImages?: boolean; blockRemoteImages?: boolean }
): string {
  const lazy = options?.lazyImages !== false
  const blockRemote = options?.blockRemoteImages === true
  const raw = markdownToHtml(md)

  // `class` is not allowed through the sanitizer, but fenced code blocks
  // carry their language in `class="language-…"`. Read the languages off
  // the inert raw template (template content never loads or executes)
  // and re-apply them as `data-lang` after sanitizing, in document order.
  const rawTpl = document.createElement('template')
  rawTpl.innerHTML = raw
  const codeLanguages = [...rawTpl.content.querySelectorAll('pre > code')].map(
    (code) => /language-([\w+#-]+)/.exec(code.getAttribute('class') ?? '')?.[1] ?? null
  )

  const clean = DOMPurify.sanitize(raw, {
    ALLOWED_TAGS: MARKDOWN_ALLOWED_TAGS,
    ALLOWED_ATTR: MARKDOWN_ALLOWED_ATTR,
    FORBID_TAGS: [
      'style', 'form', 'button', 'iframe', 'object', 'embed', 'source',
      'video', 'audio', 'track', 'svg', 'math', 'link', 'meta', 'base'
    ],
    FORBID_ATTR: ['style', 'class', 'id', 'srcset', 'sizes', 'poster', 'background']
  })
  const tpl = document.createElement('template')
  tpl.innerHTML = clean

  tpl.content.querySelectorAll('img').forEach((img) => {
    // Belt and braces: only `src` (rewritten below) may load anything.
    img.removeAttribute('srcset')
    img.removeAttribute('sizes')
    const src = absolutizeMedia(img.getAttribute('src') ?? '')
    if (!src) {
      img.remove()
      return
    }
    img.setAttribute('alt', img.getAttribute('alt') ?? '')
    img.setAttribute('loading', 'lazy')
    img.setAttribute('decoding', 'async')
    img.setAttribute('draggable', 'false')
    if (/^cid:/i.test(src)) {
      // Unmatched CID (attachment missing / old mail): visible
      // placeholder instead of a broken-image icon.
      img.setAttribute('data-cid-src', src)
      img.removeAttribute('src')
      img.setAttribute('class', 'remote-img-blocked cid-img-missing')
      if (!img.getAttribute('alt')) img.setAttribute('alt', t('圖片'))
      img.setAttribute('title', t('內嵌圖片找不到對應附件'))
    } else if (blockRemote && isRemoteImageUrl(img.getAttribute('src') ?? '', getApiBase())) {
      img.setAttribute('data-remote-src', src)
      img.removeAttribute('src')
      img.setAttribute('class', 'remote-img-blocked')
      if (!img.getAttribute('alt')) img.setAttribute('alt', t('遠端圖片已封鎖，點擊載入'))
      img.setAttribute('title', t('遠端圖片已封鎖，點擊圖片或上方按鈕載入'))
    } else if (lazy) {
      img.setAttribute('data-src', src)
      img.removeAttribute('src')
    } else {
      img.setAttribute('src', src)
    }
  })

  // Mark lone-image paragraphs (banner/illustration) as blocks.
  // CSS :only-child ignores text nodes, so an inline icon next to
  // text would wrongly become a full-width block placeholder.
  tpl.content.querySelectorAll('p').forEach((p) => {
    const imgs = p.querySelectorAll('img')
    if (imgs.length === 1 && !(p.textContent ?? '').trim()) {
      imgs[0].classList.add('md-img-block')
    }
  })

  tpl.content.querySelectorAll('a').forEach((a) => {
    a.removeAttribute('target')
    a.setAttribute('rel', 'noopener noreferrer')
    const href = a.getAttribute('href') ?? ''
    if (!/^(https?:|mailto:|tel:|sms:)/i.test(href)) {
      // Keep in-page anchors, neutralize javascript: and other unknown schemes.
      if (!href.startsWith('#')) a.removeAttribute('href')
    }
  })

  tpl.content.querySelectorAll('table').forEach((table) => {
    // Key/value tables converted without a header row carry an
    // all-empty <thead> (GFM requires one); it rendered as a
    // mysterious blank strip above the data. Drop it.
    const thead = table.querySelector('thead')
    if (
      thead &&
      [...thead.querySelectorAll('th')].every((th) => !(th.textContent ?? '').trim())
    ) {
      thead.remove()
    }
    if (table.parentElement?.classList.contains('md-table-wrap')) return
    const wrap = document.createElement('div')
    wrap.className = 'md-table-wrap'
    table.replaceWith(wrap)
    wrap.appendChild(table)
  })

  tpl.content.querySelectorAll('pre > code').forEach((code, index) => {
    const pre = code.parentElement
    if (!pre) return
    pre.setAttribute('data-lang', (codeLanguages[index] ?? 'code').toUpperCase())
    const btn = document.createElement('button')
    btn.type = 'button'
    btn.className = 'md-code-copy'
    btn.setAttribute('data-code-copy', 'true')
    btn.setAttribute('aria-label', t('複製程式碼'))
    btn.textContent = t('複製')
    pre.appendChild(btn)
  })

  tpl.content.querySelectorAll('input').forEach((input) => {
    // Only GFM task-list checkboxes survive; anything else raw HTML
    // tried to inject (text fields, buttons…) is removed outright.
    if (input.getAttribute('type') !== 'checkbox') {
      input.remove()
      return
    }
    input.setAttribute('disabled', '')
  })

  return tpl.innerHTML
}
