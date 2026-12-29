/**
 * Wording for the in-flight bulk-operation indicator.
 *
 * The backend bulk/move APIs are single requests with no progress
 * reporting, so the UI must never invent a percentage: it shows what
 * is being done, to how many conversations/messages, and how long it
 * has been waiting, with an indeterminate bar. Pure functions so the
 * wording is unit-tested without mounting App.svelte.
 */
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

const VERBS: Record<BulkProgressKind, string> = {
  archive: '封存',
  trash: '刪除',
  delete: '永久刪除',
  junk: '移至垃圾郵件',
  inbox: '還原至收件匣',
  markRead: '標示為已讀',
  markUnread: '標示為未讀',
  star: '加上星號',
  unstar: '移除星號',
  important: '標示為重要',
  unimportant: '取消重要標記',
  addLabel: '加上標籤',
  removeLabel: '移除標籤',
  move: '搬移',
  markAllRead: '全部標示為已讀',
  undo: '復原',
  deleteLabel: '刪除標籤'
}

export function bulkActionVerb(kind: BulkProgressKind): string {
  return VERBS[kind]
}

function unit(mode: DisplayMode, n: number): string {
  return mode === 'single' ? `${n} 封郵件` : `${n} 個對話`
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
        ? `正在為 ${target}加上標籤「${progress.detail}」`
        : `正在移除 ${target}的標籤「${progress.detail}」`
  } else if (progress.kind === 'move' && progress.detail) {
    doing = `正在搬移 ${target}至「${progress.detail}」`
  } else if (progress.kind === 'deleteLabel' && progress.detail) {
    doing = `正在刪除標籤「${progress.detail}」（影響 ${target}）`
  } else {
    doing = `正在${bulkActionVerb(progress.kind)} ${target}`
  }
  return `${doing}…已等待 ${bulkElapsedSeconds(progress.startedAt, now)} 秒，請勿重複操作`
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
