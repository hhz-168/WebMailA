<script lang="ts">
  import { TriangleAlert } from '@lucide/svelte'
  import { confirmState, settleConfirm } from '@/lib/confirm.svelte'
  import { modalTrap } from '@/lib/modal'
  import { isImeComposing } from '@/lib/ime'

  // Capture-phase so Esc settles this dialog before the dialog/drawer
  // underneath (settings, compose) sees it and closes itself. IME
  // composition Esc/Enter is typing, never a choice.
  $effect(() => {
    if (!confirmState.current) return
    const onKey = (event: KeyboardEvent) => {
      if (isImeComposing(event)) {
        if (event.key === 'Escape' || event.key === 'Enter') {
          event.preventDefault()
          event.stopPropagation()
        }
        return
      }
      if (event.key === 'Escape') {
        event.preventDefault()
        event.stopPropagation()
        settleConfirm(false)
      }
    }
    window.addEventListener('keydown', onKey, true)
    return () => window.removeEventListener('keydown', onKey, true)
  })
</script>

{#if confirmState.current}
  {@const req = confirmState.current}
  <div
    class="confirm-backdrop"
    role="presentation"
    data-shortcut-shield
    onclick={(e) => {
      if (e.target === e.currentTarget) settleConfirm(false)
    }}
  >
    <div
      class="confirm-dialog scroll-area"
      role="alertdialog"
      aria-modal="true"
      aria-label={req.title}
      aria-describedby="confirm-message"
      use:modalTrap={{ initialFocus: req.danger ? '.confirm-cancel' : '.confirm-ok' }}
    >
      <div class="confirm-head">
        {#if req.danger}
          <span class="confirm-icon danger"><TriangleAlert size={17} strokeWidth={2.2} /></span>
        {/if}
        <h2>{req.title}</h2>
      </div>
      <p id="confirm-message" class="confirm-message">{req.message}</p>
      <div class="confirm-actions">
        <button type="button" class="confirm-btn confirm-cancel" onclick={() => settleConfirm(false)}>
          {req.cancelLabel}
        </button>
        <button
          type="button"
          class="confirm-btn confirm-ok"
          class:danger={req.danger}
          onclick={() => settleConfirm(true)}
        >
          {req.confirmLabel}
        </button>
      </div>
    </div>
  </div>
{/if}

<style>
  .confirm-backdrop {
    position: fixed;
    inset: 0;
    /* Above settings/compose (95) and their scrims: a confirm asked
       from inside another dialog must be the topmost layer. */
    z-index: 120;
    display: flex;
    align-items: center;
    justify-content: center;
    padding: 20px;
    background: rgba(10, 22, 16, 0.44);
    backdrop-filter: blur(3px);
  }

  .confirm-dialog {
    width: 400px;
    max-width: 100%;
    max-height: calc(100dvh - 40px);
    overflow-y: auto;
    padding: 20px;
    border-radius: 18px;
    background: var(--surface, #fcfaf6);
    box-shadow: 0 32px 64px -20px rgba(5, 16, 11, 0.5);
    animation: pop-in 0.16s var(--ease-out);
  }

  .confirm-head {
    display: flex;
    align-items: center;
    gap: 10px;
  }

  .confirm-icon {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 32px;
    height: 32px;
    flex: none;
    border-radius: 10px;
    color: var(--danger);
    background: rgba(180, 55, 42, 0.12);
  }

  .confirm-dialog h2 {
    margin: 0;
    font-size: 16px;
    font-weight: 800;
    color: var(--ink, #14211a);
  }

  .confirm-message {
    margin: 10px 0 0;
    font-size: 13px;
    line-height: 1.7;
    color: var(--ink-2, #35453c);
    white-space: pre-line;
    word-break: break-word;
  }

  .confirm-actions {
    display: flex;
    justify-content: flex-end;
    gap: 8px;
    margin-top: 20px;
  }

  .confirm-btn {
    height: 36px;
    padding: 0 18px;
    border-radius: 10px;
    font-size: 13px;
    font-weight: 700;
    color: var(--ink-2, #35453c);
    background: rgba(var(--ink-rgb), 0.07);
    transition: background-color 0.14s var(--ease), filter 0.14s var(--ease);
  }

  .confirm-btn:hover {
    background: rgba(var(--ink-rgb), 0.12);
  }

  .confirm-btn.confirm-ok {
    color: #fffaf3;
    background: var(--ember, #f26b3a);
  }

  .confirm-btn.confirm-ok:hover {
    filter: brightness(1.05);
  }

  .confirm-btn.confirm-ok.danger {
    background: #b3372a;
  }

  .confirm-btn:focus-visible {
    outline: 2px solid rgba(var(--ember-rgb), 0.7);
    outline-offset: 2px;
  }
</style>
