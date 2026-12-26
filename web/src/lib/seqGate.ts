/**
 * Monotonic sequence gate for async refreshes: each `next()` invalidates
 * tokens issued earlier, so a slow stale response cannot overwrite newer
 * state. Independent gates guard independent state — the thread list and
 * the bootstrap payload (sidebar folders/labels/counts) must not share
 * one gate: renaming/moving the folder being viewed switches
 * `activeFolder`, which starts a list reload; if that invalidated the
 * pending bootstrap refresh, the sidebar kept showing the old folder
 * name/position until a full page reload.
 */
export interface SeqGate {
  next(): number
  current(): number
  isCurrent(token: number): boolean
}

export function createSeqGate(): SeqGate {
  let seq = 0
  return {
    next: () => ++seq,
    current: () => seq,
    isCurrent: (token) => token === seq
  }
}
