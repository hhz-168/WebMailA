<script lang="ts">
  import { X } from '@lucide/svelte'
  import Avatar from './Avatar.svelte'
  import type { Contact } from '@/lib/types'
  import { popover } from '@/lib/popover'
  import { isImeComposing } from '@/lib/ime'
  import { t } from '@/lib/i18n.svelte'

  interface Props {
    recipients?: string[]
    contacts: Contact[]
    label?: string
    placeholder?: string
    autofocus?: boolean
    onsubmit?: () => void
    onchange?: () => void
  }

  let {
    recipients = $bindable([]),
    contacts,
    label,
    placeholder,
    autofocus = false,
    onsubmit,
    onchange
  }: Props = $props()

  // Defaults resolve through t() at render time so a language
  // switch updates them (a destructured default would freeze).
  const displayLabel = $derived(label ?? t('收件人'))
  const displayPlaceholder = $derived(placeholder ?? t('輸入姓名或 Email'))

  let inputValue = $state('')
  let focused = $state(false)
  let activeIndex = $state(-1)
  let error = $state('')
  let inputEl: HTMLInputElement | undefined = $state()
  let boxEl: HTMLDivElement | undefined = $state()
  let blurTimer: ReturnType<typeof setTimeout> | undefined

  $effect(() => {
    if (autofocus && inputEl) {
      inputEl.focus()
    }
  })

  function parseRecipient(raw: string): { name: string; email: string } | null {
    const text = raw.trim().replace(/^["']|["']$/g, '')
    if (!text) return null
    const bracket = /^(.*?)\s*<([^<>\s]+@[^<>\s]+)>$/.exec(text)
    if (bracket) {
      const email = bracket[2].trim()
      if (!/^[^\s@]+@[^\s@]+\.[^\s@]+$/.test(email)) return null
      return { name: bracket[1].trim().replace(/^["']|["']$/g, ''), email }
    }
    if (/^[^\s@]+@[^\s@]+\.[^\s@]+$/.test(text)) return { name: '', email: text }
    return null
  }

  function emailOf(value: string): string {
    return (parseRecipient(value)?.email ?? value).toLowerCase()
  }

  function already(email: string): boolean {
    const key = email.toLowerCase()
    return recipients.some((r) => emailOf(r) === key)
  }

  const suggestions = $derived.by(() => {
    const q = inputValue.trim().toLowerCase()
    if (!q) return [] as Contact[]
    return contacts
      .filter((c) => !already(c.email) && (c.name.toLowerCase().includes(q) || c.email.toLowerCase().includes(q)))
      .slice(0, 6)
  })

  export function flush(): boolean {
    if (!inputValue.trim()) return true
    return commit()
  }

  export function focus() {
    inputEl?.focus()
  }

  export function setError(message: string) {
    error = message
  }

  function commit(raw?: string): boolean {
    const text = (raw ?? inputValue).trim().replace(/^[,;\s]+|[,;\s]+$/g, '')
    if (!text) return true
    // Support pasting / typing several addresses separated by commas, semicolons or newlines.
    if (/[,;\n\r]/.test(text)) return commitMany(text)
    const parsed = parseRecipient(text)
    if (!parsed) {
      error = t('請輸入完整的 Email，或從建議名單中挑選')
      return false
    }
    if (already(parsed.email)) {
      inputValue = ''
      error = ''
      activeIndex = -1
      return true
    }
    const value = parsed.name ? `${parsed.name} <${parsed.email}>` : parsed.email
    recipients = [...recipients, value]
    inputValue = ''
    error = ''
    activeIndex = -1
    onchange?.()
    return true
  }

  function commitMany(raw: string): boolean {
    const parts = raw
      .split(/[,;\n\r]+/)
      .map((part) => part.trim())
      .filter(Boolean)
    if (parts.length === 0) {
      inputValue = ''
      error = ''
      return true
    }
    const seen = new Set(recipients.map(emailOf))
    const additions: string[] = []
    const invalid: string[] = []
    for (const part of parts) {
      const parsed = parseRecipient(part)
      if (!parsed) {
        invalid.push(part)
        continue
      }
      const key = parsed.email.toLowerCase()
      if (seen.has(key)) continue
      seen.add(key)
      additions.push(parsed.name ? `${parsed.name} <${parsed.email}>` : parsed.email)
    }
    if (additions.length > 0) {
      recipients = [...recipients, ...additions]
      onchange?.()
    }
    activeIndex = -1
    if (invalid.length > 0) {
      inputValue = invalid.join(', ')
      error = t('無法辨識收件人：{name}', { name: invalid[0] })
      return false
    }
    inputValue = ''
    error = ''
    return true
  }

  function handlePaste(event: ClipboardEvent) {
    const text = event.clipboardData?.getData('text/plain') ?? ''
    if (!text || !/[,;\n\r]/.test(text)) return
    event.preventDefault()
    commitMany(`${inputValue} ${text}`)
    inputEl?.focus()
  }

  function pick(c: Contact) {
    if (!already(c.email)) {
      recipients = [...recipients, `${c.name} <${c.email}>`]
      onchange?.()
    }
    inputValue = ''
    error = ''
    activeIndex = -1
    focused = true
    inputEl?.focus()
  }

  function remove(index: number) {
    recipients = recipients.filter((_, i) => i !== index)
    onchange?.()
  }

  function onInput() {
    error = ''
    activeIndex = suggestions.length > 0 ? 0 : -1
  }

  function handleKeydown(event: KeyboardEvent) {
    // IME composition owns arrows/Enter/Esc (candidate selection).
    if (isImeComposing(event)) return
    if (event.key === 'ArrowDown') {
      if (suggestions.length === 0) return
      event.preventDefault()
      activeIndex = activeIndex < 0 ? 0 : (activeIndex + 1) % suggestions.length
    } else if (event.key === 'ArrowUp') {
      if (suggestions.length === 0) return
      event.preventDefault()
      activeIndex = activeIndex <= 0 ? suggestions.length - 1 : activeIndex - 1
    } else if (event.key === 'Enter' && !isImeComposing(event)) {
      if (inputValue.trim()) {
        event.preventDefault()
        const parsed = parseRecipient(inputValue)
        if (activeIndex >= 0 && suggestions[activeIndex]) pick(suggestions[activeIndex])
        else if (parsed) commit()
        else if (suggestions.length > 0) pick(suggestions[0])
        else commit()
      } else if (onsubmit) {
        onsubmit()
      }
    } else if (event.key === ',' || event.key === ';') {
      if (inputValue.trim()) {
        event.preventDefault()
        commit()
      }
    } else if (event.key === 'Tab') {
      if (inputValue.trim()) {
        event.preventDefault()
        const parsed = parseRecipient(inputValue)
        if (parsed) commit()
        else if (suggestions.length > 0) pick(suggestions[activeIndex >= 0 ? activeIndex : 0])
      }
    } else if (event.key === 'Backspace' && inputValue === '' && recipients.length > 0) {
      event.preventDefault()
      remove(recipients.length - 1)
    } else if (event.key === 'Escape' && !isImeComposing(event)) {
      // Two-stage Esc: the first press only cancels the suggestion
      // list / leaves this field; it must not bubble to the compose
      // drawer and close it. A second Esc (focus now outside the
      // field) closes the drawer as before.
      event.preventDefault()
      event.stopPropagation()
      focused = false
      activeIndex = -1
      inputEl?.blur()
    }
  }

  function handleFocus() {
    if (blurTimer) {
      clearTimeout(blurTimer)
      blurTimer = undefined
    }
    focused = true
  }

  function handleBlur() {
    // Delay so clicking a suggestion still registers before the dropdown closes.
    if (blurTimer) clearTimeout(blurTimer)
    blurTimer = setTimeout(() => {
      blurTimer = undefined
      focused = false
      activeIndex = -1
      if (inputValue.trim()) {
        const parsed = parseRecipient(inputValue)
        if (parsed) commit()
      }
    }, 130)
  }
</script>

<div class="recipient-field" class:has-error={Boolean(error)}>
  <span class="recipient-label">{displayLabel}</span>
  <div class="recipient-box" bind:this={boxEl} onclick={() => inputEl?.focus()}>
    {#each recipients as value, index (value + index)}
      {@const parsed = parseRecipient(value)}
      <span class="recipient-chip" title={value}>
        {#if parsed?.name}
          <Avatar name={parsed.name} email={parsed.email} size={18} />
          <span class="chip-name">{parsed.name}</span>
          <span class="chip-mail">{parsed.email}</span>
        {:else}
          <span class="chip-mail solo">{parsed?.email ?? value}</span>
        {/if}
        <button
          type="button"
          class="chip-remove"
          onclick={(e) => {
            e.stopPropagation()
            remove(index)
          }}
          aria-label={t('移除 {name}', { name: value })}
          title={t('移除')}
        >
          <X size={11} strokeWidth={2.8} />
        </button>
      </span>
    {/each}
    <input
      bind:this={inputEl}
      bind:value={inputValue}
      oninput={onInput}
      onkeydown={handleKeydown}
      onpaste={handlePaste}
      onfocus={handleFocus}
      onblur={handleBlur}
      type="text"
      class="recipient-input"
      placeholder={recipients.length === 0 ? displayPlaceholder : t('新增收件人…')}
      aria-label={displayLabel}
      autocomplete="off"
      spellcheck="false"
    />
  </div>

  {#if focused && suggestions.length > 0}
    <div class="suggestions" role="listbox" use:popover={{ anchor: boxEl, matchAnchorWidth: true, gap: 5 }}>
      {#each suggestions as contact, i (contact.email)}
        <button
          type="button"
          role="option"
          aria-selected={i === activeIndex}
          class="suggestion"
          class:active={i === activeIndex}
          onmousedown={(e) => {
            e.preventDefault()
            pick(contact)
          }}
          onmouseenter={() => (activeIndex = i)}
        >
          <Avatar name={contact.name} email={contact.email} size={28} />
          <span class="suggestion-text">
            <span class="suggestion-name">{contact.name}</span>
            <span class="suggestion-mail">{contact.email}</span>
          </span>
        </button>
      {/each}
    </div>
  {/if}

  {#if error}
    <div class="recipient-error" role="alert">{error}</div>
  {/if}
</div>

<style>
  .recipient-field {
    position: relative;
    display: flex;
    align-items: flex-start;
    gap: 6px;
    min-width: 0;
  }

  .recipient-label {
    flex: none;
    width: 44px;
    padding-top: 7px;
    font-size: 12px;
    font-weight: 700;
    color: var(--muted);
  }

  .recipient-box {
    flex: 1;
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 5px;
    min-height: 32px;
    min-width: 0;
    padding: 3px 6px;
    border-radius: 10px;
    border: 1px solid transparent;
    background: rgba(var(--ink-rgb), 0.035);
    cursor: text;
    transition:
      border-color 0.16s var(--ease),
      background-color 0.16s var(--ease),
      box-shadow 0.16s var(--ease);
  }

  .recipient-box:focus-within {
    background: var(--card-strong);
    border-color: rgba(var(--forest-rgb), 0.34);
    box-shadow: 0 0 0 3px rgba(var(--forest-rgb), 0.08);
  }

  .has-error .recipient-box {
    border-color: rgba(var(--rose-rgb), 0.5);
  }

  .recipient-chip {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    max-width: 100%;
    height: 24px;
    padding: 0 4px 0 5px;
    border-radius: 8px;
    background: var(--forest-soft);
    color: var(--ink);
    font-size: 11.5px;
    font-weight: 650;
    line-height: 1;
  }

  .chip-name {
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
    max-width: 120px;
  }

  .chip-mail {
    color: var(--ink-3);
    font-weight: 550;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
    max-width: 150px;
  }

  .chip-mail.solo {
    padding-left: 4px;
    color: var(--ink);
    max-width: 220px;
  }

  .chip-remove {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 24px;
    height: 24px;
    flex: none;
    border-radius: 5px;
    color: var(--forest);
    opacity: 0.65;
  }

  .chip-remove:hover {
    opacity: 1;
    background: rgba(var(--forest-rgb), 0.14);
  }

  .recipient-input {
    flex: 1;
    min-width: 110px;
    height: 24px;
    border: none;
    outline: none;
    background: transparent;
    font-size: 12.5px;
    font-weight: 550;
    color: var(--ink);
  }

  .recipient-input::placeholder {
    color: var(--faint);
    font-weight: 500;
  }

  .suggestions {
    /* Portalled to <body> + fixed by the popover action (width matched
       to the recipient box): the compose body scrolls, so an absolute
       dropdown was clipped at its edges. */
    padding: 5px;
    border-radius: 13px;
    background: var(--card-strong);
    border: 1px solid var(--line);
    box-shadow: var(--shadow-md);
    animation: pop-in 0.14s var(--ease-out);
  }

  .suggestion {
    display: flex;
    align-items: center;
    gap: 8px;
    width: 100%;
    padding: 6px 7px;
    border-radius: 9px;
    text-align: left;
    transition: background-color 0.12s var(--ease);
  }

  .suggestion.active,
  .suggestion:hover {
    background: var(--paper);
  }

  .suggestion-text {
    display: flex;
    flex-direction: column;
    line-height: 1.28;
    min-width: 0;
  }

  .suggestion-name {
    font-size: 12.5px;
    font-weight: 750;
    color: var(--ink);
  }

  .suggestion-mail {
    font-size: 11px;
    color: var(--muted);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .recipient-error {
    position: absolute;
    left: 50px;
    top: 100%;
    margin-top: 2px;
    font-size: 10.5px;
    font-weight: 650;
    color: var(--rose);
  }
</style>
