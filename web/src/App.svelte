<script lang="ts">
  import { onMount, untrack } from 'svelte'
  import { CircleAlert, Command, RotateCw, X } from '@lucide/svelte'
  import Sidebar from './components/Sidebar.svelte'
  import TopBar from './components/TopBar.svelte'
  import CommandBar from './components/CommandBar.svelte'
  import MailListView from './components/MailListView.svelte'
  import ReaderPane from './components/ReaderPane.svelte'
  import ComposeDrawer from './components/ComposeDrawer.svelte'
  import AttachmentViewerModal from './components/AttachmentViewerModal.svelte'
  import OnlyOfficeModal from './components/OnlyOfficeModal.svelte'
  import CommandPalette from './components/CommandPalette.svelte'
  import SettingsModal from './components/SettingsModal.svelte'
  import ToastHost from './components/ToastHost.svelte'
  import ConfirmDialog from './components/ConfirmDialog.svelte'
  import { confirmDialog } from './lib/confirm.svelte'
  import ContextMenu, { type ContextMenuItem } from './components/ContextMenu.svelte'
  import FolderTreeMenu from './components/FolderTreeMenu.svelte'
  import FolderNameDialog from './components/FolderNameDialog.svelte'
  import type { SidebarFolderRef } from './components/Sidebar.svelte'
  import BrandMark from './components/BrandMark.svelte'
  import type {
    Attachment,
    Bootstrap,
    BulkAction,
    CategoryFilter,
    ComposeMode,
    Contact,
    Email,
    LabelInfo,
    LayoutMode,
    SettingsPublic,
    SortMode,
    SyncReport,
    SyncStatus,
    ImapFolderInfo,
    ThreadDetail,
    ThreadSummary,
    ThreadView
  } from './lib/types'
  import { KEYBOARD_HINTS, MOD_KEY, buildForwardBody, buildReplyBody, forwardSubject, replySubject } from './lib/format'
  import { api, attachmentUrl, downloadAttachment } from './lib/api'
  import { pushToast } from './lib/toast.svelte'
  import { pushNotification, type AppNotification } from './lib/notifications.svelte'
  import {
    actionRemovesOpened,
    bulkOutcome,
    expandThreadEmailIds,
    labelState,
    moveRemovesOpened,
    unionRangeSelection,
    nextThreadCandidate,
    nextSelectionForRowClick,
    resolveActionTargets,
    rowClickIntent,
    singleSelection,
    selectionRange,
    summaryFolders,
    targetCapabilities,
    threadQuickActions,
    toggleChecked,
    canQueueToggle,
    shouldConfirmBulk,
    bulkConfirmMessage,
    isUndoableBulk,
    undoGroups,
    type UndoGroup,
    toggleActionFor,
    toggleFamilyOf,
    type ToggleFamily
  } from './lib/actions'
  import {
    folderPathExists,
    folderPathsEqual,
    isInSubtree,
    joinPath,
    leafName,
    parentPath,
    rewritePathPrefix,
    subtreeStats
  } from './lib/folderOps'
  import { createSeqGate } from './lib/seqGate'
  import { subscribeMutations, type MutationKind } from './lib/crossTab'
  import { isImeComposing } from './lib/ime'
  import { modalTrap } from './lib/modal'
  import { deriveSyncUi, SYNC_WAIT_TIMEOUT_MS, syncTimeoutMessage } from './lib/syncUi'
  import { displayModeState, unitCount } from './lib/displayMode.svelte'
  import { t, translateServerError } from './lib/i18n.svelte'
  import {
    bulkActionVerb,
    bulkProgressText,
    shouldShowBulkStrip,
    type BulkProgress,
    type BulkProgressKind
  } from './lib/bulkProgress'

  interface ComposeState {
    key: number
    mode: ComposeMode
    initialTo: string[]
    initialCc: string[]
    initialBcc: string[]
    initialSubject: string
    initialBody: string
    replyToThreadId: string | null
    replyToEmailId: string | null
    draftId: string | null
    initialAttachments: Attachment[]
  }

  interface OfficeState {
    emailId: string
    attachment: Attachment
    mode: 'edit' | 'view'
  }

  interface ViewerState {
    key: number
    emailId: string
    attachment: Attachment
    url: string
    downloadUrl: string
  }

  // ---------- Persisted view preferences ----------
  function readLayout(): LayoutMode {
    try {
      return localStorage.getItem('webmaila.layout') === 'grid' ? 'grid' : 'list'
    } catch {
      return 'list'
    }
  }

  function readSort(): SortMode {
    try {
      const v = localStorage.getItem('webmaila.sort')
      return v === 'oldest' || v === 'sender' || v === 'unread' ? v : 'newest'
    } catch {
      return 'newest'
    }
  }

  interface PanePrefs {
    sidebarW: number
    listW: number
    collapsed: boolean
  }

  const PANE_DEFAULTS: PanePrefs = { sidebarW: 256, listW: 420, collapsed: false }

  function clampPane(value: number, min: number, max: number): number {
    return Math.min(max, Math.max(min, Math.round(value)))
  }

  function readPanePrefs(): PanePrefs {
    try {
      const raw = localStorage.getItem('webmaila.panes')
      if (!raw) return { ...PANE_DEFAULTS }
      const parsed = JSON.parse(raw) as Partial<PanePrefs>
      return {
        sidebarW: clampPane(Number(parsed.sidebarW) || PANE_DEFAULTS.sidebarW, 180, 420),
        listW: clampPane(Number(parsed.listW) || PANE_DEFAULTS.listW, 300, 720),
        collapsed: parsed.collapsed === true
      }
    } catch {
      return { ...PANE_DEFAULTS }
    }
  }

  // ---------- Core state ----------
  let boot = $state<Bootstrap | null>(null)
  let bootError = $state('')
  let connection = $state<'online' | 'offline'>('online')
  // Truthful sync pill: last polled IMAP sync status + whether the
  // poll itself is failing (backend unreachable). See lib/syncUi.ts.
  let syncSnapshot = $state<SyncStatus | null>(null)
  let syncPollFailed = $state(false)
  const syncUi = $derived(
    deriveSyncUi({ status: syncSnapshot, pollFailed: syncPollFailed, connection })
  )
  let listError = $state('')
  // Vault data-aging warnings from bootstrap (orphan .md, missing
  // attachments, index loaded from backup). Dismissible per session,
  // but never silently hidden on load.
  let vaultWarningsDismissed = $state(false)

  // Sparse list: length == totalThreads, null = page not loaded yet. The
  // virtual list renders placeholders for null slots and asks for the page
  // covering the visible range, so tens of thousands of threads never all
  // cross the wire or enter the DOM.
  const PAGE_SIZE = 100
  let threads = $state<Array<ThreadSummary | null>>([])
  let totalThreads = $state(0)
  let scrollShift = $state<{ rows: number; seq: number }>({ rows: 0, seq: 0 })
  const loadedThreads = $derived(threads.filter((t): t is ThreadSummary => t !== null))
  let threadsLoading = $state(true)
  let refreshing = $state(false)
  let bulkBusy = $state(false)
  // Visible progress for the in-flight bulk operation (delete / move /
  // label / mark-all-read / undo …). bulkBusy alone only disabled the
  // buttons, so a slow multi-message delete looked frozen. The strip
  // and the toolbar spinner read this; it is set when the API call
  // starts (after any confirm dialog) and cleared only after the API
  // *and* refreshAll finish, so it never claims completion early.
  // The backend has no progress API, so the wording shows elapsed
  // seconds and an indeterminate bar, never a percentage.
  let bulkProgress = $state<BulkProgress | null>(null)
  let bulkNow = $state(Date.now())
  let bulkTimer: ReturnType<typeof setInterval> | null = null

  function startBulkProgress(kind: BulkProgressKind, count: number, detail?: string) {
    bulkBusy = true
    bulkNow = Date.now()
    bulkProgress = { kind, count, startedAt: bulkNow, detail }
    if (bulkTimer) clearInterval(bulkTimer)
    // 250ms ticks drive both the anti-flash strip delay and the
    // per-second elapsed counter.
    bulkTimer = setInterval(() => (bulkNow = Date.now()), 250)
  }

  function endBulkProgress() {
    if (bulkTimer) {
      clearInterval(bulkTimer)
      bulkTimer = null
    }
    bulkProgress = null
    bulkBusy = false
  }
  let selectedIds = $state<string[]>([])
  // Summaries for checked threads, kept alongside the ids so toolbar
  // capabilities stay correct even after the list pages are reloaded.
  let checkedSummaries = $state<ThreadSummary[]>([])
  // Base selection for Shift+click: plain click / Ctrl+click / checkbox /
  // J/K / select-all redefine it; Shift+click unions the anchor..row range
  // onto it without changing base or anchor, so Ctrl-picked rows survive a
  // later Shift range and the range can be re-sized by Shift+clicking again.
  let baseSummaries = $state<ThreadSummary[]>([])

  let activeFolder = $state('inbox')
  let activeLabel = $state<string | null>(null)
  let searchQuery = $state('')
  let debouncedQuery = $state('')
  let viewFilter = $state<ThreadView>('all')
  let categoryFilter = $state<CategoryFilter>('all')
  let layout = $state<LayoutMode>(readLayout())
  let sort = $state<SortMode>(readSort())

  let selectedThreadId = $state<string | null>(null)
  let readerSummary = $state<ThreadSummary | null>(null)
  let threadDetail = $state<ThreadDetail | null>(null)
  let threadLoading = $state(false)

  let sidebarOpen = $state(false)
  let panePrefs = $state<PanePrefs>(readPanePrefs())
  const sidebarWidth = $derived(panePrefs.collapsed ? 64 : panePrefs.sidebarW)
  /** Anchor row index for Shift+click range selection; reset on view change. */
  let selectionAnchor = $state<number | null>(null)
  // Low-risk anchor hardening: remember which thread the anchor index
  // pointed at, so a list refresh that shifts rows (new mail) can
  // re-resolve the index instead of ranging from the wrong row. The
  // index remains the model; this only corrects drift when the anchor
  // thread is on a loaded page.
  let selectionAnchorId: string | null = null

  function setSelectionAnchor(index: number | null, threadId: string | null = null) {
    selectionAnchor = index
    selectionAnchorId = threadId
  }
  let paletteOpen = $state(false)
  let settingsOpen = $state(false)
  let shortcutsOpen = $state(false)
  let compose = $state<ComposeState | null>(null)
  let office = $state<OfficeState | null>(null)
  let viewer = $state<ViewerState | null>(null)
  let composeSeq = 0
  let viewerSeq = 0
  const listGate = createSeqGate()
  // Bootstrap (sidebar folders/labels/counts) has its own gate: a list
  // reload triggered by switching folders must not discard a pending
  // bootstrap refresh, or folder rename/move would only show after reload.
  const bootGate = createSeqGate()
  let detailSeq = 0
  let topBar: any = $state()

  const accountName = $derived(boot?.account.name ?? '')
  const accountEmail = $derived(boot?.account.email ?? '')
  const displayMode = $derived(displayModeState.mode)
  const resetKey = $derived(`${activeFolder}|${activeLabel ?? ''}|${debouncedQuery}|${viewFilter}|${categoryFilter}|${sort}|${displayMode}`)

  // One selection model everywhere (file-manager style): the selection
  // set is the target; the opened thread is only the fallback when the
  // set is empty. Toolbar and keyboard share this.
  const actionTargets = $derived(resolveActionTargets(selectedIds, selectedThreadId))
  const targetSummaries = $derived.by(() => {
    if (actionTargets.mode === 'checked') return checkedSummaries
    if (actionTargets.mode === 'opened') {
      const summary = threads.find((t) => t?.id === selectedThreadId) ?? readerSummary
      return summary ? [summary] : []
    }
    return []
  })
  const targetCaps = $derived(targetCapabilities(targetSummaries, displayMode))
  const labelStates = $derived.by(() => {
    const out: Record<string, ReturnType<typeof labelState>> = {}
    for (const label of boot?.labels ?? []) out[label.id] = labelState(targetSummaries, label.id)
    return out
  })

  // Toolbar reply/reply-all/forward (Outlook-style split button) acts on
  // the same single target as every other toolbar action: the checked
  // mail when exactly one is checked, else the opened one. A
  // conversation replies to its latest message; multi-select cannot
  // reply, and the reason is shown instead of guessing a target.
  const replyTarget = $derived.by(() => {
    if (actionTargets.ids.length !== 1) {
      return {
        id: null as string | null,
        label: '',
        reason:
          actionTargets.ids.length === 0
            ? displayMode === 'single'
              ? t('先點選或選取一封郵件，才能回覆或轉寄')
              : t('先點選或選取一個對話，才能回覆或轉寄')
            : t('已選取 {units}，回覆或轉寄一次只能針對一封，請只選取一封', {
                units: unitCount(displayMode, actionTargets.ids.length)
              })
      }
    }
    const summary = targetSummaries[0] ?? null
    if (summary?.draft) {
      return {
        id: null as string | null,
        label: '',
        reason: t('這是草稿，不能回覆或轉寄，請先繼續編輯草稿')
      }
    }
    const opened = actionTargets.ids[0] === selectedThreadId
    const subject = summary?.subject?.trim()
      ? t('「{subject}」', { subject: summary.subject.trim() })
      : ''
    return {
      id: actionTargets.ids[0] as string | null,
      label:
        displayMode === 'single'
          ? opened
            ? t('目前開啟的郵件{subject}', { subject })
            : t('選取的郵件{subject}', { subject })
          : opened
            ? t('目前開啟對話的最新一封{subject}', { subject })
            : t('選取對話的最新一封{subject}', { subject }),
      reason: null as string | null
    }
  })

  // Every selection change except Shift+click also redefines the base.
  function setChecked(summaries: ThreadSummary[], updateBase = true) {
    checkedSummaries = summaries
    selectedIds = summaries.map((t) => t.id)
    if (updateBase) baseSummaries = summaries
  }

  function clearChecked() {
    checkedSummaries = []
    selectedIds = []
    baseSummaries = []
    setSelectionAnchor(null)
  }

  const allHints = $derived([
    ...KEYBOARD_HINTS.map((h) => ({ ...h, keys: h.keys.replace('⌘', MOD_KEY) })),
    { keys: 'A', label: t('全部回覆') },
    { keys: 'Del', label: t('移至「刪除的郵件」／刪除') },
    { keys: 'U', label: t('切換已讀／未讀') },
    { keys: '↑ / ↓', label: t('上一封 / 下一封（同 K / J）') },
    { keys: 'PgUp / PgDn', label: t('上／下翻十封') },
    { keys: 'Home / End', label: t('跳到第一封 / 最後一封') },
    { keys: 'G', label: t('切換清單／格狀檢視') },
    { keys: t('單擊'), label: t('單選並開啟') },
    { keys: t('{key}+點', { key: MOD_KEY }), label: t('加選／取消選取（不開啟）') },
    { keys: t('Shift+點'), label: t('從錨點連續選取（保留先前選取）') },
    { keys: `${MOD_KEY}+A`, label: displayMode === 'single' ? t('全選已載入的郵件') : t('全選已載入的對話') },
    { keys: '/', label: t('搜尋郵件') }
  ])

  $effect(() => {
    try {
      localStorage.setItem('webmaila.layout', layout)
      localStorage.setItem('webmaila.sort', sort)
      localStorage.setItem('webmaila.panes', JSON.stringify(panePrefs))
    } catch {
      // storage may be unavailable in restricted webviews
    }
  })

  // A new folder/search/filter/sort order invalidates the selection, its
  // base and the range anchor: indices from the old ordering must never
  // select rows in the new one.
  let lastResetKey = ''
  $effect(() => {
    if (resetKey !== lastResetKey) {
      lastResetKey = resetKey
      clearChecked()
    }
  })

  // Switching display mode changes what a row id means (thread id vs
  // email id): the opened reader and selection from the other mode
  // must not carry over. The list itself reloads via resetKey.
  let lastDisplayMode = displayModeState.mode
  $effect(() => {
    if (displayMode !== lastDisplayMode) {
      lastDisplayMode = displayMode
      clearChecked()
      closeReader()
    }
  })

  // Debounced omni-search.
  $effect(() => {
    const next = searchQuery.trim()
    if (next === debouncedQuery) return
    // A reader opened while the debounce is pending is the user's latest
    // intent; the timer must not close it when the query lands.
    const readerAtSchedule = untrack(() => selectedThreadId)
    const timer = setTimeout(() => {
      debouncedQuery = next
      clearChecked()
      if (selectedThreadId === readerAtSchedule) closeReader()
    }, 230)
    return () => clearTimeout(timer)
  })

  $effect(() => {
    void activeFolder
    void activeLabel
    void debouncedQuery
    void viewFilter
    void categoryFilter
    void sort
    void displayMode
    if (!boot) return
    void loadThreads(false)
  })

  onMount(() => {
    void loadBootstrap()
    // IMAP IDLE push: poll sync status and refresh the list when new mail lands.
    void pollSyncStatus(true)
    const timer = setInterval(() => void pollSyncStatus(), 10000)
    // Another tab mutated the mailbox (delete/move/label/folder/
    // settings/send): refresh instead of operating on a stale copy.
    // Notes are debounced/deduped in crossTab.ts, and this tab never
    // receives its own broadcasts.
    const unsubscribe = subscribeMutations((kinds) => void handleRemoteMutation(kinds))
    return () => {
      clearInterval(timer)
      unsubscribe()
    }
  })

  let remoteRefreshQueued = false

  async function handleRemoteMutation(kinds: MutationKind[]) {
    if (!boot) return
    // Do not yank the list/reader from under an in-flight operation in
    // this tab; retry shortly (bounded by the busy operation itself).
    if (bulkBusy || folderBusy) {
      if (!remoteRefreshQueued) {
        remoteRefreshQueued = true
        setTimeout(() => {
          remoteRefreshQueued = false
          void handleRemoteMutation(kinds)
        }, 600)
      }
      return
    }
    const openedId = selectedThreadId
    const refreshed = await refreshAll({ closeIfMissing: false })
    if (!refreshed) return
    reconcileSelectionSummaries()
    // The folder/label being browsed may have been deleted or renamed
    // in the other tab; fall back to the inbox instead of an empty,
    // unlabelled view.
    if (
      activeLabel &&
      boot &&
      !boot.labels.some((l) => l.id === activeLabel)
    ) {
      selectFolder('inbox')
      pushToast(t('正在檢視的標籤已在其他分頁被刪除，已回到收件匣'), 'info')
      return
    }
    if (
      activeFolder.startsWith('imap:') &&
      boot &&
      !boot.folders.some((f) => f.id === activeFolder)
    ) {
      selectFolder('inbox')
      pushToast(t('正在檢視的資料夾已在其他分頁被刪除或改名，已回到收件匣'), 'info')
      return
    }
    if (openedId && selectedThreadId === openedId) {
      // Reader invalidation: if the opened thread no longer exists
      // (deleted in the other tab), close it with an explanation
      // instead of letting actions target a ghost. If it still
      // exists, reload its content/counts.
      const inList = threads.some((t) => t?.id === openedId)
      if (inList) {
        await reloadThreadDetail(openedId)
      } else {
        try {
          const detail = await api.getThread(openedId, displayMode)
          if (selectedThreadId !== openedId) return
          // Moved out of the folder being browsed (e.g. archived or
          // trashed in the other tab): close instead of showing a
          // thread that is no longer in this view.
          const plainFolders = ['inbox', 'sent', 'drafts', 'archive', 'junk', 'trash']
          if (
            plainFolders.includes(activeFolder) &&
            !debouncedQuery &&
            detail.messages.every((m) => m.folder !== activeFolder)
          ) {
            closeReader()
            setChecked(checkedSummaries.filter((t) => t.id !== openedId))
            pushToast(t('這封信已在其他分頁被搬移'), 'info', t('閱讀窗格已關閉，清單已更新'))
            return
          }
          threadDetail = detail
        } catch {
          if (selectedThreadId === openedId) {
            closeReader()
            setChecked(checkedSummaries.filter((t) => t.id !== openedId))
            pushToast(
              t('這封信已在其他分頁被刪除或搬移'),
              'info',
              t('閱讀窗格已關閉，清單已更新')
            )
          }
        }
      }
    }
    if (kinds.includes('settings') && settingsOpen) {
      pushToast(
        t('設定已在其他分頁更新'),
        'info',
        t('這個設定視窗仍是開啟時的內容；關閉後重新開啟可看到最新設定')
      )
    }
  }


  // ---------- Notification center ----------
  // Quiet by design: only new mail / invites, sync error+recovery,
  // send failures and system warnings land here. Successful syncs and
  // the user's own actions never notify.
  let prevSyncKind: string | null = null

  function noteSyncTransition(status: SyncStatus | null, pollFailed: boolean) {
    const ui = deriveSyncUi({ status, pollFailed, connection })
    const prev = prevSyncKind
    prevSyncKind = ui.kind
    if (prev === null) {
      // First observation after load: surface a pre-existing error once
      // (dedupe keeps reloads from re-notifying the same failure).
      if (ui.kind === 'error' || ui.kind === 'offline') {
        pushNotification({
          kind: 'sync-error',
          title: ui.kind === 'offline' ? t('無法連線到 WebMailA 後端') : t('郵件同步發生錯誤'),
          detail: ui.detail,
          action: 'settings',
          dedupeKey: `sync-error:${ui.detail}`
        })
      }
      return
    }
    if (ui.kind === prev) return
    if (ui.kind === 'error' || ui.kind === 'offline') {
      pushNotification({
        kind: 'sync-error',
        title: ui.kind === 'offline' ? t('無法連線到 WebMailA 後端') : t('郵件同步發生錯誤'),
        detail: ui.detail,
        action: 'settings',
        dedupeKey: `sync-error:${ui.detail}`
      })
    } else if ((prev === 'error' || prev === 'offline') && (ui.kind === 'ok' || ui.kind === 'local')) {
      pushNotification({
        kind: 'sync-recovered',
        title: t('郵件同步已恢復'),
        detail: t('與郵件伺服器的同步回到正常狀態'),
        dedupeKey: `sync-recovered:${status?.lastSyncAt ?? ''}`
      })
    }
  }

  /** New-mail notifications with a jump target; calendar invites get
   *  their own kind. Own mail (sent to self) is not news. */
  async function noteNewMail(added: number) {
    try {
      const page = await api.listThreadPage({ folder: 'inbox', sort: 'newest', mode: displayMode, limit: Math.min(Math.max(added, 1), 10) })
      const me = accountEmail.toLowerCase()
      const fresh = page.threads.filter((t) => t.unread && t.from.email.toLowerCase() !== me)
      const shown = fresh.slice(0, 5)
      for (const thread of shown) {
        let invite: { summary: string } | null = null
        try {
          const detail = await api.getThread(thread.id, displayMode)
          const msg = detail.messages.find(
            (m) => m.calendar && !m.calendar.superseded && m.calendar.method.toUpperCase() === 'REQUEST'
          )
          if (msg?.calendar) invite = { summary: msg.calendar.summary }
        } catch {
          // Detail lookup is best-effort; the mail notification stands.
        }
        if (invite) {
          pushNotification({
            kind: 'calendar',
            title: t('行事曆邀請：{summary}', { summary: invite.summary || thread.subject || t('（無主旨）') }),
            detail: t('{sender} 邀請你參加，點擊開啟信件回覆', { sender: thread.from.name || thread.from.email }),
            threadId: thread.id,
            folder: 'inbox',
            dedupeKey: `calendar:${thread.latestEmailId}`
          })
        } else {
          pushNotification({
            kind: 'mail',
            title: thread.subject || t('（無主旨）'),
            detail: `${thread.from.name || thread.from.email}${thread.snippet ? ` — ${thread.snippet}` : ''}`,
            threadId: thread.id,
            folder: 'inbox',
            dedupeKey: `mail:${thread.latestEmailId}`
          })
        }
      }
      if (added > shown.length && shown.length > 0) {
        pushNotification({
          kind: 'mail',
          title: t('另外還有 {n} 封新信', { n: added - shown.length }),
          detail: t('點擊前往收件匣查看'),
          folder: 'inbox'
        })
      }
      if (shown.length === 0) {
        // New mail landed outside the inbox view we can see (or is our
        // own): still leave a trace unless it was purely self-sent.
        if (fresh.length === 0 && page.threads.every((t) => t.from.email.toLowerCase() === me)) return
        pushNotification({
          kind: 'mail',
          title: t('收到 {n} 封新信', { n: added }),
          detail: t('點擊前往收件匣查看'),
          folder: 'inbox'
        })
      }
    } catch {
      pushNotification({
        kind: 'mail',
        title: t('收到 {n} 封新信', { n: added }),
        detail: t('點擊前往收件匣查看'),
        folder: 'inbox'
      })
    }
  }

  async function handleOpenNotification(notification: AppNotification) {
    if (notification.action === 'settings') {
      settingsOpen = true
      return
    }
    if (notification.threadId) {
      const folder = notification.folder ?? 'inbox'
      if (activeFolder !== folder || activeLabel || searchQuery) selectFolder(folder)
      try {
        const page = await api.listThreadPage({ folder, sort: 'newest', mode: displayMode, limit: 100 })
        const targetId = notification.threadId
        const summary = page.threads.find(
          (t) => t.id === targetId || t.threadId === targetId || t.emailIds.includes(targetId)
        )
        if (summary) {
          selectThread(summary)
          return
        }
      } catch {
        // fall through to the toast below
      }
      pushToast(t('這封信已不在收件匣'), 'info', t('可能已被搬移、封存或刪除'))
      return
    }
    if (notification.folder) selectFolder(notification.folder)
  }

  let lastSeenSyncAt: string | null = null
  let lastTotalAddedInbox = 0
  let lastTotalChanged = 0
  let syncBaselineReady = false

  async function pollSyncStatus(isBaseline = false) {
    try {
      const status = await api.syncStatus()
      syncSnapshot = status
      syncPollFailed = false
      connection = 'online'
      noteSyncTransition(status, false)
      if (isBaseline || !syncBaselineReady) {
        lastSeenSyncAt = status.lastSyncAt
        lastTotalAddedInbox = status.totalAddedInbox ?? 0
        lastTotalChanged = status.totalChanged ?? 0
        syncBaselineReady = true
        return
      }
      // Diff the monotonic totals: lastAdded/lastChanged only describe
      // the most recent sync and a poll-folder sync can overwrite them
      // with 0 before this 10s poll runs, dropping the new-mail toast.
      const addedInbox = Math.max(0, (status.totalAddedInbox ?? 0) - lastTotalAddedInbox)
      const changedTotal = Math.max(0, (status.totalChanged ?? 0) - lastTotalChanged)
      const syncMoved =
        changedTotal > 0 ||
        (status.lastSyncAt && status.lastSyncAt !== lastSeenSyncAt && (status.lastChanged ?? 0) > 0)
      if (syncMoved) {
        if (addedInbox > 0 || changedTotal > 0 || (status.lastChanged ?? 0) > 0) {
          // Refresh list + folder unread counts; reload the opened thread
          // too, since the change may be a new message inside it. Do not
          // disturb an in-progress compose. Flag-only changes (read/star/
          // label from another client) refresh silently, and the new-mail
          // toast only fires once the refresh actually succeeded.
          const refreshed = await refreshAll({
            closeIfMissing: false,
            reloadDetail: Boolean(selectedThreadId)
          })
          // Only advance the watermark once the refresh landed: if it
          // failed (backend hiccup), the next poll must retry instead of
          // silently dropping the new-mail refresh + toast.
          if (refreshed) {
            lastSeenSyncAt = status.lastSyncAt
            lastTotalAddedInbox = status.totalAddedInbox ?? lastTotalAddedInbox
            lastTotalChanged = status.totalChanged ?? lastTotalChanged
            if (addedInbox > 0) {
              pushToast(t('收到 {n} 封新信', { n: addedInbox }), 'success', t('已透過即時推播自動同步'))
              void noteNewMail(addedInbox)
            }
          }
        } else {
          lastSeenSyncAt = status.lastSyncAt
          lastTotalAddedInbox = status.totalAddedInbox ?? lastTotalAddedInbox
          lastTotalChanged = status.totalChanged ?? lastTotalChanged
        }
      }
    } catch {
      // Backend unreachable: the pill must say so instead of keeping
      // the last "已同步" claim. The next poll retries and, on
      // success, restores the real state automatically.
      syncPollFailed = true
      noteSyncTransition(syncSnapshot, true)
    }
  }

  async function loadBootstrap() {
    bootError = ''
    const seq = bootGate.next()
    try {
      const data = await api.bootstrap()
      if (!bootGate.isCurrent(seq)) return
      boot = data
      connection = 'online'
      for (const warning of data.vaultHealth?.warnings ?? []) {
        pushNotification({
          kind: 'system',
          title: t('郵件庫警告'),
          detail: warning,
          action: 'settings',
          dedupeKey: `vault:${warning}`
        })
      }
    } catch (err) {
      // A stale failure must not overwrite a newer successful bootstrap.
      if (!bootGate.isCurrent(seq)) return
      connection = 'offline'
      bootError = (err as Error).message || t('無法連線到 WebMailA 後端服務')
    }
  }

  function retryBoot() {
    boot = null
    void loadBootstrap()
  }

  /**
   * The plain folder view being acted from, for move/delete
   * source selection: only that copy moves when a message lives
   * in several folders (self-sent mail in Sent + INBOX deleted
   * from the inbox must not move its Sent copy). Cross-folder
   * views (label/search/all/starred) have no single source copy,
   * so they send none and the backend uses the primary folder.
   * Search inside trash/junk stays scoped to that folder.
   */
  function actionSourceFolder(): string | undefined {
    if (activeLabel) return undefined
    if (debouncedQuery && activeFolder !== 'trash' && activeFolder !== 'junk') return undefined
    if (activeFolder === 'all' || activeFolder === 'starred') return undefined
    return activeFolder
  }

  function currentParams() {
    // A search spans every visible folder; only explicit Trash/Junk views stay scoped.
    const folder =
      debouncedQuery && activeFolder !== 'trash' && activeFolder !== 'junk' ? 'all' : activeFolder
    return {
      folder,
      label: activeLabel,
      q: debouncedQuery,
      view: viewFilter,
      sort,
      category: categoryFilter,
      mode: displayMode
    }
  }

  function sparseFromPage(page: { threads: ThreadSummary[]; total: number }): Array<ThreadSummary | null> {
    const arr: Array<ThreadSummary | null> = new Array(page.total).fill(null)
    page.threads.forEach((t, i) => {
      arr[i] = t
    })
    return arr
  }

  const loadingOffsets = new Set<number>()
  const rangeRetryAttempts = new Map<number, number>()

  /** Load the page(s) covering [start, end) of the sparse list. */
  async function loadRange(start: number, end: number) {
    if (!boot || totalThreads === 0) return
    const seq = listGate.current()
    const firstPage = Math.max(0, Math.floor(start / PAGE_SIZE) * PAGE_SIZE)
    const lastPage = Math.floor(Math.max(start, end - 1) / PAGE_SIZE) * PAGE_SIZE
    for (let offset = firstPage; offset <= lastPage; offset += PAGE_SIZE) {
      if (offset >= totalThreads || loadingOffsets.has(offset)) continue
      const slice = threads.slice(offset, offset + PAGE_SIZE)
      if (slice.length > 0 && slice.every((t) => t !== null)) continue
      loadingOffsets.add(offset)
      try {
        const page = await api.listThreadPage({ ...currentParams(), limit: PAGE_SIZE, offset })
        if (!listGate.isCurrent(seq)) return
        const next: Array<ThreadSummary | null> =
          page.total === threads.length ? [...threads] : new Array(page.total).fill(null)
        if (page.total !== threads.length) {
          // Total moved under us (new/deleted mail): keep loaded rows by id
          // at their old slots only when the slot is still empty, then let
          // placeholders trigger fresh page loads for the rest.
          threads.forEach((t, i) => {
            if (t && i < next.length && next[i] === null) next[i] = t
          })
          totalThreads = page.total
        }
        const pageIds = new Set(page.threads.map((t) => t.id))
        for (let i = 0; i < next.length; i++) {
          const t = next[i]
          if (t && pageIds.has(t.id) && (i < offset || i >= offset + page.threads.length)) {
            next[i] = null // moved into this page; avoid duplicates
          }
        }
        page.threads.forEach((t, i) => {
          next[offset + i] = t
        })
        threads = next
        rangeRetryAttempts.delete(offset)
      } catch {
        // Placeholder stays, but a stationary viewport never re-asks for
        // the range — retry a few times with backoff instead of leaving
        // skeleton rows until the next scroll. Bounded so a down backend
        // does not spin.
        if (listGate.isCurrent(seq)) {
          const attempts = (rangeRetryAttempts.get(offset) ?? 0) + 1
          rangeRetryAttempts.set(offset, attempts)
          if (attempts <= 3) {
            setTimeout(() => {
              if (listGate.isCurrent(seq)) void loadRange(offset, offset + 1)
            }, 800 * attempts)
          }
        }
      } finally {
        loadingOffsets.delete(offset)
      }
    }
  }

  async function loadThreads(silent = false) {
    if (!boot) return
    const seq = listGate.next()
    loadingOffsets.clear()
    rangeRetryAttempts.clear()
    if (!silent) threadsLoading = true
    try {
      const page = await api.listThreadPage({ ...currentParams(), limit: PAGE_SIZE, offset: 0 })
      if (!listGate.isCurrent(seq)) return
      threads = sparseFromPage(page)
      totalThreads = page.total
      connection = 'online'
      listError = ''
      if (selectedThreadId) {
        const found = page.threads.find((t) => t.id === selectedThreadId)
        if (found) readerSummary = found
      }
    } catch (err) {
      if (!listGate.isCurrent(seq)) return
      connection = 'offline'
      listError = (err as Error).message || t('無法連線到 WebMailA 後端服務')
    } finally {
      if (listGate.isCurrent(seq)) threadsLoading = false
    }
  }

  async function refreshAll(
    opts?: { closeIfMissing?: boolean; reloadDetail?: boolean }
  ): Promise<boolean> {
    if (!boot) return false
    const seq = listGate.next()
    const bootSeq = bootGate.next()
    loadingOffsets.clear()
    rangeRetryAttempts.clear()
    refreshing = true
    try {
      // allSettled, not all: the sidebar payload and the list page fail
      // independently. With Promise.all, a list hiccup discarded a good
      // bootstrap (folder rename/move stayed stale until reload — the
      // same class as the seq-gate bug), and vice versa.
      const [pageResult, bootResult] = await Promise.allSettled([
        api.listThreadPage({ ...currentParams(), limit: PAGE_SIZE, offset: 0 }),
        api.bootstrap()
      ])
      // Apply bootstrap even if a folder switch superseded the list page:
      // the sidebar must reflect folder rename/move/delete immediately.
      if (bootResult.status === 'fulfilled' && bootGate.isCurrent(bootSeq)) {
        boot = bootResult.value
      }
      if (pageResult.status === 'rejected') throw pageResult.reason
      const page = pageResult.value
      if (!listGate.isCurrent(seq)) return false
      // New mail at the top (IDLE) shifts everything down; tell the list to
      // shift scroll by the same rows so the reading position does not jump.
      const delta = page.total - totalThreads
      if (delta !== 0 && totalThreads > 0) {
        scrollShift = { rows: delta, seq: scrollShift.seq + 1 }
      }
      threads = sparseFromPage(page)
      totalThreads = page.total
      connection = 'online'
      listError = ''
      if (selectedThreadId) {
        const found = page.threads.find((t) => t.id === selectedThreadId)
        if (found) readerSummary = found
        else if (opts?.closeIfMissing) closeReader()
      }
      if (opts?.reloadDetail && selectedThreadId) {
        void reloadThreadDetail(selectedThreadId)
      }
      return true
    } catch (err) {
      if (!listGate.isCurrent(seq)) return false
      connection = 'offline'
      listError = (err as Error).message || t('無法連線到 WebMailA 後端服務')
      return false
    } finally {
      if (listGate.isCurrent(seq)) {
        refreshing = false
        threadsLoading = false
      }
    }
  }

  async function reloadThreadDetail(threadId: string, showLoading = false) {
    const seq = ++detailSeq
    if (showLoading) threadLoading = true
    try {
      const detail = await api.getThread(threadId, displayMode)
      if (seq !== detailSeq || selectedThreadId !== threadId) return
      threadDetail = detail
    } catch {
      // keep showing the previous content; the next refresh will retry
    } finally {
      if (seq === detailSeq) threadLoading = false
    }
  }

  async function ensureDetail(threadId: string): Promise<ThreadDetail | null> {
    if (threadDetail && threadDetail.id === threadId) return threadDetail
    const seq = ++detailSeq
    threadLoading = true
    try {
      const detail = await api.getThread(threadId, displayMode)
      if (seq === detailSeq && selectedThreadId === threadId) {
        threadDetail = detail
        threadLoading = false
      }
      return detail
    } catch (err) {
      if (seq === detailSeq) threadLoading = false
      pushToast(displayMode === 'single' ? t('無法載入郵件') : t('無法載入對話'), 'error', translateServerError((err as Error).message))
      return null
    }
  }

  // ---------- Reader / selection ----------
  function selectThread(thread: ThreadSummary) {
    sidebarOpen = false
    if (selectedThreadId === thread.id && threadDetail?.id === thread.id) return
    const seq = ++detailSeq
    selectedThreadId = thread.id
    readerSummary = thread
    threadDetail = null
    threadLoading = true
    void loadThreadAndMaybeRead(thread, seq)
  }

  async function loadThreadAndMaybeRead(thread: ThreadSummary, seq: number) {
    try {
      const detail = await api.getThread(thread.id, displayMode)
      if (seq !== detailSeq || selectedThreadId !== thread.id) return
      threadDetail = detail
      threadLoading = false
      connection = 'online'
      listError = ''
      if (thread.unread) {
        const emailIds = thread.emailIds.length > 0 ? thread.emailIds : detail.messages.map((m) => m.id)
        try {
          await api.bulk(emailIds, 'markRead')
          if (seq !== detailSeq || selectedThreadId !== thread.id) return
          threadDetail = { ...detail, messages: detail.messages.map((m) => ({ ...m, read: true })) }
          if (readerSummary && readerSummary.id === thread.id) {
            readerSummary = { ...readerSummary, unread: false, unreadCount: 0 }
          }
          await refreshAll({ closeIfMissing: false })
        } catch (err) {
          console.warn('[webmaila] auto mark-read failed', err)
        }
      }
    } catch (err) {
      if (seq !== detailSeq) return
      threadLoading = false
      pushToast(displayMode === 'single' ? t('無法開啟郵件') : t('無法開啟對話'), 'error', translateServerError((err as Error).message))
      closeReader()
    }
  }

  function closeReader() {
    detailSeq += 1
    selectedThreadId = null
    readerSummary = null
    threadDetail = null
    threadLoading = false
  }

  function currentSummary(): ThreadSummary | null {
    if (!selectedThreadId) return null
    return threads.find((t) => t?.id === selectedThreadId) ?? readerSummary
  }

  // ---------- Folder / search / filters ----------
  function selectFolder(id: string) {
    sidebarOpen = false
    if (searchQuery) {
      searchQuery = ''
      debouncedQuery = ''
    }
    activeFolder = id
    activeLabel = null
    viewFilter = 'all'
    categoryFilter = 'all'
    clearChecked()
    closeReader()
  }

  function selectLabel(labelId: string) {
    sidebarOpen = false
    if (searchQuery) {
      searchQuery = ''
      debouncedQuery = ''
    }
    activeFolder = 'all'
    activeLabel = labelId
    viewFilter = 'all'
    categoryFilter = 'all'
    clearChecked()
    closeReader()
  }

  function toggleLayout() {
    layout = layout === 'list' ? 'grid' : 'list'
  }

  function clearFilters() {
    searchQuery = ''
    debouncedQuery = ''
    viewFilter = 'all'
    categoryFilter = 'all'
    if (activeLabel) {
      activeLabel = null
      activeFolder = 'inbox'
    }
    clearChecked()
    closeReader()
  }

  function handleFilterChange(view: ThreadView) {
    if (view === viewFilter) return
    viewFilter = view
    clearChecked()
    closeReader()
  }

  function handleCategoryChange(category: CategoryFilter) {
    if (category === categoryFilter) return
    categoryFilter = category
    clearChecked()
    closeReader()
  }

  /**
   * Shift+click range selection: selection = base ∪ range(anchor, row).
   * Base and anchor are left untouched, so rows picked earlier (e.g. with
   * Ctrl+click) are retained and Shift+clicking another row re-sizes the
   * range against the same base. Unloaded pages inside the range are
   * fetched first (bounded, so a huge range cannot fire hundreds of
   * requests); anything still missing is reported instead of silently
   * skipped.
   */
  let rangeSeq = 0

  async function applyRangeSelection(index: number) {
    const seq = ++rangeSeq
    // No anchor yet (e.g. right after Esc cleared the selection): this
    // Shift+click becomes the anchor, so the next Shift+click can form
    // a range instead of re-anchoring on every click.
    if (selectionAnchor === null) {
      setSelectionAnchor(index, threads[index]?.id ?? null)
    } else if (selectionAnchorId && threads[selectionAnchor]?.id !== selectionAnchorId) {
      const resolved = threads.findIndex((t) => t?.id === selectionAnchorId)
      if (resolved !== -1) selectionAnchor = resolved
    }
    const anchor = selectionAnchor ?? index
    const base = baseSummaries
    const key = resetKey
    const { start, end } = selectionRange(anchor, index)
    const size = end - start + 1
    let range = threads.slice(start, end + 1).filter((t): t is ThreadSummary => t !== null)
    if (range.length < size && size <= 2000) {
      await loadRange(start, end + 1)
      // Abandon if a newer Shift+click, a view change, or a plain/Ctrl
      // click (new anchor/base) superseded this range while pages loaded.
      if (
        seq !== rangeSeq ||
        key !== resetKey ||
        selectionAnchor !== anchor ||
        baseSummaries !== base
      )
        return
      range = threads.slice(start, end + 1).filter((t): t is ThreadSummary => t !== null)
    }
    setChecked(unionRangeSelection(base, range), false)
    const missing = size - range.length
    if (missing > 0) {
      pushToast(
        t('範圍中有 {missing}尚未載入，只選取已載入的 {selected}（先前選取保留）', { missing: unitCount(displayMode, missing), selected: unitCount(displayMode, range.length) }),
        'info',
        t('捲動載入更多後可再 Shift 點選補齊')
      )
    }
  }

  /**
   * File-manager selection model: plain click makes the selection set
   * exactly this row (checkbox ticks) and opens it, so a following
   * Ctrl+click adds a second row without losing the first. Ctrl/Cmd+click
   * toggles membership without opening; both redefine the base selection
   * and anchor. Shift+click (with or without Ctrl) unions the
   * anchor..row range onto the base, retaining earlier picks. Row
   * controls (checkbox/star/quick actions/label chips) stop propagation,
   * so they never trigger the single-select reset.
   */
  function handleRowClick(thread: ThreadSummary, index: number, event: MouseEvent) {
    const intent = rowClickIntent(event)
    if (intent === 'range') {
      if (!bulkBusy) void applyRangeSelection(index)
      return
    }
    if (bulkBusy && intent === 'toggle') return
    const next = nextSelectionForRowClick(checkedSummaries, thread, intent)
    if (next) setChecked(next)
    setSelectionAnchor(index, thread.id)
    if (intent === 'single') selectThread(thread)
  }

  function handleCheckboxClick(thread: ThreadSummary, index: number, event: MouseEvent) {
    if (bulkBusy) return
    if (event.shiftKey) {
      void applyRangeSelection(index)
      return
    }
    setChecked(toggleChecked(checkedSummaries, thread))
    setSelectionAnchor(index, thread.id)
  }

  // Select-all covers loaded pages only (labelled as such in the UI);
  // whole-filter actions go through the server-side bulk-query endpoint.
  function selectAll() {
    const loadedIds = new Set(loadedThreads.map((t) => t.id))
    const checkedLoaded = selectedIds.filter((id) => loadedIds.has(id)).length
    if (loadedThreads.length > 0 && checkedLoaded >= loadedThreads.length) {
      // Toggle off only the loaded rows; checked threads on unloaded
      // pages are not silently dropped.
      setChecked(checkedSummaries.filter((t) => !loadedIds.has(t.id)))
    } else {
      setChecked(unionRangeSelection(checkedSummaries, loadedThreads))
    }
  }

  // ---------- Bulk operations ----------
  /**
   * Expand thread ids to email ids from every summary we hold — checked
   * first, since checked threads may no longer be on a loaded page.
   * Unresolved threads are reported, never sent as if the thread id
   * were an email id (that used to fake a successful bulk update).
   */
  function resolveEmailIds(
    ids: string[],
    summaries: ThreadSummary[]
  ): { emailIds: string[]; unresolvedIds: string[] } {
    const pool: ThreadSummary[] = [
      ...checkedSummaries,
      ...summaries,
      ...(readerSummary ? [readerSummary] : []),
      ...baseSummaries,
      ...threads.filter((t): t is ThreadSummary => t !== null)
    ]
    return expandThreadEmailIds(ids, pool)
  }

  /** Re-sync checked/base summaries with freshly loaded rows after a refresh. */
  function reconcileSelectionSummaries() {
    const fresh = new Map(
      threads.filter((t): t is ThreadSummary => t !== null).map((t) => [t.id, t])
    )
    if (fresh.size === 0) return
    checkedSummaries = checkedSummaries.map((t) => fresh.get(t.id) ?? t)
    baseSummaries = baseSummaries.map((t) => fresh.get(t.id) ?? t)
  }

  function patchReaderState(action: BulkAction, label?: string) {
    if (!selectedThreadId) return
    if (readerSummary && readerSummary.id === selectedThreadId) {
      const s = readerSummary
      switch (action) {
        case 'markRead':
          readerSummary = { ...s, unread: false, unreadCount: 0 }
          break
        case 'markUnread':
          readerSummary = { ...s, unread: true, unreadCount: Math.max(1, s.unreadCount) }
          break
        case 'star':
          readerSummary = { ...s, starred: true }
          break
        case 'unstar':
          readerSummary = { ...s, starred: false }
          break
        case 'important':
          readerSummary = { ...s, important: true }
          break
        case 'unimportant':
          readerSummary = { ...s, important: false }
          break
        case 'addLabel':
          if (label && !s.labels.includes(label)) readerSummary = { ...s, labels: [...s.labels, label] }
          break
        case 'removeLabel':
          if (label) readerSummary = { ...s, labels: s.labels.filter((l) => l !== label) }
          break
        default:
          break
      }
    }
    if (threadDetail && threadDetail.id === selectedThreadId && (action === 'markRead' || action === 'markUnread')) {
      const read = action === 'markRead'
      threadDetail = { ...threadDetail, messages: threadDetail.messages.map((m) => ({ ...m, read })) }
    }
  }

  function labelName(id: string): string {
    return boot?.labels.find((l) => l.id === id)?.name ?? id
  }

  function toastBulk(action: BulkAction, label: string | undefined, count: number, undo?: () => Promise<void>) {
    const n = Math.max(1, count)
    switch (action) {
      case 'archive':
        pushToast(t('已封存 {units}', { units: unitCount(displayMode, n) }), 'success', t('郵件已移至「封存」，Markdown 檔仍在郵件庫中'), undefined, undo ? { label: t('復原'), run: undo } : undefined)
        break
      case 'trash':
        pushToast(t('已將 {units}移至「刪除的郵件」', { units: unitCount(displayMode, n) }), 'success', t('需要時可以從「刪除的郵件」還原'), undefined, undo ? { label: t('復原'), run: undo } : undefined)
        break
      case 'delete':
        pushToast(t('已永久刪除 {units}', { units: unitCount(displayMode, n) }), 'success', t('相關 Markdown 檔已從郵件庫移除'))
        break
      case 'junk':
        pushToast(t('已將 {units}移至垃圾郵件', { units: unitCount(displayMode, n) }), 'info', undefined, undefined, undo ? { label: t('復原'), run: undo } : undefined)
        break
      case 'inbox':
        pushToast(t('已將 {units}移至收件匣', { units: unitCount(displayMode, n) }), 'success')
        break
      case 'markRead':
        pushToast(t('已將 {units}標示為已讀', { units: unitCount(displayMode, n) }), 'info')
        break
      case 'markUnread':
        pushToast(t('已將 {units}標示為未讀', { units: unitCount(displayMode, n) }), 'info')
        break
      case 'star':
        pushToast(t('已為 {units}加上星號', { units: unitCount(displayMode, n) }), 'info')
        break
      case 'unstar':
        pushToast(t('已移除 {units}的星號', { units: unitCount(displayMode, n) }), 'info')
        break
      case 'important':
        pushToast(t('已將 {units}標示為重要', { units: unitCount(displayMode, n) }), 'info')
        break
      case 'unimportant':
        pushToast(t('已取消 {units}的重要標記', { units: unitCount(displayMode, n) }), 'info')
        break
      case 'addLabel':
        if (label) pushToast(t('已加上標籤「{name}」', { name: labelName(label) }), 'success', t('{units}已更新', { units: unitCount(displayMode, n) }))
        break
      case 'removeLabel':
        if (label) pushToast(t('已移除標籤「{name}」', { name: labelName(label) }), 'info', t('{units}已更新', { units: unitCount(displayMode, n) }))
        break
      default:
        break
    }
  }

  function patchSummaryList(
    list: ThreadSummary[],
    ids: string[],
    action: BulkAction,
    label?: string
  ): ThreadSummary[] {
    return list.map((t) => {
      if (!ids.includes(t.id)) return t
      switch (action) {
        case 'markRead':
          return { ...t, unread: false, unreadCount: 0 }
        case 'markUnread':
          return { ...t, unread: true, unreadCount: Math.max(1, t.unreadCount) }
        case 'star':
          return { ...t, starred: true }
        case 'unstar':
          return { ...t, starred: false }
        case 'important':
          return { ...t, important: true }
        case 'unimportant':
          return { ...t, important: false }
        case 'addLabel':
          return label && !t.labels.includes(label) ? { ...t, labels: [...t.labels, label] } : t
        case 'removeLabel':
          return label ? { ...t, labels: t.labels.filter((l) => l !== label) } : t
        default:
          return t
      }
    })
  }

  interface QueuedToggle {
    ids: string[]
    summaryHint: ThreadSummary | null
    family: ToggleFamily
    opts?: { consumeSelection?: boolean; toast?: boolean }
  }
  const queuedToggles: QueuedToggle[] = []

  /**
   * Replay queued toggle presses one at a time after the in-flight
   * operation. Direction is recomputed from the freshest summary, so
   * s-s stars then unstars; the captured ids are the target even if
   * the first press consumed the selection.
   */
  function drainQueuedToggles() {
    const next = queuedToggles.shift()
    if (!next) return
    const fresh =
      threads.find((t) => t?.id === next.ids[0]) ??
      checkedSummaries.find((t) => t.id === next.ids[0]) ??
      (readerSummary?.id === next.ids[0] ? readerSummary : null) ??
      baseSummaries.find((t) => t.id === next.ids[0]) ??
      next.summaryHint
    if (!fresh) {
      pushToast(t('排隊的操作對象已不存在，已略過'), 'info')
      drainQueuedToggles()
      return
    }
    void performBulk(next.ids, fresh, toggleActionFor(next.family, fresh), undefined, next.opts)
  }

  /**
   * Undo an archive/trash/junk (or a move) by moving every email back
   * to the folder its thread came from, using the same bulk/move APIs.
   * Partial failure is reported as an error with counts, never as
   * success; the list is refreshed either way so the user sees where
   * the mail actually is.
   */
  async function undoMove(groups: UndoGroup[], count: number) {
    // Wait briefly for an in-flight bulk op instead of failing the
    // undo because the user clicked 復原 quickly.
    for (let i = 0; i < 20 && bulkBusy; i++) {
      await new Promise((resolve) => setTimeout(resolve, 250))
    }
    if (bulkBusy) {
      pushToast(t('復原未完成'), 'error', t('上一項操作仍在處理中，請到「刪除的郵件」／封存手動移回'))
      return
    }
    startBulkProgress('undo', count)
    let restored = 0
    let failed = 0
    let firstError = ''
    try {
      for (const group of groups) {
        try {
          const result =
            group.folder === 'inbox'
              ? await api.bulk(group.emailIds, 'inbox', undefined, group.fromFolder)
              : group.folder.startsWith('imap:')
                ? await api.moveToFolder(group.emailIds, group.folder.slice(5), group.folder, group.fromFolder)
                : await api.moveToFolder(group.emailIds, null, group.folder, group.fromFolder)
          restored += result.updated
          const errors = result.errors ?? []
          if (errors.length > 0) {
            failed += errors.length
            firstError ||= errors[0]
          } else if (result.updated < group.emailIds.length) {
            failed += group.emailIds.length - result.updated
          }
        } catch (err) {
          failed += group.emailIds.length
          firstError ||= (err as Error).message
        }
      }
      await refreshAll({ closeIfMissing: false })
      reconcileSelectionSummaries()
      if (failed > 0) {
        pushToast(
          restored > 0
            ? t('只復原了 {restored} 封，其餘 {failed} 封未移回', { restored, failed })
            : t('復原失敗，{failed} 封未移回', { failed }),
          'error',
          translateServerError(firstError) || t('請到「刪除的郵件」／封存手動移回')
        )
      } else {
        pushToast(t('已復原 {units}', { units: unitCount(displayMode, count) }), 'success', t('郵件已移回原位置'))
      }
    } finally {
      endBulkProgress()
    }
  }

  async function performBulk(
    ids: string[],
    summaryHint: ThreadSummary | null,
    action: BulkAction,
    label?: string,
    opts?: { consumeSelection?: boolean; toast?: boolean }
  ) {
    if (ids.length === 0) {
      pushToast(displayMode === 'single' ? t('先點選或選取要處理的郵件') : t('先點選一封郵件，或選取要處理的對話'), 'info')
      return
    }
    if (bulkBusy) {
      const family = toggleFamilyOf(action)
      if (family && canQueueToggle(queuedToggles.length)) {
        queuedToggles.push({ ids: [...ids], summaryHint, family, opts })
        pushToast(t('上一項操作處理中，這次切換已排隊，馬上接著執行'), 'info')
      } else if (family) {
        pushToast(t('排隊的操作太多，請稍候再按'), 'info')
      } else {
        pushToast(t('上一項操作處理中，請稍候'), 'info')
      }
      return
    }
    const { emailIds, unresolvedIds } = resolveEmailIds(
      ids,
      summaryHint ? [summaryHint] : []
    )
    if (unresolvedIds.length > 0 || emailIds.length === 0) {
      // Stale selection: some threads have no known email ids. Sending
      // the thread ids instead would update nothing yet look successful.
      pushToast(
        displayMode === 'single' ? t('選取的郵件資料已過期，無法確認要處理的郵件') : t('選取的對話資料已過期，無法確認要處理的郵件'),
        'error',
        t('請重新整理清單後再選取一次')
      )
      drainQueuedToggles()
      return
    }
    const count = ids.length
    // Entry validation shared by toolbar / Reader / context menu /
    // keyboard: capability from every targeted message's folder.
    {
      const pool: ThreadSummary[] = [
        ...checkedSummaries,
        ...(summaryHint ? [summaryHint] : []),
        ...(readerSummary ? [readerSummary] : []),
        ...baseSummaries,
        ...threads.filter((t): t is ThreadSummary => t !== null)
      ]
      const targets = ids
        .map((id) => pool.find((t) => t.id === id))
        .filter((t): t is ThreadSummary => Boolean(t))
      if (targets.length === ids.length) {
        const caps = targetCapabilities(targets, displayMode)
        const blocked =
          action === 'archive' && !caps.canArchive
            ? caps.archiveReason
            : action === 'junk' && !caps.canJunk
              ? caps.junkReason
              : (action === 'addLabel' || action === 'removeLabel') && !caps.canLabel
                ? caps.labelReason
                : action === 'delete' && !caps.canDeletePermanently
                  ? t('只有「刪除的郵件」／垃圾郵件／草稿中的郵件可以永久刪除')
                  : action === 'trash' && !caps.canTrash
                    ? t('「刪除的郵件」／垃圾郵件／草稿中的郵件請用永久刪除')
                    : ''
        if (blocked) {
          pushToast(blocked, 'info')
          drainQueuedToggles()
          return
        }
      }
    }
    if (shouldConfirmBulk(action, count)) {
      const ok = await confirmDialog({ title: t('批次操作確認'), message: bulkConfirmMessage(action, count, displayMode), confirmLabel: t('繼續') })
      if (!ok) {
        drainQueuedToggles()
        return
      }
    }
    if (action === 'delete') {
      const ok = await confirmDialog({
        title: displayMode === 'single' ? t('永久刪除郵件') : t('永久刪除對話'),
        message: t('確定要永久刪除這 {units}嗎？相關的 Markdown 檔與附件將從郵件庫移除，已同步的郵件也會從伺服器刪除，無法復原。', { units: unitCount(displayMode, count) }),
        confirmLabel: t('永久刪除'),
        danger: true
      })
      if (!ok) {
        drainQueuedToggles()
        return
      }
    }
    // Decide before the refresh whether the opened thread leaves this view,
    // and which neighbour the reader should advance to.
    const openedAffected = selectedThreadId !== null && ids.includes(selectedThreadId)
    const removesOpened =
      openedAffected &&
      actionRemovesOpened(action, {
        folder: activeFolder,
        viewFilter,
        activeLabel,
        label,
        searchActive: Boolean(debouncedQuery)
      })
    const neighbour = removesOpened ? nextThreadCandidate(threads, selectedThreadId, ids) : null
    // Capture origins before the move for the undo toast. Only offer
    // undo when every moved email is accounted for; a partial undo
    // that silently leaves some mail behind would be worse than none.
    const undoPool: ThreadSummary[] = [
      ...checkedSummaries,
      ...(summaryHint ? [summaryHint] : []),
      ...(readerSummary ? [readerSummary] : []),
      ...baseSummaries,
      ...threads.filter((t): t is ThreadSummary => t !== null)
    ]
    const groups = isUndoableBulk(action) ? undoGroups(ids, undoPool, action) : []
    const undoCovered = groups.reduce((sum, g) => sum + g.emailIds.length, 0)
    const undo =
      groups.length > 0 && undoCovered >= emailIds.length
        ? () => undoMove(groups, count)
        : undefined
    startBulkProgress(action, count, label ? labelName(label) : undefined)
    try {
      const bulkResult = await api.bulk(emailIds, action, label, actionSourceFolder())
      const localErrors = bulkResult.errors ?? []
      const syncErrors = bulkResult.syncErrors ?? []
      const outcome = bulkOutcome(
        action,
        emailIds.length,
        bulkResult.updated,
        bulkResult.deleted?.length ?? 0,
        localErrors.length + syncErrors.length
      )
      if (outcome !== 'success') {
        // Partial / no-op / server failure: keep the selection and the
        // reader exactly where they are so the user can see what stayed
        // and retry, instead of consuming the selection and advancing
        // the reader as if everything had moved.
        await refreshAll({ closeIfMissing: false })
        reconcileSelectionSummaries()
        // Backend counts deleted within updated; do not double-count.
        const done = Math.min(bulkResult.updated, emailIds.length)
        const detail = [
          localErrors[0] ? t('本機：{error}', { error: translateServerError(localErrors[0]) }) : '',
          syncErrors[0] ? t('伺服器同步：{error}', { error: translateServerError(syncErrors[0]) }) : ''
        ]
          .filter(Boolean)
          .join(t('；'))
        pushToast(
          outcome === 'failed'
            ? t('操作未完成，{n} 封郵件保留原位置', { n: emailIds.length })
            : t('只有 {done}／{total} 封完成，其餘保留原位置', { done, total: emailIds.length }),
          'error',
          detail || t('請重新整理後再試一次'),
          undefined,
          // Partial success still gets undo: restoring every group
          // to its origin returns the succeeded mail and leaves the
          // failed mail where it already is.
          done > 0 && undo ? { label: t('復原已完成的部分'), run: undo } : undefined
        )
        return
      }
      if (openedAffected) patchReaderState(action, label)
      checkedSummaries = patchSummaryList(checkedSummaries, ids, action, label)
      baseSummaries = patchSummaryList(baseSummaries, ids, action, label)
      threads = threads.map((t) => (t ? patchSummaryList([t], ids, action, label)[0] : t))
      const moveAction = ['archive', 'trash', 'junk', 'inbox', 'delete'].includes(action)
      if (opts?.consumeSelection || removesOpened || moveAction) {
        // A moved/deleted thread must not stay in the selection or its
        // base, or a later Shift+click would resurrect a stale id.
        setChecked(checkedSummaries.filter((t) => !ids.includes(t.id)))
      }
      await refreshAll({ closeIfMissing: false })
      // The user may have clicked another thread while the bulk call was
      // in flight; only advance the reader if it still shows a target.
      if (removesOpened && selectedThreadId !== null && ids.includes(selectedThreadId)) {
        if (neighbour) {
          // Selection follows the reader to the next thread.
          setChecked(singleSelection(neighbour))
          const neighbourIndex = threads.findIndex((t) => t?.id === neighbour.id)
          if (neighbourIndex !== -1) setSelectionAnchor(neighbourIndex, neighbour.id)
          selectThread(neighbour)
        } else closeReader()
      }
      if (opts?.toast !== false) {
        toastBulk(action, label, count, undo)
      }
    } catch (err) {
      // Refresh before reporting so the list shows where the mail
      // actually is; the count says how much was at stake.
      await refreshAll({ closeIfMissing: false })
      reconcileSelectionSummaries()
      pushToast(
        t('{verb}失敗（共 {units}）', { verb: bulkActionVerb(action), units: unitCount(displayMode, count) }),
        'error',
        translateServerError((err as Error).message)
      )
    } finally {
      endBulkProgress()
      drainQueuedToggles()
    }
  }

  function handleBulkFromBar(action: BulkAction, label?: string) {
    void performBulk(actionTargets.ids, targetSummaries[0] ?? null, action, label, {
      // Labelling keeps the selection so several labels can be applied in a row.
      consumeSelection:
        actionTargets.mode === 'checked' && action !== 'addLabel' && action !== 'removeLabel'
    })
  }

  function handleRemoveLabel(thread: ThreadSummary, labelId: string) {
    void performBulk([thread.id], thread, 'removeLabel', labelId)
  }

  // ---------- Label definitions (user-owned: create / rename / recolor / delete) ----------
  async function refreshLabels() {
    const seq = bootGate.next()
    try {
      const data = await api.bootstrap()
      if (boot && bootGate.isCurrent(seq))
        boot = { ...boot, labels: data.labels, folders: data.folders }
    } catch {
      // keep optimistic label state; next refresh reconciles counts
    }
  }

  async function handleCreateLabel(name: string, color: string): Promise<LabelInfo | null> {
    try {
      const created = await api.createLabel(name, color)
      if (boot) boot = { ...boot, labels: [...boot.labels, created] }
      pushToast(t('已建立標籤「{name}」', { name: created.name }), 'success')
      void refreshLabels()
      return created
    } catch (err) {
      pushToast(t('建立標籤失敗'), 'error', translateServerError((err as Error).message))
      return null
    }
  }

  async function handleUpdateLabel(label: LabelInfo, name: string, color: string): Promise<boolean> {
    try {
      const updated = await api.updateLabel(label.id, name, color)
      if (boot) {
        boot = { ...boot, labels: boot.labels.map((l) => (l.id === updated.id ? updated : l)) }
      }
      if (updated.syncError) {
        pushToast(t('標籤已更新為「{name}」', { name: updated.name }), 'info', translateServerError(updated.syncError))
      } else {
        pushToast(t('標籤已更新為「{name}」', { name: updated.name }), 'success')
      }
      void refreshLabels()
      return true
    } catch (err) {
      pushToast(t('更新標籤失敗'), 'error', translateServerError((err as Error).message))
      return false
    }
  }

  async function handleDeleteLabel(label: LabelInfo): Promise<boolean> {
    const ok = await confirmDialog({
      title: t('刪除標籤'),
      message: t('刪除標籤「{name}」？將從 {units}移除這個標記，郵件本身不會被刪除。', { name: label.name, units: unitCount(displayMode, displayMode === 'single' ? (label.emailTotal ?? label.total) : label.total) }),
      confirmLabel: t('刪除標籤'),
      danger: true
    })
    if (!ok) return false
    if (bulkBusy) {
      pushToast(t('上一項操作處理中，請稍候'), 'info')
      return false
    }
    startBulkProgress(
      'deleteLabel',
      displayMode === 'single' ? (label.emailTotal ?? label.total) : label.total,
      label.name
    )
    try {
      const result = await api.deleteLabel(label.id)
      if (boot) boot = { ...boot, labels: boot.labels.filter((l) => l.id !== label.id) }
      if (activeLabel === label.id) selectFolder('inbox')
      await refreshAll({ closeIfMissing: false })
      pushToast(
        t('已刪除標籤「{name}」', { name: label.name }),
        'info',
        translateServerError(result.syncError ?? '') ||
          t('已從 {units}移除標記，郵件未刪除', { units: unitCount(displayMode, displayMode === 'single' ? result.affectedEmails : result.affectedThreads) })
      )
      return true
    } catch (err) {
      pushToast(
        t('刪除標籤「{name}」失敗（影響 {units}）', { name: label.name, units: unitCount(displayMode, displayMode === 'single' ? (label.emailTotal ?? label.total) : label.total) }),
        'error',
        translateServerError((err as Error).message)
      )
      return false
    } finally {
      endBulkProgress()
    }
  }

// ---------- Server folder management ----------
  let serverFolders = $state<ImapFolderInfo[]>([])
  let serverFoldersLoading = $state(false)
  let serverFoldersError = $state('')
  let folderBusy = $state(false)
  const folderDelimiter = $derived(
    serverFolders.find((f) => f.delimiter)?.delimiter ||
      boot?.folders.find((f) => f.delimiter)?.delimiter ||
      '/'
  )

  interface FolderContextState {
    x: number
    y: number
    folder: SidebarFolderRef
  }
  interface ThreadContextState {
    x: number
    y: number
    thread: ThreadSummary
  }
  let folderContext = $state<FolderContextState | null>(null)
  let threadContext = $state<ThreadContextState | null>(null)
  let moveMenu = $state<{
    anchor: HTMLElement | null
    point: { x: number; y: number } | null
    threadIds: string[]
    summaries: ThreadSummary[]
  } | null>(null)
  let parentMenu = $state<{ path: string; point: { x: number; y: number } } | null>(null)
  let nameDialog = $state<
    | { mode: 'create'; parentPath: string | null }
    | { mode: 'rename'; path: string }
    | null
  >(null)

  /** Null on failure, so callers that need trustworthy stats can abort. */
  async function loadServerFolders(): Promise<ImapFolderInfo[] | null> {
    serverFoldersLoading = true
    serverFoldersError = ''
    try {
      serverFolders = await api.imapFoldersSaved()
      return serverFolders
    } catch (err) {
      serverFoldersError = (err as Error).message
      return null
    } finally {
      serverFoldersLoading = false
    }
  }

  // The move menu's "current folder" comes from the threads being moved
  // (their latestFolder), not the browsed view — in label/starred/search
  // views the browsed folder says nothing about where the mail lives.
  // Mixed folders have no single current folder.
  const moveMenuCurrentLocalId = $derived.by(() => {
    const summaries = moveMenu?.summaries ?? []
    if (summaries.length === 0) return null
    const first = summaries[0].latestFolder
    return summaries.every((t) => t.latestFolder === first) ? first : null
  })

  function summariesFor(threadIds: string[]): ThreadSummary[] {
    return threadIds
      .map(
        (id) =>
          checkedSummaries.find((t) => t.id === id) ??
          threads.find((t) => t?.id === id) ??
          (readerSummary?.id === id ? readerSummary : null)
      )
      .filter((t): t is ThreadSummary => t !== null)
  }

  /** Move threads to an arbitrary folder; reader advances like archive. */
  async function performMoveToFolder(
    threadIds: string[],
    summaries: ThreadSummary[],
    targetPath: string | null,
    targetLocalId: string | null,
    targetLabel: string
  ) {
    if (threadIds.length === 0) return
    if (bulkBusy || folderBusy) {
      pushToast(t('上一項操作處理中，請稍候'), 'info')
      return
    }
    const { emailIds, unresolvedIds } = resolveEmailIds(threadIds, summaries)
    if (unresolvedIds.length > 0 || emailIds.length === 0) {
      pushToast(
        displayMode === 'single' ? t('選取的郵件資料已過期，無法確認要搬移的郵件') : t('選取的對話資料已過期，無法確認要搬移的郵件'),
        'error',
        t('請重新整理清單後再選取一次')
      )
      return
    }
    const openedAffected = selectedThreadId !== null && threadIds.includes(selectedThreadId)
    const removesOpened =
      openedAffected &&
      moveRemovesOpened(targetLocalId, {
        folder: activeFolder,
        viewFilter,
        activeLabel,
        searchActive: Boolean(debouncedQuery)
      })
    const neighbour = removesOpened
      ? nextThreadCandidate(threads, selectedThreadId, threadIds)
      : null
    startBulkProgress('move', threadIds.length, targetLabel)
    try {
      const result = await api.moveToFolder(emailIds, targetPath, targetLocalId, actionSourceFolder())
      const errors = [...(result.errors ?? []), ...(result.syncErrors ?? [])]
      // Moving into trash legitimately skips mail already there.
      const outcome = bulkOutcome(
        targetLocalId === 'trash' ? 'trash' : 'move',
        emailIds.length,
        result.updated,
        result.deleted?.length ?? 0,
        errors.length
      )
      if (outcome !== 'success') {
        // Keep selection + reader put (same rule as performBulk): a
        // zero/partial move must not look like everything moved.
        await refreshAll({ closeIfMissing: false })
        reconcileSelectionSummaries()
        const partialGroups = undoGroups(threadIds, summaries, targetLocalId ?? undefined)
        const partialCovered = partialGroups.reduce((sum, g) => sum + g.emailIds.length, 0)
        pushToast(
          outcome === 'failed'
            ? t('搬移未完成，{n} 封郵件保留原位置', { n: emailIds.length })
            : t('只有 {done}／{total} 封已搬移，其餘保留原位置', { done: Math.min(result.updated, emailIds.length), total: emailIds.length }),
          'error',
          [
            result.errors?.[0] ? t('本機：{error}', { error: translateServerError(result.errors[0]) }) : '',
            result.syncErrors?.[0] ? t('伺服器同步：{error}', { error: translateServerError(result.syncErrors[0]) }) : ''
          ]
            .filter(Boolean)
            .join(t('；')) || t('請重新整理後再試一次'),
          undefined,
          result.updated > 0 && partialGroups.length > 0 && partialCovered >= emailIds.length
            ? { label: t('復原已搬移的部分'), run: () => undoMove(partialGroups, threadIds.length) }
            : undefined
        )
        void loadServerFolders()
        return
      }
      setChecked(checkedSummaries.filter((t) => !threadIds.includes(t.id)))
      await refreshAll({ closeIfMissing: false })
      if (removesOpened && selectedThreadId !== null && threadIds.includes(selectedThreadId)) {
        if (neighbour) {
          setChecked(singleSelection(neighbour))
          const neighbourIndex = threads.findIndex((t) => t?.id === neighbour.id)
          if (neighbourIndex !== -1) setSelectionAnchor(neighbourIndex, neighbour.id)
          selectThread(neighbour)
        } else closeReader()
      }
      const moveGroups = undoGroups(threadIds, summaries, targetLocalId ?? undefined)
      const moveCovered = moveGroups.reduce((sum, g) => sum + g.emailIds.length, 0)
      pushToast(
        t('已將 {n} 封郵件移至「{folder}」', { n: result.updated, folder: targetLabel }),
        'success',
        result.addedToSync
          ? t('目標資料夾原本未同步，已自動加入同步清單並完成首次同步')
          : result.serverMoved
            ? t('已同步搬移伺服器上的郵件，標籤與已讀/星號不受影響')
            : undefined,
        undefined,
        moveGroups.length > 0 && moveCovered >= emailIds.length
          ? { label: t('復原'), run: () => undoMove(moveGroups, threadIds.length) }
          : undefined
      )
      void loadServerFolders()
    } catch (err) {
      await refreshAll({ closeIfMissing: false })
      reconcileSelectionSummaries()
      pushToast(
        t('搬移失敗，{units}保留原位置', { units: unitCount(displayMode, threadIds.length) }),
        'error',
        translateServerError((err as Error).message)
      )
    } finally {
      endBulkProgress()
    }
  }

  function openMoveMenu(
    anchor: HTMLElement | null,
    point: { x: number; y: number } | null,
    threadIds: string[],
    summaries: ThreadSummary[]
  ) {
    if (threadIds.length === 0) {
      pushToast(displayMode === 'single' ? t('先點選或選取要搬移的郵件') : t('先點選一封郵件，或選取要搬移的對話'), 'info')
      return
    }
    moveMenu = { anchor, point, threadIds, summaries }
    void loadServerFolders()
  }

  function handleMoveFromBar(anchor: HTMLElement) {
    openMoveMenu(anchor, null, actionTargets.ids, targetSummaries)
  }

  function handleDropThreads(target: SidebarFolderRef, threadIds: string[]) {
    const summaries = summariesFor(threadIds)
    if (
      summaries.length > 0 &&
      summaries.every((t) => t.latestFolder === target.localId)
    ) {
      pushToast(t('郵件已經在這個資料夾裡了'), 'info')
      return
    }
    const label =
      target.path ??
      boot?.folders.find((f) => f.id === target.localId)?.imapName ??
      target.localId
    void performMoveToFolder(threadIds, summaries, target.path, target.localId, label)
  }

  async function doCreateFolder(parentPath: string | null, name: string): Promise<boolean> {
    const result = await api.createFolder(parentPath, name)
    await refreshAll({ closeIfMissing: false })
    void loadServerFolders()
    pushToast(translateServerError(result.message), 'success')
    return true
  }

  async function doRenameFolder(path: string, newPath: string): Promise<boolean> {
    const result = await api.renameFolder(path, newPath)
    // Keep viewing the same folder under its new path.
    if (activeFolder.startsWith('imap:')) {
      const current = activeFolder.slice('imap:'.length)
      const rewritten = rewritePathPrefix(current, path, newPath, folderDelimiter)
      if (rewritten) activeFolder = `imap:${rewritten}`
    }
    await refreshAll({ closeIfMissing: false })
    void loadServerFolders()
    pushToast(translateServerError(result.message), 'success')
    return true
  }

  function handleDropFolder(sourcePath: string, targetParentPath: string | null) {
    if (folderBusy) return
    const currentParent = parentPath(sourcePath, folderDelimiter)
    if ((currentParent ?? null) === (targetParentPath ?? null)) {
      pushToast(t('資料夾已經在這個位置了'), 'info')
      return
    }
    if (targetParentPath && isInSubtree(targetParentPath, sourcePath, folderDelimiter)) {
      pushToast(t('不能把資料夾搬到它自己的子資料夾底下'), 'error')
      return
    }
    const newPath = joinPath(
      targetParentPath,
      leafName(sourcePath, folderDelimiter),
      folderDelimiter
    )
    folderBusy = true
    doRenameFolder(sourcePath, newPath)
      .catch((err) => pushToast(t('搬移資料夾失敗'), 'error', translateServerError((err as Error).message)))
      .finally(() => (folderBusy = false))
  }

  async function handleDeleteFolder(ref: SidebarFolderRef) {
    if (!ref.path || folderBusy) return
    // Claim the busy flag up front: loading stats + the confirm dialog
    // are part of the operation, and a second delete must not slip in.
    folderBusy = true
    try {
      const folders = await loadServerFolders()
      if (!folders) {
        // Without trustworthy subtree stats the confirm would show
        // "0 messages" for a folder that may hold mail. Abort instead.
        pushToast(
          t('無法讀取伺服器資料夾統計，已取消刪除'),
          'error',
          translateServerError(serverFoldersError) || t('請確認連線後再試一次')
        )
        return
      }
      const stats = subtreeStats(folders, ref.path, folderDelimiter)
      if (stats.folders === 0) {
        pushToast(
          t('在伺服器上找不到這個資料夾，已取消刪除'),
          'error',
          t('資料夾清單可能已過期，請重新整理後再試一次')
        )
        return
      }
      const ok = await confirmDialog({
        title: t('刪除伺服器資料夾'),
        message: t(
          '確定要刪除伺服器資料夾「{path}」嗎？\n\n・子資料夾：{children} 個（會一併刪除）\n・伺服器上的郵件：共 {messages} 封，將從伺服器永久刪除，無法復原\n・本機只存在這個資料夾的郵件副本也會一併移除；同時存在其他資料夾的郵件不受影響',
          { path: ref.path, children: stats.children, messages: stats.messages }
        ),
        confirmLabel: t('刪除資料夾'),
        danger: true
      })
      if (!ok) return
      const result = await api.deleteFolder(ref.path)
      if (
        activeFolder.startsWith('imap:') &&
        isInSubtree(activeFolder.slice('imap:'.length), ref.path, folderDelimiter)
      ) {
        selectFolder('inbox')
      }
      await refreshAll({ closeIfMissing: false })
      void loadServerFolders()
      pushToast(translateServerError(result.message), 'success')
    } catch (err) {
      pushToast(t('刪除資料夾失敗'), 'error', translateServerError((err as Error).message))
      await refreshAll({ closeIfMissing: false })
    } finally {
      folderBusy = false
    }
  }

  function folderContextItems(ref: SidebarFolderRef): ContextMenuItem[] {
    const isStarred = ref.localId === 'starred'
    const isSpecial = !ref.custom
    const protectedReason = isStarred
      ? t('不是伺服器資料夾')
      : isSpecial
        ? t('系統資料夾')
        : !ref.exists
          ? t('伺服器上不存在')
          : undefined
    return [
      {
        id: 'create-child',
        label: t('新增子資料夾'),
        disabled: isStarred || !ref.path,
        reason: isStarred ? t('不是伺服器資料夾') : !ref.path ? t('資料夾尚未建立') : undefined
      },
      {
        id: 'rename',
        label: t('重新命名'),
        disabled: Boolean(protectedReason),
        reason: protectedReason
      },
      {
        id: 'move',
        label: t('搬移到…'),
        disabled: Boolean(protectedReason),
        reason: protectedReason
      },
      {
        id: 'delete',
        label: t('刪除資料夾'),
        danger: true,
        separatorBefore: true,
        disabled: Boolean(protectedReason),
        reason: protectedReason
      }
    ]
  }

  function handleFolderContextPick(id: string) {
    const ctx = folderContext
    folderContext = null
    if (!ctx || folderBusy) return
    const ref = ctx.folder
    if (id === 'create-child' && ref.path) {
      nameDialog = { mode: 'create', parentPath: ref.path }
    } else if (id === 'rename' && ref.path) {
      nameDialog = { mode: 'rename', path: ref.path }
    } else if (id === 'move' && ref.path) {
      parentMenu = { path: ref.path, point: { x: ctx.x, y: ctx.y } }
      void loadServerFolders()
    } else if (id === 'delete') {
      void handleDeleteFolder(ref)
    }
  }

  function threadContextItems(thread: ThreadSummary): ContextMenuItem[] {
    const inSelection = selectedIds.includes(thread.id) && selectedIds.length > 1
    const count = inSelection ? selectedIds.length : 1
    const qa = threadQuickActions(summaryFolders(thread))
    const items: ContextMenuItem[] = [
      { id: 'move-to', label: count > 1 ? t('移動 {units}到資料夾…', { units: unitCount(displayMode, count) }) : t('移動到資料夾…') }
    ]
    if (qa.archiveAction) {
      items.push({ id: qa.archiveAction, label: qa.archiveLabel, separatorBefore: true })
    }
    if (qa.canJunk) items.push({ id: 'junk', label: t('回報為垃圾郵件') })
    if (qa.canMarkReadToggle) {
      items.push({
        id: thread.unread ? 'markRead' : 'markUnread',
        label: thread.unread ? t('標示為已讀') : t('標示為未讀')
      })
    }
    if (qa.canStar) {
      items.push({ id: thread.starred ? 'unstar' : 'star', label: thread.starred ? t('移除星號') : t('加上星號') })
    }
    items.push({ id: qa.deleteAction, label: qa.deleteLabel, danger: true, separatorBefore: true })
    return items
  }

  function handleThreadContextPick(id: string) {
    const ctx = threadContext
    threadContext = null
    if (!ctx) return
    const thread = ctx.thread
    const inSelection = selectedIds.includes(thread.id)
    const threadIds = inSelection ? [...selectedIds] : [thread.id]
    const summaries = inSelection ? checkedSummaries : [thread]
    if (id === 'move-to') {
      openMoveMenu(null, { x: ctx.x, y: ctx.y }, threadIds, summaries)
    } else {
      void performBulk(threadIds, summaries[0] ?? null, id as BulkAction, undefined, {
        consumeSelection: inSelection
      })
    }
  }

  // ---------- Pane layout (collapse + drag widths, persisted) ----------
  function toggleSidebar() {
    if (window.innerWidth <= 980) {
      sidebarOpen = !sidebarOpen
    } else {
      panePrefs = { ...panePrefs, collapsed: !panePrefs.collapsed }
    }
  }

  function startPaneDrag(kind: 'sidebar' | 'list', event: PointerEvent) {
    if (event.button !== 0) return
    event.preventDefault()
    const startX = event.clientX
    const startW = kind === 'sidebar' ? panePrefs.sidebarW : panePrefs.listW
    const wasCollapsed = panePrefs.collapsed
    document.documentElement.classList.add('pane-dragging')
    const move = (ev: PointerEvent) => {
      const dx = ev.clientX - startX
      if (kind === 'sidebar') {
        if (wasCollapsed) {
          if (dx > 28) panePrefs = { ...panePrefs, collapsed: false, sidebarW: clampPane(64 + dx, 180, 420) }
          return
        }
        panePrefs = { ...panePrefs, sidebarW: clampPane(startW + dx, 180, 420) }
      } else {
        panePrefs = { ...panePrefs, listW: clampPane(startW + dx, 300, 720) }
      }
    }
    // pointercancel / window blur end the drag too — otherwise the
    // move listener and the dragging class leak and the pane keeps
    // following the mouse after the gesture is gone.
    const cleanup = () => {
      window.removeEventListener('pointermove', move)
      window.removeEventListener('pointerup', cleanup)
      window.removeEventListener('pointercancel', cleanup)
      window.removeEventListener('blur', cleanup)
      document.documentElement.classList.remove('pane-dragging')
    }
    window.addEventListener('pointermove', move)
    window.addEventListener('pointerup', cleanup)
    window.addEventListener('pointercancel', cleanup)
    window.addEventListener('blur', cleanup)
  }

  function paneHandleKeydown(kind: 'sidebar' | 'list', event: KeyboardEvent) {
    const delta = event.key === 'ArrowLeft' ? -12 : event.key === 'ArrowRight' ? 12 : 0
    if (!delta) return
    event.preventDefault()
    if (kind === 'sidebar') {
      panePrefs = { ...panePrefs, collapsed: false, sidebarW: clampPane(panePrefs.sidebarW + delta, 180, 420) }
    } else {
      panePrefs = { ...panePrefs, listW: clampPane(panePrefs.listW + delta, 300, 720) }
    }
  }

  function resetPane(kind: 'sidebar' | 'list') {
    if (kind === 'sidebar') {
      panePrefs = { ...panePrefs, collapsed: false, sidebarW: PANE_DEFAULTS.sidebarW }
    } else {
      panePrefs = { ...panePrefs, listW: PANE_DEFAULTS.listW }
    }
  }

  function handleToggleStar(thread: ThreadSummary) {
    void performBulk([thread.id], thread, thread.starred ? 'unstar' : 'star', undefined, { toast: false })
  }

  function handleQuickAction(thread: ThreadSummary, action: BulkAction) {
    const quiet = action === 'markRead' || action === 'markUnread'
    void performBulk([thread.id], thread, action, undefined, { toast: !quiet })
  }

  async function markAllRead() {
    if (totalThreads === 0) {
      pushToast(displayMode === 'single' ? t('目前沒有可標示的郵件') : t('目前沒有可標示的對話'), 'info')
      return
    }
    if (bulkBusy) {
      pushToast(t('上一項操作處理中，請稍候'), 'info')
      return
    }
    startBulkProgress('markAllRead', totalThreads)
    try {
      // Server-side over the whole filtered set, not just loaded pages.
      const result = await api.bulkQuery(currentParams(), 'markRead')
      await refreshAll({ closeIfMissing: false })
      const errors = result.errors ?? []
      if (errors.length > 0) {
        pushToast(
          result.updated > 0
            ? t('已將 {n} 封標示為已讀，但有 {failed} 封失敗', { n: result.updated, failed: errors.length })
            : t('全部標示已讀失敗，{n} 封未完成', { n: errors.length }),
          'error',
          translateServerError(errors[0])
        )
      } else {
        pushToast(
          result.updated > 0 ? t('已將 {n} 封郵件標示為已讀', { n: result.updated }) : t('目前篩選範圍沒有未讀郵件'),
          'info'
        )
      }
    } catch (err) {
      await refreshAll({ closeIfMissing: false })
      pushToast(
        t('全部標示已讀失敗（共 {units}）', { units: unitCount(displayMode, totalThreads) }),
        'error',
        translateServerError((err as Error).message)
      )
    } finally {
      endBulkProgress()
    }
  }

  async function manualRefresh() {
    if (refreshing) return
    // The refresh button must actually fetch mail: same POST /api/sync
    // path as the settings "立即同步收信" button. It used to only
    // reload the local vault list, so new server mail never appeared
    // until the user went to settings and synced there.
    if (!boot?.app.imapConfigured) {
      await refreshAll({ closeIfMissing: false, reloadDetail: Boolean(selectedThreadId) })
      if (connection === 'online') {
        pushToast(t('信箱已重新整理'), 'info', displayMode === 'single' ? t('清單、統計與目前郵件都是最新狀態') : t('清單、統計與目前對話都是最新狀態'))
      } else {
        pushToast(t('無法連線到 WebMailA 後端'), 'error', translateServerError(listError))
      }
      return
    }
    refreshing = true
    const controller = new AbortController()
    let timedOut = false
    const timeoutTimer = setTimeout(() => {
      timedOut = true
      controller.abort()
    }, SYNC_WAIT_TIMEOUT_MS)
    try {
      const report = await api.sync(controller.signal)
      await refreshAll({ closeIfMissing: false, reloadDetail: Boolean(selectedThreadId) })
      if (report.errors && report.errors.length > 0) {
        pushToast(t('本機清單已重新整理，但伺服器同步仍失敗'), 'error', translateServerError(report.errors[0]), undefined, {
          label: t('開啟帳號設定'),
          run: () => { settingsOpen = true }
        })
      } else {
        const addedText =
          (report.added > 0 ? t('新增 {n} 封郵件', { n: report.added }) : t('沒有新郵件')) +
          (report.backfilled ? t('，補抓舊信 {n} 封', { n: report.backfilled }) : '')
        pushToast(
          t('同步完成：{added}', { added: addedText }),
          'success',
          t('{folders} 個資料夾共 {total} 封，檢查 {fetched} 封，略過 {skipped} 封已存在郵件', {
            folders: report.folders?.length ?? 1,
            total: report.totalInMailbox,
            fetched: report.fetched,
            skipped: report.skipped
          })
        )
      }
    } catch (err) {
      await refreshAll({ closeIfMissing: false, reloadDetail: Boolean(selectedThreadId) })
      if (timedOut) {
        pushToast(t('同步等待逾時'), 'info', t(syncTimeoutMessage(Math.round(SYNC_WAIT_TIMEOUT_MS / 1000))))
      } else {
        pushToast(t('同步郵件失敗'), 'error', translateServerError((err as Error).message), undefined, {
          label: t('開啟帳號設定'),
          run: () => { settingsOpen = true }
        })
      }
    } finally {
      clearTimeout(timeoutTimer)
      refreshing = false
    }
  }

  // ---------- Account / IMAP / SMTP settings ----------
  async function handleSettingsSaved(settings: SettingsPublic) {
    if (!boot) return
    boot = {
      ...boot,
      account: {
        name: settings.name || boot.account.name,
        email: settings.email || boot.account.email
      },
      app: {
        ...boot.app,
        imapConfigured: settings.imapConfigured,
        smtpConfigured: settings.smtpConfigured
      }
    }
    const seq = bootGate.next()
    try {
      const data = await api.bootstrap()
      if (bootGate.isCurrent(seq)) boot = data
    } catch {
      // keep the optimistic update when the backend hiccups
    }
  }

  async function handleMailSynced(_report: SyncReport) {
    await refreshAll({ closeIfMissing: false, reloadDetail: Boolean(selectedThreadId) })
  }

  // ---------- Composer ----------
  function formatRecipient(c: Contact): string {
    return c.name ? `${c.name} <${c.email}>` : c.email
  }

  function replyTargets(source: Email, all: boolean): { to: string[]; cc: string[] } {
    const me = accountEmail.toLowerCase()
    const to: string[] = []
    const cc: string[] = []
    const seen = new Set<string>()
    const add = (c: Contact, list: string[]) => {
      const email = c.email?.trim()
      if (!email) return
      const key = email.toLowerCase()
      if (key === me || seen.has(key)) return
      seen.add(key)
      list.push(formatRecipient(c))
    }
    const senders =
      source.replyTo && source.replyTo.length > 0
        ? source.replyTo
        : source.fromAll && source.fromAll.length > 1
          ? source.fromAll
          : [source.from]
    if (!all) {
      senders.forEach((c) => add(c, to))
      if (to.length === 0) source.to.forEach((c) => add(c, to))
      return { to, cc: [] }
    }
    senders.forEach((c) => add(c, to))
    source.to.forEach((c) => add(c, to))
    source.cc.forEach((c) => add(c, cc))
    if (to.length === 0) source.to.forEach((c) => add(c, to))
    return { to, cc }
  }

  function openCompose(to?: string) {
    paletteOpen = false
    sidebarOpen = false
    compose = {
      key: ++composeSeq,
      mode: 'new',
      initialTo: to ? [to] : [],
      initialCc: [],
      initialBcc: [],
      initialSubject: '',
      initialBody: '',
      replyToThreadId: null,
      replyToEmailId: null,
      draftId: null,
      initialAttachments: []
    }
  }

  async function startReply(source: Email, kind: 'reply' | 'replyAll' | 'forward') {
    sidebarOpen = false
    const targets = kind === 'forward' ? { to: [], cc: [] } : replyTargets(source, kind === 'replyAll')
    let body = kind === 'forward' ? buildForwardBody(source) : buildReplyBody(source)
    let initialAttachments: Attachment[] = []
    if (kind === 'forward' && source.attachments.length > 0) {
      // General forward carries attachments as staged copies the
      // user can remove in compose; inline cid images are rewritten
      // to the staged upload URLs so they send as CID parts again.
      const staged: Attachment[] = []
      const failures: string[] = []
      for (const att of source.attachments) {
        try {
          const info = await api.stageAttachment(source.id, att.id)
          staged.push({ ...info, contentId: att.contentId ?? null })
          body = body
            .split(`/api/emails/${source.id}/attachments/${att.id}`)
            .join(`/api/uploads/${info.id}`)
        } catch (err) {
          failures.push(t('{name}：{error}', { name: att.name, error: translateServerError((err as Error).message) }))
        }
      }
      initialAttachments = staged
      if (failures.length > 0) {
        pushToast(
          t('有 {n} 個附件無法帶入轉寄', { n: failures.length }),
          'error',
          failures.join(t('；'))
        )
      }
    }
    compose = {
      key: ++composeSeq,
      mode: kind,
      initialTo: targets.to,
      initialCc: kind === 'replyAll' ? targets.cc : [],
      initialBcc: [],
      initialSubject: kind === 'forward' ? forwardSubject(source.subject) : replySubject(source.subject),
      initialBody: body,
      replyToThreadId: kind === 'forward' ? null : source.threadId,
      replyToEmailId: kind === 'forward' ? null : source.id,
      draftId: null,
      initialAttachments
    }
  }

  function editDraft(email: Email) {
    sidebarOpen = false
    compose = {
      key: ++composeSeq,
      mode: 'draft',
      initialTo: email.to.map(formatRecipient),
      initialCc: email.cc.map(formatRecipient),
      initialBcc: email.bcc.map(formatRecipient),
      initialSubject: email.subject === '（無主旨）' || email.subject === t('（無主旨）') ? '' : email.subject,
      initialBody: email.bodyMd,
      replyToThreadId: null,
      replyToEmailId: null,
      draftId: email.id,
      initialAttachments: email.attachments ?? []
    }
  }

  async function handleSent(result: { id: string; threadId: string }, mode: ComposeMode) {
    compose = null
    const wasDraftEdit = mode === 'draft'
    await refreshAll({ closeIfMissing: wasDraftEdit || activeFolder === 'drafts' })
    if (selectedThreadId && selectedThreadId === result.threadId) {
      await reloadThreadDetail(result.threadId)
    }
  }

  async function handleComposeClosed(info: { draftSaved: boolean }) {
    compose = null
    if (info.draftSaved) {
      await refreshAll({ closeIfMissing: false })
      if (selectedThreadId) await reloadThreadDetail(selectedThreadId)
    }
  }

  // ---------- Attachment viewer / OnlyOffice ----------
  function handleViewAttachment(emailId: string, attachment: Attachment) {
    office = null
    viewer = {
      key: ++viewerSeq,
      emailId,
      attachment,
      url: attachmentUrl(emailId, attachment.id),
      downloadUrl: attachmentUrl(emailId, attachment.id, true)
    }
  }

  function handleViewerOpenOffice(emailId: string, attachment: Attachment, mode: 'edit' | 'view') {
    viewer = null
    office = { emailId, attachment, mode }
  }

  function handleOpenOffice(emailId: string, attachment: Attachment, mode: 'edit' | 'view') {
    viewer = null
    office = { emailId, attachment, mode }
  }

  async function handleDownload(emailId: string, attachment: Attachment) {
    try {
      await downloadAttachment(emailId, attachment.id, attachment.name)
      pushToast(t('已下載附件'), 'success', attachment.name)
    } catch (err) {
      pushToast(t('下載附件失敗'), 'error', translateServerError((err as Error).message))
    }
  }

  async function handleOfficeClose() {
    office = null
    await refreshAll({ closeIfMissing: false })
    if (selectedThreadId) await reloadThreadDetail(selectedThreadId)
  }

  // ---------- Keyboard shortcuts ----------
  function isTypingTarget(target: EventTarget | null): boolean {
    const el = target as HTMLElement | null
    if (!el) return false
    if (el.isContentEditable) return true
    const tag = el.tagName
    if (tag === 'TEXTAREA' || tag === 'SELECT') return true
    if (tag === 'INPUT') {
      const type = (el as HTMLInputElement).type.toLowerCase()
      // Checkboxes/radios/buttons keep focus after clicking, but that should not
      // disable single-key shortcuts such as J/K/E/#.
      return !['checkbox', 'radio', 'button', 'submit', 'reset', 'file', 'range', 'color'].includes(type)
    }
    return false
  }

  // J/K and arrow-key moves are serialized through a pending queue:
  // rapid presses accumulate instead of racing page loads (two
  // concurrent moves would both compute the same target from the
  // same selection, and the slower load could land last). Entries are
  // relative deltas (J/K/arrows ±1, PageUp/PageDown ±10) or absolute
  // jumps (Home/End).
  type MoveStep = { delta: number } | { index: number }
  let moveQueue: MoveStep[] = []
  let moveRunning = false

  function moveSelection(delta: number) {
    moveQueue.push({ delta })
    void runMoveQueue()
  }

  function jumpSelection(index: number) {
    moveQueue.push({ index })
    void runMoveQueue()
  }

  async function runMoveQueue() {
    if (moveRunning) return
    moveRunning = true
    const key = resetKey
    try {
      while (moveQueue.length > 0) {
        if (key !== resetKey) {
          moveQueue = []
          break
        }
        const step = moveQueue.shift()!
        await moveSelectionOnce(step, key)
      }
    } finally {
      moveRunning = false
    }
  }

  async function moveSelectionOnce(step: MoveStep, key: string) {
    if (totalThreads === 0) return
    const startSelectedId = selectedThreadId
    const idx = selectedThreadId ? threads.findIndex((t) => t?.id === selectedThreadId) : -1
    const next =
      'index' in step
        ? Math.min(totalThreads - 1, Math.max(0, step.index))
        : idx === -1
          ? step.delta > 0
            ? 0
            : totalThreads - 1
          : Math.min(totalThreads - 1, Math.max(0, idx + step.delta))
    if (!threads[next]) await loadRange(next, next + 1)
    // The view changed or the user clicked elsewhere while loading:
    // this queued step no longer applies.
    if (key !== resetKey || selectedThreadId !== startSelectedId) return
    const target = threads[next]
    if (target) {
      // J/K is single-select follow, like arrow keys in a file manager:
      // the selection set becomes the row moved to, so a following
      // Ctrl+click extends from there. (This does drop a Ctrl-built
      // multi-selection; Esc / plain click behave the same way.)
      setSelectionAnchor(next, target.id)
      setChecked(singleSelection(target))
      selectThread(target)
    }
  }

  function openSelectedFromKeyboard() {
    if (!selectedThreadId) {
      const index = threads.findIndex((t) => t !== null)
      const first = index === -1 ? null : threads[index]
      if (first) {
        setSelectionAnchor(index, first.id)
        setChecked(singleSelection(first))
        selectThread(first)
      }
      return
    }
    // Re-sync the selection set to the opened thread (e.g. after Esc
    // cleared it) so Enter means "this one, selected and open".
    const summary = currentSummary()
    if (summary) setChecked(singleSelection(summary))
    if (!threadLoading && (!threadDetail || threadDetail.id !== selectedThreadId)) {
      if (summary) selectThread(summary)
    }
  }

  function noTargetToast() {
    pushToast(displayMode === 'single' ? t('先點選或選取要處理的郵件') : t('先點選一封郵件，或選取要處理的對話'), 'info')
  }

  function archiveSelected() {
    if (actionTargets.mode === 'none') return noTargetToast()
    if (targetCaps.canRestoreToInbox) {
      void performBulk(actionTargets.ids, targetSummaries[0] ?? null, 'inbox', undefined, {
        consumeSelection: actionTargets.mode === 'checked'
      })
    } else if (targetCaps.canArchive) {
      void performBulk(actionTargets.ids, targetSummaries[0] ?? null, 'archive', undefined, {
        consumeSelection: actionTargets.mode === 'checked'
      })
    } else {
      pushToast(targetCaps.archiveReason, 'info')
    }
  }

  function trashSelected() {
    if (actionTargets.mode === 'none') return noTargetToast()
    if (targetCaps.canDeletePermanently) {
      void performBulk(actionTargets.ids, targetSummaries[0] ?? null, 'delete', undefined, {
        consumeSelection: actionTargets.mode === 'checked'
      })
    } else if (targetCaps.canTrash) {
      void performBulk(actionTargets.ids, targetSummaries[0] ?? null, 'trash', undefined, {
        consumeSelection: actionTargets.mode === 'checked'
      })
    } else {
      pushToast(displayMode === 'single' ? t('選取的郵件來自不同資料夾，不能一起刪除；請分開處理') : t('選取的對話來自不同資料夾，不能一起刪除；請分開處理'), 'info')
    }
  }

  function toggleStarSelected() {
    if (actionTargets.mode === 'none') return noTargetToast()
    if (!targetCaps.canStar) return pushToast(t('草稿不能加星號'), 'info')
    void performBulk(
      actionTargets.ids,
      targetSummaries[0] ?? null,
      targetCaps.allStarred ? 'unstar' : 'star',
      undefined,
      { toast: actionTargets.mode === 'checked', consumeSelection: actionTargets.mode === 'checked' }
    )
  }

  function toggleUnreadSelected() {
    if (actionTargets.mode === 'none') return noTargetToast()
    const action: BulkAction = targetCaps.canMarkRead ? 'markRead' : 'markUnread'
    void performBulk(actionTargets.ids, targetSummaries[0] ?? null, action, undefined, {
      toast: actionTargets.mode === 'checked',
      consumeSelection: actionTargets.mode === 'checked'
    })
  }

  async function replySelected(kind: 'reply' | 'replyAll' | 'forward') {
    const targetId = replyTarget.id
    if (!targetId) {
      pushToast(replyTarget.reason ?? t('先點選一封郵件，才能回覆或轉寄'), 'info')
      return
    }
    let detail: ThreadDetail | null = null
    if (targetId === selectedThreadId) {
      detail = await ensureDetail(targetId)
    } else {
      // Checked-but-not-opened target: fetch without disturbing the
      // reader's detail sequence/state.
      try {
        detail = await api.getThread(targetId, displayMode)
      } catch (err) {
        pushToast(displayMode === 'single' ? t('無法載入郵件') : t('無法載入對話'), 'error', translateServerError((err as Error).message))
        return
      }
    }
    // Selection moved on while loading: do not reply to a stale target.
    if (!detail || replyTarget.id !== targetId) return
    const latest = detail.messages[detail.messages.length - 1]
    if (!latest) return
    if (latest.folder === 'drafts') {
      pushToast(t('這是草稿，不能回覆或轉寄，請先繼續編輯草稿'), 'info')
      return
    }
    startReply(latest, kind)
  }
  function handleGlobalKeydown(event: KeyboardEvent) {
    // A context menu / move menu / folder dialog owns the keyboard
    // while open: single-key shortcuts (J/K/E/#…) must not fire behind
    // it. Escape is left to the menu's own capture handler.
    if (folderContext || threadContext || moveMenu || parentMenu || nameDialog) {
      return
    }
    // Component-owned popovers/dialogs (label menu, label editor,
    // forward-original dialog) mark themselves with data-shortcut-shield:
    // single-key shortcuts must not fire behind them either — pressing
    // Delete with focus on a label option used to trash the opened mail.
    // Their own capture handlers still own Escape.
    if (document.querySelector('[data-shortcut-shield]')) return
    // IME composition owns the keyboard: candidate selection uses
    // arrows/Enter/Esc, none of which may trigger list shortcuts.
    if (isImeComposing(event)) return
    if (shortcutsOpen) {
      if (event.key === 'Escape' || event.key === '?') {
        event.preventDefault()
        shortcutsOpen = false
      }
      return
    }
    const mod = event.metaKey || event.ctrlKey
    if (mod && !event.altKey && event.key.toLowerCase() === 'k' && !compose && !office && !settingsOpen) {
      event.preventDefault()
      paletteOpen = !paletteOpen
      return
    }
    if (settingsOpen) return
    if (compose || office || viewer || paletteOpen) return
    if (mod && !event.altKey && event.key.toLowerCase() === 'a' && !isTypingTarget(event.target)) {
      event.preventDefault()
      // Union with the existing selection so checked threads on
      // unloaded pages survive select-all.
      if (loadedThreads.length > 0)
        setChecked(unionRangeSelection(checkedSummaries, loadedThreads))
      return
    }
    if (event.key === 'Escape') {
      if (isTypingTarget(event.target)) return
      if (sidebarOpen) {
        sidebarOpen = false
        return
      }
      if (selectedIds.length > 0) {
        event.preventDefault()
        clearChecked()
        return
      }
      if (selectedThreadId) {
        event.preventDefault()
        closeReader()
        return
      }
      if (searchQuery) {
        event.preventDefault()
        searchQuery = ''
      }
      return
    }
    // Enter/Space on a focused button or link must activate that control,
    // not trigger the global "open selected thread" shortcut.
    if (
      (event.key === 'Enter' || event.key === ' ') &&
      (event.target as HTMLElement | null)?.closest?.('button, a, select, [role="button"]')
    ) {
      return
    }
    if (mod || event.altKey) return
    if (isTypingTarget(event.target)) return
    if (
      event.repeat &&
      !['j', 'J', 'k', 'K', 'ArrowDown', 'ArrowUp', 'PageDown', 'PageUp'].includes(event.key)
    )
      return

    switch (event.key) {
      case '/':
        event.preventDefault()
        topBar?.focusSearch?.()
        break
      case 'c':
      case 'C':
        event.preventDefault()
        openCompose()
        break
      case 'g':
      case 'G':
        event.preventDefault()
        toggleLayout()
        break
      case '?':
        event.preventDefault()
        shortcutsOpen = true
        break
      case 'j':
      case 'J':
        event.preventDefault()
        void moveSelection(1)
        break
      case 'k':
      case 'K':
        event.preventDefault()
        void moveSelection(-1)
        break
      case 'ArrowDown':
        event.preventDefault()
        moveSelection(1)
        break
      case 'ArrowUp':
        event.preventDefault()
        moveSelection(-1)
        break
      case 'PageDown':
        event.preventDefault()
        moveSelection(10)
        break
      case 'PageUp':
        event.preventDefault()
        moveSelection(-10)
        break
      case 'Home':
        event.preventDefault()
        jumpSelection(0)
        break
      case 'End':
        event.preventDefault()
        jumpSelection(totalThreads - 1)
        break
      case 'Enter':
        event.preventDefault()
        openSelectedFromKeyboard()
        break
      case 'e':
      case 'E':
        event.preventDefault()
        archiveSelected()
        break
      case '#':
      case 'Delete':
      case 'Backspace':
        event.preventDefault()
        trashSelected()
        break
      case 'r':
      case 'R':
        event.preventDefault()
        void replySelected('reply')
        break
      case 'a':
      case 'A':
        event.preventDefault()
        void replySelected('replyAll')
        break
      case 's':
      case 'S':
        event.preventDefault()
        toggleStarSelected()
        break
      case 'u':
      case 'U':
        event.preventDefault()
        toggleUnreadSelected()
        break
      default:
        break
    }
  }

</script>

<ToastHost />
<ConfirmDialog />

{#if !boot && !bootError}
  <div class="boot-screen" role="status" aria-live="polite">
    <div class="boot-art">
      <BrandMark size={62} />
    </div>
    <h1>WebMail<span>A</span></h1>
    <p>{t('正在打開你的 Markdown 郵件庫…')}</p>
    <div class="boot-progress" aria-hidden="true"><span></span></div>
    <div class="boot-tags" aria-hidden="true">
      <span>{t('純 Markdown 儲存')}</span>
      <span>{t('虛擬清單／網格')}</span>
      <span>{t('OnlyOffice 整合')}</span>
    </div>
  </div>
{:else if !boot}
  <div class="boot-screen boot-error-screen" role="alert">
    <div class="boot-art error-art"><BrandMark size={56} /></div>
    <h1>WebMail<span>A</span></h1>
    <p class="boot-error-title">{t('無法連線到郵件後端')}</p>
    <p class="boot-error-detail">{translateServerError(bootError)}</p>
    <button type="button" class="btn btn-primary" onclick={retryBoot}>
      <RotateCw size={15} />
      {t('重試連線')}
    </button>
    <p class="boot-hint">{t('Web 版請確認 Axum 服務已啟動；桌面版會在背景自動啟動內嵌後端。')}</p>
  </div>
{:else}
  <div class="app">
    <div class="frame" style:--sidebar-w={`${sidebarWidth}px`}>
      <Sidebar
        folders={boot.folders}
        labels={boot.labels}
        appInfo={boot.app}
        activeFolder={activeFolder}
        activeLabel={activeLabel}
        open={sidebarOpen}
        collapsed={panePrefs.collapsed}
        onSelectFolder={selectFolder}
        onSelectLabel={selectLabel}
        onCompose={() => openCompose()}
        onClose={() => (sidebarOpen = false)}
        onToggleCollapsed={toggleSidebar}
        onFolderContextMenu={(folder, event) =>
          (folderContext = { x: event.clientX, y: event.clientY, folder })}
        onCreateFolder={(parentPath) => {
          if (folderBusy) return
          nameDialog = { mode: 'create', parentPath }
          void loadServerFolders()
        }}
        onDropThreads={handleDropThreads}
        onDropFolder={handleDropFolder}
        onCreateLabel={handleCreateLabel}
        onUpdateLabel={handleUpdateLabel}
        onDeleteLabel={handleDeleteLabel}
      />

      <button
        type="button"
        class="pane-handle"
        aria-label={t('拖拉調整左欄寬度（雙擊恢復預設，方向鍵微調）')}
        title={t('拖拉調整左欄寬度，雙擊恢復預設')}
        onpointerdown={(e) => startPaneDrag('sidebar', e)}
        ondblclick={() => resetPane('sidebar')}
        onkeydown={(e) => paneHandleKeydown('sidebar', e)}
      ></button>

      <div class="main-col">
        <TopBar
          bind:this={topBar}
          account={boot.account}
          appInfo={boot.app}
          bind:searchQuery
          {connection}
          {syncUi}
          onOpenPalette={() => (paletteOpen = true)}
          onOpenSidebar={toggleSidebar}
          sidebarExpanded={sidebarOpen || !panePrefs.collapsed}
          onOpenSettings={() => (settingsOpen = true)}
          onOpenNotification={(n) => void handleOpenNotification(n)}
        />

        <CommandBar
          labels={boot.labels}
          bind:layout
          bind:sort
          targetMode={actionTargets.mode}
          targetCount={actionTargets.ids.length}
          targetIsOpened={
            actionTargets.mode === 'checked' &&
            actionTargets.ids.length === 1 &&
            actionTargets.ids[0] === selectedThreadId
          }
          capabilities={targetCaps}
          replyTargetLabel={replyTarget.label}
          replyDisabledReason={replyTarget.reason}
          onReplyAction={(kind) => void replySelected(kind)}
          {labelStates}
          busy={bulkBusy}
          busyKind={bulkProgress?.kind ?? null}
          {refreshing}
          onBulk={handleBulkFromBar}
          onMoveTo={handleMoveFromBar}
          onCreateLabel={handleCreateLabel}
          onClearSelection={clearChecked}
          onCloseReader={() => {
            clearChecked()
            closeReader()
          }}
          onRefresh={() => void manualRefresh()}
        />

        {#if bulkProgress && shouldShowBulkStrip(bulkProgress, bulkNow)}
          <div
            class="bulk-progress-strip"
            role="status"
            aria-live="polite"
            aria-busy="true"
            data-testid="bulk-progress"
          >
            <RotateCw size={15} class="spinning" />
            <span class="bulk-progress-text">
              {bulkProgressText(bulkProgress, displayMode, bulkNow)}
            </span>
            <div class="bulk-progress-track" aria-hidden="true"><span></span></div>
          </div>
        {/if}

        {#if boot.vaultHealth && boot.vaultHealth.warnings.length > 0 && !vaultWarningsDismissed}
          <div class="offline-strip vault-strip" role="alert">
            <CircleAlert size={15} />
            <span title={boot.vaultHealth.warnings.map((w) => translateServerError(w)).join('\n')}>
              {t('郵件庫警告：{warnings}', { warnings: boot.vaultHealth.warnings.map((w) => translateServerError(w)).join(t('；')) })}
            </span>
            <button type="button" onclick={() => (vaultWarningsDismissed = true)}>{t('知道了')}</button>
          </div>
        {/if}

        {#if listError}
          <div class="offline-strip" role="alert">
            <CircleAlert size={15} />
            <span>{t('無法載入郵件：{error}', { error: translateServerError(listError) })}</span>
            <button type="button" onclick={() => void manualRefresh()}>{t('重試')}</button>
          </div>
        {/if}

        <div class="workspace" class:has-reader={Boolean(selectedThreadId)} style:--list-w={`${panePrefs.listW}px`}>
          <MailListView
            {threads}
            total={totalThreads}
            loadedCount={loadedThreads.length}
            {scrollShift}
            onNeedRange={(start, end) => void loadRange(start, end)}
            loading={threadsLoading}
            {layout}
            {selectedThreadId}
            {selectedIds}
            folder={activeLabel ? 'all' : activeFolder}
            labelId={activeLabel}
            labels={boot.labels}
            query={debouncedQuery}
            {viewFilter}
            {categoryFilter}
            {resetKey}
            onRowClick={handleRowClick}
            onCheckboxClick={handleCheckboxClick}
            onRemoveLabel={handleRemoveLabel}
            onSelectAll={selectAll}
              onToggleStar={handleToggleStar}
            onQuickAction={handleQuickAction}
            onThreadContextMenu={(thread, event) =>
              (threadContext = { x: event.clientX, y: event.clientY, thread })}
            onFilterChange={handleFilterChange}
            onCategoryChange={handleCategoryChange}
            onClearFilters={clearFilters}
            onCompose={() => openCompose()}
            imapConfigured={boot.app.imapConfigured}
            onOpenSettings={() => (settingsOpen = true)}
            busy={bulkBusy}
          />

          <button
            type="button"
            class="pane-handle"
            aria-label={t('拖拉調整郵件列表寬度（雙擊恢復預設，方向鍵微調）')}
            title={t('拖拉調整郵件列表寬度，雙擊恢復預設')}
            onpointerdown={(e) => startPaneDrag('list', e)}
            ondblclick={() => resetPane('list')}
            onkeydown={(e) => paneHandleKeydown('list', e)}
          ></button>

          <ReaderPane
            thread={threadDetail}
            summary={readerSummary}
            loading={threadLoading}
            labels={boot.labels}
            appInfo={boot.app}
            {accountEmail}
            {accountName}
            onEditDraft={editDraft}
            onRemoveLabel={handleRemoveLabel}
            onViewAttachment={handleViewAttachment}
            onOpenOffice={handleOpenOffice}
            onDownload={handleDownload}
            onBack={closeReader}
            busy={bulkBusy}
            onCompose={() => openCompose()}
            searchQuery={debouncedQuery}
          />
        </div>
      </div>
    </div>

    {#if sidebarOpen}
      <button
        type="button"
        class="sidebar-scrim"
        aria-label={t('關閉導覽選單')}
        onclick={() => (sidebarOpen = false)}
      ></button>
    {/if}
  </div>

  {#if compose}
    {#key compose.key}
      <ComposeDrawer
        mode={compose.mode}
        initialTo={compose.initialTo}
        initialCc={compose.initialCc}
        initialBcc={compose.initialBcc}
        initialSubject={compose.initialSubject}
        initialBody={compose.initialBody}
        replyToThreadId={compose.replyToThreadId}
        replyToEmailId={compose.replyToEmailId}
        draftId={compose.draftId}
        initialAttachments={compose.initialAttachments}
        contacts={boot.contacts}
        appInfo={boot.app}
        onSent={handleSent}
        onClosed={handleComposeClosed}
      />
    {/key}
  {/if}

  {#if viewer}
    {#key viewer.key}
      <AttachmentViewerModal
        emailId={viewer.emailId}
        attachment={viewer.attachment}
        url={viewer.url}
        downloadUrl={viewer.downloadUrl}
        appInfo={boot.app}
        onOpenOffice={handleViewerOpenOffice}
        onClose={() => (viewer = null)}
      />
    {/key}
  {/if}

  {#if office}
    <OnlyOfficeModal
      emailId={office.emailId}
      attachment={office.attachment}
      mode={office.mode}
      appInfo={boot.app}
      onClose={() => void handleOfficeClose()}
    />
  {/if}

  {#if paletteOpen}
    <CommandPalette
      contacts={boot.contacts}
      view={layout}
      onClose={() => (paletteOpen = false)}
      onCompose={(to) => openCompose(to)}
      onToggleView={toggleLayout}
      onMarkAllRead={() => void markAllRead()}
      onRefresh={() => void manualRefresh()}
      onOpenSettings={() => {
        paletteOpen = false
        settingsOpen = true
      }}
      onShowShortcuts={() => {
        paletteOpen = false
        shortcutsOpen = true
      }}
    />
  {/if}

  {#if settingsOpen}
    <SettingsModal
      onClose={() => (settingsOpen = false)}
      onSaved={handleSettingsSaved}
      onSynced={handleMailSynced}
      onImported={() => void refreshAll({ closeIfMissing: false, reloadDetail: Boolean(selectedThreadId) })}
    />
  {/if}

  {#if folderContext}
    <ContextMenu
      items={folderContextItems(folderContext.folder)}
      x={folderContext.x}
      y={folderContext.y}
      onPick={handleFolderContextPick}
      onClose={() => (folderContext = null)}
    />
  {/if}

  {#if threadContext}
    <ContextMenu
      items={threadContextItems(threadContext.thread)}
      x={threadContext.x}
      y={threadContext.y}
      onPick={handleThreadContextPick}
      onClose={() => (threadContext = null)}
    />
  {/if}

  {#if moveMenu}
    <FolderTreeMenu
      folders={serverFolders}
      title={moveMenu.threadIds.length > 1
        ? t('移動 {units}到…', { units: unitCount(displayMode, moveMenu.threadIds.length) })
        : t('移動到資料夾…')}
      mode="move"
      currentLocalId={moveMenuCurrentLocalId}
      loading={serverFoldersLoading}
      error={translateServerError(serverFoldersError)}
      anchor={moveMenu.anchor}
      point={moveMenu.point}
      onPick={(path, info) => {
        const menu = moveMenu
        moveMenu = null
        if (menu && path) {
          void performMoveToFolder(
            menu.threadIds,
            menu.summaries,
            path,
            info?.localId ?? null,
            path
          )
        }
      }}
      onClose={() => (moveMenu = null)}
    />
  {/if}

  {#if parentMenu}
    <FolderTreeMenu
      folders={serverFolders}
      title={t('搬移「{path}」到…', { path: parentMenu.path })}
      mode="parent"
      excludeSubtreePath={parentMenu.path}
      currentParentPath={parentPath(parentMenu.path, folderDelimiter)}
      allowRoot
      loading={serverFoldersLoading}
      error={translateServerError(serverFoldersError)}
      point={parentMenu.point}
      onPick={(path) => {
        const menu = parentMenu
        parentMenu = null
        if (menu) handleDropFolder(menu.path, path)
      }}
      onClose={() => (parentMenu = null)}
    />
  {/if}

  {#if nameDialog}
    {#if nameDialog.mode === 'create'}
      {@const parent = nameDialog.parentPath}
      <FolderNameDialog
        title={t('新增伺服器資料夾')}
        subtitle={parent
          ? t('建立在「{parent}」底下，建立後自動加入同步。', { parent })
          : t('建立在根目錄，建立後自動加入同步。')}
        delimiter={folderDelimiter}
        submitLabel={t('建立')}
        validate={(name) =>
          folderPathExists(
            serverFolders,
            joinPath(parent, name, folderDelimiter),
            undefined,
            folderDelimiter
          )
            ? t('已經有同名資料夾')
            : null}
        onSubmit={(name) => doCreateFolder(parent, name)}
        onClose={() => (nameDialog = null)}
      />
    {:else}
      {@const path = nameDialog.path}
      <FolderNameDialog
        title={t('重新命名資料夾')}
        subtitle={t('目前路徑：{path}（子資料夾與郵件位置會跟著更新）', { path })}
        initialName={leafName(path, folderDelimiter)}
        delimiter={folderDelimiter}
        submitLabel={t('儲存')}
        validate={(name) => {
          const newPath = joinPath(parentPath(path, folderDelimiter), name, folderDelimiter)
          if (folderPathsEqual(newPath, path, folderDelimiter)) return t('新名稱與目前相同')
          return folderPathExists(serverFolders, newPath, path, folderDelimiter)
            ? t('已經有同名資料夾')
            : null
        }}
        onSubmit={(name) =>
          doRenameFolder(
            path,
            joinPath(parentPath(path, folderDelimiter), name, folderDelimiter)
          )}
        onClose={() => (nameDialog = null)}
      />
    {/if}
  {/if}

  {#if shortcutsOpen}
    <div
      class="shortcut-scrim"
      role="presentation"
      onclick={(e) => {
        if (e.target === e.currentTarget) shortcutsOpen = false
      }}
    >
      <section class="shortcut-modal" role="dialog" aria-modal="true" aria-label={t('鍵盤快捷鍵')} use:modalTrap={{ initialFocus: '.shortcut-close' }}>
        <header class="shortcut-head">
          <div class="shortcut-head-text">
            <span class="shortcut-head-icon"><Command size={16} strokeWidth={2.2} /></span>
            <div>
              <h2>{t('鍵盤快捷鍵')}</h2>
              <p>{displayMode === 'single' ? t('像 Hotmail 一樣快，但更順手。先按 J／K 選取郵件，再直接用單鍵操作。') : t('像 Hotmail 一樣快，但更順手。先按 J／K 選取對話，再直接用單鍵操作。')}</p>
            </div>
          </div>
          <button type="button" class="shortcut-close" onclick={() => (shortcutsOpen = false)} aria-label={t('關閉快捷鍵說明')}>
            <X size={17} />
          </button>
        </header>
        <div class="shortcut-grid scroll-area">
          {#each allHints as hint (hint.keys + hint.label)}
            <div class="shortcut-row">
              <span class="shortcut-keys">
                {#each hint.keys.split(' / ') as part, i (part + i)}
                  <kbd>{part}</kbd>
                {/each}
              </span>
              <span class="shortcut-label">{t(hint.label)}</span>
            </div>
          {/each}
        </div>
        <footer class="shortcut-foot">
          <span>{t('在輸入框內打字時，快捷鍵會自動暫停。')}</span>
          <span><kbd>Esc</kbd> {t('關閉')}</span>
        </footer>
      </section>
    </div>
  {/if}
{/if}

<svelte:window onkeydown={handleGlobalKeydown} />

<style>
  /* ---------- Boot / offline splash ---------- */
  .boot-screen {
    height: 100dvh;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    text-align: center;
    padding: 24px;
    animation: fade-in 0.35s var(--ease);
  }

  .boot-art {
    display: flex;
    align-items: center;
    justify-content: center;
    width: 108px;
    height: 108px;
    margin-bottom: 16px;
    border-radius: 32px;
    background: linear-gradient(160deg, rgba(var(--card-rgb), 0.92), rgba(var(--linen-rgb), 0.55));
    border: 1px solid rgba(255, 255, 255, 0.65);
    box-shadow:
      0 34px 64px -30px rgba(13, 30, 22, 0.55),
      inset 0 1px 0 rgba(255, 255, 255, 0.8);
    animation: drift 6s ease-in-out infinite;
  }

  .boot-art.error-art {
    animation: none;
  }

  .boot-screen h1 {
    margin: 0;
    font-family: var(--font-display);
    font-size: clamp(34px, 4vw, 44px);
    font-weight: 640;
    letter-spacing: -0.03em;
    color: var(--ink);
  }

  .boot-screen h1 span {
    color: var(--ember);
    font-style: italic;
    margin-left: 2px;
  }

  .boot-screen > p {
    margin: 10px 0 0;
    max-width: 460px;
    font-size: 14px;
    font-weight: 550;
    line-height: 1.7;
    color: var(--muted);
  }

  .boot-progress {
    width: min(240px, 64vw);
    height: 4px;
    margin-top: 22px;
    border-radius: 999px;
    overflow: hidden;
    background: rgba(var(--ink-rgb), 0.09);
  }

  .boot-progress span {
    display: block;
    width: 42%;
    height: 100%;
    border-radius: inherit;
    background: linear-gradient(90deg, var(--forest), var(--ember));
    animation: boot-slide 1.25s ease-in-out infinite;
  }

  @keyframes boot-slide {
    0% {
      transform: translateX(-110%);
    }
    100% {
      transform: translateX(270%);
    }
  }

  .boot-tags {
    display: flex;
    flex-wrap: wrap;
    justify-content: center;
    gap: 8px;
    margin-top: 24px;
  }

  .boot-tags span {
    display: inline-flex;
    align-items: center;
    height: 28px;
    padding: 0 12px;
    border-radius: 999px;
    font-size: 11px;
    font-weight: 650;
    color: var(--ink-3);
    background: rgba(var(--card-rgb), 0.55);
    border: 1px solid rgba(var(--ink-rgb), 0.08);
    backdrop-filter: blur(8px);
  }

  .boot-error-title {
    font-family: var(--font-display);
    font-size: 22px !important;
    font-weight: 640 !important;
    letter-spacing: -0.015em;
    color: var(--ink) !important;
    margin-top: 6px !important;
  }

  .boot-error-detail {
    padding: 8px 14px;
    border-radius: 10px;
    background: rgba(var(--rose-rgb), 0.09);
    border: 1px solid rgba(var(--rose-rgb), 0.16);
    color: var(--rose) !important;
    font-size: 12.5px !important;
    font-weight: 600 !important;
  }

  .boot-error-screen .btn {
    margin-top: 18px;
  }

  .boot-hint {
    margin-top: 18px !important;
    font-size: 11.5px !important;
    color: var(--faint) !important;
  }

  /* ---------- App shell ---------- */
  .app {
    position: relative;
    height: 100dvh;
    padding: 14px;
    overflow: hidden;
  }

  .frame {
    display: grid;
    grid-template-columns: var(--sidebar-w) 6px minmax(0, 1fr);
    width: 100%;
    height: 100%;
    border-radius: 26px;
    overflow: hidden;
    background: var(--surface);
    border: 1px solid rgba(255, 255, 255, 0.55);
    box-shadow:
      var(--shadow-lg),
      0 0 0 1px rgba(var(--ink-rgb), 0.05);
    animation: fade-up 0.42s var(--ease-out);
  }

  .main-col {
    display: flex;
    flex-direction: column;
    min-width: 0;
    min-height: 0;
    height: 100%;
  }

  .offline-strip {
    flex: none;
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 8px 16px;
    font-size: 12px;
    font-weight: 600;
    color: var(--danger);
    background: rgba(var(--rose-rgb), 0.09);
    border-bottom: 1px solid rgba(var(--rose-rgb), 0.16);
  }

  .offline-strip span {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .offline-strip button {
    flex: none;
    height: 26px;
    padding: 0 10px;
    border-radius: 8px;
    font-size: 11.5px;
    font-weight: 750;
    color: #fffaf3;
    background: var(--rose-solid);
    transition: filter 0.15s var(--ease);
  }

  .offline-strip button:hover {
    filter: brightness(1.08);
  }

  /* In-flight bulk operation: spinner + wording + indeterminate bar.
     No percentage — the backend reports no progress. */
  .bulk-progress-strip {
    flex: none;
    display: flex;
    align-items: center;
    gap: 9px;
    padding: 8px 16px;
    font-size: 12.5px;
    font-weight: 650;
    color: var(--forest);
    background: var(--forest-soft);
    border-bottom: 1px solid rgba(var(--forest-rgb), 0.18);
    animation: fade-in 0.16s var(--ease);
  }

  .bulk-progress-strip :global(svg) {
    flex: none;
  }

  .bulk-progress-text {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-variant-numeric: tabular-nums;
  }

  .bulk-progress-track {
    flex: 1;
    min-width: 60px;
    max-width: 240px;
    height: 4px;
    border-radius: 999px;
    overflow: hidden;
    background: rgba(var(--forest-rgb), 0.16);
  }

  .bulk-progress-track span {
    display: block;
    width: 42%;
    height: 100%;
    border-radius: inherit;
    background: linear-gradient(90deg, var(--forest), var(--ember));
    animation: boot-slide 1.25s ease-in-out infinite;
  }

  @media (prefers-reduced-motion: reduce) {
    .bulk-progress-track span {
      animation: none;
      width: 100%;
      opacity: 0.55;
    }
  }

  .workspace {
    flex: 1;
    min-height: 0;
    display: grid;
    /* User-dragged list width, capped so the reader always keeps room. */
    grid-template-columns: minmax(300px, min(var(--list-w, 420px), 58%)) 6px minmax(0, 1fr);
  }

  .pane-handle {
    position: relative;
    z-index: 25;
    cursor: col-resize;
    touch-action: none;
    background: transparent;
    border: none;
    padding: 0;
    margin: 0;
    min-width: 0;
    height: 100%;
  }

  .pane-handle::after {
    content: '';
    position: absolute;
    top: 0;
    bottom: 0;
    left: 50%;
    width: 2px;
    transform: translateX(-50%);
    border-radius: 2px;
    background: transparent;
    transition: background-color 0.14s var(--ease);
  }

  .pane-handle:hover::after,
  .pane-handle:focus-visible::after {
    background: var(--forest);
  }

  .pane-handle:focus-visible {
    outline: none;
  }

  :global(html.pane-dragging) {
    user-select: none;
  }

  :global(html.pane-dragging),
  :global(html.pane-dragging *) {
    cursor: col-resize !important;
  }

  .sidebar-scrim {
    position: fixed;
    inset: var(--topbar-h) 0 0 0;
    z-index: 44;
    background: rgba(8, 19, 14, 0.42);
    backdrop-filter: blur(3px);
    animation: fade-in 0.2s var(--ease);
  }

  /* ---------- Shortcuts help ---------- */
  .shortcut-scrim {
    position: fixed;
    inset: 0;
    z-index: 96;
    display: flex;
    align-items: center;
    justify-content: center;
    padding: 20px;
    background: rgba(8, 19, 14, 0.52);
    backdrop-filter: blur(7px);
    animation: fade-in 0.16s var(--ease);
  }

  .shortcut-modal {
    width: min(680px, 100%);
    max-height: 86vh;
    display: flex;
    flex-direction: column;
    border-radius: 21px;
    overflow: hidden;
    background: var(--card-strong);
    border: 1px solid rgba(255, 255, 255, 0.26);
    box-shadow: 0 44px 100px -30px rgba(4, 14, 9, 0.72);
    animation: pop-in 0.24s var(--ease-out);
  }

  .shortcut-head {
    flex: none;
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: 14px;
    padding: 18px 16px 14px 20px;
    border-bottom: 1px solid var(--line);
    background:
      radial-gradient(380px 160px at 6% 0%, rgba(var(--forest-bright-rgb), 0.1), transparent 70%),
      linear-gradient(180deg, rgba(255, 255, 255, 0.55), transparent);
  }

  .shortcut-head-text {
    display: flex;
    align-items: flex-start;
    gap: 11px;
    min-width: 0;
  }

  .shortcut-head-icon {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 34px;
    height: 34px;
    flex: none;
    border-radius: 11px;
    color: var(--forest);
    background: var(--forest-soft);
  }

  .shortcut-head h2 {
    margin: 0;
    font-family: var(--font-display);
    font-size: 21px;
    font-weight: 640;
    letter-spacing: -0.018em;
    color: var(--ink);
  }

  .shortcut-head p {
    margin: 4px 0 0;
    font-size: 12px;
    line-height: 1.6;
    color: var(--muted);
  }

  .shortcut-close {
    flex: none;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 32px;
    height: 32px;
    border-radius: 10px;
    color: var(--muted);
    transition:
      background-color 0.14s var(--ease),
      color 0.14s var(--ease);
  }

  .shortcut-close:hover {
    color: var(--ink);
    background: rgba(var(--ink-rgb), 0.07);
  }

  .shortcut-grid {
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr));
    gap: 2px 16px;
    padding: 12px 14px 14px;
    min-height: 0;
    overflow-y: auto;
  }

  .shortcut-row {
    display: flex;
    align-items: center;
    gap: 10px;
    min-height: 36px;
    padding: 4px 8px;
    border-radius: 9px;
    transition: background-color 0.12s var(--ease);
  }

  .shortcut-row:hover {
    background: rgba(var(--ink-rgb), 0.04);
  }

  .shortcut-keys {
    display: inline-flex;
    align-items: center;
    gap: 3px;
    flex: none;
    min-width: 68px;
  }

  .shortcut-keys kbd,
  .shortcut-foot kbd {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    min-width: 25px;
    height: 24px;
    padding: 0 6px;
    border-radius: 7px;
    border: 1px solid var(--line-strong);
    border-bottom-width: 2px;
    background: var(--surface);
    font-family: var(--font-mono);
    font-size: 10.5px;
    font-weight: 700;
    color: var(--ink-2);
    white-space: nowrap;
  }

  .shortcut-label {
    font-size: 12.5px;
    font-weight: 600;
    color: var(--ink-2);
  }

  .shortcut-foot {
    flex: none;
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    padding: 10px 18px;
    border-top: 1px solid var(--line);
    background: rgba(var(--paper-rgb), 0.6);
    font-size: 11px;
    font-weight: 550;
    color: var(--muted);
  }

  .shortcut-foot span {
    display: inline-flex;
    align-items: center;
    gap: 5px;
  }

  @media (max-width: 980px) {
    .app {
      padding: 8px;
    }
    .frame {
      grid-template-columns: minmax(0, 1fr);
      border-radius: 20px;
    }
    .frame > .pane-handle {
      display: none;
    }
  }

  @media (max-width: 860px) {
    .workspace {
      grid-template-columns: minmax(0, 1fr);
    }
    .workspace > .pane-handle {
      display: none;
    }
    .workspace > :global(.reader) {
      display: none;
    }
    .workspace.has-reader > :global(.list-pane) {
      display: none;
    }
    .workspace.has-reader > :global(.reader) {
      display: flex;
    }
  }

  @media (max-width: 720px) {
    .app {
      padding: 0;
    }
    .frame {
      border-radius: 0;
      border: none;
    }
    .sidebar-scrim {
      top: 60px;
    }
    .shortcut-grid {
      grid-template-columns: minmax(0, 1fr);
    }
    .shortcut-foot span:first-child {
      display: none;
    }
  }
</style>
