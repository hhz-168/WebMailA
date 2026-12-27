import { describe, expect, it } from 'vitest'
import {
  DEDUPE_WINDOW_MS,
  NOTIFICATION_CAP,
  insertNotification,
  parseNotifications,
  unreadCount,
  type AppNotification
} from './notifications.svelte'

function item(partial: Partial<AppNotification>): AppNotification {
  return {
    id: partial.id ?? 'x',
    kind: 'mail',
    title: 't',
    createdAt: 1000,
    read: false,
    ...partial
  }
}

describe('parseNotifications', () => {
  it('round-trips a stored list', () => {
    const raw = JSON.stringify([item({ id: 'a', threadId: 'th1', folder: 'inbox' })])
    const parsed = parseNotifications(raw)
    expect(parsed).toHaveLength(1)
    expect(parsed[0].threadId).toBe('th1')
  })
  it('drops junk instead of throwing', () => {
    expect(parseNotifications(null)).toEqual([])
    expect(parseNotifications('not json')).toEqual([])
    expect(parseNotifications('{"a":1}')).toEqual([])
    expect(parseNotifications(JSON.stringify([{ id: 1 }, { kind: 'nope', id: 'b', title: 't' }]))).toEqual([])
  })
})

describe('insertNotification', () => {
  it('prepends newest first and caps the list', () => {
    let list: AppNotification[] = []
    for (let i = 0; i < NOTIFICATION_CAP + 5; i++) {
      list = insertNotification(list, item({ id: `n${i}`, createdAt: i }))!
    }
    expect(list).toHaveLength(NOTIFICATION_CAP)
    expect(list[0].id).toBe(`n${NOTIFICATION_CAP + 4}`)
  })
  it('dedupes an unread repeat', () => {
    const first = insertNotification([], item({ id: 'a', dedupeKey: 'sync-error' }))!
    expect(insertNotification(first, item({ id: 'b', dedupeKey: 'sync-error', createdAt: 2000 }))).toBeNull()
  })
  it('dedupes a recently-read repeat, allows it after the window', () => {
    const read = [item({ id: 'a', dedupeKey: 'k', read: true, createdAt: 0 })]
    expect(insertNotification(read, item({ id: 'b', dedupeKey: 'k', createdAt: DEDUPE_WINDOW_MS - 1 }))).toBeNull()
    expect(
      insertNotification(read, item({ id: 'b', dedupeKey: 'k', createdAt: DEDUPE_WINDOW_MS + 1 }))
    ).not.toBeNull()
  })
})

describe('unreadCount', () => {
  it('counts only unread', () => {
    expect(unreadCount([item({}), item({ read: true }), item({})])).toBe(2)
  })
})
