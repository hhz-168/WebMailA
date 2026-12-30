<script lang="ts">
  import {
    Bell,
    CalendarClock,
    CheckCheck,
    CircleAlert,
    Mail,
    RefreshCw,
    SendHorizonal,
    Trash2,
    TriangleAlert
  } from '@lucide/svelte'
  import {
    clearNotifications,
    markAllNotificationsRead,
    markNotificationRead,
    notificationItems,
    unreadCount,
    type AppNotification,
    type NotificationKind
  } from '@/lib/notifications.svelte'
  import { popover, swallowNextClick } from '@/lib/popover'
  import { isImeComposing } from '@/lib/ime'
  import { currentLocale, intlLocale, t } from '@/lib/i18n.svelte'

  interface Props {
    onOpenNotification: (notification: AppNotification) => void
  }

  let { onOpenNotification }: Props = $props()

  let open = $state(false)
  let bellEl: HTMLButtonElement | undefined = $state()
  let panelEl: HTMLDivElement | undefined = $state()

  const unread = $derived(unreadCount(notificationItems))

  const KIND_ICON: Record<NotificationKind, typeof Mail> = {
    mail: Mail,
    calendar: CalendarClock,
    'sync-error': RefreshCw,
    'sync-recovered': RefreshCw,
    'send-failed': SendHorizonal,
    system: TriangleAlert
  }

  function relativeTime(ts: number): string {
    const diff = Date.now() - ts
    if (diff < 60_000) return t('剛剛')
    if (diff < 3_600_000) return t('{n} 分鐘前', { n: Math.floor(diff / 60_000) })
    if (diff < 86_400_000) return t('{n} 小時前', { n: Math.floor(diff / 3_600_000) })
    const d = new Date(ts)
    const sameYear = d.getFullYear() === new Date().getFullYear()
    return d.toLocaleDateString(intlLocale(), {
      ...(sameYear ? {} : { year: 'numeric' }),
      month: 'numeric',
      day: 'numeric'
    })
  }

  function close(restoreFocus = true) {
    open = false
    if (restoreFocus) bellEl?.focus()
  }

  function toggle() {
    open = !open
    if (open) {
      // Focus the first notification (or the panel) so keyboard users
      // land inside; rAF because the popover starts visibility:hidden.
      requestAnimationFrame(() => {
        const first = panelEl?.querySelector<HTMLButtonElement>('.notif-item')
        ;(first ?? panelEl)?.focus()
      })
    }
  }

  function pick(notification: AppNotification) {
    markNotificationRead(notification.id)
    close(false)
    onOpenNotification(notification)
  }

  $effect(() => {
    if (!open) return
    const onDown = (event: MouseEvent) => {
      const target = event.target as Node
      if (panelEl?.contains(target) || bellEl?.contains(target)) return
      if (event.button === 0) swallowNextClick()
      close(false)
    }
    const onKey = (event: KeyboardEvent) => {
      if (isImeComposing(event)) return
      if (event.key === 'Escape') {
        // Close only the panel; global Esc must not also close the reader.
        event.preventDefault()
        event.stopPropagation()
        close()
      } else if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
        const items = Array.from(
          panelEl?.querySelectorAll<HTMLButtonElement>('.notif-item') ?? []
        )
        if (items.length === 0) return
        event.preventDefault()
        const idx = items.indexOf(document.activeElement as HTMLButtonElement)
        const delta = event.key === 'ArrowDown' ? 1 : -1
        const next = items[(idx + delta + items.length) % items.length]
        next?.focus()
      }
    }
    window.addEventListener('mousedown', onDown)
    window.addEventListener('keydown', onKey, true)
    return () => {
      window.removeEventListener('mousedown', onDown)
      window.removeEventListener('keydown', onKey, true)
    }
  })
</script>

<div class="notif-wrap">
  <button
    type="button"
    class="icon-btn notif-bell"
    bind:this={bellEl}
    onclick={toggle}
    aria-label={unread > 0 ? t('通知中心，{n} 則未讀', { n: unread }) : t('通知中心')}
    aria-haspopup="dialog"
    aria-expanded={open}
    title={t('通知中心')}
  >
    <Bell size={18} strokeWidth={2} />
    {#if unread > 0}
      <span class="notif-badge" aria-hidden="true">{unread > 99 ? '99+' : unread}</span>
    {/if}
  </button>

  {#if open}
    <div
      class="notif-panel"
      role="dialog"
      aria-label={t('通知中心')}
      data-shortcut-shield
      tabindex="-1"
      bind:this={panelEl}
      use:popover={{ anchor: bellEl, align: 'end', zIndex: 90 }}
    >
      <div class="notif-head">
        <span class="notif-title">{t('通知')}</span>
        {#if unread > 0}
          <span class="notif-unread-count">{t('{n} 則未讀', { n: unread })}</span>
        {/if}
        <span class="notif-head-spacer"></span>
        <button
          type="button"
          class="notif-head-btn"
          onclick={() => markAllNotificationsRead()}
          disabled={unread === 0}
          title={t('全部標記為已讀')}
        >
          <CheckCheck size={14} /> {t('全部已讀')}
        </button>
        <button
          type="button"
          class="notif-head-btn"
          onclick={() => clearNotifications()}
          disabled={notificationItems.length === 0}
          title={t('清除全部通知')}
          aria-label={t('清除全部通知')}
        >
          <Trash2 size={14} />
        </button>
      </div>

      {#if notificationItems.length === 0}
        <div class="notif-empty">
          <CircleAlert size={22} strokeWidth={1.6} />
          <p>{t('目前沒有通知')}</p>
          <span>{t('新信、同步錯誤、寄送失敗與行事曆邀請會出現在這裡')}</span>
        </div>
      {:else}
        <div class="notif-list scroll-area">
          {#each notificationItems as notification (notification.id)}
            {@const Icon = KIND_ICON[notification.kind]}
            <button
              type="button"
              class="notif-item"
              class:unread={!notification.read}
              onclick={() => pick(notification)}
            >
              <span class="notif-icon kind-{notification.kind}" aria-hidden="true">
                <Icon size={15} strokeWidth={2.1} />
              </span>
              <span class="notif-body">
                <span class="notif-item-title">{notification.title}</span>
                {#if notification.detail}
                  <span class="notif-detail">{notification.detail}</span>
                {/if}
                <span class="notif-time">{relativeTime(notification.createdAt)}</span>
              </span>
              {#if !notification.read}
                <span class="notif-dot" aria-label={t('未讀')}></span>
              {/if}
            </button>
          {/each}
        </div>
      {/if}
    </div>
  {/if}
</div>

<style>
  .notif-wrap {
    position: relative;
    flex: none;
  }

  .notif-bell {
    position: relative;
    width: 38px;
    height: 38px;
    border-radius: 11px;
  }

  .notif-badge {
    position: absolute;
    top: 2px;
    right: 2px;
    min-width: 17px;
    height: 17px;
    padding: 0 4px;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    border-radius: 999px;
    font-size: 10px;
    font-weight: 800;
    line-height: 1;
    color: #fffaf3;
    background: var(--ember-solid);
    box-shadow: 0 0 0 2px var(--surface);
  }

  .notif-panel {
    width: min(380px, calc(100vw - 16px));
    max-height: min(560px, calc(100vh - 90px));
    display: flex;
    flex-direction: column;
    border-radius: 16px;
    background: var(--menu-bg);
    border: 1px solid var(--line-strong);
    box-shadow: var(--shadow-lg);
    overflow: hidden;
    animation: pop-in 0.18s var(--ease-out);
    outline: none;
  }

  .notif-head {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 12px 14px 10px;
    border-bottom: 1px solid var(--line);
    flex: none;
  }

  .notif-title {
    font-size: 14px;
    font-weight: 800;
    color: var(--ink);
  }

  .notif-unread-count {
    font-size: 11.5px;
    font-weight: 700;
    color: var(--ember-deep);
    background: var(--ember-soft);
    padding: 2px 8px;
    border-radius: 999px;
  }

  .notif-head-spacer {
    flex: 1;
  }

  .notif-head-btn {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    height: 28px;
    padding: 0 9px;
    border-radius: 8px;
    font-size: 12px;
    font-weight: 700;
    color: var(--ink-3);
    transition:
      background-color 0.14s var(--ease),
      color 0.14s var(--ease);
  }

  .notif-head-btn:hover:not(:disabled) {
    background: rgba(var(--ink-rgb), 0.07);
    color: var(--ink);
  }

  .notif-head-btn:disabled {
    opacity: 0.4;
    cursor: not-allowed;
  }

  .notif-empty {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 4px;
    padding: 34px 24px 38px;
    text-align: center;
    color: var(--faint);
  }

  .notif-empty p {
    margin: 6px 0 0;
    font-size: 13.5px;
    font-weight: 750;
    color: var(--ink-3);
  }

  .notif-empty span {
    font-size: 12px;
    line-height: 1.55;
  }

  .notif-list {
    flex: 1 1 auto;
    min-height: 0;
    overflow-y: auto;
    padding: 6px;
  }

  .notif-item {
    display: flex;
    align-items: flex-start;
    gap: 10px;
    width: 100%;
    padding: 10px;
    border-radius: 12px;
    text-align: left;
    transition: background-color 0.14s var(--ease);
  }

  .notif-item:hover,
  .notif-item:focus-visible {
    background: rgba(var(--ink-rgb), 0.055);
    outline: none;
  }

  .notif-item.unread {
    background: rgba(var(--forest-rgb), 0.07);
  }

  .notif-item.unread:hover,
  .notif-item.unread:focus-visible {
    background: rgba(var(--forest-rgb), 0.12);
  }

  .notif-icon {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 30px;
    height: 30px;
    flex: none;
    border-radius: 9px;
    color: var(--forest);
    background: var(--forest-soft);
  }

  .notif-icon.kind-calendar {
    color: var(--violet);
    background: color-mix(in srgb, var(--violet) 16%, transparent);
  }

  .notif-icon.kind-sync-error,
  .notif-icon.kind-send-failed {
    color: var(--danger);
    background: var(--danger-bg);
  }

  .notif-icon.kind-system {
    color: var(--warn-text);
    background: var(--warn-bg);
  }

  .notif-body {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 1px;
  }

  .notif-item-title {
    font-size: 13px;
    font-weight: 700;
    color: var(--ink);
    line-height: 1.4;
    overflow-wrap: anywhere;
  }

  .notif-item:not(.unread) .notif-item-title {
    font-weight: 600;
    color: var(--ink-2);
  }

  .notif-detail {
    font-size: 12px;
    color: var(--muted);
    line-height: 1.45;
    overflow-wrap: anywhere;
    display: -webkit-box;
    -webkit-line-clamp: 2;
    line-clamp: 2;
    -webkit-box-orient: vertical;
    overflow: hidden;
  }

  .notif-time {
    font-size: 11px;
    color: var(--faint);
    margin-top: 2px;
  }

  .notif-dot {
    flex: none;
    width: 8px;
    height: 8px;
    margin-top: 6px;
    border-radius: 50%;
    background: var(--ember);
  }
</style>
