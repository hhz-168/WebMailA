/** HTML5 drag-and-drop payload types shared by the mail list and sidebar. */
export const DRAG_THREADS = 'application/x-webmaila-threads'
export const DRAG_FOLDER = 'application/x-webmaila-folder'

export interface ThreadDragPayload {
  threadIds: string[]
}

export interface FolderDragPayload {
  /** Display path of the folder being dragged. */
  path: string
  localId: string | null
}

export function dragKind(event: DragEvent): 'threads' | 'folder' | null {
  const types = event.dataTransfer?.types
  if (!types) return null
  if (types.includes(DRAG_THREADS)) return 'threads'
  if (types.includes(DRAG_FOLDER)) return 'folder'
  return null
}

/**
 * Source folder path of the in-flight folder drag. `dataTransfer.getData`
 * is unreadable during dragover (protected mode), so without this the
 * sidebar highlighted the dragged folder itself / its own subtree as a
 * drop target and then silently no-opped on drop.
 */
let activeFolderDragPath: string | null = null

export function setActiveFolderDrag(path: string | null): void {
  activeFolderDragPath = path
}

export function getActiveFolderDrag(): string | null {
  return activeFolderDragPath
}
