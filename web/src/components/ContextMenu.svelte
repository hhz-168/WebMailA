<script lang="ts">
  import { onMount, untrack } from 'svelte'
  import { computePopoverPosition, swallowNextClick } from '@/lib/popover'
  import { isImeComposing } from '@/lib/ime'

  export interface ContextMenuItem {
    id: string
    label: string
    danger?: boolean
    disabled?: boolean
    /** Why disabled (shown as tooltip + dimmed suffix). */
    reason?: string
    separatorBefore?: boolean
  }

  interface Props {
    items: ContextMenuItem[]
    /** Viewport coordinates of the right-click. */
    x: number
    y: number
    onPick: (id: string) => void
    onClose: () => void
  }

  let { items, x, y, onPick, onClose }: Props = $props()

  let menuEl: HTMLDivElement | undefined = $state()
  let left = $state(untrack(() => x))
  let top = $state(untrack(() => y))
  let ready = $state(false)
  let focusIndex = $state(-1)

  function positionMenu() {
    if (!menuEl) return
    const rect = menuEl.getBoundingClientRect()
    const pos = computePopoverPosition(
      { left: x, right: x, top: y, bottom: y, width: 0, height: 0 },
      { width: rect.width, height: rect.height },
      { width: window.innerWidth, height: window.innerHeight },
      { gap: 2 }
    )
    left = pos.left
    top = pos.top
  }

  // The element that had focus before the menu opened (usually the
  // mail row); closing the menu hands focus back to it instead of
  // dropping the keyboard user at <body>.
  const previouslyFocused =
    typeof document !== 'undefined' && document.activeElement instanceof HTMLElement
      ? document.activeElement
      : null

  function focusItem(index: number) {
    focusIndex = index
    menuEl?.querySelectorAll<HTMLButtonElement>('.ctx-item')[index]?.focus()
  }

  function focusFirst() {
    const first = items.findIndex((i) => !i.disabled)
    if (first >= 0) focusItem(first)
  }

  onMount(() => {
    positionMenu()
    ready = true
    // rAF: focus() while the menu is still visibility:hidden (the
    // ready flag has not flushed to the DOM yet) is a silent no-op,
    // which left keyboard focus on the row behind the menu and made
    // ArrowDown/Enter act on the list instead of the menu.
    requestAnimationFrame(() => focusFirst())
    return () => {
      const active = document.activeElement
      const focusInsideOrLost =
        !active || active === document.body || menuEl?.contains(active as Node)
      if (focusInsideOrLost && previouslyFocused?.isConnected) {
        previouslyFocused.focus()
      }
    }
  })

  // Reused with new coordinates (right-click elsewhere while open):
  // recompute the position and reset focus instead of staying put.
  let lastPoint = untrack(() => `${x},${y}`)
  $effect(() => {
    const point = `${x},${y}`
    if (point === lastPoint) return
    lastPoint = point
    ready = false
    requestAnimationFrame(() => {
      positionMenu()
      ready = true
      focusFirst()
    })
  })

  $effect(() => {
    const onDown = (event: MouseEvent) => {
      if (!menuEl?.contains(event.target as Node)) {
        // Dismissing must not also click through to what's underneath.
        if (event.button === 0) swallowNextClick()
        onClose()
      }
    }
    const onKey = (event: KeyboardEvent) => {
      if (event.key === 'Escape' && !isImeComposing(event)) {
        // Close only the menu; global Esc must not also close the reader.
        event.preventDefault()
        event.stopPropagation()
        onClose()
      }
    }
    const onScroll = (event: Event) => {
      // Scrolling inside the menu itself must not close it.
      if (menuEl?.contains(event.target as Node)) return
      onClose()
    }
    const onResize = () => onClose()
    window.addEventListener('mousedown', onDown)
    window.addEventListener('keydown', onKey, true)
    window.addEventListener('scroll', onScroll, true)
    window.addEventListener('resize', onResize)
    return () => {
      window.removeEventListener('mousedown', onDown)
      window.removeEventListener('keydown', onKey, true)
      window.removeEventListener('scroll', onScroll, true)
      window.removeEventListener('resize', onResize)
    }
  })

  function moveFocus(delta: number) {
    const enabled = items.map((item, i) => (item.disabled ? -1 : i)).filter((i) => i >= 0)
    if (enabled.length === 0) return
    const pos = enabled.indexOf(focusIndex)
    const next = enabled[(pos + delta + enabled.length) % enabled.length]
    focusItem(next)
  }

  // Enter/Space on a focused button also fires a native click; guard
  // so the explicit key handler + native activation pick only once.
  let picked = false
  function pick(id: string) {
    if (picked) return
    picked = true
    onPick(id)
  }

  function onMenuKeydown(event: KeyboardEvent) {
    if (isImeComposing(event)) return
    if (event.key === 'ArrowDown') {
      event.preventDefault()
      moveFocus(1)
    } else if (event.key === 'ArrowUp') {
      event.preventDefault()
      moveFocus(-1)
    } else if (event.key === 'Home') {
      event.preventDefault()
      focusFirst()
    } else if (event.key === 'End') {
      event.preventDefault()
      const enabled = items.map((item, i) => (item.disabled ? -1 : i)).filter((i) => i >= 0)
      if (enabled.length > 0) focusItem(enabled[enabled.length - 1])
    } else if (event.key === 'Enter' || event.key === ' ') {
      // Buttons activate natively on Enter/Space; handle explicitly so
      // the pick works even if focus tracking and DOM focus diverged,
      // and Space does not scroll the list behind the menu.
      const item = items[focusIndex]
      if (item && !item.disabled) {
        event.preventDefault()
        pick(item.id)
      }
    } else if (event.key === 'Tab') {
      event.preventDefault()
      onClose()
    }
  }
</script>

<div
  class="ctx-menu"
  bind:this={menuEl}
  role="menu"
  style:left="{left}px"
  style:top="{top}px"
  style:visibility={ready ? 'visible' : 'hidden'}
  onkeydown={onMenuKeydown}
  oncontextmenu={(e) => e.preventDefault()}
>
  {#each items as item, i (item.id)}
    {#if item.separatorBefore}<div class="ctx-sep" role="separator"></div>{/if}
    <button
      type="button"
      class="ctx-item"
      class:danger={item.danger}
      class:is-disabled={item.disabled}
      role="menuitem"
      aria-disabled={item.disabled || undefined}
      title={item.disabled ? item.reason : undefined}
      onclick={() => {
        if (!item.disabled) pick(item.id)
      }}
      onmouseenter={() => (focusIndex = i)}
    >
      <span class="ctx-label">{item.label}</span>
      {#if item.disabled && item.reason}<span class="ctx-reason">{item.reason}</span>{/if}
    </button>
  {/each}
</div>

<style>
  .ctx-menu {
    position: fixed;
    z-index: 90;
    min-width: 216px;
    max-width: min(320px, calc(100vw - 16px));
    max-height: calc(100vh - 16px);
    overflow-y: auto;
    padding: 5px;
    border-radius: 13px;
    background: var(--surface, #fffdf8);
    border: 1px solid var(--border, rgba(var(--ink-rgb), 0.12));
    box-shadow: 0 24px 48px -16px rgba(5, 16, 11, 0.35);
    animation: pop-in 0.14s var(--ease-out);
  }

  .ctx-sep {
    height: 1px;
    margin: 5px 8px;
    background: var(--border, rgba(var(--ink-rgb), 0.1));
  }

  .ctx-item {
    display: flex;
    align-items: baseline;
    gap: 8px;
    width: 100%;
    padding: 7px 10px;
    border-radius: 8px;
    font-size: 13px;
    font-weight: 600;
    color: var(--ink, #16281f);
    text-align: left;
  }

  .ctx-item:hover:not(.is-disabled),
  .ctx-item:focus:not(.is-disabled) {
    background: rgba(var(--forest-rgb), 0.09);
    outline: none;
  }

  .ctx-item.danger {
    color: var(--danger);
  }

  .ctx-item.danger:hover:not(.is-disabled) {
    background: rgba(214, 69, 69, 0.1);
  }

  .ctx-item.is-disabled {
    opacity: 0.45;
    cursor: not-allowed;
  }

  .ctx-label {
    flex: none;
  }

  .ctx-reason {
    flex: 1;
    min-width: 0;
    font-size: 11px;
    font-weight: 550;
    color: var(--muted, #7a857c);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
</style>
