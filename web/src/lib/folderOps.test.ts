import { describe, expect, it } from 'vitest'
import type { ImapFolderInfo } from './types'
import {
  buildFolderMenuTree,
  flattenFolderMenu,
  folderPathExists,
  folderPathsEqual,
  isInSubtree,
  joinPath,
  leafName,
  parentPath,
  rewritePathPrefix,
  subtreeStats,
  validateFolderName
} from './folderOps'

function folder(
  displayName: string,
  extra: Partial<ImapFolderInfo> = {}
): ImapFolderInfo {
  return {
    name: displayName,
    displayName,
    delimiter: '/',
    specialUse: null,
    localId: displayName === 'INBOX' ? 'inbox' : `imap:${displayName}`,
    selectable: true,
    messages: 0,
    unseen: 0,
    selected: true,
    ...extra
  }
}

describe('folder path math', () => {
  it('leaf / parent / join', () => {
    expect(leafName('專案/曜星/2027', '/')).toBe('2027')
    expect(parentPath('專案/曜星/2027', '/')).toBe('專案/曜星')
    expect(parentPath('專案', '/')).toBeNull()
    expect(joinPath('專案', '曜星', '/')).toBe('專案/曜星')
    expect(joinPath(null, '專案', '/')).toBe('專案')
    expect(leafName('INBOX.Archive.2024', '.')).toBe('2024')
  })

  it('subtree is delimiter-aware', () => {
    expect(isInSubtree('專案/曜星', '專案', '/')).toBe(true)
    expect(isInSubtree('專案2/曜星', '專案', '/')).toBe(false)
    expect(isInSubtree('專案', '專案', '/')).toBe(true)
  })

  it('rewrite prefix', () => {
    expect(rewritePathPrefix('專案/曜星/2027', '專案/曜星', '客戶/曜星', '/')).toBe(
      '客戶/曜星/2027'
    )
    expect(rewritePathPrefix('客戶/報價', '專案', '新專案', '/')).toBeNull()
  })

  it('validates names', () => {
    expect(validateFolderName(' ', '/')).toContain('不能是空的')
    expect(validateFolderName('a/b', '/')).toContain('分隔符')
    expect(validateFolderName('2024.01', '/')).toBeNull()
    expect(validateFolderName('INBOX', '/')).toContain('保留')
    expect(validateFolderName('壞"名字', '/')).toContain('引號')
    expect(validateFolderName('壞\\名字', '/')).toContain('反斜線')
  })
})

describe('folder menu tree', () => {
  const folders = [
    folder('INBOX'),
    folder('Sent Items', { specialUse: 'sent', localId: 'sent' }),
    folder('專案/曜星/2027'),
    folder('客戶/鼎峰/報價'),
    folder('客戶/曜星/報價')
  ]

  it('nests hierarchy with synthetic parents and special order', () => {
    const roots = buildFolderMenuTree(folders)
    expect(roots.map((n) => n.path)).toEqual(['INBOX', 'Sent Items', '客戶', '專案'])
    const client = roots.find((n) => n.path === '客戶')!
    expect(client.info).toBeNull()
    expect(client.children.map((n) => n.name)).toEqual(['鼎峰', '曜星'])
    const rows = flattenFolderMenu(roots, '')
    expect(rows.map((r) => r.node.path)).toContain('專案/曜星/2027')
  })

  it('search keeps matches and ancestors only', () => {
    const roots = buildFolderMenuTree(folders)
    const rows = flattenFolderMenu(roots, '鼎峰')
    expect(rows.map((r) => r.node.path)).toEqual(['客戶', '客戶/鼎峰', '客戶/鼎峰/報價'])
  })

  it('duplicate + subtree stats', () => {
    expect(folderPathExists(folders, '客戶/鼎峰/報價')).toBe(true)
    expect(folderPathExists(folders, '客戶/鼎峰/報價', '客戶/鼎峰/報價')).toBe(false)
    const stats = subtreeStats(
      [folder('專案', { messages: 2 }), folder('專案/曜星', { messages: 3 }), folder('客戶')],
      '專案',
      '/'
    )
    expect(stats).toEqual({ folders: 2, children: 1, messages: 5 })
  })
})

describe('folder case sensitivity (only INBOX folds case)', () => {
  it('paths are exact except the top-level INBOX segment', () => {
    expect(folderPathsEqual('Work', 'work', '/')).toBe(false)
    expect(folderPathsEqual('INBOX', 'inbox', '/')).toBe(true)
    expect(folderPathsEqual('INBOX/Work', 'inbox/Work', '/')).toBe(true)
    expect(folderPathsEqual('INBOX/Work', 'inbox/work', '/')).toBe(false)
    expect(folderPathsEqual('Work/inbox', 'Work/INBOX', '/')).toBe(false)
  })

  it('subtree / rewrite / duplicate checks follow the same rule', () => {
    expect(isInSubtree('Work/2027', 'work', '/')).toBe(false)
    expect(isInSubtree('inbox/2027', 'INBOX', '/')).toBe(true)
    expect(rewritePathPrefix('Work/2027', 'work', 'Job', '/')).toBeNull()
    expect(rewritePathPrefix('inbox/2027', 'INBOX', '封存', '/')).toBe('封存/2027')
    const folders = [folder('Work'), folder('INBOX')]
    expect(folderPathExists(folders, 'work', undefined, '/')).toBe(false)
    expect(folderPathExists(folders, 'inbox', undefined, '/')).toBe(true)
    expect(folderPathExists(folders, 'Work', 'Work', '/')).toBe(false)
  })

  it('settings sync-folder selection keeps Foo and foo distinct', () => {
    // Mirrors SettingsModal syncFolderSelected/toggleSyncFolder matching.
    const selected = ['Foo', 'inbox']
    const checked = (name: string) =>
      selected.some((f) => folderPathsEqual(f, name, '/'))
    expect(checked('Foo')).toBe(true)
    expect(checked('foo')).toBe(false)
    expect(checked('INBOX')).toBe(true)
    const afterUncheckFoo = selected.filter((f) => !folderPathsEqual(f, 'Foo', '/'))
    expect(afterUncheckFoo).toEqual(['inbox'])
  })

  it('menu tree keeps Work and work apart but merges INBOX variants', () => {
    const roots = buildFolderMenuTree([
      folder('Work'),
      folder('work'),
      folder('INBOX'),
      folder('inbox/Archive')
    ])
    expect(roots.map((n) => n.path)).toContain('Work')
    expect(roots.map((n) => n.path)).toContain('work')
    const inboxRoots = roots.filter((n) => n.path.toUpperCase() === 'INBOX')
    expect(inboxRoots).toHaveLength(1)
    expect(inboxRoots[0].children.map((n) => n.name)).toEqual(['Archive'])
  })
})
