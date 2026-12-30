<script lang="ts">
  import {
    Archive,
    ArrowUpDown,
    Check,
    ChevronDown,
    Flag,
    FolderInput,
    LayoutGrid,
    LayoutList,
    Mail,
    MailOpen,
    Minus,
    Forward,
    Plus,
    Reply,
    ReplyAll,
    RotateCcw,
    RotateCw,
    ShieldAlert,
    Star,
    Tag,
    Trash2,
    X
  } from '@lucide/svelte'
  import type { BulkAction, LabelInfo, LayoutMode, SortMode } from '@/lib/types'
  import type { LabelState, TargetCapabilities, TargetMode } from '@/lib/actions'
  import { LABEL_COLORS, exactLabel, filterLabels, nextLabelColor, safeLabelColor } from '@/lib/labels'
  import { popover } from '@/lib/popover'
  import { isImeComposing } from '@/lib/ime'
  import { pushToast } from '@/lib/toast.svelte'
  import { displayModeState, unitCount } from '@/lib/displayMode.svelte'
  import { bulkButtonKey, type BulkProgressKind } from '@/lib/bulkProgress'
  import { t } from '@/lib/i18n.svelte'

  interface Props {
    labels: LabelInfo[]
    layout: LayoutMode
    sort: SortMode
    /** What toolbar actions will act on: the selection set, else the opened one. */
    targetMode: TargetMode
    targetCount: number
    /** Selection is exactly the opened thread (plain-click state). */
    targetIsOpened?: boolean
    capabilities: TargetCapabilities
    /** What 回覆/全部回覆/轉寄 will act on (single checked/opened mail). */
    replyTargetLabel?: string
    replyDisabledReason?: string | null
    onReplyAction: (kind: 'reply' | 'replyAll' | 'forward') => void
    labelStates: Record<string, LabelState>
    busy?: boolean
    /** In-flight bulk kind; its toolbar button spins with 處理中… */
    busyKind?: BulkProgressKind | null
    refreshing?: boolean
    onBulk: (action: BulkAction, label?: string) => void
    /** Open the move-to-folder tree menu anchored at the button. */
    onMoveTo: (anchor: HTMLElement) => void
    /** Create a label definition; resolves null on failure (toast shown by caller). */
    onCreateLabel: (name: string, color: string) => Promise<LabelInfo | null>
    onClearSelection: () => void
    onCloseReader: () => void
    onRefresh: () => void
  }

  let {
    labels,
    layout = $bindable('list'),
    sort = $bindable('newest'),
    targetMode,
    targetCount,
    targetIsOpened = false,
    capabilities: caps,
    replyTargetLabel = '',
    replyDisabledReason = null,
    onReplyAction,
    labelStates,
    busy = false,
    busyKind = null,
    refreshing = false,
    onBulk,
    onMoveTo,
    onCreateLabel,
    onClearSelection,
    onCloseReader,
    onRefresh
  }: Props = $props()

  let labelMenuOpen = $state(false)
  let labelMenuEl: HTMLDivElement | undefined = $state()
  let labelBtnEl: HTMLButtonElement | undefined = $state()
  let labelPopoverEl: HTMLDivElement | undefined = $state()
  let labelQuery = $state('')
  let newLabelColor = $state<string>(LABEL_COLORS[0])
  let creatingLabel = $state(false)
  let labelSearchEl: HTMLInputElement | undefined = $state()
  let replyMenuOpen = $state(false)
  let replyMenuEl: HTMLDivElement | undefined = $state()
  let replyChevronEl: HTMLButtonElement | undefined = $state()
  let replyPopoverEl: HTMLDivElement | undefined = $state()

  const visibleLabels = $derived(filterLabels(labels, labelQuery))
  const exact = $derived(exactLabel(labels, labelQuery))
  const canCreate = $derived(labelQuery.trim().length > 0 && !exact)

  const NO_TARGET_REASON = $derived(
    displayModeState.mode === 'single'
      ? t('先點選或選取要處理的郵件')
      : t('先點選一封郵件，或選取要處理的對話')
  )
  const BUSY_REASON = $derived(t('上一項操作處理中，請稍候'))

  /** Disabled buttons keep their tooltip: aria-disabled + click guard,
   *  because a native `disabled` button shows no title in most browsers. */
  function reason(enabled: boolean, why: string): string | null {
    if (busy) return BUSY_REASON
    if (targetMode === 'none') return NO_TARGET_REASON
    return enabled ? null : why
  }

  $effect(() => {
    if (!labelMenuOpen) return
    const onDown = (event: MouseEvent) => {
      // The popover is portalled to <body>, so it is no longer inside
      // labelMenuEl; clicks inside it must not close the menu.
      const target = event.target as Node
      if (!labelMenuEl?.contains(target) && !labelPopoverEl?.contains(target)) {
        labelMenuOpen = false
      }
    }
    const onKey = (event: KeyboardEvent) => {
      if (event.key === 'Escape' && !isImeComposing(event)) {
        // Only close the menu; do not let the global Esc also close the reader.
        event.preventDefault()
        event.stopPropagation()
        labelMenuOpen = false
      }
    }
    window.addEventListener('mousedown', onDown)
    window.addEventListener('keydown', onKey, true)
    return () => {
      window.removeEventListener('mousedown', onDown)
      window.removeEventListener('keydown', onKey, true)
    }
  })

  const replyBlocked = $derived(busy ? BUSY_REASON : replyDisabledReason)

  function closeReplyMenu(refocus = false) {
    replyMenuOpen = false
    if (refocus) requestAnimationFrame(() => replyChevronEl?.focus())
  }

  function toggleReplyMenu() {
    if (replyBlocked) {
      pushToast(replyBlocked, 'info')
      return
    }
    replyMenuOpen = !replyMenuOpen
    if (replyMenuOpen) {
      // Double rAF: the popover action portals + unhides the menu on
      // its own first frame; focusing before that silently fails.
      requestAnimationFrame(() =>
        requestAnimationFrame(() =>
          replyPopoverEl?.querySelector<HTMLButtonElement>('.reply-option')?.focus()
        )
      )
    }
  }

  function runReplyAction(kind: 'reply' | 'replyAll' | 'forward') {
    if (replyBlocked) {
      pushToast(replyBlocked, 'info')
      return
    }
    closeReplyMenu()
    onReplyAction(kind)
  }

  function replyMenuKeydown(event: KeyboardEvent) {
    if (isImeComposing(event)) return
    const options = Array.from(
      replyPopoverEl?.querySelectorAll<HTMLButtonElement>('.reply-option') ?? []
    )
    const index = options.indexOf(document.activeElement as HTMLButtonElement)
    if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
      event.preventDefault()
      const next =
        index < 0
          ? 0
          : (index + (event.key === 'ArrowDown' ? 1 : -1) + options.length) % options.length
      options[next]?.focus()
    } else if (event.key === 'Home') {
      event.preventDefault()
      options[0]?.focus()
    } else if (event.key === 'End') {
      event.preventDefault()
      options[options.length - 1]?.focus()
    } else if (event.key === 'Tab') {
      closeReplyMenu()
    }
  }

  $effect(() => {
    if (!replyMenuOpen) return
    const onDown = (event: MouseEvent) => {
      const target = event.target as Node
      if (!replyMenuEl?.contains(target) && !replyPopoverEl?.contains(target)) {
        replyMenuOpen = false
      }
    }
    const onKey = (event: KeyboardEvent) => {
      if (event.key === 'Escape' && !isImeComposing(event)) {
        event.preventDefault()
        event.stopPropagation()
        closeReplyMenu(true)
      }
    }
    window.addEventListener('mousedown', onDown)
    window.addEventListener('keydown', onKey, true)
    return () => {
      window.removeEventListener('mousedown', onDown)
      window.removeEventListener('keydown', onKey, true)
    }
  })

  const busyKey = $derived(busy ? bulkButtonKey(busyKind) : null)
  const labelBlocked = $derived(reason(caps.canLabel, caps.labelReason))
  const moveBlocked = $derived(
    reason(
      !(caps.folders.length === 1 && caps.folders[0] === 'drafts'),
      t('草稿不能搬到其他資料夾，請先寄出或刪除草稿')
    )
  )

  function run(action: BulkAction, label?: string) {
    labelMenuOpen = false
    onBulk(action, label)
  }

  function toggleLabelMenu() {
    if (labelBlocked) {
      pushToast(labelBlocked, 'info')
      return
    }
    labelMenuOpen = !labelMenuOpen
    if (labelMenuOpen) {
      labelQuery = ''
      newLabelColor = nextLabelColor(labels)
      requestAnimationFrame(() => requestAnimationFrame(() => labelSearchEl?.focus()))
    }
  }

  /** Apply/remove a label but keep the menu open for multi-label tagging. */
  function toggleLabel(label: LabelInfo) {
    if (busy) {
      pushToast(BUSY_REASON, 'info')
      return
    }
    const state = labelStates[label.id] ?? 'none'
    onBulk(state === 'all' ? 'removeLabel' : 'addLabel', label.id)
  }

  async function createAndApply() {
    const name = labelQuery.trim()
    if (!name || creatingLabel) return
    if (exact) {
      toggleLabel(exact)
      labelQuery = ''
      return
    }
    creatingLabel = true
    try {
      const created = await onCreateLabel(name, newLabelColor)
      if (created) {
        onBulk('addLabel', created.id)
        labelQuery = ''
        newLabelColor = nextLabelColor([...labels, created])
        labelSearchEl?.focus()
      }
    } finally {
      creatingLabel = false
    }
  }
</script>

{#snippet actionBtn(
  action: BulkAction,
  label: string,
  enabled: boolean,
  why: string,
  title: string,
  danger = false,
  active = false
)}
  {@const blocked = reason(enabled, why)}
  {@const isBusyBtn = busyKey !== null && busyKey === bulkButtonKey(action)}
  <button
    type="button"
    class="cmd-btn"
    data-action={action}
    class:cmd-danger={danger}
    class:is-active={active}
    class:is-busy={isBusyBtn}
    class:is-disabled={blocked !== null}
    aria-busy={isBusyBtn || undefined}
    data-busy={isBusyBtn || undefined}
    aria-disabled={blocked !== null}
    aria-pressed={active || undefined}
    onclick={() => {
      if (blocked) pushToast(blocked, 'info')
      else run(action)
    }}
    title={blocked ?? title}
  >
    {#if isBusyBtn}<RotateCw size={16} class="spinning" />
    {:else if action === 'archive'}<Archive size={16} />
    {:else if action === 'inbox'}<RotateCcw size={16} />
    {:else if action === 'trash' || action === 'delete'}<Trash2 size={16} />
    {:else if action === 'junk'}<ShieldAlert size={16} />
    {:else if action === 'markRead'}<MailOpen size={16} />
    {:else if action === 'markUnread'}<Mail size={16} />
    {:else if action === 'star' || action === 'unstar'}<Star size={16} fill={active ? 'currentColor' : 'none'} />
    {:else if action === 'important' || action === 'unimportant'}<Flag size={16} fill={active ? 'currentColor' : 'none'} />
    {/if}
    <span class="action-text">{isBusyBtn ? t('處理中…') : label}</span>
  </button>
{/snippet}

<div class="command-bar" class:has-selection={targetMode !== 'none'} role="toolbar" aria-label={t('郵件操作')}>
  <div class="cmd-left scroll-area">
    {#if targetMode === 'checked' && targetIsOpened}
      <span class="selection-chip opened-chip" title={displayModeState.mode === 'single' ? t('工具列動作作用於目前開啟的郵件') : t('工具列動作作用於目前開啟的對話')}>
        <span class="selection-pulse"></span>
        {displayModeState.mode === 'single' ? t('目前開啟的郵件') : t('目前開啟的對話')}
        <button type="button" onclick={onCloseReader} aria-label={displayModeState.mode === 'single' ? t('關閉目前郵件') : t('關閉目前對話')} title={displayModeState.mode === 'single' ? t('關閉目前郵件（Esc）') : t('關閉目前對話（Esc）')}>
          <X size={12} strokeWidth={2.6} />
        </button>
      </span>
      <span class="divider-v"></span>
    {:else if targetMode === 'checked'}
      <span class="selection-chip" title={displayModeState.mode === 'single' ? t('工具列動作作用於選取的郵件') : t('工具列動作作用於選取的對話')}>
        <span class="selection-pulse"></span>
        {t('已選取 {units}', { units: unitCount(displayModeState.mode, targetCount) })}
        <button type="button" onclick={onClearSelection} aria-label={t('取消選取')} title={t('取消選取（Esc）')}>
          <X size={12} strokeWidth={2.6} />
        </button>
      </span>
      <span class="divider-v"></span>
    {:else if targetMode === 'opened'}
      <span class="selection-chip opened-chip" title={displayModeState.mode === 'single' ? t('工具列動作作用於目前開啟的郵件') : t('工具列動作作用於目前開啟的對話')}>
        <span class="selection-pulse"></span>
        {displayModeState.mode === 'single' ? t('目前開啟的郵件') : t('目前開啟的對話')}
        <button type="button" onclick={onCloseReader} aria-label={displayModeState.mode === 'single' ? t('關閉目前郵件') : t('關閉目前對話')} title={displayModeState.mode === 'single' ? t('關閉目前郵件（Esc）') : t('關閉目前對話（Esc）')}>
          <X size={12} strokeWidth={2.6} />
        </button>
      </span>
      <span class="divider-v"></span>
    {/if}

    <div class="reply-split" bind:this={replyMenuEl}>
      <button
        type="button"
        class="cmd-btn reply-main"
        class:is-disabled={replyBlocked !== null}
        aria-disabled={replyBlocked !== null}
        onclick={() => runReplyAction('reply')}
        title={replyBlocked ?? t('回覆{target} (R)', { target: replyTargetLabel })}
        aria-label={replyBlocked ? t('回覆（{reason}）', { reason: replyBlocked }) : t('回覆{target}', { target: replyTargetLabel })}
      >
        <Reply size={16} />
        <span class="action-text">{t('回覆')}</span>
      </button>
      <button
        type="button"
        class="cmd-btn reply-chevron"
        bind:this={replyChevronEl}
        class:menu-open={replyMenuOpen}
        class:is-disabled={replyBlocked !== null}
        aria-disabled={replyBlocked !== null}
        aria-haspopup="menu"
        aria-expanded={replyMenuOpen}
        onclick={toggleReplyMenu}
        title={replyBlocked ?? t('回覆選項：回覆／全部回覆／轉寄')}
        aria-label={t('回覆選項')}
      >
        <ChevronDown size={13} class="chev" />
      </button>
      {#if replyMenuOpen}
        <div
          class="reply-popover"
          role="menu"
          aria-label={t('回覆選項')}
          data-shortcut-shield
          bind:this={replyPopoverEl}
          use:popover={{ anchor: replyChevronEl }}
        >
          <div class="popover-title">{t('作用於{target}', { target: replyTargetLabel })}</div>
          <button type="button" class="reply-option opt-reply" role="menuitem" onclick={() => runReplyAction('reply')} onkeydown={replyMenuKeydown}>
            <Reply size={15} />
            <span>{t('回覆')}</span>
            <span class="reply-shortcut">R</span>
          </button>
          <button type="button" class="reply-option opt-reply-all" role="menuitem" onclick={() => runReplyAction('replyAll')} onkeydown={replyMenuKeydown}>
            <ReplyAll size={15} />
            <span>{t('全部回覆')}</span>
            <span class="reply-shortcut">A</span>
          </button>
          <button type="button" class="reply-option opt-forward" role="menuitem" onclick={() => runReplyAction('forward')} onkeydown={replyMenuKeydown}>
            <Forward size={15} />
            <span>{t('轉寄')}</span>
          </button>
        </div>
      {/if}
    </div>
    <span class="divider-v"></span>

    {#if caps.canRestoreToInbox}
      {@render actionBtn('inbox', caps.restoreLabel, true, '', `${caps.restoreLabel} (E)`)}
    {:else}
      {@render actionBtn('archive', t('封存'), caps.canArchive, caps.archiveReason, t('封存 (E)'))}
    {/if}

    {#if caps.canDeletePermanently}
      {@render actionBtn('delete', caps.deleteLabel, true, '', caps.deleteLabel, true)}
    {:else}
      {@render actionBtn('trash', t('刪除'), caps.canTrash, displayModeState.mode === 'single' ? t('選取的郵件來自不同資料夾，不能一起刪除；請分開處理') : t('選取的對話來自不同資料夾，不能一起刪除；請分開處理'), t('移至「刪除的郵件」 (#)'), true)}
    {/if}

    {@render actionBtn('junk', t('垃圾郵件'), caps.canJunk, caps.junkReason, t('回報為垃圾郵件'))}
    <span class="divider-v"></span>
    {@render actionBtn('markRead', t('已讀'), caps.canMarkRead, t('作用對象都已經是已讀'), t('標示為已讀'))}
    {@render actionBtn('markUnread', t('未讀'), caps.canMarkUnread, t('作用對象都已經是未讀'), t('標示為未讀 (U)'))}
    {@render actionBtn(
      caps.allStarred ? 'unstar' : 'star',
      t('星號'),
      caps.canStar,
      t('草稿不能加星號'),
      caps.allStarred ? t('移除星號 (S)') : t('加上星號 (S)'),
      false,
      caps.allStarred
    )}
    {@render actionBtn(
      caps.allImportant ? 'unimportant' : 'important',
      t('重要'),
      caps.canImportant,
      t('草稿不能標示重要'),
      caps.allImportant ? t('取消重要標記') : t('標示為重要'),
      false,
      caps.allImportant
    )}

    <span class="divider-v"></span>
    <button
      type="button"
      class="cmd-btn cmd-move"
      class:is-busy={busyKey === 'move'}
      class:is-disabled={moveBlocked !== null}
      aria-disabled={moveBlocked !== null}
      aria-busy={busyKey === 'move' || undefined}
      data-busy={busyKey === 'move' || undefined}
      aria-haspopup="menu"
      onclick={(e) => {
        if (moveBlocked) pushToast(moveBlocked, 'info')
        else onMoveTo(e.currentTarget as HTMLElement)
      }}
      title={moveBlocked ?? t('移動到其他資料夾')}
    >
      {#if busyKey === 'move'}<RotateCw size={16} class="spinning" />{:else}<FolderInput size={16} />{/if}
      <span class="action-text">{busyKey === 'move' ? t('處理中…') : t('移動到')}</span>
      {#if busyKey !== 'move'}<ChevronDown size={13} class="chev" />{/if}
    </button>
    <div class="label-menu" bind:this={labelMenuEl}>
      <button
        type="button"
        class="cmd-btn cmd-label"
        bind:this={labelBtnEl}
        class:menu-open={labelMenuOpen}
        class:is-busy={busyKey === 'label'}
        class:is-disabled={labelBlocked !== null}
        aria-disabled={labelBlocked !== null}
        aria-busy={busyKey === 'label' || undefined}
        data-busy={busyKey === 'label' || undefined}
        onclick={toggleLabelMenu}
        aria-haspopup="menu"
        aria-expanded={labelMenuOpen}
        title={labelBlocked ?? t('加上或移除標籤')}
      >
        {#if busyKey === 'label'}<RotateCw size={16} class="spinning" />{:else}<Tag size={16} />{/if}
        <span class="action-text">{busyKey === 'label' ? t('處理中…') : t('標籤')}</span>
        {#if busyKey !== 'label'}<ChevronDown size={13} class="chev" />{/if}
      </button>
      {#if labelMenuOpen}
        <div class="label-popover" role="menu" data-shortcut-shield bind:this={labelPopoverEl} use:popover={{ anchor: labelBtnEl }}>
          <div class="popover-title">
            {targetMode === 'checked' && !targetIsOpened
              ? t('套用到選取的 {units}', { units: unitCount(displayModeState.mode, targetCount) })
              : displayModeState.mode === 'single'
                ? t('套用到目前開啟的郵件')
                : t('套用到目前開啟的對話')}
          </div>
          <input
            bind:this={labelSearchEl}
            bind:value={labelQuery}
            class="label-search"
            type="text"
            placeholder={t('搜尋或輸入新標籤名稱…')}
            aria-label={t('搜尋或建立標籤')}
            maxlength="40"
            onkeydown={(e) => {
              if (e.key === 'Enter' && !isImeComposing(e)) {
                e.preventDefault()
                void createAndApply()
              }
            }}
          />
          <div class="label-options scroll-area">
            {#each visibleLabels as label (label.id)}
              {@const state = labelStates[label.id] ?? 'none'}
              <button
                type="button"
                class="label-option"
                role="menuitemcheckbox"
                aria-checked={state === 'all' ? true : state === 'some' ? 'mixed' : false}
                aria-disabled={busy || undefined}
                title={busy ? BUSY_REASON : state === 'all' ? t('點擊移除標籤') : state === 'some' ? displayModeState.mode === 'single' ? t('部分郵件已有此標籤，點擊全部加上') : t('部分對話已有此標籤，點擊全部加上') : t('點擊加上標籤')}
                onclick={() => toggleLabel(label)}
              >
                <span class="label-swatch" style:background={safeLabelColor(label.color)}></span>
                <span class="label-option-name">{label.name}</span>
                <span class="label-option-count">{displayModeState.mode === 'single' ? (label.emailTotal ?? label.total) : label.total}</span>
                {#if busyKey === 'label'}
                  <RotateCw size={14} class="spinning label-check" />
                {:else if state === 'all'}
                  <Check size={14} strokeWidth={2.6} class="label-check" />
                {:else if state === 'some'}
                  <Minus size={14} strokeWidth={2.6} class="label-check" />
                {/if}
              </button>
            {/each}
            {#if visibleLabels.length === 0 && !canCreate}
              <div class="popover-empty">{labels.length === 0 ? t('尚無標籤，在上方輸入名稱建立') : t('沒有符合的標籤')}</div>
            {/if}
          </div>
          {#if canCreate}
            <div class="label-create">
              <div class="label-palette" role="radiogroup" aria-label={t('新標籤顏色')}>
                {#each LABEL_COLORS as color (color)}
                  <button
                    type="button"
                    class="palette-dot"
                    class:selected={newLabelColor === color}
                    style:background={color}
                    title={color}
                    aria-label={t('顏色 {color}', { color })}
                    aria-checked={newLabelColor === color}
                    role="radio"
                    onclick={() => (newLabelColor = color)}
                  ></button>
                {/each}
                <input
                  type="color"
                  class="palette-custom"
                  bind:value={newLabelColor}
                  title={t('自選顏色')}
                  aria-label={t('自選顏色')}
                />
              </div>
              <button
                type="button"
                class="label-create-btn"
                disabled={creatingLabel}
                onclick={() => void createAndApply()}
              >
                <Plus size={14} strokeWidth={2.4} />
                {creatingLabel ? t('建立中…') : t('建立標籤「{name}」並套用', { name: labelQuery.trim() })}
              </button>
            </div>
          {/if}
          <div class="popover-foot">{t('點擊加上／移除，可連續標多個；Enter 建立新標籤')}</div>
        </div>
      {/if}
    </div>
  </div>

  <div class="cmd-right">
    <div class="view-toggle" role="group" aria-label={t('檢視模式')}>
      <span class="view-thumb" class:grid={layout === 'grid'} aria-hidden="true"></span>
      <button
        type="button"
        class:active={layout === 'list'}
        aria-pressed={layout === 'list'}
        onclick={() => (layout = 'list')}
        title={t('清單檢視')}
      >
        <LayoutList size={15} />
        <span>{t('清單')}</span>
      </button>
      <button
        type="button"
        class:active={layout === 'grid'}
        aria-pressed={layout === 'grid'}
        onclick={() => (layout = 'grid')}
        title={t('格線檢視（虛擬網格）')}
      >
        <LayoutGrid size={15} />
        <span>{t('格線')}</span>
      </button>
    </div>

    <label class="sort-select" title={t('排序方式')}>
      <ArrowUpDown size={14} />
      <select bind:value={sort} aria-label={t('排序方式')}>
        <option value="newest">{t('最新優先')}</option>
        <option value="oldest">{t('最舊優先')}</option>
        <option value="sender">{t('依寄件人')}</option>
        <option value="unread">{t('未讀優先')}</option>
      </select>
      <ChevronDown size={13} class="select-chev" />
    </label>

    <button
      type="button"
      class="icon-btn refresh-btn"
      class:is-disabled={refreshing}
      aria-disabled={refreshing}
      onclick={() => {
        if (refreshing) pushToast(t('重新整理中…'), 'info')
        else onRefresh()
      }}
      title={refreshing ? t('正在同步收信…') : t('立即同步收信')}
      aria-label={t('立即同步收信')}
    >
      <RotateCw size={15} class={refreshing ? 'spinning' : ''} />
    </button>
  </div>
</div>

<style>
  .command-bar {
    position: relative;
    z-index: 20;
    /* Container queries below key off the bar's own width, so a
       widened sidebar compacts the toolbar the same way a narrower
       window does (viewport breakpoints could not see that). */
    container-type: inline-size;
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
    box-shadow: 0 0 0 3px rgba(var(--ember-rgb), 0.2);
  }

  .selection-chip button {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 21px;
    height: 21px;
    border-radius: 50%;
    color: inherit;
    background: rgba(var(--forest-rgb), 0.12);
  }

  .selection-chip button:hover {
    background: rgba(var(--forest-rgb), 0.22);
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

  .cmd-btn:hover:not(.is-disabled),
  .cmd-btn.menu-open {
    background: rgba(var(--ink-rgb), 0.06);
    color: var(--ink);
  }

  .cmd-btn.is-disabled {
    opacity: 0.36;
    cursor: not-allowed;
  }

  /* The button running the bulk operation: spinner + 處理中… must stay
     fully readable, unlike the other (merely disabled) buttons. */
  .cmd-btn.is-busy {
    opacity: 1;
    cursor: wait;
    color: var(--forest);
    background: var(--forest-soft);
  }

  .reply-split {
    display: inline-flex;
    align-items: center;
    flex: none;
    border-radius: 10px;
    background: var(--forest-soft);
  }
  .reply-split .cmd-btn {
    color: var(--forest);
    font-weight: 750;
  }
  .reply-split .reply-main {
    padding-right: 4px;
    border-radius: 10px 0 0 10px;
  }
  .reply-split .reply-chevron {
    padding: 0 5px 0 1px;
    border-radius: 0 10px 10px 0;
  }
  .reply-popover {
    width: 230px;
    max-width: calc(100vw - 16px);
    padding: 7px;
    border-radius: 15px;
    background: var(--card-strong);
    border: 1px solid var(--line);
    box-shadow: var(--shadow-md);
    animation: pop-in 0.16s var(--ease-out);
  }
  .reply-option {
    display: flex;
    align-items: center;
    gap: 9px;
    width: 100%;
    min-height: 36px;
    padding: 0 9px;
    border-radius: 9px;
    font-size: 13px;
    font-weight: 650;
    color: var(--ink-2);
    text-align: left;
  }
  .reply-option:hover,
  .reply-option:focus-visible {
    background: var(--paper);
    color: var(--ink);
    outline: none;
  }
  .reply-option span:nth-child(2) {
    flex: 1;
  }
  .reply-shortcut {
    font-size: 10.5px;
    font-weight: 700;
    color: var(--faint);
  }

  .cmd-btn.is-active {
    color: var(--ember-deep);
    background: var(--ember-soft);
  }

  .refresh-btn.is-disabled {
    opacity: 0.45;
    cursor: wait;
  }

  .popover-empty {
    padding: 8px 9px;
    font-size: 12px;
    color: var(--muted);
  }

  .cmd-danger:hover:not(.is-disabled) {
    color: var(--rose);
    background: rgba(var(--rose-rgb), 0.09);
  }

  .cmd-btn :global(svg) {
    flex: none;
  }

  /* Semantic action icon colours (Outlook-style): only the icon is
     coloured, text keeps the theme ink. Light-scheme values are dark
     enough on pale surfaces; the dark-scheme block brightens them.
     Popovers are portalled to <body>, so the variables are declared
     on them as well as on the bar itself. */
  .command-bar,
  .reply-popover,
  .label-popover {
    --icon-reply: #7c3aed;
    --icon-reply-all: #5b5bd6;
    --icon-forward: #0f6cbd;
    --icon-archive: #15803d;
    --icon-restore: #0f6cbd;
    --icon-delete: #d92d20;
    --icon-junk: #b54708;
    --icon-read: #175cd3;
    --icon-star: #a16207;
    --icon-important: #d92d20;
    --icon-move: #4e6a85;
    --icon-label: #be185d;
    --icon-refresh: #0e7490;
    --icon-view: #4e6a85;
    --icon-sort: #6941c6;
  }
  :global(:root[data-scheme='dark']) .command-bar,
  :global(:root[data-scheme='dark']) .reply-popover,
  :global(:root[data-scheme='dark']) .label-popover {
    --icon-reply: #b79cff;
    --icon-reply-all: #a5b4fc;
    --icon-forward: #7cc4ff;
    --icon-archive: #5fd68b;
    --icon-restore: #7cc4ff;
    --icon-delete: #ff8a7a;
    --icon-junk: #ffb84d;
    --icon-read: #84adff;
    --icon-star: #ffd34d;
    --icon-important: #ff8a7a;
    --icon-move: #a8bfd4;
    --icon-label: #f9a8d4;
    --icon-refresh: #67e8f9;
    --icon-view: #a8bfd4;
    --icon-sort: #c4b5fd;
  }
  .reply-main :global(svg),
  .reply-chevron :global(svg) { color: var(--icon-reply); }
  .opt-reply :global(svg) { color: var(--icon-reply); }
  .opt-reply-all :global(svg) { color: var(--icon-reply-all); }
  .opt-forward :global(svg) { color: var(--icon-forward); }
  .cmd-btn[data-action='archive'] :global(svg) { color: var(--icon-archive); }
  .cmd-btn[data-action='inbox'] :global(svg) { color: var(--icon-restore); }
  .cmd-btn[data-action='trash'] :global(svg),
  .cmd-btn[data-action='delete'] :global(svg) { color: var(--icon-delete); }
  .cmd-btn[data-action='junk'] :global(svg) { color: var(--icon-junk); }
  .cmd-btn[data-action='markRead'] :global(svg),
  .cmd-btn[data-action='markUnread'] :global(svg) { color: var(--icon-read); }
  .cmd-btn[data-action='star'] :global(svg),
  .cmd-btn[data-action='unstar'] :global(svg) { color: var(--icon-star); }
  .cmd-btn[data-action='important'] :global(svg),
  .cmd-btn[data-action='unimportant'] :global(svg) { color: var(--icon-important); }
  .cmd-move :global(svg) { color: var(--icon-move); }
  .cmd-label :global(svg) { color: var(--icon-label); }
  .refresh-btn :global(svg) { color: var(--icon-refresh); }
  .view-toggle button :global(svg) { color: var(--icon-view); }
  .sort-select :global(svg) { color: var(--icon-sort); }
  /* Disabled: whole button already fades; desaturate the icon too so
     the semantic colour reads as inactive, not just dimmer. */
  .cmd-btn.is-disabled :global(svg),
  .refresh-btn.is-disabled :global(svg) { filter: saturate(0.25); }

  .chev {
    opacity: 0.55;
    margin-left: -2px;
  }

  .label-menu {
    position: relative;
    flex: none;
  }

  .label-popover {
    /* Portalled to <body> + fixed by the popover action: .cmd-left has
       overflow-x:auto, which also clips vertically, so an absolutely
       positioned menu inside the toolbar was cut off. */
    width: 248px;
    max-width: calc(100vw - 16px);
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
    box-shadow: 0 0 0 3px rgba(var(--ink-rgb), 0.05);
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
    background: rgba(var(--ink-rgb), 0.06);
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
      0 2px 8px -2px rgba(var(--ink-rgb), 0.18),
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
    background: rgba(var(--ink-rgb), 0.045);
  }

  .sort-select:focus-within {
    background: var(--card);
    border-color: rgba(var(--forest-rgb), 0.3);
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

  /* Compaction ladder (container = bar width; at the default 256px
     sidebar a 1440px window gives the bar ~1178px):
     - <=1180px: tighten chip/buttons/view-toggle/sort so icon+text
       still fits at 1440/1536 instead of dropping labels at 1600.
     - <=1020px: icon-only (tooltips keep the names); this is the
       1280px-window-and-below / wide-sidebar case. */
  @media (max-width: 1440px) {
    .command-bar {
      gap: 8px;
      padding: 0 12px;
    }
  }

  @container (max-width: 1180px) {
    /* Reply split button joined the bar: tighten further so the
       longest state (還原/永久刪除 in 刪除的郵件) still fits icon+text
       at a 1440px window instead of clipping 標籤. */
    .selection-chip {
      gap: 4px;
      padding-left: 7px;
      font-size: 11px;
    }
    .cmd-btn {
      gap: 4px;
      padding: 0 5px;
      font-size: 11.5px;
    }
    .reply-split .reply-main {
      padding-right: 2px;
    }
    .reply-split .reply-chevron {
      padding: 0 3px 0 0;
    }
    .view-toggle button {
      width: 48px;
    }
    .sort-select {
      padding: 0 4px 0 5px;
    }
    .sort-select select {
      width: 64px;
      font-size: 11.5px;
    }
    .cmd-right {
      gap: 5px;
    }
  }

  @container (max-width: 1020px) {
    .action-text {
      display: none;
    }
    .cmd-btn.is-busy .action-text {
      display: inline;
    }
    .cmd-btn {
      padding: 0 9px;
    }
  }

  @container (max-width: 820px) {
    /* Sorting is the least-used control here; dropping it keeps every
       action icon (incl. 標籤) inside the bar without scrolling. */
    .sort-select {
      display: none;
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
  .label-search {
    width: 100%;
    height: 32px;
    margin: 2px 0 6px;
    padding: 0 10px;
    border-radius: 9px;
    border: 1px solid var(--line);
    background: var(--paper);
    font-size: 12.5px;
    color: var(--ink);
    outline: none;
  }

  .label-search:focus {
    border-color: rgba(var(--forest-rgb), 0.45);
    box-shadow: 0 0 0 3px rgba(var(--forest-rgb), 0.12);
  }

  .label-options {
    max-height: 240px;
    overflow-y: auto;
  }

  .label-option-count {
    font-size: 10.5px;
    font-weight: 650;
    color: var(--faint);
    font-variant-numeric: tabular-nums;
  }

  .label-create {
    margin-top: 6px;
    padding-top: 8px;
    border-top: 1px solid var(--line-soft);
  }

  .label-palette {
    display: flex;
    align-items: center;
    gap: 5px;
    padding: 0 2px 8px;
  }

  .palette-dot {
    width: 17px;
    height: 17px;
    border-radius: 50%;
    flex: none;
    box-shadow: inset 0 0 0 1px rgba(var(--ink-rgb), 0.12);
    transition: transform 0.12s var(--ease);
  }

  .palette-dot:hover {
    transform: scale(1.15);
  }

  .palette-dot.selected {
    box-shadow:
      0 0 0 2px var(--card-strong),
      0 0 0 4px var(--forest);
  }

  .palette-custom {
    width: 22px;
    height: 22px;
    margin-left: auto;
    padding: 0;
    border: none;
    border-radius: 50%;
    background: none;
    cursor: pointer;
  }

  .label-create-btn {
    display: flex;
    align-items: center;
    gap: 6px;
    width: 100%;
    min-height: 34px;
    padding: 6px 9px;
    border-radius: 9px;
    font-size: 12.5px;
    font-weight: 700;
    color: var(--forest);
    background: var(--forest-soft);
    text-align: left;
    transition: filter 0.14s var(--ease);
  }

  .label-create-btn:hover:not(:disabled) {
    filter: brightness(0.97);
  }

  .label-create-btn:disabled {
    opacity: 0.55;
    cursor: wait;
  }

  /* ---------- Compact density (Outlook-like) ---------- */
  :global(html[data-density='compact']) .command-bar {
    padding: 0 12px;
  }
  :global(html[data-density='compact']) .cmd-btn {
    height: 30px;
    padding: 0 8px;
  }
  :global(html[data-density='compact']) .view-toggle {
    height: 30px;
  }
  :global(html[data-density='compact']) .label-option {
    height: 30px;
  }
  :global(html[data-density='compact']) .selection-chip {
    height: 27px;
  }

</style>
