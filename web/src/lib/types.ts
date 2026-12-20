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
  bodyMd: string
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
  cover: string | null
  category: string
  emailIds: string[]
  draft: boolean
  unread: boolean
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

export interface SyncReport {
  folder: string
  totalInMailbox: number
  fetched: number
  added: number
  updated: number
  skipped: number
  errors: string[]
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
