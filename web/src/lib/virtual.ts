export interface VirtualWindow {
  /** First rendered index (inclusive). */
  start: number
  /** Last rendered index (exclusive). */
  end: number
  /** Number of virtualized rows (list rows, or grid rows). */
  rowCount: number
  /** Pixels of padding before the first rendered row. */
  topPad: number
  /** Total scrollable height. */
  totalHeight: number
}

export interface WindowInput {
  scrollTop: number
  viewportHeight: number
  itemHeight: number
  itemCount: number
  gap?: number
  overscan?: number
}

function clamp(value: number, min: number, max: number): number {
  return Math.min(max, Math.max(min, value))
}

/**
 * Pure window calculation for fixed-height rows. Keeping this independent makes it
 * straightforward to unit test and lets both the list and grid share the same math.
 */
export function computeVirtualWindow(input: WindowInput): VirtualWindow {
  const { scrollTop, viewportHeight, itemHeight, itemCount } = input
  const gap = Math.max(0, input.gap ?? 0)
  const overscan = Math.max(0, Math.floor(input.overscan ?? 3))
  const stride = Math.max(1, itemHeight + gap)
  const count = Math.max(0, Math.floor(itemCount))

  if (count === 0 || viewportHeight <= 0) {
    return {
      start: 0,
      end: Math.min(count, 0),
      rowCount: count,
      topPad: 0,
      totalHeight: count > 0 ? count * stride - gap : 0
    }
  }

  const safeTop = Math.max(0, scrollTop)
  // Clamp so a stale scroll position after the list shrinks still renders the tail
  // instead of an empty window.
  const firstVisible = Math.min(Math.floor(safeTop / stride), Math.max(0, count - 1))
  const visibleRows = Math.max(1, Math.ceil((viewportHeight + gap) / stride))
  const start = clamp(firstVisible - overscan, 0, count)
  const end = clamp(firstVisible + visibleRows + overscan, 0, count)
  const totalHeight = count * stride - gap

  return {
    start,
    end,
    rowCount: count,
    topPad: start * stride,
    totalHeight: Math.max(0, totalHeight)
  }
}

export interface GridMetrics {
  columns: number
  rows: number
  cardWidth: number
}

export function computeGridMetrics(containerWidth: number, minCardWidth: number, gap: number, paddingX: number): GridMetrics {
  const usable = Math.max(0, containerWidth - paddingX * 2)
  const columns = Math.max(1, Math.floor((usable + gap) / (Math.max(1, minCardWidth) + gap)))
  const cardWidth = Math.max(0, (usable - gap * (columns - 1)) / columns)
  return { columns, rows: 0, cardWidth }
}

export interface GridWindow extends VirtualWindow {
  columns: number
  startIndex: number
  endIndex: number
}

export function computeVirtualGrid(input: {
  scrollTop: number
  viewportHeight: number
  itemCount: number
  columns: number
  rowHeight: number
  gap?: number
  overscan?: number
}): GridWindow {
  const columns = Math.max(1, Math.floor(input.columns))
  const rows = Math.ceil(Math.max(0, input.itemCount) / columns)
  const win = computeVirtualWindow({
    scrollTop: input.scrollTop,
    viewportHeight: input.viewportHeight,
    itemHeight: input.rowHeight,
    itemCount: rows,
    gap: input.gap,
    overscan: input.overscan ?? 1
  })
  return {
    ...win,
    columns,
    startIndex: win.start * columns,
    endIndex: Math.min(input.itemCount, win.end * columns)
  }
}

export function nextIndex(current: number, delta: number, count: number): number {
  if (count <= 0) return -1
  if (current < 0) return delta >= 0 ? 0 : count - 1
  return clamp(current + delta, 0, count - 1)
}
