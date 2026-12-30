/**
 * Wording for the in-flight bulk-operation indicator.
 *
 * The backend bulk/move APIs are single requests with no progress
 * reporting, so the UI must never invent a percentage: it shows what
 * is being done, to how many conversations/messages, and how long it
 * has been waiting, with an indeterminate bar. Pure functions so the
 * wording is unit-tested without mounting App.svelte.
 */
import { currentLocale, t } from './i18n.svelte'
import type { BulkAction, DisplayMode } from './types'

export type BulkProgressKind =
  | BulkAction
  | 'move'
  | 'markAllRead'
  | 'undo'
  | 'deleteLabel'

export interface BulkProgress {
  kind: BulkProgressKind
  /** Conversations (thread mode) or messages (single mode) targeted. */
  count: number
  /** Epoch ms when the API call started (after any confirm dialog). */
  startedAt: number
  /** Move destination folder name, or label name for label actions. */
  detail?: string
}

/**
 * The status strip waits this long before appearing so a fast
 * operation does not flash a banner and shove the list down; the
 * toolbar button spinner is immediate, so even sub-delay operations
 * still show feedback.
 */
export const BULK_STRIP_DELAY_MS = 200

export function bulkActionVerb(kind: BulkProgressKind): string {
  switch (kind) {
    case 'archive':
      return t('封存')
    case 'trash':
      return t('刪除')
    case 'delete':
      return t('永久刪除')
    case 'junk':
      return t('移至垃圾郵件')
    case 'inbox':
      return t('還原至收件匣')
    case 'markRead':
      return t('標示為已讀')
    case 'markUnread':
      return t('標示為未讀')
    case 'star':
      return t('加上星號')
    case 'unstar':
      return t('移除星號')
    case 'important':
      return t('標示為重要')
    case 'unimportant':
      return t('取消重要標記')
    case 'addLabel':
      return t('加上標籤')
    case 'removeLabel':
      return t('移除標籤')
    case 'move':
      return t('搬移')
    case 'markAllRead':
      return t('全部標示為已讀')
    case 'undo':
      return t('復原')
    case 'deleteLabel':
      return t('刪除標籤')
  }
}

/** English gerund for the progress sentence ("Archiving 3 …"). */
function bulkActionGerund(kind: BulkProgressKind): string {
  switch (kind) {
    case 'archive':
      return t('封存（進行式）')
    case 'trash':
      return t('刪除（進行式）')
    case 'delete':
      return t('永久刪除（進行式）')
    case 'junk':
      return t('移至垃圾郵件（進行式）')
    case 'inbox':
      return t('還原至收件匣（進行式）')
    case 'markRead':
      return t('標示為已讀（進行式）')
    case 'markUnread':
      return t('標示為未讀（進行式）')
    case 'star':
      return t('加上星號（進行式）')
    case 'unstar':
      return t('移除星號（進行式）')
    case 'important':
      return t('標示為重要（進行式）')
    case 'unimportant':
      return t('取消重要標記（進行式）')
    case 'addLabel':
      return t('加上標籤（進行式）')
    case 'removeLabel':
      return t('移除標籤（進行式）')
    case 'move':
      return t('搬移（進行式）')
    case 'markAllRead':
      return t('全部標示為已讀（進行式）')
    case 'undo':
      return t('復原（進行式）')
    case 'deleteLabel':
      return t('刪除標籤（進行式）')
  }
}

function unit(mode: DisplayMode, n: number): string {
  if (mode === 'single') return n === 1 ? t('1 封郵件') : t('{n} 封郵件', { n })
  return n === 1 ? t('1 個對話') : t('{n} 個對話', { n })
}

/** Whole seconds waited, never negative (clock skew / same tick). */
export function bulkElapsedSeconds(startedAt: number, now: number): number {
  return Math.max(0, Math.floor((now - startedAt) / 1000))
}

export function shouldShowBulkStrip(
  progress: BulkProgress | null,
  now: number,
  delayMs: number = BULK_STRIP_DELAY_MS
): boolean {
  return progress !== null && now - progress.startedAt >= delayMs
}

/**
 * e.g. 「正在刪除 12 封郵件…已等待 3 秒，請勿重複操作」.
 * Label/move variants name their target so a slow move to a folder
 * does not read as a generic operation.
 */
export function bulkProgressText(
  progress: BulkProgress,
  mode: DisplayMode,
  now: number
): string {
  const count = Math.max(0, progress.count)
  const target = unit(mode, count)
  let doing: string
  if ((progress.kind === 'addLabel' || progress.kind === 'removeLabel') && progress.detail) {
    doing =
      progress.kind === 'addLabel'
        ? t('正在為 {target}加上標籤「{detail}」', { target, detail: progress.detail })
        : t('正在移除 {target}的標籤「{detail}」', { target, detail: progress.detail })
  } else if (progress.kind === 'move' && progress.detail) {
    doing = t('正在搬移 {target}至「{detail}」', { target, detail: progress.detail })
  } else if (progress.kind === 'deleteLabel' && progress.detail) {
    doing = t('正在刪除標籤「{detail}」（影響 {target}）', { detail: progress.detail, target })
  } else if (currentLocale() === 'en') {
    doing = t('正在{verb} {target}', { verb: bulkActionGerund(progress.kind), target })
  } else {
    doing = t('正在{verb} {target}', { verb: bulkActionVerb(progress.kind), target })
  }
  return t('{doing}…已等待 {seconds} 秒，請勿重複操作', {
    doing,
    seconds: bulkElapsedSeconds(progress.startedAt, now)
  })
}

/**
 * Which toolbar button spins for an in-flight kind. Toggle pairs
 * share one button (star/unstar, important/unimportant, add/remove
 * label); mark-all-read has no dedicated toolbar button, so it
 * lights the 已讀 button it is the bulk form of. Undo is launched
 * from a toast, not the toolbar, so nothing spins there — the
 * status strip still shows.
 */
export function bulkButtonKey(kind: BulkProgressKind | null | undefined): string | null {
  switch (kind) {
    case 'star':
    case 'unstar':
      return 'star'
    case 'important':
    case 'unimportant':
      return 'important'
    case 'addLabel':
    case 'removeLabel':
    case 'deleteLabel':
      return 'label'
    case 'markAllRead':
      return 'markRead'
    case 'undo':
    case null:
    case undefined:
      return null
    default:
      return kind
  }
}
