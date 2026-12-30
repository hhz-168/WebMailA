<script lang="ts">
  import { Check, CheckCircle2, CircleAlert, Command, Menu, Monitor, Moon, RefreshCw, Search, Settings, Sun, X } from '@lucide/svelte'
  import BrandMark from './BrandMark.svelte'
  import NotificationCenter from './NotificationCenter.svelte'
  import { setThemeMode, themeState, THEME_CATALOG, type ThemeMode } from '@/lib/theme.svelte'
  import type { AppNotification } from '@/lib/notifications.svelte'
  import { popover, swallowNextClick } from '@/lib/popover'
  import Avatar from './Avatar.svelte'
  import type { AppInfo, Contact } from '@/lib/types'
  import { MOD_KEY } from '@/lib/format'
  import { isImeComposing } from '@/lib/ime'
  import { searchQueryWarnings } from '@/lib/searchQuery'
  import type { SyncUi } from '@/lib/syncUi'
  import { t } from '@/lib/i18n.svelte'

  interface Props {
    account: Contact
    appInfo: AppInfo
    searchQuery?: string
    connection?: 'online' | 'offline'
    syncUi?: SyncUi
    onOpenPalette: () => void
    onOpenSidebar: () => void
    sidebarExpanded?: boolean
    onOpenSettings: () => void
    onSearchFocus?: () => void
    onOpenNotification: (notification: AppNotification) => void
  }

  let {
    account,
    appInfo,
    searchQuery = $bindable(''),
    connection = 'online',
    syncUi: syncUiProp,
    onOpenPalette,
    onOpenSidebar,
    sidebarExpanded = false,
    onOpenSettings,
    onOpenNotification
  }: Props = $props()

  const syncUi = $derived(
    syncUiProp ?? { kind: 'local' as const, label: t('Markdown 已同步'), detail: '' }
  )

  // Theme quick switch: every catalog theme plus 跟隨系統 (same
  // preference as Settings → 外觀， persisted by lib/theme.svelte.ts).
  const THEME_OPTIONS = $derived<Array<{ mode: ThemeMode; label: string; accent: string }>>([
    ...THEME_CATALOG.map((theme) => ({
      mode: theme.id as ThemeMode,
      label: t(theme.label),
      accent: theme.swatch.accent
    })),
    { mode: 'system' as ThemeMode, label: t('跟隨系統'), accent: '#8a9a8f' }
  ])
  let themeMenuOpen = $state(false)
  let themeBtnEl: HTMLButtonElement | undefined = $state()
  let themeMenuEl: HTMLDivElement | undefined = $state()
  const themeIcon = $derived(
    themeState.mode === 'system' ? Monitor : themeState.scheme === 'dark' ? Moon : Sun
  )
  const themeLabel = $derived(
    THEME_OPTIONS.find((o) => o.mode === themeState.mode)?.label ?? t('跟隨系統')
  )

  function closeThemeMenu(restoreFocus = true) {
    themeMenuOpen = false
    if (restoreFocus) themeBtnEl?.focus()
  }

  $effect(() => {
    if (!themeMenuOpen) return
    const onDown = (event: MouseEvent) => {
      const target = event.target as Node
      if (themeMenuEl?.contains(target) || themeBtnEl?.contains(target)) return
      if (event.button === 0) swallowNextClick()
      closeThemeMenu(false)
    }
    const onKey = (event: KeyboardEvent) => {
      if (event.key === 'Escape' && !isImeComposing(event)) {
        event.preventDefault()
        event.stopPropagation()
        closeThemeMenu()
      }
    }
    window.addEventListener('mousedown', onDown)
    window.addEventListener('keydown', onKey, true)
    return () => {
      window.removeEventListener('mousedown', onDown)
      window.removeEventListener('keydown', onKey, true)
    }
  })

  let inputEl: HTMLInputElement | undefined = $state()

  export function focusSearch() {
    inputEl?.focus()
    inputEl?.select()
  }

  // Operator warnings (is:banana, from: with no value…) appear only
  // after a typing pause or Enter, so mid-typing states like "from:"
  // on the way to "from:maya" do not nag. The backend ignores those
  // tokens and widens the result set; this is the explanation.
  let settledQuery = $state('')
  $effect(() => {
    const next = searchQuery
    const timer = setTimeout(() => (settledQuery = next), 700)
    return () => clearTimeout(timer)
  })
  const warnings = $derived(
    settledQuery === searchQuery ? searchQueryWarnings(settledQuery) : []
  )

  // The full placeholder truncates mid-word on phone widths; swap in
  // a short one instead of letting it clip.
  let narrow = $state(false)
  $effect(() => {
    const mq = window.matchMedia('(max-width: 720px)')
    narrow = mq.matches
    const onChange = (e: MediaQueryListEvent) => (narrow = e.matches)
    mq.addEventListener('change', onChange)
    return () => mq.removeEventListener('change', onChange)
  })
</script>

<header class="topbar">
  <div class="topbar-inner">
  <div class="topbar-left">
    <button
      class="icon-btn topbar-menu"
      onclick={onOpenSidebar}
      aria-label={t('折疊或展開左欄')}
      aria-expanded={sidebarExpanded}
      title={t('折疊／展開左欄')}
    >
      <Menu size={20} />
    </button>
    <div class="brand" title={t('WebMailA — Markdown 郵件客戶端')}>
      <BrandMark size={36} />
      <div class="brand-text">
        <span class="brand-name">WebMail<span class="brand-a">A</span></span>
        <span class="brand-sub">{t('Markdown 郵件工作台')}</span>
      </div>
    </div>
  </div>

  <div class="search-shell">
    <label class="search-box">
      <Search size={17} strokeWidth={2} class="search-icon" aria-hidden="true" />
      <input
        bind:this={inputEl}
        type="text"
        bind:value={searchQuery}
        onkeydown={(e) => {
          if (e.key === 'Escape' && !isImeComposing(e)) {
            e.preventDefault()
            if (searchQuery) searchQuery = ''
            else inputEl?.blur()
          } else if (e.key === 'Enter' && !isImeComposing(e)) {
            settledQuery = searchQuery
          }
        }}
        placeholder={narrow ? t('搜尋郵件…') : t('搜尋所有郵件、寄件人、標籤…  試試 is:unread from:maya')}
        aria-label={t('搜尋郵件')}
        autocomplete="off"
        spellcheck="false"
      />
      {#if searchQuery}
        <button
          type="button"
          class="search-clear"
          onclick={() => {
            searchQuery = ''
            inputEl?.focus()
          }}
          aria-label={t('清除搜尋')}
          title={t('清除搜尋')}
        >
          <X size={14} strokeWidth={2.4} />
        </button>
      {:else}
        <span class="search-hint" aria-hidden="true">
          <span class="search-op">from:</span> <span class="search-op">is:unread</span> <span class="search-op">{t('has:附件')}</span>
        </span>
      {/if}
      <button type="button" class="search-palette" onclick={onOpenPalette} title={t('命令面板（{key} K）', { key: MOD_KEY })}>
        <Command size={11} strokeWidth={2.4} />
        <span>{MOD_KEY === '⌘' ? 'K' : 'Ctrl K'}</span>
      </button>
    </label>
    {#if warnings.length > 0}
      <div class="search-warning" role="status" aria-live="polite">
        <CircleAlert size={13} strokeWidth={2.2} />
        <span>{warnings.join('；')}</span>
      </div>
    {/if}
  </div>

  <div class="topbar-right">
    <div class="status-group">
      <button
        type="button"
        class="status-pill sync-pill"
        class:offline={syncUi.kind === 'offline'}
        class:sync-error={syncUi.kind === 'error'}
        class:syncing={syncUi.kind === 'syncing'}
        title={syncUi.kind === 'error'
          ? t('{detail}（點擊開啟帳號設定檢查伺服器/密碼）', { detail: syncUi.detail })
          : syncUi.detail || appInfo.vaultDir}
        role="status"
        aria-live="polite"
        data-sync-kind={syncUi.kind}
        onclick={() => {
          if (syncUi.kind === 'error') onOpenSettings()
        }}
      >
        {#if syncUi.kind === 'offline' || syncUi.kind === 'error'}
          <CircleAlert size={13} />
        {:else if syncUi.kind === 'syncing'}
          <RefreshCw size={13} class="spinning" />
        {:else}
          <CheckCircle2 size={13} />
        {/if}
        {t(syncUi.label)}
      </button>
      <span
        class="status-pill office-pill"
        class:is-on={appInfo.onlyofficeEnabled}
        title={appInfo.onlyofficeEnabled
          ? `OnlyOffice Document Server：${appInfo.onlyofficePublicUrl ?? ''}`
          : t('尚未設定 OnlyOffice；請先於 ../onlyoffice-lite 啟動共用容器再啟動 WebMailA')}
      >
        <span class="office-dot"></span>
        OnlyOffice {appInfo.onlyofficeEnabled ? t('已連線') : t('未設定')}
      </span>
      <button
        type="button"
        class="status-pill mail-pill"
        class:is-on={appInfo.imapConfigured}
        title={appInfo.imapConfigured
          ? t('IMAP 收信與 SMTP 寄信已設定，點擊開啟帳號設定')
          : t('尚未設定 IMAP／SMTP 伺服器，點擊開啟帳號設定')}
        onclick={onOpenSettings}
      >
        <span class="office-dot"></span>
        {appInfo.imapConfigured ? t('IMAP 已連線') : t('IMAP 未設定')}
      </button>
    </div>
    <div class="theme-wrap">
      <button
        type="button"
        class="icon-btn theme-btn"
        bind:this={themeBtnEl}
        onclick={() => (themeMenuOpen = !themeMenuOpen)}
        aria-label={t('外觀主題：{theme}，點擊切換', { theme: themeLabel })}
        aria-haspopup="menu"
        aria-expanded={themeMenuOpen}
        title={t('外觀主題：{theme}', { theme: themeLabel })}
      >
        {#if themeIcon === Moon}
          <Moon size={18} strokeWidth={2} />
        {:else if themeIcon === Sun}
          <Sun size={18} strokeWidth={2} />
        {:else}
          <Monitor size={18} strokeWidth={2} />
        {/if}
      </button>
      {#if themeMenuOpen}
        <div
          class="theme-menu"
          role="menu"
          aria-label={t('外觀主題')}
          data-shortcut-shield
          bind:this={themeMenuEl}
          use:popover={{ anchor: themeBtnEl, align: 'end', zIndex: 90 }}
        >
          {#each THEME_OPTIONS as option (option.mode)}
            <button
              type="button"
              class="theme-option"
              class:selected={themeState.mode === option.mode}
              role="menuitemradio"
              aria-checked={themeState.mode === option.mode}
              onclick={() => {
                setThemeMode(option.mode)
                closeThemeMenu()
              }}
            >
              <span class="theme-dot" style={`background:${option.accent}`} aria-hidden="true"></span>
              <span>{option.label}</span>
              {#if themeState.mode === option.mode}
                <Check size={14} strokeWidth={2.6} class="theme-check" />
              {/if}
            </button>
          {/each}
        </div>
      {/if}
    </div>
    <NotificationCenter {onOpenNotification} />
    <button
      type="button"
      class="account"
      title={t('{name} · {email} — 點擊開啟帳號與伺服器設定', { name: account.name, email: account.email })}
      onclick={onOpenSettings}
    >
      <Avatar name={account.name} email={account.email} size={36} />
      <div class="account-text">
        <span class="account-name">{account.name}</span>
        <span class="account-mail">{account.email}</span>
      </div>
      <span class="account-gear" aria-hidden="true">
        <Settings size={15} strokeWidth={2} />
      </span>
    </button>
  </div>
  </div>
</header>

<style>
  .topbar {
    position: relative;
    z-index: 30;
    /* Container queries below key off the bar's own width, not the
       viewport: the sidebar eats ~262px, so a 1440px window gives the
       bar only ~1150px and viewport breakpoints left the search input
       squeezed to 0px wide. The flex row lives in .topbar-inner so the
       narrow tier can also restyle the row itself (wrap search to its
       own line), which a container cannot do to itself. Popovers are
       portalled to <body>, so layout containment breaks nothing. */
    container-type: inline-size;
    background: rgba(var(--surface-rgb), 0.9);
    backdrop-filter: blur(18px) saturate(1.1);
    border-bottom: 1px solid var(--line);
  }

  .topbar-inner {
    display: flex;
    align-items: center;
    gap: 18px;
    min-height: var(--topbar-h);
    padding: 0 20px 0 18px;
  }

  .topbar-left {
    display: flex;
    align-items: center;
    gap: 10px;
    flex: none;
    min-width: 214px;
  }

  .topbar-menu {
    display: inline-flex;
  }

  .brand {
    display: flex;
    align-items: center;
    gap: 11px;
    user-select: none;
  }

  .brand-text {
    display: flex;
    flex-direction: column;
    line-height: 1.05;
  }

  .brand-name {
    white-space: nowrap;
    font-family: var(--font-display);
    font-size: 21px;
    font-weight: 640;
    letter-spacing: -0.025em;
    color: var(--ink);
    font-optical-sizing: auto;
  }

  .brand-a {
    color: var(--ember);
    font-style: italic;
    margin-left: 1px;
  }

  .brand-sub {
    white-space: nowrap;
    margin-top: 4px;
    font-size: 10.5px;
    font-weight: 650;
    letter-spacing: 0.06em;
    color: var(--muted);
  }

  .search-shell {
    position: relative;
    flex: 1;
    display: flex;
    justify-content: center;
    min-width: 0;
  }

  .search-warning {
    position: absolute;
    top: calc(100% + 6px);
    left: 50%;
    transform: translateX(-50%);
    z-index: 40;
    display: flex;
    align-items: flex-start;
    gap: 6px;
    width: max-content;
    max-width: min(560px, calc(100vw - 24px));
    padding: 8px 11px;
    border-radius: 11px;
    font-size: 12px;
    font-weight: 600;
    line-height: 1.5;
    color: var(--danger);
    background: var(--danger-bg);
    border: 1px solid rgba(var(--rose-rgb), 0.28);
    box-shadow: 0 14px 34px -14px rgba(80, 20, 30, 0.4);
  }

  .search-warning :global(svg) {
    flex: none;
    margin-top: 2px;
  }

  .search-box {
    display: flex;
    align-items: center;
    gap: 10px;
    width: 100%;
    max-width: 690px;
    height: 42px;
    padding: 0 7px 0 14px;
    border-radius: 14px;
    background: rgba(var(--ink-rgb), 0.05);
    border: 1px solid transparent;
    cursor: text;
    transition:
      background-color 0.18s var(--ease),
      border-color 0.18s var(--ease),
      box-shadow 0.18s var(--ease);
  }

  .search-box:focus-within {
    background: var(--card);
    border-color: rgba(var(--forest-rgb), 0.34);
    box-shadow:
      0 0 0 4px rgba(var(--forest-rgb), 0.08),
      var(--shadow-xs);
  }

  .search-icon {
    flex: none;
    color: var(--muted);
  }

  .search-box input {
    flex: 1;
    min-width: 0;
    height: 100%;
    border: none;
    outline: none;
    background: transparent;
    font-size: 13.5px;
    font-weight: 550;
    color: var(--ink);
  }

  .search-box input::placeholder {
    color: var(--faint);
    font-weight: 500;
  }

  .search-hint {
    display: flex;
    gap: 4px;
    flex: none;
    pointer-events: none;
    padding-right: 2px;
  }

  .search-op {
    padding: 2px 6px;
    border-radius: 6px;
    font-family: var(--font-mono);
    font-size: 10.5px;
    color: var(--muted);
    background: rgba(var(--ink-rgb), 0.05);
    border: 1px solid var(--line-soft);
  }

  .search-clear {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 24px;
    height: 24px;
    flex: none;
    border-radius: 8px;
    color: var(--muted);
    background: rgba(var(--ink-rgb), 0.07);
  }

  .search-clear:hover {
    color: var(--ink);
    background: rgba(var(--ink-rgb), 0.12);
  }

  .search-palette {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    flex: none;
    height: 28px;
    padding: 0 8px;
    border-radius: 9px;
    font-size: 11px;
    font-weight: 700;
    color: var(--muted);
    background: rgba(var(--card-rgb), 0.62);
    border: 1px solid var(--line);
    transition:
      color 0.15s var(--ease),
      background-color 0.15s var(--ease);
  }

  .search-palette:hover {
    color: var(--forest);
    background: var(--card);
  }

  .topbar-right {
    display: flex;
    align-items: center;
    gap: 14px;
    flex: none;
  }

  .status-group {
    display: flex;
    align-items: center;
    gap: 8px;
  }

  .status-pill {
    display: inline-flex;
    flex: none;
    align-items: center;
    gap: 6px;
    height: 28px;
    padding: 0 10px;
    border-radius: 999px;
    font-size: 11.5px;
    font-weight: 650;
    color: var(--forest);
    background: var(--forest-soft);
    white-space: nowrap;
  }

  .status-pill.offline {
    color: var(--danger);
    background: rgba(var(--rose-rgb), 0.14);
  }

  .status-pill.sync-error {
    color: var(--warn-text);
    background: rgba(196, 106, 27, 0.16);
  }

  .status-pill.syncing {
    color: var(--forest);
    background: var(--forest-soft);
  }

  .office-pill {
    color: var(--muted);
    background: rgba(var(--ink-rgb), 0.055);
  }

  .office-pill.is-on {
    color: var(--ember-deep);
    background: var(--ember-soft);
  }

  .office-dot {
    width: 6px;
    height: 6px;
    border-radius: 50%;
    background: var(--faint);
  }

  .office-pill.is-on .office-dot {
    background: var(--ember);
    box-shadow: 0 0 0 3px rgba(var(--ember-rgb), 0.18);
  }

  .mail-pill {
    border: 1px solid transparent;
    cursor: pointer;
    transition:
      background-color 0.15s var(--ease),
      color 0.15s var(--ease),
      border-color 0.15s var(--ease);
  }

  .mail-pill:hover {
    border-color: rgba(var(--forest-rgb), 0.22);
    background: var(--forest-soft);
    color: var(--forest);
  }

  .mail-pill.is-on {
    color: var(--forest);
    background: var(--forest-soft);
  }

  .mail-pill.is-on .office-dot {
    background: #2a8a68;
    box-shadow: 0 0 0 3px rgba(42, 138, 104, 0.18);
  }

  .theme-wrap {
    position: relative;
    flex: none;
  }

  .theme-btn {
    width: 38px;
    height: 38px;
    border-radius: 11px;
  }

  .theme-menu {
    width: 188px;
    max-height: min(70vh, 420px);
    overflow-y: auto;
    padding: 6px;
    border-radius: 14px;
    background: var(--menu-bg);
    border: 1px solid var(--line-strong);
    box-shadow: var(--shadow-lg);
    animation: pop-in 0.18s var(--ease-out);
  }

  .theme-option {
    display: flex;
    align-items: center;
    gap: 9px;
    width: 100%;
    height: 36px;
    padding: 0 10px;
    border-radius: 9px;
    font-size: 13px;
    font-weight: 650;
    color: var(--ink-2);
    text-align: left;
    transition: background-color 0.14s var(--ease);
  }

  .theme-option:hover,
  .theme-option:focus-visible {
    background: rgba(var(--ink-rgb), 0.06);
    outline: none;
  }

  .theme-option.selected {
    color: var(--forest);
    background: var(--forest-soft);
  }

  .theme-option span {
    flex: 1;
  }

  .theme-option .theme-dot {
    flex: none;
    width: 13px;
    height: 13px;
    border-radius: 50%;
    border: 1px solid rgba(var(--ink-rgb), 0.25);
  }

  .account {
    display: flex;
    align-items: center;
    gap: 9px;
    padding: 4px 6px 4px 12px;
    margin: -4px 0;
    border-left: 1px solid var(--line);
    border-radius: 0 12px 12px 0;
    text-align: left;
    transition: background-color 0.15s var(--ease);
  }

  .account:hover {
    background: rgba(var(--ink-rgb), 0.045);
  }

  .account-gear {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 26px;
    height: 26px;
    flex: none;
    border-radius: 8px;
    color: var(--muted);
    background: rgba(var(--ink-rgb), 0.05);
    transition:
      color 0.15s var(--ease),
      background-color 0.15s var(--ease);
  }

  .account:hover .account-gear {
    color: var(--forest);
    background: var(--forest-soft);
  }

  .account-text {
    display: flex;
    flex-direction: column;
    min-width: 0;
    line-height: 1.2;
  }

  .account-name {
    max-width: 160px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-size: 12.5px;
    font-weight: 750;
    color: var(--ink);
  }

  .account-mail {
    font-size: 10.5px;
    color: var(--muted);
    max-width: 160px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  /* Compaction ladder (container = bar width; default 256px sidebar:
     1440px window -> ~1148px, 1280 -> ~988px, 1024 -> ~732px, 390
     phone -> ~362px). Informational chrome drops first so the search
     input always keeps a usable width at every width, not just the
     breakpoints (a 1536px window previously dipped to a 98px input). */
  /* Operator hint chips need a near-max-width search box; below that
     they squeeze the input until the keyword is invisible. */
  @container (max-width: 1600px) {
    .search-hint {
      display: none;
    }
  }

  @container (max-width: 1340px) {
    .office-pill {
      display: none;
    }
    .account-text {
      display: none;
    }
    .account {
      padding-left: 10px;
    }
  }

  @container (max-width: 1020px) {
    .mail-pill {
      display: none;
    }
    .brand-sub {
      display: none;
    }
    .topbar-left {
      min-width: 0;
    }
  }

  @container (max-width: 980px) {
    .brand-text {
      display: none;
    }
    /* Ctrl K still opens the palette; the button is a luxury here. */
    .search-palette {
      display: none;
    }
    .topbar-inner {
      gap: 12px;
      padding: 0 14px;
    }
  }

  /* The healthy sync pill is informational; error/offline/syncing
     states stay visible (and clickable) at every width. */
  @container (max-width: 760px) {
    .sync-pill:not(.offline):not(.sync-error):not(.syncing) {
      display: none;
    }
  }

  /* Phone widths: search gets its own full-width row instead of being
     crushed between brand and account. */
  @container (max-width: 640px) {
    .topbar-inner {
      flex-wrap: wrap;
      min-height: 0;
      padding: 10px 14px;
      row-gap: 10px;
    }
    .topbar-right {
      margin-left: auto;
    }
    .search-shell {
      order: 3;
      flex: 1 1 100%;
    }
    .search-box {
      max-width: none;
    }
  }

  @media (max-width: 720px) {
    .account {
      padding-left: 8px;
      gap: 6px;
    }
  }

  /* ---------- Compact density (Outlook-like) ---------- */
  :global(html[data-density='compact']) .topbar-inner {
    padding-left: 12px;
    padding-right: 14px;
  }
  :global(html[data-density='compact']) .search-box {
    height: 36px;
  }

</style>
