import { describe, expect, it } from 'vitest'
import {
  createMutationCoalescer,
  mutationKindFor,
  ownTabId,
  parseMutationNote,
  type MutationKind,
  type MutationNote
} from './crossTab'

describe('mutationKindFor', () => {
  it('classifies mutating endpoints', () => {
    expect(mutationKindFor('POST', '/api/emails/bulk')).toBe('bulk')
    expect(mutationKindFor('POST', '/api/emails/bulk-query')).toBe('bulk')
    expect(mutationKindFor('POST', '/api/emails/move-to-folder')).toBe('move')
    expect(mutationKindFor('POST', '/api/emails/send')).toBe('send')
    expect(mutationKindFor('POST', '/api/emails/draft')).toBe('draft')
    expect(mutationKindFor('POST', '/api/emails/e1/rsvp')).toBe('mail')
    expect(mutationKindFor('POST', '/api/emails/e1/forward-original')).toBe('send')
    expect(mutationKindFor('POST', '/api/labels')).toBe('label')
    expect(mutationKindFor('PUT', '/api/labels/l1')).toBe('label')
    expect(mutationKindFor('DELETE', '/api/labels/l1')).toBe('label')
    expect(mutationKindFor('POST', '/api/imap/folders/create')).toBe('folder')
    expect(mutationKindFor('POST', '/api/imap/folders/rename')).toBe('folder')
    expect(mutationKindFor('POST', '/api/imap/folders/delete')).toBe('folder')
    expect(mutationKindFor('PUT', '/api/settings')).toBe('settings')
    expect(mutationKindFor('POST', '/api/sync')).toBe('sync')
  })

  it('ignores reads and read-only POSTs', () => {
    expect(mutationKindFor('GET', '/api/threads')).toBeNull()
    expect(mutationKindFor(undefined, '/api/bootstrap')).toBeNull()
    // Folder discovery and connection test must not refresh other tabs.
    expect(mutationKindFor('POST', '/api/imap/folders')).toBeNull()
    expect(mutationKindFor('POST', '/api/settings/test')).toBeNull()
    expect(mutationKindFor('POST', '/api/uploads')).toBeNull()
  })
})

describe('parseMutationNote', () => {
  it('accepts well-formed notes and rejects junk', () => {
    const note = { id: 'a', sender: 'b', kind: 'bulk', at: 1 }
    expect(parseMutationNote(note)).toEqual(note)
    expect(parseMutationNote(null)).toBeNull()
    expect(parseMutationNote('bulk')).toBeNull()
    expect(parseMutationNote({ id: 'a' })).toBeNull()
  })
})

describe('createMutationCoalescer', () => {
  function harness() {
    const flushed: MutationKind[][] = []
    let timerFn: (() => void) | null = null
    const coalescer = createMutationCoalescer(
      300,
      (kinds) => flushed.push(kinds),
      {
        setTimeout: (fn) => {
          timerFn = fn
          return 1
        },
        clearTimeout: () => {
          timerFn = null
        }
      }
    )
    const fire = () => {
      const fn = timerFn
      timerFn = null
      fn?.()
    }
    return { coalescer, flushed, fire, pending: () => timerFn !== null }
  }

  const note = (id: string, kind: MutationKind, sender = 'other-tab'): MutationNote => ({
    id,
    sender,
    kind,
    at: 0
  })

  it('coalesces a burst into one flush with unique kinds', () => {
    const { coalescer, flushed, fire } = harness()
    coalescer.push(note('1', 'bulk'))
    coalescer.push(note('2', 'bulk'))
    coalescer.push(note('3', 'folder'))
    expect(flushed).toEqual([])
    fire()
    expect(flushed).toEqual([['bulk', 'folder']])
  })

  it('dedupes the same note arriving via both transports', () => {
    const { coalescer, flushed, fire } = harness()
    coalescer.push(note('same', 'bulk'))
    fire()
    coalescer.push(note('same', 'bulk'))
    fire()
    expect(flushed).toEqual([['bulk']])
  })

  it('ignores notes from this tab', () => {
    const { coalescer, flushed, fire, pending } = harness()
    coalescer.push(note('mine', 'bulk', ownTabId()))
    expect(pending()).toBe(false)
    fire()
    expect(flushed).toEqual([])
  })

  it('dispose cancels a pending flush', () => {
    const { coalescer, flushed, fire } = harness()
    coalescer.push(note('1', 'settings'))
    coalescer.dispose()
    fire()
    expect(flushed).toEqual([])
  })
})
