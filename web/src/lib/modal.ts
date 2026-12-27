import { isImeComposing } from './ime'

/**
 * Shared modal behaviour for every dialog in the app: initial focus,
 * Tab / Shift+Tab trapped inside the dialog, and focus restored to the
 * element that opened it when the dialog closes.
 *
 * Usage: `<section role="dialog" aria-modal="true" use:modalTrap>`
 * or `use:modalTrap={{ initialFocus: 'input' }}` to pick the first
 * field instead of the first focusable element.
 *
 * Nested dialogs (attachment viewer inside compose, OnlyOffice inside
 * compose) form a stack: only the topmost trap answers Tab, so the
 * outer dialog never steals focus back from the inner one.
 *
 * Escape is deliberately NOT handled here: each dialog owns its close
 * semantics (dirty checks, IME composition guards, busy states), and
 * those handlers already check `isImeComposing`. Tab during an IME
 * composition is typing, not navigation, so the trap ignores it too.
 */

export interface ModalTrapOptions {
  /** CSS selector (inside the dialog) for the element to focus first. */
  initialFocus?: string
}

const FOCUSABLE_SELECTOR = [
  'a[href]',
  'button:not([disabled])',
  'input:not([disabled]):not([type="hidden"])',
  'select:not([disabled])',
  'textarea:not([disabled])',
  '[contenteditable="true"]',
  '[tabindex]:not([tabindex="-1"])'
].join(', ')

function isVisible(el: HTMLElement): boolean {
  if (el.hidden) return false
  const style = typeof getComputedStyle === 'function' ? getComputedStyle(el) : null
  if (style && (style.display === 'none' || style.visibility === 'hidden')) return false
  return el.getClientRects().length > 0
}

export function focusableElements(root: HTMLElement): HTMLElement[] {
  return [...root.querySelectorAll<HTMLElement>(FOCUSABLE_SELECTOR)].filter(
    (el) =>
      el.tabIndex >= 0 &&
      !el.hasAttribute('disabled') &&
      el.getAttribute('aria-disabled') !== 'true' &&
      isVisible(el)
  )
}

/**
 * Pure wrap-around decision for the trap, exported for unit tests:
 * given the focusable count, the index of the currently focused
 * element (-1 when focus is outside the list) and the Tab direction,
 * return the index to focus, or null to let the browser move focus
 * naturally (focus is inside and not at an edge).
 */
export function trapTargetIndex(
  count: number,
  currentIndex: number,
  shiftKey: boolean
): number | null {
  if (count === 0) return null
  if (currentIndex === -1) return shiftKey ? count - 1 : 0
  if (shiftKey && currentIndex === 0) return count - 1
  if (!shiftKey && currentIndex === count - 1) return 0
  return null
}

interface TrapEntry {
  node: HTMLElement
}

const trapStack: TrapEntry[] = []

export function modalTrap(node: HTMLElement, options: ModalTrapOptions = {}) {
  const entry: TrapEntry = { node }
  trapStack.push(entry)
  const previouslyFocused =
    typeof document !== 'undefined' && document.activeElement instanceof HTMLElement
      ? document.activeElement
      : null
  let userMovedFocus = false
  let initialTimer: ReturnType<typeof setTimeout> | undefined
  let observer: MutationObserver | undefined

  const stopInitialHunt = () => {
    if (initialTimer) clearTimeout(initialTimer)
    initialTimer = undefined
    observer?.disconnect()
    observer = undefined
  }

  function tryInitialFocus(): boolean {
    // A field that already grabbed focus (recipient autofocus, the
    // compose editor, the folder-name input) wins: never steal it.
    const active = document.activeElement
    if (active instanceof HTMLElement && active !== node && node.contains(active)) return true
    if (userMovedFocus) return true
    const preferred = options.initialFocus
      ? node.querySelector<HTMLElement>(options.initialFocus)
      : null
    const preferredReady =
      preferred && isVisible(preferred) && !preferred.hasAttribute('disabled')
        ? preferred
        : null
    // An explicit initial target that has not rendered yet (settings
    // fields load async) must not fall back to the close button: park
    // on the dialog and keep hunting until it appears.
    if (options.initialFocus && !preferredReady) {
      if (!node.hasAttribute('tabindex')) node.setAttribute('tabindex', '-1')
      if (document.activeElement !== node) node.focus()
      return false
    }
    const target =
      preferredReady ??
      node.querySelector<HTMLElement>('[data-autofocus]') ??
      focusableElements(node)[0] ??
      null
    if (target) {
      target.focus()
      return document.activeElement === target
    }
    // Nothing focusable yet (e.g. settings still loading): park focus
    // on the dialog itself so Tab cannot escape into the page behind,
    // and keep watching for the first field to appear.
    if (!node.hasAttribute('tabindex')) node.setAttribute('tabindex', '-1')
    if (document.activeElement !== node) node.focus()
    return false
  }

  // rAF: the dialog may mount with visibility/animation states that
  // make a synchronous focus() a no-op (same failure as ContextMenu).
  const raf = requestAnimationFrame(() => {
    if (tryInitialFocus()) return
    if (typeof MutationObserver !== 'undefined') {
      observer = new MutationObserver(() => {
        if (tryInitialFocus()) stopInitialHunt()
      })
      observer.observe(node, { childList: true, subtree: true, attributes: true })
      // Bounded hunt: if no field appears, the dialog itself keeps
      // focus and Tab stays trapped; do not watch forever.
      initialTimer = setTimeout(stopInitialHunt, 4000)
    }
  })

  function onFocusIn(event: FocusEvent) {
    // Focus landing inside by the user's own action ends the hunt for
    // an initial target (but our own initial focus also fires this;
    // that is fine, the hunt is already over by then).
    if (event.target instanceof HTMLElement && event.target !== node && node.contains(event.target)) {
      userMovedFocus = true
      stopInitialHunt()
    }
  }

  function onKeydown(event: KeyboardEvent) {
    if (event.key !== 'Tab') return
    if (isImeComposing(event)) return
    // Only the topmost dialog traps; outer dialogs stay out of the way.
    if (trapStack[trapStack.length - 1] !== entry) return
    const items = focusableElements(node)
    if (items.length === 0) {
      event.preventDefault()
      if (document.activeElement !== node) node.focus()
      return
    }
    const current = items.indexOf(document.activeElement as HTMLElement)
    const target = trapTargetIndex(items.length, current, event.shiftKey)
    if (target !== null) {
      event.preventDefault()
      items[target].focus()
    }
  }

  node.addEventListener('keydown', onKeydown, true)
  node.addEventListener('focusin', onFocusIn)

  return {
    destroy() {
      cancelAnimationFrame(raf)
      stopInitialHunt()
      node.removeEventListener('keydown', onKeydown, true)
      node.removeEventListener('focusin', onFocusIn)
      const idx = trapStack.indexOf(entry)
      if (idx >= 0) trapStack.splice(idx, 1)
      // Restore focus to the opener, unless focus already moved
      // somewhere deliberate outside the closing dialog.
      const active = document.activeElement
      const focusInsideOrLost =
        !active || active === document.body || node.contains(active as Node)
      if (
        focusInsideOrLost &&
        previouslyFocused &&
        previouslyFocused.isConnected &&
        !node.contains(previouslyFocused)
      ) {
        previouslyFocused.focus()
      }
    }
  }
}
