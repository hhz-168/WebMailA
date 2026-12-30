export interface Contact {
  name: string
  email: string
}

export type AttachmentKind = 'doc' | 'sheet' | 'slide' | 'pdf' | 'image' | 'text' | 'csv' | 'archive' | 'other' | string

export interface Attachment {
  id: string
  name: string
  mime: string
  size: number
  kind: AttachmentKind
  office: boolean
  /** MIME Content-ID for inline (cid:) images. */
  contentId?: string | null
}

export interface UploadInfo {
  id: string
  name: string
  mime: string
  size: number
  kind: AttachmentKind
  office: boolean
}


export interface CalendarAttendee {
  name: string
  email: string
  partstat: string
  role: string
}

export interface CalendarInvite {
  uid: string
  method: string
  sequence: number
  summary: string
  dtstart: string
  dtend?: string | null
  timezone?: string | null
  /** Zone dtend is expressed in when it differs from dtstart's. */
  dtendTimezone?: string | null
  allDay: boolean
  location: string
  organizer?: Contact | null
  attendees: CalendarAttendee[]
  description: string
  status: string
  rrule?: string | null
  rsvp?: string | null
  superseded: boolean
}

export interface AuthMethodResult {
  result: string
  domain?: string | null
}

export interface AuthResults {
  /** "server" = receiving server verdict; reserved "local-verify" for future DKIM crypto check */
  source: string
  dkim?: AuthMethodResult | null
  spf?: AuthMethodResult | null
  dmarc?: AuthMethodResult | null
  raw: string
  dkimSigned: boolean
  dkimDomain?: string | null
}

export interface Email {
  id: string
  threadId: string
  folder: string
  from: Contact
  /** All From mailboxes (multi-From mail). */
  fromAll?: Contact[]
  /** Reply-To mailboxes; replies go here instead of From. */
  replyTo?: Contact[]
  to: Contact[]
  cc: Contact[]
  bcc: Contact[]
  subject: string
  snippet: string
  date: string
  read: boolean
  starred: boolean
  important: boolean
  labels: string[]
  attachments: Attachment[]
  category: string
  cover: string | null
  /** Present on mail synced from IMAP; enables original .eml re-fetch. */
  messageId?: string | null
  imapUid?: number | null
  uidValidity?: number | null
  imapFolder?: string | null
  imapLocations?: ImapLocation[]
  /** Gone from every synced server folder; local copy kept and flagged. */
  remoteDeleted?: boolean
  /** Sender Date header was implausible; date is server arrival time. */
  dateSuspect?: boolean
  rawSha256?: string | null
  rawSize?: number | null
  calendar?: CalendarInvite | null
  auth?: AuthResults | null
  /** Original HTML stored locally; reader can offer HTML view. */
  hasHtml?: boolean
  bodyMd: string
}

export interface EmailHtml {
  html: string
  bodyMd: string
  source: 'stored' | 'refetched'
}

export interface ForwardOriginalRequest {
  to: string[]
  cc?: string[]
  note?: string
}

export interface ImapLocation {
  folder: string
  uid?: number | null
  uidValidity?: number | null
}

export interface SearchMatchCounts {
  subject: number
  sender: number
  body: number
  total: number
}

export interface ThreadSummary {
  /** Row id: thread id in conversation mode, email id in single mode. */
  id: string
  /** Real conversation this row belongs to (== id in conversation mode). */
  threadId?: string
  subject: string
  latestDate: string
  latestEmailId: string
  latestFolder: string
  from: Contact
  to: Contact[]
  participants: Contact[]
  snippet: string
  messageCount: number
  unreadCount: number
  starred: boolean
  important: boolean
  hasAttachments: boolean
  labels: string[]
  attachments: Attachment[]
  attachmentCount: number
  cover: string | null
  category: string
  emailIds: string[]
  /** Folder per emailIds entry (parallel), for capability/undo. */
  emailFolders?: string[]
  draft: boolean
  unread: boolean
  /** Search hit counts by field; absent for filter-only queries. */
  searchMatchCounts?: SearchMatchCounts | null
}

export interface ThreadPage {
  threads: ThreadSummary[]
  total: number
  nextCursor: string | null
  hasMore: boolean
}

export interface ThreadDetail {
  id: string
  subject: string
  messages: Email[]
}

export interface FolderInfo {
  id: string
  /** Unread conversations. */
  unread: number
  /** Total conversations. */
  total: number
  /** Unread messages (single-message mode badge). */
  emailUnread?: number
  /** Total messages (single-message mode badge). */
  emailTotal?: number
  /** Leaf display name for custom server folders. */
  name?: string | null
  /** Full server folder path for custom folders. */
  imapName?: string | null
  specialUse?: string | null
  custom?: boolean
  /** Hierarchy delimiter ("/" or ".") for custom folders. */
  delimiter?: string | null
  /** False for \Noselect / unsynced intermediate tree nodes. */
  selectable?: boolean
  /** Checked for sync in settings. */
  synced?: boolean
}

export interface FolderOpResult {
  path: string
  localId: string
  addedToSync?: boolean
  removedEmails?: number
  message: string
}

export interface ImapFolderInfo {
  name: string
  displayName: string
  delimiter: string | null
  specialUse: string | null
  localId: string
  selectable: boolean
  messages: number | null
  unseen: number | null
  selected: boolean
}

export interface LabelInfo {
  id: string
  name: string
  color: string
  /** Total conversations carrying the label. */
  total: number
  /** Unread conversations carrying the label. */
  unread: number
  /** Total messages carrying the label (single-message mode). */
  emailTotal?: number
  /** Unread messages carrying the label (single-message mode). */
  emailUnread?: number
  /** Local change ok but IMAP keyword write-back failed (queued). */
  syncError?: string | null
}

export interface LabelDeleteResult {
  id: string
  affectedEmails: number
  affectedThreads: number
  syncError?: string | null
}

export interface AppInfo {
  version: string
  vaultDir: string
  onlyofficeEnabled: boolean
  onlyofficePublicUrl: string | null
  imapConfigured: boolean
  smtpConfigured: boolean
  demo: boolean
}

export type MailSecurity = 'tls' | 'starttls' | 'none'

export interface SettingsPublic {
  name: string
  email: string
  username: string
  hasPassword: boolean
  imapHost: string
  imapPort: number
  imapSecurity: MailSecurity | string
  imapFolder: string
  imapFolders: string[]
  syncLimit: number
  autoSync: boolean
  /** Poll cadence seconds for folders beyond the IDLE cap (30/60/120/300/600). */
  pollIntervalSeconds: number
  /** block | always */
  remoteImagesMode: string
  safeImageSenders: string[]
  smtpHost: string
  smtpPort: number
  smtpSecurity: MailSecurity | string
  imapConfigured: boolean
  smtpConfigured: boolean
  /** password | microsoftOAuth2 */
  authMode: string
  microsoftClientId: string
  /** True when a Microsoft refresh token is stored (never the token). */
  microsoftConnected: boolean
  microsoftAccountEmail: string
  microsoftAccessTokenExpiresAt: number
  microsoftNeedsRelogin: boolean
  credentialReady: boolean
  vaultPath?: string
  storageBytes?: number
}

export interface SettingsUpdate {
  name: string
  email: string
  username: string
  password: string
  imapHost: string
  imapPort: number
  imapSecurity: string
  imapFolder: string
  imapFolders: string[]
  syncLimit: number
  autoSync: boolean
  /** Poll cadence seconds for folders beyond the IDLE cap (30/60/120/300/600). */
  pollIntervalSeconds: number
  /** block | always */
  remoteImagesMode: string
  safeImageSenders: string[]
  smtpHost: string
  smtpPort: number
  smtpSecurity: string
  /** password | microsoftOAuth2 */
  authMode: string
  microsoftClientId: string
}

export interface ProtocolCheck {
  ok: boolean
  skipped?: boolean
  message: string
}

export interface SettingsTestResult {
  imap: ProtocolCheck
  smtp: ProtocolCheck
}

export interface FolderSyncStatus {
  folder: string
  state: string
  mode: 'idle' | 'poll' | string
  lastSyncAt: string | null
  lastAdded: number
  lastError: string | null
}

export interface SyncStatus {
  enabled: boolean
  state: 'disabled' | 'connecting' | 'idle' | 'syncing' | 'backoff' | 'error' | string
  folder: string
  lastSyncAt: string | null
  lastAdded: number
  /** Any change in last sync (new/moved/read/star/label), for UI refresh. */
  lastChanged?: number
  /** Monotonic cumulative counters; diff against a baseline (lastAdded
   *  alone races with the next folder sync overwriting it). */
  totalAddedInbox?: number
  totalChanged?: number
  /** IMAP keyword label sync support; null = not probed yet. */
  labelSyncSupported?: boolean | null
  /** Local flag changes queued for server write-back. */
  pendingFlagOps?: number
  /** Poll interval the watchers are currently using, in seconds. */
  pollIntervalSeconds?: number
  lastError: string | null
  folders: FolderSyncStatus[]
}

export interface FolderSyncReport {
  folder: string
  localFolder: string
  totalInMailbox: number
  fetched: number
  added: number
  updated: number
  skipped: number
  reconciled: number
  flagsChanged?: number
  errors: string[]
  incremental: boolean
  lastUid: number
  backfilled?: number
}

export interface SyncReport {
  folder: string
  totalInMailbox: number
  fetched: number
  added: number
  updated: number
  skipped: number
  errors: string[]
  /** Non-error explanations (e.g. flag ops auto-cleared as already applied / gone). */
  notices?: string[]
  incremental?: boolean
  lastUid?: number
  flagsChanged?: number
  labelSyncSupported?: boolean | null
  folders: FolderSyncReport[]
  /** Older mail backfilled after syncLimit was raised. */
  backfilled?: number
}

/** Startup data-aging scan: orphan/missing vault files, backup load. */
export interface VaultHealth {
  orphanMd: number
  missingMdHealed: number
  missingAttachments: number
  indexFromBackup: boolean
  settingsMissing?: boolean
  warnings: string[]
}

export interface Bootstrap {
  account: Contact
  folders: FolderInfo[]
  labels: LabelInfo[]
  contacts: Contact[]
  app: AppInfo
  vaultHealth?: VaultHealth
}

export interface ImportEmlResult {
  added: number
  updated: number
  skipped: number
  warnings: string[]
}

export interface BulkResult {
  updated: number
  deleted: string[]
  serverMoved?: number
  errors?: string[]
  /** Server-sync (IMAP) failures, separate from local errors. */
  syncErrors?: string[]
  /** Move-to-folder: target was unsynced and has been added + synced. */
  addedToSync?: boolean
  targetPath?: string | null
}

export interface DraftRequest {
  id?: string | null
  to: string[]
  cc?: string[]
  bcc?: string[]
  subject: string
  bodyMd: string
  replyToThreadId?: string | null
  attachmentIds?: string[]
}

export interface SendRequest extends DraftRequest {
  replyToEmailId?: string | null
  draftId?: string | null
}

export type ThreadView = 'all' | 'unread' | 'starred' | 'attachments'
/** Conversation grouping vs one row per message. */
export type DisplayMode = 'thread' | 'single'
export type SortMode = 'newest' | 'oldest' | 'sender' | 'unread'
export type LayoutMode = 'list' | 'grid'
export type CategoryFilter = 'all' | 'primary' | 'updates' | 'social'
export type ComposeMode = 'new' | 'reply' | 'replyAll' | 'forward' | 'draft'

export interface ThreadQueryParams {
  folder: string
  label?: string | null
  q?: string
  view?: ThreadView
  sort?: SortMode
  category?: CategoryFilter | string
  limit?: number
  cursor?: string | null
  offset?: number
  mode?: DisplayMode
}

export type BulkAction =
  | 'markRead'
  | 'markUnread'
  | 'star'
  | 'unstar'
  | 'important'
  | 'unimportant'
  | 'addLabel'
  | 'removeLabel'
  | 'archive'
  | 'trash'
  | 'junk'
  | 'inbox'
  | 'delete'
