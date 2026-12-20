<script lang="ts">
  import {
    Archive,
    ArrowUpDown,
    Check,
    ChevronDown,
    LayoutGrid,
    LayoutList,
    Mail,
    MailOpen,
    RotateCcw,
    RotateCw,
    ShieldAlert,
    Tag,
    Trash2,
    X
  } from '@lucide/svelte'
  import type { BulkAction, LabelInfo, LayoutMode, SortMode } from '@/lib/types'

  interface Props {
    folder: string
    labels: LabelInfo[]
    layout: LayoutMode
    sort: SortMode
    selectedCount: number
    targetLabels: string[]
    busy?: boolean
    refreshing?: boolean
    onBulk: (action: BulkAction, label?: string) => void
    onClearSelection: () => void
    onRefresh: () => void
  }

  let {
    folder,
    labels,
    layout = $bindable('list'),
    sort = $bindable('newest'),
    selectedCount,
    targetLabels,
    busy = false,
    refreshing = false,
    onBulk,
    onClearSelection,
    onRefresh
  }: Props = $props()

  let labelMenuOpen = $state(false)
  let labelMenuEl: HTMLDivElement | undefined = $state()

  const inTrash = $derived(folder === 'trash')
  const inJunk = $derived(folder === 'junk')
  const inDrafts = $derived(folder === 'drafts')
  const inSent = $derived(folder === 'sent')
  const inArchive = $derived(folder === 'archive')
  const canAct = $derived(selectedCount > 0 && !busy)

  $effect(() => {
    if (!labelMenuOpen) return
    const onDown = (event: MouseEvent) => {
      if (labelMenuEl && !labelMenuEl.contains(event.target as Node)) labelMenuOpen = false
    }
    const onKey = (event: KeyboardEvent) => {
      if (event.key === 'Escape') labelMenuOpen = false
    }
    window.addEventListener('mousedown', onDown)
    window.addEventListener('keydown', onKey)
    return () => {
      window.removeEventListener('mousedown', onDown)
      window.removeEventListener('keydown', onKey)
    }
  })

  function run(action: BulkAction, label?: string) {
    labelMenuOpen = false
    onBulk(action, label)
  }

  function labelColor(id: string): string {
    return labels.find((l) => l.id === id)?.color ?? '#1e5b48'
  }

  function labelName(id: string): string {
    return labels.find((l) => l.id === id)?.name ?? id
  }
</script>

<div class="command-bar" class:has-selection={selectedCount > 0} role="toolbar" aria-label="郵件操作">
  <div class="cmd-left scroll-area">
    {#if selectedCount > 0}
      <span class="selection-chip">
        <span class="selection-pulse"></span>
        已選取 {selectedCount} 個對話
        <button type="button" onclick={onClearSelection} aria-label="取消選取" title="取消選取">
          <X size={12} strokeWidth={2.6} />
        </button>
      </span>
      <span class="divider-v"></span>
    {/if}

    {#if inTrash}
      <button class="cmd-btn cmd-danger" disabled={!canAct} onclick={() => run('inbox')} title="還原至收件匣">
        <RotateCcw size={16} />
        <span class="action-text">還原</span>
      </button>
      <button class="cmd-btn cmd-danger" disabled={!canAct} onclick={() => run('delete')} title="永久刪除">
        <Trash2 size={16} />
        <span class="action-text">永久刪除</span>
      </button>
    {:else if inJunk}
      <button class="cmd-btn" disabled={!canAct} onclick={() => run('inbox')} title="不是垃圾郵件，移至收件匣">
        <RotateCcw size={16} />
        <span class="action-text">不是垃圾郵件</span>
      </button>
      <button class="cmd-btn cmd-danger" disabled={!canAct} onclick={() => run('delete')} title="永久刪除">
        <Trash2 size={16} />
        <span class="action-text">永久刪除</span>
      </button>
    {:else if inDrafts}
      <button class="cmd-btn cmd-danger" disabled={!canAct} onclick={() => run('delete')} title="永久刪除草稿">
        <Trash2 size={16} />
        <span class="action-text">刪除草稿</span>
      </button>
    {:else}
      {#if !inSent}
        {#if inArchive}
          <button class="cmd-btn" disabled={!canAct} onclick={() => run('inbox')} title="移回收件匣">
            <RotateCcw size={16} />
            <span class="action-text">移回收件匣</span>
          </button>
        {:else}
          <button class="cmd-btn" disabled={!canAct} onclick={() => run('archive')} title="封存 (E)">
            <Archive size={16} />
            <span class="action-text">封存</span>
          </button>
        {/if}
      {/if}
      <button class="cmd-btn cmd-danger" disabled={!canAct} onclick={() => run('trash')} title="刪除 (#)">
        <Trash2 size={16} />
        <span class="action-text">刪除</span>
      </button>
      {#if !inSent}
        <button class="cmd-btn" disabled={!canAct} onclick={() => run('junk')} title="回報為垃圾郵件">
          <ShieldAlert size={16} />
          <span class="action-text">垃圾郵件</span>
        </button>
        <span class="divider-v"></span>
        <button class="cmd-btn" disabled={!canAct} onclick={() => run('markRead')} title="標示為已讀">
          <MailOpen size={16} />
          <span class="action-text">已讀</span>
        </button>
        <button class="cmd-btn" disabled={!canAct} onclick={() => run('markUnread')} title="標示為未讀">
          <Mail size={16} />
          <span class="action-text">未讀</span>
        </button>
      {/if}
    {/if}

    {#if !inTrash && !inJunk && !inDrafts}
      <span class="divider-v"></span>
      <div class="label-menu" bind:this={labelMenuEl}>
        <button
          class="cmd-btn"
          class:menu-open={labelMenuOpen}
          disabled={!canAct}
          onclick={() => (labelMenuOpen = !labelMenuOpen)}
          aria-haspopup="menu"
          aria-expanded={labelMenuOpen}
          title="加上或移除標籤"
        >
          <Tag size={16} />
          <span class="action-text">標籤</span>
          <ChevronDown size={13} class="chev" />
        </button>
        {#if labelMenuOpen}
          <div class="label-popover" role="menu">
            <div class="popover-title">{selectedCount > 1 ? '套用到已選取的對話' : '套用到目前的對話'}</div>
            {#each labels as label (label.id)}
              {@const has = targetLabels.includes(label.id)}
              <button type="button" class="label-option" role="menuitemcheckbox" aria-checked={has} onclick={() => run(has ? 'removeLabel' : 'addLabel', label.id)}>
                <span class="label-swatch" style:background={label.color}></span>
                <span class="label-option-name">{label.name}</span>
                {#if has}
                  <Check size={14} strokeWidth={2.6} class="label-check" />
                {/if}
              </button>
            {/each}
            <div class="popover-foot">再次點擊可移除標籤</div>
          </div>
        {/if}
      </div>
    {/if}
  </div>

  <div class="cmd-right">
    <div class="view-toggle" role="group" aria-label="檢視模式">
      <span class="view-thumb" class:grid={layout === 'grid'} aria-hidden="true"></span>
      <button
        type="button"
        class:active={layout === 'list'}
        aria-pressed={layout === 'list'}
        onclick={() => (layout = 'list')}
        title="清單檢視"
      >
        <LayoutList size={15} />
        <span>清單</span>
      </button>
      <button
        type="button"
        class:active={layout === 'grid'}
        aria-pressed={layout === 'grid'}
        onclick={() => (layout = 'grid')}
        title="格線檢視（虛擬網格）"
      >
        <LayoutGrid size={15} />
        <span>格線</span>
      </button>
    </div>

    <label class="sort-select" title="排序方式">
      <ArrowUpDown size={14} />
      <select bind:value={sort} aria-label="排序方式">
        <option value="newest">最新優先</option>
        <option value="oldest">最舊優先</option>
        <option value="sender">依寄件人</option>
        <option value="unread">未讀優先</option>
      </select>
      <ChevronDown size={13} class="select-chev" />
    </label>

    <button type="button" class="icon-btn refresh-btn" onclick={onRefresh} title="重新整理" aria-label="重新整理">
      <RotateCw size={15} class={refreshing ? 'spinning' : ''} />
    </button>
  </div>
</div>

<style>
  .command-bar {
    position: relative;
    z-index: 20;
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    height: var(--commandbar-h);
    padding: 0 16px;
    background: var(--surface);
    border-bottom: 1px solid var(--line);
  }

  .cmd-left {
    display: flex;
    align-items: center;
    gap: 3px;
    min-width: 0;
    flex: 1;
    overflow-x: auto;
    scrollbar-width: none;
    padding: 4px 0;
  }

  .cmd-left::-webkit-scrollbar {
    display: none;
  }

  .selection-chip {
    display: inline-flex;
    align-items: center;
    gap: 7px;
    flex: none;
    height: 30px;
    padding: 0 6px 0 11px;
    border-radius: 999px;
    font-size: 12px;
    font-weight: 700;
    color: var(--forest);
    background: var(--forest-soft);
    white-space: nowrap;
    animation: pop-in 0.2s var(--ease-out);
  }

  .selection-pulse {
    width: 7px;
    height: 7px;
    border-radius: 50%;
    background: var(--ember);
    box-shadow: 0 0 0 3px rgba(242, 107, 58, 0.2);
  }

  .selection-chip button {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 21px;
    height: 21px;
    border-radius: 50%;
    color: inherit;
    background: rgba(30, 91, 72, 0.12);
  }

  .selection-chip button:hover {
    background: rgba(30, 91, 72, 0.22);
  }

  .cmd-btn {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    flex: none;
    height: 34px;
    padding: 0 10px;
    border-radius: 10px;
    font-size: 12.5px;
    font-weight: 650;
    color: var(--ink-2);
    white-space: nowrap;
    transition:
      background-color 0.15s var(--ease),
      color 0.15s var(--ease);
  }

  .cmd-btn:hover:not(:disabled),
  .cmd-btn.menu-open {
    background: rgba(20, 33, 26, 0.06);
    color: var(--ink);
  }

  .cmd-btn:disabled {
    opacity: 0.36;
  }

  .cmd-danger:hover:not(:disabled) {
    color: var(--rose);
    background: rgba(180, 72, 90, 0.09);
  }

  .cmd-btn :global(svg) {
    flex: none;
  }

  .chev {
    opacity: 0.55;
    margin-left: -2px;
  }

  .label-menu {
    position: relative;
    flex: none;
  }

  .label-popover {
    position: absolute;
    top: calc(100% + 7px);
    left: 0;
    z-index: 60;
    min-width: 210px;
    padding: 7px;
    border-radius: 15px;
    background: var(--card-strong);
    border: 1px solid var(--line);
    box-shadow: var(--shadow-md);
    animation: pop-in 0.16s var(--ease-out);
  }

  .popover-title {
    padding: 5px 9px 8px;
    font-size: 10.5px;
    font-weight: 750;
    letter-spacing: 0.07em;
    color: var(--muted);
  }

  .label-option {
    display: flex;
    align-items: center;
    gap: 9px;
    width: 100%;
    height: 34px;
    padding: 0 9px;
    border-radius: 9px;
    font-size: 13px;
    font-weight: 600;
    color: var(--ink-2);
    text-align: left;
    transition: background-color 0.14s var(--ease);
  }

  .label-option:hover {
    background: var(--paper);
    color: var(--ink);
  }

  .label-swatch {
    width: 9px;
    height: 9px;
    border-radius: 50%;
    flex: none;
    box-shadow: 0 0 0 3px rgba(20, 33, 26, 0.05);
  }

  .label-option-name {
    flex: 1;
  }

  .label-check {
    color: var(--forest);
  }

  .popover-foot {
    margin-top: 4px;
    padding: 8px 9px 4px;
    border-top: 1px solid var(--line-soft);
    font-size: 10.5px;
    color: var(--faint);
  }

  .cmd-right {
    display: flex;
    align-items: center;
    gap: 8px;
    flex: none;
  }

  .view-toggle {
    position: relative;
    display: inline-flex;
    align-items: center;
    height: 34px;
    padding: 3px;
    border-radius: 11px;
    background: rgba(20, 33, 26, 0.06);
  }

  .view-thumb {
    position: absolute;
    top: 3px;
    left: 3px;
    width: calc(50% - 3px);
    height: 28px;
    border-radius: 8px;
    background: var(--card-strong);
    box-shadow:
      0 2px 8px -2px rgba(20, 33, 26, 0.18),
      inset 0 0 0 1px var(--line-soft);
    transition: transform 0.26s var(--ease-out);
  }

  .view-thumb.grid {
    transform: translateX(100%);
  }

  .view-toggle button {
    position: relative;
    z-index: 1;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    gap: 5px;
    width: 68px;
    height: 28px;
    border-radius: 8px;
    font-size: 12px;
    font-weight: 650;
    color: var(--muted);
    transition: color 0.18s var(--ease);
  }

  .view-toggle button:hover {
    color: var(--ink);
  }

  .view-toggle button.active {
    color: var(--forest);
    font-weight: 750;
  }

  .sort-select {
    position: relative;
    display: inline-flex;
    align-items: center;
    gap: 5px;
    height: 34px;
    padding: 0 8px 0 9px;
    border-radius: 10px;
    color: var(--ink-3);
    background: transparent;
    border: 1px solid transparent;
    transition:
      background-color 0.15s var(--ease),
      border-color 0.15s var(--ease);
  }

  .sort-select:hover {
    background: rgba(20, 33, 26, 0.045);
  }

  .sort-select:focus-within {
    background: var(--card);
    border-color: rgba(30, 91, 72, 0.3);
  }

  .sort-select select {
    appearance: none;
    border: none;
    outline: none;
    background: transparent;
    font-size: 12.5px;
    font-weight: 650;
    color: inherit;
    padding-right: 16px;
    cursor: pointer;
  }

  .sort-select :global(.select-chev) {
    position: absolute;
    right: 8px;
    pointer-events: none;
    opacity: 0.55;
  }

  .refresh-btn:hover :global(svg) {
    color: var(--forest);
  }

  @media (max-width: 1400px) {
    .action-text {
      display: none;
    }
    .cmd-btn {
      padding: 0 9px;
    }
  }

  @media (max-width: 1120px) {
    .view-toggle button {
      width: 34px;
    }
    .view-toggle button span {
      display: none;
    }
    .view-thumb {
      width: calc(50% - 3px);
    }
    .sort-select select {
      width: 82px;
    }
  }

  @media (max-width: 760px) {
    .command-bar {
      padding: 0 10px;
      gap: 6px;
    }
    .sort-select {
      display: none;
    }
    .selection-chip {
      font-size: 11px;
      padding-left: 8px;
    }
  }
</style>
