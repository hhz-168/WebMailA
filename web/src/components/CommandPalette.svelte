<script lang="ts">
  import { Command, LayoutGrid, List, MailOpen, RefreshCw, Search, Settings, SquarePen, UserRound } from '@lucide/svelte'
  import type { Component } from 'svelte'
  import type { Contact } from '@/lib/types'
  import Avatar from './Avatar.svelte'
  import { isImeComposing } from '@/lib/ime'
  import { modalTrap } from '@/lib/modal'
  import { t } from '@/lib/i18n.svelte'

  interface Props {
    contacts: Contact[]
    view: 'list' | 'grid'
    onClose: () => void
    onCompose: (to?: string) => void
    onToggleView: () => void
    onMarkAllRead: () => void
    onRefresh: () => void
    onOpenSettings: () => void
    onShowShortcuts: () => void
  }

  let { contacts, view, onClose, onCompose, onToggleView, onMarkAllRead, onRefresh, onOpenSettings, onShowShortcuts }: Props = $props()

  interface PaletteItem {
    id: string
    group: '指令' | '聯絡人'
    title: string
    subtitle: string
    icon?: Component
    contact?: Contact
    hint?: string
    run: () => void
  }

  let query = $state('')
  let active = $state(0)
  let inputEl: HTMLInputElement | undefined = $state()

  $effect(() => {
    inputEl?.focus()
  })

  const commands = $derived<PaletteItem[]>([
    {
      id: 'compose',
      group: '指令',
      title: t('撰寫新郵件'),
      subtitle: t('以 Markdown 開啟新的撰寫視窗'),
      icon: SquarePen,
      hint: 'C',
      run: () => onCompose()
    },
    {
      id: 'view',
      group: '指令',
      title: view === 'list' ? t('切換為格狀檢視') : t('切換為清單檢視'),
      subtitle: view === 'list' ? t('用卡片牆掃描含圖片的郵件') : t('用虛擬清單快速掃讀郵件'),
      icon: view === 'list' ? LayoutGrid : List,
      hint: 'G',
      run: onToggleView
    },
    {
      id: 'read-all',
      group: '指令',
      title: t('將目前篩選範圍全部標示為已讀'),
      subtitle: t('包含尚未載入的郵件，一次清除未讀標記'),
      icon: MailOpen,
      run: onMarkAllRead
    },
    {
      id: 'refresh',
      group: '指令',
      title: t('重新整理信箱'),
      subtitle: t('重新載入資料夾、聯絡人與統計'),
      icon: RefreshCw,
      run: onRefresh
    },
    {
      id: 'settings',
      group: '指令',
      title: t('帳號與郵件伺服器設定'),
      subtitle: t('設定 IMAP 收信、SMTP 寄信、密碼與顯示名稱'),
      icon: Settings,
      run: onOpenSettings
    },
    {
      id: 'shortcuts',
      group: '指令',
      title: t('查看鍵盤快捷鍵'),
      subtitle: t('像 Hotmail 一樣快，但更順手'),
      icon: Command,
      hint: '?',
      run: onShowShortcuts
    }
  ])

  const results = $derived.by<PaletteItem[]>(() => {
    const q = query.trim().toLowerCase()
    const cmdHits = commands.filter((c) => !q || c.title.toLowerCase().includes(q) || c.subtitle.toLowerCase().includes(q))
    const contactHits: PaletteItem[] = contacts
      .filter((c) => q && (c.name.toLowerCase().includes(q) || c.email.toLowerCase().includes(q)))
      .slice(0, 7)
      .map((c) => ({
        id: `contact:${c.email}`,
        group: '聯絡人' as const,
        title: c.name,
        subtitle: c.email,
        contact: c,
        run: () => onCompose(`${c.name} <${c.email}>`)
      }))
    return [...cmdHits, ...contactHits]
  })

  $effect(() => {
    void query
    active = 0
  })

  const safeActive = $derived(Math.min(active, Math.max(0, results.length - 1)))
  const grouped = $derived.by(() => {
    const groups: { label: string; items: { item: PaletteItem; index: number }[] }[] = []
    results.forEach((item, index) => {
      let group = groups.find((g) => g.label === item.group)
      if (!group) {
        group = { label: item.group, items: [] }
        groups.push(group)
      }
      group.items.push({ item, index })
    })
    return groups
  })

  function execute(item: PaletteItem | undefined) {
    if (!item) return
    item.run()
    onClose()
  }

  function handleKeydown(event: KeyboardEvent) {
    if (isImeComposing(event)) return
    if (event.key === 'Escape') {
      event.preventDefault()
      onClose()
    } else if (event.key === 'ArrowDown') {
      event.preventDefault()
      if (results.length > 0) active = (safeActive + 1) % results.length
    } else if (event.key === 'ArrowUp') {
      event.preventDefault()
      if (results.length > 0) active = (safeActive - 1 + results.length) % results.length
    } else if (event.key === 'Enter' && !isImeComposing(event)) {
      event.preventDefault()
      execute(results[safeActive])
    }
  }
</script>

<div
  class="palette-scrim"
  role="presentation"
  onclick={(e) => {
    if (e.target === e.currentTarget) onClose()
  }}
>
  <section
    class="palette"
    role="dialog"
    aria-modal="true"
    aria-label={t('指令面板')}
    use:modalTrap={{ initialFocus: 'input' }}
    onkeydown={(e) => {
      // Esc must close even if focus left the input (e.g. after a
      // mouse click on an item); the input handler owns the rest.
      if (e.key === 'Escape' && !isImeComposing(e) && e.target !== inputEl) {
        e.preventDefault()
        onClose()
      }
    }}
  >
    <div class="palette-input-row">
      <Search size={17} strokeWidth={2} class="palette-search-icon" />
      <input
        bind:this={inputEl}
        bind:value={query}
        onkeydown={handleKeydown}
        type="text"
        placeholder={t('輸入指令，或搜尋聯絡人直接寫信…')}
        aria-label={t('指令或聯絡人')}
        autocomplete="off"
        spellcheck="false"
      />
      <kbd class="palette-esc">Esc</kbd>
    </div>

    <div class="palette-results scroll-area">
      {#if results.length === 0}
        <div class="palette-empty">
          <span class="empty-icon"><Search size={20} strokeWidth={1.7} /></span>
          <strong>{t('找不到「{query}」相關的指令或聯絡人', { query })}</strong>
          <span>{t('試試「新郵件」、「已讀」或聯絡人姓名')}</span>
        </div>
      {:else}
        {#each grouped as group (group.label)}
          <div class="palette-group-label">{t(group.label)}</div>
          {#each group.items as entry (entry.item.id)}
            {@const Icon = entry.item.icon}
            <button
              type="button"
              tabindex="-1"
              class="palette-item"
              class:active={entry.index === safeActive}
              onmouseenter={() => (active = entry.index)}
              onclick={() => execute(entry.item)}
            >
              {#if entry.item.contact}
                <Avatar name={entry.item.contact.name} email={entry.item.contact.email} size={30} />
              {:else if Icon}
                <span class="item-icon"><Icon size={16} strokeWidth={1.9} /></span>
              {:else}
                <span class="item-icon"><Command size={16} /></span>
              {/if}
              <span class="item-text">
                <span class="item-title">{entry.item.title}</span>
                <span class="item-subtitle">{entry.item.subtitle}</span>
              </span>
              {#if entry.item.hint}
                <kbd class="item-hint">{entry.item.hint}</kbd>
              {:else if entry.item.contact}
                <span class="item-action">{t('寫信')}</span>
              {/if}
            </button>
          {/each}
        {/each}
      {/if}
    </div>

    <footer class="palette-foot">
      <span><kbd>↑</kbd><kbd>↓</kbd> {t('選取')}</span>
      <span><kbd>↵</kbd> {t('執行')}</span>
      <span><kbd>Esc</kbd> {t('關閉')}</span>
      <span class="foot-brand"><UserRound size={12} /> {t('WebMailA 指令中心')}</span>
    </footer>
  </section>
</div>

<style>
  .palette-scrim {
    position: fixed;
    inset: 0;
    z-index: 95;
    display: flex;
    justify-content: center;
    align-items: flex-start;
    padding: 11vh 16px 16px;
    background: rgba(8, 19, 14, 0.5);
    backdrop-filter: blur(7px);
    animation: fade-in 0.16s var(--ease);
  }

  .palette {
    width: min(620px, 100%);
    display: flex;
    flex-direction: column;
    border-radius: 19px;
    overflow: hidden;
    background: var(--card-strong);
    border: 1px solid rgba(255, 255, 255, 0.22);
    box-shadow:
      0 44px 100px -30px rgba(4, 14, 9, 0.72),
      0 0 0 1px rgba(var(--ink-rgb), 0.08);
    animation: palette-in 0.22s var(--ease-out);
  }

  @keyframes palette-in {
    from {
      opacity: 0;
      transform: translateY(-12px) scale(0.98);
    }
    to {
      opacity: 1;
      transform: translateY(0) scale(1);
    }
  }

  .palette-input-row {
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 0 14px 0 16px;
    height: 54px;
    border-bottom: 1px solid var(--line);
    background: linear-gradient(180deg, rgba(var(--card-rgb), 0.5), transparent);
  }

  .palette-search-icon {
    flex: none;
    color: var(--forest);
  }

  .palette-input-row input {
    flex: 1;
    min-width: 0;
    height: 100%;
    border: none;
    outline: none;
    background: transparent;
    font-size: 14.5px;
    font-weight: 600;
    color: var(--ink);
  }

  .palette-input-row input::placeholder {
    color: var(--faint);
    font-weight: 500;
  }

  .palette-esc {
    flex: none;
    height: 22px;
    padding: 0 7px;
    display: inline-flex;
    align-items: center;
    border-radius: 6px;
    border: 1px solid var(--line-strong);
    background: rgba(var(--ink-rgb), 0.035);
    font-family: var(--font-mono);
    font-size: 10px;
    font-weight: 650;
    color: var(--muted);
  }

  .palette-results {
    max-height: min(46vh, 400px);
    overflow-y: auto;
    padding: 6px 7px 8px;
  }

  .palette-group-label {
    padding: 8px 10px 4px;
    font-size: 10px;
    font-weight: 800;
    letter-spacing: 0.1em;
    text-transform: uppercase;
    color: var(--faint);
  }

  .palette-item {
    display: flex;
    align-items: center;
    gap: 10px;
    width: 100%;
    padding: 8px 10px;
    border-radius: 11px;
    text-align: left;
    transition: background-color 0.12s var(--ease);
  }

  .palette-item.active {
    background: var(--forest-soft);
  }

  .item-icon {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 30px;
    height: 30px;
    flex: none;
    border-radius: 9px;
    color: var(--ink-3);
    background: rgba(var(--ink-rgb), 0.055);
    transition:
      background-color 0.12s var(--ease),
      color 0.12s var(--ease);
  }

  .palette-item.active .item-icon {
    color: var(--forest);
    background: rgba(var(--forest-rgb), 0.13);
  }

  .item-text {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    line-height: 1.32;
  }

  .item-title {
    font-size: 13px;
    font-weight: 700;
    color: var(--ink);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .item-subtitle {
    font-size: 11px;
    font-weight: 500;
    color: var(--muted);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .item-hint {
    flex: none;
    height: 22px;
    padding: 0 7px;
    display: inline-flex;
    align-items: center;
    border-radius: 6px;
    border: 1px solid var(--line);
    background: rgba(var(--card-rgb), 0.5);
    font-family: var(--font-mono);
    font-size: 10px;
    font-weight: 650;
    color: var(--muted);
  }

  .item-action {
    flex: none;
    padding: 0 8px;
    height: 22px;
    display: inline-flex;
    align-items: center;
    border-radius: 6px;
    font-size: 10.5px;
    font-weight: 750;
    color: var(--forest);
    background: rgba(var(--forest-rgb), 0.1);
    opacity: 0;
    transition: opacity 0.12s var(--ease);
  }

  .palette-item.active .item-action {
    opacity: 1;
  }

  .palette-empty {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 6px;
    padding: 34px 20px 32px;
    text-align: center;
  }

  .empty-icon {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 44px;
    height: 44px;
    margin-bottom: 4px;
    border-radius: 14px;
    color: var(--muted);
    background: rgba(var(--ink-rgb), 0.055);
  }

  .palette-empty strong {
    font-size: 13px;
    font-weight: 700;
    color: var(--ink);
  }

  .palette-empty span:last-child {
    font-size: 11.5px;
    color: var(--muted);
  }

  .palette-foot {
    display: flex;
    align-items: center;
    gap: 14px;
    height: 38px;
    padding: 0 14px;
    border-top: 1px solid var(--line);
    background: rgba(var(--paper-rgb), 0.6);
    font-size: 10.5px;
    font-weight: 550;
    color: var(--muted);
  }

  .palette-foot span {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    white-space: nowrap;
  }

  .palette-foot kbd {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    min-width: 18px;
    height: 18px;
    padding: 0 4px;
    border-radius: 5px;
    border: 1px solid var(--line);
    background: var(--card);
    font-family: var(--font-mono);
    font-size: 9px;
    font-weight: 700;
    color: var(--ink-3);
  }

  .foot-brand {
    margin-left: auto;
    color: var(--faint);
  }

  @media (max-width: 640px) {
    .palette-foot span:not(.foot-brand) {
      display: none;
    }
    .foot-brand {
      margin-left: 0;
    }
  }
</style>
