import { describe, expect, it } from 'vitest'
import { createSeqGate } from './seqGate'

describe('createSeqGate', () => {
  it('a newer token invalidates older ones', () => {
    const gate = createSeqGate()
    const first = gate.next()
    expect(gate.isCurrent(first)).toBe(true)
    const second = gate.next()
    expect(gate.isCurrent(first)).toBe(false)
    expect(gate.isCurrent(second)).toBe(true)
    expect(gate.current()).toBe(second)
  })

  it('list reloads do not invalidate a pending bootstrap refresh', () => {
    // Regression: rename/move of the viewed folder switches activeFolder,
    // starting a list reload while refreshAll's bootstrap fetch is in
    // flight. With separate gates the bootstrap result still applies, so
    // the sidebar updates without a page reload.
    const listGate = createSeqGate()
    const bootGate = createSeqGate()
    const bootToken = bootGate.next()
    listGate.next() // folder-switch list reload
    listGate.next()
    expect(bootGate.isCurrent(bootToken)).toBe(true)
  })
})
