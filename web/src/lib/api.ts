import type {
  Bootstrap,
  BulkAction,
  BulkResult,
  DisplayMode,
  DraftRequest,
  EmailHtml,
  FolderOpResult,
  ForwardOriginalRequest,
  ImapFolderInfo,
  LabelDeleteResult,
  LabelInfo,
  SendRequest,
  SettingsPublic,
  SettingsTestResult,
  SettingsUpdate,
  SyncReport,
  SyncStatus,
  ThreadDetail,
  ThreadQueryParams,
  ThreadPage,
  ThreadSummary,
  UploadInfo
} from './types'
import { broadcastMutation, mutationKindFor } from './crossTab'
import { t, translateServerError } from './i18n.svelte'

let apiBase = ''
let tauri = false

export function isTauriRuntime(): boolean {
  if (tauri) return true
  if (typeof window === 'undefined') return false
  return '__TAURI_INTERNALS__' in window || '__TAURI__' in window
}

/**
 * Must be awaited before the Svelte app mounts. On desktop it asks the Rust shell for the
 * ephemeral loopback port of the embedded Axum backend; in the browser the base stays empty
 * so requests use the Vite proxy (dev) or the same origin (Docker / production).
 */
export async function initApiBase(): Promise<string> {
  if (!isTauriRuntime()) {
    const envBase = (import.meta.env.VITE_API_BASE as string | undefined) ?? ''
    apiBase = envBase.replace(/\/+$/, '')
    return apiBase
  }
  const { invoke } = await import('@tauri-apps/api/core')
  const base = await invoke<string>('api_base')
  apiBase = (base ?? '').replace(/\/+$/, '')
  return apiBase
}

export function getApiBase(): string {
  return apiBase
}

export function apiUrl(path: string): string {
  const p = path.startsWith('/') ? path : `/${path}`
  return `${apiBase}${p}`
}

export async function openExternal(url: string): Promise<void> {
  if (!url) return
  // Defense in depth: callers filter schemes, but a javascript:/data:
  // URL reaching window.open / the OS opener must never execute.
  if (!/^(https?:|mailto:)/i.test(url) && !url.startsWith('/')) return
  if (isTauriRuntime()) {
    try {
      const { invoke } = await import('@tauri-apps/api/core')
      await invoke('open_external', { url })
      return
    } catch (err) {
      console.error('[webmaila] open_external failed', err)
    }
  }
  if (/^mailto:/i.test(url)) {
    window.location.href = url
    return
  }
  window.open(url, '_blank', 'noopener,noreferrer')
}

export async function copyText(text: string): Promise<boolean> {
  try {
    if (navigator.clipboard && window.isSecureContext) {
      await navigator.clipboard.writeText(text)
      return true
    }
  } catch {
    // fall through to legacy path
  }
  try {
    const ta = document.createElement('textarea')
    ta.value = text
    ta.setAttribute('readonly', '')
    ta.style.position = 'fixed'
    ta.style.left = '-9999px'
    document.body.appendChild(ta)
    ta.select()
    const ok = document.execCommand('copy')
    document.body.removeChild(ta)
    return ok
  } catch {
    return false
  }
}

export class ApiError extends Error {
  status: number
  constructor(message: string, status: number) {
    super(message)
    this.name = 'ApiError'
    this.status = status
  }
}

// StoreError display wrappers ("輸入無效：…") are shorter than
// translateServerError's 6-char prefix floor, so strip and translate
// the inner message explicitly.
const ERROR_WRAPPER_PREFIXES = ['輸入無效：', '狀態衝突：', '檔案錯誤：', '資料錯誤：', '未設定：']

/**
 * Translate a backend (Chinese) message for display: exact/prefix
 * dictionary first, then per-segment (。/；) and after-： tails, so
 * "同步工作失敗：<inner>" and "「name」未變更：<reason>" still localize
 * the parts the dictionary knows. Unknown text passes through.
 */
export function translateApiError(message: string): string {
  if (!message) return message
  for (const prefix of ERROR_WRAPPER_PREFIXES) {
    if (message.startsWith(prefix)) {
      return t(prefix) + translateApiError(message.slice(prefix.length))
    }
  }
  const translated = translateServerError(message)
  if (translated !== message) {
    // A prefix hit can leave a Chinese tail; localize its segments.
    return translateErrorSegments(translated)
  }
  return translateErrorSegments(message)
}

function translateErrorSegments(message: string): string {
  const parts = message.split(/(。|；)/)
  if (parts.length > 1) {
    let changed = false
    const out = parts.map((part) => {
      if (part === '。' || part === '；') return part
      const next = translateApiError(part)
      if (next !== part) changed = true
      return next
    })
    if (changed) return out.join('')
  }
  const colon = message.indexOf('：')
  if (colon > 0) {
    const head = message.slice(0, colon + 1)
    const tail = message.slice(colon + 1)
    const headTranslated = translateServerError(head)
    const tailTranslated = tail ? translateApiError(tail) : tail
    if (headTranslated !== head || tailTranslated !== tail) {
      return (headTranslated !== head ? headTranslated : head) + tailTranslated
    }
  }
  return message
}

function trMessage(message: string | null | undefined): string | null | undefined {
  return message ? translateApiError(message) : message
}

function trList(messages: string[] | undefined): string[] | undefined {
  return messages?.map((m) => translateApiError(m))
}

function trBulkResult(result: BulkResult): BulkResult {
  result.errors = trList(result.errors)
  result.syncErrors = trList(result.syncErrors)
  return result
}

function trFolderOp(result: FolderOpResult): FolderOpResult {
  result.message = translateApiError(result.message)
  return result
}

async function request<T>(path: string, init?: RequestInit): Promise<T> {
  let res: Response
  try {
    res = await fetch(apiUrl(path), {
      ...init,
      headers: {
        ...(init?.body ? { 'Content-Type': 'application/json' } : {}),
        ...(init?.headers ?? {})
      }
    })
  } catch (err) {
    if ((err as Error)?.name === 'AbortError') throw err
    throw new ApiError(t('無法連線到 WebMailA 後端服務'), 0)
  }
  if (!res.ok) {
    let message = t('請求失敗（HTTP {status}）', { status: res.status })
    try {
      const data = (await res.json()) as { error?: string }
      if (data?.error) message = translateApiError(data.error)
    } catch {
      // response was not JSON; keep generic message
    }
    throw new ApiError(message, res.status)
  }
  const data = res.status === 204 ? (undefined as T) : ((await res.json()) as T)
  // Tell other tabs the mailbox changed so they refresh instead of
  // showing (and operating on) a stale copy. Only on success: a
  // failed mutation changed nothing.
  const kind = mutationKindFor(init?.method, path)
  if (kind) broadcastMutation(kind)
  return data
}

export function attachmentUrl(emailId: string, attachmentId: string, download = false): string {
  const path = `/api/emails/${encodeURIComponent(emailId)}/attachments/${encodeURIComponent(attachmentId)}${download ? '?download=1' : ''}`
  return apiUrl(path)
}

export function mediaUrl(key: string, w?: number, h?: number): string {
  const baseKey = key.split('.').slice(0, -1).join('.') || key
  const params = new URLSearchParams()
  if (w) params.set('w', String(w))
  if (h) params.set('h', String(h))
  const qs = params.toString()
  return apiUrl(`/api/media/${encodeURIComponent(baseKey)}${qs ? `?${qs}` : ''}`)
}

export function uploadUrl(uploadId: string, download = false): string {
  return apiUrl(`/api/uploads/${encodeURIComponent(uploadId)}${download ? '?download=1' : ''}`)
}

export async function uploadAttachment(file: File): Promise<UploadInfo> {
  const form = new FormData()
  const name = file.name && file.name.trim() ? file.name : `image-${Date.now()}.${(file.type.split('/')[1] || 'png').replace(/[^a-z0-9]/gi, '')}`
  form.append('file', file, name)
  let res: Response
  try {
    res = await fetch(apiUrl('/api/uploads'), { method: 'POST', body: form })
  } catch {
    throw new ApiError(t('無法連線到 WebMailA 後端服務'), 0)
  }
  if (!res.ok) {
    let message = t('上傳失敗（HTTP {status}）', { status: res.status })
    try {
      const data = (await res.json()) as { error?: string }
      if (data?.error) message = translateApiError(data.error)
    } catch {
      // ignore
    }
    throw new ApiError(message, res.status)
  }
  return (await res.json()) as UploadInfo
}

export function officeEditorUrl(emailId: string, attachmentId: string, mode: 'edit' | 'view'): string {
  const params = new URLSearchParams({ emailId, attachmentId, mode })
  return apiUrl(`/api/office/editor?${params.toString()}`)
}

/** Open an OnlyOffice session for a staged compose upload (not yet saved as a draft). */
export function officeUploadEditorUrl(uploadId: string, mode: 'edit' | 'view'): string {
  const params = new URLSearchParams({ uploadId, mode })
  return apiUrl(`/api/office/editor?${params.toString()}`)
}

function filenameFromDisposition(disposition: string, fallback: string): string {
  const utf8Name = disposition.match(/filename\*=UTF-8''([^;]+)/i)
  const plainName = disposition.match(/filename="([^"]+)"/i)
  if (utf8Name) {
    try {
      return decodeURIComponent(utf8Name[1])
    } catch {
      return utf8Name[1]
    }
  }
  return plainName?.[1] ?? fallback
}

/**
 * Download via fetch so success is known before the caller toasts it:
 * an anchor click cannot report a 404/500 (the browser would happily
 * save the error body). Throws ApiError on any failure. On Tauri the
 * URL is handed to the OS instead, which is the best signal available.
 */
async function fetchDownload(url: string, fallbackName: string): Promise<void> {
  if (isTauriRuntime()) {
    await openExternal(url)
    return
  }
  let res: Response
  try {
    res = await fetch(url)
  } catch {
    throw new ApiError(t('無法連線到 WebMailA 後端服務'), 0)
  }
  if (!res.ok) {
    let message = t('下載失敗（HTTP {status}）', { status: res.status })
    try {
      const data = (await res.json()) as { error?: string }
      if (data?.error) message = translateApiError(data.error)
    } catch {
      // response was not JSON; keep generic message
    }
    throw new ApiError(message, res.status)
  }
  const blob = await res.blob()
  const filename = filenameFromDisposition(
    res.headers.get('content-disposition') ?? '',
    fallbackName
  )
  const objectUrl = URL.createObjectURL(blob)
  const a = document.createElement('a')
  a.href = objectUrl
  a.download = filename
  a.rel = 'noopener'
  a.style.display = 'none'
  document.body.appendChild(a)
  a.click()
  document.body.removeChild(a)
  setTimeout(() => URL.revokeObjectURL(objectUrl), 4000)
}

export async function downloadUpload(uploadId: string, filename?: string): Promise<void> {
  await fetchDownload(uploadUrl(uploadId, true), filename || 'attachment')
}

export async function downloadAttachment(
  emailId: string,
  attachmentId: string,
  filename?: string
): Promise<void> {
  await fetchDownload(attachmentUrl(emailId, attachmentId, true), filename || 'attachment')
}

export const api = {
  async bootstrap(): Promise<Bootstrap> {
    const data = await request<Bootstrap>('/api/bootstrap')
    if (data.vaultHealth) data.vaultHealth.warnings = trList(data.vaultHealth.warnings) ?? []
    for (const label of data.labels ?? []) label.syncError = trMessage(label.syncError)
    return data
  },

  listThreads(params: ThreadQueryParams, signal?: AbortSignal): Promise<ThreadSummary[]> {
    const qs = new URLSearchParams()
    qs.set('folder', params.folder)
    if (params.label) qs.set('label', params.label)
    if (params.q && params.q.trim()) qs.set('q', params.q.trim())
    if (params.view && params.view !== 'all') qs.set('view', params.view)
    if (params.sort) qs.set('sort', params.sort)
    if (params.category && params.category !== 'all') qs.set('category', params.category)
    if (params.mode === 'single') qs.set('mode', 'single')
    return request<ThreadSummary[]>(`/api/threads?${qs.toString()}`, { signal })
  },

  /** Paged list for the virtualized UI: server-side filter/search/sort,
   *  only the requested slice of summaries crosses the wire. */
  listThreadPage(params: ThreadQueryParams, signal?: AbortSignal): Promise<ThreadPage> {
    const qs = new URLSearchParams()
    qs.set('folder', params.folder)
    if (params.label) qs.set('label', params.label)
    if (params.q && params.q.trim()) qs.set('q', params.q.trim())
    if (params.view && params.view !== 'all') qs.set('view', params.view)
    if (params.sort) qs.set('sort', params.sort)
    if (params.category && params.category !== 'all') qs.set('category', params.category)
    if (params.mode === 'single') qs.set('mode', 'single')
    qs.set('limit', String(params.limit ?? 100))
    if (params.cursor) qs.set('cursor', params.cursor)
    if (params.offset) qs.set('offset', String(params.offset))
    return request<ThreadPage>(`/api/threads?${qs.toString()}`, { signal })
  },

  /** Apply a read/star toggle to the whole filtered set server-side. */
  async bulkQuery(params: ThreadQueryParams, action: BulkAction): Promise<BulkResult> {
    const result = await request<BulkResult>('/api/emails/bulk-query', {
      method: 'POST',
      body: JSON.stringify({
        query: {
          folder: params.folder,
          label: params.label ?? null,
          q: params.q ?? null,
          view: params.view ?? null,
          sort: params.sort ?? null,
          category: params.category ?? null,
          mode: params.mode ?? null
        },
        action
      })
    })
    return trBulkResult(result)
  },

  /** Conversation detail by thread id, or — with mode 'single' —
   *  exactly one message by email id (never its thread siblings). */
  getThread(threadId: string, mode?: DisplayMode, signal?: AbortSignal): Promise<ThreadDetail> {
    const qs = mode === 'single' ? '?mode=single' : ''
    return request<ThreadDetail>(`/api/threads/${encodeURIComponent(threadId)}${qs}`, { signal })
  },

  async emailMarkdown(emailId: string): Promise<string> {
    let res: Response
    try {
      res = await fetch(apiUrl(`/api/emails/${encodeURIComponent(emailId)}/markdown`))
    } catch {
      throw new ApiError(t('無法連線到 WebMailA 後端服務'), 0)
    }
    if (!res.ok) {
      let message = t('無法取得 Markdown（HTTP {status}）', { status: res.status })
      try {
        const data = (await res.json()) as { error?: string }
        if (data?.error) message = translateApiError(data.error)
      } catch {
        // ignore
      }
      throw new ApiError(message, res.status)
    }
    return res.text()
  },

  /** Original HTML body (backfills + re-converts old mail on first view). */
  emailHtml(emailId: string): Promise<EmailHtml> {
    return request<EmailHtml>(`/api/emails/${encodeURIComponent(emailId)}/html`)
  },

  /** Import one .eml file as a local-only inbox message. */
  async importEml(file: File): Promise<import('./types').ImportEmlResult> {
    const form = new FormData()
    form.append('file', file, file.name || 'message.eml')
    let res: Response
    try {
      res = await fetch(apiUrl('/api/emails/import-eml'), { method: 'POST', body: form })
    } catch {
      throw new ApiError(t('無法連線到 WebMailA 後端服務'), 0)
    }
    if (!res.ok) {
      let message = t('匯入失敗（HTTP {status}）', { status: res.status })
      try {
        const data = (await res.json()) as { error?: string }
        if (data?.error) message = translateApiError(data.error)
      } catch {
        // ignore
      }
      throw new ApiError(message, res.status)
    }
    const result = (await res.json()) as import('./types').ImportEmlResult
    result.warnings = trList(result.warnings) ?? []
    return result
  },

  async createLabel(name: string, color: string): Promise<LabelInfo> {
    const label = await request<LabelInfo>('/api/labels', {
      method: 'POST',
      body: JSON.stringify({ name, color })
    })
    label.syncError = trMessage(label.syncError)
    return label
  },

  async updateLabel(id: string, name: string, color: string): Promise<LabelInfo> {
    const label = await request<LabelInfo>(`/api/labels/${encodeURIComponent(id)}`, {
      method: 'PUT',
      body: JSON.stringify({ name, color })
    })
    label.syncError = trMessage(label.syncError)
    return label
  },

  async deleteLabel(id: string): Promise<LabelDeleteResult> {
    const result = await request<LabelDeleteResult>(`/api/labels/${encodeURIComponent(id)}`, {
      method: 'DELETE'
    })
    result.syncError = trMessage(result.syncError)
    return result
  },

  /** All server folders (LIST + STATUS) using saved settings. */
  imapFoldersSaved(): Promise<ImapFolderInfo[]> {
    return request<ImapFolderInfo[]>('/api/imap/folders')
  },

  async createFolder(parentPath: string | null, name: string): Promise<FolderOpResult> {
    return trFolderOp(
      await request<FolderOpResult>('/api/imap/folders/create', {
        method: 'POST',
        body: JSON.stringify({ parentPath, name })
      })
    )
  },

  async renameFolder(path: string, newPath: string): Promise<FolderOpResult> {
    return trFolderOp(
      await request<FolderOpResult>('/api/imap/folders/rename', {
        method: 'POST',
        body: JSON.stringify({ path, newPath })
      })
    )
  },

  async deleteFolder(path: string): Promise<FolderOpResult> {
    return trFolderOp(
      await request<FolderOpResult>('/api/imap/folders/delete', {
        method: 'POST',
        body: JSON.stringify({ path })
      })
    )
  },

  async moveToFolder(
    ids: string[],
    targetPath: string | null,
    targetLocalId: string | null,
    sourceFolder?: string
  ): Promise<BulkResult> {
    return trBulkResult(
      await request<BulkResult>('/api/emails/move-to-folder', {
        method: 'POST',
        // sourceFolder: the view being acted from, so only that
        // copy moves when a message lives in several folders
        // (self-sent mail in Sent + INBOX).
        body: JSON.stringify({ ids, targetPath, targetLocalId, sourceFolder: sourceFolder ?? null })
      })
    )
  },

  async bulk(
    ids: string[],
    action: BulkAction,
    label?: string,
    sourceFolder?: string
  ): Promise<BulkResult> {
    return trBulkResult(
      await request<BulkResult>('/api/emails/bulk', {
        method: 'POST',
        body: JSON.stringify({ ids, action, label: label ?? null, sourceFolder: sourceFolder ?? null })
      })
    )
  },

  send(req: SendRequest): Promise<{ id: string; threadId: string; delivered?: boolean; smtpConfigured?: boolean }> {
    return request('/api/emails/send', { method: 'POST', body: JSON.stringify(req) })
  },

  saveDraft(req: DraftRequest): Promise<{ id: string; threadId: string }> {
    return request('/api/emails/draft', { method: 'POST', body: JSON.stringify(req) })
  },

  getSettings(): Promise<SettingsPublic> {
    return request<SettingsPublic>('/api/settings')
  },

  saveSettings(req: Partial<SettingsUpdate>): Promise<SettingsPublic> {
    return request<SettingsPublic>('/api/settings', { method: 'PUT', body: JSON.stringify(req) })
  },

  async testSettings(req: SettingsUpdate): Promise<SettingsTestResult> {
    const result = await request<SettingsTestResult>('/api/settings/test', {
      method: 'POST',
      body: JSON.stringify(req)
    })
    result.imap.message = translateApiError(result.imap.message)
    result.smtp.message = translateApiError(result.smtp.message)
    return result
  },

  /** Save the form, then start Microsoft OAuth2 (PKCE); returns the
   *  Microsoft authorize URL to open in the browser. */
  microsoftOAuthStart(
    req: SettingsUpdate
  ): Promise<{ authorizeUrl: string; redirectUri: string }> {
    return request('/api/oauth/microsoft/start', {
      method: 'POST',
      body: JSON.stringify(req)
    })
  },

  /** Clear locally stored Microsoft tokens. */
  async microsoftOAuthDisconnect(): Promise<{ settings: SettingsPublic; message: string }> {
    const result = await request<{ settings: SettingsPublic; message: string }>(
      '/api/oauth/microsoft/disconnect',
      { method: 'POST' }
    )
    result.message = translateApiError(result.message)
    return result
  },

  async sync(signal?: AbortSignal): Promise<SyncReport> {
    const report = await request<SyncReport>('/api/sync', { method: 'POST', signal })
    report.errors = trList(report.errors) ?? []
    report.notices = trList(report.notices)
    for (const folder of report.folders ?? []) folder.errors = trList(folder.errors) ?? []
    return report
  },

  async syncStatus(): Promise<SyncStatus> {
    const status = await request<SyncStatus>('/api/sync/status')
    status.lastError = trMessage(status.lastError) ?? null
    for (const folder of status.folders ?? []) {
      folder.lastError = trMessage(folder.lastError) ?? null
    }
    return status
  },

  /** Discover server folders (LIST + SPECIAL-USE + STATUS) with the
   *  unsaved form settings, for the settings folder picker. */
  imapFolders(req: SettingsUpdate): Promise<ImapFolderInfo[]> {
    return request<ImapFolderInfo[]>('/api/imap/folders', {
      method: 'POST',
      body: JSON.stringify(req)
    })
  },

  /** Download the original .eml, re-fetched from the mail server on demand. */
  async downloadEml(emailId: string): Promise<void> {
    let res: Response
    try {
      res = await fetch(apiUrl(`/api/emails/${encodeURIComponent(emailId)}/eml`))
    } catch {
      throw new ApiError(t('無法連線到 WebMailA 後端服務'), 0)
    }
    if (!res.ok) {
      let message = t('下載原始郵件失敗（HTTP {status}）', { status: res.status })
      try {
        const data = (await res.json()) as { error?: string }
        if (data?.error) message = translateApiError(data.error)
      } catch {
        // ignore
      }
      throw new ApiError(message, res.status)
    }
    const blob = await res.blob()
    let filename = 'original.eml'
    const disposition = res.headers.get('content-disposition') ?? ''
    const utf8Name = disposition.match(/filename\*=UTF-8''([^;]+)/i)
    const plainName = disposition.match(/filename="([^"]+)"/i)
    if (utf8Name) {
      try {
        filename = decodeURIComponent(utf8Name[1])
      } catch {
        filename = utf8Name[1]
      }
    } else if (plainName) {
      filename = plainName[1]
    }
    if (isTauriRuntime()) {
      await openExternal(apiUrl(`/api/emails/${encodeURIComponent(emailId)}/eml`))
      return
    }
    const url = URL.createObjectURL(blob)
    const a = document.createElement('a')
    a.href = url
    a.download = filename
    a.rel = 'noopener'
    a.style.display = 'none'
    document.body.appendChild(a)
    a.click()
    document.body.removeChild(a)
    setTimeout(() => URL.revokeObjectURL(url), 4000)
  },

  rsvp(
    emailId: string,
    response: 'accepted' | 'tentative' | 'declined',
    note = ''
  ): Promise<{ id: string; delivered?: boolean }> {
    return request(`/api/emails/${encodeURIComponent(emailId)}/rsvp`, {
      method: 'POST',
      body: JSON.stringify({ response, note })
    })
  },

  stageAttachment(emailId: string, attachmentId: string): Promise<UploadInfo> {
    return request<UploadInfo>(
      `/api/emails/${encodeURIComponent(emailId)}/attachments/${encodeURIComponent(attachmentId)}/stage`,
      { method: 'POST' }
    )
  },
  forwardOriginal(
    emailId: string,
    req: ForwardOriginalRequest
  ): Promise<{ id: string; threadId: string; delivered?: boolean }> {
    return request(`/api/emails/${encodeURIComponent(emailId)}/forward-original`, {
      method: 'POST',
      body: JSON.stringify(req)
    })
  }
}
