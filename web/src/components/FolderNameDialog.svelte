<script lang="ts">
  import { onMount, untrack } from 'svelte'
  import { validateFolderName } from '@/lib/folderOps'
  import { isImeComposing } from '@/lib/ime'
  import { modalTrap } from '@/lib/modal'
  import { t, translateServerError } from '@/lib/i18n.svelte'

  interface Props {
    title: string
    /** Caller-localized context line, e.g. where the folder will be created. */
    subtitle: string
    initialName?: string
    delimiter: string
    submitLabel: string
    /** Extra validation (duplicate check); returns error or null. */
    validate?: (name: string) => string | null
    onSubmit: (name: string) => Promise<boolean>
    onClose: () => void
  }

  let {
    title,
    subtitle,
    initialName = '',
    delimiter,
    submitLabel,
    validate,
    onSubmit,
    onClose
  }: Props = $props()

  let name = $state(untrack(() => initialName))
  let busy = $state(false)
  let serverError = $state('')
  let inputEl: HTMLInputElement | undefined = $state()

  const localError = $derived(
    name.trim() === '' && initialName === ''
      ? null
      : (validateFolderName(name, delimiter) ?? validate?.(name.trim()) ?? null)
  )
  const canSubmit = $derived(!busy && name.trim().length > 0 && !localError)

  onMount(() => {
    requestAnimationFrame(() => {
      inputEl?.focus()
      inputEl?.select()
    })
  })

  $effect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (event.key === 'Escape' && !isImeComposing(event)) {
        event.preventDefault()
        event.stopPropagation()
        if (!busy) onClose()
      }
    }
    window.addEventListener('keydown', onKey, true)
    return () => window.removeEventListener('keydown', onKey, true)
  })

  async function submit() {
    if (!canSubmit) return
    busy = true
    serverError = ''
    try {
      const ok = await onSubmit(name.trim())
      if (ok) onClose()
    } catch (err) {
      serverError = translateServerError((err as Error).message)
    } finally {
      busy = false
    }
  }
</script>

<div class="fnd-backdrop" role="presentation" onclick={() => !busy && onClose()}>
  <div
    class="fnd-dialog scroll-area"
    role="dialog"
    aria-modal="true"
    tabindex="-1"
    aria-label={title}
    use:modalTrap={{ initialFocus: '.fnd-input' }}
    onclick={(e) => e.stopPropagation()}
    onkeydown={(e) => e.stopPropagation()}
  >
    <h2>{title}</h2>
    <p class="fnd-subtitle">{subtitle}</p>
    <input
      bind:this={inputEl}
      bind:value={name}
      class="fnd-input"
      type="text"
      placeholder={t('資料夾名稱')}
      aria-label={t('資料夾名稱')}
      maxlength="100"
      onkeydown={(e) => {
        // Enter confirming an IME composition is typing, not submit.
        if (e.key === 'Enter' && !isImeComposing(e)) {
          e.preventDefault()
          void submit()
        }
      }}
    />
    {#if localError}
      <p class="fnd-error">{translateServerError(localError)}</p>
    {:else if serverError}
      <p class="fnd-error">{serverError}</p>
    {/if}
    <div class="fnd-actions">
      <button type="button" class="fnd-btn" disabled={busy} onclick={onClose}>{t('取消')}</button>
      <button
        type="button"
        class="fnd-btn primary"
        disabled={!canSubmit}
        onclick={() => void submit()}
      >
        {busy ? t('處理中…') : submitLabel}
      </button>
    </div>
  </div>
</div>

<style>
  .fnd-backdrop {
    position: fixed;
    inset: 0;
    z-index: 95;
    display: flex;
    align-items: center;
    justify-content: center;
    padding: 20px;
    background: rgba(10, 22, 16, 0.44);
    backdrop-filter: blur(3px);
  }

  .fnd-dialog {
    width: 360px;
    max-width: 100%;
    max-height: calc(100dvh - 40px);
    overflow-y: auto;
    padding: 20px;
    border-radius: 18px;
    background: var(--surface, #fcfaf6);
    box-shadow: 0 32px 64px -20px rgba(5, 16, 11, 0.5);
    animation: pop-in 0.16s var(--ease-out);
  }

  .fnd-dialog h2 {
    margin: 0;
    font-size: 16px;
    font-weight: 800;
    color: var(--ink, #14211a);
  }

  .fnd-subtitle {
    margin: 6px 0 14px;
    font-size: 12.5px;
    line-height: 1.6;
    color: var(--muted, #6f7c73);
    word-break: break-all;
  }

  .fnd-input {
    width: 100%;
    height: 38px;
    padding: 0 12px;
    border-radius: 10px;
    border: 1px solid rgba(var(--ink-rgb), 0.16);
    background: var(--input-bg);
    font-size: 14px;
    color: var(--ink);
    outline: none;
  }

  .fnd-input:focus {
    border-color: rgba(var(--ember-rgb), 0.65);
    box-shadow: 0 0 0 3px rgba(var(--ember-rgb), 0.18);
  }

  .fnd-error {
    margin: 9px 0 0;
    font-size: 12px;
    line-height: 1.55;
    color: var(--danger);
  }

  .fnd-actions {
    display: flex;
    justify-content: flex-end;
    gap: 8px;
    margin-top: 18px;
  }

  .fnd-btn {
    height: 34px;
    padding: 0 16px;
    border-radius: 10px;
    font-size: 13px;
    font-weight: 700;
    color: var(--ink-2, #35453c);
    background: rgba(var(--ink-rgb), 0.07);
  }

  .fnd-btn:hover:not(:disabled) {
    background: rgba(var(--ink-rgb), 0.12);
  }

  .fnd-btn.primary {
    color: #fffaf3;
    background: var(--ember, #f26b3a);
  }

  .fnd-btn:disabled {
    opacity: 0.5;
    cursor: not-allowed;
  }
</style>
