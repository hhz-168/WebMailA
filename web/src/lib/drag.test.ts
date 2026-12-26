import { describe, expect, it } from 'vitest'
import { getActiveFolderDrag, setActiveFolderDrag } from './drag'

describe('active folder drag source', () => {
  it('tracks the dragged folder so dragover can reject invalid targets', () => {
    expect(getActiveFolderDrag()).toBeNull()
    setActiveFolderDrag('客戶/鼎峰')
    expect(getActiveFolderDrag()).toBe('客戶/鼎峰')
    setActiveFolderDrag(null)
    expect(getActiveFolderDrag()).toBeNull()
  })
})
