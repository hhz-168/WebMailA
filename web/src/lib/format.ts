import type { CalendarInvite, Contact, Email, ThreadSummary } from './types'
import { currentLocale, intlLocale, listSeparator, t } from './i18n.svelte'
import { highlightPartsForQuery, type SearchField } from './searchHighlight'

const WEEKDAYS = ['週日', '週一', '週二', '週三', '週四', '週五', '週六']
const WEEKDAYS_EN = ['Sun', 'Mon', 'Tue', 'Wed', 'Thu', 'Fri', 'Sat']
const MONTHS_EN = ['Jan', 'Feb', 'Mar', 'Apr', 'May', 'Jun', 'Jul', 'Aug', 'Sep', 'Oct', 'Nov', 'Dec']

export const IS_MAC = typeof navigator !== 'undefined' && /Mac|iPhone|iPad|iPod/i.test(navigator.platform || navigator.userAgent)
export const MOD_KEY = IS_MAC ? '⌘' : 'Ctrl'

export function parseDate(value: string | Date): Date {
  return value instanceof Date ? value : new Date(value)
}

function pad2(n: number): string {
  return n < 10 ? `0${n}` : String(n)
}

export function sameLocalDay(a: Date, b: Date): boolean {
  return a.getFullYear() === b.getFullYear() && a.getMonth() === b.getMonth() && a.getDate() === b.getDate()
}

/** Compact timestamp shown on list rows and grid cards (Hotmail style, localized to zh-TW). */
export function formatListTime(value: string, now: Date = new Date()): string {
  const d = parseDate(value)
  if (Number.isNaN(d.getTime())) return ''
  if (sameLocalDay(d, now)) return `${pad2(d.getHours())}:${pad2(d.getMinutes())}`
  const yesterday = new Date(now.getFullYear(), now.getMonth(), now.getDate() - 1)
  if (sameLocalDay(d, yesterday)) return t('昨天')
  const diffDays = (now.getTime() - d.getTime()) / 86_400_000
  if (currentLocale() !== 'zh-TW') {
    if (diffDays >= 0 && diffDays < 7)
      return new Intl.DateTimeFormat(intlLocale(), { weekday: 'short' }).format(d)
    return new Intl.DateTimeFormat(intlLocale(), {
      month: 'short',
      day: 'numeric',
      ...(d.getFullYear() === now.getFullYear() ? {} : { year: 'numeric' })
    }).format(d)
  }
  if (diffDays >= 0 && diffDays < 7) return WEEKDAYS[d.getDay()]
  if (d.getFullYear() === now.getFullYear()) return `${d.getMonth() + 1}月${d.getDate()}日`
  return `${d.getFullYear()}/${d.getMonth() + 1}/${d.getDate()}`
}

/** Full localized date-time used in reading pane and tooltips. */
export function formatFullDate(value: string): string {
  const d = parseDate(value)
  if (Number.isNaN(d.getTime())) return ''
  const time = `${pad2(d.getHours())}:${pad2(d.getMinutes())}`
  if (currentLocale() !== 'zh-TW') {
    const date = new Intl.DateTimeFormat(intlLocale(), {
      weekday: 'short',
      year: 'numeric',
      month: 'short',
      day: 'numeric'
    }).format(d)
    return `${date} ${time}`
  }
  return `${d.getFullYear()}年${d.getMonth() + 1}月${d.getDate()}日 ${WEEKDAYS[d.getDay()]} ${time}`
}

export function formatShortDate(value: string, now: Date = new Date()): string {
  const d = parseDate(value)
  if (Number.isNaN(d.getTime())) return ''
  if (currentLocale() !== 'zh-TW') {
    const md = new Intl.DateTimeFormat(intlLocale(), {
      month: 'short',
      day: 'numeric',
      ...(d.getFullYear() === now.getFullYear() ? {} : { year: 'numeric' })
    }).format(d)
    return `${md} ${pad2(d.getHours())}:${pad2(d.getMinutes())}`
  }
  const time = `${d.getMonth() + 1}月${d.getDate()}日 ${pad2(d.getHours())}:${pad2(d.getMinutes())}`
  // A different year (past or future) must be visible: a forged
  // 2030 date reading as plain "6月15日" hides exactly what matters.
  return d.getFullYear() === now.getFullYear() ? time : `${d.getFullYear()}年${time}`
}

export function formatRelative(value: string, now: Date = new Date()): string {
  const d = parseDate(value)
  if (Number.isNaN(d.getTime())) return ''
  const diff = now.getTime() - d.getTime()
  if (diff < 0) {
    // Future mail (sender clock skew or forgery): same-day shows the
    // time, anything further shows the date with its year.
    return sameLocalDay(d, now)
      ? `${pad2(d.getHours())}:${pad2(d.getMinutes())}`
      : formatShortDate(value, now)
  }
  const mins = Math.floor(diff / 60_000)
  if (mins < 1) return t('剛剛')
  if (mins < 60) return t('{n} 分鐘前', { n: mins })
  const hours = Math.floor(mins / 60)
  if (hours < 24 && sameLocalDay(d, now)) {
    return hours === 1 ? t('1 小時前') : t('{n} 小時前', { n: hours })
  }
  const yesterday = new Date(now.getFullYear(), now.getMonth(), now.getDate() - 1)
  if (sameLocalDay(d, yesterday)) {
    return t('昨天 {time}', { time: `${pad2(d.getHours())}:${pad2(d.getMinutes())}` })
  }
  return formatListTime(value, now)
}

export function formatFileSize(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return '0 KB'
  if (bytes < 1024) return `${bytes} B`
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(bytes < 10 * 1024 ? 1 : 0)} KB`
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`
}

export function contactName(c: Contact | null | undefined): string {
  if (!c) return t('未知寄件人')
  return (c.name || '').trim() || c.email || t('未知寄件人')
}

export function contactEmail(c: Contact | null | undefined): string {
  return c?.email?.trim() ?? ''
}

export function contactLabel(c: Contact | null | undefined): string {
  if (!c) return ''
  if (c.name && c.email) return `${c.name} <${c.email}>`
  return c.name || c.email
}

export function firstName(c: Contact | null | undefined): string {
  const n = contactName(c)
  const parts = n.split(/\s+/)
  if (parts.length > 1 && /^[\x00-\x7F]+$/.test(parts[0])) return parts[0]
  return n
}

export function initials(name: string, email = ''): string {
  const source = (name || email || '?').trim()
  if (!source) return '?'
  if (/[\u3400-\u9FFF\uF900-\uFAFF]/.test(source)) {
    const chars = Array.from(source.replace(/\s+/g, ''))
    return chars.slice(0, chars.length > 1 ? 2 : 1).join('')
  }
  const words = source.split(/[\s._-]+/).filter(Boolean)
  if (words.length >= 2) {
    const first = Array.from(words[0])[0] ?? ''
    const last = Array.from(words[words.length - 1])[0] ?? ''
    return (first + last).toUpperCase()
  }
  return Array.from(source).slice(0, 2).join('').toUpperCase()
}

const AVATAR_PALETTES: Array<{ bg: string; fg: string; ring: string }> = [
  { bg: '#DCE9E1', fg: '#1E5B48', ring: '#B9D4C5' },
  { bg: '#FBE3D4', fg: '#B0431D', ring: '#F3C7AD' },
  { bg: '#F2E8CC', fg: '#7A5B12', ring: '#E6D29D' },
  { bg: '#DFE8F3', fg: '#2E5C8A', ring: '#BED2E7' },
  { bg: '#EAE1F3', fg: '#5E4084', ring: '#D2C0E5' },
  { bg: '#E4EAD9', fg: '#4B6430', ring: '#CBD8B5' },
  { bg: '#F5DFE2', fg: '#8E3A4A', ring: '#E7C1C7' },
  { bg: '#E1ECEC', fg: '#256063', ring: '#BFDBDB' }
]

export function hashString(input: string): number {
  let h = 2166136261
  for (let i = 0; i < input.length; i++) {
    h ^= input.charCodeAt(i)
    h = Math.imul(h, 16777619)
  }
  return h >>> 0
}

export function avatarPalette(seed: string): { bg: string; fg: string; ring: string } {
  return AVATAR_PALETTES[hashString(seed.toLowerCase()) % AVATAR_PALETTES.length]
}

// Label/description are getters so reading them tracks the current
// locale: switching language re-renders without rebuilding the map.
export const FOLDER_META: Record<string, { label: string; description: string }> = {
  inbox: {
    get label() { return t('收件匣') },
    get description() { return t('所有新進郵件都在這裡') }
  },
  starred: {
    get label() { return t('已加星號') },
    get description() { return t('你標記為重要的對話') }
  },
  sent: {
    get label() { return t('已寄出') },
    get description() { return t('你寄出的郵件') }
  },
  drafts: {
    get label() { return t('草稿') },
    get description() { return t('尚未寄出的草稿') }
  },
  archive: {
    get label() { return t('封存') },
    get description() { return t('已處理、留待日後查閱') }
  },
  junk: {
    get label() { return t('垃圾郵件') },
    get description() { return t('被過濾的郵件') }
  },
  trash: {
    get label() { return t('刪除的郵件') },
    get description() { return t('刪除後暫存於此，可還原或永久刪除') }
  },
  all: {
    get label() { return t('所有郵件') },
    get description() { return t('收件匣、封存與已寄出') }
  }
}

export function folderLabel(id: string): string {
  return FOLDER_META[id]?.label ?? id
}

export const CATEGORY_META: Record<string, { label: string; tone: string }> = {
  primary: {
    get label() { return t('主要') },
    tone: 'primary'
  },
  updates: {
    get label() { return t('通知（分類）') },
    tone: 'updates'
  },
  social: {
    get label() { return t('社交') },
    tone: 'social'
  }
}

export function categoryLabel(id: string): string {
  return CATEGORY_META[id]?.label ?? t('主要')
}

export function attachmentExt(name: string): string {
  const i = name.lastIndexOf('.')
  if (i <= 0 || i === name.length - 1) return 'FILE'
  return name.slice(i + 1).toUpperCase().slice(0, 5)
}

export function attachmentKindLabel(kind: string): string {
  switch (kind) {
    case 'doc':
      return t('文件')
    case 'sheet':
      return t('試算表')
    case 'slide':
      return t('簡報')
    case 'pdf':
      return 'PDF'
    case 'image':
      return t('圖片')
    case 'csv':
      return 'CSV'
    case 'archive':
      return t('封存檔')
    case 'text':
      return t('文字')
    default:
      return t('檔案')
  }
}

/** Only formats OnlyOffice can actually save back should be labeled as editable. */
export function isEditableOffice(name: string): boolean {
  const ext = (name.split('.').pop() ?? '').toLowerCase()
  return ['docx', 'xlsx', 'pptx', 'odt', 'ods', 'odp', 'rtf', 'csv'].includes(ext)
}

export function replySubject(subject: string): string {
  const trimmed = (subject || '').trim()
  if (/^(re|回覆)\s*[:：]/i.test(trimmed)) return trimmed
  return `Re: ${trimmed || t('（無主旨）')}`
}

export function forwardSubject(subject: string): string {
  const trimmed = (subject || '').trim()
  if (/^(fwd|fw|轉寄)\s*[:：]/i.test(trimmed)) return trimmed
  return `Fwd: ${trimmed || t('（無主旨）')}`
}

export function quoteMarkdown(body: string): string {
  return body
    .split(/\r?\n/)
    .map((line) => (line.trim().length > 0 ? `> ${line}` : '>'))
    .join('\n')
}

export function buildReplyBody(source: Email): string {
  const when = formatFullDate(source.date)
  const header = t('在 {when}，{from} 寫道：', { when, from: contactLabel(source.from) })
  return `\n\n---\n\n${header}\n\n${quoteMarkdown(source.bodyMd)}\n`
}

export function buildForwardBody(source: Email): string {
  const when = formatFullDate(source.date)
  const sep = listSeparator()
  const to = source.to.map(contactLabel).join(sep) || t('（無）')
  const cc = source.cc?.length
    ? `\n- **${t('副本：')}** ${source.cc.map(contactLabel).join(sep)}`
    : ''
  const from =
    source.fromAll && source.fromAll.length > 1
      ? source.fromAll.map(contactLabel).join(sep)
      : contactLabel(source.from)
  return `\n\n---\n\n**${t('轉寄的郵件')}**\n\n- **${t('寄件人：')}** ${from}\n- **${t('日期：')}** ${when}\n- **${t('主旨：')}** ${source.subject}\n- **${t('收件人：')}** ${to}${cc}\n\n${quoteMarkdown(source.bodyMd)}\n`
}

export function collectReplyRecipients(source: Email, all: 'all' | 'sender', accountEmail = ''): string[] {
  const out: string[] = []
  const seen = new Set<string>()
  const me = accountEmail.trim().toLowerCase()
  const isMe = (email: string) => Boolean(me) && email.toLowerCase() === me
  const push = (c: Contact) => {
    const email = c.email?.trim()
    if (!email) return
    const key = email.toLowerCase()
    if (isMe(key) || seen.has(key)) return
    seen.add(key)
    out.push(c.name ? `${c.name} <${email}>` : email)
  }
  // Reply-To wins over From (mailing lists, no-reply senders with a
  // real reply address); multi-From keeps every sender.
  const replyTargets =
    source.replyTo && source.replyTo.length > 0
      ? source.replyTo
      : source.fromAll && source.fromAll.length > 1
        ? source.fromAll
        : [source.from]
  for (const c of replyTargets) {
    if (!isMe(c.email.trim())) push(c)
  }
  if (all === 'all') {
    source.to.forEach(push)
    source.cc.forEach(push)
  }
  if (out.length === 0) source.to.forEach(push)
  return out
}

export function previewText(text: string, max = 160): string {
  const clean = text
    .replace(/[#>*_`~\-\[\]()!]/g, '')
    .replace(/\s+/g, ' ')
    .trim()
  return clean.length > max ? `${clean.slice(0, max)}…` : clean
}

/**
 * Highlight the parts of `text` the search query matches in the
 * given field (free terms everywhere, from:/subject: only in their
 * own field, filter operators nowhere). See lib/searchHighlight.
 */
export function highlightParts(
  text: string,
  q: string,
  field: SearchField = 'body'
): Array<{ text: string; hit: boolean }> {
  if (!text || !q.trim()) return [{ text, hit: false }]
  return highlightPartsForQuery(text, q, field)
}

export function summaryIsUnread(t: ThreadSummary): boolean {
  return t.unread || t.unreadCount > 0
}

export const KEYBOARD_HINTS: Array<{ keys: string; label: string }> = [
  { keys: 'J / K', get label() { return t('下一封 / 上一封') } },
  { keys: 'Enter', get label() { return t('開啟並標示已讀') } },
  { keys: 'E', get label() { return t('封存') } },
  { keys: '#', get label() { return t('移至「刪除的郵件」') } },
  { keys: 'R', get label() { return t('回覆') } },
  { keys: 'S', get label() { return t('加星號') } },
  { keys: 'C', get label() { return t('撰寫新郵件') } },
  { keys: '⌘K', get label() { return t('命令面板') } },
  { keys: '?', get label() { return t('快捷鍵說明') } }
]

/** Instant for a naive wall-clock time in an IANA zone (Intl offset trick),
 * or in a fixed `UTC±HH:MM` offset (custom VTIMEZONE zones). Null when the
 * zone name is not recognised — callers must name it, not guess. */
export function zonedInstant(naiveIso: string, timeZone: string): Date | null {
  const m = naiveIso.match(/^(\d{4})-(\d{2})-(\d{2})T(\d{2}):(\d{2}):(\d{2})/)
  if (!m) return null
  const asUtc = Date.UTC(+m[1], +m[2] - 1, +m[3], +m[4], +m[5], +m[6])
  const offset = timeZone.match(/^UTC([+-])(\d{2}):(\d{2})$/)
  if (offset) {
    const sign = offset[1] === '-' ? -1 : 1
    return new Date(asUtc - sign * (+offset[2] * 60 + +offset[3]) * 60_000)
  }
  try {
    const fmt = new Intl.DateTimeFormat('en-US', {
      timeZone,
      year: 'numeric',
      month: '2-digit',
      day: '2-digit',
      hour: '2-digit',
      minute: '2-digit',
      second: '2-digit',
      hourCycle: 'h23'
    })
    const offsetAt = (ts: number) => {
      const parts = Object.fromEntries(fmt.formatToParts(new Date(ts)).map((x) => [x.type, x.value]))
      const zonedAsUtc = Date.UTC(
        +parts.year,
        +parts.month - 1,
        +parts.day,
        +parts.hour % 24,
        +parts.minute,
        +parts.second
      )
      return zonedAsUtc - ts
    }
    let instant = asUtc - offsetAt(asUtc)
    instant = asUtc - offsetAt(instant)
    return new Date(instant)
  } catch {
    return null
  }
}

function inviteInstant(value: string | null | undefined, timeZone: string | null | undefined): Date | null {
  if (!value) return null
  if (value.endsWith('Z')) return new Date(value)
  if (timeZone && timeZone !== 'UTC') return zonedInstant(value, timeZone)
  return new Date(value)
}

/** Display string for a calendar invite's start/end.
 * DTEND may carry its own time zone; all-day DTEND is exclusive (the
 * day after the last day), so it displays as end-1. An unrecognised
 * zone is named with the wall time instead of being silently treated
 * as local time. */
export function formatInviteWhen(inv: CalendarInvite): string {
  const loc = intlLocale()
  const cjk = currentLocale() === 'zh-TW' || currentLocale() === 'zh-CN' || currentLocale() === 'ja'
  const rangeSep = cjk ? ' ～ ' : ' – '
  const fmtDate = (d: Date) =>
    new Intl.DateTimeFormat(loc, {
      month: currentLocale().startsWith('zh') ? 'numeric' : 'short',
      day: 'numeric',
      weekday: 'short'
    }).format(d)
  const fmtTime = (d: Date) =>
    new Intl.DateTimeFormat(loc, { hour: '2-digit', minute: '2-digit', hourCycle: 'h23' }).format(d)
  if (inv.allDay) {
    const start = inv.dtstart
    let displayEnd: string | null = null
    if (inv.dtend && inv.dtend > start) {
      const endDate = new Date(`${inv.dtend}T00:00:00Z`)
      if (!Number.isNaN(endDate.getTime())) {
        endDate.setUTCDate(endDate.getUTCDate() - 1)
        displayEnd = endDate.toISOString().slice(0, 10)
      }
    }
    return displayEnd && displayEnd > start
      ? t('{start} ～ {end}（全天）', { start, end: displayEnd })
      : t('{start}（全天）', { start })
  }
  const endZone = inv.dtendTimezone ?? inv.timezone
  const start = inviteInstant(inv.dtstart, inv.timezone)
  if (!start || Number.isNaN(start.getTime())) {
    // Unrecognised zone (or unparseable value): show the wall time
    // and name the zone rather than pretending it is local.
    const wall = inv.dtstart.replace('T', ' ').slice(0, 16)
    const endWall = inv.dtend ? `${rangeSep}${inv.dtend.replace('T', ' ').slice(0, 16)}` : ''
    return inv.timezone
      ? `${wall}${endWall}${t('（時區 {zone}，無法換算）', { zone: inv.timezone })}`
      : `${wall}${endWall}`
  }
  const end = inviteInstant(inv.dtend, endZone)
  let text = `${fmtDate(start)} ${fmtTime(start)}`
  if (end && !Number.isNaN(end.getTime())) {
    text +=
      fmtDate(end) === fmtDate(start)
        ? `${rangeSep}${fmtTime(end)}`
        : `${rangeSep}${fmtDate(end)} ${fmtTime(end)}`
  } else if (inv.dtend && endZone && endZone !== inv.timezone) {
    text += `${rangeSep}${inv.dtend.replace('T', ' ').slice(0, 16)}${t('（結束時區 {zone}，無法換算）', { zone: endZone })}`
  }
  const localTz = Intl.DateTimeFormat().resolvedOptions().timeZone
  if (inv.timezone && inv.timezone !== localTz && inv.timezone !== 'UTC') {
    const wall = inv.dtstart.replace('T', ' ').slice(0, 16)
    text += t('（原時區 {zone} {wall}）', { zone: inv.timezone, wall })
  }
  if (endZone && inv.timezone && endZone !== inv.timezone && inv.dtend) {
    const wall = inv.dtend.replace('T', ' ').slice(0, 16)
    text += t('（結束原時區 {zone} {wall}）', { zone: endZone, wall })
  }
  return text
}

/**
 * Tail of a filesystem path for narrow UI: the last `segments`
 * components, prefixed with … when anything was dropped. The full
 * path stays available via tooltip / click-to-copy; showing the tail
 * (…\WebMailA\data\vault) identifies the folder, while the old
 * left-truncation hid exactly the meaningful end.
 */
export function tailPath(path: string, segments = 3): string {
  const trimmed = (path ?? '').trim()
  if (!trimmed) return ''
  const sep = trimmed.includes('\\') ? '\\' : '/'
  const parts = trimmed.split(/[\\/]+/).filter(Boolean)
  if (parts.length <= segments) return trimmed
  return `…${sep}${parts.slice(-segments).join(sep)}`
}
