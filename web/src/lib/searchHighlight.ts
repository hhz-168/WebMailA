import { normalizeSearchText, searchTokens } from './searchQuery'

export type SearchField = 'subject' | 'sender' | 'recipient' | 'body'

export interface SearchHighlightTerms {
  subject: string[]
  sender: string[]
  recipient: string[]
  body: string[]
}

export interface SearchHitRange {
  start: number
  end: number
  term: string
}

const NO_HIGHLIGHT_OPERATORS = new Set([
  'label',
  'tag',
  '標籤',
  'category',
  'is',
  'has'
])

function pushTerm(list: string[], raw: string) {
  const term = normalizeSearchText(raw).trim()
  if (term && !list.includes(term)) list.push(term)
}

/**
 * Which literal text each part of a search query should highlight.
 * Free terms and quoted phrases search every field; field operators
 * highlight only their own field's value; filter operators
 * (tag:/is:/has:/category:) and unknown operators highlight nothing,
 * so the operator text itself is never painted as a hit.
 */
export function parseSearchHighlightTerms(query: string): SearchHighlightTerms {
  const terms: SearchHighlightTerms = { subject: [], sender: [], recipient: [], body: [] }
  for (const { text: token, quoted } of searchTokens(query)) {
    if (quoted) {
      pushTerm(terms.subject, token)
      pushTerm(terms.sender, token)
      pushTerm(terms.recipient, token)
      pushTerm(terms.body, token)
      continue
    }
    const lower = normalizeSearchText(token)
    const colon = lower.indexOf(':')
    if (colon > 0 && !lower.includes('://')) {
      const op = lower.slice(0, colon)
      const value = lower.slice(colon + 1)
      if (op === 'from') {
        pushTerm(terms.sender, value)
        continue
      }
      if (op === 'to') {
        pushTerm(terms.recipient, value)
        continue
      }
      if (op === 'subject') {
        pushTerm(terms.subject, value)
        continue
      }
      if (NO_HIGHLIGHT_OPERATORS.has(op) || /^[a-z][a-z_-]*$/.test(op)) {
        continue
      }
    }
    pushTerm(terms.subject, token)
    pushTerm(terms.sender, token)
    pushTerm(terms.recipient, token)
    pushTerm(terms.body, token)
  }
  return terms
}

export function hasSearchHighlightTerms(terms: SearchHighlightTerms): boolean {
  return (
    terms.subject.length > 0 ||
    terms.sender.length > 0 ||
    terms.recipient.length > 0 ||
    terms.body.length > 0
  )
}

/**
 * Non-overlapping hit ranges in the ORIGINAL text. Matching uses the
 * backend normalization (full-width → half-width, case fold), with an
 * index map back to original offsets so a full-width Ｈｅｌｌｏ in the
 * mail highlights correctly when the query typed hello (and the
 * reverse). At any position the longest term wins, so a quoted
 * phrase beats its own words.
 */
export function findSearchHits(text: string, rawTerms: string[]): SearchHitRange[] {
  if (!text || rawTerms.length === 0) return []
  const terms = [...new Set(rawTerms.map((t) => normalizeSearchText(t)).filter(Boolean))].sort(
    (a, b) => b.length - a.length
  )
  if (terms.length === 0) return []

  let normalized = ''
  const mapStart: number[] = []
  const mapEnd: number[] = []
  for (let i = 0; i < text.length; ) {
    const cp = text.codePointAt(i) ?? 0
    const ch = String.fromCodePoint(cp)
    const norm = normalizeSearchText(ch)
    for (let u = 0; u < norm.length; u += 1) {
      mapStart.push(i)
      mapEnd.push(i + ch.length)
    }
    normalized += norm
    i += ch.length
  }

  const hits: SearchHitRange[] = []
  let pos = 0
  while (pos < normalized.length) {
    const term = terms.find((t) => normalized.startsWith(t, pos))
    if (!term) {
      pos += 1
      continue
    }
    const start = mapStart[pos]
    const end = mapEnd[pos + term.length - 1]
    hits.push({ start, end, term })
    // Advance past every normalized unit of the last matched original
    // character (case folding can expand one character to several).
    pos += term.length
    while (pos < normalized.length && mapStart[pos] < end) pos += 1
  }
  return hits
}

export function countSearchHits(text: string, terms: string[]): number {
  return findSearchHits(text, terms).length
}

export function highlightPartsWithTerms(
  text: string,
  terms: string[]
): Array<{ text: string; hit: boolean }> {
  const hits = findSearchHits(text, terms)
  if (hits.length === 0) return [{ text, hit: false }]
  const parts: Array<{ text: string; hit: boolean }> = []
  let cursor = 0
  for (const hit of hits) {
    if (hit.start > cursor) parts.push({ text: text.slice(cursor, hit.start), hit: false })
    parts.push({ text: text.slice(hit.start, hit.end), hit: true })
    cursor = hit.end
  }
  if (cursor < text.length) parts.push({ text: text.slice(cursor), hit: false })
  return parts.filter((p) => p.text.length > 0)
}

export function highlightPartsForQuery(
  text: string,
  query: string,
  field: SearchField
): Array<{ text: string; hit: boolean }> {
  return highlightPartsWithTerms(text, parseSearchHighlightTerms(query)[field])
}

/**
 * Approximate visible text of a Markdown body for hit counting in
 * collapsed messages (the backend counts the same way: link/image
 * labels kept, URLs and markup dropped).
 */
export function plainTextForSearch(bodyMd: string): string {
  return bodyMd
    .replace(/!\[([^\]]*)\]\([^)]*\)/g, '$1')
    .replace(/\[([^\]]*)\]\([^)]*\)/g, '$1')
    .replace(/<[^>]{0,200}>/g, ' ')
    .replace(/[*`~#>|]/g, ' ')
    .replace(/(^|[^A-Za-z0-9])_+|_+(?=$|[^A-Za-z0-9])/g, '$1 ')
}

export function countBodySearchHits(bodyMd: string, terms: string[]): number {
  if (terms.length === 0) return 0
  return countSearchHits(plainTextForSearch(bodyMd), terms)
}

const SKIP_SELECTOR =
  'script, style, textarea, input, select, button, svg, math, mark.search-hit, .md-code-copy'

function isHiddenForSearch(el: Element): boolean {
  let node: Element | null = el
  while (node) {
    if (node.hasAttribute('hidden')) return true
    const style = (node.getAttribute('style') ?? '').replace(/\s+/g, '').toLowerCase()
    if (
      style.includes('display:none') ||
      style.includes('visibility:hidden') ||
      style.includes('opacity:0;') ||
      style.endsWith('opacity:0')
    ) {
      return true
    }
    const cls = `${node.getAttribute('class') ?? ''} ${node.getAttribute('id') ?? ''}`.toLowerCase()
    if (/(^|[\s_-])(hidden|preheader|d-none|hide)([\s_-]|$)/.test(cls)) return true
    node = node.parentElement
  }
  return false
}

/** Remove every search mark under root, restoring plain text nodes. */
export function clearSearchHighlights(root: ParentNode): void {
  root.querySelectorAll('mark.search-hit').forEach((mark) => {
    const parent = mark.parentNode
    if (!parent) return
    parent.replaceChild(root.ownerDocument?.createTextNode(mark.textContent ?? '') ?? mark, mark)
    parent.normalize()
  })
}

/**
 * Wrap every hit in <mark class="search-hit"> by splitting text
 * nodes only — element structure, links and images are untouched,
 * and no HTML string is ever built from mail content (no XSS path).
 * Returns the number of marks created.
 */
export function highlightSearchInDom(
  root: HTMLElement,
  terms: string[],
  options?: { skipHidden?: boolean }
): number {
  clearSearchHighlights(root)
  if (terms.length === 0) return 0
  const doc = root.ownerDocument
  const walker = doc.createTreeWalker(root, NodeFilter.SHOW_TEXT, {
    acceptNode(node: Node) {
      const parent = node.parentElement
      if (!parent || !node.nodeValue) return NodeFilter.FILTER_REJECT
      if (parent.closest(SKIP_SELECTOR)) return NodeFilter.FILTER_REJECT
      if (options?.skipHidden && isHiddenForSearch(parent)) return NodeFilter.FILTER_REJECT
      return NodeFilter.FILTER_ACCEPT
    }
  })
  const textNodes: Text[] = []
  while (walker.nextNode()) textNodes.push(walker.currentNode as Text)

  let count = 0
  for (const node of textNodes) {
    const text = node.nodeValue ?? ''
    const hits = findSearchHits(text, terms)
    if (hits.length === 0) continue
    const fragment = doc.createDocumentFragment()
    let cursor = 0
    for (const hit of hits) {
      if (hit.start > cursor) {
        fragment.appendChild(doc.createTextNode(text.slice(cursor, hit.start)))
      }
      const mark = doc.createElement('mark')
      mark.className = 'search-hit'
      mark.setAttribute('data-search-hit', 'true')
      mark.textContent = text.slice(hit.start, hit.end)
      fragment.appendChild(mark)
      count += 1
      cursor = hit.end
    }
    if (cursor < text.length) fragment.appendChild(doc.createTextNode(text.slice(cursor)))
    node.parentNode?.replaceChild(fragment, node)
  }
  return count
}
