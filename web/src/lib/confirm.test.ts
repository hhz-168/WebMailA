import { describe, expect, it } from 'vitest'
import { confirmDialog, confirmState, settleConfirm } from './confirm.svelte'

describe('confirmDialog queue', () => {
  it('resolves true/false from settleConfirm and clears current', async () => {
    const p = confirmDialog('確定嗎？')
    expect(confirmState.current?.message).toBe('確定嗎？')
    expect(confirmState.current?.confirmLabel).toBe('確定')
    expect(confirmState.current?.danger).toBe(false)
    settleConfirm(true)
    await expect(p).resolves.toBe(true)
    expect(confirmState.current).toBeNull()

    const q = confirmDialog({ message: '刪掉？', danger: true, confirmLabel: '刪除' })
    expect(confirmState.current?.danger).toBe(true)
    expect(confirmState.current?.confirmLabel).toBe('刪除')
    settleConfirm(false)
    await expect(q).resolves.toBe(false)
  })

  it('queues a second request instead of replacing the first', async () => {
    const first = confirmDialog('第一個')
    const second = confirmDialog('第二個')
    expect(confirmState.current?.message).toBe('第一個')
    settleConfirm(true)
    await expect(first).resolves.toBe(true)
    expect(confirmState.current?.message).toBe('第二個')
    settleConfirm(false)
    await expect(second).resolves.toBe(false)
    expect(confirmState.current).toBeNull()
  })

  it('settleConfirm with nothing open is a no-op', () => {
    expect(() => settleConfirm(true)).not.toThrow()
    expect(confirmState.current).toBeNull()
  })
})
