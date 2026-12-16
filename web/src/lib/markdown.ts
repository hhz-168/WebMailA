import { Marked } from 'marked'
import DOMPurify from 'dompurify'
import { apiUrl } from './api'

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
 * Sanitize Markdown → HTML for the reading pane / composer preview. Images are rewritten to
 * `data-src` so the viewport IntersectionObserver decides when to fetch them; nothing is
 * requested for illustrations that are still outside the visible reading area.
 */
export function renderMarkdown(md: string, options?: { lazyImages?: boolean }): string {
  const lazy = options?.lazyImages !== false
  const raw = markdownToHtml(md)
  const clean = DOMPurify.sanitize(raw, {
    ADD_ATTR: ['target', 'rel', 'loading', 'decoding', 'draggable', 'data-src'],
    FORBID_TAGS: ['style', 'form', 'input', 'button', 'iframe', 'object', 'embed'],
    FORBID_ATTR: ['style', 'onerror', 'onload']
  })
  const tpl = document.createElement('template')
  tpl.innerHTML = clean

  tpl.content.querySelectorAll('img').forEach((img) => {
    const src = absolutizeMedia(img.getAttribute('src') ?? '')
    if (!src) {
      img.remove()
      return
    }
    img.setAttribute('alt', img.getAttribute('alt') ?? '')
    img.setAttribute('loading', 'lazy')
    img.setAttribute('decoding', 'async')
    img.setAttribute('draggable', 'false')
    if (lazy) {
      img.setAttribute('data-src', src)
      img.removeAttribute('src')
    } else {
      img.setAttribute('src', src)
    }
  })

  tpl.content.querySelectorAll('a').forEach((a) => {
    a.setAttribute('rel', 'noopener noreferrer')
    const href = a.getAttribute('href') ?? ''
    if (!/^(https?:|mailto:)/i.test(href)) {
      // Keep in-page anchors, neutralize javascript: and other unknown schemes.
      if (!href.startsWith('#')) a.removeAttribute('href')
    }
  })

  tpl.content.querySelectorAll('table').forEach((table) => {
    if (table.parentElement?.classList.contains('md-table-wrap')) return
    const wrap = document.createElement('div')
    wrap.className = 'md-table-wrap'
    table.replaceWith(wrap)
    wrap.appendChild(table)
  })

  tpl.content.querySelectorAll('pre > code').forEach((code) => {
    const pre = code.parentElement
    if (!pre) return
    const match = /language-([\w+#-]+)/.exec(code.getAttribute('class') ?? '')
    pre.setAttribute('data-lang', (match?.[1] ?? 'code').toUpperCase())
    const btn = document.createElement('button')
    btn.type = 'button'
    btn.className = 'md-code-copy'
    btn.setAttribute('data-code-copy', 'true')
    btn.setAttribute('aria-label', '複製程式碼')
    btn.textContent = '複製'
    pre.appendChild(btn)
  })

  tpl.content.querySelectorAll('input[type="checkbox"]').forEach((input) => {
    input.setAttribute('disabled', '')
  })

  return tpl.innerHTML
}
