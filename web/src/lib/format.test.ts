import { describe, expect, it } from 'vitest'
import {
  buildForwardBody,
  buildReplyBody,
  forwardSubject,
  highlightParts,
  isEditableOffice,
  previewText,
  replySubject
} from './format'

describe('markdown mail formatting helpers', () => {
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
