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
  rawSha256?: string | null
  rawSize?: number | null
  calendar?: CalendarInvite | null
  auth?: AuthResults | null
  bodyMd: string
}

export interface ForwardOriginalRequest {
  to: string[]
  cc?: string[]
  note?: string
}

export interface ThreadSummary {
  id: string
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
  draft: boolean
  unread: boolean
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
  unread: number
  total: number
}

export interface LabelInfo {
  id: string
  name: string
  color: string
  total: number
  unread: number
}

export interface LabelDeleteResult {
  id: string
  affectedEmails: number
  affectedThreads: number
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
  syncLimit: number
  autoSync: boolean
  smtpHost: string
  smtpPort: number
  smtpSecurity: MailSecurity | string
  imapConfigured: boolean
  smtpConfigured: boolean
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
  syncLimit: number
  autoSync: boolean
  smtpHost: string
  smtpPort: number
  smtpSecurity: string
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

export interface SyncStatus {
  enabled: boolean
  state: 'disabled' | 'connecting' | 'idle' | 'syncing' | 'backoff' | 'error' | string
  folder: string
  lastSyncAt: string | null
  lastAdded: number
  lastError: string | null
}

export interface SyncReport {
  folder: string
  totalInMailbox: number
  fetched: number
  added: number
  updated: number
  skipped: number
  errors: string[]
  incremental?: boolean
  lastUid?: number
}

export interface Bootstrap {
  account: Contact
  folders: FolderInfo[]
  labels: LabelInfo[]
  contacts: Contact[]
  app: AppInfo
}

export interface BulkResult {
  updated: number
  deleted: string[]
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
