import { currentLocale, t } from './i18n.svelte'
import type { BulkAction, DisplayMode, ThreadSummary } from './types'

export type TargetMode = 'checked' | 'opened' | 'none'

export interface ActionTargets {
  mode: TargetMode
  ids: string[]
}

/**
 * One selection model for every entry point (toolbar, keyboard), modelled
 * on desktop file managers: there is a single selection set, and a plain
 * click puts the clicked row into it (so Ctrl+clicking a second row keeps
 * the first). On top of the set sits a "base" selection plus an anchor:
 * plain click / Ctrl+click / checkbox / J/K / select-all redefine the
 * base, while Shift+click only unions the anchor..row range onto the base
 * (base and anchor unchanged), so rows picked earlier with Ctrl are never
 * dropped by a later Shift range, and repeated Shift+clicks re-size the
 * range against the same base. The selection set is the action target;
 * when it is empty (Esc, or Ctrl+click removed the last row) the
 * currently opened thread is the fallback target; otherwise there is no
 * target and actions must explain why they are disabled instead of
 * silently doing nothing.
 */
export function resolveActionTargets(
  checkedIds: string[],
  openedThreadId: string | null
): ActionTargets {
  if (checkedIds.length > 0) return { mode: 'checked', ids: [...checkedIds] }
  if (openedThreadId) return { mode: 'opened', ids: [openedThreadId] }
  return { mode: 'none', ids: [] }
}

export interface TargetCapabilities {
  count: number
  folders: string[]
  /** Every target is in trash/junk/archive, so "move back to inbox" applies. */
  canRestoreToInbox: boolean
  restoreLabel: string
  canArchive: boolean
  archiveReason: string
  canJunk: boolean
  junkReason: string
  canTrash: boolean
  /** Every target is in trash/junk/drafts, so delete is permanent. */
  canDeletePermanently: boolean
  deleteLabel: string
  canMarkRead: boolean
  canMarkUnread: boolean
  canStar: boolean
  allStarred: boolean
  canImportant: boolean
  allImportant: boolean
  canLabel: boolean
  labelReason: string
}

const RESTORABLE = new Set(['trash', 'junk', 'archive'])
const PERMANENT_DELETE = new Set(['trash', 'junk', 'drafts'])
const NO_ARCHIVE = new Set(['archive', 'trash', 'junk', 'drafts', 'sent'])
const NO_JUNK = new Set(['junk', 'trash', 'drafts', 'sent'])
const NO_LABEL = new Set(['trash', 'junk', 'drafts'])

function folderReason(
  folders: string[],
  verbSource: string,
  targets: ThreadSummary[] = [],
  displayMode: DisplayMode = 'thread'
): string {
  // English needs the passive form ("cannot be archived"); the
  // context-suffixed keys carry it without changing the zh wording.
  const verb =
    currentLocale() === 'en'
      ? verbSource === '封存'
        ? t('封存（被動式）')
        : verbSource === '回報為垃圾郵件'
          ? t('回報為垃圾郵件（被動式）')
          : t('加上標籤（被動式）')
      : t(verbSource)
  if (folders.length === 1) {
    switch (folders[0]) {
      case 'sent':
        // A thread whose latest message is the sent copy — typically
        // mail you sent to yourself, which lives in both the inbox
        // and Sent — reads as "inbox mail that refuses to archive"
        // unless the reason names the sent copy inside the thread.
        return targets.some((item) => item.messageCount > 1)
          ? t(
              '這個對話包含已寄出的副本（寄給自己的信會同時有收件匣與已寄出兩份），最新一封在「已寄出」，所以不能{verb}；可改用刪除或搬移到其他資料夾',
              { verb }
            )
          : t('已寄出的郵件不能{verb}', { verb })
      case 'drafts':
        return t('草稿不能{verb}，請先寄出或刪除草稿', { verb })
      case 'trash':
        return t('「刪除的郵件」裡的郵件不能{verb}，請先還原', { verb })
      case 'junk':
        return t('垃圾郵件不能{verb}，請先標示為不是垃圾郵件', { verb })
      case 'archive':
        return t('已封存的郵件不能再{verb}', { verb })
      default:
        return displayMode === 'single'
          ? t('目前的郵件不能{verb}', { verb })
          : t('目前的對話不能{verb}', { verb })
    }
  }
  return displayMode === 'single'
    ? t('選取的郵件來自不同資料夾，不能一起{verb}；請分開處理', { verb })
    : t('選取的對話來自不同資料夾，不能一起{verb}；請分開處理', { verb })
}

export function targetCapabilities(
  targets: ThreadSummary[],
  displayMode: DisplayMode = 'thread'
): TargetCapabilities {
  // Capability is decided by every targeted message's real folder
  // (emailFolders, parallel to emailIds), not just each thread's
  // latest message: a thread spanning inbox+sent must not offer
  // archive for its sent copy.
  const folders = [
    ...new Set(
      targets.flatMap((t) =>
        t.emailFolders && t.emailFolders.length === t.emailIds.length && t.emailFolders.length > 0
          ? t.emailFolders
          : [t.latestFolder || 'inbox']
      )
    )
  ]
  const every = (set: Set<string>) => targets.length > 0 && folders.every((f) => set.has(f))
  const none = (set: Set<string>) => targets.length > 0 && folders.every((f) => !set.has(f))
  const canRestoreToInbox = every(RESTORABLE)
  const canDeletePermanently = every(PERMANENT_DELETE)
  const allDrafts = folders.length === 1 && folders[0] === 'drafts'

  return {
    count: targets.length,
    folders,
    canRestoreToInbox,
    restoreLabel:
      folders.length === 1 && folders[0] === 'junk'
        ? t('不是垃圾郵件')
        : folders.length === 1 && folders[0] === 'trash'
          ? t('還原')
          : t('移回收件匣'),
    canArchive: none(NO_ARCHIVE),
    archiveReason: folderReason(folders, '封存', targets, displayMode),
    canJunk: none(NO_JUNK),
    junkReason: folderReason(folders, '回報為垃圾郵件', targets, displayMode),
    canTrash: targets.length > 0 && folders.every((f) => !PERMANENT_DELETE.has(f)),
    canDeletePermanently,
    deleteLabel: allDrafts ? t('刪除草稿') : t('永久刪除'),
    canMarkRead: !allDrafts && targets.some((t) => t.unread),
    canMarkUnread: !allDrafts && targets.some((t) => !t.unread),
    canStar: targets.length > 0 && !allDrafts,
    allStarred: targets.length > 0 && targets.every((t) => t.starred),
    canImportant: targets.length > 0 && !allDrafts,
    allImportant: targets.length > 0 && targets.every((t) => t.important),
    canLabel: none(NO_LABEL),
    labelReason: folderReason(folders, '加上標籤', targets, displayMode)
  }
}

export type LabelState = 'all' | 'some' | 'none'

export function labelState(targets: ThreadSummary[], labelId: string): LabelState {
  if (targets.length === 0) return 'none'
  const hits = targets.filter((t) => t.labels.includes(labelId)).length
  if (hits === 0) return 'none'
  return hits === targets.length ? 'all' : 'some'
}

/** Quick actions for one thread, derived from where the thread actually
 *  lives — not from the folder currently being browsed (search / label /
 *  starred views mix folders). */
export interface ThreadQuickActions {
  archiveAction: 'archive' | 'inbox' | null
  archiveLabel: string
  deleteAction: 'trash' | 'delete'
  deleteLabel: string
  canJunk: boolean
  canMarkReadToggle: boolean
  canStar: boolean
}

export function threadQuickActions(
  folders: string | string[]
): ThreadQuickActions {
  // Actual folder set of every targeted message (emailFolders), so
  // Reader / list quick actions / context menu agree with the bulk
  // toolbar's targetCapabilities. A single string keeps old callers.
  const set = [...new Set((Array.isArray(folders) ? folders : [folders]).map((f) => f || 'inbox'))]
  const folder = set.length === 1 ? set[0] : ''
  const every = (s: Set<string>) => set.length > 0 && set.every((f) => s.has(f))
  const none = (s: Set<string>) => set.length > 0 && set.every((f) => !s.has(f))
  const restorable = every(RESTORABLE)
  return {
    archiveAction: restorable ? 'inbox' : none(NO_ARCHIVE) ? 'archive' : null,
    archiveLabel: restorable
      ? folder === 'junk'
        ? t('不是垃圾郵件，移至收件匣')
        : folder === 'trash'
          ? t('還原至收件匣')
          : t('移回收件匣')
      : t('封存'),
    deleteAction: every(PERMANENT_DELETE) ? 'delete' : 'trash',
    deleteLabel:
      folder === 'drafts' ? t('刪除草稿') : every(PERMANENT_DELETE) ? t('永久刪除') : t('刪除'),
    canJunk: none(NO_JUNK),
    canMarkReadToggle: folder !== 'drafts',
    canStar: folder !== 'drafts'
  }
}

/** Folders of a summary's targeted messages (emailFolders if present). */
export function summaryFolders(t: ThreadSummary): string[] {
  return t.emailFolders && t.emailFolders.length === t.emailIds.length && t.emailFolders.length > 0
    ? t.emailFolders
    : [t.latestFolder || 'inbox']
}

const MOVE_DESTINATIONS: Partial<Record<BulkAction, string>> = {
  archive: 'archive',
  trash: 'trash',
  junk: 'junk',
  inbox: 'inbox'
}

export interface ViewContext {
  folder: string
  viewFilter: string
  activeLabel: string | null
  label?: string
  /** A search is active: it spans every folder except scoped trash/junk. */
  searchActive?: boolean
}

/**
 * The folder filter the list is actually querying. Label views query
 * `all`, and a search spans all folders (only explicit trash/junk views
 * stay scoped) — mirroring `currentParams` in App.svelte and the
 * backend's `folder_matches` (`all`/`starred` exclude only trash/junk).
 */
export function effectiveViewFolder(context: ViewContext): string {
  if (context.activeLabel) return 'all'
  if (context.searchActive && context.folder !== 'trash' && context.folder !== 'junk')
    return 'all'
  return context.folder
}

/** Would mail moved to `destination` (a local folder id) leave this view? */
export function destinationLeavesView(
  destination: string | null,
  context: ViewContext
): boolean {
  const view = effectiveViewFolder(context)
  if (view === 'all' || view === 'starred') {
    // Cross-folder views only exclude trash/junk: archiving or restoring
    // to the inbox keeps the thread listed, so the reader must not jump.
    return destination === 'trash' || destination === 'junk'
  }
  return destination !== view
}

/**
 * After an action removes the opened thread from the current view, the
 * reader should advance to a neighbour instead of showing stale content
 * or collapsing without explanation. Move actions only count when the
 * destination actually leaves the current view (archive / move-to-inbox
 * inside a label, starred or search view keeps the thread listed).
 */
export function actionRemovesOpened(action: BulkAction, context: ViewContext): boolean {
  if (action === 'delete') return true
  const destination = MOVE_DESTINATIONS[action]
  if (destination) return destinationLeavesView(destination, context)
  if (
    action === 'unstar' &&
    (effectiveViewFolder(context) === 'starred' || context.viewFilter === 'starred')
  )
    return true
  if (action === 'markRead' && context.viewFilter === 'unread') return true
  if (action === 'removeLabel' && context.activeLabel && context.label === context.activeLabel)
    return true
  return false
}

/** Move-to-folder variant of {@link actionRemovesOpened}. */
export function moveRemovesOpened(
  targetLocalId: string | null,
  context: ViewContext
): boolean {
  return destinationLeavesView(targetLocalId, context)
}

/**
 * Expand thread ids to the email ids a bulk call must send, using the
 * summaries the caller already holds. A thread id is never sent as an
 * email id: threads with no known summary (or no email ids) come back
 * as unresolved so the caller can stop instead of faking success.
 */
export function expandThreadEmailIds(
  threadIds: string[],
  summaries: ThreadSummary[]
): { emailIds: string[]; unresolvedIds: string[] } {
  const byId = new Map<string, ThreadSummary>()
  for (const summary of summaries) {
    if (!byId.has(summary.id)) byId.set(summary.id, summary)
  }
  const emailIds = new Set<string>()
  const unresolvedIds: string[] = []
  for (const id of threadIds) {
    const summary = byId.get(id)
    if (!summary || summary.emailIds.length === 0) {
      unresolvedIds.push(id)
      continue
    }
    summary.emailIds.forEach((emailId) => emailIds.add(emailId))
  }
  return { emailIds: [...emailIds], unresolvedIds }
}

export type BulkOutcome = 'success' | 'partial' | 'failed'

/**
 * Classify a bulk/move result against what was sent. Most actions count
 * every email they touch, so `updated + deleted` must reach the number
 * of email ids sent; anything less (or any server error) is not a full
 * success. Idempotent toggles (read/star/important/label, trash)
 * legitimately skip emails already in the target state — the backend
 * counts only actual changes — so for those any count with no errors
 * is a success, including zero (everything was already in the target
 * state; unknown/foreign ids surface as errors instead). Without
 * this, opening a message (auto mark-read) then batch-marking it read
 * with another message reported a false "1/2 partial".
 */
export function bulkOutcome(
  action: BulkAction | 'move',
  expected: number,
  updated: number,
  deletedCount: number,
  errorCount: number
): BulkOutcome {
  const done = updated // backend counts deleted within updated; deletedCount kept for call-site clarity
  void deletedCount
  if (errorCount > 0) return done > 0 ? 'partial' : 'failed'
  const idempotent =
    action === 'trash' ||
    action === 'markRead' ||
    action === 'markUnread' ||
    action === 'star' ||
    action === 'unstar' ||
    action === 'important' ||
    action === 'unimportant' ||
    action === 'addLabel' ||
    action === 'removeLabel'
  if (idempotent) return 'success'
  if (done <= 0) return 'failed'
  if (done < expected) return 'partial'
  return 'success'
}

/** Next loaded thread after the opened one (then previous), skipping targets. */
export function nextThreadCandidate(
  threads: Array<ThreadSummary | null>,
  openedThreadId: string | null,
  targetIds: string[]
): ThreadSummary | null {
  if (!openedThreadId) return null
  const targets = new Set(targetIds)
  const idx = threads.findIndex((t) => t?.id === openedThreadId)
  if (idx === -1) {
    return threads.find((t): t is ThreadSummary => t !== null && !targets.has(t.id)) ?? null
  }
  for (let i = idx + 1; i < threads.length; i++) {
    const t = threads[i]
    if (t && !targets.has(t.id)) return t
  }
  for (let i = idx - 1; i >= 0; i--) {
    const t = threads[i]
    if (t && !targets.has(t.id)) return t
  }
  return null
}

/** Inclusive index range between a selection anchor and a clicked row. */
export function selectionRange(anchor: number, index: number): { start: number; end: number } {
  return { start: Math.min(anchor, index), end: Math.max(anchor, index) }
}

/**
 * Shift+click selection: base ∪ range(anchor, clicked row). The base
 * (everything picked before the Shift, e.g. via Ctrl+click) is always
 * retained — a range never replaces it — and because the caller keeps
 * base and anchor unchanged, a second Shift+click re-computes the range
 * against the same base, growing or shrinking it. Only loaded summaries
 * can be selected, so callers pass the loaded slice of the range.
 * Overlapping rows take the range's (fresher) summary.
 */
export function unionRangeSelection(
  base: ThreadSummary[],
  range: ThreadSummary[]
): ThreadSummary[] {
  const rangeById = new Map(range.map((t) => [t.id, t]))
  const seen = new Set(base.map((t) => t.id))
  return [
    ...base.map((t) => rangeById.get(t.id) ?? t),
    ...range.filter((t) => !seen.has(t.id))
  ]
}

/** Toggle one thread in the selection set (Ctrl/Cmd+click, checkbox). */
export function toggleChecked(current: ThreadSummary[], thread: ThreadSummary): ThreadSummary[] {
  return current.some((t) => t.id === thread.id)
    ? current.filter((t) => t.id !== thread.id)
    : [...current, thread]
}

export type RowClickIntent = 'single' | 'toggle' | 'range'

/**
 * What a click on a list row/card means (desktop file-manager model):
 * - plain click: single-select — the selection set becomes just this row
 *   (its checkbox ticks too) and the thread opens. Because the clicked
 *   row is IN the set, a following Ctrl+click adds to it instead of
 *   losing it; clicking any row while many are selected collapses back
 *   to that one row;
 * - Ctrl/Cmd+click: toggle this row in the selection set, do not open
 *   (removing the opened row leaves the reader open; selection and
 *   opened thread may diverge, toolbar follows the selection). The
 *   toggled set becomes the new base and this row the new anchor;
 * - Shift+click (Ctrl/Cmd+Shift+click is identical): selection becomes
 *   base ∪ anchor..row range — earlier picks are retained, base and
 *   anchor stay put so the range can be re-sized by Shift+clicking again.
 * Clicks on the row's own controls (checkbox, star, quick actions, label
 * chip remove) stop propagation before reaching this.
 */
export function rowClickIntent(event: {
  ctrlKey: boolean
  metaKey: boolean
  shiftKey: boolean
}): RowClickIntent {
  if (event.shiftKey) return 'range'
  if (event.ctrlKey || event.metaKey) return 'toggle'
  return 'single'
}

/** Selection set after a plain click or J/K move: just this thread. */
export function singleSelection(thread: ThreadSummary): ThreadSummary[] {
  return [thread]
}

/**
 * Selection set after a row click, for the intents that need no async
 * page loading. The range intent returns null: the caller loads any
 * missing pages in the range first, then unions via unionRangeSelection.
 * Single/toggle results also become the new base selection.
 */
export function nextSelectionForRowClick(
  current: ThreadSummary[],
  thread: ThreadSummary,
  intent: RowClickIntent
): ThreadSummary[] | null {
  switch (intent) {
    case 'single':
      return singleSelection(thread)
    case 'toggle':
      return toggleChecked(current, thread)
    case 'range':
      return null
  }
}

/**
 * Toggle-style bulk actions (star / read / important). Rapid repeat
 * presses (s s, u u) used to be dropped by the busy guard while the
 * first press still consumed the selection, so the second toggle
 * silently never happened. These now queue: each queued press is
 * replayed after the in-flight operation, recomputing its direction
 * from the freshest summary — queueing the literal first action
 * ('star') twice would star twice instead of toggling back.
 */
export type ToggleFamily = 'star' | 'read' | 'important'

export function toggleFamilyOf(action: BulkAction): ToggleFamily | null {
  switch (action) {
    case 'star':
    case 'unstar':
      return 'star'
    case 'markRead':
    case 'markUnread':
      return 'read'
    case 'important':
    case 'unimportant':
      return 'important'
    default:
      return null
  }
}

/** Direction a toggle press should take given the current state. */
export function toggleActionFor(
  family: ToggleFamily,
  state: { starred: boolean; unread: boolean; important: boolean }
): BulkAction {
  switch (family) {
    case 'star':
      return state.starred ? 'unstar' : 'star'
    case 'read':
      return state.unread ? 'markRead' : 'markUnread'
    case 'important':
      return state.important ? 'unimportant' : 'important'
  }
}

/** Cap on queued toggle presses; beyond this, extra presses are noise. */
export const MAX_QUEUED_TOGGLES = 4

export function canQueueToggle(queueLength: number): boolean {
  return queueLength < MAX_QUEUED_TOGGLES
}

/**
 * Large destructive-ish batches (select-all then archive/trash/junk)
 * ask first: one stray click on a whole loaded page must not move
 * dozens of conversations before the user notices. Permanent delete
 * always confirms regardless of count (handled at the call site).
 */
export const BULK_CONFIRM_THRESHOLD = 20

export function shouldConfirmBulk(action: BulkAction, count: number): boolean {
  return (
    count > BULK_CONFIRM_THRESHOLD &&
    (action === 'archive' || action === 'trash' || action === 'junk')
  )
}

export function bulkConfirmMessage(
  action: BulkAction,
  count: number,
  displayMode: DisplayMode = 'thread'
): string {
  const verb =
    action === 'archive'
      ? t('封存')
      : action === 'trash'
        ? t('移至「刪除的郵件」')
        : t('移至垃圾郵件')
  const unit =
    displayMode === 'single'
      ? count === 1
        ? t('1 封郵件')
        : t('{n} 封郵件', { n: count })
      : count === 1
        ? t('1 個對話')
        : t('{n} 個對話', { n: count })
  return t('確定要將選取的 {unit}{verb}嗎？完成後可用通知上的「復原」移回原位置。', {
    unit,
    verb
  })
}

/** Actions whose toast offers one-click undo back to the origin folder. */
export function isUndoableBulk(action: BulkAction): boolean {
  return action === 'archive' || action === 'trash' || action === 'junk'
}

export interface UndoGroup {
  /** Origin folder local id (the view folder before the move). */
  folder: string
  /**
   * Folder the move put the mail INTO (archive/trash/junk or the
   * move target). Undo acts from there: without it the backend
   * would move the primary-folder copy instead of the copy that
   * was just moved (self-sent mail deleted from the inbox would
   * undo by moving its Sent copy).
   */
  fromFolder?: string
  emailIds: string[]
}

/**
 * Group the moved emails by the folder each thread came from, so undo
 * returns every thread to its own origin instead of dumping a mixed
 * selection into the inbox. Threads without a known summary are
 * omitted; the caller must not offer undo when groups do not cover
 * every moved email.
 */
export function undoGroups(
  threadIds: string[],
  summaries: ThreadSummary[],
  fromFolder?: string
): UndoGroup[] {
  const byId = new Map(summaries.map((t) => [t.id, t]))
  const groups = new Map<string, string[]>()
  for (const id of threadIds) {
    const summary = byId.get(id)
    if (!summary) continue
    // Per-message origin folder (emailFolders parallel to emailIds);
    // threads spanning folders restore each message to its own.
    summary.emailIds.forEach((emailId, idx) => {
      const folder =
        summary.emailFolders && summary.emailFolders.length === summary.emailIds.length
          ? summary.emailFolders[idx] || summary.latestFolder || 'inbox'
          : summary.latestFolder || 'inbox'
      const list = groups.get(folder) ?? []
      list.push(emailId)
      groups.set(folder, list)
    })
  }
  return [...groups.entries()].map(([folder, emailIds]) => ({
    folder,
    ...(fromFolder ? { fromFolder } : {}),
    emailIds
  }))
}
