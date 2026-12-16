import DOMPurify from 'dompurify'
import { Marked } from 'marked'
import { apiUrl, getApiBase } from './api'

/**
 * Markdown ⇄ rich-editor HTML bridge used by the WYSIWYG compose editor.
 * Emails stay stored as Markdown; the editor renders them as formatted HTML so what
 * you see while writing is exactly what the recipient (and the reading pane) sees.
 */

const marked = new Marked({
  gfm: true,
  breaks: true
})

const ALLOWED_TAGS = [
  'p',
  'div',
  'br',
  'strong',
  'b',
  'em',
  'i',
  'u',
  's',
  'del',
  'strike',
  'code',
  'pre',
  'ul',
  'ol',
  'li',
  'blockquote',
  'h1',
  'h2',
  'h3',
  'h4',
  'h5',
  'h6',
  'a',
  'img',
  'hr',
  'table',
  'thead',
  'tbody',
  'tfoot',
  'tr',
  'th',
  'td',
  'span',
  'mark',
  'figure',
  'figcaption',
  'section',
  'article',
  'sub',
  'sup'
]

const ALLOWED_ATTR = [
  'href',
  'src',
  'alt',
  'title',
  'colspan',
  'rowspan',
  'class',
  'target',
  'rel',
  'start',
  'data-path'
]

const BLOCK_TAGS = new Set([
  'P',
  'DIV',
  'SECTION',
  'ARTICLE',
  'HEADER',
  'FOOTER',
  'MAIN',
  'ASIDE',
  'FIGURE',
  'FIGCAPTION',
  'H1',
  'H2',
  'H3',
  'H4',
  'H5',
  'H6',
  'UL',
  'OL',
  'LI',
  'BLOCKQUOTE',
  'PRE',
  'TABLE',
  'HR',
  'ADDRESS'
])

function stripApiBase(src: string): string {
  const base = getApiBase()
  if (base && (src === base || src.startsWith(`${base}/`))) {
    return src.slice(base.length) || '/'
  }
  return src
}

/** URL used inside the editor DOM so images work on desktop (separate API origin). */
export function toEditorImageSrc(path: string): string {
  if (path.startsWith('/api/')) return apiUrl(path)
  return path
}

/** Store images as root-relative `/api/...` paths in Markdown when possible. */
export function toMarkdownImageSrc(src: string): string {
  return stripApiBase(src.trim())
}

function removeDataAttrsExceptPath(root: ParentNode) {
  root.querySelectorAll('*').forEach((el) => {
    for (const attr of Array.from(el.attributes)) {
      if (attr.name.startsWith('data-') && attr.name !== 'data-path') {
        el.removeAttribute(attr.name)
      }
    }
  })
}

function normalizeImages(root: ParentNode) {
  root.querySelectorAll('img').forEach((img) => {
    const raw = img.getAttribute('data-path') || img.getAttribute('src') || ''
    if (!raw) {
      img.remove()
      return
    }
    const path = stripApiBase(raw)
    img.setAttribute('data-path', path)
    img.setAttribute('src', toEditorImageSrc(path))
    img.setAttribute('alt', img.getAttribute('alt') ?? '')
    img.removeAttribute('class')
    img.removeAttribute('loading')
    img.removeAttribute('decoding')
    img.removeAttribute('draggable')
  })
}

function cleanEditorTree(root: ParentNode) {
  root.querySelectorAll('*').forEach((el) => {
    const cls = el.getAttribute('class')
    if (cls) {
      if (el.tagName === 'CODE') {
        const match = /\blanguage-([\w+#-]+)/.exec(cls)
        if (match) el.setAttribute('class', `language-${match[1]}`)
        else el.removeAttribute('class')
      } else {
        el.removeAttribute('class')
      }
    }
    el.removeAttribute('style')
    el.removeAttribute('onclick')
    el.removeAttribute('onload')
    el.removeAttribute('onerror')
  })
  removeDataAttrsExceptPath(root)
  normalizeImages(root)
  root.querySelectorAll('a').forEach((a) => {
    const href = (a.getAttribute('href') ?? '').trim()
    if (!/^(https?:|mailto:|#)/i.test(href)) a.removeAttribute('href')
    a.setAttribute('rel', 'noopener noreferrer')
  })
}

/**
 * Sanitize HTML pasted into (or loaded into) the rich editor. Keeps only formatting we
 * can faithfully round-trip to Markdown and removes foreign styles/classes/scripts.
 */
export function sanitizeEditorHtml(html: string): string {
  if (!html) return ''
  const clean = DOMPurify.sanitize(html, {
    ALLOWED_TAGS,
    ALLOWED_ATTR,
    ALLOW_DATA_ATTR: true,
    FORBID_TAGS: ['style', 'script', 'iframe', 'object', 'embed', 'form', 'input', 'button', 'textarea', 'select', 'meta', 'link'],
    FORBID_ATTR: ['style', 'onerror', 'onload', 'onclick']
  })
  const tpl = document.createElement('template')
  tpl.innerHTML = clean
  cleanEditorTree(tpl.content)
  // Drop whitespace-only text nodes between blocks so pasted HTML doesn't show stray spaces.
  const walker = document.createTreeWalker(tpl.content, NodeFilter.SHOW_TEXT)
  const toRemove: Node[] = []
  let node = walker.nextNode()
  while (node) {
    const text = node.nodeValue ?? ''
    const parent = node.parentElement
    const inPre = parent?.closest('pre')
    if (!inPre) {
      if (!text.trim()) {
        toRemove.push(node)
      } else {
        node.nodeValue = text.replace(/\u00a0/g, ' ').replace(/[ \t]*\r?\n[ \t]*/g, ' ')
      }
    }
    node = walker.nextNode()
  }
  toRemove.forEach((n) => n.parentNode?.removeChild(n))
  return tpl.innerHTML
}

/** Convert Markdown into editor-ready HTML (images mapped to the runtime API origin). */
export function markdownToEditorHtml(md: string): string {
  if (!md.trim()) return ''
  const raw = marked.parse(md, { async: false }) as string
  return sanitizeEditorHtml(raw)
}

// ---------------------------------------------------------------------------
// HTML → Markdown
// ---------------------------------------------------------------------------

function escapeAttr(value: string): string {
  return value.replace(/&/g, '&amp;').replace(/"/g, '&quot;').replace(/</g, '&lt;').replace(/>/g, '&gt;')
}

export function escapeHtml(value: string): string {
  return value.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;')
}

function escapeMd(text: string): string {
  return text
    .replace(/\\/g, '\\\\')
    .replace(/([*`\[\]])/g, '\\$1')
    .replace(/_/g, (match, offset: number, str: string) => {
      const prev = str[offset - 1] ?? ''
      const next = str[offset + 1] ?? ''
      return /[A-Za-z0-9]/.test(prev) && /[A-Za-z0-9]/.test(next) ? match : '\\_'
    })
}

function serializeText(text: string): string {
  return escapeMd(text.replace(/\u00a0/g, ' ').replace(/\s+/g, ' '))
}

function isElement(node: Node): node is HTMLElement {
  return node.nodeType === Node.ELEMENT_NODE
}

function isBlock(node: Node): boolean {
  return isElement(node) && BLOCK_TAGS.has(node.tagName)
}

function hasBlockChild(el: HTMLElement): boolean {
  for (const child of Array.from(el.childNodes)) {
    if (isBlock(child)) return true
  }
  return false
}

function wrapInline(open: string, close: string, inner: string): string {
  const match = /^(\s*)([\s\S]*?)(\s*)$/.exec(inner)
  if (!match || !match[2]) return inner
  return `${match[1]}${open}${match[2]}${close}${match[3]}`
}

function codeSpan(raw: string): string {
  const text = raw.replace(/\u00a0/g, ' ').replace(/\n/g, ' ')
  if (!text) return ''
  if (!text.includes('`')) return `\`${text}\``
  let fence = '``'
  while (text.includes(fence)) fence += '`'
  const pad = text.startsWith('`') || text.endsWith('`') ? ' ' : ''
  return `${fence}${pad}${text}${pad}${fence}`
}

function serializeImage(el: HTMLElement): string {
  const raw = el.getAttribute('data-path') || el.getAttribute('src') || ''
  const src = toMarkdownImageSrc(raw)
  if (!src) return ''
  const alt = (el.getAttribute('alt') ?? '').replace(/[\r\n]+/g, ' ').replace(/[\[\]]/g, '')
  const dest = /[\s()]/.test(src) ? `<${src.replace(/\s/g, '%20')}>` : src
  return `![${alt}](${dest})`
}

function serializeLink(el: HTMLElement): string {
  const href = (el.getAttribute('href') ?? '').trim()
  const label = serializeInlineChildren(el).trim() || href
  if (!href) return label
  const dest = /[\s()]/.test(href) ? `<${href.replace(/\s/g, '%20')}>` : href
  return `[${label}](${dest})`
}

function serializeInlineChildren(parent: Node): string {
  let out = ''
  for (const child of Array.from(parent.childNodes)) {
    if (isElement(child) && child.tagName === 'IMG') {
      const imgMd = serializeImage(child)
      if (!imgMd) continue
      const before = out.replace(/[ \t]+$/, '')
      if (before && !before.endsWith('\n\n')) {
        out = `${before}${before.endsWith('\n') ? '\n' : '\n\n'}`
      } else {
        out = before
      }
      out += `${imgMd}\n\n`
      continue
    }
    out += serializeInline(child)
  }
  return out
}

function serializeInline(node: Node): string {
  if (node.nodeType === Node.TEXT_NODE) return serializeText(node.nodeValue ?? '')
  if (!isElement(node)) return ''
  const tag = node.tagName
  if (tag === 'BR') return '\n'
  if (tag === 'IMG') return serializeImage(node)
  if (tag === 'STRONG' || tag === 'B') return wrapInline('**', '**', serializeInlineChildren(node))
  if (tag === 'EM' || tag === 'I') return wrapInline('*', '*', serializeInlineChildren(node))
  if (tag === 'DEL' || tag === 'S' || tag === 'STRIKE') return wrapInline('~~', '~~', serializeInlineChildren(node))
  if (tag === 'CODE') {
    if (node.closest('pre')) return serializeInlineChildren(node)
    return codeSpan(node.textContent ?? '')
  }
  if (tag === 'A') return serializeLink(node)
  if (tag === 'U' || tag === 'SPAN' || tag === 'MARK' || tag === 'SUB' || tag === 'SUP' || tag === 'FONT') {
    return serializeInlineChildren(node)
  }
  if (isBlock(node)) return serializeBlock(node).trim()
  return serializeInlineChildren(node)
}

function serializeList(listEl: HTMLElement, ordered: boolean, depth: number): string {
  const items = Array.from(listEl.children).filter((child) => child.tagName === 'LI') as HTMLElement[]
  let index = Number(listEl.getAttribute('start') ?? '1') || 1
  const lines: string[] = []
  for (const li of items) {
    const marker = ordered ? `${index++}. ` : '- '
    const serialized = serializeListItem(li, marker, depth)
    if (serialized) lines.push(serialized)
  }
  return lines.join('\n')
}

function serializeListItem(li: HTMLElement, marker: string, _depth: number): string {
  let inline = ''
  const nested: string[] = []
  for (const child of Array.from(li.childNodes)) {
    if (isElement(child) && (child.tagName === 'UL' || child.tagName === 'OL')) {
      const sub = serializeList(child, child.tagName === 'OL', _depth + 1)
      if (sub) nested.push(sub)
    } else if (isBlock(child)) {
      const el = child as HTMLElement
      if ((el.tagName === 'P' || el.tagName === 'DIV') && !hasBlockChild(el)) {
        const text = serializeInlineChildren(el).trim()
        if (text) inline += inline ? `\n${text}` : text
      } else {
        const block = serializeBlock(el).trim()
        if (block) nested.push(block)
      }
    } else {
      inline += serializeInline(child)
    }
  }
  const text = inline.replace(/^[ \t]+|[ \t]+$/g, '')
  if (!text.trim() && nested.length === 0) return ''
  const textLines = text.split('\n')
  const lines: string[] = [`${marker}${textLines[0] ?? ''}`]
  for (let i = 1; i < textLines.length; i++) {
    lines.push(textLines[i] ? `  ${textLines[i]}` : '')
  }
  for (const sub of nested) {
    for (const line of sub.split('\n')) {
      lines.push(line ? `  ${line}` : '')
    }
  }
  return lines.join('\n')
}

function serializeTable(table: HTMLElement): string {
  const rows = Array.from(table.querySelectorAll('tr'))
    .map((tr) => Array.from(tr.children).filter((c) => c.tagName === 'TD' || c.tagName === 'TH') as HTMLElement[])
    .filter((row) => row.length > 0)
  if (rows.length === 0) return ''
  const width = Math.max(...rows.map((r) => r.length))
  const cellText = (cell: HTMLElement) =>
    serializeInlineChildren(cell).replace(/\s*\n+\s*/g, ' ').trim().replace(/\|/g, '\\|') || ' '
  const normalizeRow = (row: HTMLElement[]) => {
    const cells = row.map(cellText)
    while (cells.length < width) cells.push(' ')
    return cells
  }
  const header = normalizeRow(rows[0])
  const lines = [`| ${header.join(' | ')} |`, `| ${header.map(() => '---').join(' | ')} |`]
  for (const row of rows.slice(1)) {
    lines.push(`| ${normalizeRow(row).join(' | ')} |`)
  }
  return lines.join('\n')
}

function serializeBlock(el: HTMLElement): string {
  const tag = el.tagName
  if (tag === 'HR') return '---'
  if (/^H[1-6]$/.test(tag)) {
    const level = Number(tag[1])
    const inner = serializeInlineChildren(el).replace(/\s*\n+\s*/g, ' ').trim()
    if (!inner) return ''
    return `${'#'.repeat(level)} ${inner}`
  }
  if (tag === 'UL') return serializeList(el, false, 0)
  if (tag === 'OL') return serializeList(el, true, 0)
  if (tag === 'BLOCKQUOTE') {
    const inner = serializeBlockChildren(el).trim()
    if (!inner) return ''
    return inner
      .split('\n')
      .map((line) => (line ? `> ${line}` : '>'))
      .join('\n')
  }
  if (tag === 'PRE') {
    const codeEl = el.querySelector('code')
    const text = (codeEl?.textContent ?? el.textContent ?? '')
      .replace(/\u00a0/g, ' ')
      .replace(/\r\n?/g, '\n')
      .replace(/\n$/, '')
    let lang = ''
    if (codeEl) {
      const match = /\blanguage-([\w+#-]+)/.exec(codeEl.getAttribute('class') ?? '')
      if (match) lang = match[1]
    }
    const fence = text.includes('```') ? '~~~~' : '```'
    return `${fence}${lang}\n${text}\n${fence}`
  }
  if (tag === 'TABLE') return serializeTable(el)
  if (tag === 'P' || tag === 'DIV') {
    if (hasBlockChild(el)) return serializeBlockChildren(el)
    return serializeInlineChildren(el).trim()
  }
  if (hasBlockChild(el)) return serializeBlockChildren(el)
  return serializeInlineChildren(el).trim()
}

function serializeBlockChildren(parent: Node): string {
  const parts: string[] = []
  let inline = ''
  const flush = () => {
    const trimmed = inline.replace(/^[ \t]+|[ \t]+$/g, '')
    if (trimmed.trim()) parts.push(trimmed)
    inline = ''
  }
  for (const child of Array.from(parent.childNodes)) {
    if (isBlock(child)) {
      flush()
      const block = serializeBlock(child as HTMLElement).trim()
      if (block) parts.push(block)
    } else {
      inline += serializeInline(child)
    }
  }
  flush()
  return parts.join('\n\n')
}

/** Convert the live rich editor DOM back into Markdown for storage / sending. */
export function editorHtmlToMarkdown(editor: HTMLElement): string {
  return serializeBlockChildren(editor).trim()
}

/** Escape a value for safe inclusion in an HTML attribute or snippet. */
export function htmlAttr(value: string): string {
  return escapeAttr(value)
}
