import { describe, expect, it } from 'vitest'
import { collapsedAttachments, inlineAttachmentIds, visibleAttachments } from './attachments'
import type { Attachment } from './types'

const att = (id: string, extra: Partial<Attachment> = {}): Attachment => ({
  id,
  name: `${id}.png`,
  mime: 'image/png',
  size: 10,
  kind: 'image',
  office: false,
  ...extra
})

describe('inlineAttachmentIds', () => {
  it('hides cid: images referenced from the HTML body', () => {
    const atts = [att('a1', { contentId: 'logo@x' }), att('a2', { name: 'report.pdf', kind: 'pdf' })]
    const hidden = inlineAttachmentIds(atts, '<img src="cid:logo@x">', '')
    expect([...hidden]).toEqual(['a1'])
    expect(visibleAttachments(atts, '<img src="cid:LOGO@X">', '').map((a) => a.id)).toEqual(['a2'])
  })

  it('does not hide a Content-ID part the body never references', () => {
    const atts = [att('a1', { contentId: 'unused@x' })]
    expect(inlineAttachmentIds(atts, '<p>hi</p>', 'hi').size).toBe(0)
  })

  it('matches cid:<attachment-id> Markdown rewrites and attachment URLs', () => {
    const atts = [att('att-1'), att('att-2')]
    expect([...inlineAttachmentIds(atts, '', '![x](cid:att-1)')]).toEqual(['att-1'])
    expect(
      [...inlineAttachmentIds(atts, '<img src="/api/emails/m1/attachments/att-2">', '')]
    ).toEqual(['att-2'])
  })

  it('matches bare-filename img src but not a mere mention', () => {
    const atts = [att('a1', { name: 'logo.png' })]
    expect(inlineAttachmentIds(atts, '<img src="logo.png">', '').has('a1')).toBe(true)
    expect(inlineAttachmentIds(atts, '<p>see logo.png attached</p>', '').has('a1')).toBe(false)
  })

  it('duplicate Content-IDs: only the first (the one rendered) is hidden', () => {
    const atts = [att('a1', { contentId: 'dup@x' }), att('a2', { contentId: 'dup@x' })]
    expect([...inlineAttachmentIds(atts, '<img src="cid:dup@x">', '')]).toEqual(['a1'])
  })
})

describe('collapsedAttachments', () => {
  it('caps at 8 until expanded', () => {
    const items = Array.from({ length: 12 }, (_, i) => i)
    expect(collapsedAttachments(items, false)).toHaveLength(8)
    expect(collapsedAttachments(items, true)).toHaveLength(12)
    expect(collapsedAttachments([1, 2], false)).toEqual([1, 2])
  })
})
