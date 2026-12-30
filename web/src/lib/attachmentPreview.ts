import DOMPurify from 'dompurify'
import { t } from './i18n.svelte'

/**
 * Built-in read-only attachment preview support.
 * Everything here is decided from the file extension so the same rules work for mail
 * attachments, draft attachments and staged compose uploads. Keep the extension lists in
 * sync with `TEXT_EXTS` in `crates/webmail-core/src/store.rs`.
 */

export type PreviewMode = 'image' | 'pdf' | 'docx' | 'sheet' | 'pptx' | 'markdown' | 'json' | 'text' | 'none'

const IMAGE_EXTS = new Set(['png', 'jpg', 'jpeg', 'gif', 'webp', 'svg', 'bmp', 'ico', 'avif'])
const SHEET_EXTS = new Set(['xlsx', 'xls', 'ods'])
export const CSV_EXTS = new Set(['csv', 'tsv'])
const MARKDOWN_EXTS = new Set(['md', 'markdown', 'mdown', 'mkd'])
const JSON_EXTS = new Set(['json', 'jsonl', 'ndjson', 'geojson'])
const TEXT_EXTS = new Set([
  'txt', 'log', 'text', 'nfo', 'srt', 'vtt',
  'ini', 'conf', 'cfg', 'config', 'properties', 'env', 'toml', 'yaml', 'yml',
  'xml', 'html', 'htm', 'css', 'scss', 'sass', 'less',
  'js', 'mjs', 'cjs', 'jsx', 'ts', 'tsx', 'vue', 'svelte',
  'py', 'rb', 'sh', 'bash', 'zsh', 'fish', 'bat', 'cmd', 'ps1',
  'sql', 'go', 'rs', 'java', 'c', 'h', 'cpp', 'cxx', 'hpp', 'hh', 'cs', 'php',
  'kt', 'kotlin', 'swift', 'lua', 'r', 'dart', 'diff', 'patch', 'tex', 'graphql', 'gql'
])

export function fileExtLower(name: string): string {
  const i = name.lastIndexOf('.')
  if (i <= 0 || i === name.length - 1) return ''
  return name.slice(i + 1).toLowerCase()
}

/** Executable extensions never preview, whatever kind/MIME claims.
 * Keep in sync with `EXECUTABLE_EXTS` in `crates/webmail-core/src/store.rs`. */
const EXECUTABLE_EXTS = new Set([
  'exe', 'dll', 'msi', 'com', 'scr', 'bat', 'cmd', 'vbs', 'vbe', 'jse', 'wsf', 'wsh', 'ps1',
  'psm1', 'jar', 'apk', 'dmg', 'pkg', 'deb', 'rpm', 'appimage', 'run', 'hta', 'cpl', 'inf',
  'reg', 'lnk', 'scf', 'gadget', 'msc', 'msp', 'mst', 'pif', 'application', 'xbap', 'xaml'
])

const NON_PREVIEWABLE_IMAGE_EXTS = new Set(['heic', 'heif', 'tiff', 'tif'])

export function previewModeFor(name: string, kind?: string): PreviewMode {
  const ext = fileExtLower(name)
  if (EXECUTABLE_EXTS.has(ext)) return 'none'
  // Browsers (outside Safari) cannot decode HEIC/TIFF in <img>;
  // kind=image must not route them to a broken preview — download.
  if (NON_PREVIEWABLE_IMAGE_EXTS.has(ext)) return 'none'
  if (ext === 'pdf' || kind === 'pdf') return 'pdf'
  if (ext === 'docx') return 'docx'
  if (SHEET_EXTS.has(ext)) return 'sheet'
  if (CSV_EXTS.has(ext)) return 'sheet'
  if (ext === 'pptx') return 'pptx'
  if (MARKDOWN_EXTS.has(ext)) return 'markdown'
  if (JSON_EXTS.has(ext)) return 'json'
  if (IMAGE_EXTS.has(ext) || kind === 'image') return 'image'
  if (TEXT_EXTS.has(ext)) return 'text'
  return 'none'
}

export function isPreviewableAttachment(name: string, kind?: string): boolean {
  return previewModeFor(name, kind) !== 'none'
}

export function previewModeLabel(mode: PreviewMode, name = ''): string {
  switch (mode) {
    case 'pdf':
      return t('PDF 文件')
    case 'docx':
      return t('Word 文件')
    case 'sheet': {
      const ext = fileExtLower(name)
      if (ext === 'csv' || ext === 'tsv') return t('{ext} 表格', { ext: ext.toUpperCase() })
      return t('試算表')
    }
    case 'pptx':
      return t('PowerPoint 簡報')
    case 'markdown':
      return t('Markdown 文件')
    case 'json':
      return t('JSON 資料')
    case 'image':
      return t('圖片')
    case 'text': {
      const ext = fileExtLower(name).toUpperCase()
      return ext ? t('{ext} 文字檔', { ext }) : t('純文字 文字檔')
    }
    default:
      return t('檔案')
  }
}

/** Human-friendly language label shown on text previews. */
export function textFormatLabel(name: string): string {
  const ext = fileExtLower(name)
  switch (ext) {
    case 'json':
    case 'jsonl':
    case 'ndjson':
    case 'geojson':
      return 'JSON'
    case 'xml':
      return 'XML'
    case 'html':
    case 'htm':
      return 'HTML'
    case 'css':
    case 'scss':
    case 'sass':
    case 'less':
      return 'CSS'
    case 'js':
    case 'mjs':
    case 'cjs':
    case 'jsx':
      return 'JavaScript'
    case 'ts':
    case 'tsx':
      return 'TypeScript'
    case 'py':
      return 'Python'
    case 'sh':
    case 'bash':
    case 'zsh':
    case 'fish':
      return 'Shell'
    case 'bat':
    case 'cmd':
      return 'Batch'
    case 'ps1':
      return 'PowerShell'
    case 'yaml':
    case 'yml':
      return 'YAML'
    case 'toml':
      return 'TOML'
    case 'sql':
      return 'SQL'
    case 'rs':
      return 'Rust'
    case 'go':
      return 'Go'
    case 'md':
    case 'markdown':
    case 'mdown':
    case 'mkd':
      return 'Markdown'
    default:
      return ext ? ext.toUpperCase() : 'TEXT'
  }
}

/** Hard cap for syntax-free text previews so huge logs cannot freeze the webview. */
export const MAX_TEXT_CHARS = 600_000
/** Hard caps for spreadsheet previews. */
export const MAX_SHEET_ROWS = 400
export const MAX_SHEET_COLS = 50

/**
 * Explicit allowlists for mammoth.js DOCX → HTML, mirroring the mail
 * Markdown rules: no eager-loading media (`srcset`, `source`, `video`,
 * `audio`, `track`), no `svg`/`math`, no `class`/`id`/`style` hooks.
 * The only URL-bearing attributes are `a[href]` and `img[src]`.
 */
export const DOCX_ALLOWED_TAGS = [
  'a', 'b', 'blockquote', 'br', 'caption', 'code', 'del', 'div', 'em',
  'figcaption', 'figure', 'h1', 'h2', 'h3', 'h4', 'h5', 'h6', 'hr', 'i',
  'img', 'ins', 'li', 'ol', 'p', 'pre', 's', 'span', 'strong', 'sub', 'sup',
  'table', 'tbody', 'td', 'tfoot', 'th', 'thead', 'tr', 'u', 'ul'
]

export const DOCX_ALLOWED_ATTR = [
  'href', 'src', 'alt', 'title', 'colspan', 'rowspan',
  'align', 'valign', 'width', 'height', 'start'
]

/**
 * Sanitize HTML produced by mammoth.js (DOCX → HTML). Keeps tables, lists, basic inline
 * formatting and inline data-URI images; strips everything else that could execute code
 * or load remote media outside the `img[src]` rule below.
 */
export function sanitizeDocxHtml(html: string): string {
  if (!html) return ''
  const clean = DOMPurify.sanitize(html, {
    ALLOWED_TAGS: DOCX_ALLOWED_TAGS,
    ALLOWED_ATTR: DOCX_ALLOWED_ATTR,
    FORBID_TAGS: [
      'style', 'script', 'iframe', 'object', 'embed', 'form', 'input',
      'button', 'textarea', 'select', 'link', 'meta', 'base', 'source',
      'video', 'audio', 'track', 'svg', 'math'
    ],
    FORBID_ATTR: ['style', 'class', 'id', 'srcset', 'sizes', 'poster', 'background']
  })
  const tpl = document.createElement('template')
  tpl.innerHTML = clean
  tpl.content.querySelectorAll('a').forEach((a) => {
    const href = (a.getAttribute('href') ?? '').trim()
    if (!/^(https?:|mailto:)/i.test(href)) a.removeAttribute('href')
    a.removeAttribute('target')
    a.setAttribute('rel', 'noopener noreferrer')
  })
  tpl.content.querySelectorAll('img').forEach((img) => {
    img.removeAttribute('srcset')
    img.removeAttribute('sizes')
    const src = img.getAttribute('src') ?? ''
    if (!/^data:image\//i.test(src) && !/^https?:\/\//i.test(src)) {
      img.remove()
      return
    }
    img.setAttribute('alt', img.getAttribute('alt') ?? '')
    img.setAttribute('loading', 'lazy')
    img.setAttribute('decoding', 'async')
  })
  return tpl.innerHTML
}

export interface SheetData {
  name: string
  rows: string[][]
  totalRows: number
  truncated: boolean
  columnCount: number
}

/**
 * Small RFC-4180-ish parser for CSV / TSV with a row/column budget. Returns rectangular
 * string rows for direct table rendering.
 */
export function parseDelimited(input: string, delimiter: string, maxRows = MAX_SHEET_ROWS, maxCols = MAX_SHEET_COLS): { rows: string[][]; totalRows: number; truncated: boolean; columnCount: number } {
  const text = input.replace(/^\uFEFF/, '')
  const rows: string[][] = []
  let row: string[] = []
  let field = ''
  let inQuotes = false
  let totalRows = 0
  let truncated = false
  let columnCount = 0
  let skipRow = false
  const pushRow = () => {
    totalRows += 1
    if (!skipRow && rows.length < maxRows) {
      if (row.length > maxCols) {
        truncated = true
        row = row.slice(0, maxCols)
      }
      columnCount = Math.max(columnCount, row.length)
      rows.push(row)
    } else if (skipRow) {
      // blank line
    } else {
      truncated = true
    }
    row = []
    field = ''
    skipRow = false
  }
  for (let i = 0; i < text.length; i++) {
    const ch = text[i]
    if (inQuotes) {
      if (ch === '"') {
        if (text[i + 1] === '"') {
          field += '"'
          i++
        } else {
          inQuotes = false
        }
      } else {
        field += ch
      }
      continue
    }
    if (ch === '"' && field.length === 0) {
      inQuotes = true
    } else if (ch === delimiter) {
      if (row.length < maxCols) row.push(field)
      else truncated = true
      field = ''
    } else if (ch === '\n') {
      if (row.length < maxCols) row.push(field)
      else truncated = true
      if (row.length === 1 && row[0] === '') {
        // skip empty line without counting its columns
        row = []
        field = ''
      } else {
        pushRow()
      }
    } else if (ch === '\r') {
      // handled by following \n
    } else {
      field += ch
    }
  }
  if (field.length > 0 || row.length > 0) {
    if (row.length < maxCols) row.push(field)
    else truncated = true
    if (!(row.length === 1 && row[0] === '')) pushRow()
  }
  const width = columnCount || 1
  const normalized = rows.map((r) => {
    if (r.length === width) return r
    return [...r, ...Array<string>(width - r.length).fill('')]
  })
  return { rows: normalized, totalRows: Math.max(totalRows, rows.length), truncated, columnCount: width }
}

/** Primary action when an Outlook-style attachment chip itself is clicked. */
export type AttachmentChipAction = 'preview' | 'office' | 'download'

export function attachmentChipAction(opts: {
  previewable: boolean
  office: boolean
}): AttachmentChipAction {
  if (opts.previewable) return 'preview'
  if (opts.office) return 'office'
  return 'download'
}

/**
 * pdf.js `loadingTask.onPassword(updatePassword, reason)` reason codes
 * (PasswordResponses): 1 = NEED_PASSWORD, 2 = INCORRECT_PASSWORD.
 * Anything else is treated as a first prompt so the user can still try.
 */
export function pdfPasswordPrompt(reason: unknown): { incorrect: boolean } {
  return { incorrect: reason === 2 }
}
