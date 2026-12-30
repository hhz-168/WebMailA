/**
 * Frontend mirror of the backend search-operator grammar
 * (crates/webmail-core ParsedSearch::parse). The backend normalizes
 * full-width characters and case, honors quoted phrases, and treats
 * unknown operators as matching NOTHING (bulk refuses outright) —
 * never as silently ignored. This detector produces the user-facing
 * warning for exactly the tokens that will behave that way; it does
 * not change what is sent.
 */

import { t } from './i18n.svelte'

const IS_VALUES = new Set(['unread', 'read', 'starred', 'important', '未讀', '已讀', '星號', '重要'])
const HAS_VALUES = new Set(['attachment', '附件'])
const CATEGORY_VALUES = new Set(['primary', 'updates', 'social', '主要', '通知', '社交'])
// English operators (from:/to:/subject:/label:/tag:/category:) are the
// grammar; 標籤: stays as a Chinese alias. Only the value description
// shown in warnings is localized.
function valueOperatorLabel(op: string): string | null {
  switch (op) {
    case 'from':
      return t('寄件人（搜尋說明）')
    case 'to':
      return t('收件人（搜尋說明）')
    case 'subject':
      return t('主旨關鍵字')
    case 'label':
    case 'tag':
    case '標籤':
      return t('標籤名稱')
    case 'category':
      return t('分類（primary／updates／social）')
    default:
      return null
  }
}

/** Same normalization as the backend: full-width → half-width, case fold. */
export function normalizeSearchText(raw: string): string {
  let out = ''
  for (const ch of raw) {
    const code = ch.codePointAt(0) ?? 0
    if (code === 0x3000) out += ' '
    else if (code >= 0xff01 && code <= 0xff5e) out += String.fromCodePoint(code - 0xfee0)
    else out += ch
  }
  return out.toLowerCase()
}

/** Tokenize honoring quoted phrases ("…", “…” , 「…」), like the backend.
 * Quoted tokens are plain phrases, never operators. */
export function searchTokens(raw: string): Array<{ text: string; quoted: boolean }> {
  const tokens: Array<{ text: string; quoted: boolean }> = []
  let current = ''
  let quoted = false
  let close: string | null = null
  const flush = () => {
    if (current) tokens.push({ text: current, quoted })
    current = ''
    quoted = false
  }
  for (const ch of raw) {
    if (close) {
      if (ch === close) close = null
      else current += ch
    } else if (ch === '"') { close = '"'; quoted = true }
    else if (ch === '\uff02') { close = '\uff02'; quoted = true }
    else if (ch === '“') { close = '”'; quoted = true }
    else if (ch === '「') { close = '」'; quoted = true }
    else if (/\s/.test(ch) || ch === '　') flush()
    else current += ch
  }
  flush()
  return tokens
}

/**
 * Warnings for operator tokens that will not do what the user typed.
 * Plain terms produce no warning. Unknown `foo:bar` operators match
 * nothing on the backend, so they warn too.
 */
export function searchQueryWarnings(query: string): string[] {
  const warnings: string[] = []
  for (const { text: token, quoted } of searchTokens(query)) {
    if (quoted) continue
    const lower = normalizeSearchText(token)
    if (lower.startsWith('is:')) {
      const value = lower.slice(3)
      if (!IS_VALUES.has(value)) {
        warnings.push(
          value
            ? t('「is:{value}」不是支援的條件，結果會是空的（可用 is:unread／read／starred／important）', {
                value
              })
            : t('「is:」後面要接條件（unread／read／starred／important），目前結果會是空的')
        )
      }
      continue
    }
    if (lower.startsWith('has:')) {
      const value = lower.slice(4)
      if (!HAS_VALUES.has(value)) {
        warnings.push(
          value
            ? t('「has:{value}」不是支援的條件，結果會是空的（可用 has:attachment）', { value })
            : t('「has:」後面要接 attachment，目前結果會是空的')
        )
      }
      continue
    }
    const colon = lower.indexOf(':')
    if (colon > 0) {
      const op = lower.slice(0, colon)
      const value = lower.slice(colon + 1)
      const valueLabel = valueOperatorLabel(op)
      if (valueLabel !== null) {
        if (!value) {
          warnings.push(t('「{op}:」後面要接{label}，目前結果會是空的', { op, label: valueLabel }))
        } else if (op === 'category' && !CATEGORY_VALUES.has(value)) {
          warnings.push(
            t('「category:{value}」沒有這個分類，結果會是空的（可用 primary／updates／social）', {
              value
            })
          )
        }
      } else if (/^[a-z][a-z_-]*$/.test(op) && !lower.includes('://')) {
        warnings.push(
          t('「{op}:」不是支援的搜尋條件，結果會是空的（可用 from:／to:／subject:／label:／is:／has:）', {
            op
          })
        )
      }
    }
  }
  return warnings
}
