/**
 * Shared floating-popover positioning.
 *
 * Popovers rendered inside scrollable / overflow-hidden panes get clipped by
 * their ancestors (sidebar scroll area, toolbar overflow-x, compose body…),
 * and `position: fixed` alone is not enough when an ancestor has a transform
 * (mobile sidebar) — that re-anchors fixed descendants and overflow clips
 * them again. So every popover is portalled to <body> and positioned with
 * fixed coordinates computed from its anchor, flipping above the anchor when
 * there is not enough room below and clamping inside the viewport.
 */

export interface RectLike {
  left: number
  right: number
  top: number
  bottom: number
  width: number
  height: number
}

export interface PopoverPlacement {
  left: number
  top: number
  maxWidth: number
  maxHeight: number
  placement: 'bottom' | 'top'
}

export interface PopoverOptions {
  /** Gap between anchor and popover. */
  gap?: number
  /** Minimum distance from viewport edges. */
  margin?: number
  /** Align popover's left edge with anchor's left, or right with right. */
  align?: 'start' | 'end'
}

export function computePopoverPosition(
  anchor: RectLike,
  size: { width: number; height: number },
  viewport: { width: number; height: number },
  options: PopoverOptions = {}
): PopoverPlacement {
  const gap = options.gap ?? 7
  const margin = options.margin ?? 8
  const align = options.align ?? 'start'

  const maxWidth = Math.max(0, viewport.width - margin * 2)
  const width = Math.min(size.width, maxWidth)
  let left = align === 'end' ? anchor.right - width : anchor.left
  left = Math.min(Math.max(left, margin), Math.max(margin, viewport.width - margin - width))

  const spaceBelow = viewport.height - margin - (anchor.bottom + gap)
  const spaceAbove = anchor.top - gap - margin
  // Prefer below; flip above only when below cannot fit and above has more room.
  const placement: 'bottom' | 'top' =
    size.height <= spaceBelow || spaceBelow >= spaceAbove ? 'bottom' : 'top'

  if (placement === 'bottom') {
    return {
      left,
      top: anchor.bottom + gap,
      maxWidth,
      maxHeight: Math.max(0, spaceBelow),
      placement
    }
  }
  const maxHeight = Math.max(0, spaceAbove)
  return {
    left,
    top: Math.max(margin, anchor.top - gap - Math.min(size.height, maxHeight)),
    maxWidth,
    maxHeight,
    placement
  }
}

export interface PopoverActionParams extends PopoverOptions {
  /** Element the popover is anchored to (usually the trigger button). */
  anchor: HTMLElement | null | undefined
  /** Match the anchor's width (e.g. recipient suggestions under the field). */
  matchAnchorWidth?: boolean
  zIndex?: number
}

/**
 * Svelte action: `use:popover={{ anchor: triggerEl }}`.
 * Portals the node to <body>, positions it fixed next to the anchor, and
 * keeps it glued on scroll/resize (capture-phase scroll catches inner
 * scroll containers too). Content height changes are tracked with a
 * ResizeObserver so flipping stays correct while typing/filtering.
 */
export function popover(node: HTMLElement, params: PopoverActionParams) {
  let current = params
  const originalParent = node.parentNode
  const placeholder = document.createComment('popover')
  originalParent?.insertBefore(placeholder, node)
  document.body.appendChild(node)

  node.style.position = 'fixed'
  node.style.zIndex = String(current.zIndex ?? 80)
  node.style.visibility = 'hidden'

  let frame = 0
  function place() {
    const anchor = current.anchor
    if (!anchor || !anchor.isConnected) return
    const anchorRect = anchor.getBoundingClientRect()
    if (current.matchAnchorWidth) {
      node.style.width = `${anchorRect.width}px`
    }
    // Measure with max constraints lifted, then apply the computed ones.
    node.style.maxWidth = ''
    node.style.maxHeight = ''
    const rect = node.getBoundingClientRect()
    const pos = computePopoverPosition(
      anchorRect,
      { width: rect.width, height: rect.height },
      { width: window.innerWidth, height: window.innerHeight },
      current
    )
    node.style.left = `${pos.left}px`
    node.style.top = `${pos.top}px`
    node.style.maxWidth = `${pos.maxWidth}px`
    node.style.maxHeight = `${pos.maxHeight}px`
    node.style.overflowY = 'auto'
    node.dataset.placement = pos.placement
    node.style.visibility = ''
  }
  function schedule() {
    cancelAnimationFrame(frame)
    frame = requestAnimationFrame(place)
  }

  schedule()
  window.addEventListener('resize', schedule)
  window.addEventListener('scroll', schedule, true)
  const observer = typeof ResizeObserver !== 'undefined' ? new ResizeObserver(schedule) : null
  observer?.observe(node)

  return {
    update(next: PopoverActionParams) {
      current = next
      node.style.zIndex = String(current.zIndex ?? 80)
      schedule()
    },
    destroy() {
      cancelAnimationFrame(frame)
      window.removeEventListener('resize', schedule)
      window.removeEventListener('scroll', schedule, true)
      observer?.disconnect()
      node.remove()
      placeholder.remove()
    }
  }
}

/**
 * Swallow the click that follows an outside mousedown which closed a
 * menu, so dismissing the menu does not also activate whatever was
 * underneath (selecting a thread, pressing a toolbar button…). The
 * listener intentionally outlives the menu component — closing unmounts
 * it before the click arrives — and removes itself on the click or
 * after a short timeout when no click follows (drag-off, right-click).
 */
export function swallowNextClick(timeoutMs = 400): void {
  if (typeof window === 'undefined') return
  const cleanup = () => {
    window.removeEventListener('click', handler, true)
    clearTimeout(timer)
  }
  const handler = (event: MouseEvent) => {
    cleanup()
    event.preventDefault()
    event.stopPropagation()
    event.stopImmediatePropagation()
  }
  const timer = setTimeout(cleanup, timeoutMs)
  window.addEventListener('click', handler, true)
}
