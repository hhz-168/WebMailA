<script lang="ts">
  import {
    Archive,
    Inbox,
    Mail,
    MailOpen,
    MessageSquare,
    Paperclip,
    RotateCcw,
    Search,
    SearchX,
    ShieldAlert,
    SquarePen,
    Star,
    Trash2,
    X
  } from '@lucide/svelte'
  import Avatar from './Avatar.svelte'
  import LazyImage from './LazyImage.svelte'
  import type {
    BulkAction,
    CategoryFilter,
    LabelInfo,
    LayoutMode,
    ThreadSummary,
    ThreadView
  } from '@/lib/types'
  import {
    CATEGORY_META,
    avatarPalette,
    categoryLabel,
    contactName,
    formatListTime,
    highlightParts,
    initials
  } from '@/lib/format'
  import { mediaUrl } from '@/lib/api'
  import { summaryFolders, threadQuickActions } from '@/lib/actions'
  import { safeLabelColor } from '@/lib/labels'
  import { perfStats } from '@/lib/stats.svelte'
  import { densityState } from '@/lib/density.svelte'
  import { displayModeState, unitCount } from '@/lib/displayMode.svelte'
  import { DRAG_THREADS } from '@/lib/drag'
  import { currentLocale, listSeparator, t } from '@/lib/i18n.svelte'
  import {
    LIST_METRICS,
    captureScrollAnchor,
    computeGridMetrics,
    computeVirtualGrid,
    computeVirtualWindow,
    itemBounds,
    restoreScrollTop,
    type AnchorGeometry
  } from '@/lib/virtual'

  interface Props {
    /** Sparse: length == total, null slots are pages not loaded yet. */
    threads: Array<ThreadSummary | null>
    total: number
    loadedCount: number
    scrollShift: { rows: number; seq: number }
    onNeedRange: (start: number, end: number) => void
    loading: boolean
    layout: LayoutMode
    selectedThreadId: string | null
    selectedIds: string[]
    folder: string
    labelId: string | null
    labels: LabelInfo[]
    query: string
    viewFilter: ThreadView
    categoryFilter: CategoryFilter
    resetKey: string
    /** Row click with modifiers: plain opens, Ctrl/Cmd toggles check, Shift ranges. */
    onRowClick: (thread: ThreadSummary, index: number, event: MouseEvent) => void
    onCheckboxClick: (thread: ThreadSummary, index: number, event: MouseEvent) => void
    onRemoveLabel: (thread: ThreadSummary, labelId: string) => void
    onSelectAll: () => void
    onToggleStar: (thread: ThreadSummary) => void
    onQuickAction: (thread: ThreadSummary, action: BulkAction) => void
    onThreadContextMenu: (thread: ThreadSummary, event: MouseEvent) => void
    onFilterChange: (view: ThreadView) => void
    onCategoryChange: (category: CategoryFilter) => void
    onClearFilters: () => void
    onCompose: () => void
    /** False on first run (no IMAP account yet): empty inbox guides setup. */
    imapConfigured?: boolean
    onOpenSettings?: () => void
    busy?: boolean
  }

  let {
    threads,
    total,
    loadedCount,
    scrollShift,
    onNeedRange,
    loading,
    layout,
    selectedThreadId,
    selectedIds,
    folder,
    labelId,
    labels,
    query,
    viewFilter,
    categoryFilter,
    resetKey,
    onRowClick,
    onCheckboxClick,
    onRemoveLabel,
    onSelectAll,
    onToggleStar,
    onQuickAction,
    onThreadContextMenu,
    onFilterChange,
    onCategoryChange,
    onClearFilters,
    onCompose,
    imapConfigured = true,
    onOpenSettings,
    busy = false
  }: Props = $props()

  // Fixed metrics keep the virtualizer simple and the scrollbar
  // accurate. LIST_METRICS (lib/virtual.ts) is the single source;
  // CSS must not restate these numbers (compact grid overlap bug).
  const compact = $derived(densityState.mode === 'compact')
  const metrics = $derived(LIST_METRICS[compact ? 'compact' : 'normal'])
  const LIST_PAD_TOP = $derived(metrics.listPadTop)
  const LIST_PAD_BOTTOM = $derived(metrics.listPadBottom)
  const ROW_H = $derived(metrics.rowHeight)
  const ROW_GAP = $derived(metrics.rowGap)
  const LIST_OVERSCAN = 3

  const GRID_PAD_TOP = $derived(metrics.gridPadTop)
  const GRID_PAD_BOTTOM = $derived(metrics.gridPadBottom)
  const GRID_SIDE = $derived(metrics.gridSide)
  const GRID_GAP = $derived(metrics.gridGap)
  const GRID_MIN_CARD = $derived(metrics.gridMinCard)
  const GRID_CARD_H = $derived(metrics.gridCardHeight)
  const GRID_OVERSCAN = 1

  function anchorGeometry(m: typeof metrics, cols: number): AnchorGeometry {
    return layout === 'grid'
      ? { padTop: m.gridPadTop, itemHeight: m.gridCardHeight, gap: m.gridGap, columns: cols }
      : { padTop: m.listPadTop, itemHeight: m.rowHeight, gap: m.rowGap, columns: 1 }
  }

  let scrollEl: HTMLDivElement | undefined = $state()
  let scrollTop = $state(0)
  let viewW = $state(0)
  let viewH = $state(0)
  let selectAllEl: HTMLInputElement | undefined = $state()

  const count = $derived(total)
  const isDraftsFolder = $derived(folder === 'drafts')
  const showCategoryTabs = $derived(!labelId && (folder === 'inbox' || folder === 'all'))
  const labelInfo = $derived(labelId ? labels.find((l) => l.id === labelId) ?? null : null)
  const headerTitle = $derived(query.trim() ? t('搜尋結果') : labelInfo ? labelInfo.name : folderLabel(folder))
  const hasActiveFilter = $derived(Boolean(query.trim()) || Boolean(labelId) || viewFilter !== 'all' || categoryFilter !== 'all')
  const checkedLoadedCount = $derived.by(() => {
    const loaded = new Set(threads.filter((t) => t !== null).map((t) => t.id))
    return selectedIds.filter((id) => loaded.has(id)).length
  })
  const allChecked = $derived(loadedCount > 0 && checkedLoadedCount >= loadedCount)

  const columns = $derived(
    layout === 'grid' ? computeGridMetrics(viewW, GRID_MIN_CARD, GRID_GAP, GRID_SIDE).columns : 1
  )

  const listWindow = $derived(
    computeVirtualWindow({
      scrollTop: Math.max(0, scrollTop - LIST_PAD_TOP),
      viewportHeight: viewH,
      itemHeight: ROW_H,
      gap: ROW_GAP,
      itemCount: count,
      overscan: LIST_OVERSCAN
    })
  )

  const gridWindow = $derived(
    computeVirtualGrid({
      scrollTop: Math.max(0, scrollTop - GRID_PAD_TOP),
      viewportHeight: viewH,
      itemCount: count,
      columns,
      rowHeight: GRID_CARD_H,
      gap: GRID_GAP,
      overscan: GRID_OVERSCAN
    })
  )

  const listItems = $derived.by(() => {
    if (layout !== 'list' || count === 0) return [] as Array<{ thread: ThreadSummary | null; index: number }>
    const out: Array<{ thread: ThreadSummary | null; index: number }> = []
    for (let i = listWindow.start; i < listWindow.end; i++) {
      out.push({ thread: threads[i] ?? null, index: i })
    }
    return out
  })

  const gridRows = $derived.by(() => {
    if (layout !== 'grid' || count === 0)
      return [] as Array<{ row: number; items: Array<{ thread: ThreadSummary | null; index: number }> }>
    const rows: Array<{ row: number; items: Array<{ thread: ThreadSummary | null; index: number }> }> = []
    for (let r = gridWindow.start; r < gridWindow.end; r++) {
      const items: Array<{ thread: ThreadSummary | null; index: number }> = []
      for (let c = 0; c < gridWindow.columns; c++) {
        const idx = r * gridWindow.columns + c
        if (idx < count) items.push({ thread: threads[idx] ?? null, index: idx })
      }
      if (items.length > 0) rows.push({ row: r, items })
    }
    return rows
  })

  const innerHeight = $derived(
    layout === 'grid'
      ? GRID_PAD_TOP + gridWindow.totalHeight + GRID_PAD_BOTTOM
      : LIST_PAD_TOP + listWindow.totalHeight + LIST_PAD_BOTTOM
  )

  const skeletonRows = [0, 1, 2, 3, 4, 5]

  // Observe the scroll pane so the virtual windows react to pane resizing / layout toggles.
  $effect(() => {
    if (!scrollEl) return
    const el = scrollEl
    viewW = el.clientWidth
    viewH = el.clientHeight
    const ro = new ResizeObserver((entries) => {
      for (const entry of entries) {
        viewW = entry.contentRect.width
        viewH = entry.contentRect.height
      }
    })
    ro.observe(el)
    return () => ro.disconnect()
  })

  // Jump back to the top when the folder / search / filters / layout change.
  $effect(() => {
    void resetKey
    void layout
    if (scrollEl) {
      scrollEl.scrollTop = 0
      scrollTop = 0
    }
  })

  // Density switch: row/card heights change under a fixed pixel
  // scrollTop, which used to teleport the reading position. Anchor
  // on the first visible item (+ relative offset) with the OLD
  // metrics, restore with the new ones; a selection that was on
  // screen stays on screen.
  let prevCompact: boolean | null = null
  let prevMetrics = LIST_METRICS.normal
  let prevColumns = 1
  $effect(() => {
    const nowCompact = compact
    const nowMetrics = metrics
    const nowColumns = columns
    if (prevCompact === null) {
      prevCompact = nowCompact
      prevMetrics = nowMetrics
      prevColumns = nowColumns
      return
    }
    if (nowCompact === prevCompact) {
      prevMetrics = nowMetrics
      prevColumns = nowColumns
      return
    }
    const oldMetrics = prevMetrics
    const oldColumns = prevColumns
    prevCompact = nowCompact
    prevMetrics = nowMetrics
    prevColumns = nowColumns
    const el = scrollEl
    if (!el || count === 0) return
    const anchor = captureScrollAnchor(el.scrollTop, anchorGeometry(oldMetrics, oldColumns))
    const selIdx = selectedThreadId
      ? threads.findIndex((t) => t?.id === selectedThreadId)
      : -1
    const selWasVisible =
      selIdx >= 0 &&
      (() => {
        const b = itemBounds(selIdx, anchorGeometry(oldMetrics, oldColumns))
        return b.bottom > el.scrollTop && b.top < el.scrollTop + viewH
      })()
    const restored = restoreScrollTop(anchor, anchorGeometry(nowMetrics, nowColumns))
    el.scrollTop = restored
    scrollTop = el.scrollTop
    if (selWasVisible) ensureVisible(selIdx)
  })

  // Expose live virtualization stats to the sidebar vault card.
  $effect(() => {
    perfStats.view = layout
    perfStats.totalItems = count
    perfStats.columns = layout === 'grid' ? gridWindow.columns : 1
    perfStats.renderedItems =
      layout === 'grid'
        ? Math.max(0, Math.min(count, gridWindow.endIndex) - Math.min(count, gridWindow.startIndex))
        : Math.max(0, Math.min(count, listWindow.end) - Math.min(count, listWindow.start))
  })

  $effect(() => {
    if (selectAllEl) {
      selectAllEl.indeterminate = checkedLoadedCount > 0 && checkedLoadedCount < loadedCount
      // Keep the DOM property in lockstep with the model even when a
      // native toggle raced a refresh (same desync class as row boxes).
      selectAllEl.checked = allChecked
    }
  })

  // Lazy-load the page(s) covering the visible window (plus a prefetch
  // margin) whenever unloaded slots scroll into view.
  $effect(() => {
    const start = layout === 'grid' ? gridWindow.startIndex : listWindow.start
    const end = layout === 'grid' ? gridWindow.endIndex : listWindow.end
    if (count === 0 || end <= start) return
    let needed = false
    for (let i = start; i < Math.min(end, count); i++) {
      if (!threads[i]) {
        needed = true
        break
      }
    }
    if (needed) onNeedRange(start, Math.min(count, end + 50))
  })

  // Keep the reading position stable when new mail lands at the top:
  // shift scroll by the same number of rows the total grew/shrank.
  let lastShiftSeq = 0
  $effect(() => {
    const { rows, seq } = scrollShift
    if (seq === lastShiftSeq) return
    lastShiftSeq = seq
    if (!scrollEl || rows === 0) return
    const stride =
      layout === 'grid' ? (GRID_CARD_H + GRID_GAP) / Math.max(1, columns) : ROW_H + ROW_GAP
    if (scrollEl.scrollTop > stride) {
      scrollEl.scrollTop = Math.max(0, scrollEl.scrollTop + rows * stride)
      scrollTop = scrollEl.scrollTop
    }
  })

  let lastScrolledId: string | null = null
  $effect(() => {
    const id = selectedThreadId
    if (!id || id === lastScrolledId) return
    lastScrolledId = id
    const idx = threads.findIndex((t) => t?.id === id)
    if (idx < 0) return
    ensureVisible(idx)
  })

  function folderLabel(id: string): string {
    switch (id) {
      case 'inbox':
        return t('收件匣')
      case 'starred':
        return t('已加星號')
      case 'sent':
        return t('已寄出')
      case 'drafts':
        return t('草稿')
      case 'archive':
        return t('封存')
      case 'junk':
        return t('垃圾郵件')
      case 'trash':
        return t('刪除的郵件')
      case 'all':
        return t('所有郵件')
      default:
        // Custom server folder: show the leaf name of imap:<path>.
        if (id.startsWith('imap:')) {
          const path = id.slice(5)
          const parts = path.split(/[/.]/).filter(Boolean)
          return parts[parts.length - 1] ?? path
        }
        return id
    }
  }

  function listSep(): string {
    return listSeparator()
  }

  function handleScroll() {
    if (scrollEl) scrollTop = scrollEl.scrollTop
  }

  function ensureVisible(index: number) {
    const el = scrollEl
    if (!el || viewH <= 0) return
    const top =
      layout === 'grid'
        ? GRID_PAD_TOP + Math.floor(index / Math.max(1, columns)) * (GRID_CARD_H + GRID_GAP)
        : LIST_PAD_TOP + index * (ROW_H + ROW_GAP)
    const bottom = top + (layout === 'grid' ? GRID_CARD_H : ROW_H)
    const viewTop = el.scrollTop
    const viewBottom = viewTop + viewH
    const reduce = window.matchMedia?.('(prefers-reduced-motion: reduce)').matches ?? false
    const behavior: ScrollBehavior = reduce ? 'auto' : 'smooth'
    if (top < viewTop + 4) {
      el.scrollTo({ top: Math.max(0, top - 8), behavior })
    } else if (bottom > viewBottom - 4) {
      el.scrollTo({ top: bottom - viewH + 10, behavior })
    }
  }

  function senderText(thread: ThreadSummary): string {
    if (folder === 'sent' || folder === 'drafts') {
      const to = thread.to.map((c) => contactName(c)).filter(Boolean)
      if (to.length > 0) return t('寄給 {names}', { names: to.join(listSep()) })
      return t('（尚無收件人）')
    }
    return contactName(thread.from)
  }

  function labelMeta(id: string): { id: string; name: string; color: string } {
    const found = labels.find((l) => l.id === id)
    return found ? { id: found.id, name: found.name, color: found.color } : { id, name: id, color: '#1e5b48' }
  }

  function rowLabels(thread: ThreadSummary): Array<{ id: string; name: string; color: string }> {
    return thread.labels.slice(0, 2).map(labelMeta)
  }

  function coverAlt(thread: ThreadSummary): string {
    return t('{name} 的郵件封面', { name: contactName(thread.from) })
  }

  function fallbackPalette(thread: ThreadSummary) {
    return avatarPalette(thread.from.email || thread.subject)
  }

  function stop(event: Event) {
    event.stopPropagation()
  }

  /**
   * Checkbox click: let the native toggle happen (preventDefault here
   * used to leave the box visually empty while the batch bar already
   * counted the row as selected — Svelte only rewrites the `checked`
   * property when the bound value changes, and the prevented native
   * toggle never happened). The selection model in App is the source
   * of truth, so after it updates, re-sync the DOM property and
   * aria-checked from the row's `checked` class. That covers the
   * cases where the model value does not change (Shift+range keeping
   * an already-checked row checked, busy rejection) and the native
   * toggle would otherwise leave the box showing the opposite state.
   */
  function checkboxClick(thread: ThreadSummary, index: number, event: MouseEvent) {
    event.stopPropagation()
    const el = event.currentTarget as HTMLInputElement
    onCheckboxClick(thread, index, event)
    requestAnimationFrame(() => {
      const row = el.closest('[data-thread-id]')
      if (!row || !el.isConnected) return
      const modelChecked = row.classList.contains('checked')
      el.checked = modelChecked
      el.setAttribute('aria-checked', String(modelChecked))
    })
  }

  function senderTitle(thread: ThreadSummary): string {
    const text = senderText(thread)
    const email = thread.from.email
    return email && !text.includes(email) ? `${text} <${email}>` : text
  }

  /** Search hit chip: total up front, per-field split in the title. */
  function matchCountTitle(thread: ThreadSummary): string {
    const c = thread.searchMatchCounts
    if (!c) return ''
    const parts: string[] = []
    if (c.subject > 0) parts.push(t('主旨 {n} 處', { n: c.subject }))
    if (c.sender > 0) parts.push(t('寄件人 {n} 處', { n: c.sender }))
    if (c.body > 0) parts.push(t('內文 {n} 處', { n: c.body }))
    const joined = parts.join(listSep())
    return displayModeState.mode === 'single'
      ? t('這封郵件共命中 {total} 處（{parts}）', { total: c.total, parts: joined })
      : t('這個對話中符合搜尋的郵件共命中 {total} 處（{parts}）', { total: c.total, parts: joined })
  }

  /** Dragging a selected row drags the whole selection; dragging an
   *  unselected row drags just it (selection itself is left alone). */
  function rowDragStart(event: DragEvent, thread: ThreadSummary) {
    if (busy || !event.dataTransfer) {
      event.preventDefault()
      return
    }
    if ((event.target as HTMLElement).closest('button, input, a')) {
      event.preventDefault()
      return
    }
    const threadIds = selectedIds.includes(thread.id) ? [...selectedIds] : [thread.id]
    event.dataTransfer.effectAllowed = 'move'
    event.dataTransfer.setData(DRAG_THREADS, JSON.stringify({ threadIds }))
    event.dataTransfer.setData(
      'text/plain',
      threadIds.length > 1 ? unitCount(displayModeState.mode, threadIds.length) : thread.subject
    )
  }

  // Roving tabindex: the whole list is ONE Tab stop (the focused /
  // opened row). Inner controls (checkbox, star, quick actions, label
  // remove) are tabindex=-1: keyboard equivalents exist (Enter opens,
  // Ctrl+Enter toggles selection, S stars, E archives, # trashes,
  // ArrowUp/Down move), and Tab no longer walks every row's buttons.
  let focusedIndex = $state(0)
  const rovingIndex = $derived.by(() => {
    const selectedIdx = selectedThreadId
      ? threads.findIndex((t) => t?.id === selectedThreadId)
      : -1
    if (selectedIdx >= 0) return selectedIdx
    return Math.min(Math.max(0, focusedIndex), Math.max(0, count - 1))
  })

  // Arrow/J/K selection moves are global (App); when focus is inside
  // the list, move DOM focus along so the roving stop and the visible
  // focus ring stay on the opened row.
  let lastFocusFollowId: string | null = null
  $effect(() => {
    const id = selectedThreadId
    if (!id || id === lastFocusFollowId) return
    lastFocusFollowId = id
    const active = document.activeElement as HTMLElement | null
    if (!active?.closest?.('[data-thread-id]')) return
    requestAnimationFrame(() => {
      const row = scrollEl?.querySelector<HTMLElement>(`[data-thread-id="${CSS.escape(id)}"]`)
      if (row && document.activeElement !== row) row.focus({ preventScroll: true })
    })
  })

  function rowKeydown(event: KeyboardEvent, thread: ThreadSummary, index: number) {
    if (event.target !== event.currentTarget) return
    if (event.key === 'Enter' || event.key === ' ') {
      // Handled here (incl. Shift/Ctrl+Enter range/toggle): do not let
      // it bubble to the global Enter shortcut and open the thread too.
      event.preventDefault()
      event.stopPropagation()
      onRowClick(thread, index, event as unknown as MouseEvent)
    }
  }
</script>


{#snippet quickActions(thread: ThreadSummary)}
  {@const qa = threadQuickActions(summaryFolders(thread))}
  {#if qa.archiveAction}
    <button
      type="button"
      class="mini-action"
      tabindex="-1"
      disabled={busy}
      onclick={() => onQuickAction(thread, qa.archiveAction!)}
      title={busy ? t('上一項操作處理中，請稍候') : `${t(qa.archiveLabel)}${qa.archiveAction === 'archive' ? ' (E)' : ''}`}
      aria-label={t('{action}「{subject}」', { action: t(qa.archiveLabel), subject: thread.subject })}
    >
      {#if qa.archiveAction === 'inbox'}<RotateCcw size={14} />{:else}<Archive size={14} />{/if}
    </button>
  {/if}
  {#if qa.canJunk}
    <button
      type="button"
      class="mini-action"
      tabindex="-1"
      disabled={busy}
      onclick={() => onQuickAction(thread, 'junk')}
      title={busy ? t('上一項操作處理中，請稍候') : t('回報為垃圾郵件')}
      aria-label={t('回報為垃圾郵件「{subject}」', { subject: thread.subject })}
    >
      <ShieldAlert size={14} />
    </button>
  {/if}
  {#if qa.canMarkReadToggle}
    <button
      type="button"
      class="mini-action"
      tabindex="-1"
      disabled={busy}
      onclick={() => onQuickAction(thread, thread.unread ? 'markRead' : 'markUnread')}
      title={busy ? t('上一項操作處理中，請稍候') : thread.unread ? t('標示為已讀') : t('標示為未讀')}
      aria-label={thread.unread ? t('標示為已讀「{subject}」', { subject: thread.subject }) : t('標示為未讀「{subject}」', { subject: thread.subject })}
    >
      {#if thread.unread}<MailOpen size={14} />{:else}<Mail size={14} />{/if}
    </button>
  {/if}
  <button
    type="button"
    class="mini-action danger"
    tabindex="-1"
    disabled={busy}
    onclick={() => onQuickAction(thread, qa.deleteAction)}
    title={busy ? t('上一項操作處理中，請稍候') : `${t(qa.deleteLabel)}${qa.deleteAction === 'trash' ? ' (#)' : ''}`}
    aria-label={t('{action}「{subject}」', { action: t(qa.deleteLabel), subject: thread.subject })}
  >
    <Trash2 size={14} />
  </button>
{/snippet}

<section class="list-pane" aria-label={t('郵件列表')}>
  <header class="list-header">
    <div class="header-row-top">
      <label
        class="check select-all"
        title={loadedCount === 0 ? (displayModeState.mode === 'single' ? t('目前沒有可選取的郵件') : t('目前沒有可選取的對話')) : busy ? t('上一項操作處理中，請稍候') : t('全選已載入的 {loaded}（共 {total}）', { loaded: unitCount(displayModeState.mode, loadedCount), total: unitCount(displayModeState.mode, count) })}
      >
        <input
          type="checkbox"
          disabled={loadedCount === 0 || busy}
          bind:this={selectAllEl}
          checked={allChecked}
          aria-checked={allChecked}
          onchange={() => {
            // Always delegate: App toggles (union all loaded, or drop
            // only the loaded rows when already all-checked) so checked
            // threads on unloaded pages are never silently cleared here.
            onSelectAll()
          }}
          aria-label={t('全選已載入的 {loaded}', { loaded: unitCount(displayModeState.mode, loadedCount) })}
        />
      </label>
      <div class="title-group">
        <h1 class="list-title">{headerTitle}</h1>
        <span class="title-count" title={unitCount(displayModeState.mode, count)}>{count}</span>
      </div>
      {#if showCategoryTabs}
        <div class="category-tabs" role="tablist" aria-label={t('郵件分類')}>
          {#each ['all', 'primary', 'updates', 'social'] as const as cat (cat)}
            <button
              type="button"
              role="tab"
              aria-selected={categoryFilter === cat}
              class:active={categoryFilter === cat}
              onclick={() => onCategoryChange(cat)}
              title={cat === 'all' ? t('顯示所有分類') : t('只顯示「{label}」', { label: t(CATEGORY_META[cat].label) })}
            >
              {cat === 'all' ? t('全部') : t(CATEGORY_META[cat].label)}
            </button>
          {/each}
        </div>
      {/if}
    </div>

    <div class="header-row-filters">
      <div class="filter-chips" role="group" aria-label={t('篩選條件')}>
        {#each [
          { id: 'all', label: t('全部') },
          { id: 'unread', label: t('未讀') },
          { id: 'starred', label: t('星號（篩選）') },
          { id: 'attachments', label: t('有附件') }
        ] as const as f (f.id)}
          <button
            type="button"
            class="filter-chip"
            class:active={viewFilter === f.id}
            aria-pressed={viewFilter === f.id}
            title={viewFilter === f.id ? t('目前顯示：{label}', { label: f.label }) : f.id === 'all' ? (displayModeState.mode === 'single' ? t('只顯示全部郵件') : t('只顯示全部對話')) : t('只顯示{label}', { label: f.label })}
            onclick={() => onFilterChange(f.id as ThreadView)}
          >
            {f.label}
          </button>
        {/each}
      </div>
      <div class="header-meta">
        {#if labelInfo}
          <span class="search-chip label-filter-chip" title={displayModeState.mode === 'single' ? t('目前只顯示標籤「{name}」的郵件（所有資料夾，「刪除的郵件」/垃圾郵件除外）', { name: labelInfo.name }) : t('目前只顯示標籤「{name}」的對話（所有資料夾，「刪除的郵件」/垃圾郵件除外）', { name: labelInfo.name })}>
            <span class="tag-dot" style:background={safeLabelColor(labelInfo.color)}></span>
            <span class="search-chip-text">{t('標籤：{name}', { name: labelInfo.name })}</span>
          </span>
        {/if}
        {#if query.trim()}
          <span class="search-chip" title={t('搜尋：{query}', { query })}>
            <Search size={11} />
            <span class="search-chip-text">{query}</span>
          </span>
          <span
            class="search-chip"
            title={t('搜尋只涵蓋已同步到本機的郵件；伺服器上較舊、未同步的郵件不會出現。可到設定「同步」調高每資料夾同步封數後重新同步補抓（調低不會刪除本機郵件）')}
          >
            <span class="search-chip-text">{t('僅搜尋本機已同步')}</span>
          </span>
        {/if}
        {#if hasActiveFilter}
          <button type="button" class="clear-filters" onclick={onClearFilters} title={t('清除搜尋與篩選')}>
            <X size={12} strokeWidth={2.4} />
            {t('清除')}
          </button>
        {/if}
        <span class="conversation-count">{unitCount(displayModeState.mode, count)}{#if loadedCount < count}{t('（已載入 {n}）', { n: loadedCount })}{/if}</span>
      </div>
    </div>
  </header>

  <div class="list-body">
    {#if loading && count === 0}
      <div class="skeletons scroll-area" role="status" aria-label={t('正在載入郵件')} aria-busy="true">
        {#if layout === 'list'}
          {#each skeletonRows as n (n)}
            <div class="skeleton-row">
              <div class="skeleton skeleton-avatar"></div>
              <div class="skeleton-lines">
                <div class="skeleton skeleton-line w-40"></div>
                <div class="skeleton skeleton-line w-75"></div>
                <div class="skeleton skeleton-line w-55"></div>
              </div>
              <div class="skeleton skeleton-thumb"></div>
            </div>
          {/each}
        {:else}
          <div class="skeleton-grid">
            {#each [0, 1, 2, 3] as n (n)}
              <div class="skeleton-card">
                <div class="skeleton skeleton-cover"></div>
                <div class="skeleton-line w-35"></div>
                <div class="skeleton skeleton-line w-85"></div>
                <div class="skeleton skeleton-line w-65"></div>
              </div>
            {/each}
          </div>
        {/if}
      </div>
    {:else if count === 0}
      <div class="empty-state">
        <div class="empty-art" aria-hidden="true">
          <span class="empty-orbit orbit-1"></span>
          <span class="empty-orbit orbit-2"></span>
          <span class="empty-disc"></span>
          <span class="empty-icon">
            {#if query.trim() || viewFilter !== 'all' || categoryFilter !== 'all'}
              <SearchX size={30} strokeWidth={1.7} />
            {:else}
              <Inbox size={30} strokeWidth={1.7} />
            {/if}
          </span>
          <span class="empty-dot dot-ember"></span>
          <span class="empty-dot dot-forest"></span>
          <span class="empty-dot dot-gold"></span>
        </div>
        <h2>{labelInfo && !query.trim() && viewFilter === 'all' && categoryFilter === 'all' ? t('標籤「{name}」還沒有郵件', { name: labelInfo.name }) : query.trim() || hasActiveFilter ? (displayModeState.mode === 'single' ? t('沒有符合條件的郵件') : t('沒有符合條件的對話')) : folder === 'drafts' ? t('還沒有草稿') : t('這裡很安靜')}</h2>
        <p>
          {#if query.trim()}
            {t('找不到符合「{query}」的郵件。搜尋只涵蓋已同步到本機的郵件，伺服器上較舊未同步的郵件不會出現；可到設定「同步」調高每資料夾同步封數後重新同步補抓。也可以試試簡短一點的關鍵字，或 from:、is:unread、has:attachment 等運算子。', { query: query.trim() })}
          {:else if labelInfo && viewFilter === 'all' && categoryFilter === 'all'}
            {displayModeState.mode === 'single' ? t('還沒有郵件加上「{name}」標籤。在郵件列表選取郵件後，用上方工具列的「標籤」加上這個標籤，就會出現在這裡。', { name: labelInfo.name }) : t('還沒有郵件加上「{name}」標籤。在郵件列表選取對話後，用上方工具列的「標籤」加上這個標籤，就會出現在這裡。', { name: labelInfo.name })}
          {:else if hasActiveFilter}
            {displayModeState.mode === 'single' ? t('目前的篩選條件沒有符合的郵件，換個條件或清除篩選再看看。') : t('目前的篩選條件沒有符合的對話，換個條件或清除篩選再看看。')}
          {:else if folder === 'drafts'}
            {t('按「新增郵件」開始撰寫，草稿會自動以 Markdown 儲存在郵件庫裡。')}
          {:else if folder === 'inbox' && !imapConfigured}
            {t('還沒有設定郵件帳號。填寫 IMAP/SMTP 後，伺服器上的郵件會同步進來並以 Markdown 儲存在郵件庫裡；也可以先匯入 .eml 檔案。')}
          {:else}
            {t('這個資料夾目前是空的。新郵件進來時，會立刻出現在這裡。')}
          {/if}
        </p>
        <div class="empty-actions">
          {#if query.trim() || viewFilter !== 'all' || categoryFilter !== 'all'}
            <button type="button" class="btn btn-primary" onclick={onClearFilters}>
              <Search size={15} />
              {t('清除搜尋與篩選')}
            </button>
          {/if}
          {#if folder === 'inbox' && !imapConfigured && onOpenSettings}
            <button type="button" class="btn btn-primary" onclick={onOpenSettings}>
              <Inbox size={15} />
              {t('設定郵件帳號')}
            </button>
          {/if}
          <button type="button" class="btn btn-soft" onclick={onCompose}>
            <SquarePen size={15} />
            {t('新增郵件')}
          </button>
        </div>
      </div>
    {:else}
      {#if loading}
        <div class="refresh-progress" aria-hidden="true"></div>
      {/if}
      <div class="list-scroll scroll-area" bind:this={scrollEl} onscroll={handleScroll}>
        <div class="virtual-canvas" style:height={`${innerHeight}px`}>
          {#if layout === 'list'}
            {#each listItems as item (item.thread?.id ?? `pending-${item.index}`)}
              {#if !item.thread}
                <article
                  class="mail-row mail-row-pending"
                  style:top={`${LIST_PAD_TOP + item.index * (ROW_H + ROW_GAP)}px`}
                  style:height={`${ROW_H}px`}
                  aria-hidden="true"
                >
                  <div class="skeleton skeleton-avatar"></div>
                  <div class="skeleton-lines">
                    <div class="skeleton skeleton-line w-40"></div>
                    <div class="skeleton skeleton-line w-75"></div>
                    <div class="skeleton skeleton-line w-55"></div>
                  </div>
                </article>
              {:else}
              {@const thread = item.thread}
              {@const unread = thread.unread}
              {@const selected = selectedThreadId === thread.id}
              {@const checked = selectedIds.includes(thread.id)}
              {@const lbls = rowLabels(thread)}
              <!-- svelte-ignore a11y_no_noninteractive_tabindex a11y_no_noninteractive_element_interactions -->
              <article
                class="mail-row"
                class:unread
                class:selected
                class:checked
                style:top={`${LIST_PAD_TOP + item.index * (ROW_H + ROW_GAP)}px`}
                style:height={`${ROW_H}px`}
                onclick={(e) => onRowClick(thread, item.index, e)}
                onkeydown={(e) => rowKeydown(e, thread, item.index)}
                draggable={!busy}
                ondragstart={(e) => rowDragStart(e, thread)}
                oncontextmenu={(e) => {
                  e.preventDefault()
                  onThreadContextMenu(thread, e)
                }}
                tabindex={item.index === rovingIndex ? 0 : -1}
                onfocus={() => (focusedIndex = item.index)}
                aria-label={displayModeState.mode === 'single' ? t('開啟郵件「{subject}」（可拖到左欄資料夾，右鍵更多操作）', { subject: thread.subject }) : t('開啟對話「{subject}」（可拖到左欄資料夾，右鍵更多操作）', { subject: thread.subject })}
                aria-current={selected ? 'true' : undefined}
                data-thread-id={thread.id}
                data-row-index={item.index}
              >
                <span class="check row-check" onclick={stop}>
                  <input
                    type="checkbox"
                    tabindex="-1"
                    disabled={busy}
                    checked={checked}
                    aria-checked={checked}
                    onclick={(e) => checkboxClick(thread, item.index, e)}
                    aria-label={t('選取「{subject}」（Ctrl 點選複選、Shift 點選範圍）', { subject: thread.subject })}
                  />
                </span>

                <div class="row-avatar">
                  <Avatar name={contactName(thread.from)} email={thread.from.email} size={compact ? 34 : 42} />
                  {#if unread}<span class="avatar-unread" aria-label={t('未讀')}></span>{/if}
                </div>

                <div class="row-main">
                  <div class="row-line1">
                    <span class="row-sender truncate" title={senderTitle(thread)}>{#each highlightParts(senderText(thread), query, 'sender') as part, i (i)}{#if part.hit}<mark class="hit">{part.text}</mark>{:else}{part.text}{/if}{/each}</span>
                    {#if thread.messageCount > 1}
                      <span class="thread-count" title={t('這個對話共有 {n} 封郵件', { n: thread.messageCount })}>
                        <MessageSquare size={10} strokeWidth={2.4} />
                        {thread.messageCount}
                      </span>
                    {/if}
                    {#if thread.searchMatchCounts && thread.searchMatchCounts.total > 0}
                      <span class="match-count-chip" title={matchCountTitle(thread)}>
                        <Search size={10} strokeWidth={2.6} />
                        {t('命中 {n} 處', { n: thread.searchMatchCounts.total })}
                      </span>
                    {/if}
                    {#if thread.draft}
                      <span class="draft-chip">{t('草稿')}</span>
                    {/if}
                    {#if thread.important}
                      <span class="important-chip">{t('重要')}</span>
                    {/if}
                    {#each lbls as lbl (lbl.id)}
                      <span class="label-tag" title={t('標籤：{name}', { name: lbl.name })} style={`--tag-color:${safeLabelColor(lbl.color)}`}>
                        <span class="tag-dot" style:background={safeLabelColor(lbl.color)}></span>
                        {lbl.name}
                        <button
                          type="button"
                          class="label-tag-remove"
                          tabindex="-1"
                          disabled={busy}
                          title={t('移除標籤「{name}」', { name: lbl.name })}
                          aria-label={t('從「{subject}」移除標籤「{name}」', { subject: thread.subject, name: lbl.name })}
                          onclick={(e) => {
                            e.stopPropagation()
                            onRemoveLabel(thread, lbl.id)
                          }}
                        >
                          <X size={10} strokeWidth={2.8} />
                        </button>
                      </span>
                    {/each}
                    {#if thread.labels.length > 2}
                      <span class="label-more" title={thread.labels.map((l) => labelMeta(l).name).join(listSep())}>
                        +{thread.labels.length - 2}
                      </span>
                    {/if}
                  </div>
                  <div class="row-subject truncate" title={thread.subject}>
                    {#each highlightParts(thread.subject, query, 'subject') as part, i (i)}
                      {#if part.hit}<mark class="hit">{part.text}</mark>{:else}{part.text}{/if}
                    {/each}
                  </div>
                  <div class="row-snippet truncate">
                    {#each highlightParts(thread.snippet, query, 'body') as part, i (i)}
                      {#if part.hit}<mark class="hit">{part.text}</mark>{:else}{part.text}{/if}
                    {/each}
                  </div>
                  {#if thread.attachments.length > 0}
                    <div class="row-foot">
                      <Paperclip size={12} strokeWidth={2} />
                      {#each thread.attachments.slice(0, 2) as att (att.id)}
                        <span class="attachment-chip" class:office={att.office}>{att.name}</span>
                      {/each}
                      {#if thread.attachmentCount > 2}
                        <span class="attachment-more">+{thread.attachmentCount - 2}</span>
                      {/if}
                    </div>
                  {/if}
                </div>

                <div class="row-side">
                  <div class="row-side-top">
                    <span class="row-time" title={formatListTime(thread.latestDate)}>{formatListTime(thread.latestDate)}</span>
                    <button
                      type="button"
                      class="icon-btn icon-btn-sm star-btn"
                      tabindex="-1"
                      disabled={busy || thread.latestFolder === 'drafts'}
                      class:is-starred={thread.starred}
                      onclick={(e) => {
                        e.stopPropagation()
                        onToggleStar(thread)
                      }}
                      title={busy ? t('上一項操作處理中，請稍候') : thread.latestFolder === 'drafts' ? t('草稿不能加星號') : thread.starred ? t('移除星號') : t('加上星號 (S)')}
                      aria-label={thread.starred ? t('移除星號「{subject}」', { subject: thread.subject }) : t('加上星號「{subject}」', { subject: thread.subject })}
                      aria-pressed={thread.starred}
                    >
                      <Star size={16} strokeWidth={2} fill={thread.starred ? 'currentColor' : 'none'} />
                    </button>
                  </div>

                  {#if thread.cover}
                    <div class="row-thumb">
                      <LazyImage src={mediaUrl(thread.cover, 176, 112)} alt={coverAlt(thread)} />
                      <div class="thumb-actions" onclick={stop}>
                        {@render quickActions(thread)}
                      </div>
                    </div>
                  {:else}
                    <div class="inline-actions" onclick={stop}>
                      {@render quickActions(thread)}
                    </div>
                  {/if}
                </div>
              </article>
              {/if}
            {/each}
          {:else}
            {#each gridRows as row (`grid-${row.row}`)}
              <div
                class="grid-row"
                style:top={`${GRID_PAD_TOP + row.row * (GRID_CARD_H + GRID_GAP)}px`}
                style:height={`${GRID_CARD_H}px`}
                style:gap={`${GRID_GAP}px`}
                style:grid-template-columns={`repeat(${gridWindow.columns}, minmax(0, 1fr))`}
              >
                {#each row.items as item (item.thread?.id ?? `pending-${item.index}`)}
                  {#if !item.thread}
                    <article class="mail-card mail-card-pending" aria-hidden="true">
                      <div class="skeleton skeleton-cover"></div>
                      <div class="skeleton-lines">
                        <div class="skeleton skeleton-line w-40"></div>
                        <div class="skeleton skeleton-line w-85"></div>
                        <div class="skeleton skeleton-line w-65"></div>
                      </div>
                    </article>
                  {:else}
                  {@const thread = item.thread}
                  {@const unread = thread.unread}
                  {@const selected = selectedThreadId === thread.id}
                  {@const checked = selectedIds.includes(thread.id)}
                  {@const lbls = rowLabels(thread)}
                  {@const pal = fallbackPalette(thread)}
                  <!-- svelte-ignore a11y_no_noninteractive_tabindex a11y_no_noninteractive_element_interactions -->
                  <article
                    class="mail-card"
                    class:unread
                    class:selected
                    class:checked
                    onclick={(e) => onRowClick(thread, item.index, e)}
                    onkeydown={(e) => rowKeydown(e, thread, item.index)}
                    draggable={!busy}
                    ondragstart={(e) => rowDragStart(e, thread)}
                    oncontextmenu={(e) => {
                      e.preventDefault()
                      onThreadContextMenu(thread, e)
                    }}
                    tabindex={item.index === rovingIndex ? 0 : -1}
                    onfocus={() => (focusedIndex = item.index)}
                    aria-label={displayModeState.mode === 'single' ? t('開啟郵件「{subject}」（可拖到左欄資料夾，右鍵更多操作）', { subject: thread.subject }) : t('開啟對話「{subject}」（可拖到左欄資料夾，右鍵更多操作）', { subject: thread.subject })}
                    aria-current={selected ? 'true' : undefined}
                    data-thread-id={thread.id}
                    data-row-index={item.index}
                  >
                    <div class="card-cover">
                      {#if thread.cover}
                        <LazyImage src={mediaUrl(thread.cover, 720, 400)} alt={coverAlt(thread)} class="cover-lazy" />
                      {:else}
                        <div
                          class="cover-fallback"
                          style:background={`linear-gradient(140deg, ${pal.bg} 0%, #f6f1e6 58%, ${pal.ring} 100%)`}
                          aria-hidden="true"
                        >
                          <span class="fallback-halo"></span>
                          <span class="fallback-initials" style:color={pal.fg}>{initials(contactName(thread.from), thread.from.email)}</span>
                          <span class="fallback-word">{t(categoryLabel(thread.category))}</span>
                        </div>
                      {/if}
                      <div class="cover-shade" aria-hidden="true"></div>

                      <div class="cover-top">
                        <span class="check card-check" onclick={stop}>
                          <input
                            type="checkbox"
                            tabindex="-1"
                            disabled={busy}
                            checked={checked}
                            aria-checked={checked}
                            onclick={(e) => checkboxClick(thread, item.index, e)}
                            aria-label={t('選取「{subject}」（Ctrl 點選複選、Shift 點選範圍）', { subject: thread.subject })}
                          />
                        </span>
                        <button
                          type="button"
                          class="glass-btn star-btn"
                          tabindex="-1"
                          disabled={busy || thread.latestFolder === 'drafts'}
                          class:is-starred={thread.starred}
                          onclick={(e) => {
                            e.stopPropagation()
                            onToggleStar(thread)
                          }}
                          title={busy ? t('上一項操作處理中，請稍候') : thread.latestFolder === 'drafts' ? t('草稿不能加星號') : thread.starred ? t('移除星號') : t('加上星號 (S)')}
                          aria-label={thread.starred ? t('移除星號「{subject}」', { subject: thread.subject }) : t('加上星號「{subject}」', { subject: thread.subject })}
                          aria-pressed={thread.starred}
                        >
                          <Star size={15} strokeWidth={2.1} fill={thread.starred ? 'currentColor' : 'none'} />
                        </button>
                      </div>

                      <div class="cover-bottom">
                        <span class="cover-cat">{t(categoryLabel(thread.category))}</span>
                        {#if unread}<span class="badge badge-unread">{t('未讀')}</span>{/if}
                        {#if thread.draft}<span class="badge">{t('草稿')}</span>{/if}
                        {#if thread.messageCount > 1}
                          <span class="badge">
                            <MessageSquare size={10} strokeWidth={2.5} />
                            {thread.messageCount}
                          </span>
                        {/if}
                        {#if thread.attachments.length > 0}
                          <span class="badge">
                            <Paperclip size={11} strokeWidth={2.3} />
                            {thread.attachmentCount}
                          </span>
                        {/if}
                        {#if thread.searchMatchCounts && thread.searchMatchCounts.total > 0}
                          <span class="badge match-count-badge" title={matchCountTitle(thread)}>
                            <Search size={10} strokeWidth={2.6} />
                            {t('命中 {n} 處', { n: thread.searchMatchCounts.total })}
                          </span>
                        {/if}
                      </div>
                      <div class="card-actions" onclick={stop}>
                        {@render quickActions(thread)}
                      </div>
                    </div>

                    <div class="card-body">
                      <div class="card-meta">
                        <Avatar name={contactName(thread.from)} email={thread.from.email} size={24} />
                        <span class="card-sender truncate" title={senderTitle(thread)}>{#each highlightParts(senderText(thread), query, 'sender') as part, i (i)}{#if part.hit}<mark class="hit">{part.text}</mark>{:else}{part.text}{/if}{/each}</span>
                        <span class="card-time">{formatListTime(thread.latestDate)}</span>
                      </div>
                      <h3 class="card-subject" title={thread.subject}>
                        {#each highlightParts(thread.subject, query, 'subject') as part, i (i)}
                          {#if part.hit}<mark class="hit">{part.text}</mark>{:else}{part.text}{/if}
                        {/each}
                      </h3>
                      <p class="card-snippet">
                        {#each highlightParts(thread.snippet, query, 'body') as part, i (i)}
                          {#if part.hit}<mark class="hit">{part.text}</mark>{:else}{part.text}{/if}
                        {/each}
                      </p>
                      <div class="card-foot">
                        {#if thread.attachments.length > 0}
                          <span class="card-attachment" title={thread.attachments.map((a) => a.name).join(listSep())}>
                            <Paperclip size={12} strokeWidth={2.1} />
                            <span class="truncate">{thread.attachments[0].name}</span>
                            {#if thread.attachmentCount > 1}<span class="card-att-more">+{thread.attachmentCount - 1}</span>{/if}
                          </span>
                        {:else if lbls.length > 0}
                          {#each lbls as lbl (lbl.id)}
                            <span class="label-tag" title={t('標籤：{name}', { name: lbl.name })} style={`--tag-color:${safeLabelColor(lbl.color)}`}>
                              <span class="tag-dot" style:background={safeLabelColor(lbl.color)}></span>
                              {lbl.name}
                              <button
                                type="button"
                                class="label-tag-remove"
                                tabindex="-1"
                                disabled={busy}
                                title={t('移除標籤「{name}」', { name: lbl.name })}
                                aria-label={t('從「{subject}」移除標籤「{name}」', { subject: thread.subject, name: lbl.name })}
                                onclick={(e) => {
                                  e.stopPropagation()
                                  onRemoveLabel(thread, lbl.id)
                                }}
                              >
                                <X size={10} strokeWidth={2.8} />
                              </button>
                            </span>
                          {/each}
                        {:else}
                          <span class="card-read-hint">{unread ? t('點擊閱讀並標示已讀') : t('已讀')}</span>
                        {/if}
                        {#if thread.attachments.length > 0 && lbls.length > 0}
                          <span class="card-foot-labels">
                            {#each lbls.slice(0, 1) as lbl (lbl.id)}
                              <span class="tag-dot" style:background={safeLabelColor(lbl.color)} title={lbl.name}></span>
                            {/each}
                          </span>
                        {/if}
                      </div>
                    </div>
                  </article>
                  {/if}
                {/each}
              </div>
            {/each}
          {/if}
        </div>
      </div>
    {/if}
  </div>
</section>

<style>
  .list-pane {
    display: flex;
    flex-direction: column;
    min-width: 0;
    min-height: 0;
    height: 100%;
    background: var(--paper);
    border-right: 1px solid var(--line);
  }

  .list-header {
    flex: none;
    padding: 8px 16px 7px 14px;
    background: linear-gradient(180deg, rgba(var(--surface-rgb), 0.96), rgba(var(--surface-rgb), 0.9));
    border-bottom: 1px solid var(--line);
  }

  .header-row-top {
    display: flex;
    align-items: center;
    gap: 8px;
    min-width: 0;
  }

  .check {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    flex: none;
    width: 24px;
    height: 24px;
    cursor: pointer;
  }

  .check input {
    width: 15px;
    height: 15px;
    margin: 0;
    accent-color: var(--forest);
    cursor: pointer;
  }

  .title-group {
    display: flex;
    align-items: baseline;
    gap: 8px;
    min-width: 0;
  }

  .list-title {
    margin: 0;
    font-family: var(--font-display);
    font-size: 24px;
    font-weight: 640;
    letter-spacing: -0.02em;
    line-height: 1.15;
    color: var(--ink);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .title-count {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    min-width: 24px;
    height: 21px;
    padding: 0 7px;
    border-radius: 7px;
    font-size: 11.5px;
    font-weight: 750;
    font-variant-numeric: tabular-nums;
    color: var(--forest);
    background: var(--forest-soft);
  }

  .category-tabs {
    display: inline-flex;
    align-items: center;
    gap: 2px;
    margin-left: auto;
    padding: 3px;
    border-radius: 10px;
    background: rgba(var(--ink-rgb), 0.055);
    flex: none;
  }

  .category-tabs button {
    height: 25px;
    padding: 0 9px;
    border-radius: 7px;
    font-size: 11.5px;
    font-weight: 650;
    color: var(--muted);
    white-space: nowrap;
    transition:
      background-color 0.16s var(--ease),
      color 0.16s var(--ease),
      box-shadow 0.16s var(--ease);
  }

  .category-tabs button:hover {
    color: var(--ink);
  }

  .category-tabs button.active {
    color: var(--forest);
    background: var(--card-strong);
    font-weight: 750;
    box-shadow: 0 2px 6px -2px rgba(var(--ink-rgb), 0.2);
  }

  .header-row-filters {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    margin-top: 6px;
    min-width: 0;
  }

  .filter-chips {
    display: flex;
    align-items: center;
    gap: 5px;
    min-width: 0;
    overflow-x: auto;
    scrollbar-width: none;
  }

  .filter-chips::-webkit-scrollbar {
    display: none;
  }

  .filter-chip {
    height: 26px;
    padding: 0 10px;
    flex: none;
    border-radius: 999px;
    font-size: 11.5px;
    font-weight: 650;
    color: var(--ink-3);
    border: 1px solid transparent;
    background: transparent;
    white-space: nowrap;
    transition:
      background-color 0.15s var(--ease),
      color 0.15s var(--ease),
      border-color 0.15s var(--ease);
  }

  .filter-chip:hover {
    background: rgba(var(--ink-rgb), 0.055);
    color: var(--ink);
  }

  .filter-chip.active {
    color: var(--forest);
    background: var(--forest-soft);
    border-color: rgba(var(--forest-rgb), 0.16);
    font-weight: 750;
  }

  .header-meta {
    display: flex;
    align-items: center;
    gap: 7px;
    flex: none;
    min-width: 0;
  }

  .conversation-count {
    font-size: 11px;
    font-weight: 650;
    color: var(--faint);
    white-space: nowrap;
  }

  .search-chip {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    max-width: 150px;
    height: 24px;
    padding: 0 8px;
    border-radius: 7px;
    font-size: 11px;
    font-weight: 650;
    color: var(--ember-deep);
    background: var(--ember-soft);
  }

  .search-chip-text {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .clear-filters {
    display: inline-flex;
    align-items: center;
    gap: 3px;
    height: 24px;
    padding: 0 7px;
    border-radius: 7px;
    font-size: 11px;
    font-weight: 700;
    color: var(--ink-3);
    background: rgba(var(--ink-rgb), 0.06);
    white-space: nowrap;
  }

  .clear-filters:hover {
    color: var(--ink);
    background: rgba(var(--ink-rgb), 0.11);
  }

  .list-body {
    position: relative;
    flex: 1;
    min-height: 0;
  }

  .refresh-progress {
    position: absolute;
    top: 0;
    left: 0;
    right: 0;
    height: 2px;
    z-index: 5;
    overflow: hidden;
    background: rgba(var(--forest-rgb), 0.1);
  }

  .refresh-progress::after {
    content: '';
    position: absolute;
    top: 0;
    left: 0;
    width: 38%;
    height: 100%;
    border-radius: 999px;
    background: linear-gradient(90deg, transparent, var(--forest-bright), var(--ember), transparent);
    animation: progress-slide 1.1s ease-in-out infinite;
  }

  @keyframes progress-slide {
    0% {
      transform: translateX(-110%);
    }
    100% {
      transform: translateX(300%);
    }
  }

  .list-scroll {
    position: absolute;
    inset: 0;
    overflow-y: auto;
    overflow-x: hidden;
    scroll-behavior: auto;
  }

  .mail-row-pending {
    display: flex;
    align-items: center;
    gap: 14px;
    padding: 0 18px;
    pointer-events: none;
  }
  .mail-card-pending {
    display: flex;
    flex-direction: column;
    gap: 12px;
    padding: 14px;
    pointer-events: none;
  }
  .virtual-canvas {
    position: relative;
    width: 100%;
  }

  /* ---------- List rows ---------- */
  .mail-row {
    position: absolute;
    left: 12px;
    right: 10px;
    display: grid;
    grid-template-columns: 22px 42px minmax(0, 1fr) 92px;
    align-items: start;
    column-gap: 10px;
    padding: 11px 10px 10px 4px;
    border-radius: 15px;
    border: 1px solid transparent;
    background: transparent;
    cursor: pointer;
    contain: layout style;
    transition:
      background-color 0.16s var(--ease),
      box-shadow 0.18s var(--ease),
      border-color 0.18s var(--ease);
  }

  .mail-row:hover {
    background: rgba(var(--card-rgb), 0.9);
    border-color: var(--line-soft);
  }

  .mail-row.unread {
    background: var(--card-strong);
    border-color: var(--line-soft);
    box-shadow: 0 10px 24px -22px rgba(var(--ink-rgb), 0.42);
  }

  .mail-row.unread::before {
    content: '';
    position: absolute;
    left: -1px;
    top: 16px;
    bottom: 16px;
    width: 3px;
    border-radius: 0 4px 4px 0;
    background: linear-gradient(180deg, #f68558, var(--ember));
  }

  .mail-row.unread:hover {
    background: var(--card-strong);
    border-color: rgba(var(--ink-rgb), 0.12);
  }

  .mail-row.selected {
    background: var(--forest-soft);
    border-color: rgba(var(--forest-rgb), 0.42);
    box-shadow:
      0 0 0 3px rgba(var(--forest-rgb), 0.08),
      0 16px 28px -24px rgba(20, 50, 38, 0.5);
  }

  .mail-row.selected.unread {
    background: linear-gradient(180deg, var(--card-strong) 0%, var(--forest-mist) 100%);
  }

  .row-check {
    margin-top: 9px;
    opacity: 0.55;
    transition: opacity 0.15s var(--ease);
  }

  .mail-row:hover .row-check,
  .mail-row.selected .row-check,
  .mail-row.checked .row-check {
    opacity: 1;
  }

  .row-avatar {
    position: relative;
    margin-top: 1px;
  }

  .avatar-unread {
    position: absolute;
    right: -1px;
    bottom: -1px;
    width: 11px;
    height: 11px;
    border-radius: 50%;
    background: var(--ember);
    border: 2.5px solid var(--card-strong);
    box-shadow: 0 2px 5px rgba(var(--ember-rgb), 0.4);
  }

  .mail-row:not(.unread) .row-avatar {
    opacity: 0.92;
  }

  .row-main {
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 1px;
  }

  .row-line1 {
    display: flex;
    align-items: center;
    gap: 5px;
    min-width: 0;
    height: 19px;
  }

  .row-sender {
    font-size: 13px;
    font-weight: 650;
    color: var(--ink-2);
    letter-spacing: -0.005em;
  }

  .mail-row.unread .row-sender {
    font-weight: 800;
    color: var(--ink);
  }

  .thread-count {
    display: inline-flex;
    align-items: center;
    gap: 2px;
    flex: none;
    height: 18px;
    padding: 0 5px;
    border-radius: 6px;
    font-size: 10px;
    font-weight: 750;
    color: var(--ink-3);
    background: rgba(var(--ink-rgb), 0.06);
  }

  .draft-chip {
    flex: none;
    height: 18px;
    padding: 0 6px;
    border-radius: 6px;
    font-size: 10px;
    font-weight: 750;
    line-height: 18px;
    color: var(--ember-deep);
    background: var(--ember-soft);
  }

  .important-chip {
    flex: none;
    height: 18px;
    padding: 0 6px;
    border-radius: 6px;
    font-size: 10px;
    font-weight: 750;
    line-height: 18px;
    color: var(--warn-text);
    /* 0.16 tint over a selected row fell to 4.35:1 (sakura);
       0.1 keeps >= 4.5 in every theme/state. Locked by
       lib/listChipContrast.test.ts. */
    background: rgba(var(--gold-rgb), 0.1);
  }

  .label-tag {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    flex: none;
    height: 19px;
    padding: 0 6px 0 5px;
    border-radius: 6px;
    font-size: 10.5px;
    font-weight: 700;
    /* ink-2, not ink-3: on the gold label tint over a selected row
       ink-3 fell to 4.40:1 (graphite). Locked by
       lib/listChipContrast.test.ts. */
    color: var(--ink-2);
    background: color-mix(in srgb, var(--tag-color) var(--tag-tint), transparent);
    white-space: nowrap;
  }

  .tag-dot {
    width: 6px;
    height: 6px;
    border-radius: 50%;
    flex: none;
  }

  .label-more {
    flex: none;
    font-size: 10.5px;
    font-weight: 700;
    /* muted, not faint: faint fell to 4.04:1 on an unread row
       (lavender). Locked by lib/listChipContrast.test.ts. */
    color: var(--muted);
  }

  .row-subject {
    font-size: 13.5px;
    font-weight: 560;
    color: var(--ink-2);
    line-height: 1.4;
    letter-spacing: -0.004em;
  }

  .mail-row.unread .row-subject {
    font-weight: 780;
    color: var(--ink);
  }

  .row-snippet {
    font-size: 12.5px;
    color: var(--muted);
    line-height: 1.45;
  }

  .row-foot {
    display: flex;
    align-items: center;
    gap: 5px;
    margin-top: 3px;
    height: 18px;
    min-width: 0;
    color: var(--faint);
    overflow: hidden;
  }

  .attachment-chip {
    max-width: 128px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    height: 18px;
    line-height: 17px;
    padding: 0 6px;
    border-radius: 5px;
    font-size: 10.5px;
    font-weight: 600;
    color: var(--ink-3);
    background: rgba(var(--ink-rgb), 0.055);
    border: 1px solid var(--line-soft);
  }

  .attachment-chip.office {
    /* var(--forest), NOT a hardcoded dark green: #1d4f3f was ~1.15:1
       on selected rows in the dark-scheme themes. The tint alpha
       stays 0.08 — raising it moves the chip bg toward the text
       colour and drops below 4.5:1 (seasalt selected). Locked by
       lib/listChipContrast.test.ts. */
    color: var(--forest);
    background: rgba(var(--forest-rgb), 0.08);
    border-color: rgba(var(--forest-rgb), 0.25);
  }

  .attachment-more {
    font-size: 10.5px;
    font-weight: 700;
    color: var(--muted);
  }

  .row-side {
    display: flex;
    flex-direction: column;
    align-items: flex-end;
    gap: 3px;
    min-width: 0;
  }

  .row-side-top {
    display: flex;
    align-items: center;
    justify-content: flex-end;
    gap: 0;
    height: 24px;
    width: 100%;
  }

  .row-time {
    font-size: 10.5px;
    font-weight: 650;
    color: var(--faint);
    white-space: nowrap;
    font-variant-numeric: tabular-nums;
    margin-right: 2px;
  }

  .mail-row.unread .row-time {
    color: var(--ember-deep);
  }

  .star-btn {
    color: var(--faint);
    opacity: 0.8;
  }

  .star-btn:hover {
    opacity: 1;
  }

  .star-btn.is-starred {
    color: var(--star);
    opacity: 1;
    background: rgba(201, 138, 18, 0.12);
  }

  .row-thumb {
    position: relative;
    width: 84px;
    height: 44px;
    border-radius: 10px;
    overflow: hidden;
    box-shadow: inset 0 0 0 1px var(--line-soft);
    flex: none;
  }

  .row-thumb :global(.lazy-image) {
    width: 100%;
    height: 100%;
  }

  .thumb-actions {
    position: absolute;
    inset: 0;
    display: flex;
    align-items: center;
    justify-content: center;
    gap: 1px;
    background: rgba(var(--surface-rgb), 0.88);
    backdrop-filter: blur(6px);
    opacity: 0;
    visibility: hidden;
    pointer-events: none;
    transform: translateY(3px);
    transition:
      opacity 0.16s var(--ease),
      transform 0.16s var(--ease),
      visibility 0s linear 0.16s;
  }

  .mail-row:focus-within .thumb-actions {
    opacity: 1;
    visibility: visible;
    pointer-events: auto;
    transform: translateY(0);
    transition:
      opacity 0.16s var(--ease),
      transform 0.16s var(--ease);
  }

  .inline-actions {
    display: flex;
    align-items: center;
    justify-content: flex-end;
    gap: 1px;
    opacity: 0;
    visibility: hidden;
    pointer-events: none;
    transform: translateY(-2px);
    transition:
      opacity 0.16s var(--ease),
      transform 0.16s var(--ease),
      visibility 0s linear 0.16s;
  }

  .mail-row:focus-within .inline-actions {
    opacity: 1;
    visibility: visible;
    pointer-events: auto;
    transform: translateY(0);
    transition:
      opacity 0.16s var(--ease),
      transform 0.16s var(--ease);
  }

  .mini-action {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 26px;
    height: 26px;
    border-radius: 8px;
    color: var(--ink-3);
    transition:
      background-color 0.14s var(--ease),
      color 0.14s var(--ease);
  }

  .mini-action:hover {
    background: rgba(var(--ink-rgb), 0.08);
    color: var(--ink);
  }

  .mini-action.danger:hover:not(:disabled) {
    background: rgba(var(--rose-rgb), 0.12);
    color: var(--rose);
  }

  .mini-action:disabled {
    opacity: 0.4;
    cursor: not-allowed;
  }

  .mail-row:focus-visible,
  .mail-card:focus-visible {
    outline: 2px solid rgba(var(--forest-rgb), 0.55);
    outline-offset: 2px;
  }

  .card-actions {
    position: absolute;
    top: 44px;
    right: 10px;
    z-index: 3;
    display: flex;
    flex-direction: column;
    gap: 4px;
    padding: 4px;
    border-radius: 11px;
    background: rgba(var(--surface-rgb), 0.88);
    backdrop-filter: blur(8px);
    box-shadow: 0 8px 20px -10px rgba(var(--ink-rgb), 0.45);
    opacity: 0;
    visibility: hidden;
    pointer-events: none;
    transform: translateX(4px);
    transition:
      opacity 0.16s var(--ease),
      transform 0.16s var(--ease),
      visibility 0s linear 0.16s;
  }

  .mail-card:focus-within .card-actions {
    opacity: 1;
    visibility: visible;
    pointer-events: auto;
    transform: translateX(0);
    transition:
      opacity 0.16s var(--ease),
      transform 0.16s var(--ease);
  }

  mark.hit {
    background: rgba(var(--ember-rgb), 0.2);
    color: inherit;
    padding: 0 2px;
    border-radius: 4px;
  }

  .match-count-chip {
    flex: none;
    display: inline-flex;
    align-items: center;
    gap: 3px;
    padding: 1px 7px;
    border-radius: 999px;
    font-size: 10.5px;
    font-weight: 800;
    color: var(--ember-deep, var(--ember));
    /* Opaque ember-soft (the draft-chip pair): a translucent ember
       tint over a selected row fell to 4.00:1 (light), and even a
       0.04 tint stayed below 4.5:1. Locked by
       lib/listChipContrast.test.ts. */
    background: var(--ember-soft);
    border: 1px solid rgba(var(--ember-rgb), 0.35);
    white-space: nowrap;
  }

  .match-count-badge {
    gap: 3px;
  }

  /* ---------- Grid cards ---------- */
  .grid-row {
    /* Height/gap are stamped inline from LIST_METRICS (single
       source shared with the virtualizer); do not restate here. */
    position: absolute;
    left: 18px;
    right: 18px;
    display: grid;
  }

  .mail-card {
    position: relative;
    display: flex;
    flex-direction: column;
    height: 100%;
    min-width: 0;
    border-radius: 20px;
    overflow: hidden;
    background: var(--card-strong);
    border: 1px solid var(--line-soft);
    box-shadow: 0 10px 26px -24px rgba(var(--ink-rgb), 0.35);
    cursor: pointer;
    contain: layout style paint;
    transition:
      transform 0.22s var(--ease-out),
      box-shadow 0.22s var(--ease),
      border-color 0.22s var(--ease);
  }

  .mail-card:hover {
    transform: translateY(-3px);
    border-color: rgba(var(--ink-rgb), 0.14);
    box-shadow: 0 24px 42px -26px rgba(15, 38, 28, 0.48);
  }

  .mail-card.unread {
    border-color: rgba(var(--forest-rgb), 0.2);
  }

  .mail-card.unread::before {
    content: '';
    position: absolute;
    top: 0;
    left: 0;
    right: 0;
    height: 3px;
    z-index: 5;
    background: linear-gradient(90deg, var(--ember), #f7a06f 60%, transparent);
  }

  .mail-card.selected {
    border-color: rgba(var(--forest-rgb), 0.6);
    box-shadow:
      0 0 0 3px rgba(var(--forest-rgb), 0.13),
      0 24px 42px -26px rgba(15, 38, 28, 0.48);
  }

  .card-cover {
    position: relative;
    flex: none;
    height: 148px;
    overflow: hidden;
    background: var(--paper);
  }

  .card-cover :global(.cover-lazy) {
    width: 100%;
    height: 100%;
  }

  .cover-fallback {
    position: relative;
    width: 100%;
    height: 100%;
    display: flex;
    align-items: center;
    justify-content: center;
    overflow: hidden;
  }

  .fallback-halo {
    position: absolute;
    width: 180px;
    height: 180px;
    right: -46px;
    top: -62px;
    border-radius: 50%;
    border: 22px solid rgba(255, 255, 255, 0.35);
  }

  .fallback-initials {
    font-family: var(--font-display);
    font-size: 48px;
    font-weight: 600;
    letter-spacing: -0.03em;
    opacity: 0.82;
  }

  .fallback-word {
    position: absolute;
    left: 14px;
    bottom: 10px;
    font-size: 10px;
    font-weight: 750;
    letter-spacing: 0.12em;
    color: rgba(var(--ink-rgb), 0.35);
  }

  .cover-shade {
    position: absolute;
    inset: 0;
    background: linear-gradient(180deg, rgba(10, 24, 17, 0.32) 0%, transparent 34%, transparent 62%, rgba(10, 24, 17, 0.42) 100%);
    pointer-events: none;
  }

  .cover-top {
    position: absolute;
    top: 9px;
    left: 10px;
    right: 10px;
    display: flex;
    align-items: center;
    justify-content: space-between;
    z-index: 2;
  }

  .card-check {
    width: 26px;
    height: 26px;
    border-radius: 9px;
    background: rgba(var(--surface-rgb), 0.82);
    backdrop-filter: blur(8px);
    box-shadow: inset 0 0 0 1px rgba(255, 255, 255, 0.4);
    opacity: 0.72;
    transition:
      opacity 0.16s var(--ease),
      background-color 0.16s var(--ease);
  }

  .mail-card:hover .card-check,
  .mail-card.checked .card-check {
    opacity: 1;
  }

  .glass-btn {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 28px;
    height: 28px;
    border-radius: 9px;
    color: #fffaf2;
    background: rgba(16, 32, 24, 0.38);
    backdrop-filter: blur(8px);
    box-shadow: inset 0 0 0 1px rgba(255, 255, 255, 0.18);
    transition:
      background-color 0.16s var(--ease),
      color 0.16s var(--ease),
      transform 0.16s var(--ease);
  }

  .glass-btn:hover {
    background: rgba(16, 32, 24, 0.55);
  }

  .glass-btn:active {
    transform: scale(0.92);
  }

  .glass-btn.is-starred {
    color: #ffc94d;
    background: rgba(40, 29, 8, 0.52);
  }

  .cover-bottom {
    position: absolute;
    left: 11px;
    right: 11px;
    bottom: 9px;
    display: flex;
    align-items: center;
    gap: 5px;
    z-index: 2;
  }

  .cover-cat {
    display: inline-flex;
    align-items: center;
    height: 21px;
    padding: 0 8px;
    border-radius: 7px;
    font-size: 10.5px;
    font-weight: 750;
    color: #fffaf2;
    background: rgba(13, 28, 21, 0.72);
    backdrop-filter: blur(8px);
    box-shadow: inset 0 0 0 1px rgba(255, 255, 255, 0.12);
    letter-spacing: 0.02em;
  }

  .badge {
    display: inline-flex;
    align-items: center;
    gap: 3px;
    height: 21px;
    padding: 0 7px;
    border-radius: 7px;
    font-size: 10.5px;
    font-weight: 750;
    color: #fffaf2;
    background: rgba(18, 38, 29, 0.5);
    backdrop-filter: blur(8px);
    box-shadow: inset 0 0 0 1px rgba(255, 255, 255, 0.12);
    margin-left: auto;
  }

  .badge + .badge {
    margin-left: 0;
  }

  .badge-unread {
    color: #fff;
    background: linear-gradient(180deg, var(--btn-ember-top), var(--btn-ember-bottom));
    box-shadow: 0 4px 10px -4px rgba(226, 92, 42, 0.7);
  }

  .badge-unread + .badge {
    margin-left: 0;
  }

  .cover-bottom .badge:first-of-type:not(.badge-unread) {
    margin-left: auto;
  }

  .card-body {
    display: flex;
    flex-direction: column;
    flex: 1;
    min-height: 0;
    padding: 11px 13px 10px;
  }

  .card-meta {
    display: flex;
    align-items: center;
    gap: 7px;
    min-width: 0;
    height: 24px;
  }

  .card-sender {
    flex: 1;
    font-size: 12px;
    font-weight: 700;
    color: var(--ink-2);
  }

  .mail-card.unread .card-sender {
    color: var(--ink);
    font-weight: 800;
  }

  .card-time {
    flex: none;
    font-size: 10.5px;
    font-weight: 650;
    color: var(--faint);
    font-variant-numeric: tabular-nums;
  }

  .mail-card.unread .card-time {
    color: var(--ember-deep);
  }

  .card-subject {
    margin: 7px 0 0;
    font-family: var(--font-display);
    font-size: 16px;
    font-weight: 600;
    line-height: 1.3;
    letter-spacing: -0.012em;
    color: var(--ink-2);
    display: -webkit-box;
    -webkit-line-clamp: 2;
    line-clamp: 2;
    -webkit-box-orient: vertical;
    overflow: hidden;
  }

  .mail-card.unread .card-subject {
    color: var(--ink);
    font-weight: 660;
  }

  .card-snippet {
    margin: 5px 0 0;
    font-size: 12px;
    line-height: 1.55;
    color: var(--muted);
    display: -webkit-box;
    -webkit-line-clamp: 2;
    line-clamp: 2;
    -webkit-box-orient: vertical;
    overflow: hidden;
    flex: 1;
    min-height: 0;
  }

  .card-foot {
    display: flex;
    align-items: center;
    gap: 6px;
    height: 24px;
    margin-top: 6px;
    min-width: 0;
  }

  .card-attachment {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    max-width: 100%;
    height: 22px;
    padding: 0 7px;
    border-radius: 7px;
    font-size: 10.5px;
    font-weight: 650;
    color: var(--ink-3);
    background: rgba(var(--ink-rgb), 0.055);
    border: 1px solid var(--line-soft);
    min-width: 0;
  }

  .card-att-more {
    flex: none;
    /* ink-3, not muted: muted inside the chip tint fell to 4.33:1
       (lavender). Locked by lib/listChipContrast.test.ts. */
    color: var(--ink-3);
    font-weight: 750;
  }

  .card-foot-labels {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    flex: none;
    margin-left: auto;
  }

  .card-read-hint {
    font-size: 10.5px;
    font-weight: 600;
    color: var(--faint);
  }

  /* ---------- Empty / skeleton ---------- */
  .skeletons {
    position: absolute;
    inset: 0;
    overflow: hidden;
    padding: 16px 14px;
  }

  .skeleton-row {
    display: flex;
    align-items: center;
    gap: 13px;
    height: 92px;
    margin-bottom: 10px;
    padding: 0 12px;
    border-radius: 15px;
    background: rgba(var(--card-rgb), 0.55);
  }

  .skeleton-avatar {
    width: 42px;
    height: 42px;
    border-radius: 50%;
    flex: none;
  }

  .skeleton-lines {
    flex: 1;
    display: flex;
    flex-direction: column;
    gap: 9px;
  }

  .skeleton-line {
    height: 11px;
  }

  .skeleton-thumb {
    width: 80px;
    height: 44px;
    border-radius: 10px;
    flex: none;
  }

  .w-35 {
    width: 35%;
  }
  .w-40 {
    width: 40%;
  }
  .w-55 {
    width: 55%;
  }
  .w-65 {
    width: 65%;
  }
  .w-75 {
    width: 75%;
  }
  .w-85 {
    width: 85%;
  }

  .skeleton-grid {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(230px, 1fr));
    gap: 16px;
  }

  .skeleton-card {
    padding: 0 0 16px;
    border-radius: 20px;
    overflow: hidden;
    background: rgba(var(--card-rgb), 0.6);
    display: flex;
    flex-direction: column;
    gap: 10px;
  }

  .skeleton-cover {
    height: 148px;
    border-radius: 0;
    margin-bottom: 2px;
  }

  .skeleton-card .skeleton-line {
    margin-left: 14px;
  }

  .empty-state {
    position: absolute;
    inset: 0;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    text-align: center;
    padding: 28px 30px 48px;
    animation: fade-up 0.4s var(--ease-out);
  }

  .empty-art {
    position: relative;
    width: 150px;
    height: 150px;
    display: flex;
    align-items: center;
    justify-content: center;
    margin-bottom: 14px;
  }

  .empty-disc {
    position: absolute;
    width: 104px;
    height: 104px;
    border-radius: 50%;
    background: linear-gradient(140deg, var(--card), var(--paper));
    box-shadow:
      0 24px 40px -26px rgba(var(--ink-rgb), 0.35),
      inset 0 0 0 1px rgba(var(--ink-rgb), 0.06);
  }

  .empty-orbit {
    position: absolute;
    border-radius: 50%;
    border: 1.5px dashed rgba(var(--forest-rgb), 0.24);
  }

  .orbit-1 {
    width: 136px;
    height: 136px;
  }

  .orbit-2 {
    width: 164px;
    height: 164px;
    border-color: rgba(var(--ember-rgb), 0.18);
  }

  .empty-icon {
    position: relative;
    z-index: 1;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    color: var(--forest);
  }

  .empty-dot {
    position: absolute;
    border-radius: 50%;
  }

  .dot-ember {
    width: 13px;
    height: 13px;
    right: 16px;
    top: 22px;
    background: var(--ember);
    box-shadow: 0 4px 10px -2px rgba(var(--ember-rgb), 0.6);
  }

  .dot-forest {
    width: 8px;
    height: 8px;
    left: 18px;
    bottom: 34px;
    background: var(--forest-bright);
  }

  .dot-gold {
    width: 6px;
    height: 6px;
    left: 34px;
    top: 22px;
    background: var(--gold);
  }

  .empty-state h2 {
    margin: 0;
    font-family: var(--font-display);
    font-size: 23px;
    font-weight: 640;
    letter-spacing: -0.02em;
    color: var(--ink);
  }

  .empty-state p {
    margin: 9px 0 0;
    max-width: 350px;
    font-size: 13px;
    line-height: 1.75;
    color: var(--muted);
  }

  .empty-actions {
    display: flex;
    flex-wrap: wrap;
    justify-content: center;
    gap: 8px;
    margin-top: 18px;
  }

  @media (max-width: 560px) {
    /* Category tabs used to vanish here with no other entry point.
       Wrap them onto their own row under the title instead, with
       horizontal scrolling if they still do not fit. */
    .header-row-top {
      flex-wrap: wrap;
    }
    .category-tabs {
      order: 3;
      flex-basis: 100%;
      margin-left: 0;
      overflow-x: auto;
      scrollbar-width: none;
    }
    .category-tabs::-webkit-scrollbar {
      display: none;
    }
    .category-tabs button {
      flex: 1;
      padding: 0 6px;
    }
    .conversation-count {
      display: none;
    }
    .list-header {
      padding: 8px 12px 7px 10px;
    }
    .list-title {
      font-size: 22px;
    }
    .mail-row {
      left: 8px;
      right: 6px;
      grid-template-columns: 20px 36px minmax(0, 1fr) 0px;
      column-gap: 8px;
    }
    .mail-row .row-side {
      display: none;
    }
    .row-avatar :global(.avatar) {
      width: 36px !important;
      height: 36px !important;
    }
  }
  .label-tag-remove {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 24px;
    height: 24px;
    margin: -5px -8px -5px -4px;
    border-radius: 50%;
    color: inherit;
    opacity: 0;
    visibility: hidden;
    pointer-events: none;
    transition: opacity 0.12s var(--ease), background-color 0.12s var(--ease), visibility 0s linear 0.12s;
  }

  .mail-row:focus-within .label-tag-remove,
  .mail-card:focus-within .label-tag-remove,
  .label-tag-remove:focus-visible {
    opacity: 0.85;
    visibility: visible;
    pointer-events: auto;
    transition: opacity 0.12s var(--ease), background-color 0.12s var(--ease);
  }

  .label-tag-remove:hover:not(:disabled) {
    opacity: 1;
    background: rgba(var(--ink-rgb), 0.14);
  }

  .label-filter-chip .tag-dot {
    width: 7px;
    height: 7px;
    border-radius: 50%;
    flex: none;
  }

  /* Ctrl/Shift multi-select must be unmistakable at a glance. */
  .mail-row.checked,
  .mail-card.checked {
    outline: 2px solid var(--forest);
    outline-offset: -2px;
  }

  /* Touch devices have no hover. Permanently showing quick actions
     would put a live delete button where a row tap lands, so actions
     appear only on the selected/checked row: the first tap opens the
     row (actions are pointer-events:none until then), the second tap
     can use them. Toolbar/reader actions remain the always-available
     equivalent entry. */
  @media (hover: none) {
    .mail-row.selected .inline-actions,
    .mail-row.checked .inline-actions,
    .mail-row.selected .thumb-actions,
    .mail-row.checked .thumb-actions,
    .mail-card.selected .card-actions,
    .mail-card.checked .card-actions {
      opacity: 1;
      visibility: visible;
      pointer-events: auto;
      transform: none;
    }
    .mail-row.selected .label-tag-remove,
    .mail-row.checked .label-tag-remove,
    .mail-card.selected .label-tag-remove,
    .mail-card.checked .label-tag-remove {
      opacity: 0.85;
      visibility: visible;
      pointer-events: auto;
    }
    .mini-action {
      width: 30px;
      height: 30px;
    }
  }

  /* Hover reveal only where hover is real: a touch tap synthesizes
     :hover before click dispatch, so an ungated .mail-row:hover rule
     would resurrect the hidden delete button under the tapping
     finger and the click would land on it. */
  @media (hover: hover) {
    .mail-row:hover .inline-actions,
    .mail-row:hover .thumb-actions,
    .mail-card:hover .card-actions {
      opacity: 1;
      visibility: visible;
      pointer-events: auto;
      transform: none;
      transition:
        opacity 0.16s var(--ease),
        transform 0.16s var(--ease);
    }
    .mail-row:hover .label-tag-remove,
    .mail-card:hover .label-tag-remove {
      opacity: 0.85;
      visibility: visible;
      pointer-events: auto;
      transition: opacity 0.12s var(--ease), background-color 0.12s var(--ease);
    }
  }

  /* ---------- Compact density (Outlook-like) ---------- */
  :global(html[data-density='compact']) .list-header {
    padding: 6px 14px 5px 12px;
  }
  :global(html[data-density='compact']) .list-title {
    font-size: 19px;
  }
  :global(html[data-density='compact']) .header-row-filters {
    margin-top: 4px;
  }
  :global(html[data-density='compact']) .mail-row {
    left: 8px;
    right: 6px;
    grid-template-columns: 22px 34px minmax(0, 1fr) 84px;
    column-gap: 8px;
    padding: 7px 8px 6px 4px;
    border-radius: 11px;
  }
  :global(html[data-density='compact']) .row-check {
    margin-top: 6px;
  }
  :global(html[data-density='compact']) .row-line1 {
    height: 18px;
  }
  :global(html[data-density='compact']) .row-sender {
    font-size: 12.5px;
  }
  :global(html[data-density='compact']) .row-subject {
    font-size: 13px;
    line-height: 1.32;
  }
  :global(html[data-density='compact']) .row-snippet {
    font-size: 12px;
    line-height: 1.35;
  }
  :global(html[data-density='compact']) .row-foot {
    margin-top: 2px;
    height: 17px;
  }
  :global(html[data-density='compact']) .row-thumb {
    width: 76px;
    height: 36px;
  }

</style>
