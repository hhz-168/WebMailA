<script lang="ts">
  import {
    Archive,
    AtSign,
    ChevronRight,
    Copy,
    Database,
    FilePen,
    Folder,
    FolderOpen,
    Image as ImageIcon,
    Inbox,
    PanelLeftClose,
    PanelLeftOpen,
    Pencil,
    Plus,
    Send,
    ShieldAlert,
    SquarePen,
    Star,
    Trash2,
    Zap
  } from '@lucide/svelte'
  import type { AppInfo, FolderInfo, LabelInfo, ThreadView } from '@/lib/types'
  import { perfStats } from '@/lib/stats.svelte'
  import { copyText } from '@/lib/api'
  import { pushToast } from '@/lib/toast.svelte'
  import { LABEL_COLORS, nextLabelColor, safeLabelColor } from '@/lib/labels'
  import { popover } from '@/lib/popover'
  import { ancestorPaths, buildFolderTree, flattenFolderTree } from '@/lib/folderTree'
  import { DRAG_FOLDER, DRAG_THREADS, dragKind, getActiveFolderDrag, setActiveFolderDrag } from '@/lib/drag'
  import { isInSubtree } from '@/lib/folderOps'
  import { isImeComposing } from '@/lib/ime'
  import { tailPath } from '@/lib/format'
  import { displayModeState } from '@/lib/displayMode.svelte'
  import { folderLabel } from '@/lib/format'
  import { t } from '@/lib/i18n.svelte'

  export interface SidebarFolderRef {
    /** Display path on the server (null when the special folder does not exist yet). */
    path: string | null
    localId: string
    custom: boolean
    specialUse: string | null
    selectable: boolean
    synced: boolean
    /** False for synthetic hierarchy nodes that do not exist on the server. */
    exists: boolean
  }

  interface Props {
    folders: FolderInfo[]
    labels: LabelInfo[]
    appInfo: AppInfo
    activeFolder: string
    activeLabel: string | null
    open: boolean
    /** Desktop icon-rail mode (mobile uses the overlay `open` instead). */
    collapsed?: boolean
    onSelectFolder: (folder: string) => void
    onSelectLabel: (label: string) => void
    onCompose: () => void
    onClose: () => void
    onToggleCollapsed: () => void
    onFolderContextMenu: (folder: SidebarFolderRef, event: MouseEvent) => void
    onCreateFolder: (parentPath: string | null) => void
    onDropThreads: (target: SidebarFolderRef, threadIds: string[]) => void
    onDropFolder: (sourcePath: string, targetParentPath: string | null) => void
    onCreateLabel: (name: string, color: string) => Promise<LabelInfo | null>
    onUpdateLabel: (label: LabelInfo, name: string, color: string) => Promise<boolean>
    onDeleteLabel: (label: LabelInfo) => Promise<boolean>
  }

  let {
    folders,
    labels,
    appInfo,
    activeFolder,
    activeLabel,
    open,
    collapsed = false,
    onSelectFolder,
    onSelectLabel,
    onCompose,
    onClose,
    onToggleCollapsed,
    onFolderContextMenu,
    onCreateFolder,
    onDropThreads,
    onDropFolder,
    onCreateLabel,
    onUpdateLabel,
    onDeleteLabel
  }: Props = $props()

  // Mobile overlay closed: remove from tab order / accessibility tree
  // (transform alone left every folder button focusable off-screen).
  let isMobile = $state(false)
  $effect(() => {
    const mq = window.matchMedia('(max-width: 980px)')
    const update = () => (isMobile = mq.matches)
    update()
    mq.addEventListener('change', update)
    return () => mq.removeEventListener('change', update)
  })
  const mobileClosed = $derived(isMobile && !open)

  interface FolderRow {
    id: string
    label: string
    icon: typeof Inbox
    hint: string
    count: number
    countKind: 'unread' | 'total' | 'none'
  }

  const FOLDER_ICONS: Record<string, typeof Inbox> = {
    inbox: Inbox,
    starred: Star,
    sent: Send,
    drafts: FilePen,
    archive: Archive,
    junk: ShieldAlert,
    trash: Trash2
  }

  const folderRows = $derived<FolderRow[]>(
    ['inbox', 'starred', 'sent', 'drafts', 'archive', 'junk', 'trash'].map((id) => {
      const info = folders.find((f) => f.id === id)
      const single = displayModeState.mode === 'single'
      const unread = (single ? info?.emailUnread : info?.unread) ?? info?.unread ?? 0
      const total = (single ? info?.emailTotal : info?.total) ?? info?.total ?? 0
      if (id === 'junk') {
        // Outlook shows the total count on Junk (not unread): junk is
        // triaged by volume, and most of it is never opened, so an
        // unread badge would just keep growing. Tooltip still shows
        // both numbers. Drafts likewise shows total (below).
        return {
          id,
          label: folderLabel(id),
          icon: FOLDER_ICONS[id],
          hint: t('{unread} 封未讀 · 共 {total} 封', { unread, total }),
          count: total,
          countKind: total > 0 ? 'total' : 'none'
        }
      }
      if (id === 'drafts') {
        return {
          id,
          label: folderLabel(id),
          icon: FOLDER_ICONS[id],
          hint: t('{n} 封草稿', { n: total }),
          count: total,
          countKind: total > 0 ? 'total' : 'none'
        }
      }
      return {
        id,
        label: folderLabel(id),
        icon: FOLDER_ICONS[id],
        hint:
          id === 'inbox'
            ? t('{n} 封未讀', { n: unread })
            : t('{unread} 封未讀 · 共 {total} 封', { unread, total }),
        count: unread,
        countKind: unread > 0 ? 'unread' : 'none'
      }
    })
  )

  const customFolders = $derived(folders.filter((f) => f.custom))
  // Only selectable folders get an icon in the collapsed rail; the
  // expanded sidebar renders the full hierarchy tree.
  const railFolders = $derived(customFolders.filter((f) => f.selectable !== false))
  const folderTree = $derived(buildFolderTree(customFolders, displayModeState.mode))

  const TREE_COLLAPSED_KEY = 'webmaila.folderTree.collapsed'
  function loadCollapsedPaths(): Set<string> {
    try {
      const raw = localStorage.getItem(TREE_COLLAPSED_KEY)
      const arr = raw ? (JSON.parse(raw) as unknown) : []
      return new Set(Array.isArray(arr) ? arr.filter((v) => typeof v === 'string') : [])
    } catch {
      return new Set()
    }
  }
  let collapsedPaths = $state<Set<string>>(loadCollapsedPaths())
  const treeRows = $derived(flattenFolderTree(folderTree, collapsedPaths))

  function toggleTreeNode(path: string) {
    const next = new Set(collapsedPaths)
    if (next.has(path)) next.delete(path)
    else next.add(path)
    collapsedPaths = next
    try {
      localStorage.setItem(TREE_COLLAPSED_KEY, JSON.stringify([...next]))
    } catch {
      // storage unavailable: expansion just won't persist
    }
  }

  // Always reveal the folder currently being viewed.
  $effect(() => {
    const active = customFolders.find((f) => f.id === activeFolder)
    const ancestors = ancestorPaths(active)
    if (ancestors.some((a) => collapsedPaths.has(a))) {
      const next = new Set(collapsedPaths)
      for (const a of ancestors) next.delete(a)
      collapsedPaths = next
      try {
        localStorage.setItem(TREE_COLLAPSED_KEY, JSON.stringify([...next]))
      } catch {
        // ignore
      }
    }
  })

  let copied = $state(false)

  async function copyVaultPath() {
    const ok = await copyText(appInfo.vaultDir)
    if (ok) {
      copied = true
      pushToast(t('已複製 Markdown 郵件庫路徑'), 'success', appInfo.vaultDir)
      setTimeout(() => (copied = false), 1600)
    } else {
      pushToast(t('無法存取剪貼簿'), 'error')
    }
  }

  function pickFolder(id: string) {
    onSelectFolder(id)
    onClose()
  }

  function pickLabel(id: string) {
    onSelectLabel(id)
    onClose()
  }

  // ---- Drag & drop targets (mail rows/cards, folder tree nodes) ----
  let dropKey = $state<string | null>(null)
  const delimiter = $derived(customFolders.find((f) => f.delimiter)?.delimiter || '/')

  function canDropOn(target: SidebarFolderRef, event: DragEvent): boolean {
    const kind = dragKind(event)
    if (!kind) return false
    if (kind === 'threads') {
      // Mail can land on any real mailbox view except starred/drafts.
      return target.localId !== 'starred' && target.localId !== 'drafts' && target.selectable
    }
    // Folder drag: re-parent under target (must exist on the server,
    // and must not be the dragged folder or inside its own subtree —
    // highlighting those then no-opping on drop reads as broken).
    if (target.path === null || !target.exists) return false
    const source = getActiveFolderDrag()
    return !source || !isInSubtree(target.path, source, delimiter)
  }

  function handleDragOver(key: string, target: SidebarFolderRef, event: DragEvent) {
    if (!canDropOn(target, event)) return
    event.preventDefault()
    if (event.dataTransfer) event.dataTransfer.dropEffect = 'move'
    dropKey = key
  }

  function handleDrop(target: SidebarFolderRef, event: DragEvent) {
    const kind = dragKind(event)
    dropKey = null
    if (!kind || !canDropOn(target, event)) return
    event.preventDefault()
    try {
      if (kind === 'threads') {
        const payload = JSON.parse(event.dataTransfer?.getData(DRAG_THREADS) || '{}')
        if (Array.isArray(payload.threadIds) && payload.threadIds.length > 0) {
          onDropThreads(target, payload.threadIds)
        }
      } else {
        const payload = JSON.parse(event.dataTransfer?.getData(DRAG_FOLDER) || '{}')
        if (typeof payload.path === 'string' && target.path) {
          // Dropping on itself / its own subtree is a no-op (App also guards).
          if (!isInSubtree(target.path, payload.path, delimiter)) {
            onDropFolder(payload.path, target.path)
          }
        }
      }
    } catch {
      // malformed payload: ignore the drop
    }
  }

  function specialRef(rowId: string): SidebarFolderRef {
    const info = folders.find((f) => f.id === rowId)
    return {
      path: info?.imapName ?? null,
      localId: rowId,
      custom: false,
      specialUse: info?.specialUse ?? (rowId === 'inbox' ? null : rowId),
      selectable: info?.selectable !== false,
      synced: info?.synced === true,
      exists: (info?.imapName ?? null) !== null
    }
  }

  // Label editor (create / rename / recolor). Rendered as a floating
  // popover portalled to <body>: inline inside the sidebar scroll area it
  // was clipped by the compose block above and the vault card below
  // whenever the window was short.
  let editor = $state<{ mode: 'create' } | { mode: 'edit'; label: LabelInfo } | null>(null)
  let editorAnchor = $state<HTMLElement | null>(null)
  let editorEl: HTMLDivElement | undefined = $state()
  let editorName = $state('')
  let editorColor = $state<string>(LABEL_COLORS[0])
  let editorBusy = $state(false)
  let editorInputEl: HTMLInputElement | undefined = $state()

  function openCreateLabel(event: MouseEvent) {
    editorAnchor = event.currentTarget as HTMLElement
    editor = { mode: 'create' }
    editorName = ''
    editorColor = nextLabelColor(labels)
    // Double rAF: the popover is visibility:hidden until its own
    // placement frame runs; focusing in the first frame is a no-op.
    requestAnimationFrame(() => requestAnimationFrame(() => editorInputEl?.focus()))
  }

  function openEditLabel(label: LabelInfo, anchor?: HTMLElement | null) {
    if (anchor) editorAnchor = anchor
    editor = { mode: 'edit', label }
    editorName = label.name
    editorColor = label.color
    requestAnimationFrame(() => requestAnimationFrame(() => editorInputEl?.focus()))
  }

  $effect(() => {
    if (!editor) return
    const onDown = (event: MouseEvent) => {
      const target = event.target as Node
      if (editorEl?.contains(target) || editorAnchor?.contains(target)) return
      editor = null
    }
    const onKey = (event: KeyboardEvent) => {
      if (event.key === 'Escape' && !isImeComposing(event)) {
        event.preventDefault()
        event.stopPropagation()
        editor = null
      }
    }
    window.addEventListener('mousedown', onDown)
    window.addEventListener('keydown', onKey, true)
    return () => {
      window.removeEventListener('mousedown', onDown)
      window.removeEventListener('keydown', onKey, true)
    }
  })

  async function saveEditor() {
    if (!editor || editorBusy || !editorName.trim()) return
    editorBusy = true
    try {
      const ok =
        editor.mode === 'create'
          ? (await onCreateLabel(editorName.trim(), editorColor)) !== null
          : await onUpdateLabel(editor.label, editorName.trim(), editorColor)
      if (ok) editor = null
    } finally {
      editorBusy = false
    }
  }

  /**
   * Roving tabindex for the folder/label lists: one Tab stop (the
   * active item), ArrowUp/Down/Home/End move focus within the list,
   * ArrowRight/Left expand/collapse tree nodes. Without this, Tab
   * walked every folder, label and per-label action button.
   */
  function navKeydown(event: KeyboardEvent) {
    if (isImeComposing(event)) return
    const target = event.target as HTMLElement | null
    const current = target?.closest?.('[data-roving]') as HTMLElement | null
    if (!current) return
    const nav = current.closest('nav')
    if (!nav) return
    if (event.key === 'ArrowRight' || event.key === 'ArrowLeft') {
      const toggle = current
        .closest('.tree-row')
        ?.querySelector<HTMLButtonElement>('.tree-toggle')
      if (toggle) {
        const expanded = toggle.getAttribute('aria-expanded') === 'true'
        if ((event.key === 'ArrowRight') !== expanded) {
          event.preventDefault()
          event.stopPropagation()
          toggle.click()
        }
      }
      return
    }
    const delta =
      event.key === 'ArrowDown' ? 1 : event.key === 'ArrowUp' ? -1 : 0
    if (!delta && event.key !== 'Home' && event.key !== 'End') return
    const items = [...nav.querySelectorAll<HTMLElement>('[data-roving]')].filter(
      (el) => el.offsetParent !== null || el === document.activeElement
    )
    const idx = items.indexOf(current)
    if (idx === -1) return
    const next =
      event.key === 'Home'
        ? items[0]
        : event.key === 'End'
          ? items[items.length - 1]
          : items[Math.min(items.length - 1, Math.max(0, idx + delta))]
    if (next && next !== current) {
      event.preventDefault()
      event.stopPropagation()
      next.focus()
    }
  }

  async function deleteFromEditor() {
    if (!editor || editor.mode !== 'edit' || editorBusy) return
    editorBusy = true
    try {
      if (await onDeleteLabel(editor.label)) editor = null
    } finally {
      editorBusy = false
    }
  }
</script>

<aside
  class="sidebar"
  class:open
  class:collapsed
  aria-label={t('郵件資料夾與標籤')}
  aria-hidden={mobileClosed || undefined}
  inert={mobileClosed || undefined}
>
  <div class="sidebar-glow" aria-hidden="true"></div>

  <div class="sidebar-top">
    <button class="compose-btn" onclick={onCompose} title={t('撰寫新郵件 (C)')} aria-label={t('撰寫新郵件')}>
      <span class="compose-icon"><SquarePen size={17} strokeWidth={2.2} /></span>
      <span class="compose-label">{t('新增郵件')}</span>
      <span class="kbd kbd-dark compose-kbd">C</span>
    </button>
    <button
      type="button"
      class="collapse-btn"
      onclick={onToggleCollapsed}
      title={collapsed ? t('展開左欄') : t('折疊左欄')}
      aria-label={collapsed ? t('展開左欄') : t('折疊左欄')}
      aria-expanded={!collapsed}
    >
      {#if collapsed}<PanelLeftOpen size={16} />{:else}<PanelLeftClose size={16} />{/if}
      {#if !collapsed}<span>{t('折疊左欄')}</span>{/if}
    </button>
  </div>

  <nav class="sidebar-scroll scroll-dark scroll-area" aria-label={t('資料夾')} onkeydown={navKeydown}>
    <div class="side-section-label">{t('信箱')}</div>
    <ul class="nav-list">
      {#each folderRows as row (row.id)}
        {@const Icon = row.icon}
        {@const active = !activeLabel && activeFolder === row.id}
        <li>
          <button
            class="nav-item"
            class:active
            data-roving
            data-folder={row.id}
            tabindex={active ? 0 : -1}
            class:drop-target={dropKey === `special:${row.id}`}
            onclick={() => pickFolder(row.id)}
            oncontextmenu={(e) => {
              e.preventDefault()
              onFolderContextMenu(specialRef(row.id), e)
            }}
            ondragover={(e) => handleDragOver(`special:${row.id}`, specialRef(row.id), e)}
            ondragleave={() => {
              if (dropKey === `special:${row.id}`) dropKey = null
            }}
            ondrop={(e) => handleDrop(specialRef(row.id), e)}
            title={collapsed ? t('{label}（{hint}）', { label: row.label, hint: row.hint }) : row.hint}
            aria-label={row.label}
            aria-current={active ? 'page' : undefined}
          >
            <Icon size={17} strokeWidth={active ? 2.25 : 1.9} class="nav-icon" />
            <span class="nav-label">{row.label}</span>
            {#if row.countKind !== 'none'}
              <span class="nav-count" class:total={row.countKind === 'total'}>{row.count}</span>
            {/if}
          </button>
        </li>
      {/each}
    </ul>

    {#if customFolders.length > 0 || appInfo.imapConfigured}
      <div class="side-section-head">
        <span
          class="side-section-label"
          class:drop-target-label={dropKey === 'root'}
          title={t('拖拉資料夾到這裡可搬到根目錄')}
          ondragover={(e) => {
            if (dragKind(e) === 'folder') {
              e.preventDefault()
              dropKey = 'root'
            }
          }}
          ondragleave={() => {
            if (dropKey === 'root') dropKey = null
          }}
          ondrop={(e) => {
            dropKey = null
            try {
              const payload = JSON.parse(e.dataTransfer?.getData(DRAG_FOLDER) || '{}')
              if (typeof payload.path === 'string') {
                e.preventDefault()
                onDropFolder(payload.path, null)
              }
            } catch {
              // ignore malformed payload
            }
          }}>{t('伺服器資料夾')}</span
        >
        <button
          type="button"
          class="side-add-btn"
          onclick={() => onCreateFolder(null)}
          title={t('在根目錄新增伺服器資料夾')}
          aria-label={t('新增伺服器資料夾')}
        >
          <Plus size={13} strokeWidth={2.4} />
        </button>
      </div>
      {#if customFolders.length === 0}
        <div class="labels-empty">{t('尚無自訂伺服器資料夾，點 + 建立，或在資料夾上按右鍵建子資料夾。')}</div>
      {/if}
      {#if collapsed}
        <!-- Icon rail: hierarchy cannot be drawn at 64px, so list the
             selectable folders flat; the tooltip carries the full path
             so same-named leaves stay distinguishable. -->
        <ul class="nav-list">
          {#each railFolders as folder (folder.id)}
            {@const active = !activeLabel && activeFolder === folder.id}
            <li>
              <button
                class="nav-item"
                class:active
                data-roving
                tabindex={active ? 0 : -1}
                class:drop-target={dropKey === `rail:${folder.id}`}
                onclick={() => pickFolder(folder.id)}
                oncontextmenu={(e) => {
                  e.preventDefault()
                  onFolderContextMenu(
                    {
                      path: folder.imapName ?? null,
                      localId: folder.id,
                      custom: true,
                      specialUse: folder.specialUse ?? null,
                      selectable: folder.selectable !== false,
                      synced: folder.synced === true,
                      exists: true
                    },
                    e
                  )
                }}
                ondragover={(e) =>
                  handleDragOver(
                    `rail:${folder.id}`,
                    {
                      path: folder.imapName ?? null,
                      localId: folder.id,
                      custom: true,
                      specialUse: folder.specialUse ?? null,
                      selectable: true,
                      synced: folder.synced === true,
                      exists: true
                    },
                    e
                  )}
                ondragleave={() => {
                  if (dropKey === `rail:${folder.id}`) dropKey = null
                }}
                ondrop={(e) =>
                  handleDrop(
                    {
                      path: folder.imapName ?? null,
                      localId: folder.id,
                      custom: true,
                      specialUse: folder.specialUse ?? null,
                      selectable: true,
                      synced: folder.synced === true,
                      exists: true
                    },
                    e
                  )}
                title={t('{name}：{unread} 封未讀 · 共 {total} 封', { name: folder.imapName ?? folder.name ?? folder.id, unread: displayModeState.mode === 'single' ? (folder.emailUnread ?? folder.unread) : folder.unread, total: displayModeState.mode === 'single' ? (folder.emailTotal ?? folder.total) : folder.total })}
                aria-label={t('資料夾 {name}', { name: folder.imapName ?? folder.name ?? folder.id })}
                aria-current={active ? 'page' : undefined}
              >
                <Folder size={17} strokeWidth={active ? 2.25 : 1.9} class="nav-icon" />
                <span class="nav-label">{folder.name ?? folder.imapName ?? folder.id}</span>
                {#if (displayModeState.mode === 'single' ? (folder.emailUnread ?? folder.unread) : folder.unread) > 0}
                  <span class="nav-count">{displayModeState.mode === 'single' ? (folder.emailUnread ?? folder.unread) : folder.unread}</span>
                {/if}
              </button>
            </li>
          {/each}
        </ul>
      {:else}
        <ul class="nav-list folder-tree" role="tree" aria-label={t('伺服器資料夾樹')}>
          {#each treeRows as row (row.node.path)}
            {@const node = row.node}
            {@const active = !activeLabel && node.folderId !== null && activeFolder === node.folderId}
            {@const badge = !row.expanded && row.hasChildren ? node.subtreeUnread : node.unread}
            <li role="treeitem" aria-expanded={row.hasChildren ? row.expanded : undefined} aria-selected={active}>
              <div
                class="tree-row"
                class:active
                class:intermediate={!node.selectable}
                class:drop-target={dropKey === `tree:${node.path}`}
                style:padding-left="{4 + node.depth * 15}px"
                draggable={node.folderId !== null}
                ondragstart={(e) => {
                  if (!e.dataTransfer) return
                  setActiveFolderDrag(node.path)
                  e.dataTransfer.effectAllowed = 'move'
                  e.dataTransfer.setData(
                    DRAG_FOLDER,
                    JSON.stringify({ path: node.path, localId: node.folderId })
                  )
                }}
                ondragend={() => {
                  dropKey = null
                  setActiveFolderDrag(null)
                }}
                oncontextmenu={(e) => {
                  e.preventDefault()
                  onFolderContextMenu(
                    {
                      path: node.path,
                      localId: node.folderId ?? `imap:${node.path}`,
                      custom: true,
                      specialUse: null,
                      selectable: node.selectable,
                      synced: customFolders.find((f) => f.id === node.folderId)?.synced === true,
                      exists: node.folderId !== null
                    },
                    e
                  )
                }}
                ondragover={(e) =>
                  handleDragOver(
                    `tree:${node.path}`,
                    {
                      path: node.path,
                      localId: node.folderId ?? `imap:${node.path}`,
                      custom: true,
                      specialUse: null,
                      selectable: node.folderId !== null,
                      synced: false,
                      exists: node.folderId !== null
                    },
                    e
                  )}
                ondragleave={() => {
                  if (dropKey === `tree:${node.path}`) dropKey = null
                }}
                ondrop={(e) =>
                  handleDrop(
                    {
                      path: node.path,
                      localId: node.folderId ?? `imap:${node.path}`,
                      custom: true,
                      specialUse: null,
                      selectable: node.folderId !== null,
                      synced: false,
                      exists: node.folderId !== null
                    },
                    e
                  )}
              >
                {#if row.hasChildren}
                  <button
                    type="button"
                    tabindex="-1"
                    class="tree-toggle"
                    class:expanded={row.expanded}
                    onclick={() => toggleTreeNode(node.path)}
                    title={row.expanded ? t('收合「{path}」', { path: node.path }) : t('展開「{path}」', { path: node.path })}
                    aria-label={row.expanded ? t('收合 {path}', { path: node.path }) : t('展開 {path}', { path: node.path })}
                    aria-expanded={row.expanded}
                  >
                    <ChevronRight size={13} strokeWidth={2.4} />
                  </button>
                {:else}
                  <span class="tree-toggle-spacer"></span>
                {/if}
                <button
                  type="button"
                  class="tree-item"
                  data-roving
                  tabindex={active ? 0 : -1}
                  onclick={() => {
                    if (node.selectable && node.folderId) pickFolder(node.folderId)
                    else if (row.hasChildren) toggleTreeNode(node.path)
                  }}
                  title={node.selectable
                    ? t('{path}：{unread} 封未讀 · 共 {total} 封', { path: node.path, unread: node.unread, total: node.total })
                    : t('{path}（上層資料夾，未同步或不可選取，點擊展開/收合）', { path: node.path })}
                  aria-label={t('資料夾 {name}', { name: node.path })}
                  aria-current={active ? 'page' : undefined}
                >
                  {#if row.hasChildren && row.expanded}
                    <FolderOpen size={16} strokeWidth={active ? 2.25 : 1.9} class="nav-icon" />
                  {:else}
                    <Folder size={16} strokeWidth={active ? 2.25 : 1.9} class="nav-icon" />
                  {/if}
                  <span class="nav-label">{node.name}</span>
                  {#if badge > 0}
                    <span class="nav-count" title={!row.expanded && row.hasChildren ? t('含子資料夾共 {n} 封未讀', { n: badge }) : undefined}>{badge}</span>
                  {/if}
                </button>
              </div>
            </li>
          {/each}
        </ul>
      {/if}
    {/if}

    <div class="side-divider"></div>

    <div class="side-section-head">
      <span class="side-section-label">{t('標籤')}</span>
      <span class="side-section-head-right">
        <span class="side-section-meta">{t('{n} 個', { n: labels.length })}</span>
        <button
          type="button"
          class="side-add-btn"
          onclick={openCreateLabel}
          title={t('新增標籤')}
          aria-label={t('新增標籤')}
        >
          <Plus size={13} strokeWidth={2.4} />
        </button>
      </span>
    </div>

    {#if editor}
      <div class="label-editor" data-shortcut-shield bind:this={editorEl} use:popover={{ anchor: editorAnchor }} role="dialog" aria-label={editor.mode === 'create' ? t('新增標籤') : t('編輯標籤')}>
        <div class="label-editor-title">{editor.mode === 'create' ? t('新增標籤') : t('編輯標籤「{name}」', { name: editor.label.name })}</div>
        <input
          bind:this={editorInputEl}
          bind:value={editorName}
          class="label-editor-input"
          type="text"
          placeholder={t('標籤名稱')}
          aria-label={t('標籤名稱')}
          maxlength="40"
          onkeydown={(e) => {
            if (e.key === 'Enter' && !isImeComposing(e)) {
              e.preventDefault()
              void saveEditor()
            } else if (e.key === 'Escape' && !isImeComposing(e)) {
              e.stopPropagation()
              editor = null
            }
          }}
        />
        <div class="label-palette" role="radiogroup" aria-label={t('標籤顏色')}>
          {#each LABEL_COLORS as color (color)}
            <button
              type="button"
              class="palette-dot"
              class:selected={editorColor === color}
              style:background={color}
              title={color}
              aria-label={t('顏色 {color}', { color })}
              aria-checked={editorColor === color}
              role="radio"
              onclick={() => (editorColor = color)}
            ></button>
          {/each}
          <input type="color" class="palette-custom" bind:value={editorColor} title={t('自選顏色')} aria-label={t('自選顏色')} />
        </div>
        <div class="label-editor-actions">
          {#if editor.mode === 'edit'}
            <button type="button" class="editor-btn danger" disabled={editorBusy} onclick={() => void deleteFromEditor()}>
              {t('刪除')}
            </button>
          {/if}
          <span class="editor-spacer"></span>
          <button type="button" class="editor-btn" disabled={editorBusy} onclick={() => (editor = null)}>{t('取消')}</button>
          <button
            type="button"
            class="editor-btn primary"
            disabled={editorBusy || !editorName.trim()}
            onclick={() => void saveEditor()}
          >
            {editor.mode === 'create' ? t('建立') : t('儲存')}
          </button>
        </div>
      </div>
    {/if}

    <ul class="nav-list labels-list">
      {#each labels as label (label.id)}
        {@const active = activeLabel === label.id}
        <li class="label-row">
          <button
            class="nav-item label-item"
            class:active
            data-roving
            tabindex={active ? 0 : -1}
            onclick={() => pickLabel(label.id)}
            oncontextmenu={(e) => {
              e.preventDefault()
              openEditLabel(label, e.currentTarget as HTMLElement)
            }}
            title={collapsed
              ? t('標籤「{name}」：{unread} 封未讀 / 共 {total} 封', { name: label.name, unread: displayModeState.mode === 'single' ? (label.emailUnread ?? label.unread) : label.unread, total: displayModeState.mode === 'single' ? (label.emailTotal ?? label.total) : label.total })
              : t('{name}：{unread} 封未讀 / 共 {total} 封（右鍵編輯）', { name: label.name, unread: displayModeState.mode === 'single' ? (label.emailUnread ?? label.unread) : label.unread, total: displayModeState.mode === 'single' ? (label.emailTotal ?? label.total) : label.total })}
            aria-label={t('標籤 {name}', { name: label.name })}
            aria-current={active ? 'page' : undefined}
          >
            <span class="label-dot" style:background={safeLabelColor(label.color)}></span>
            <span class="nav-label">{label.name}</span>
            {#if (displayModeState.mode === 'single' ? (label.emailUnread ?? label.unread) : label.unread) > 0}
              <span class="nav-count">{displayModeState.mode === 'single' ? (label.emailUnread ?? label.unread) : label.unread}</span>
            {:else if (displayModeState.mode === 'single' ? (label.emailTotal ?? label.total) : label.total) > 0}
              <span class="label-total">{displayModeState.mode === 'single' ? (label.emailTotal ?? label.total) : label.total}</span>
            {/if}
          </button>
          <span class="label-row-actions">
            <button
              type="button"
              class="label-row-btn"
              tabindex="-1"
              title={t('編輯標籤「{name}」（改名/改色/刪除）', { name: label.name })}
              aria-label={t('編輯標籤 {name}', { name: label.name })}
              onclick={(e) => openEditLabel(label, e.currentTarget as HTMLElement)}
            >
              <Pencil size={12} />
            </button>
            <button
              type="button"
              class="label-row-btn danger"
              tabindex="-1"
              title={t('刪除標籤「{name}」（只移除標記，不刪郵件）', { name: label.name })}
              aria-label={t('刪除標籤 {name}', { name: label.name })}
              onclick={() => void onDeleteLabel(label)}
            >
              <Trash2 size={12} />
            </button>
          </span>
        </li>
      {/each}
      {#if labels.length === 0}
        <li class="labels-empty">{t('尚無標籤，點右上 + 建立，或在工具列標籤選單輸入名稱建立。')}</li>
      {/if}
    </ul>

    <div class="side-divider"></div>

    <div class="side-note">
      <div class="side-note-row">
        <AtSign size={13} />
        <span>{t('每封郵件都是一個 Markdown 檔')}</span>
      </div>
      <p>{t('郵件、附件與修改紀錄都留在你的硬碟裡，隨時可以用任何編輯器打開，也能用 Git 備份。')}</p>
    </div>
  </nav>

  <div class="vault-card">
    <div class="vault-head">
      <span class="vault-icon"><Database size={15} strokeWidth={2} /></span>
      <div class="vault-title">
        <strong>{t('Markdown 郵件庫')}</strong>
        <span>{appInfo.demo ? t('示範資料 · 可自由操作') : t('本機資料庫')} · v{appInfo.version}</span>
      </div>
    </div>
    <button
      class="vault-path"
      onclick={copyVaultPath}
      title={t('{path}\n點擊複製完整路徑', { path: appInfo.vaultDir })}
      aria-label={t('Markdown 郵件庫路徑 {path}，點擊複製', { path: appInfo.vaultDir })}
    >
      <span class="vault-path-text">{tailPath(appInfo.vaultDir)}</span>
      <span class="vault-copy" class:copied aria-hidden="true">{copied ? '✓' : ''}<Copy size={12} /></span>
    </button>
    <div class="vault-stats">
      <span class="vault-stat" title={t('虛擬化清單：只有目前視窗內的項目會出現在 DOM 中')}>
        <Zap size={12} />
        {t('僅渲染 {rendered}/{total} 封', { rendered: perfStats.renderedItems, total: perfStats.totalItems })}
      </span>
      <span class="vault-stat" title={t('圖片只在進入可視區域時才向伺服器載入')}>
        <ImageIcon size={12} />
        {t('載入 {n} 張圖', { n: perfStats.loadedImages })}
      </span>
    </div>
  </div>
</aside>

<style>
  .sidebar {
    position: relative;
    display: flex;
    flex-direction: column;
    min-height: 0;
    height: 100%;
    color: #f4eee2;
    background: linear-gradient(178deg, var(--sidebar-1) 0%, var(--sidebar-2) 46%, var(--sidebar-3) 100%);
    overflow: hidden;
    isolation: isolate;
  }

  .sidebar-glow {
    position: absolute;
    inset: 0;
    pointer-events: none;
    z-index: -1;
    background:
      radial-gradient(320px 220px at 8% 0%, rgba(var(--band-glow-rgb), 0.36), transparent 70%),
      radial-gradient(280px 260px at 100% 86%, rgba(var(--ember-rgb), 0.16), transparent 72%);
  }

  .sidebar-glow::after {
    content: '';
    position: absolute;
    inset: 0;
    opacity: 0.35;
    background-image: url("data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' width='140' height='140'%3E%3Cfilter id='n'%3E%3CfeTurbulence type='fractalNoise' baseFrequency='0.85' numOctaves='2' stitchTiles='stitch'/%3E%3CfeColorMatrix type='saturate' values='0'/%3E%3C/filter%3E%3Crect width='100%25' height='100%25' filter='url(%23n)' opacity='0.08'/%3E%3C/svg%3E");
  }

  .sidebar-top {
    padding: 16px 14px 10px;
    flex: none;
  }

  .compose-btn {
    position: relative;
    display: flex;
    align-items: center;
    gap: 10px;
    width: 100%;
    height: 48px;
    padding: 0 12px 0 10px;
    border-radius: 16px;
    color: #fffaf3;
    background: linear-gradient(180deg, var(--btn-ember-top) 0%, var(--ember-solid) 52%, var(--btn-ember-bottom) 100%);
    box-shadow:
      0 16px 30px -14px rgba(226, 92, 42, 0.8),
      0 2px 0 rgba(255, 255, 255, 0.24) inset,
      0 -2px 0 rgba(120, 38, 10, 0.22) inset;
    transition:
      transform 0.18s var(--ease),
      filter 0.18s var(--ease),
      box-shadow 0.18s var(--ease);
  }

  .compose-btn:hover {
    filter: brightness(1.05) saturate(1.04);
    transform: translateY(-1px);
    box-shadow:
      0 20px 34px -14px rgba(226, 92, 42, 0.86),
      0 2px 0 rgba(255, 255, 255, 0.26) inset;
  }

  .compose-btn:active {
    transform: translateY(0) scale(0.992);
  }

  .compose-icon {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 30px;
    height: 30px;
    flex: none;
    border-radius: 10px;
    background: rgba(255, 255, 255, 0.16);
    box-shadow: inset 0 0 0 1px rgba(255, 255, 255, 0.12);
  }

  .compose-label {
    font-size: 14px;
    font-weight: 750;
    letter-spacing: 0.01em;
  }

  .compose-kbd {
    margin-left: auto;
  }

  .sidebar-scroll {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    padding: 6px 12px 12px;
  }

  .side-section-label {
    padding: 6px 10px;
    font-size: 10.5px;
    font-weight: 750;
    letter-spacing: 0.13em;
    text-transform: uppercase;
    color: rgba(244, 238, 226, 0.68);
  }

  .side-section-head {
    display: flex;
    align-items: baseline;
    justify-content: space-between;
  }

  .side-section-meta {
    font-size: 10.5px;
    font-weight: 650;
    color: rgba(244, 238, 226, 0.56);
    padding-right: 10px;
  }

  .nav-list {
    list-style: none;
    margin: 0;
    padding: 0;
    display: flex;
    flex-direction: column;
    gap: 2px;
  }

  .nav-item {
    position: relative;
    display: flex;
    align-items: center;
    gap: 11px;
    width: 100%;
    height: 38px;
    padding: 0 10px;
    border-radius: 11px;
    color: rgba(244, 238, 226, 0.74);
    font-size: 13.5px;
    font-weight: 600;
    letter-spacing: 0.005em;
    text-align: left;
    transition:
      background-color 0.16s var(--ease),
      color 0.16s var(--ease),
      transform 0.16s var(--ease);
  }

  .nav-item:hover {
    background: rgba(255, 255, 255, 0.075);
    color: #fffaf0;
  }

  .nav-item:active {
    transform: scale(0.992);
  }

  .nav-item.active {
    background: linear-gradient(180deg, #fbf7ee 0%, #f1eadc 100%);
    color: #16281f;
    font-weight: 750;
    box-shadow:
      0 10px 20px -12px rgba(0, 0, 0, 0.55),
      inset 0 1px 0 rgba(255, 255, 255, 0.8);
  }

  .nav-item.active::before {
    content: '';
    position: absolute;
    left: -12px;
    top: 50%;
    width: 3px;
    height: 18px;
    border-radius: 0 3px 3px 0;
    background: var(--ember);
    transform: translateY(-50%);
    box-shadow: 0 0 12px rgba(var(--ember-rgb), 0.8);
  }

  .nav-icon {
    flex: none;
    opacity: 0.82;
  }

  .nav-item.active .nav-icon {
    opacity: 1;
    color: var(--forest);
  }

  /* Semantic folder icon colours (Outlook-style). The sidebar band is
     dark in every theme, so inactive icons use the bright -on-dark
     values; the active row is a light cream pill in every theme, so
     it switches to the darker -on-light values for contrast. */
  .sidebar {
    --folder-inbox-on-dark: #7cc4ff;
    --folder-inbox-on-light: #0f6cbd;
    --folder-starred-on-dark: #ffd34d;
    --folder-starred-on-light: #a16207;
    --folder-sent-on-dark: #6ee7a0;
    --folder-sent-on-light: #15803d;
    --folder-drafts-on-dark: #c3cad4;
    --folder-drafts-on-light: #5b6675;
    --folder-archive-on-dark: #5fd68b;
    --folder-archive-on-light: #166534;
    --folder-junk-on-dark: #ffb84d;
    --folder-junk-on-light: #b45309;
    --folder-trash-on-dark: #ff8a7a;
    --folder-trash-on-light: #c81e1e;
    --folder-custom-on-dark: #ffcf6b;
    --folder-custom-on-light: #b45309;
  }
  .nav-item[data-folder='inbox'] :global(.nav-icon) { color: var(--folder-inbox-on-dark); }
  .nav-item[data-folder='starred'] :global(.nav-icon) { color: var(--folder-starred-on-dark); }
  .nav-item[data-folder='sent'] :global(.nav-icon) { color: var(--folder-sent-on-dark); }
  .nav-item[data-folder='drafts'] :global(.nav-icon) { color: var(--folder-drafts-on-dark); }
  .nav-item[data-folder='archive'] :global(.nav-icon) { color: var(--folder-archive-on-dark); }
  .nav-item[data-folder='junk'] :global(.nav-icon) { color: var(--folder-junk-on-dark); }
  .nav-item[data-folder='trash'] :global(.nav-icon) { color: var(--folder-trash-on-dark); }
  .nav-item.active[data-folder='inbox'] :global(.nav-icon) { color: var(--folder-inbox-on-light); }
  .nav-item.active[data-folder='starred'] :global(.nav-icon) { color: var(--folder-starred-on-light); }
  .nav-item.active[data-folder='sent'] :global(.nav-icon) { color: var(--folder-sent-on-light); }
  .nav-item.active[data-folder='drafts'] :global(.nav-icon) { color: var(--folder-drafts-on-light); }
  .nav-item.active[data-folder='archive'] :global(.nav-icon) { color: var(--folder-archive-on-light); }
  .nav-item.active[data-folder='junk'] :global(.nav-icon) { color: var(--folder-junk-on-light); }
  .nav-item.active[data-folder='trash'] :global(.nav-icon) { color: var(--folder-trash-on-light); }
  /* Custom server folders: restrained amber folder, same dark/light split. */
  .nav-item:not([data-folder]) :global(.nav-icon),
  .tree-item :global(.nav-icon) { color: var(--folder-custom-on-dark); }
  .nav-item.active:not([data-folder]) :global(.nav-icon),
  .tree-row.active .tree-item :global(.nav-icon) { color: var(--folder-custom-on-light); }

  .nav-label {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .nav-count {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    min-width: 22px;
    height: 20px;
    padding: 0 6px;
    border-radius: 7px;
    font-size: 11px;
    font-weight: 750;
    font-variant-numeric: tabular-nums;
    color: #ffd7c4;
    background: rgba(var(--ember-rgb), 0.2);
  }

  .nav-count.total {
    color: rgba(255, 244, 230, 0.94);
    background: rgba(255, 255, 255, 0.1);
  }

  .nav-item.active .nav-count {
    color: #fff8ef;
    background: var(--ember-solid);
  }

  /* Fixed dark-on-cream, NOT var(--ink-2)/var(--ink-rgb): the active row
     is a light cream pill in every theme, while the ink variables flip
     to near-white in dark-scheme themes (badge was ~1.2:1 there).
     Locked by lib/sidebarBadgeContrast.test.ts. */
  .nav-item.active .nav-count.total {
    color: #2f4238;
    background: rgba(22, 40, 31, 0.1);
  }

  .tree-row {
    display: flex;
    align-items: center;
    gap: 2px;
    height: 36px;
    padding-right: 6px;
    border-radius: 11px;
    color: rgba(244, 238, 226, 0.74);
    transition:
      background-color 0.16s var(--ease),
      color 0.16s var(--ease);
  }

  .tree-row:hover {
    background: rgba(255, 255, 255, 0.075);
    color: #fffaf0;
  }

  .tree-row.active {
    background: linear-gradient(180deg, #fbf7ee 0%, #f1eadc 100%);
    color: #16281f;
    box-shadow:
      0 10px 20px -12px rgba(0, 0, 0, 0.55),
      inset 0 1px 0 rgba(255, 255, 255, 0.8);
  }

  .tree-row.intermediate {
    color: rgba(244, 238, 226, 0.56);
  }

  .tree-row.intermediate .tree-item {
    font-weight: 550;
  }

  .tree-toggle {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 24px;
    height: 24px;
    flex: none;
    border-radius: 6px;
    color: inherit;
    opacity: 0.75;
    transition: transform 0.15s var(--ease), background-color 0.14s var(--ease);
  }

  .tree-toggle:hover {
    background: rgba(255, 255, 255, 0.12);
    opacity: 1;
  }

  .tree-toggle.expanded {
    transform: rotate(90deg);
  }

  .tree-toggle-spacer {
    width: 24px;
    flex: none;
  }

  .tree-item {
    display: flex;
    align-items: center;
    gap: 8px;
    flex: 1;
    min-width: 0;
    height: 100%;
    padding: 0 4px;
    font-size: 13.5px;
    font-weight: 600;
    letter-spacing: 0.005em;
    text-align: left;
    color: inherit;
  }

  .tree-row.active .tree-item {
    font-weight: 750;
  }

  .tree-row.active :global(.nav-icon) {
    opacity: 1;
    color: var(--forest);
  }

  .tree-row.drop-target,
  .nav-item.drop-target {
    background: rgba(var(--ember-rgb), 0.28) !important;
    color: #fffaf0;
    box-shadow: inset 0 0 0 1.5px var(--ember);
  }

  .side-section-label.drop-target-label {
    color: #ffb98f;
    text-decoration: underline;
  }

  .tree-row.active .nav-count {
    color: #fff8ef;
    background: var(--ember-solid);
  }

  .nav-item.drop-target .nav-count,
  .tree-row.drop-target .nav-count {
    color: #fff8ef;
    background: var(--ember-solid);
  }

  .label-dot {
    width: 9px;
    height: 9px;
    margin: 0 4px;
    flex: none;
    border-radius: 50%;
    box-shadow: 0 0 0 3px rgba(255, 255, 255, 0.06);
  }

  .label-item {
    gap: 9px;
  }

  .label-total {
    font-size: 11px;
    font-weight: 650;
    color: rgba(244, 238, 226, 0.8);
    font-variant-numeric: tabular-nums;
  }

  .nav-item.active .label-total {
    color: #42544a;
  }

  .side-divider {
    height: 1px;
    margin: 12px 10px;
    background: linear-gradient(90deg, transparent, rgba(255, 255, 255, 0.11) 14%, rgba(255, 255, 255, 0.11) 86%, transparent);
  }

  .side-note {
    margin: 2px 8px 0;
    padding: 13px 13px 12px;
    border-radius: 14px;
    background: rgba(255, 255, 255, 0.045);
    border: 1px solid rgba(255, 255, 255, 0.07);
  }

  .side-note-row {
    display: flex;
    align-items: center;
    gap: 7px;
    font-size: 11.5px;
    font-weight: 750;
    color: rgba(255, 246, 234, 0.88);
    letter-spacing: 0.01em;
  }

  .side-note p {
    margin: 7px 0 0;
    font-size: 11px;
    line-height: 1.65;
    color: rgba(244, 238, 226, 0.56);
  }

  .vault-card {
    flex: none;
    margin: 4px 12px 12px;
    padding: 12px 12px 11px;
    border-radius: 16px;
    background: rgba(255, 255, 255, 0.07);
    border: 1px solid rgba(255, 255, 255, 0.1);
    box-shadow: inset 0 1px 0 rgba(255, 255, 255, 0.08);
    backdrop-filter: blur(10px);
  }

  .vault-head {
    display: flex;
    align-items: center;
    gap: 9px;
  }

  .vault-icon {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 28px;
    height: 28px;
    flex: none;
    border-radius: 9px;
    color: #ffd8c2;
    background: rgba(var(--ember-rgb), 0.2);
    box-shadow: inset 0 0 0 1px rgba(var(--ember-rgb), 0.24);
  }

  .vault-title {
    display: flex;
    flex-direction: column;
    line-height: 1.25;
    min-width: 0;
  }

  .vault-title strong {
    font-size: 12px;
    font-weight: 750;
    color: #fff7ea;
  }

  .vault-title span {
    font-size: 10.5px;
    color: rgba(244, 238, 226, 0.56);
  }

  .vault-path {
    display: flex;
    align-items: center;
    gap: 6px;
    width: 100%;
    margin-top: 9px;
    padding: 6px 8px;
    border-radius: 9px;
    background: rgba(0, 0, 0, 0.22);
    border: 1px solid rgba(255, 255, 255, 0.06);
    text-align: left;
    transition:
      background-color 0.15s var(--ease),
      border-color 0.15s var(--ease);
  }

  .vault-path:hover {
    background: rgba(0, 0, 0, 0.34);
    border-color: rgba(255, 255, 255, 0.14);
  }

  .vault-path-text {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-family: var(--font-mono);
    font-size: 10px;
    color: rgba(244, 238, 226, 0.6);
    text-align: left;
  }

  .vault-copy {
    display: inline-flex;
    align-items: center;
    flex: none;
    color: rgba(244, 238, 226, 0.56);
    font-size: 10px;
    gap: 1px;
  }

  .vault-copy.copied {
    color: #9be0bf;
  }

  .vault-stats {
    display: flex;
    flex-wrap: wrap;
    gap: 5px 10px;
    margin-top: 9px;
  }

  .vault-stat {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    font-size: 10.5px;
    font-weight: 650;
    font-variant-numeric: tabular-nums;
    color: rgba(244, 238, 226, 0.56);
    cursor: default;
  }

  .vault-stat :global(svg) {
    color: var(--ember);
    opacity: 0.9;
  }

  @media (max-width: 980px) {
    .sidebar {
      position: fixed;
      z-index: 45;
      top: var(--topbar-h);
      bottom: 0;
      left: 0;
      width: min(292px, 86vw);
      height: auto;
      transform: translateX(-104%);
      visibility: hidden;
      transition:
        transform 0.28s var(--ease-out),
        visibility 0s linear 0.28s;
      box-shadow: 26px 0 60px -24px rgba(5, 16, 11, 0.6);
    }

    .sidebar.open {
      transform: translateX(0);
      visibility: visible;
      transition:
        transform 0.28s var(--ease-out),
        visibility 0s;
    }
  }

  @media (max-width: 720px) {
    .sidebar {
      top: 60px;
    }
  }
  .collapse-btn {
    display: flex;
    align-items: center;
    gap: 7px;
    width: 100%;
    height: 30px;
    margin-top: 8px;
    padding: 0 10px;
    border-radius: 9px;
    font-size: 11.5px;
    font-weight: 650;
    color: rgba(244, 238, 226, 0.56);
    transition: background-color 0.15s var(--ease), color 0.15s var(--ease);
  }

  .collapse-btn:hover {
    background: rgba(255, 255, 255, 0.075);
    color: #fffaf0;
  }

  .side-section-head-right {
    display: inline-flex;
    align-items: center;
    gap: 2px;
  }

  .side-add-btn {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 24px;
    height: 24px;
    margin-right: 4px;
    border-radius: 6px;
    color: rgba(244, 238, 226, 0.6);
    transition: background-color 0.14s var(--ease), color 0.14s var(--ease);
  }

  .side-add-btn:hover {
    background: rgba(255, 255, 255, 0.1);
    color: #fffaf0;
  }

  .label-row {
    position: relative;
  }

  .label-row-actions {
    position: absolute;
    right: 4px;
    top: 50%;
    transform: translateY(-50%);
    display: none;
    gap: 2px;
    padding: 2px;
    border-radius: 8px;
    background: rgba(12, 26, 20, 0.88);
  }

  .label-row:hover .label-row-actions,
  .label-row:focus-within .label-row-actions {
    display: inline-flex;
  }

  /* Touch: no hover, no right-click — keep a permanent edit entry.
     Delete stays inside the editor so a stray tap cannot remove a
     label; only the edit (pencil) button is shown. */
  @media (hover: none) {
    .label-row-actions {
      display: inline-flex;
    }
    .label-row-actions .label-row-btn.danger {
      display: none;
    }
    .label-row-btn {
      width: 28px;
      height: 28px;
    }
  }

  .label-row-btn {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 24px;
    height: 24px;
    border-radius: 6px;
    color: rgba(244, 238, 226, 0.75);
  }

  .label-row-btn:hover {
    background: rgba(255, 255, 255, 0.14);
    color: #fffaf0;
  }

  .label-row-btn.danger:hover {
    background: rgba(214, 69, 69, 0.35);
  }

  .labels-empty {
    padding: 4px 10px 6px;
    font-size: 11px;
    line-height: 1.6;
    color: rgba(244, 238, 226, 0.68);
  }

  .label-editor {
    /* Portalled to <body> by the popover action (fixed positioning,
       flip/clamp handled there); needs its own solid surface because it
       no longer sits on the sidebar background. */
    width: 248px;
    max-width: calc(100vw - 16px);
    padding: 12px;
    border-radius: 14px;
    color: #f4eee2;
    background: linear-gradient(178deg, #1d3629 0%, #14261d 100%);
    border: 1px solid rgba(255, 255, 255, 0.14);
    box-shadow: 0 24px 48px -16px rgba(5, 16, 11, 0.65);
    animation: pop-in 0.16s var(--ease-out);
  }

  .label-editor-title {
    font-size: 11px;
    font-weight: 750;
    letter-spacing: 0.04em;
    color: rgba(255, 246, 234, 0.85);
    margin-bottom: 7px;
  }

  .label-editor-input {
    width: 100%;
    height: 32px;
    padding: 0 10px;
    border-radius: 9px;
    border: 1px solid rgba(255, 255, 255, 0.16);
    background: rgba(0, 0, 0, 0.24);
    font-size: 12.5px;
    color: #fffaf0;
    outline: none;
  }

  .label-editor-input:focus {
    border-color: rgba(var(--ember-rgb), 0.65);
    box-shadow: 0 0 0 3px rgba(var(--ember-rgb), 0.18);
  }

  .label-palette {
    display: flex;
    align-items: center;
    gap: 5px;
    padding: 9px 1px 2px;
    flex-wrap: wrap;
  }

  .palette-dot {
    width: 24px;
    height: 24px;
    border-radius: 50%;
    flex: none;
    box-shadow: inset 0 0 0 1px rgba(255, 255, 255, 0.18);
    transition: transform 0.12s var(--ease);
  }

  .palette-dot:hover {
    transform: scale(1.15);
  }

  .palette-dot.selected {
    box-shadow:
      0 0 0 2px #14261d,
      0 0 0 4px #f4eee2;
  }

  .palette-custom {
    width: 24px;
    height: 24px;
    margin-left: auto;
    padding: 0;
    border: none;
    border-radius: 50%;
    background: none;
    cursor: pointer;
  }

  .label-editor-actions {
    display: flex;
    align-items: center;
    gap: 6px;
    margin-top: 9px;
  }

  .editor-spacer {
    flex: 1;
  }

  .editor-btn {
    height: 28px;
    padding: 0 11px;
    border-radius: 8px;
    font-size: 12px;
    font-weight: 700;
    color: rgba(244, 238, 226, 0.8);
    background: rgba(255, 255, 255, 0.08);
  }

  .editor-btn:hover:not(:disabled) {
    background: rgba(255, 255, 255, 0.14);
    color: #fffaf0;
  }

  .editor-btn.primary {
    color: #fffaf3;
    background: var(--ember-solid);
  }

  .editor-btn.danger {
    color: #ffb4a2;
    background: rgba(214, 69, 69, 0.18);
  }

  .editor-btn:disabled {
    opacity: 0.5;
    cursor: not-allowed;
  }

  /* ---------- Collapsed icon rail (desktop only; mobile uses overlay) ---------- */
  @media (min-width: 981px) {
    /* ---------- Collapsed icon rail ---------- */
    .sidebar.collapsed .sidebar-top {
      padding: 14px 10px 8px;
    }

    .sidebar.collapsed .compose-btn {
      justify-content: center;
      padding: 0;
    }

    .sidebar.collapsed .compose-label,
    .sidebar.collapsed .compose-kbd,
    .sidebar.collapsed .side-section-label,
    .sidebar.collapsed .side-section-meta,
    .sidebar.collapsed .nav-label,
    .sidebar.collapsed .label-total,
    .sidebar.collapsed .side-note,
    .sidebar.collapsed .vault-card {
      display: none;
    }

    .sidebar.collapsed .sidebar-scroll {
      padding: 6px 10px 12px;
    }

    .sidebar.collapsed .nav-item {
      justify-content: center;
      padding: 0;
    }

    .sidebar.collapsed .nav-item.active::before {
      left: -10px;
    }

    .sidebar.collapsed .label-dot {
      width: 13px;
      height: 13px;
      margin: 0;
    }

    .sidebar.collapsed .nav-count {
      position: absolute;
      top: 2px;
      right: 2px;
      min-width: 16px;
      height: 15px;
      padding: 0 4px;
      font-size: 9.5px;
      border-radius: 999px;
    }

    .sidebar.collapsed .collapse-btn {
      justify-content: center;
      padding: 0;
    }

    .sidebar.collapsed .side-divider {
      margin: 10px 4px;
    }
    .sidebar.collapsed .label-row-actions,
    .sidebar.collapsed .labels-empty {
      display: none;
    }
    /* The + stays reachable in the rail; its editor is a body-level
       popover, so the 64px rail cannot clip it. */
    .sidebar.collapsed .side-section-head {
      justify-content: center;
    }
    .sidebar.collapsed .side-add-btn {
      margin-right: 0;
      width: 28px;
      height: 28px;
    }
  }

  @media (max-width: 980px) {
    .collapse-btn {
      display: none;
    }
  }

  /* ---------- Compact density (Outlook-like) ---------- */
  :global(html[data-density='compact']) .sidebar-top {
    padding: 10px 12px 6px;
  }
  :global(html[data-density='compact']) .compose-btn {
    height: 40px;
    gap: 8px;
  }
  :global(html[data-density='compact']) .compose-label {
    font-size: 13.5px;
  }
  :global(html[data-density='compact']) .sidebar-scroll {
    padding: 2px 10px 10px;
  }
  :global(html[data-density='compact']) .side-section-label {
    padding: 4px 10px 3px;
  }
  :global(html[data-density='compact']) .nav-list {
    gap: 1px;
  }
  :global(html[data-density='compact']) .nav-item {
    height: 32px;
    gap: 9px;
    padding: 0 9px;
    font-size: 13px;
  }
  :global(html[data-density='compact']) .tree-row {
    height: 30px;
  }
  :global(html[data-density='compact']) .tree-item {
    gap: 7px;
    font-size: 13px;
  }

</style>
