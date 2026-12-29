import type { Attachment } from './types'

/**
 * Which attachments are already shown inline in the body, so the
 * attachment chip row must not repeat them.
 *
 * Content-ID alone is not enough: bodies also reference inline
 * parts as `cid:<attachment-id>` (our Markdown rewrite), as a local
 * `/api/emails/<id>/attachments/<att-id>` URL (HTML sidecars from
 * other clients / forwarded mail), or by bare filename in an
 * <img src>. All four forms count. Duplicate Content-IDs: the HTML
 * view rewrites only the first part, so only the first is hidden.
 */
function normalizeCid(raw: string): string {
  let cid = raw.trim()
  try {
    cid = decodeURIComponent(cid)
  } catch {
    // keep raw form; matching is still case-insensitive
  }
  return cid.replace(/^<|>$/g, '').trim().toLowerCase()
}

export function inlineAttachmentIds(
  attachments: Attachment[],
  html: string,
  bodyMd: string
): Set<string> {
  const text = `${html}\n${bodyMd}`
  const cidRefs = new Set<string>()
  for (const m of text.matchAll(/cid:([^\s"'<>()[\]\\]+)/gi)) {
    cidRefs.add(normalizeCid(m[1].replace(/[.,;]+$/, '')))
  }
  const urlRefs = new Set<string>()
  for (const m of text.matchAll(/\/attachments\/([^\s"'<>()[\]/?#]+)/g)) {
    try {
      urlRefs.add(decodeURIComponent(m[1]))
    } catch {
      urlRefs.add(m[1])
    }
  }
  const hidden = new Set<string>()
  const claimedCids = new Set<string>()
  for (const att of attachments) {
    const cid = att.contentId ? normalizeCid(att.contentId) : ''
    if (cid && cidRefs.has(cid) && !claimedCids.has(cid)) {
      claimedCids.add(cid)
      hidden.add(att.id)
      continue
    }
    if (cidRefs.has(normalizeCid(att.id)) || urlRefs.has(att.id)) {
      hidden.add(att.id)
      continue
    }
    // Bare-filename <img src="logo.png"> / Markdown ![x](logo.png):
    // only for images, and only in a src/link position so a body
    // merely mentioning the filename keeps its chip.
    if (att.kind === 'image' && att.name) {
      const name = att.name.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')
      const encoded = encodeURIComponent(att.name).replace(/[.*+?^${}()|[\]\\]/g, '\\$&')
      const re = new RegExp(
        `(?:src|href|background)\\s*=\\s*["'](?:[^"']*/)?(${name}|${encoded})["']|\\]\\((?:[^)]*/)?(${name}|${encoded})\\)`,
        'i'
      )
      if (re.test(text)) hidden.add(att.id)
    }
  }
  return hidden
}

/** Attachments to show as chips (inline body images removed). */
export function visibleAttachments(
  attachments: Attachment[],
  html: string,
  bodyMd: string
): Attachment[] {
  if (attachments.length === 0) return attachments
  const hidden = inlineAttachmentIds(attachments, html, bodyMd)
  return hidden.size === 0 ? attachments : attachments.filter((a) => !hidden.has(a.id))
}

/** Chip-row collapse: show at most `limit`, expand on demand. */
export const ATTACHMENT_CHIP_LIMIT = 8
export function collapsedAttachments<T>(items: T[], expanded: boolean): T[] {
  return expanded || items.length <= ATTACHMENT_CHIP_LIMIT
    ? items
    : items.slice(0, ATTACHMENT_CHIP_LIMIT)
}
