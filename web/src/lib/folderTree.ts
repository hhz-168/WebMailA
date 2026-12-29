import type { DisplayMode, FolderInfo } from './types'

/**
 * Server-folder hierarchy for the sidebar.
 *
 * Custom IMAP folders arrive flat (imap:專案/曜星/2027) with their
 * hierarchy delimiter. This builds a tree so the sidebar can show the
 * parent chain instead of only leaf names (two leaves called 報價 under
 * different parents must stay distinguishable).
 *
 * Node kinds:
 * - selectable: a synced mailbox; clicking opens its view.
 * - intermediate: a \Noselect node, an unsynced parent, or a synthetic
 *   node for a missing ancestor; clicking only expands/collapses.
 */

export interface FolderTreeNode {
  /** Full server path (display form), unique within the tree. */
  path: string
  /** Leaf segment shown in the UI. */
  name: string
  depth: number
  /** Local view id when this node is a real folder, else null. */
  folderId: string | null
  selectable: boolean
  unread: number
  total: number
  /** Unread of this node plus all descendants (collapsed badge). */
  subtreeUnread: number
  children: FolderTreeNode[]
}

export interface FolderTreeRow {
  node: FolderTreeNode
  expanded: boolean
  hasChildren: boolean
}

function splitPath(folder: FolderInfo): string[] {
  const path = folder.imapName ?? folder.name ?? folder.id.replace(/^imap:/, '')
  const delim = folder.delimiter
  if (!delim) return [path]
  return path.split(delim).filter((seg) => seg.length > 0)
}

function compareNodes(a: FolderTreeNode, b: FolderTreeNode): number {
  return a.name.localeCompare(b.name, 'zh-Hant', { numeric: true })
}

export function buildFolderTree(
  folders: FolderInfo[],
  displayMode: DisplayMode = 'thread'
): FolderTreeNode[] {
  const roots: FolderTreeNode[] = []
  const byPath = new Map<string, FolderTreeNode>()

  const ensureNode = (segments: string[], delim: string): FolderTreeNode => {
    let siblings = roots
    let node: FolderTreeNode | null = null
    for (let i = 0; i < segments.length; i++) {
      const path = segments.slice(0, i + 1).join(delim)
      node = byPath.get(path) ?? null
      if (!node) {
        node = {
          path,
          name: segments[i],
          depth: i,
          folderId: null,
          selectable: false,
          unread: 0,
          total: 0,
          subtreeUnread: 0,
          children: []
        }
        byPath.set(path, node)
        siblings.push(node)
      }
      siblings = node.children
    }
    return node as FolderTreeNode
  }

  for (const folder of folders) {
    if (!folder.custom) continue
    const segments = splitPath(folder)
    if (segments.length === 0) continue
    const node = ensureNode(segments, folder.delimiter ?? '/')
    node.folderId = folder.id
    node.selectable = folder.selectable !== false
    // Badges follow the display mode: conversations, or messages in
    // single mode (falling back to conversation counts on old data).
    node.unread = displayMode === 'single' ? (folder.emailUnread ?? folder.unread) : folder.unread
    node.total = displayMode === 'single' ? (folder.emailTotal ?? folder.total) : folder.total
  }

  const finish = (nodes: FolderTreeNode[]): number => {
    nodes.sort(compareNodes)
    let sum = 0
    for (const node of nodes) {
      node.subtreeUnread = node.unread + finish(node.children)
      sum += node.subtreeUnread
    }
    return sum
  }
  finish(roots)
  return roots
}

/** Rows currently visible given the set of collapsed node paths. */
export function flattenFolderTree(
  roots: FolderTreeNode[],
  collapsedPaths: ReadonlySet<string>
): FolderTreeRow[] {
  const rows: FolderTreeRow[] = []
  const walk = (nodes: FolderTreeNode[]) => {
    for (const node of nodes) {
      const expanded = !collapsedPaths.has(node.path)
      rows.push({ node, expanded, hasChildren: node.children.length > 0 })
      if (expanded) walk(node.children)
    }
  }
  walk(roots)
  return rows
}

/** Ancestor paths of a folder (專案/曜星/2027 -> 專案, 專案/曜星). */
export function ancestorPaths(folder: FolderInfo | undefined): string[] {
  if (!folder?.custom || !folder.delimiter) return []
  const segments = splitPath(folder)
  const out: string[] = []
  for (let i = 1; i < segments.length; i++) {
    out.push(segments.slice(0, i).join(folder.delimiter))
  }
  return out
}
