/**
 * Frontend mirror of the backend search-operator grammar
 * (crates/webmail-core ParsedSearch::parse). The backend silently
 * ignores unknown `is:`/`has:` values and empty `from:`-style values,
 * which widens the result set with no explanation — `is:banana`
 * showed every mail. This detector produces the user-facing warning
 * for exactly the tokens the backend would drop or misread; it does
 * not change what is sent.
 */

const IS_VALUES = new Set(['unread', 'read', 'starred', 'important', '未讀', '已讀', '星號', '重要'])
const HAS_VALUES = new Set(['attachment', '附件'])
const CATEGORY_VALUES = new Set(['primary', 'updates', 'social', '主要', '通知', '社交'])
const VALUE_OPERATORS: Record<string, string> = {
  from: '寄件人',
  to: '收件人',
  subject: '主旨關鍵字',
  label: '標籤名稱',
  tag: '標籤名稱',
  '標籤': '標籤名稱',
  category: '分類（primary／updates／social）'
}

/**
 * Warnings for operator tokens that will not do what the user typed.
 * Plain terms (including unknown `foo:bar`, which the backend treats
 * as a literal search term) produce no warning.
 */
export function searchQueryWarnings(query: string): string[] {
  const warnings: string[] = []
  for (const token of query.split(/\s+/)) {
    if (!token) continue
    const lower = token.toLowerCase()
    // Full-width colon: 標籤：工作 / from：maya never reach the operator
    // parser and are searched as literal text.
    const fullWidth = lower.match(/^(from|to|subject|label|tag|category|is|has|標籤)：(.*)$/)
    if (fullWidth) {
      warnings.push(`「${token}」的冒號要用半形 :，目前會被當成一般關鍵字搜尋`)
      continue
    }
    if (lower.startsWith('is:')) {
      const value = lower.slice(3)
      if (!IS_VALUES.has(value)) {
        warnings.push(
          value
            ? `「is:${value}」不是支援的條件，已忽略（可用 is:unread／read／starred／important）`
            : '「is:」後面要接條件（unread／read／starred／important），目前已忽略'
        )
      }
      continue
    }
    if (lower.startsWith('has:')) {
      const value = lower.slice(4)
      if (!HAS_VALUES.has(value)) {
        warnings.push(
          value
            ? `「has:${value}」不是支援的條件，已忽略（可用 has:attachment）`
            : '「has:」後面要接 attachment，目前已忽略'
        )
      }
      continue
    }
    const colon = lower.indexOf(':')
    if (colon > 0) {
      const op = lower.slice(0, colon)
      const value = lower.slice(colon + 1)
      if (op in VALUE_OPERATORS) {
        if (!value) {
          warnings.push(`「${op}:」後面要接${VALUE_OPERATORS[op]}，目前已忽略這個條件`)
        } else if (op === 'category' && !CATEGORY_VALUES.has(value)) {
          warnings.push(
            `「category:${value}」沒有這個分類，結果會是空的（可用 primary／updates／social）`
          )
        }
      }
    }
  }
  return warnings
}
