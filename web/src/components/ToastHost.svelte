<script lang="ts">
  import { Check, CircleAlert, Info, X } from '@lucide/svelte'
  import { dismissToast, toastItems } from '@/lib/toast.svelte'
  import { t } from '@/lib/i18n.svelte'
</script>

<div class="toast-host" aria-live="polite" aria-atomic="false">
  {#each toastItems as toast (toast.id)}
    <div class="toast {toast.tone}" role={toast.tone === 'error' ? 'alert' : 'status'}>
      <span class="toast-icon" aria-hidden="true">
        {#if toast.tone === 'success'}
          <Check size={14} strokeWidth={2.6} />
        {:else if toast.tone === 'error'}
          <CircleAlert size={15} strokeWidth={2.1} />
        {:else}
          <Info size={15} strokeWidth={2.1} />
        {/if}
      </span>
      <div class="toast-body">
        <strong>{toast.message}</strong>
        {#if toast.detail}
          <span>{toast.detail}</span>
        {/if}
      </div>
      {#if toast.action}
        <button
          type="button"
          class="toast-action"
          onclick={() => {
            const run = toast.action?.run
            dismissToast(toast.id)
            void run?.()
          }}
        >
          {toast.action.label}
        </button>
      {/if}
      <button type="button" class="toast-close" onclick={() => dismissToast(toast.id)} aria-label={t('關閉通知')}>
        <X size={13} strokeWidth={2.4} />
      </button>
    </div>
  {/each}
</div>

<style>
  .toast-host {
    position: fixed;
    left: 22px;
    bottom: 22px;
    z-index: 220;
    display: flex;
    flex-direction: column;
    gap: 8px;
    width: min(380px, calc(100vw - 28px));
    pointer-events: none;
  }

  .toast {
    pointer-events: auto;
    display: flex;
    align-items: flex-start;
    gap: 9px;
    padding: 10px 9px 10px 11px;
    border-radius: 14px;
    color: #f6f0e4;
    background: linear-gradient(150deg, #1a3328 0%, #0f2119 100%);
    border: 1px solid rgba(255, 255, 255, 0.1);
    box-shadow:
      0 26px 50px -24px rgba(5, 16, 11, 0.8),
      inset 0 1px 0 rgba(255, 255, 255, 0.08);
    animation: toast-in 0.28s var(--ease-out);
  }

  @keyframes toast-in {
    from {
      opacity: 0;
      transform: translateY(12px) scale(0.97);
    }
    to {
      opacity: 1;
      transform: translateY(0) scale(1);
    }
  }

  .toast-icon {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 24px;
    height: 24px;
    flex: none;
    margin-top: 1px;
    border-radius: 8px;
    color: #b9e6d2;
    background: rgba(94, 185, 150, 0.18);
  }

  .toast.error .toast-icon {
    color: #ffd0c4;
    background: rgba(var(--ember-rgb), 0.24);
  }

  .toast.info .toast-icon {
    color: #ffe2b0;
    background: rgba(var(--gold-rgb), 0.22);
  }

  .toast-body {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 1px;
    line-height: 1.4;
  }

  .toast-body strong {
    font-size: 12.5px;
    font-weight: 750;
    letter-spacing: 0.005em;
  }

  .toast-body span {
    font-size: 11px;
    font-weight: 500;
    color: rgba(246, 240, 228, 0.62);
    overflow-wrap: anywhere;
  }

  .toast-action {
    flex: none;
    align-self: center;
    padding: 5px 10px;
    border-radius: 8px;
    font-size: 12px;
    font-weight: 800;
    color: #ffe2b0;
    background: rgba(255, 226, 176, 0.14);
    border: 1px solid rgba(255, 226, 176, 0.35);
    transition: background-color 0.14s var(--ease);
  }

  .toast-action:hover {
    background: rgba(255, 226, 176, 0.28);
    color: #fff;
  }

  .toast-close {
    flex: none;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 24px;
    height: 24px;
    border-radius: 8px;
    color: rgba(246, 240, 228, 0.55);
    transition:
      background-color 0.14s var(--ease),
      color 0.14s var(--ease);
  }

  .toast-close:hover {
    color: #fff;
    background: rgba(255, 255, 255, 0.12);
  }

  :global([data-scheme='dark']) .toast {
    border-color: rgba(255, 255, 255, 0.2);
  }

  @media (max-width: 720px) {
    .toast-host {
      left: 50%;
      bottom: 14px;
      transform: translateX(-50%);
      width: min(390px, calc(100vw - 20px));
    }
  }
</style>
