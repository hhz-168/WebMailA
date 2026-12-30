<script lang="ts">
  import { onMount, untrack } from 'svelte'
  import { Folder, FolderOpen, Inbox, Search } from '@lucide/svelte'
  import type { ImapFolderInfo } from '@/lib/types'
  import { popover, computePopoverPosition, swallowNextClick } from '@/lib/popover'
  import { buildFolderMenuTree, flattenFolderMenu, folderPathsEqual, isInSubtree } from '@/lib/folderOps'
  import { isImeComposing } from '@/lib/ime'
  import { t, translateServerError } from '@/lib/i18n.svelte'

  interface Props {
    folders: ImapFolderInfo[]
    title: string
    /** move: pick a mailbox to move mail into. parent: pick a new parent folder. */
    mode: 'move' | 'parent'
    /** move mode: local id of the folder mail currently lives in. */
    currentLocalId?: string | null
    /** parent mode: subtree that cannot be chosen (the folder being moved). */
    excludeSubtreePath?: string | null
    /** parent mode: current parent path (null = root), marked + disabled. */
    currentParentPath?: string | null
    allowRoot?: boolean
    loading?: boolean
    error?: string
    anchor?: HTMLElement | null
    point?: { x: number; y: number } | null
    onPick: (path: string | null, info: ImapFolderInfo | null) => void
    onClose: () => void
  }

  let {
    folders,
    title,
    mode,
    currentLocalId = null,
    excludeSubtreePath = null,
    currentParentPath = null,
    allowRoot = false,
    loading = false,
    error = '',
    anchor = null,
    point = null,
    onPick,
    onClose
  }: Props = $props()

  let query = $state('')
  let searchEl: HTMLInputElement | undefined = $state()
  let menuEl: HTMLDivElement | undefined = $state()
  let left = $state(untrack(() => point?.x ?? 0))
  let top = $state(untrack(() => point?.y ?? 0))
  let ready = $state(untrack(() => !point))

  const delimiter = $derived(folders.find((f) => f.delimiter)?.delimiter || '/')
  const tree = $derived(buildFolderMenuTree(folders))
  const rows = $derived(flattenFolderMenu(tree, query))

  // Display labels resolve through t() so a language switch updates
  // them; the zh-TW source labels stay as the comparison sentinel
  // (a server path equal to the source label is not shown twice).
  const SPECIAL_LABELS = $derived<Record<string, string>>({
    inbox: t('收件匣'),
    sent: t('已寄出'),
    drafts: t('草稿'),
    archive: t('封存'),
    junk: t('垃圾郵件'),
    trash: t('刪除的郵件')
  })
  const SPECIAL_SOURCE_LABELS: Record<string, string> = {
    inbox: '收件匣',
    sent: '已寄出',
    drafts: '草稿',
    archive: '封存',
    junk: '垃圾郵件',
    trash: '刪除的郵件'
  }

  function rowState(path: string, info: ImapFolderInfo | null): { disabled: boolean; note: string } {
    if (mode === 'move') {
      if (!info) return { disabled: true, note: t('上層資料夾') }
      if (!info.selectable) return { disabled: true, note: t('不可選取') }
      if (currentLocalId && info.localId === currentLocalId)
        return { disabled: true, note: t('目前所在') }
      if (!info.selected) return { disabled: false, note: t('未同步，搬移後自動加入') }
      return { disabled: false, note: '' }
    }
    // parent mode
    if (excludeSubtreePath && isInSubtree(path, excludeSubtreePath, delimiter))
      return { disabled: true, note: t('不能搬到自己底下') }
    if (!info) return { disabled: true, note: t('伺服器上不存在') }
    if (currentParentPath !== null && folderPathsEqual(path, currentParentPath, delimiter))
      return { disabled: true, note: t('目前位置') }
    return { disabled: false, note: '' }
  }

  onMount(() => {
    if (point && menuEl) {
      const rect = menuEl.getBoundingClientRect()
      const pos = computePopoverPosition(
        { left: point.x, right: point.x, top: point.y, bottom: point.y, width: 0, height: 0 },
        { width: rect.width, height: rect.height },
        { width: window.innerWidth, height: window.innerHeight },
        { gap: 2 }
      )
      left = pos.left
      top = pos.top
      ready = true
    }
    const previouslyFocused =
      document.activeElement instanceof HTMLElement ? document.activeElement : null
    requestAnimationFrame(() => searchEl?.focus())
    return () => {
      const active = document.activeElement
      const focusInsideOrLost =
        !active || active === document.body || menuEl?.contains(active as Node)
      if (focusInsideOrLost && previouslyFocused?.isConnected) previouslyFocused.focus()
    }
  })

  $effect(() => {
    const onDown = (event: MouseEvent) => {
      const target = event.target as Node
      if (!menuEl?.contains(target) && !anchor?.contains(target)) {
        // Dismissing must not also click through to what's underneath.
        if (event.button === 0) swallowNextClick()
        onClose()
      }
    }
    const onKey = (event: KeyboardEvent) => {
      if (event.key === 'Escape' && !isImeComposing(event)) {
        event.preventDefault()
        event.stopPropagation()
        onClose()
      }
    }
    window.addEventListener('mousedown', onDown)
    window.addEventListener('keydown', onKey, true)
    return () => {
      window.removeEventListener('mousedown', onDown)
      window.removeEventListener('keydown', onKey, true)
    }
  })

  function pickFirst() {
    // Never pick from a stale list while loading / after an error.
    if (loading || error) return
    if (mode === 'parent' && !query.trim()) {
      // Blank query: the first visible row is the root entry, not the
      // first folder — Enter picks root, or does nothing when already
      // at root, instead of silently moving into some folder.
      if (allowRoot && currentParentPath !== null) onPick(null, null)
      return
    }
    for (const row of rows) {
      const state = rowState(row.node.path, row.node.info)
      if (!state.disabled) {
        onPick(row.node.path, row.node.info)
        return
      }
    }
  }
</script>

{#snippet menuBody()}
  <div class="ftm-title">{title}</div>
  <label class="ftm-search">
    <Search size={13} />
    <input
      bind:this={searchEl}
      bind:value={query}
      type="text"
      placeholder={t('搜尋資料夾…')}
      aria-label={t('搜尋資料夾')}
      onkeydown={(e) => {
        // Enter confirming an IME composition must not pick a folder.
        if (e.key === 'Enter' && !isImeComposing(e)) {
          e.preventDefault()
          pickFirst()
        }
      }}
    />
  </label>
  <div class="ftm-list scroll-area" role="menu">
    {#if loading}
      <div class="ftm-empty">{t('正在讀取伺服器資料夾…')}</div>
    {:else if error}
      <div class="ftm-empty ftm-error">{translateServerError(error)}</div>
    {:else}
      {#if allowRoot && !query.trim()}
        {@const rootCurrent = currentParentPath === null}
        <button
          type="button"
          class="ftm-row"
          class:is-disabled={rootCurrent}
          aria-disabled={rootCurrent || undefined}
          onclick={() => {
            if (!rootCurrent) onPick(null, null)
          }}
        >
          <FolderOpen size={15} class="ftm-icon" />
          <span class="ftm-name">{t('根目錄（最上層）')}</span>
          {#if rootCurrent}<span class="ftm-note">{t('目前位置')}</span>{/if}
        </button>
      {/if}
      {#each rows as row (row.node.path)}
        {@const info = row.node.info}
        {@const state = rowState(row.node.path, info)}
        {@const specialLabel = info ? SPECIAL_LABELS[info.localId] : undefined}
        {@const specialSourceLabel = info ? SPECIAL_SOURCE_LABELS[info.localId] : undefined}
        <button
          type="button"
          class="ftm-row"
          class:is-disabled={state.disabled}
          style:padding-left="{10 + row.node.depth * 16}px"
          role="menuitem"
          aria-disabled={state.disabled || undefined}
          title={state.disabled && state.note
            ? t('{path}（{note}）', { path: row.node.path, note: state.note })
            : row.node.path}
          onclick={() => {
            if (!state.disabled) onPick(row.node.path, info)
          }}
        >
          {#if info?.localId === 'inbox'}
            <Inbox size={15} class="ftm-icon" />
          {:else if row.hasChildren}
            <FolderOpen size={15} class="ftm-icon" />
          {:else}
            <Folder size={15} class="ftm-icon" />
          {/if}
          <span class="ftm-name">
            {specialLabel ?? row.node.name}
            {#if specialLabel && row.node.path !== specialSourceLabel}
              <span class="ftm-path">{row.node.path}</span>
            {/if}
          </span>
          {#if info && info.messages !== null && mode === 'move'}
            <span class="ftm-count">{info.messages}</span>
          {/if}
          {#if state.note}<span class="ftm-note">{state.note}</span>{/if}
        </button>
      {/each}
      {#if rows.length === 0}
        <div class="ftm-empty">{t('沒有符合的資料夾')}</div>
      {/if}
    {/if}
  </div>
  {#if mode === 'move'}
    <div class="ftm-foot">{t('搬到未同步的資料夾時，會自動加入同步清單')}</div>
  {/if}
{/snippet}

{#if anchor}
  <div class="ftm-menu" bind:this={menuEl} use:popover={{ anchor }} role="dialog" aria-label={title}>
    {@render menuBody()}
  </div>
{:else}
  <div
    class="ftm-menu ftm-fixed"
    bind:this={menuEl}
    style:left="{left}px"
    style:top="{top}px"
    style:visibility={ready ? 'visible' : 'hidden'}
    role="dialog"
    aria-label={title}
  >
    {@render menuBody()}
  </div>
{/if}

<style>
  .ftm-menu {
    width: 300px;
    max-width: calc(100vw - 16px);
    padding: 10px;
    border-radius: 15px;
    background: var(--surface, #fcfaf6);
    border: 1px solid rgba(var(--ink-rgb), 0.12);
    box-shadow: 0 24px 48px -16px rgba(5, 16, 11, 0.35);
    animation: pop-in 0.14s var(--ease-out);
    display: flex;
    flex-direction: column;
    min-height: 0;
  }

  .ftm-fixed {
    position: fixed;
    z-index: 90;
    max-height: calc(100vh - 16px);
  }

  .ftm-title {
    font-size: 11px;
    font-weight: 750;
    letter-spacing: 0.04em;
    color: var(--ink-2, #35453c);
    padding: 0 2px 7px;
  }

  .ftm-search {
    display: flex;
    align-items: center;
    gap: 7px;
    height: 32px;
    padding: 0 10px;
    border-radius: 9px;
    border: 1px solid rgba(var(--ink-rgb), 0.14);
    background: var(--input-bg);
    color: var(--muted);
  }

  .ftm-search input {
    flex: 1;
    min-width: 0;
    border: none;
    outline: none;
    background: none;
    font-size: 12.5px;
    color: var(--ink, #14211a);
  }

  .ftm-list {
    margin-top: 7px;
    overflow-y: auto;
    min-height: 0;
    max-height: 320px;
    display: flex;
    flex-direction: column;
    gap: 1px;
  }

  .ftm-row {
    display: flex;
    align-items: center;
    gap: 8px;
    width: 100%;
    min-height: 32px;
    padding: 5px 10px;
    border-radius: 8px;
    font-size: 13px;
    font-weight: 600;
    color: var(--ink, #14211a);
    text-align: left;
  }

  .ftm-row:hover:not(.is-disabled),
  .ftm-row:focus-visible:not(.is-disabled) {
    background: rgba(var(--forest-rgb), 0.09);
    outline: none;
  }

  .ftm-row.is-disabled {
    opacity: 0.45;
    cursor: not-allowed;
  }

  .ftm-row :global(.ftm-icon) {
    flex: none;
    opacity: 0.75;
  }

  .ftm-name {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .ftm-path {
    font-size: 11px;
    font-weight: 550;
    color: var(--muted, #6f7c73);
    margin-left: 5px;
  }

  .ftm-count {
    font-size: 11px;
    font-weight: 650;
    color: var(--muted, #6f7c73);
    font-variant-numeric: tabular-nums;
  }

  .ftm-note {
    flex: none;
    font-size: 10.5px;
    font-weight: 600;
    color: var(--muted, #6f7c73);
  }

  .ftm-empty {
    padding: 14px 10px;
    font-size: 12.5px;
    color: var(--muted, #6f7c73);
    text-align: center;
  }

  .ftm-error {
    color: var(--danger);
  }

  .ftm-foot {
    padding: 8px 2px 0;
    font-size: 11px;
    color: var(--muted, #6f7c73);
  }
</style>
