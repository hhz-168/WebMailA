<script lang="ts">
  import { onMount } from 'svelte'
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
  import BrandMark from './components/BrandMark.svelte'
  import type {
    Attachment,
    Bootstrap,
    BulkAction,
    CategoryFilter,
    ComposeMode,
    Contact,
    Email,
    LayoutMode,
    SettingsPublic,
    SortMode,
    SyncReport,
    ThreadDetail,
    ThreadSummary,
    ThreadView
  } from './lib/types'
  import { KEYBOARD_HINTS, MOD_KEY, buildForwardBody, buildReplyBody, forwardSubject, replySubject } from './lib/format'
  import { api, attachmentUrl, downloadAttachment } from './lib/api'
  import { pushToast } from './lib/toast.svelte'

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

  // ---------- Core state ----------
  let boot = $state<Bootstrap | null>(null)
  let bootError = $state('')
  let connection = $state<'online' | 'offline'>('online')
  let listError = $state('')

  let threads = $state<ThreadSummary[]>([])
  let threadsLoading = $state(true)
  let refreshing = $state(false)
  let bulkBusy = $state(false)
  let selectedIds = $state<string[]>([])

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
  let paletteOpen = $state(false)
  let settingsOpen = $state(false)
  let shortcutsOpen = $state(false)
  let compose = $state<ComposeState | null>(null)
  let office = $state<OfficeState | null>(null)
  let viewer = $state<ViewerState | null>(null)
  let composeSeq = 0
  let viewerSeq = 0
  let listSeq = 0
  let detailSeq = 0
  let topBar: any = $state()

  const accountName = $derived(boot?.account.name ?? '')
  const accountEmail = $derived(boot?.account.email ?? '')
  const resetKey = $derived(`${activeFolder}|${activeLabel ?? ''}|${debouncedQuery}|${viewFilter}|${categoryFilter}|${sort}`)

  const targetLabels = $derived.by(() => {
    const out = new Set<string>()
    for (const id of selectedIds) {
      const t = threads.find((x) => x.id === id)
      t?.labels.forEach((l) => out.add(l))
    }
    return [...out]
  })

  const allHints = $derived([
    ...KEYBOARD_HINTS.map((h) => ({ ...h, keys: h.keys.replace('⌘', MOD_KEY) })),
    { keys: 'A', label: '全部回覆' },
    { keys: 'Del', label: '移至垃圾桶／刪除' },
    { keys: 'U', label: '切換已讀／未讀' },
    { keys: 'G', label: '切換清單／格狀檢視' },
    { keys: '/', label: '搜尋郵件' }
  ])

  $effect(() => {
    try {
      localStorage.setItem('webmaila.layout', layout)
      localStorage.setItem('webmaila.sort', sort)
    } catch {
      // storage may be unavailable in restricted webviews
    }
  })

  // Debounced omni-search.
  $effect(() => {
    const next = searchQuery.trim()
    if (next === debouncedQuery) return
    const timer = setTimeout(() => {
      debouncedQuery = next
      selectedIds = []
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
    if (!boot) return
    void loadThreads(false)
  })

  onMount(() => {
    void loadBootstrap()
    // IMAP IDLE push: poll sync status and refresh the list when new mail lands.
    void pollSyncStatus(true)
    const timer = setInterval(() => void pollSyncStatus(), 10000)
    return () => clearInterval(timer)
  })

  let lastSeenSyncAt: string | null = null
  let syncBaselineReady = false

  async function pollSyncStatus(isBaseline = false) {
    try {
      const status = await api.syncStatus()
      if (isBaseline || !syncBaselineReady) {
        lastSeenSyncAt = status.lastSyncAt
        syncBaselineReady = true
        return
      }
      if (status.lastSyncAt && status.lastSyncAt !== lastSeenSyncAt) {
        lastSeenSyncAt = status.lastSyncAt
        if (status.lastAdded > 0) {
          // Refresh list + folder unread counts only; do not disturb the reader
          // or an in-progress compose.
          await refreshAll({ closeIfMissing: false })
          pushToast(`收到 ${status.lastAdded} 封新信`, 'success', '已透過即時推播同步到收件匣')
        }
      }
    } catch {
      // Backend briefly unreachable; the next poll retries.
    }
  }

  async function loadBootstrap() {
    bootError = ''
    try {
      boot = await api.bootstrap()
      connection = 'online'
    } catch (err) {
      connection = 'offline'
      bootError = (err as Error).message || '無法連線到 WebMailA 後端服務'
    }
  }

  function retryBoot() {
    boot = null
    void loadBootstrap()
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
      category: categoryFilter
    }
  }

  async function loadThreads(silent = false) {
    if (!boot) return
    const seq = ++listSeq
    if (!silent) threadsLoading = true
    try {
      const rows = await api.listThreads(currentParams())
      if (seq !== listSeq) return
      threads = rows
      connection = 'online'
      listError = ''
      selectedIds = selectedIds.filter((id) => rows.some((t) => t.id === id))
      if (selectedThreadId) {
        const found = rows.find((t) => t.id === selectedThreadId)
        if (found) readerSummary = found
      }
    } catch (err) {
      if (seq !== listSeq) return
      connection = 'offline'
      listError = (err as Error).message || '無法連線到 WebMailA 後端服務'
    } finally {
      if (seq === listSeq) threadsLoading = false
    }
  }

  async function refreshAll(opts?: { closeIfMissing?: boolean; reloadDetail?: boolean }) {
    if (!boot) return
    const seq = ++listSeq
    refreshing = true
    try {
      const [rows, data] = await Promise.all([api.listThreads(currentParams()), api.bootstrap()])
      if (seq !== listSeq) return
      threads = rows
      boot = data
      connection = 'online'
      listError = ''
      selectedIds = selectedIds.filter((id) => rows.some((t) => t.id === id))
      if (selectedThreadId) {
        const found = rows.find((t) => t.id === selectedThreadId)
        if (found) readerSummary = found
        else if (opts?.closeIfMissing) closeReader()
      }
      if (opts?.reloadDetail && selectedThreadId) {
        void reloadThreadDetail(selectedThreadId)
      }
    } catch (err) {
      if (seq !== listSeq) return
      connection = 'offline'
      listError = (err as Error).message || '無法連線到 WebMailA 後端服務'
    } finally {
      if (seq === listSeq) {
        refreshing = false
        threadsLoading = false
      }
    }
  }

  async function reloadThreadDetail(threadId: string, showLoading = false) {
    const seq = ++detailSeq
    if (showLoading) threadLoading = true
    try {
      const detail = await api.getThread(threadId)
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
      const detail = await api.getThread(threadId)
      if (seq === detailSeq && selectedThreadId === threadId) {
        threadDetail = detail
        threadLoading = false
      }
      return detail
    } catch (err) {
      if (seq === detailSeq) threadLoading = false
      pushToast('無法載入對話', 'error', (err as Error).message)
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
      const detail = await api.getThread(thread.id)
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
      pushToast('無法開啟對話', 'error', (err as Error).message)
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
    return threads.find((t) => t.id === selectedThreadId) ?? readerSummary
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
    selectedIds = []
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
    selectedIds = []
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
    selectedIds = []
  }

  function handleFilterChange(view: ThreadView) {
    viewFilter = view
    selectedIds = []
  }

  function handleCategoryChange(category: CategoryFilter) {
    categoryFilter = category
    selectedIds = []
  }

  function toggleSelect(threadId: string) {
    selectedIds = selectedIds.includes(threadId)
      ? selectedIds.filter((id) => id !== threadId)
      : [...selectedIds, threadId]
  }

  function selectAll() {
    if (selectedIds.length >= threads.length && threads.length > 0) selectedIds = []
    else selectedIds = threads.map((t) => t.id)
  }

  // ---------- Bulk operations ----------
  function resolveEmailIds(ids: string[], hint: ThreadSummary | null): string[] {
    const out = new Set<string>()
    for (const id of ids) {
      const found = threads.find((t) => t.id === id) ?? (hint && hint.id === id ? hint : null)
      if (found) found.emailIds.forEach((e) => out.add(e))
      else if (id) out.add(id)
    }
    return [...out]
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

  function toastBulk(action: BulkAction, label: string | undefined, count: number) {
    const n = Math.max(1, count)
    switch (action) {
      case 'archive':
        pushToast(`已封存 ${n} 個對話`, 'success', '郵件已移至「封存」，Markdown 檔仍在郵件庫中')
        break
      case 'trash':
        pushToast(`已將 ${n} 個對話移至垃圾桶`, 'success', '需要時可以從垃圾桶還原')
        break
      case 'delete':
        pushToast(`已永久刪除 ${n} 個對話`, 'success', '相關 Markdown 檔已從郵件庫移除')
        break
      case 'junk':
        pushToast(`已將 ${n} 個對話移至垃圾郵件`, 'info')
        break
      case 'inbox':
        pushToast(`已將 ${n} 個對話移至收件匣`, 'success')
        break
      case 'markRead':
        pushToast(`已將 ${n} 個對話標示為已讀`, 'info')
        break
      case 'markUnread':
        pushToast(`已將 ${n} 個對話標示為未讀`, 'info')
        break
      case 'addLabel':
        if (label) pushToast(`已加上標籤「${labelName(label)}」`, 'success', `${n} 個對話已更新`)
        break
      case 'removeLabel':
        if (label) pushToast(`已移除標籤「${labelName(label)}」`, 'info', `${n} 個對話已更新`)
        break
      default:
        break
    }
  }

  async function performBulk(
    ids: string[],
    summaryHint: ThreadSummary | null,
    action: BulkAction,
    label?: string,
    opts?: { fromSelection?: boolean; toast?: boolean; closeIfMissing?: boolean }
  ) {
    if (bulkBusy || ids.length === 0) return
    const emailIds = resolveEmailIds(ids, summaryHint)
    if (emailIds.length === 0) return
    const count = ids.length
    if (action === 'delete') {
      const ok = window.confirm(
        `確定要永久刪除這 ${count} 個對話嗎？相關的 Markdown 檔與附件將從郵件庫移除，無法復原。`
      )
      if (!ok) return
    }
    bulkBusy = true
    try {
      await api.bulk(emailIds, action, label)
      if (selectedThreadId && ids.includes(selectedThreadId)) {
        patchReaderState(action, label)
      }
      if (opts?.fromSelection) selectedIds = []
      const closeIfMissing = opts?.closeIfMissing ?? (action !== 'markRead' && action !== 'markUnread')
      await refreshAll({ closeIfMissing })
      if (opts?.toast !== false) toastBulk(action, label, count)
    } catch (err) {
      pushToast('操作失敗', 'error', (err as Error).message)
    } finally {
      bulkBusy = false
    }
  }

  function handleBulkFromBar(action: BulkAction, label?: string) {
    void performBulk(selectedIds, null, action, label, { fromSelection: true })
  }

  function handleToggleStar(thread: ThreadSummary) {
    void performBulk([thread.id], thread, thread.starred ? 'unstar' : 'star', undefined, { toast: false })
  }

  function handleToggleImportant(summary: ThreadSummary) {
    void performBulk([summary.id], summary, summary.important ? 'unimportant' : 'important', undefined, { toast: false })
  }

  function handleQuickAction(thread: ThreadSummary, action: BulkAction) {
    const readToggle = action === 'markRead' || action === 'markUnread'
    void performBulk([thread.id], thread, action, undefined, {
      toast: !readToggle,
      closeIfMissing: !readToggle
    })
  }

  async function markAllRead() {
    if (threads.length === 0) {
      pushToast('目前沒有可標示的對話', 'info')
      return
    }
    const unread = threads.filter((t) => t.unread)
    if (unread.length === 0) {
      pushToast('目前資料夾沒有未讀郵件', 'info')
      return
    }
    await performBulk(unread.map((t) => t.id), null, 'markRead', undefined, {
      fromSelection: true,
      closeIfMissing: false
    })
  }

  async function manualRefresh() {
    if (refreshing) return
    await refreshAll({ closeIfMissing: false, reloadDetail: Boolean(selectedThreadId) })
    if (connection === 'online') {
      pushToast('信箱已重新整理', 'info', '清單、統計與目前對話都是最新狀態')
    } else {
      pushToast('無法連線到 WebMailA 後端', 'error', listError)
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
    try {
      boot = await api.bootstrap()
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
    if (!all) {
      add(source.from, to)
      if (to.length === 0) source.to.forEach((c) => add(c, to))
      return { to, cc: [] }
    }
    add(source.from, to)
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

  function startReply(source: Email, kind: 'reply' | 'replyAll' | 'forward') {
    sidebarOpen = false
    const targets = kind === 'forward' ? { to: [], cc: [] } : replyTargets(source, kind === 'replyAll')
    compose = {
      key: ++composeSeq,
      mode: kind,
      initialTo: targets.to,
      initialCc: kind === 'replyAll' ? targets.cc : [],
      initialBcc: [],
      initialSubject: kind === 'forward' ? forwardSubject(source.subject) : replySubject(source.subject),
      initialBody: kind === 'forward' ? buildForwardBody(source) : buildReplyBody(source),
      replyToThreadId: kind === 'forward' ? null : source.threadId,
      replyToEmailId: kind === 'forward' ? null : source.id,
      draftId: null,
      initialAttachments: []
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
      initialSubject: email.subject === '（無主旨）' ? '' : email.subject,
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

  function handleDownload(emailId: string, attachment: Attachment) {
    void downloadAttachment(emailId, attachment.id)
    pushToast('已開始下載附件', 'info', attachment.name)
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

  function moveSelection(delta: number) {
    if (threads.length === 0) return
    const idx = selectedThreadId ? threads.findIndex((t) => t.id === selectedThreadId) : -1
    const next = idx === -1 ? (delta > 0 ? 0 : threads.length - 1) : Math.min(threads.length - 1, Math.max(0, idx + delta))
    const target = threads[next]
    if (target) selectThread(target)
  }

  function openSelectedFromKeyboard() {
    if (!selectedThreadId) {
      if (threads[0]) selectThread(threads[0])
      return
    }
    if (!threadLoading && (!threadDetail || threadDetail.id !== selectedThreadId)) {
      const summary = currentSummary()
      if (summary) selectThread(summary)
    }
  }

  function archiveSelected() {
    const summary = currentSummary()
    if (!summary || activeFolder === 'drafts') return
    const action: BulkAction = activeFolder === 'trash' || activeFolder === 'junk' || activeFolder === 'archive' ? 'inbox' : 'archive'
    void performBulk([summary.id], summary, action)
  }

  function trashSelected() {
    const summary = currentSummary()
    if (!summary) return
    const action: BulkAction =
      activeFolder === 'trash' || activeFolder === 'junk' || activeFolder === 'drafts' ? 'delete' : 'trash'
    void performBulk([summary.id], summary, action)
  }

  function toggleStarSelected() {
    const summary = currentSummary()
    if (!summary) return
    handleToggleStar(summary)
  }

  function toggleUnreadSelected() {
    const summary = currentSummary()
    if (!summary) return
    const action: BulkAction = summary.unread ? 'markRead' : 'markUnread'
    void performBulk([summary.id], summary, action, undefined, { toast: false, closeIfMissing: false })
  }

  async function replySelected(kind: 'reply' | 'replyAll' | 'forward') {
    if (!selectedThreadId) return
    const id = selectedThreadId
    const detail = await ensureDetail(id)
    if (!detail || selectedThreadId !== id) return
    const latest = detail.messages[detail.messages.length - 1]
    if (!latest) return
    if (latest.folder === 'drafts') {
      editDraft(latest)
      return
    }
    startReply(latest, kind)
  }

  function handleGlobalKeydown(event: KeyboardEvent) {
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
    if (event.key === 'Escape') {
      if (isTypingTarget(event.target)) return
      if (sidebarOpen) {
        sidebarOpen = false
        return
      }
      if (selectedThreadId) {
        event.preventDefault()
        closeReader()
      }
      return
    }
    if (mod || event.altKey) return
    if (isTypingTarget(event.target)) return
    if (event.repeat && !['j', 'J', 'k', 'K'].includes(event.key)) return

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
        moveSelection(1)
        break
      case 'k':
      case 'K':
        event.preventDefault()
        moveSelection(-1)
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

{#if !boot && !bootError}
  <div class="boot-screen" role="status" aria-live="polite">
    <div class="boot-art">
      <BrandMark size={62} />
    </div>
    <h1>WebMail<span>A</span></h1>
    <p>正在打開你的 Markdown 郵件庫…</p>
    <div class="boot-progress" aria-hidden="true"><span></span></div>
    <div class="boot-tags" aria-hidden="true">
      <span>純 Markdown 儲存</span>
      <span>虛擬清單／網格</span>
      <span>OnlyOffice 整合</span>
    </div>
  </div>
{:else if !boot}
  <div class="boot-screen boot-error-screen" role="alert">
    <div class="boot-art error-art"><BrandMark size={56} /></div>
    <h1>WebMail<span>A</span></h1>
    <p class="boot-error-title">無法連線到郵件後端</p>
    <p class="boot-error-detail">{bootError}</p>
    <button type="button" class="btn btn-primary" onclick={retryBoot}>
      <RotateCw size={15} />
      重試連線
    </button>
    <p class="boot-hint">Web 版請確認 Axum 服務已啟動；桌面版會在背景自動啟動內嵌後端。</p>
  </div>
{:else}
  <div class="app">
    <div class="frame">
      <Sidebar
        folders={boot.folders}
        labels={boot.labels}
        appInfo={boot.app}
        activeFolder={activeFolder}
        activeLabel={activeLabel}
        open={sidebarOpen}
        onSelectFolder={selectFolder}
        onSelectLabel={selectLabel}
        onCompose={() => openCompose()}
        onClose={() => (sidebarOpen = false)}
      />

      <div class="main-col">
        <TopBar
          bind:this={topBar}
          account={boot.account}
          appInfo={boot.app}
          bind:searchQuery
          {connection}
          onOpenPalette={() => (paletteOpen = true)}
          onOpenSidebar={() => (sidebarOpen = !sidebarOpen)}
          onOpenSettings={() => (settingsOpen = true)}
        />

        <CommandBar
          folder={activeLabel ? 'all' : activeFolder}
          labels={boot.labels}
          bind:layout
          bind:sort
          selectedCount={selectedIds.length}
          {targetLabels}
          busy={bulkBusy}
          {refreshing}
          onBulk={handleBulkFromBar}
          onClearSelection={() => (selectedIds = [])}
          onRefresh={() => void manualRefresh()}
        />

        {#if listError}
          <div class="offline-strip" role="alert">
            <CircleAlert size={15} />
            <span>無法載入郵件：{listError}</span>
            <button type="button" onclick={() => void manualRefresh()}>重試</button>
          </div>
        {/if}

        <div class="workspace" class:has-reader={Boolean(selectedThreadId)}>
          <MailListView
            {threads}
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
            onSelect={selectThread}
            onToggleSelect={toggleSelect}
            onSelectAll={selectAll}
            onClearSelection={() => (selectedIds = [])}
            onToggleStar={handleToggleStar}
            onQuickAction={handleQuickAction}
            onFilterChange={handleFilterChange}
            onCategoryChange={handleCategoryChange}
            onClearFilters={clearFilters}
            onCompose={() => openCompose()}
          />

          <ReaderPane
            thread={threadDetail}
            summary={readerSummary}
            loading={threadLoading}
            labels={boot.labels}
            appInfo={boot.app}
            {accountEmail}
            {accountName}
            onReply={(email) => startReply(email, 'reply')}
            onReplyAll={(email) => startReply(email, 'replyAll')}
            onForward={(email) => startReply(email, 'forward')}
            onEditDraft={editDraft}
            onToggleStar={handleToggleStar}
            onToggleImportant={handleToggleImportant}
            onQuickAction={handleQuickAction}
            onViewAttachment={handleViewAttachment}
            onOpenOffice={handleOpenOffice}
            onDownload={handleDownload}
            onBack={closeReader}
            onCompose={() => openCompose()}
          />
        </div>
      </div>
    </div>

    {#if sidebarOpen}
      <button
        type="button"
        class="sidebar-scrim"
        aria-label="關閉導覽選單"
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
    />
  {/if}

  {#if shortcutsOpen}
    <div
      class="shortcut-scrim"
      role="presentation"
      onclick={(e) => {
        if (e.target === e.currentTarget) shortcutsOpen = false
      }}
    >
      <section class="shortcut-modal" role="dialog" aria-modal="true" aria-label="鍵盤快捷鍵">
        <header class="shortcut-head">
          <div class="shortcut-head-text">
            <span class="shortcut-head-icon"><Command size={16} strokeWidth={2.2} /></span>
            <div>
              <h2>鍵盤快捷鍵</h2>
              <p>像 Hotmail 一樣快，但更順手。先按 J／K 選取對話，再直接用單鍵操作。</p>
            </div>
          </div>
          <button type="button" class="shortcut-close" onclick={() => (shortcutsOpen = false)} aria-label="關閉快捷鍵說明">
            <X size={17} />
          </button>
        </header>
        <div class="shortcut-grid">
          {#each allHints as hint (hint.keys + hint.label)}
            <div class="shortcut-row">
              <span class="shortcut-keys">
                {#each hint.keys.split(' / ') as part, i (part + i)}
                  <kbd>{part}</kbd>
                {/each}
              </span>
              <span class="shortcut-label">{hint.label}</span>
            </div>
          {/each}
        </div>
        <footer class="shortcut-foot">
          <span>在輸入框內打字時，快捷鍵會自動暫停。</span>
          <span><kbd>Esc</kbd> 關閉</span>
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
    background: linear-gradient(160deg, rgba(255, 254, 251, 0.92), rgba(237, 231, 219, 0.55));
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
    background: rgba(20, 33, 26, 0.09);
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
    background: rgba(255, 254, 251, 0.55);
    border: 1px solid rgba(20, 33, 26, 0.08);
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
    background: rgba(180, 72, 90, 0.09);
    border: 1px solid rgba(180, 72, 90, 0.16);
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
    grid-template-columns: var(--sidebar-w) minmax(0, 1fr);
    width: 100%;
    height: 100%;
    border-radius: 26px;
    overflow: hidden;
    background: var(--surface);
    border: 1px solid rgba(255, 255, 255, 0.55);
    box-shadow:
      var(--shadow-lg),
      0 0 0 1px rgba(20, 33, 26, 0.05);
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
    color: #8f2f41;
    background: rgba(180, 72, 90, 0.09);
    border-bottom: 1px solid rgba(180, 72, 90, 0.16);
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
    background: var(--rose);
    transition: filter 0.15s var(--ease);
  }

  .offline-strip button:hover {
    filter: brightness(1.08);
  }

  .workspace {
    flex: 1;
    min-height: 0;
    display: grid;
    grid-template-columns: minmax(350px, 420px) minmax(0, 1fr);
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
      radial-gradient(380px 160px at 6% 0%, rgba(42, 122, 98, 0.1), transparent 70%),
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
    background: rgba(20, 33, 26, 0.07);
  }

  .shortcut-grid {
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr));
    gap: 2px 16px;
    padding: 12px 14px 14px;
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
    background: rgba(20, 33, 26, 0.04);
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
    background: rgba(247, 243, 236, 0.6);
    font-size: 11px;
    font-weight: 550;
    color: var(--muted);
  }

  .shortcut-foot span {
    display: inline-flex;
    align-items: center;
    gap: 5px;
  }

  @media (max-width: 1320px) {
    .workspace {
      grid-template-columns: minmax(330px, 388px) minmax(0, 1fr);
    }
  }

  @media (max-width: 980px) {
    .app {
      padding: 8px;
    }
    .frame {
      grid-template-columns: minmax(0, 1fr);
      border-radius: 20px;
    }
  }

  @media (max-width: 860px) {
    .workspace {
      grid-template-columns: minmax(0, 1fr);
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
