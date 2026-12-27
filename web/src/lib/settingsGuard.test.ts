import { describe, expect, it } from 'vitest'
import { failedProtocols, saveWarning, type TestGuardState } from './settingsGuard'

const ok = { ok: true, message: '連線成功' }
const bad = { ok: false, message: '連線被拒' }
const skipped = { ok: false, skipped: true, message: '未設定' }

function state(partial: Partial<TestGuardState>): TestGuardState {
  return { result: null, testError: '', stale: false, acknowledged: false, ...partial }
}

describe('failedProtocols', () => {
  it('lists failed protocols, ignoring skipped ones', () => {
    expect(failedProtocols({ imap: bad, smtp: skipped })).toEqual([
      { label: 'IMAP 收信', message: '連線被拒' }
    ])
    expect(failedProtocols({ imap: ok, smtp: ok })).toEqual([])
    expect(failedProtocols(null)).toEqual([])
  })
})

describe('saveWarning', () => {
  it('is silent with no test or a passing test', () => {
    expect(saveWarning(state({}))).toBeNull()
    expect(saveWarning(state({ result: { imap: ok, smtp: skipped } }))).toBeNull()
  })

  it('warns after a failed test, naming the protocol', () => {
    const warning = saveWarning(state({ result: { imap: bad, smtp: ok } }))
    expect(warning).toContain('IMAP 收信')
    expect(warning).toContain('連線被拒')
    expect(warning).toContain('仍要儲存')
  })

  it('warns when the test itself threw', () => {
    expect(saveWarning(state({ testError: '無法連線到後端' }))).toContain('無法連線到後端')
  })

  it('asks to retest when fields changed after the failure', () => {
    const warning = saveWarning(state({ result: { imap: bad, smtp: ok }, stale: true }))
    expect(warning).toContain('重新測試')
  })

  it('does not re-warn after the user confirmed this failure', () => {
    expect(
      saveWarning(state({ result: { imap: bad, smtp: ok }, acknowledged: true }))
    ).toBeNull()
  })
})
