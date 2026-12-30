import { describe, expect, it } from 'vitest'
import {
  DEFAULT_POLL_INTERVAL_SECONDS,
  normalizePollIntervalSeconds,
  POLL_INTERVAL_OPTIONS_SECONDS,
  pollIntervalLabelKey
} from './pollInterval'

describe('pollInterval', () => {
  it('offers 30s / 1m / 2m / 5m / 10m with a 2m default', () => {
    expect([...POLL_INTERVAL_OPTIONS_SECONDS]).toEqual([30, 60, 120, 300, 600])
    expect(DEFAULT_POLL_INTERVAL_SECONDS).toBe(120)
  })

  it('keeps valid options and defaults anything else', () => {
    for (const secs of POLL_INTERVAL_OPTIONS_SECONDS) {
      expect(normalizePollIntervalSeconds(secs)).toBe(secs)
      expect(normalizePollIntervalSeconds(String(secs))).toBe(secs)
    }
    // Older backend (field absent), off-list and junk values.
    for (const bad of [undefined, null, 0, 1, 45, 99999, 'abc', NaN]) {
      expect(normalizePollIntervalSeconds(bad)).toBe(120)
    }
  })

  it('labels every option, marking the default', () => {
    expect(pollIntervalLabelKey(30)).toBe('30 秒')
    expect(pollIntervalLabelKey(60)).toBe('1 分鐘')
    expect(pollIntervalLabelKey(120)).toBe('2 分鐘（預設）')
    expect(pollIntervalLabelKey(300)).toBe('5 分鐘')
    expect(pollIntervalLabelKey(600)).toBe('10 分鐘')
    expect(pollIntervalLabelKey(undefined)).toBe('2 分鐘（預設）')
  })
})
