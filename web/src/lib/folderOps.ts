import { t } from './i18n.svelte'
import type { ImapFolderInfo } from './types'

/**
 * Pure helpers for server-folder management UI: path math, name
 * validation (mirrors the backend rules so errors show before a round
 * trip), and building the move-to / pick-parent tree from the flat
 * IMAP folder discovery list.
 */

export function leafName(path: string, delimiter: string): string {
  if (!delimiter) return path
  const idx = path.lastIndexOf(delimiter)
  return idx === -1 ? path : path.slice(idx + delimiter.length)
}

export function parentPath(path: string, delimiter: string): string | null {
  if (!delimiter) return null
  const idx = path.lastIndexOf(delimiter)
  return idx === -1 ? null : path.slice(0, idx)
}

export function joinPath(parent: string | null, name: string, delimiter: string): string {
  return parent ? `${parent}${delimiter}${name}` : name
}

/**
 * Folder path equality: exact, except the top-level INBOX segment,
 * which IMAP defines as case-insensitive. Every other segment is
 * case-sensitive, so `Work` and `work` are different folders.
 */
export function folderPathsEqual(a: string, b: string, delimiter = '/'): boolean {
  if (a === b) return true
  if (!delimiter) return a.toUpperCase() === 'INBOX' && b.toUpperCase() === 'INBOX'
  const as = a.split(delimiter)
  const bs = b.split(delimiter)
  if (as.length !== bs.length) return false
  return as.every((segment, i) =>
    i === 0
      ? segment === bs[i] ||
        (segment.toUpperCase() === 'INBOX' && bs[i].toUpperCase() === 'INBOX')
      : segment === bs[i]
  )
}

/** path equals ancestor or lives under it (delimiter-aware). */
export function isInSubtree(path: string, ancestor: string, delimiter: string): boolean {
  if (folderPathsEqual(path, ancestor, delimiter)) return true
  if (!delimiter) return false
  const pathSegments = path.split(delimiter)
  const ancestorSegments = ancestor.split(delimiter)
  if (pathSegments.length <= ancestorSegments.length) return false
  return folderPathsEqual(
    pathSegments.slice(0, ancestorSegments.length).join(delimiter),
    ancestor,
    delimiter
  )
}

export function rewritePathPrefix(
  path: string,
  oldPrefix: string,
  newPrefix: string,
  delimiter: string
): string | null {
  if (!isInSubtree(path, oldPrefix, delimiter)) return null
  return newPrefix + path.slice(oldPrefix.length)
}

/** Validate one leaf segment; returns an error message or null. */
export function validateFolderName(name: string, delimiter: string): string | null {
  const trimmed = name.trim()
  if (!trimmed) return t('資料夾名稱不能是空的')
  if (trimmed.length > 100) return t('資料夾名稱太長（最多 100 個字）')
  if (delimiter && trimmed.includes(delimiter)) {
    return t('名稱不能包含階層分隔符「{delimiter}」；要建子資料夾請在父資料夾上按右鍵選「新增子資料夾」', {
      delimiter
    })
  }
  // eslint-disable-next-line no-control-regex
  if (/[\u0000-\u001f\u007f]/.test(trimmed)) return t('名稱不能包含控制字元')
  if (trimmed.includes('"') || trimmed.includes('\\')) return t('名稱不能包含引號或反斜線')
  if (trimmed.toLowerCase() === 'inbox') return t('INBOX 是系統保留名稱，不能使用')
  return null
}

/** Sibling duplicate check against the discovered folder list. */
export function folderPathExists(
  folders: ImapFolderInfo[],
  path: string,
  excludePath?: string,
  delimiter = '/'
): boolean {
  return folders.some(
    (f) =>
      folderPathsEqual(f.displayName, path, delimiter) &&
      !(excludePath && folderPathsEqual(f.displayName, excludePath, delimiter))
  )
}

export interface FolderMenuNode {
  path: string
  name: string
  depth: number
  /** Discovery record when this node is a real server folder. */
  info: ImapFolderInfo | null
  children: FolderMenuNode[]
}

const SPECIAL_ORDER: Record<string, number> = {
  sent: 1,
  drafts: 2,
  archive: 3,
  junk: 4,
  trash: 5,
  all: 7,
  flagged: 8
}

function compareMenuNodes(a: FolderMenuNode, b: FolderMenuNode): number {
  const rank = (n: FolderMenuNode) => {
    if (n.info?.name.toUpperCase() === 'INBOX') return 0
    return SPECIAL_ORDER[n.info?.specialUse ?? ''] ?? 6
  }
  const d = rank(a) - rank(b)
  if (d !== 0) return d
  return a.name.localeCompare(b.name, 'zh-Hant', { numeric: true })
}

/**
 * Build a hierarchy tree from flat discovery results, synthesizing
 * intermediate nodes for missing ancestors. INBOX and special-use
 * folders sit at the top in view order; custom folders nest by path.
 */
export function buildFolderMenuTree(folders: ImapFolderInfo[]): FolderMenuNode[] {
  const roots: FolderMenuNode[] = []
  const byPath = new Map<string, FolderMenuNode>()
  const ensure = (segments: string[], delimiter: string): FolderMenuNode => {
    let siblings = roots
    let node: FolderMenuNode | null = null
    for (let i = 0; i < segments.length; i++) {
      const path = segments.slice(0, i + 1).join(delimiter)
      // Exact-case keys (Work != work); only the INBOX segment folds case.
      const key =
        segments[0].toUpperCase() === 'INBOX'
          ? ['INBOX', ...segments.slice(1, i + 1)].join(delimiter)
          : path
      node = byPath.get(key) ?? null
      if (!node) {
        node = { path, name: segments[i], depth: i, info: null, children: [] }
        byPath.set(key, node)
        siblings.push(node)
      }
      siblings = node.children
    }
    return node as FolderMenuNode
  }
  for (const folder of folders) {
    const delimiter = folder.delimiter || '/'
    const segments = folder.displayName.split(delimiter).filter(Boolean)
    if (segments.length === 0) continue
    const node = ensure(segments, delimiter)
    node.info = folder
    node.path = folder.displayName
    node.name = segments[segments.length - 1]
  }
  const sort = (nodes: FolderMenuNode[]) => {
    nodes.sort(compareMenuNodes)
    nodes.forEach((n) => sort(n.children))
  }
  sort(roots)
  return roots
}

export interface FolderMenuRow {
  node: FolderMenuNode
  hasChildren: boolean
}

/** Flatten for display; when searching, keep matches plus their ancestors. */
export function flattenFolderMenu(
  roots: FolderMenuNode[],
  query: string
): FolderMenuRow[] {
  const q = query.trim().toLowerCase()
  const rows: FolderMenuRow[] = []
  const walk = (nodes: FolderMenuNode[]): boolean => {
    let anyVisible = false
    for (const node of nodes) {
      const selfMatch = !q || node.path.toLowerCase().includes(q)
      const start = rows.length
      rows.push({ node, hasChildren: node.children.length > 0 })
      const childVisible = walk(node.children)
      if (!selfMatch && !childVisible) {
        rows.length = start
      } else {
        anyVisible = true
      }
    }
    return anyVisible
  }
  walk(roots)
  return rows
}

/** Subtree totals for the delete confirmation (server message counts). */
export function subtreeStats(
  folders: ImapFolderInfo[],
  path: string,
  delimiter: string
): { folders: number; children: number; messages: number } {
  const subtree = folders.filter((f) => isInSubtree(f.displayName, path, delimiter))
  return {
    folders: subtree.length,
    children: Math.max(0, subtree.length - 1),
    messages: subtree.reduce((sum, f) => sum + (f.messages ?? 0), 0)
  }
}
