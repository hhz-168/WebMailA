import { describe, expect, it } from 'vitest'
import {
  BULK_STRIP_DELAY_MS,
  bulkActionVerb,
  bulkButtonKey,
  bulkElapsedSeconds,
  bulkProgressText,
  shouldShowBulkStrip,
  type BulkProgress
} from './bulkProgress'

const at = (patch: Partial<BulkProgress>): BulkProgress => ({
  kind: 'trash',
  count: 12,
  startedAt: 1_000,
  ...patch
})

describe('bulkActionVerb', () => {
  it('names every bulk kind in Chinese', () => {
    expect(bulkActionVerb('trash')).toBe('刪除')
    expect(bulkActionVerb('delete')).toBe('永久刪除')
    expect(bulkActionVerb('archive')).toBe('封存')
    expect(bulkActionVerb('junk')).toBe('移至垃圾郵件')
    expect(bulkActionVerb('inbox')).toBe('還原至收件匣')
    expect(bulkActionVerb('move')).toBe('搬移')
    expect(bulkActionVerb('markAllRead')).toBe('全部標示為已讀')
    expect(bulkActionVerb('undo')).toBe('復原')
  })
})

describe('bulkProgressText', () => {
  it('counts messages in single mode and conversations in thread mode', () => {
    expect(bulkProgressText(at({}), 'single', 4_500)).toBe(
      '正在刪除 12 封郵件…已等待 3 秒，請勿重複操作'
    )
    expect(bulkProgressText(at({}), 'thread', 4_500)).toBe(
      '正在刪除 12 個對話…已等待 3 秒，請勿重複操作'
    )
  })

  it('names the move destination and the label', () => {
    expect(
      bulkProgressText(at({ kind: 'move', count: 3, detail: '專案/曜星' }), 'thread', 1_000)
    ).toBe('正在搬移 3 個對話至「專案/曜星」…已等待 0 秒，請勿重複操作')
    expect(
      bulkProgressText(at({ kind: 'addLabel', count: 2, detail: '工作' }), 'single', 2_000)
    ).toBe('正在為 2 封郵件加上標籤「工作」…已等待 1 秒，請勿重複操作')
    expect(
      bulkProgressText(at({ kind: 'removeLabel', count: 2, detail: '工作' }), 'thread', 2_000)
    ).toBe('正在移除 2 個對話的標籤「工作」…已等待 1 秒，請勿重複操作')
  })

  it('covers mark-all-read and undo without inventing a percentage', () => {
    const text = bulkProgressText(at({ kind: 'markAllRead', count: 100 }), 'thread', 61_000)
    expect(text).toBe('正在全部標示為已讀 100 個對話…已等待 60 秒，請勿重複操作')
    expect(text).not.toContain('%')
    expect(bulkProgressText(at({ kind: 'undo', count: 5 }), 'single', 1_999)).toContain(
      '正在復原 5 封郵件'
    )
  })
})

describe('bulkElapsedSeconds / shouldShowBulkStrip', () => {
  it('floors elapsed seconds and never goes negative', () => {
    expect(bulkElapsedSeconds(1_000, 1_999)).toBe(0)
    expect(bulkElapsedSeconds(1_000, 2_000)).toBe(1)
    expect(bulkElapsedSeconds(2_000, 1_000)).toBe(0)
  })

  it('delays the strip briefly to avoid flashing on fast operations', () => {
    expect(BULK_STRIP_DELAY_MS).toBeGreaterThanOrEqual(150)
    expect(BULK_STRIP_DELAY_MS).toBeLessThanOrEqual(300)
    expect(shouldShowBulkStrip(null, 10_000)).toBe(false)
    expect(shouldShowBulkStrip(at({}), 1_000 + BULK_STRIP_DELAY_MS - 1)).toBe(false)
    expect(shouldShowBulkStrip(at({}), 1_000 + BULK_STRIP_DELAY_MS)).toBe(true)
  })
})

describe('bulkButtonKey', () => {
  it('maps toggle pairs and label actions onto their shared toolbar button', () => {
    expect(bulkButtonKey('trash')).toBe('trash')
    expect(bulkButtonKey('delete')).toBe('delete')
    expect(bulkButtonKey('star')).toBe('star')
    expect(bulkButtonKey('unstar')).toBe('star')
    expect(bulkButtonKey('unimportant')).toBe('important')
    expect(bulkButtonKey('addLabel')).toBe('label')
    expect(bulkButtonKey('removeLabel')).toBe('label')
    expect(bulkButtonKey('move')).toBe('move')
    expect(bulkButtonKey('markAllRead')).toBe('markRead')
    expect(bulkButtonKey('undo')).toBeNull()
    expect(bulkButtonKey(null)).toBeNull()
  })
})
