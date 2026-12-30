import { describe, expect, it } from 'vitest'
import {
  buildForwardBody,
  collectReplyRecipients,
  buildReplyBody,
  formatInviteWhen,
  formatRelative,
  folderLabel,
  formatShortDate,
  forwardSubject,
  highlightParts,
  isEditableOffice,
  previewText,
  replySubject,
  tailPath,
  zonedInstant
} from './format'
import type { CalendarInvite } from './types'

describe('markdown mail formatting helpers', () => {
  it('names the trash folder 刪除的郵件 (Outlook), distinct from 垃圾郵件', () => {
    expect(folderLabel('trash')).toBe('刪除的郵件')
    expect(folderLabel('junk')).toBe('垃圾郵件')
  })

  it('adds reply and forward prefixes only once', () => {
    expect(replySubject('季度檢討')).toBe('Re: 季度檢討')
    expect(replySubject('Re: 季度檢討')).toBe('Re: 季度檢討')
    expect(replySubject('Re：季度檢討')).toBe('Re：季度檢討')
    expect(forwardSubject('季度檢討')).toBe('Fwd: 季度檢討')
    expect(forwardSubject('Fwd: 季度檢討')).toBe('Fwd: 季度檢討')
  })

  it('quotes the original message as Markdown when replying', () => {
    const body = buildReplyBody({
      id: 'm1',
      threadId: 't1',
      folder: 'inbox',
      from: { name: 'Maya Chen', email: 'maya@example.com' },
      to: [{ name: 'Alex Lin', email: 'alex.lin@webmaila.app' }],
      cc: [],
      bcc: [],
      subject: '季度檢討',
      snippet: '',
      date: '2026-12-15T08:30:00Z',
      read: true,
      starred: false,
      important: false,
      labels: [],
      attachments: [],
      category: 'primary',
      cover: null,
      bodyMd: '第一行\n\n第二行'
    })
    expect(body).toContain('Maya Chen <maya@example.com> 寫道')
    expect(body).toContain('> 第一行')
    expect(body).toContain('>\n> 第二行')
  })

  it('includes metadata when forwarding', () => {
    const body = buildForwardBody({
      id: 'm2',
      threadId: 't2',
      folder: 'inbox',
      from: { name: 'Maya Chen', email: 'maya@example.com' },
      to: [{ name: 'Alex Lin', email: 'alex.lin@webmaila.app' }],
      cc: [],
      bcc: [],
      subject: '設計稿',
      snippet: '',
      date: '2026-12-15T08:30:00Z',
      read: true,
      starred: false,
      important: false,
      labels: [],
      attachments: [],
      category: 'primary',
      cover: null,
      bodyMd: '# 標題\n內容'
    })
    expect(body).toContain('**轉寄的郵件**')
    expect(body).toContain('- **寄件人：** Maya Chen <maya@example.com>')
    expect(body).toContain('> # 標題')
  })

  it('marks only editable office formats as writable', () => {
    expect(isEditableOffice('report.docx')).toBe(true)
    expect(isEditableOffice('budget.XLSX')).toBe(true)
    expect(isEditableOffice('deck.pptx')).toBe(true)
    expect(isEditableOffice('scan.pdf')).toBe(false)
    expect(isEditableOffice('notes.txt')).toBe(false)
  })

  it('highlights search tokens and ignores operators', () => {
    const parts = highlightParts('季度 design 檢討', 'design is:unread')
    expect(parts.filter((p) => p.hit).map((p) => p.text)).toEqual(['design'])
  })

  it('builds a compact plain-text preview from Markdown', () => {
    const text = previewText('## 標題\n\n- **重點**：簡報已完成 [連結](https://example.com)', 20)
    expect(text.length).toBeLessThanOrEqual(21)
    expect(text).not.toMatch(/[#*`\[\]]/)
  })
})

describe('future dates and calendar invite times', () => {
  const now = new Date('2026-12-27T00:30:00+08:00')

  it('shows the year for future mail in another year', () => {
    expect(formatRelative('2030-06-15T10:00:00+08:00', now)).toContain('2030')
    expect(formatShortDate('2030-06-15T10:00:00+08:00', now)).toContain('2030')
    expect(formatShortDate('2026-12-26T10:00:00+08:00', now)).not.toContain('2026')
  })

  it('shows the time for same-day future mail', () => {
    const later = new Date(now.getTime() + 60 * 60_000)
    expect(formatRelative(later.toISOString(), now)).toMatch(/^\d{2}:\d{2}$/)
  })

  const invite = (over: Partial<CalendarInvite>): CalendarInvite => ({
    uid: 'u',
    method: 'REQUEST',
    sequence: 0,
    summary: 'x',
    dtstart: '2027-01-15T10:00:00',
    dtend: '2027-01-15T11:00:00',
    timezone: 'America/New_York',
    allDay: false,
    location: '',
    attendees: [],
    description: '',
    status: '',
    superseded: false,
    ...over
  })

  it('all-day end is exclusive: displays end-1 day', () => {
    expect(
      formatInviteWhen(invite({ allDay: true, dtstart: '2026-12-26', dtend: '2026-12-27', timezone: null }))
    ).toBe('2026-12-26（全天）')
    expect(
      formatInviteWhen(invite({ allDay: true, dtstart: '2026-12-26', dtend: '2026-12-29', timezone: null }))
    ).toBe('2026-12-26 ～ 2026-12-28（全天）')
  })

  it('dtend in its own zone converts from that zone', () => {
    // Start 10:00 New York (EST, UTC-5) = 23:00 Taipei same day.
    // End 2027-01-16 00:00 Taipei = 11:00 EST = one hour later.
    // If dtend were wrongly read as New York time it would land
    // ~14 hours later, on the next local day in most zones; the
    // end wall time in the note pins the conversion source.
    const text = formatInviteWhen(
      invite({ dtend: '2027-01-16T00:00:00', dtendTimezone: 'Asia/Taipei' })
    )
    expect(text).toContain('結束原時區 Asia/Taipei 2027-01-16 00:00')
    const start = zonedInstant('2027-01-15T10:00:00', 'America/New_York')
    const end = zonedInstant('2027-01-16T00:00:00', 'Asia/Taipei')
    expect(end!.getTime() - start!.getTime()).toBe(60 * 60_000)
  })

  it('fixed UTC offset zones convert; unknown zones are named, not guessed', () => {
    const instant = zonedInstant('2027-01-15T10:00:00', 'UTC+09:00')
    expect(instant!.toISOString()).toBe('2027-01-15T01:00:00.000Z')
    expect(zonedInstant('2027-01-15T10:00:00', 'Mars/Olympus')).toBeNull()
    const text = formatInviteWhen(invite({ timezone: 'Mars/Olympus' }))
    expect(text).toContain('Mars/Olympus')
    expect(text).toContain('無法換算')
    expect(text).toContain('2027-01-15 10:00')
  })
})

describe('tailPath', () => {
  it('shows the last segments with an ellipsis prefix', () => {
    expect(tailPath('C:\\projs\\my\\HAOFU\\WebMailA\\data\\vault')).toBe('…\\WebMailA\\data\\vault')
    expect(tailPath('/home/ken/mail/data/vault')).toBe('…/mail/data/vault')
  })
  it('keeps short paths whole', () => {
    expect(tailPath('data\\vault')).toBe('data\\vault')
    expect(tailPath('')).toBe('')
  })
})


describe('Reply-To / multi-From / forward header', () => {
  const base = {
    id: 'm1', threadId: 't1', folder: 'inbox',
    from: { name: 'No Reply', email: 'noreply@example.com' },
    to: [{ name: 'Ken', email: 'ken@example.com' }],
    cc: [{ name: 'Cc Person', email: 'cc@example.com' }],
    bcc: [], subject: 'Hi', snippet: '', date: '2026-12-15T08:30:00Z',
    read: true, starred: false, important: false, labels: [],
    bodyMd: 'hello', attachments: []
  } as never
  it('reply prefers Reply-To over From', () => {
    const src = { ...(base as object), replyTo: [{ name: 'Real', email: 'real@example.com' }] } as never
    expect(collectReplyRecipients(src, 'sender', 'ken@example.com')).toEqual(['Real <real@example.com>'])
  })
  it('forward header includes Cc and all From senders', () => {
    const src = {
      ...(base as object),
      fromAll: [
        { name: 'A', email: 'a@example.com' },
        { name: 'B', email: 'b@example.com' }
      ]
    } as never
    const body = buildForwardBody(src)
    expect(body).toContain('副本')
    expect(body).toContain('cc@example.com')
    expect(body).toContain('a@example.com')
    expect(body).toContain('b@example.com')
  })
})
