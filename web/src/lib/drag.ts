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
