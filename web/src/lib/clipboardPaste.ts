/**
 * Paste planning for the compose editor.
 *
 * A clipboard payload carries several representations of the SAME
 * selection, not separate items. GitNoteA's multi-image copy is the
 * motivating case: `image/png` can only hold the first image, while
 * `text/html` carries the text plus every image embedded as a data
 * URI (and `text/plain` the Markdown). Preferring the file
 * representation whenever one exists — the old behaviour — therefore
 * pasted only the first image and dropped the text and the rest.
 *
 * The rule here: rich HTML wins when it carries more than the file
 * representation can (text/formatting, or more images than files);
 * a lone image with no text still goes through the file path so
 * browser "copy image" and screenshots keep uploading as inline
 * attachments instead of becoming remote hotlinks. Non-image files
 * (a copied PDF, say) always keep the file path.
 */

export interface ClipboardFileLike {
  type: string
  name?: string
  size?: number
}

export type ClipboardPastePlan = 'files' | 'html' | 'default'

export interface PastedImageUpload {
  /** Placeholder path written into the prepared HTML until the upload lands. */
  token: string
  alt: string
  source:
    | { kind: 'data-uri'; dataUri: string; mime: string; fileName: string }
    | { kind: 'clipboard-file'; fileIndex: number }
}

export interface PreparedPasteHtml {
  html: string
  uploads: PastedImageUpload[]
  /** Images whose src no recipient could load and no clipboard file could replace. */
  droppedImages: number
}

const IMG_TAG_RE = /<img\b[^>]*>/gi
const ATTR_RE = /([a-zA-Z][a-zA-Z0-9-]*)\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s>]+))/g
const DATA_IMAGE_RE = /^data:(image\/[a-z0-9.+-]+)?((?:;[^;,]*)*),([\s\S]*)$/i

function decodeEntities(value: string): string {
  return value
    .replace(/&#x([0-9a-f]+);/gi, (_, hex: string) => String.fromCodePoint(parseInt(hex, 16)))
    .replace(/&#(\d+);/g, (_, dec: string) => String.fromCodePoint(parseInt(dec, 10)))
    .replace(/&quot;/gi, '"')
    .replace(/&apos;/gi, "'")
    .replace(/&lt;/gi, '<')
    .replace(/&gt;/gi, '>')
    .replace(/&nbsp;/gi, ' ')
    .replace(/&amp;/gi, '&')
}

function escapeAttr(value: string): string {
  return value
    .replace(/&/g, '&amp;')
    .replace(/"/g, '&quot;')
    .replace(/</g, '&lt;')
    .replace(/>/g, '&gt;')
}

function parseAttrs(tag: string): Map<string, string> {
  const attrs = new Map<string, string>()
  for (const match of tag.matchAll(ATTR_RE)) {
    const value = match[2] ?? match[3] ?? match[4] ?? ''
    attrs.set(match[1].toLowerCase(), decodeEntities(value))
  }
  return attrs
}

function isImageFileLike(file: ClipboardFileLike): boolean {
  return (
    file.type.startsWith('image/') ||
    /\.(png|jpe?g|gif|webp|bmp|svg)$/i.test(file.name ?? '')
  )
}

/** Visible text of an HTML fragment, ignoring tags and alt attributes. */
export function htmlTextContent(html: string): string {
  const withoutBlocks = html
    .replace(/<!--[\s\S]*?-->/g, ' ')
    .replace(/<(script|style|head|title)\b[\s\S]*?<\/\1\s*>/gi, ' ')
  return decodeEntities(withoutBlocks.replace(/<[^>]*>/g, ' '))
    .replace(/\s+/g, ' ')
    .trim()
}

export function countHtmlImages(html: string): number {
  return (html.match(IMG_TAG_RE) ?? []).length
}

/**
 * Decide which clipboard representation a paste should use.
 * `files` are the clipboard file items (screenshots, copied files,
 * or the single-bitmap representation of a rich selection).
 */
export function planClipboardPaste(input: {
  files: readonly ClipboardFileLike[]
  html: string
}): ClipboardPastePlan {
  const { files, html } = input
  if (!html.trim()) return files.length > 0 ? 'files' : 'default'
  if (files.length === 0) return 'html'
  // A copied document/archive is an attachment, not a rendering of
  // the HTML selection; never let the HTML shadow it.
  if (files.some((file) => !isImageFileLike(file))) return 'files'
  const imageCount = countHtmlImages(html)
  const hasText = htmlTextContent(html).length > 0
  const hasRichStructure =
    imageCount > 0 ||
    /<(p|div|table|ul|ol|li|h[1-6]|blockquote|pre|strong|em|b|i|u|s|code|hr|br)[\s/>]/i.test(html)
  // Text/formatting plus a bitmap: the bitmap is only the first
  // image (GitNoteA) or a rendered preview (Word/Excel cells).
  if (hasText && hasRichStructure) return 'html'
  // More images in the HTML than bitmap files: files cannot hold them all.
  if (imageCount > files.length) return 'html'
  // Lone image (browser copy-image, GitNoteA single image): the file
  // path uploads it inline instead of hotlinking the HTML src.
  return 'files'
}

function extensionForMime(mime: string): string {
  switch (mime.toLowerCase()) {
    case 'image/jpeg':
      return 'jpg'
    case 'image/svg+xml':
      return 'svg'
    case 'image/png':
    case 'image/gif':
    case 'image/webp':
    case 'image/bmp':
    case 'image/avif':
      return mime.slice('image/'.length)
    default:
      return 'png'
  }
}

function fileNameFor(alt: string, mime: string, index: number): string {
  const ext = extensionForMime(mime)
  const base = alt
    .replace(/[\\/:*?"<>|[\]]/g, ' ')
    .replace(/\s+/g, ' ')
    .trim()
    .replace(/\.(png|jpe?g|gif|webp|bmp|svg|avif)$/i, '')
    .slice(0, 80)
    .trim()
  return `${base || `pasted-image-${index + 1}`}.${ext}`
}

/**
 * Rewrite pasted HTML so every image a recipient could not load is
 * uploaded through the normal inline-attachment path, in place and
 * in order:
 *
 * - `data:image/...` srcs become uploads (GitNoteA embeds each
 *   copied image this way; keeping them would bloat the Markdown
 *   draft and skip the inline-CID send path).
 * - `file:` / `blob:` / `cid:` / relative srcs (Word temp files,
 *   GitNoteA relative paths when embedding was skipped) are matched
 *   to unused clipboard image files in order; with none left the
 *   image is dropped but its alt text stays, so the loss is visible
 *   instead of a broken-image icon that sends as a placeholder.
 * - `http(s):` and our own `/api/...` srcs are kept as-is (webpage
 *   paste, copying within WebMailA).
 *
 * Uploads are represented by placeholder `/api/uploads/...` tokens
 * in both `src` and `data-path`; the caller uploads each one and
 * swaps the token for the real upload path. `tokenSeed` keeps
 * tokens unique across overlapping pastes.
 */
export function preparePastedHtml(
  html: string,
  clipboardFiles: readonly ClipboardFileLike[],
  tokenSeed: string
): PreparedPasteHtml {
  const uploads: PastedImageUpload[] = []
  let droppedImages = 0
  const usedFileIndexes = new Set<number>()
  const seed = tokenSeed.replace(/[^a-zA-Z0-9-]/g, '') || 'paste'

  const nextClipboardImage = (): number => {
    for (let i = 0; i < clipboardFiles.length; i++) {
      if (!usedFileIndexes.has(i) && isImageFileLike(clipboardFiles[i])) {
        usedFileIndexes.add(i)
        return i
      }
    }
    return -1
  }

  const prepared = html.replace(IMG_TAG_RE, (tag) => {
    const attrs = parseAttrs(tag)
    const alt = (attrs.get('alt') ?? '').replace(/\s+/g, ' ').trim()
    const candidates = [attrs.get('data-path') ?? '', attrs.get('src') ?? '']
      .map((value) => value.trim())
      .filter(Boolean)
    const usable = candidates.find(
      (value) =>
        DATA_IMAGE_RE.test(value) ||
        /^https?:\/\//i.test(value) ||
        value.startsWith('/api/')
    )
    if (usable && !DATA_IMAGE_RE.test(usable)) {
      // Remote or already-uploaded image: leave the tag for the
      // editor sanitizer, which normalizes src/data-path.
      return tag
    }
    const token = `/api/uploads/pasted-pending-${seed}-${uploads.length + 1}`
    if (usable) {
      const mime = (DATA_IMAGE_RE.exec(usable)?.[1] ?? 'image/png').toLowerCase()
      uploads.push({
        token,
        alt,
        source: {
          kind: 'data-uri',
          dataUri: usable,
          mime,
          fileName: fileNameFor(alt, mime, uploads.length)
        }
      })
    } else {
      const fileIndex = nextClipboardImage()
      if (fileIndex < 0) {
        droppedImages += 1
        return alt ? `<span>${escapeAttr(alt)}</span>` : ''
      }
      uploads.push({ token, alt, source: { kind: 'clipboard-file', fileIndex } })
    }
    return `<img src="${token}" data-path="${token}" alt="${escapeAttr(alt)}">`
  })

  return { html: prepared, uploads, droppedImages }
}

/**
 * Swap a placeholder token in prepared HTML for its resolved image.
 * `replacement: null` removes the image (upload failed with no
 * fallback). Used by the Markdown source-mode paste, which resolves
 * tokens in the string before converting to Markdown; the rich
 * editor resolves them in the live DOM instead.
 */
export function resolvePastedImageToken(
  html: string,
  token: string,
  replacement: { src: string; dataPath: string } | null
): string {
  return html.replace(IMG_TAG_RE, (tag) => {
    const attrs = parseAttrs(tag)
    if (attrs.get('data-path') !== token && attrs.get('src') !== token) return tag
    if (!replacement) return ''
    const alt = (attrs.get('alt') ?? '').replace(/\s+/g, ' ').trim()
    return `<img src="${escapeAttr(replacement.src)}" data-path="${escapeAttr(replacement.dataPath)}" alt="${escapeAttr(alt)}">`
  })
}

/** Decode a `data:image/...` URI into a File for the upload endpoint. */
export function dataUriToFile(dataUri: string, fileName: string): File | null {
  const match = DATA_IMAGE_RE.exec(dataUri.trim())
  if (!match) return null
  const mime = (match[1] ?? 'image/png').toLowerCase()
  const payload = match[3] ?? ''
  try {
    let bytes: Uint8Array
    if (/;base64$/i.test(match[2] ?? '')) {
      const binary = atob(payload.replace(/\s/g, ''))
      bytes = new Uint8Array(binary.length)
      for (let i = 0; i < binary.length; i++) bytes[i] = binary.charCodeAt(i)
    } else {
      bytes = new TextEncoder().encode(decodeURIComponent(payload))
    }
    if (bytes.length === 0) return null
    return new File([bytes.buffer as ArrayBuffer], fileName, { type: mime })
  } catch {
    return null
  }
}
