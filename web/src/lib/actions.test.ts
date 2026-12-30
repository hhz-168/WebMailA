import { describe, expect, it } from 'vitest'
import {
  actionRemovesOpened,
  bulkOutcome,
  expandThreadEmailIds,
  labelState,
  moveRemovesOpened,
  unionRangeSelection,
  nextSelectionForRowClick,
  nextThreadCandidate,
  resolveActionTargets,
  rowClickIntent,
  selectionRange,
  singleSelection,
  targetCapabilities,
  threadQuickActions,
  toggleActionFor,
  toggleChecked,
  toggleFamilyOf,
  canQueueToggle,
  bulkConfirmMessage,
  isUndoableBulk,
  shouldConfirmBulk,
  undoGroups
} from './actions'
import type { ThreadSummary } from './types'

function thread(partial: Partial<ThreadSummary>): ThreadSummary {
  return {
    id: 't1',
    subject: '主旨',
    latestDate: '2026-12-24T00:00:00Z',
    latestEmailId: 'e1',
    latestFolder: 'inbox',
    from: { name: '寄件人', email: 'a@example.com' },
    to: [],
    participants: [],
    snippet: '',
    messageCount: 1,
    unreadCount: 0,
    starred: false,
    important: false,
    hasAttachments: false,
    labels: [],
    attachments: [],
    attachmentCount: 0,
    cover: null,
    category: 'primary',
    emailIds: ['e1'],
    draft: false,
    unread: false,
    ...partial
  }
}

describe('resolveActionTargets', () => {
  it('uses the opened thread when nothing is checked', () => {
    expect(resolveActionTargets([], 'opened')).toEqual({ mode: 'opened', ids: ['opened'] })
  })

  it('checkbox selection wins over the opened thread', () => {
    expect(resolveActionTargets(['a', 'b'], 'opened')).toEqual({
      mode: 'checked',
      ids: ['a', 'b']
    })
  })

  it('reports no target when nothing is checked or opened', () => {
    expect(resolveActionTargets([], null)).toEqual({ mode: 'none', ids: [] })
  })
})

describe('targetCapabilities', () => {
  it('allows archive/trash/junk for an inbox thread', () => {
    const caps = targetCapabilities([thread({ unread: true })])
    expect(caps.canArchive).toBe(true)
    expect(caps.canTrash).toBe(true)
    expect(caps.canJunk).toBe(true)
    expect(caps.canMarkRead).toBe(true)
    expect(caps.canMarkUnread).toBe(false)
    expect(caps.canDeletePermanently).toBe(false)
  })

  it('junk targets restore or permanently delete, never trash again', () => {
    const caps = targetCapabilities([thread({ latestFolder: 'junk' })])
    expect(caps.canRestoreToInbox).toBe(true)
    expect(caps.restoreLabel).toBe('不是垃圾郵件')
    expect(caps.canDeletePermanently).toBe(true)
    expect(caps.canTrash).toBe(false)
    expect(caps.canJunk).toBe(false)
    expect(caps.canArchive).toBe(false)
  })

  it('sent mail cannot be archived or reported as junk, with a reason', () => {
    const caps = targetCapabilities([thread({ latestFolder: 'sent' })])
    expect(caps.canArchive).toBe(false)
    expect(caps.archiveReason).toContain('已寄出')
    expect(caps.canJunk).toBe(false)
    expect(caps.canTrash).toBe(true)
  })

  it('mixed folders disable folder-specific moves', () => {
    const caps = targetCapabilities([
      thread({ id: 'a', latestFolder: 'inbox' }),
      thread({ id: 'b', latestFolder: 'trash' })
    ])
    expect(caps.canArchive).toBe(false)
    expect(caps.canRestoreToInbox).toBe(false)
    expect(caps.canDeletePermanently).toBe(false)
    expect(caps.canTrash).toBe(false)
  })

  it('drafts only delete permanently', () => {
    const caps = targetCapabilities([thread({ latestFolder: 'drafts', draft: true })])
    expect(caps.deleteLabel).toBe('刪除草稿')
    expect(caps.canStar).toBe(false)
    expect(caps.canLabel).toBe(false)
    expect(caps.canMarkRead).toBe(false)
  })
})

describe('labelState', () => {
  it('distinguishes all / some / none', () => {
    const targets = [thread({ id: 'a', labels: ['work'] }), thread({ id: 'b', labels: [] })]
    expect(labelState(targets, 'work')).toBe('some')
    expect(labelState([targets[0]], 'work')).toBe('all')
    expect(labelState(targets, 'travel')).toBe('none')
  })
})

describe('threadQuickActions', () => {
  it('derives actions from the thread folder, not the browsed folder', () => {
    expect(threadQuickActions('junk').deleteAction).toBe('delete')
    expect(threadQuickActions('junk').archiveAction).toBe('inbox')
    expect(threadQuickActions('sent').archiveAction).toBeNull()
    expect(threadQuickActions('sent').canJunk).toBe(false)
    expect(threadQuickActions('inbox').archiveAction).toBe('archive')
  })
})

describe('actionRemovesOpened / nextThreadCandidate', () => {
  const ctx = { folder: 'inbox', viewFilter: 'all', activeLabel: null }
  it('move actions advance the reader, toggles keep it', () => {
    expect(actionRemovesOpened('archive', ctx)).toBe(true)
    expect(actionRemovesOpened('delete', ctx)).toBe(true)
    expect(actionRemovesOpened('star', ctx)).toBe(false)
    expect(actionRemovesOpened('markRead', ctx)).toBe(false)
    expect(actionRemovesOpened('markRead', { ...ctx, viewFilter: 'unread' })).toBe(true)
    expect(actionRemovesOpened('unstar', { ...ctx, folder: 'starred' })).toBe(true)
  })

  it('picks the next non-target thread, then the previous one', () => {
    const list = [thread({ id: 'a' }), thread({ id: 'b' }), thread({ id: 'c' })]
    expect(nextThreadCandidate(list, 'b', ['b'])?.id).toBe('c')
    expect(nextThreadCandidate(list, 'c', ['c'])?.id).toBe('b')
    expect(nextThreadCandidate(list, 'b', ['a', 'b', 'c'])).toBeNull()
  })
})

describe('ctrl/shift multi-select helpers', () => {
  const a = thread({ id: 'a' })
  const b = thread({ id: 'b' })
  const c = thread({ id: 'c' })

  it('computes inclusive ranges in either direction', () => {
    expect(selectionRange(2, 5)).toEqual({ start: 2, end: 5 })
    expect(selectionRange(5, 2)).toEqual({ start: 2, end: 5 })
    expect(selectionRange(3, 3)).toEqual({ start: 3, end: 3 })
  })

  it('shift unions the range onto the base without duplicates', () => {
    expect(unionRangeSelection([a], [b, c]).map((t) => t.id)).toEqual(['a', 'b', 'c'])
    expect(unionRangeSelection([a, b], [b, c]).map((t) => t.id)).toEqual(['a', 'b', 'c'])
    expect(unionRangeSelection([], [b, c]).map((t) => t.id)).toEqual(['b', 'c'])
  })

  it('ctrl+click toggles a single thread', () => {
    expect(toggleChecked([a], b).map((t) => t.id)).toEqual(['a', 'b'])
    expect(toggleChecked([a, b], a).map((t) => t.id)).toEqual(['b'])
  })
})

describe('rowClickIntent', () => {
  const click = (mods: Partial<{ ctrlKey: boolean; metaKey: boolean; shiftKey: boolean }>) => ({
    ctrlKey: false,
    metaKey: false,
    shiftKey: false,
    ...mods
  })

  it('plain click is single, ctrl/cmd toggles, shift (with or without ctrl) ranges', () => {
    expect(rowClickIntent(click({}))).toBe('single')
    expect(rowClickIntent(click({ ctrlKey: true }))).toBe('toggle')
    expect(rowClickIntent(click({ metaKey: true }))).toBe('toggle')
    expect(rowClickIntent(click({ shiftKey: true }))).toBe('range')
    // Ctrl+Shift is identical to Shift: both union onto the base.
    expect(rowClickIntent(click({ ctrlKey: true, shiftKey: true }))).toBe('range')
    expect(rowClickIntent(click({ metaKey: true, shiftKey: true }))).toBe('range')
  })
})

describe('file-manager selection model', () => {
  const a = thread({ id: 'a' })
  const b = thread({ id: 'b' })
  const c = thread({ id: 'c' })
  const ids = (list: typeof a[]) => list.map((t) => t.id)

  it('plain click selects the row, so ctrl+click keeps the first row', () => {
    // Ken's scenario: click row 1 (no Ctrl), then Ctrl+click row 2.
    let selection = nextSelectionForRowClick([], a, 'single')!
    expect(ids(selection)).toEqual(['a'])
    selection = nextSelectionForRowClick(selection, b, 'toggle')!
    expect(ids(selection)).toEqual(['a', 'b'])
    expect(resolveActionTargets(ids(selection), 'a')).toEqual({
      mode: 'checked',
      ids: ['a', 'b']
    })
  })

  it('plain click on another row collapses back to single-select', () => {
    expect(ids(nextSelectionForRowClick([a, b], c, 'single')!)).toEqual(['c'])
    expect(ids(nextSelectionForRowClick([a, b], a, 'single')!)).toEqual(['a'])
  })

  it('ctrl+click removes a row; empty set falls back to the opened thread', () => {
    let selection = nextSelectionForRowClick([a, b], a, 'toggle')!
    expect(ids(selection)).toEqual(['b'])
    selection = nextSelectionForRowClick(selection, b, 'toggle')!
    expect(selection).toEqual([])
    // Reader stays open on 'a'; toolbar target falls back to it.
    expect(resolveActionTargets([], 'a')).toEqual({ mode: 'opened', ids: ['a'] })
  })

  it('shift range includes the anchor row set by the plain click', () => {
    const anchor = 0 // plain click on row a (index 0) sets base={a}, anchor=0
    const { start, end } = selectionRange(anchor, 2)
    const range = [a, b, c].slice(start, end + 1)
    expect(ids(unionRangeSelection(singleSelection(a), range))).toEqual(['a', 'b', 'c'])
    // The range intent needs async page loading, so the pure helper defers.
    expect(nextSelectionForRowClick([a], c, 'range')).toBeNull()
  })

  it('J/K single-select follow: selection becomes the row moved to', () => {
    expect(ids(singleSelection(b))).toEqual(['b'])
    // Even after a Ctrl-built multi-selection, J/K collapses to one row,
    // and a following Ctrl+click extends from there.
    let selection = singleSelection(b)
    selection = nextSelectionForRowClick(selection, c, 'toggle')!
    expect(ids(selection)).toEqual(['b', 'c'])
  })
})

describe('base selection + shift range model', () => {
  // Rows 1..5 (indices 0..4). Mirrors App.svelte state transitions:
  // single/toggle redefine base+anchor; shift unions base with the
  // anchor..row range and leaves base+anchor untouched.
  const rows = ['1', '2', '3', '4', '5'].map((id) => thread({ id }))
  const ids = (list: ThreadSummary[]) => list.map((t) => t.id)

  function makeModel() {
    let selection: ThreadSummary[] = []
    let base: ThreadSummary[] = []
    let anchor: number | null = null
    return {
      single(index: number) {
        selection = nextSelectionForRowClick(selection, rows[index], 'single')!
        base = selection
        anchor = index
      },
      ctrl(index: number) {
        selection = nextSelectionForRowClick(selection, rows[index], 'toggle')!
        base = selection
        anchor = index
      },
      shift(index: number) {
        const { start, end } = selectionRange(anchor ?? index, index)
        selection = unionRangeSelection(base, rows.slice(start, end + 1))
      },
      get selection() {
        return ids(selection)
      },
      get base() {
        return ids(base)
      }
    }
  }

  it('ctrl 1, ctrl 3, shift 5 keeps the first pick: {1,3,4,5}', () => {
    const m = makeModel()
    m.ctrl(0)
    m.ctrl(2)
    expect(m.selection).toEqual(['1', '3'])
    m.shift(4)
    expect(m.selection).toEqual(['1', '3', '4', '5'])
    expect(m.base).toEqual(['1', '3'])
  })

  it('single 1, ctrl 2, shift 4: {1,2,3,4}', () => {
    const m = makeModel()
    m.single(0)
    m.ctrl(1)
    m.shift(3)
    expect(m.selection).toEqual(['1', '2', '3', '4'])
  })

  it('shift 5 then shift 3 shrinks the range but retains the base', () => {
    const m = makeModel()
    m.ctrl(0)
    m.ctrl(2)
    m.shift(4)
    expect(m.selection).toEqual(['1', '3', '4', '5'])
    m.shift(2)
    expect(m.selection).toEqual(['1', '3'])
    // Growing again from the same base+anchor restores the range.
    m.shift(3)
    expect(m.selection).toEqual(['1', '3', '4'])
  })

  it('ctrl toggle after shift updates the base', () => {
    const m = makeModel()
    m.ctrl(0)
    m.ctrl(2)
    m.shift(4)
    expect(m.selection).toEqual(['1', '3', '4', '5'])
    // Ctrl+click row 4 removes it and the result becomes the new base,
    // with row 4 as the new anchor.
    m.ctrl(3)
    expect(m.selection).toEqual(['1', '3', '5'])
    expect(m.base).toEqual(['1', '3', '5'])
    // Shift+click row 5 now ranges anchor(4)..5 onto that base: row 4
    // comes back via the range, base rows are retained.
    m.shift(4)
    expect([...m.selection].sort()).toEqual(['1', '3', '4', '5'])
    // Ctrl+click adding a new row also lands in the base.
    m.ctrl(1)
    expect(m.base).toContain('2')
  })
})

describe('actionRemovesOpened view semantics', () => {
  const inbox = { folder: 'inbox', viewFilter: 'all', activeLabel: null }
  const label = { folder: 'all', viewFilter: 'all', activeLabel: 'work' }
  const starred = { folder: 'starred', viewFilter: 'all', activeLabel: null }
  const search = { folder: 'inbox', viewFilter: 'all', activeLabel: null, searchActive: true }
  const searchTrash = { folder: 'trash', viewFilter: 'all', activeLabel: null, searchActive: true }

  it('archive / move-to-inbox keep the reader in label, starred and search views', () => {
    for (const ctx of [label, starred, search]) {
      expect(actionRemovesOpened('archive', ctx)).toBe(false)
      expect(actionRemovesOpened('inbox', ctx)).toBe(false)
      // Trash/junk/delete still leave every cross-folder view.
      expect(actionRemovesOpened('trash', ctx)).toBe(true)
      expect(actionRemovesOpened('junk', ctx)).toBe(true)
      expect(actionRemovesOpened('delete', ctx)).toBe(true)
    }
  })

  it('specific-folder views advance when the destination differs', () => {
    expect(actionRemovesOpened('archive', inbox)).toBe(true)
    expect(actionRemovesOpened('inbox', { ...inbox, folder: 'archive' })).toBe(true)
    expect(actionRemovesOpened('inbox', searchTrash)).toBe(true)
    expect(actionRemovesOpened('archive', { ...inbox, folder: 'archive' })).toBe(false)
  })

  it('unstar only leaves a starred view that is not a search', () => {
    expect(actionRemovesOpened('unstar', starred)).toBe(true)
    expect(actionRemovesOpened('unstar', { ...starred, searchActive: true })).toBe(false)
    expect(actionRemovesOpened('unstar', { ...inbox, viewFilter: 'starred' })).toBe(true)
  })

  it('move-to-folder follows the same view rules', () => {
    expect(moveRemovesOpened('archive', label)).toBe(false)
    expect(moveRemovesOpened('imap:專案', search)).toBe(false)
    expect(moveRemovesOpened('trash', label)).toBe(true)
    expect(moveRemovesOpened('imap:專案', inbox)).toBe(true)
    expect(moveRemovesOpened('inbox', inbox)).toBe(false)
  })
})

describe('expandThreadEmailIds', () => {
  it('expands email ids from summaries, deduped', () => {
    const summaries = [
      thread({ id: 'a', emailIds: ['e1', 'e2'] }),
      thread({ id: 'b', emailIds: ['e2', 'e3'] })
    ]
    expect(expandThreadEmailIds(['a', 'b'], summaries)).toEqual({
      emailIds: ['e1', 'e2', 'e3'],
      unresolvedIds: []
    })
  })

  it('never sends a thread id as an email id', () => {
    const summaries = [thread({ id: 'a', emailIds: ['e1'] })]
    expect(expandThreadEmailIds(['a', 'gone'], summaries)).toEqual({
      emailIds: ['e1'],
      unresolvedIds: ['gone']
    })
    expect(expandThreadEmailIds(['empty'], [thread({ id: 'empty', emailIds: [] })])).toEqual({
      emailIds: [],
      unresolvedIds: ['empty']
    })
  })
})

describe('bulkOutcome', () => {
  it('strict actions must update every sent email', () => {
    expect(bulkOutcome('archive', 3, 3, 0, 0)).toBe('success')
    expect(bulkOutcome('archive', 3, 2, 0, 0)).toBe('partial')
    expect(bulkOutcome('archive', 3, 0, 0, 0)).toBe('failed')
    expect(bulkOutcome('move', 2, 0, 0, 0)).toBe('failed')
    expect(bulkOutcome('move', 2, 1, 0, 1)).toBe('partial')
  })

  it('delete counts permanently deleted mail as done', () => {
    expect(bulkOutcome('delete', 2, 2, 2, 0)).toBe('success')
    expect(bulkOutcome('delete', 2, 1, 0, 0)).toBe('partial')
  })

  it('idempotent toggles may skip mail already in the target state', () => {
    expect(bulkOutcome('trash', 3, 1, 0, 0)).toBe('success')
    expect(bulkOutcome('addLabel', 3, 1, 0, 0)).toBe('success')
    // Opened mail is auto-marked read, so batch mark-read over it plus
    // one unread message updates only 1 of 2 — still a full success.
    expect(bulkOutcome('markRead', 2, 1, 0, 0)).toBe('success')
    expect(bulkOutcome('star', 2, 1, 0, 0)).toBe('success')
    // Zero changes with no errors = everything already in target state.
    expect(bulkOutcome('removeLabel', 3, 0, 0, 0)).toBe('success')
    expect(bulkOutcome('markRead', 2, 0, 0, 0)).toBe('success')
    // Errors still win: unknown/foreign ids are reported by the backend.
    expect(bulkOutcome('addLabel', 3, 1, 0, 1)).toBe('partial')
    expect(bulkOutcome('markRead', 2, 0, 0, 1)).toBe('failed')
  })
})

describe('archive reason for self-sent threads', () => {
  it('explains the sent copy inside a multi-message thread', () => {
    const caps = targetCapabilities([thread({ latestFolder: 'sent', messageCount: 2 })])
    expect(caps.canArchive).toBe(false)
    expect(caps.archiveReason).toContain('已寄出的副本')
    expect(caps.archiveReason).toContain('寄給自己')
  })

  it('keeps the short reason for a single sent mail', () => {
    const caps = targetCapabilities([thread({ latestFolder: 'sent', messageCount: 1 })])
    expect(caps.archiveReason).toBe('已寄出的郵件不能封存')
  })
})

describe('toggle queue logic', () => {
  it('maps toggle actions to families and leaves moves alone', () => {
    expect(toggleFamilyOf('star')).toBe('star')
    expect(toggleFamilyOf('unstar')).toBe('star')
    expect(toggleFamilyOf('markRead')).toBe('read')
    expect(toggleFamilyOf('markUnread')).toBe('read')
    expect(toggleFamilyOf('important')).toBe('important')
    expect(toggleFamilyOf('archive')).toBeNull()
    expect(toggleFamilyOf('delete')).toBeNull()
    expect(toggleFamilyOf('addLabel')).toBeNull()
  })

  it('recomputes direction from current state so s-s toggles back', () => {
    const base = { starred: false, unread: true, important: false }
    expect(toggleActionFor('star', base)).toBe('star')
    expect(toggleActionFor('star', { ...base, starred: true })).toBe('unstar')
    expect(toggleActionFor('read', base)).toBe('markRead')
    expect(toggleActionFor('read', { ...base, unread: false })).toBe('markUnread')
    expect(toggleActionFor('important', base)).toBe('important')
    expect(toggleActionFor('important', { ...base, important: true })).toBe('unimportant')
  })

  it('caps the queue', () => {
    expect(canQueueToggle(0)).toBe(true)
    expect(canQueueToggle(3)).toBe(true)
    expect(canQueueToggle(4)).toBe(false)
  })
})

describe('bulk confirm threshold', () => {
  it('confirms archive/trash/junk only above the threshold', () => {
    expect(shouldConfirmBulk('archive', 20)).toBe(false)
    expect(shouldConfirmBulk('archive', 21)).toBe(true)
    expect(shouldConfirmBulk('trash', 100)).toBe(true)
    expect(shouldConfirmBulk('junk', 21)).toBe(true)
  })
  it('never confirms reversible flag actions', () => {
    expect(shouldConfirmBulk('markRead', 500)).toBe(false)
    expect(shouldConfirmBulk('star', 500)).toBe(false)
    expect(shouldConfirmBulk('inbox', 500)).toBe(false)
  })
  it('message names the count and destination', () => {
    expect(bulkConfirmMessage('trash', 42)).toContain('42')
    expect(bulkConfirmMessage('trash', 42)).toContain('移至「刪除的郵件」')
    expect(bulkConfirmMessage('trash', 42)).not.toContain('垃圾桶')
    expect(bulkConfirmMessage('archive', 21)).toContain('封存')
    expect(bulkConfirmMessage('trash', 42)).toContain('42 個對話')
    expect(bulkConfirmMessage('trash', 42, 'single')).toContain('42 封郵件')
    expect(bulkConfirmMessage('trash', 42, 'single')).not.toContain('對話')
  })
})

describe('undo groups', () => {
  it('only archive/trash/junk are undoable', () => {
    expect(isUndoableBulk('archive')).toBe(true)
    expect(isUndoableBulk('trash')).toBe(true)
    expect(isUndoableBulk('junk')).toBe(true)
    expect(isUndoableBulk('delete')).toBe(false)
    expect(isUndoableBulk('markRead')).toBe(false)
  })
  it('groups emails by origin folder', () => {
    const summaries = [
      thread({ id: 'a', latestFolder: 'inbox', emailIds: ['e1', 'e2'] }),
      thread({ id: 'b', latestFolder: 'imap:專案', emailIds: ['e3'] }),
      thread({ id: 'c', latestFolder: 'inbox', emailIds: ['e4'] })
    ]
    expect(undoGroups(['a', 'b', 'c'], summaries)).toEqual([
      { folder: 'inbox', emailIds: ['e1', 'e2', 'e4'] },
      { folder: 'imap:專案', emailIds: ['e3'] }
    ])
  })
  it('records the folder undo must act from', () => {
    const summaries = [thread({ id: 'a', latestFolder: 'inbox', emailIds: ['e1'] })]
    expect(undoGroups(['a'], summaries, 'trash')).toEqual([
      { folder: 'inbox', fromFolder: 'trash', emailIds: ['e1'] }
    ])
  })
  it('omits unknown threads so caller can refuse partial undo', () => {
    expect(undoGroups(['missing'], [])).toEqual([])
  })
})

describe('per-message folder capability + undo (emailFolders)', () => {
  it('thread spanning inbox+sent cannot archive as a whole', () => {
    const t = thread({ emailIds: ['e1', 'e2'], emailFolders: ['inbox', 'sent'], latestFolder: 'inbox' })
    const caps = targetCapabilities([t])
    expect(caps.folders.sort()).toEqual(['inbox', 'sent'])
    expect(caps.canArchive).toBe(false)
    expect(threadQuickActions(['inbox', 'sent']).archiveAction).toBeNull()
  })

  it('undoGroups restores each message to its own folder', () => {
    const t = thread({ emailIds: ['e1', 'e2', 'e3'], emailFolders: ['inbox', 'sent', 'inbox'] })
    expect(undoGroups(['t1'], [t])).toEqual([
      { folder: 'inbox', emailIds: ['e1', 'e3'] },
      { folder: 'sent', emailIds: ['e2'] }
    ])
  })
})
