import { describe, expect, it } from 'vitest'
import { ancestorPaths, buildFolderTree, flattenFolderTree } from './folderTree'
import type { FolderInfo } from './types'

function folder(path: string, opts: Partial<FolderInfo> = {}): FolderInfo {
  return {
    id: `imap:${path}`,
    unread: 0,
    total: 0,
    name: path.split(/[/.]/).pop(),
    imapName: path,
    custom: true,
    delimiter: '/',
    selectable: true,
    ...opts
  }
}

describe('buildFolderTree', () => {
  it('nests multiple levels and synthesizes missing parents', () => {
    const tree = buildFolderTree([folder('專案/曜星/2027', { unread: 2 })])
    expect(tree).toHaveLength(1)
    expect(tree[0].name).toBe('專案')
    expect(tree[0].selectable).toBe(false)
    expect(tree[0].folderId).toBeNull()
    const mid = tree[0].children[0]
    expect(mid.name).toBe('曜星')
    expect(mid.selectable).toBe(false)
    const leaf = mid.children[0]
    expect(leaf.name).toBe('2027')
    expect(leaf.selectable).toBe(true)
    expect(leaf.depth).toBe(2)
    expect(tree[0].subtreeUnread).toBe(2)
  })

  it('keeps same-named leaves under different parents distinct', () => {
    const tree = buildFolderTree([
      folder('客戶/鼎峰/報價', { unread: 1 }),
      folder('客戶/曜星/報價', { unread: 3 })
    ])
    const client = tree[0]
    const leaves = client.children.map((c) => c.children[0])
    expect(leaves.map((l) => l.name)).toEqual(['報價', '報價'])
    expect(new Set(leaves.map((l) => l.path)).size).toBe(2)
    expect(client.subtreeUnread).toBe(4)
  })

  it('selectable parent keeps its own counts plus subtree sum', () => {
    const tree = buildFolderTree([
      folder('專案', { unread: 1, total: 5 }),
      folder('專案/曜星', { unread: 2, total: 3 })
    ])
    expect(tree[0].selectable).toBe(true)
    expect(tree[0].unread).toBe(1)
    expect(tree[0].subtreeUnread).toBe(3)
    expect(tree[0].children[0].unread).toBe(2)
  })

  it('noselect parent is an expand-only node', () => {
    const tree = buildFolderTree([
      folder('[Gmail]', { selectable: false }),
      folder('[Gmail]/重要', { unread: 1 })
    ])
    expect(tree[0].selectable).toBe(false)
    expect(tree[0].folderId).toBe('imap:[Gmail]')
    expect(tree[0].children[0].selectable).toBe(true)
  })

  it('supports dot delimiter', () => {
    const tree = buildFolderTree([
      folder('INBOX.Projects.Nova', { delimiter: '.', unread: 1 })
    ])
    expect(tree[0].name).toBe('INBOX')
    expect(tree[0].children[0].name).toBe('Projects')
    expect(tree[0].children[0].children[0].path).toBe('INBOX.Projects.Nova')
  })

  it('single mode badges count messages, thread mode conversations', () => {
    const folders = [
      folder('專案', { unread: 1, total: 2, emailUnread: 3, emailTotal: 7 }),
      folder('專案/曜星', { unread: 1, total: 1, emailUnread: 2, emailTotal: 4 })
    ]
    const threadTree = buildFolderTree(folders)
    expect(threadTree[0].unread).toBe(1)
    expect(threadTree[0].subtreeUnread).toBe(2)
    const singleTree = buildFolderTree(folders, 'single')
    expect(singleTree[0].unread).toBe(3)
    expect(singleTree[0].total).toBe(7)
    expect(singleTree[0].subtreeUnread).toBe(5)
    expect(singleTree[0].children[0].total).toBe(4)
  })

  it('ignores non-custom folders', () => {
    const tree = buildFolderTree([{ id: 'inbox', unread: 1, total: 2 }, folder('專案')])
    expect(tree.map((n) => n.name)).toEqual(['專案'])
  })
})

describe('flattenFolderTree', () => {
  it('hides descendants of collapsed nodes', () => {
    const tree = buildFolderTree([
      folder('專案/曜星/2027'),
      folder('專案/其他'),
      folder('客戶')
    ])
    const all = flattenFolderTree(tree, new Set())
    expect(all.map((r) => r.node.path)).toContain('專案/曜星/2027')
    const collapsed = flattenFolderTree(tree, new Set(['專案']))
    expect(collapsed.map((r) => r.node.path).sort()).toEqual(['客戶', '專案'].sort())
    expect(collapsed.find((r) => r.node.path === '專案')?.expanded).toBe(false)
  })
})

describe('ancestorPaths', () => {
  it('returns parent chain', () => {
    expect(ancestorPaths(folder('專案/曜星/2027'))).toEqual(['專案', '專案/曜星'])
    expect(ancestorPaths(folder('專案'))).toEqual([])
    expect(ancestorPaths(undefined)).toEqual([])
  })
})
