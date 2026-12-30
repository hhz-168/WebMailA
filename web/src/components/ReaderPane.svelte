<script lang="ts">
  import {
    Archive,
    CalendarDays,
    Check,
    Clock,
    ChevronDown,
    ChevronLeft,
    ChevronUp,
    Copy,
    Download,
    Flag,
    Forward,
    Inbox,
    Mail,
    MailOpen,
    MapPin,
    Paperclip,
    Pencil,
    Send,
    ShieldAlert,
    Reply,
    ReplyAll,
    RotateCcw,
    RotateCw,
    Search,
    Star,
    Trash2,
    Users,
    X
  } from '@lucide/svelte'
  import Avatar from './Avatar.svelte'
  import MarkdownView from './MarkdownView.svelte'
  import AttachmentCard from './AttachmentCard.svelte'
  import type { AppInfo, Attachment, AuthResults, BulkAction, CalendarInvite, Email, LabelInfo, ThreadDetail, ThreadSummary } from '@/lib/types'
  import {
    KEYBOARD_HINTS,
    contactLabel,
    contactName,
    firstName,
    folderLabel,
    formatFullDate,
    highlightParts,
    formatInviteWhen,
    formatShortDate,
    previewText
  } from '@/lib/format'
  import { api, attachmentUrl, copyText, ApiError } from '@/lib/api'
  import { ATTACHMENT_CHIP_LIMIT, collapsedAttachments, visibleAttachments } from '@/lib/attachments'
  import { readerViewState, setReaderViewPref, type ReaderView } from '@/lib/readerView.svelte'
  import { densityState } from '@/lib/density.svelte'
  import { displayModeState } from '@/lib/displayMode.svelte'
  import { threadQuickActions } from '@/lib/actions'
  import { safeLabelColor } from '@/lib/labels'
  import { pushToast } from '@/lib/toast.svelte'
  import { isImeComposing } from '@/lib/ime'
  import { buildHtmlSrcdoc, countRemoteImages } from '@/lib/htmlView'
  import { countBodySearchHits, parseSearchHighlightTerms } from '@/lib/searchHighlight'
  import {
    countRemoteImagesInMarkdown,
    decideRemoteImages,
    normalizeSafeImageSender
  } from '@/lib/remoteImages'
  import {
    ensureRemoteImageSettings,
    remoteImageState,
    saveSafeImageSenders
  } from '@/lib/remoteImages.svelte'
  import { modalTrap } from '@/lib/modal'
  import { confirmDialog } from '@/lib/confirm.svelte'

  interface Props {
    thread: ThreadDetail | null
    summary: ThreadSummary | null
    loading: boolean
    labels: LabelInfo[]
    appInfo: AppInfo | null
    accountEmail: string
    accountName: string
    onReply: (email: Email) => void
    onReplyAll: (email: Email) => void
    onForward: (email: Email) => void
    onEditDraft: (email: Email) => void
    onToggleStar: (summary: ThreadSummary) => void
    onToggleImportant: (summary: ThreadSummary) => void
    onQuickAction: (summary: ThreadSummary, action: BulkAction) => void
    onRemoveLabel: (summary: ThreadSummary, labelId: string) => void
    onViewAttachment: (emailId: string, attachment: Attachment) => void
    onOpenOffice: (emailId: string, attachment: Attachment, mode: 'edit' | 'view') => void
    onDownload: (emailId: string, attachment: Attachment) => void
    onBack: () => void
    busy?: boolean
    onCompose: () => void
    /** Active search query; body hits highlight with prev/next nav. */
    searchQuery?: string
  }

  let {
    thread,
    summary,
    loading,
    labels,
    appInfo,
    accountEmail,
    accountName,
    onReply,
    onReplyAll,
    onForward,
    onEditDraft,
    onToggleStar,
    onToggleImportant,
    onQuickAction,
    onRemoveLabel,
    onViewAttachment,
    onOpenOffice,
    onDownload,
    onBack,
    busy = false,
    onCompose,
    searchQuery = ''
  }: Props = $props()

  let expandedIds = $state<Set<string>>(new Set())
  // Older thread messages collapse into a single summary row
  // (Gmail-style stack) instead of one card per message; the row
  // expands to the per-message list and folds back the same way.
  let showOlder = $state(false)
  let detailIds = $state<Set<string>>(new Set())
  let tab = $state<'message' | 'markdown'>('message')
  let scrollEl: HTMLDivElement | undefined = $state()
  let markdownText = $state('')
  let markdownLoading = $state(false)
  let markdownError = $state('')
  let markdownAttemptedId = $state<string | null>(null)
  let copiedRaw = $state(false)
  let copyTimer: ReturnType<typeof setTimeout> | undefined

  let lastThreadId: string | null = null
  let lastLatestId: string | null = null
  let lastScrollThreadId: string | null = null
  let markdownSeq = 0

  const messages = $derived(thread?.messages ?? [])
  const latest = $derived(messages.length > 0 ? messages[messages.length - 1] : null)
  const latestFolder = $derived(latest?.folder ?? summary?.latestFolder ?? 'inbox')
  const qa = $derived(
    threadQuickActions(messages.length > 0 ? messages.map((m) => m.folder) : latestFolder)
  )
  const busyTitle = '上一項操作處理中，請稍候'
  const olderMessages = $derived(messages.slice(0, -1))
  // One older message keeps its own collapsed card (a group row
  // would just add a click); two or more fold into one row.
  const groupOlder = $derived(olderMessages.length >= 2)
  const olderUnread = $derived(olderMessages.filter((m) => !m.read).length)
  // Inline body images (cid: etc.) are not repeated as chips, and
  // every attachment count follows the same visible set.
  function visibleAtts(msg: Email): Attachment[] {
    return visibleAttachments(msg.attachments, htmlById[msg.id] ?? '', bodyOverrideById[msg.id] ?? msg.bodyMd)
  }
  const olderAttachments = $derived(
    olderMessages.reduce((n, m) => n + visibleAttachments(m.attachments, '', m.bodyMd).length, 0)
  )
  let expandedAttIds = $state<Set<string>>(new Set())
  function toggleAttExpanded(id: string) {
    const next = new Set(expandedAttIds)
    if (next.has(id)) next.delete(id)
    else next.add(id)
    expandedAttIds = next
  }
  let zipBusyId = $state<string | null>(null)
  async function downloadAllAttachments(msg: Email) {
    const atts = visibleAtts(msg)
    if (atts.length === 0 || zipBusyId) return
    const totalBytes = atts.reduce((n, a) => n + a.size, 0)
    if (totalBytes > 100 * 1024 * 1024) {
      const ok = await confirmDialog({
        title: '附件總大小較大',
        message: `${atts.length} 個附件共約 ${Math.round(totalBytes / 1024 / 1024)} MB，打包 ZIP 需要先全部下載到瀏覽器記憶體。確定繼續？`,
        confirmLabel: '打包下載'
      })
      if (!ok) return
    }
    zipBusyId = msg.id
    try {
      const { default: JSZip } = await import('jszip')
      const zip = new JSZip()
      const used = new Set<string>()
      for (const att of atts) {
        const res = await fetch(attachmentUrl(msg.id, att.id, true))
        if (!res.ok) throw new Error(`下載 ${att.name} 失敗（HTTP ${res.status}）`)
        let name = att.name || att.id
        if (used.has(name)) {
          const dot = name.lastIndexOf('.')
          let i = 2
          let candidate = name
          while (used.has(candidate)) {
            candidate = dot > 0 ? `${name.slice(0, dot)} (${i})${name.slice(dot)}` : `${name} (${i})`
            i += 1
          }
          name = candidate
        }
        used.add(name)
        zip.file(name, await res.blob())
      }
      const blob = await zip.generateAsync({ type: 'blob' })
      const url = URL.createObjectURL(blob)
      const a = document.createElement('a')
      a.href = url
      a.download = `${(msg.subject || '附件').slice(0, 60)}-附件.zip`
      a.click()
      setTimeout(() => URL.revokeObjectURL(url), 4000)
      pushToast(`已打包下載 ${atts.length} 個附件`, 'success')
    } catch (err) {
      pushToast('打包下載失敗', 'error', (err as Error).message)
    } finally {
      zipBusyId = null
    }
  }
  const olderRange = $derived(
    olderMessages.length > 0
      ? `${formatShortDate(olderMessages[0].date)} – ${formatShortDate(olderMessages[olderMessages.length - 1].date)}`
      : ''
  )

  $effect(() => {
    const id = thread?.id ?? null
    const msgs = thread?.messages ?? []
    const latestId = msgs.length > 0 ? msgs[msgs.length - 1].id : null
    if (id !== lastThreadId) {
      lastThreadId = id
      lastLatestId = latestId
      expandedIds = new Set(latestId ? [latestId] : [])
      showOlder = false
      detailIds = new Set()
      tab = 'message'
      markdownText = ''
      markdownError = ''
      markdownAttemptedId = null
      markdownLoading = false
      markdownSeq += 1
      copiedRaw = false
      if (copyTimer) clearTimeout(copyTimer)
    } else if (latestId && latestId !== lastLatestId) {
      lastLatestId = latestId
      expandedIds = new Set([...expandedIds, latestId])
    }
  })

  // Only jump to the top when the user actually opens a different conversation.
  $effect(() => {
    const id = thread?.id ?? null
    if (id !== lastScrollThreadId) {
      lastScrollThreadId = id
      if (scrollEl) scrollEl.scrollTop = 0
    }
  })

  // Load raw Markdown lazily, only when the user actually opens the Markdown tab.
  // One attempt per email: a failed (or empty) load must not retrigger
  // itself forever — the error pane's retry button is the way back in.
  $effect(() => {
    if (tab !== 'markdown') return
    const target = latest
    if (!target) return
    if (markdownAttemptedId === target.id) return
    void loadMarkdown(target.id)
  })

  async function loadMarkdown(emailId: string) {
    const seq = ++markdownSeq
    markdownAttemptedId = emailId
    markdownLoading = true
    markdownError = ''
    try {
      const text = await api.emailMarkdown(emailId)
      if (seq !== markdownSeq) return
      markdownText = text
    } catch (err) {
      if (seq !== markdownSeq) return
      markdownError = (err as Error).message || '無法讀取 Markdown 原始檔'
    } finally {
      if (seq === markdownSeq) markdownLoading = false
    }
  }

  function toggleExpanded(id: string) {
    const next = new Set(expandedIds)
    if (next.has(id)) next.delete(id)
    else next.add(id)
    expandedIds = next
  }

  function expand(id: string) {
    if (!expandedIds.has(id)) {
      expandedIds = new Set([...expandedIds, id])
    }
  }

  function toggleDetails(id: string) {
    const next = new Set(detailIds)
    if (next.has(id)) next.delete(id)
    else next.add(id)
    detailIds = next
  }

  function isMe(email: string): boolean {
    return email.toLowerCase() === accountEmail.toLowerCase()
  }

  function labelMeta(id: string): { id: string; name: string; color: string } {
    const found = labels.find((l) => l.id === id)
    return found ? { id: found.id, name: found.name, color: found.color } : { id, name: id, color: '#1e5b48' }
  }

  function joinedRecipients(list: Email['to']): string {
    if (!list || list.length === 0) return '（無）'
    return list.map((c) => contactName(c)).join('、')
  }

  function rawPath(email: Email | null): string {
    if (!email) return ''
    return `vault/mail/${email.folder}/${email.id}.md`
  }

  async function copyRaw() {
    if (!markdownText) return
    const ok = await copyText(markdownText)
    if (ok) {
      copiedRaw = true
      pushToast('已複製 Markdown 原始檔', 'success')
      if (copyTimer) clearTimeout(copyTimer)
      copyTimer = setTimeout(() => (copiedRaw = false), 1800)
    } else {
      pushToast('無法存取剪貼簿', 'error')
    }
  }

  function reloadMarkdown() {
    if (latest) void loadMarkdown(latest.id)
  }

  // Original .eml lives on the mail server; only IMAP-synced mail can re-fetch it.
  function hasOriginal(email: Email): boolean {
    return Boolean(email.imapUid || email.messageId)
  }

  // ---- Original-HTML / Markdown reader view ----
  // HTML is the default presentation layer (faithful layout for
  // people); Markdown is the hidden data layer search/AI consume
  // and stays one toggle away. A stored choice is respected.
  // Plain-text mail has no HTML part and always shows Markdown.
  const readerView = $derived(readerViewState.view)
  let htmlById = $state<Record<string, string>>({})
  // Cap cached HTML bodies (each can be ~2MB): keep the 8 most
  // recent; older messages refetch on reopen.
  const HTML_CACHE_MAX = 8
  let htmlCacheOrder: string[] = []
  function cacheHtml(id: string, html: string) {
    htmlCacheOrder = [...htmlCacheOrder.filter((x) => x !== id), id]
    const next = { ...htmlById, [id]: html }
    while (htmlCacheOrder.length > HTML_CACHE_MAX) {
      const evict = htmlCacheOrder.shift()
      if (evict && evict !== id) delete next[evict]
    }
    htmlById = next
  }
  // Memoized srcdoc: rebuilding the sanitized document on every
  // re-render (scroll, selection) is wasted DOM parsing.
  const srcdocCache = new Map<string, string>()
  function htmlSrcdoc(msg: Email): string {
    const html = htmlById[msg.id] ?? ''
    const load = remoteDecision(msg).load
    const key = `${msg.id}|${load}|${html.length}|${msg.attachments.map((a) => a.id).join(',')}|${bodyTerms.join('\u0001')}`
    const hit = srcdocCache.get(key)
    if (hit) return hit
    const built = buildHtmlSrcdoc(html, {
      emailId: msg.id,
      attachments: msg.attachments,
      loadRemoteImages: load,
      searchTerms: bodyTerms
    })
    if (srcdocCache.size > 16) srcdocCache.clear()
    srcdocCache.set(key, built)
    return built
  }
  let bodyOverrideById = $state<Record<string, string>>({})
  let htmlLoadingId = $state<string | null>(null)
  let htmlErrorById = $state<Record<string, string>>({})
  // Per-message 顯示圖片 (once, this session). Shared by the HTML
  // and Markdown views so both load/block identically; safe
  // senders / global mode come from remoteImageState (settings).
  let shownOnceIds = $state<Set<string>>(new Set())
  let trustingSenderId = $state<string | null>(null)

  function remoteDecision(msg: Email) {
    return decideRemoteImages({
      mode: remoteImageState.mode,
      safeSenders: remoteImageState.safeSenders,
      fromEmail: msg.from.email,
      folder: msg.folder,
      shownOnce: shownOnceIds.has(msg.id),
      authFailed: authHasFail(msg.auth)
    })
  }

  function remoteCountFor(msg: Email): number {
    return Math.max(
      htmlById[msg.id] ? countRemoteImages(htmlById[msg.id]) : 0,
      countRemoteImagesInMarkdown(bodyOverrideById[msg.id] ?? msg.bodyMd)
    )
  }

  function showRemoteOnce(msg: Email) {
    shownOnceIds = new Set([...shownOnceIds, msg.id])
  }

  async function trustSenderImages(msg: Email) {
    const entry = normalizeSafeImageSender(msg.from.email)
    if (!entry || trustingSenderId) return
    if (authHasFail(msg.auth)) {
      const ok = await confirmDialog({
        title: '寄件人驗證失敗',
        message:
          '這封信的 DKIM/SPF/DMARC 驗證有失敗紀錄，寄件人地址可能被冒用。仍要把此地址加入安全寄件人、之後自動載入其遠端圖片嗎？',
        confirmLabel: '仍要信任',
        danger: true
      })
      if (!ok) return
    }
    trustingSenderId = msg.id
    try {
      await ensureRemoteImageSettings()
      if (!remoteImageState.safeSenders.includes(entry)) {
        await saveSafeImageSenders([...remoteImageState.safeSenders, entry])
      }
      pushToast(`之後將一律顯示 ${entry} 的圖片`, 'success')
    } catch (err) {
      pushToast((err as Error).message || '儲存安全寄件人失敗', 'error')
    } finally {
      trustingSenderId = null
    }
  }

  $effect(() => {
    void ensureRemoteImageSettings()
  })
  // Confirmed plain-text (server said no HTML part): hide the
  // toggle and stop auto-fetching for this message.
  let noHtmlIds = $state<Set<string>>(new Set())

  function canShowHtml(email: Email): boolean {
    return !noHtmlIds.has(email.id) && Boolean(email.hasHtml || hasOriginal(email))
  }

  // The HTML/Markdown switch lives once in the subject row (not a
  // row per message body); it targets the first expanded message
  // that actually has an HTML part. The preference itself is global.
  const viewToggleMsg = $derived(
    messages.find((m) => expandedIds.has(m.id) && canShowHtml(m)) ?? null
  )

  function setReaderView(view: ReaderView, email: Email) {
    setReaderViewPref(view)
    if (view === 'html') void ensureHtml(email)
  }

  function retryHtml(email: Email) {
    htmlErrorById = { ...htmlErrorById, [email.id]: '' }
    void ensureHtml(email)
  }

  async function ensureHtml(email: Email) {
    if (htmlById[email.id] || htmlLoadingId === email.id) return
    htmlLoadingId = email.id
    htmlErrorById = { ...htmlErrorById, [email.id]: '' }
    try {
      const result = await api.emailHtml(email.id)
      cacheHtml(email.id, result.html)
      // Backfill re-converts the Markdown body too; show it at once.
      if (result.bodyMd && result.bodyMd !== email.bodyMd) {
        bodyOverrideById = { ...bodyOverrideById, [email.id]: result.bodyMd }
      }
    } catch (err) {
      if (err instanceof ApiError && err.status === 404) {
        // No HTML part (plain-text mail): Markdown is the only
        // view; no error banner, no toggle, no retry loop.
        noHtmlIds = new Set([...noHtmlIds, email.id])
      } else {
        htmlErrorById = {
          ...htmlErrorById,
          [email.id]: (err as Error).message || '無法取得原始 HTML'
        }
      }
    } finally {
      if (htmlLoadingId === email.id) htmlLoadingId = null
    }
  }

  // Default/preference = HTML: fetch (and backfill old mail) for
  // expanded messages as they open, without waiting for a toggle.
  $effect(() => {
    if (readerView !== 'html') return
    for (const msg of messages) {
      if (expandedIds.has(msg.id) && canShowHtml(msg) && !htmlById[msg.id] && !htmlErrorById[msg.id]) {
        void ensureHtml(msg)
      }
    }
  })

  let emlBusyId = $state<string | null>(null)
  async function downloadOriginal(email: Email) {
    if (emlBusyId) return
    emlBusyId = email.id
    try {
      await api.downloadEml(email.id)
      pushToast('已下載原始郵件 (.eml)', 'success')
    } catch (err) {
      pushToast((err as Error).message || '下載原始郵件失敗', 'error')
    } finally {
      emlBusyId = null
    }
  }

  let forwardTarget = $state<Email | null>(null)
  let forwardTo = $state('')
  let forwardCc = $state('')
  let forwardNote = $state('')
  let forwardBusy = $state(false)

  function openForwardOriginal(email: Email) {
    forwardTarget = email
    forwardTo = ''
    forwardCc = ''
    forwardNote = ''
  }

  function splitRecipients(value: string): string[] {
    return value
      .split(/[,;，；\n]+/)
      .map((s) => s.trim())
      .filter(Boolean)
  }

  async function submitForwardOriginal() {
    if (!forwardTarget || forwardBusy) return
    const to = splitRecipients(forwardTo)
    if (to.length === 0) {
      pushToast('請至少填寫一位收件人', 'error')
      return
    }
    forwardBusy = true
    try {
      const result = await api.forwardOriginal(forwardTarget.id, {
        to,
        cc: splitRecipients(forwardCc),
        note: forwardNote.trim()
      })
      if (result.delivered === false) {
        // Saved locally but not actually sent (e.g. SMTP unconfigured):
        // say so and keep the dialog open for a retry.
        pushToast('轉寄未寄出', 'error', '郵件未實際寄出，請檢查 SMTP 設定後再試一次')
        return
      }
      pushToast('已轉寄原始郵件', 'success')
      forwardTarget = null
    } catch (err) {
      pushToast((err as Error).message || '轉寄原文失敗', 'error')
    } finally {
      forwardBusy = false
    }
  }

  // ---- Calendar invite card + RSVP ----
  let rsvpBusyId = $state<string | null>(null)
  let rsvpLocal = $state<Record<string, string>>({})

  function inviteRsvp(email: Email): string | null {
    return rsvpLocal[email.id] ?? email.calendar?.rsvp ?? null
  }

  function canRsvp(email: Email): boolean {
    const inv = email.calendar
    if (!inv || inv.method.toUpperCase() !== 'REQUEST') return false
    if (inv.status.toUpperCase() === 'CANCELLED' || inv.superseded) return false
    const organizer = inv.organizer?.email ?? email.from.email
    return !isMe(organizer)
  }

  async function submitRsvp(email: Email, response: 'accepted' | 'tentative' | 'declined') {
    if (rsvpBusyId) return
    rsvpBusyId = email.id
    try {
      const result = await api.rsvp(email.id, response)
      if (result.delivered === false) {
        // Not actually sent: do not mark the invite as answered.
        pushToast('回覆未寄出', 'error', '邀請回覆未實際寄出，請檢查 SMTP 設定後再試一次')
        return
      }
      rsvpLocal = { ...rsvpLocal, [email.id]: response }
      const label = response === 'accepted' ? '接受' : response === 'tentative' ? '暫定' : '拒絕'
      pushToast(`已回覆${label}邀請`, 'success')
    } catch (err) {
      pushToast((err as Error).message || '回覆邀請失敗', 'error')
    } finally {
      rsvpBusyId = null
    }
  }

  function partstatLabel(partstat: string): string {
    switch (partstat.toUpperCase()) {
      case 'ACCEPTED':
        return '已接受'
      case 'TENTATIVE':
        return '暫定'
      case 'DECLINED':
        return '已拒絕'
      case 'DELEGATED':
        return '已委派'
      default:
        return '未回覆'
    }
  }

  function attendeePartstat(email: Email, attendeeEmail: string, fallback: string): string {
    if (isMe(attendeeEmail)) {
      const rsvp = inviteRsvp(email)
      if (rsvp === 'accepted') return 'ACCEPTED'
      if (rsvp === 'tentative') return 'TENTATIVE'
      if (rsvp === 'declined') return 'DECLINED'
    }
    return fallback
  }

  // ---- DKIM/SPF/DMARC badges ----
  interface AuthBadge {
    label: string
    result: string
    domain: string
    tone: 'pass' | 'fail' | 'warn' | 'none'
    title: string
  }

  function authBadges(auth: AuthResults | null | undefined): AuthBadge[] {
    if (!auth) return []
    const badges: AuthBadge[] = []
    const push = (label: string, entry: { result: string; domain?: string | null } | null | undefined) => {
      if (!entry) return
      const result = entry.result.toLowerCase()
      const tone = result === 'pass' ? 'pass' : result === 'fail' ? 'fail' : result === 'none' ? 'none' : 'warn'
      badges.push({
        label,
        result,
        domain: entry.domain ?? '',
        tone,
        title: `${label} ${result}${entry.domain ? `（${entry.domain}）` : ''} — 伺服器驗證結果`
      })
    }
    push('DKIM', auth.dkim)
    push('SPF', auth.spf)
    push('DMARC', auth.dmarc)
    if (badges.length === 0 && auth.dkimSigned) {
      badges.push({
        label: 'DKIM',
        result: '已簽章（未驗證）',
        domain: auth.dkimDomain ?? '',
        tone: 'none',
        title: `這封信帶有 DKIM 簽章${auth.dkimDomain ? `（${auth.dkimDomain}）` : ''}，但伺服器沒有提供驗證結果，不代表通過`
      })
    }
    return badges
  }

  function authHasFail(auth: AuthResults | null | undefined): boolean {
    if (!auth) return false
    return [auth.dkim, auth.spf, auth.dmarc].some((e) => e?.result.toLowerCase() === 'fail')
  }

  // ---- Search highlighting + hit navigation ----
  // Body terms highlight in both views (Markdown marks in this DOM,
  // HTML marks inside the sandboxed iframe, driven by postMessage).
  // The sequence spans every message in the thread: expanded
  // messages contribute their rendered marks, collapsed ones an
  // estimated count from their Markdown body — navigating onto a
  // collapsed hit expands that message first.
  const searchTerms = $derived(parseSearchHighlightTerms(searchQuery))
  const bodyTerms = $derived(searchTerms.body)
  let currentHit = $state(-1)
  let hitTotal = $state(0)
  let hitKey = ''
  let hitAutoGo = false

  type HitUnit =
    | { kind: 'mark'; msgId: string; el: HTMLElement }
    | { kind: 'iframe'; msgId: string; el: HTMLIFrameElement; local: number }
    | { kind: 'collapsed'; msgId: string }

  function isRendered(msg: Email, idx: number): boolean {
    const isLatest = idx === messages.length - 1
    return expandedIds.has(msg.id) && (isLatest || !groupOlder || showOlder)
  }

  function buildHitSequence(): HitUnit[] {
    if (bodyTerms.length === 0 || !scrollEl) return []
    const rendered = new Map<string, HitUnit[]>()
    scrollEl
      .querySelectorAll<HTMLElement>('mark.search-hit, iframe.html-view-frame')
      .forEach((el) => {
        const msgId = el.closest<HTMLElement>('[data-msg-id]')?.dataset.msgId ?? ''
        if (!msgId) return
        const list = rendered.get(msgId) ?? []
        if (el.tagName === 'IFRAME') {
          const frame = el as HTMLIFrameElement
          const count = Number(frame.dataset.searchHitCount ?? 0)
          for (let local = 0; local < count; local += 1) {
            list.push({ kind: 'iframe', msgId, el: frame, local })
          }
        } else {
          list.push({ kind: 'mark', msgId, el })
        }
        rendered.set(msgId, list)
      })
    const sequence: HitUnit[] = []
    messages.forEach((msg, idx) => {
      if (isRendered(msg, idx)) {
        sequence.push(...(rendered.get(msg.id) ?? []))
      } else {
        const estimate = countBodySearchHits(bodyOverrideById[msg.id] ?? msg.bodyMd, bodyTerms)
        for (let i = 0; i < estimate; i += 1) sequence.push({ kind: 'collapsed', msgId: msg.id })
      }
    })
    return sequence
  }

  function postHitToFrame(frame: HTMLIFrameElement, local: number, scroll: boolean) {
    frame.contentWindow?.postMessage(
      { type: 'webmaila-search-hit', index: local, scroll },
      '*'
    )
  }

  function applyCurrentHit(scroll: boolean) {
    const sequence = buildHitSequence()
    hitTotal = sequence.length
    if (sequence.length === 0) {
      currentHit = -1
      return
    }
    if (currentHit < 0) currentHit = 0
    if (currentHit >= sequence.length) currentHit = sequence.length - 1
    const unit = sequence[currentHit]
    if (unit.kind === 'collapsed') {
      // Expand the message holding this hit, then land on its first
      // rendered mark once the DOM settles.
      const targetMsgId = unit.msgId
      showOlder = true
      expandedIds = new Set([...expandedIds, targetMsgId])
      requestAnimationFrame(() => {
        setTimeout(() => {
          const next = buildHitSequence()
          hitTotal = next.length
          const landed = next.findIndex((u) => u.msgId === targetMsgId && u.kind !== 'collapsed')
          if (landed >= 0) currentHit = landed
          applyCurrentHit(true)
        }, 30)
      })
      return
    }
    scrollEl
      ?.querySelectorAll('mark.search-hit.current')
      .forEach((m) => m.classList.remove('current'))
    scrollEl
      ?.querySelectorAll<HTMLIFrameElement>('iframe.html-view-frame')
      .forEach((frame) => postHitToFrame(frame, -1, false))
    if (unit.kind === 'mark') {
      unit.el.classList.add('current')
      if (scroll) unit.el.scrollIntoView({ block: 'center', behavior: 'smooth' })
    } else {
      if (scroll) unit.el.scrollIntoView({ block: 'center', behavior: 'smooth' })
      postHitToFrame(unit.el, unit.local, scroll)
    }
  }

  function goHit(delta: number) {
    if (hitTotal === 0) return
    currentHit = (currentHit + delta + hitTotal) % hitTotal
    applyCurrentHit(true)
  }

  function htmlHitCount(msg: Email): number {
    if (bodyTerms.length === 0) return 0
    return (htmlSrcdoc(msg).match(/data-search-hit="true"/g) ?? []).length
  }

  // Refresh totals after renders that change the marks (thread,
  // query, view toggle, expand/collapse, HTML arriving). A new
  // thread+query jumps to the first hit, like GitNoteA search.
  $effect(() => {
    const key = `${thread?.id ?? ''}|${searchQuery}`
    void readerView
    void expandedIds
    void showOlder
    void htmlById
    void tab
    if (key !== hitKey) {
      hitKey = key
      currentHit = bodyTerms.length > 0 ? 0 : -1
      hitAutoGo = bodyTerms.length > 0
    }
    if (bodyTerms.length === 0) {
      hitTotal = 0
      currentHit = -1
      hitAutoGo = false
      return
    }
    const raf = requestAnimationFrame(() => {
      setTimeout(() => {
        const sequence = buildHitSequence()
        hitTotal = sequence.length
        if (hitAutoGo && sequence.length > 0) {
          hitAutoGo = false
          applyCurrentHit(true)
        } else if (currentHit >= 0) {
          applyCurrentHit(false)
        }
      }, 30)
    })
    return () => cancelAnimationFrame(raf)
  })

</script>

<section class="reader" aria-label="閱讀窗格">
  <div class="reader-bar">
    <button type="button" class="icon-btn reader-back" onclick={onBack} title="回到郵件列表（Esc）" aria-label="回到郵件列表">
      <ChevronLeft size={19} />
    </button>
    <div class="reader-crumb">
      <span class="crumb-folder" title={folderLabel(latestFolder)}>{folderLabel(latestFolder)}</span>
      {#if displayModeState.mode === 'single' && summary}
        <span class="crumb-sep">/</span>
        <span class="crumb-thread">單封郵件</span>
      {:else if messages.length > 1}
        <span class="crumb-sep">/</span>
        <span class="crumb-thread">{messages.length} 封對話</span>
      {:else if summary}
        <span class="crumb-sep">/</span>
        <span class="crumb-thread">對話</span>
      {/if}
    </div>

    {#if thread}
      <div class="reader-tabs" role="tablist" aria-label="閱讀模式">
        <button
          type="button"
          role="tab"
          aria-selected={tab === 'message'}
          class:active={tab === 'message'}
          onclick={() => (tab = 'message')}
        >
          <Mail size={14} strokeWidth={2.1} />
          信件
        </button>
        <button
          type="button"
          role="tab"
          aria-selected={tab === 'markdown'}
          class:active={tab === 'markdown'}
          onclick={() => (tab = 'markdown')}
          title="查看磁碟上的 Markdown 原始檔"
        >
          <span class="md-tab-mark">.md</span>
          Markdown
        </button>
      </div>
    {/if}

    <div class="reader-actions">
      {#if summary}
        {#if qa.canStar}
          <button
            type="button"
            class="icon-btn"
            class:is-starred={summary.starred}
            disabled={busy}
            onclick={() => onToggleStar(summary)}
            title={busy ? busyTitle : summary.starred ? '移除星號' : '加上星號 (S)'}
            aria-label={summary.starred ? '移除星號' : '加上星號'}
            aria-pressed={summary.starred}
          >
            <Star size={17} strokeWidth={2} fill={summary.starred ? 'currentColor' : 'none'} />
          </button>
          <button
            type="button"
            class="icon-btn"
            class:is-important={summary.important}
            disabled={busy}
            onclick={() => onToggleImportant(summary)}
            title={busy ? busyTitle : summary.important ? '取消重要標記' : '標示為重要'}
            aria-label={summary.important ? '取消重要標記' : '標示為重要'}
            aria-pressed={summary.important}
          >
            <Flag size={16} strokeWidth={2} fill={summary.important ? 'currentColor' : 'none'} />
          </button>
        {/if}
        {#if qa.canMarkReadToggle}
          <button
            type="button"
            class="icon-btn"
            disabled={busy}
            onclick={() => onQuickAction(summary, summary.unread ? 'markRead' : 'markUnread')}
            title={busy ? busyTitle : summary.unread ? '標示為已讀' : '標示為未讀 (U)'}
            aria-label={summary.unread ? '標示為已讀' : '標示為未讀'}
          >
            {#if summary.unread}
              <MailOpen size={16} />
            {:else}
              <Mail size={16} />
            {/if}
          </button>
        {/if}
        {#if qa.archiveAction}
          <button
            type="button"
            class="icon-btn"
            disabled={busy}
            onclick={() => onQuickAction(summary, qa.archiveAction!)}
            title={busy ? busyTitle : `${qa.archiveLabel}${qa.archiveAction === 'archive' ? ' (E)' : ''}`}
            aria-label={qa.archiveLabel}
          >
            {#if qa.archiveAction === 'inbox'}<RotateCcw size={16} />{:else}<Archive size={16} />{/if}
          </button>
        {/if}
        {#if qa.canJunk}
          <button
            type="button"
            class="icon-btn"
            disabled={busy}
            onclick={() => onQuickAction(summary, 'junk')}
            title={busy ? busyTitle : '回報為垃圾郵件'}
            aria-label="回報為垃圾郵件"
          >
            <ShieldAlert size={16} />
          </button>
        {/if}
        <button
          type="button"
          class="icon-btn"
          disabled={busy}
          onclick={() => onQuickAction(summary, qa.deleteAction)}
          title={busy ? busyTitle : `${qa.deleteLabel}${qa.deleteAction === 'trash' ? ' (#)' : ''}`}
          aria-label={qa.deleteLabel}
        >
          <Trash2 size={16} />
        </button>
      {/if}
    </div>
  </div>

  {#if loading && !thread}
    <div class="reader-skeleton" role="status" aria-label="正在載入郵件" aria-busy="true">
      <div class="skeleton skeleton-eyebrow"></div>
      <div class="skeleton skeleton-title"></div>
      <div class="skeleton skeleton-title short"></div>
      <div class="skeleton-meta">
        <div class="skeleton skeleton-avatar"></div>
        <div class="skeleton-lines">
          <div class="skeleton skeleton-line w-30"></div>
          <div class="skeleton skeleton-line w-50"></div>
        </div>
      </div>
      <div class="skeleton-body">
        <div class="skeleton skeleton-line"></div>
        <div class="skeleton skeleton-line"></div>
        <div class="skeleton skeleton-line w-80"></div>
        <div class="skeleton skeleton-line"></div>
        <div class="skeleton skeleton-line w-60"></div>
        <div class="skeleton skeleton-block"></div>
      </div>
    </div>
  {:else if !thread}
    <div class="reader-empty">
      <div class="empty-stage" aria-hidden="true">
        <span class="stage-ring ring-a"></span>
        <span class="stage-ring ring-b"></span>
        <div class="stage-sheet sheet-back">
          <span class="sheet-line w-60"></span>
          <span class="sheet-line w-40"></span>
          <span class="sheet-line w-50"></span>
        </div>
        <div class="stage-sheet sheet-front">
          <span class="sheet-stamp"><Inbox size={18} strokeWidth={1.9} /></span>
          <span class="sheet-line w-70"></span>
          <span class="sheet-line w-45"></span>
          <span class="sheet-line w-60"></span>
          <span class="sheet-dot"></span>
        </div>
        <span class="stage-chip chip-md">.md</span>
        <span class="stage-chip chip-office">OnlyOffice</span>
      </div>
      <h2>選一封郵件，<br />讓閱讀成為享受。</h2>
      <p>
        在左側挑選{displayModeState.mode === 'single' ? '郵件' : '對話'}開始閱讀。信件會以 Markdown 儲存在你的硬碟，插圖只在你看到時才載入，Office 附件可直接用 OnlyOffice 開啟。
      </p>
      <div class="empty-cta">
        <button type="button" class="btn btn-primary" onclick={onCompose}>
          <Pencil size={15} />
          撰寫新郵件
        </button>
      </div>
      <div class="shortcut-sheet" aria-label="鍵盤快捷鍵">
        {#each KEYBOARD_HINTS.slice(0, 6) as hint (hint.keys)}
          <div class="shortcut-row">
            <span class="kbd">{hint.keys}</span>
            <span>{hint.label}</span>
          </div>
        {/each}
      </div>
    </div>
  {:else if tab === 'markdown'}
    <div class="raw-view scroll-area">
      <div class="raw-inner">
        <div class="raw-card">
          <div class="raw-head">
            <div class="raw-head-left">
              <span class="raw-dots" aria-hidden="true"><i></i><i></i><i></i></span>
              <span class="raw-path">{rawPath(latest)}</span>
            </div>
            <div class="raw-head-actions">
              <button type="button" class="raw-mini-btn" onclick={reloadMarkdown} title="從磁碟重新載入" aria-label="從磁碟重新載入">
                <RotateCw size={13} class={markdownLoading ? 'spinning' : ''} />
              </button>
              <button type="button" class="raw-copy-btn" onclick={copyRaw} disabled={!markdownText}>
                {#if copiedRaw}
                  <Check size={13} strokeWidth={2.6} />
                  已複製
                {:else}
                  <Copy size={13} />
                  複製
                {/if}
              </button>
            </div>
          </div>
          {#if markdownLoading && !markdownText}
            <div class="raw-loading">
              <div class="skeleton skeleton-raw"></div>
              <div class="skeleton skeleton-raw w-70"></div>
              <div class="skeleton skeleton-raw w-85"></div>
              <div class="skeleton skeleton-raw w-55"></div>
            </div>
          {:else if markdownError}
            <div class="raw-error">
              <p>{markdownError}</p>
              <button type="button" class="btn btn-soft" onclick={reloadMarkdown}>重試</button>
            </div>
          {:else}
            <pre class="raw-pre"><code>{markdownText}</code></pre>
          {/if}
        </div>
        <p class="raw-note">
          這是你硬碟裡的原始 Markdown 檔。YAML front matter 記錄寄件人、日期、標籤、封面與附件；用任何編輯器或 Git 都能直接閱讀與備份。
        </p>
      </div>
    </div>
  {:else}
    <div class="reader-scroll scroll-area" bind:this={scrollEl}>
      <div class="reader-inner">
        <div class="reader-sticky-head">
        <header class="subject-block">
          <h1 class="thread-subject" title={thread.subject}>{#each highlightParts(thread.subject, searchQuery, 'subject') as part, i (i)}{#if part.hit}<mark class="hit">{part.text}</mark>{:else}{part.text}{/if}{/each}</h1>
          {#if summary}
            {#each summary.labels as lid (lid)}
              {@const lm = labelMeta(lid)}
              <span class="subject-label" style={`--tag-color:${safeLabelColor(lm.color)}`} title={`標籤：${lm.name}`}>
                <span class="subject-label-dot" style:background={safeLabelColor(lm.color)}></span>
                {lm.name}
                <button
                  type="button"
                  class="subject-label-remove"
                  disabled={busy}
                  title={`移除標籤「${lm.name}」`}
                  aria-label={`移除標籤「${lm.name}」`}
                  onclick={() => summary && onRemoveLabel(summary, lm.id)}
                >
                  <X size={10} strokeWidth={2.8} />
                </button>
              </span>
            {/each}
            {#if summary.draft}<span class="subject-chip draft">草稿</span>{/if}
            {#if summary.important}<span class="subject-chip important">重要</span>{/if}
          {/if}
          {#if messages.length > 1}
            <span class="subject-chip thread-count" title={`共 ${messages.length} 封郵件`}>{messages.length} 封</span>
          {/if}
          {#if viewToggleMsg}
            <div class="reader-view-toggle" role="tablist" aria-label="內文檢視方式">
              <button
                type="button"
                role="tab"
                aria-selected={readerView === 'html'}
                class:active={readerView === 'html'}
                title="以原始 HTML 顯示內文"
                onclick={() => viewToggleMsg && setReaderView('html', viewToggleMsg)}
              >HTML</button>
              <button
                type="button"
                role="tab"
                aria-selected={readerView === 'markdown'}
                class:active={readerView === 'markdown'}
                title="以 Markdown 顯示內文"
                onclick={() => viewToggleMsg && setReaderView('markdown', viewToggleMsg)}
              >Markdown</button>
            </div>
          {/if}
        </header>

        {#if bodyTerms.length > 0}
          <div class="search-hit-bar" role="status" aria-label="搜尋命中導覽">
            <Search size={14} strokeWidth={2.2} />
            {#if hitTotal > 0}
              <span class="search-hit-count">
                內文命中 {hitTotal} 處 · 第 {currentHit + 1} / {hitTotal} 處
              </span>
            {:else}
              <span class="search-hit-count">內文無命中（可能命中主旨、寄件人或附件名稱）</span>
            {/if}
            {#if summary?.searchMatchCounts && summary.searchMatchCounts.total > 0}
              <span
                class="search-hit-breakdown"
                title="搜尋結果列表的命中分計（符合搜尋的郵件）"
              >
                {[summary.searchMatchCounts.subject > 0 ? `主旨 ${summary.searchMatchCounts.subject}` : '', summary.searchMatchCounts.sender > 0 ? `寄件人 ${summary.searchMatchCounts.sender}` : '', summary.searchMatchCounts.body > 0 ? `內文 ${summary.searchMatchCounts.body}` : ''].filter(Boolean).join(' · ')}
              </span>
            {/if}
            <span class="search-hit-nav">
              <button
                type="button"
                disabled={hitTotal === 0}
                onclick={() => goHit(-1)}
                title="上一處命中"
                aria-label="上一處命中"
              >
                <ChevronUp size={15} />
                上一處
              </button>
              <button
                type="button"
                disabled={hitTotal === 0}
                onclick={() => goHit(1)}
                title="下一處命中"
                aria-label="下一處命中"
              >
                下一處
                <ChevronDown size={15} />
              </button>
            </span>
          </div>
        {/if}
        </div>

        <div class="messages">
          {#if groupOlder}
            <button
              type="button"
              class="older-row"
              class:open={showOlder}
              onclick={() => (showOlder = !showOlder)}
              aria-expanded={showOlder}
              aria-label={showOlder ? `收合較早的 ${olderMessages.length} 封郵件` : `展開較早的 ${olderMessages.length} 封郵件`}
            >
              <span class="older-stack" aria-hidden="true"><span></span><span></span><span></span></span>
              <span class="older-label">較早 {olderMessages.length} 封</span>
              <span class="older-range truncate">{olderRange}</span>
              {#if olderUnread > 0}<span class="older-unread">{olderUnread} 未讀</span>{/if}
              {#if olderAttachments > 0}
                <span class="collapsed-att"><Paperclip size={11} /> {olderAttachments}</span>
              {/if}
              <span class="collapsed-expand">
                {#if showOlder}<ChevronUp size={16} />{:else}<ChevronDown size={16} />{/if}
              </span>
            </button>
          {/if}
          {#each messages as msg, idx (msg.id)}
            {@const isLatest = idx === messages.length - 1}
            {@const expanded = expandedIds.has(msg.id)}
            {@const detailsOpen = detailIds.has(msg.id)}
            {#if isLatest || !groupOlder || showOlder}
            {#if expanded}
              <article class="message-card expanded" class:latest={isLatest} data-msg-id={msg.id}>
                <div class="msg-head">
                  <Avatar name={isMe(msg.from.email) ? accountName : contactName(msg.from)} email={msg.from.email} size={densityState.mode === 'compact' ? 30 : 34} />
                  <div class="msg-from">
                    <div class="msg-from-line">
                      <span class="msg-sender" title={contactLabel(msg.from)}>{#each highlightParts(isMe(msg.from.email) ? accountName : contactName(msg.from), searchQuery, 'sender') as part, i (i)}{#if part.hit}<mark class="hit">{part.text}</mark>{:else}{part.text}{/if}{/each}</span>
                      {#if isMe(msg.from.email)}<span class="you-chip">你</span>{/if}
                      {#if !msg.read}<span class="unread-pill">未讀</span>{/if}
                      {#if msg.folder === 'drafts'}<span class="draft-pill">草稿</span>{/if}
                      <span class="msg-to truncate" title={`寄給 ${msg.to.map(contactLabel).join('、')}${msg.cc.length > 0 ? ` · 副本 ${msg.cc.map(contactLabel).join('、')}` : ''}`}>寄給 {joinedRecipients(msg.to)}{#if msg.cc.length > 0} · 副本 {joinedRecipients(msg.cc)}{/if}</span>
                      <button
                        type="button"
                        class="details-toggle"
                        onclick={() => toggleDetails(msg.id)}
                        aria-expanded={detailsOpen}
                        title={detailsOpen ? '收起寄件詳情（含 DKIM/SPF/DMARC 驗證）' : '查看寄件詳情（含 DKIM/SPF/DMARC 驗證）'}
                        aria-label={detailsOpen ? '收起寄件詳情' : '查看寄件詳情'}
                      >
                        {detailsOpen ? '收起' : '詳情'}
                        {#if detailsOpen}<ChevronUp size={12} />{:else}<ChevronDown size={12} />{/if}
                      </button>
                    </div>
                    {#if detailsOpen}
                      <dl class="msg-details">
                        <div><dt>主旨</dt><dd>{msg.subject || '（無主旨）'}</dd></div>
                        <div><dt>寄件人</dt><dd>{contactLabel(msg.from)}</dd></div>
                        <div><dt>收件人</dt><dd>{msg.to.map(contactLabel).join('、') || '（無）'}</dd></div>
                        {#if msg.cc.length > 0}<div><dt>副本</dt><dd>{msg.cc.map(contactLabel).join('、')}</dd></div>{/if}
                        {#if msg.bcc.length > 0}<div><dt>密件副本</dt><dd>{msg.bcc.map(contactLabel).join('、')}</dd></div>{/if}
                        <div><dt>日期</dt><dd>{formatFullDate(msg.date)}{#if msg.dateSuspect}<span class="date-suspect">（寄件者日期異常，已改用伺服器接收時間）</span>{/if}</dd></div>
                        {#if !msg.auth}
                          <div><dt>驗證</dt><dd>無驗證資料（伺服器未提供 Authentication-Results）</dd></div>
                        {/if}
                        {#if msg.auth}
                          <div>
                            <dt>驗證</dt>
                            <dd>
                              {#each authBadges(msg.auth) as badge (badge.label)}
                                <span class="auth-badge {badge.tone}" title={badge.title}>{badge.label} {badge.result}{badge.domain ? ` · ${badge.domain}` : ''}</span>
                              {/each}
                              {#if authBadges(msg.auth).length === 0}<span>無驗證資料</span>{/if}
                              {#if msg.auth.raw}<span class="auth-raw">{msg.auth.raw}</span>{/if}
                            </dd>
                          </div>
                        {/if}
                        <div><dt>檔案</dt><dd class="mono">{rawPath(msg)}</dd></div>
                      </dl>
                    {/if}
                  </div>
                  <div class="msg-head-right">
                    <span class="msg-date" title={formatFullDate(msg.date)}>{formatShortDate(msg.date)}</span>
                    {#if msg.folder !== 'drafts'}
                      <div class="msg-actions" role="group" aria-label="郵件動作">
                        <button type="button" class="msg-action-btn primary" onclick={() => onReply(msg)} title="回覆" aria-label={`回覆 ${contactName(msg.from)} 的郵件「${msg.subject}」`}>
                          <Reply size={15} strokeWidth={2.1} />
                        </button>
                        <button type="button" class="msg-action-btn" onclick={() => onReplyAll(msg)} title="全部回覆" aria-label={`全部回覆 ${contactName(msg.from)} 的郵件「${msg.subject}」`}>
                          <ReplyAll size={15} strokeWidth={2.1} />
                        </button>
                        <button type="button" class="msg-action-btn" onclick={() => onForward(msg)} title="轉寄" aria-label={`轉寄 ${contactName(msg.from)} 的郵件「${msg.subject}」`}>
                          <Forward size={15} strokeWidth={2.1} />
                        </button>
                        {#if hasOriginal(msg)}
                          <button
                            type="button"
                            class="msg-action-btn"
                            onclick={() => downloadOriginal(msg)}
                            disabled={emlBusyId === msg.id}
                            title={emlBusyId === msg.id ? '正在從郵件伺服器抓取原文…' : '下載原文（從郵件伺服器重抓 .eml）'}
                            aria-label={`下載原文「${msg.subject}」`}
                          >
                            <Download size={15} strokeWidth={2.1} />
                          </button>
                          <button
                            type="button"
                            class="msg-action-btn"
                            onclick={() => openForwardOriginal(msg)}
                            title="轉寄原文（把原始郵件以 .eml 附件轉寄）"
                            aria-label={`轉寄原文「${msg.subject}」`}
                          >
                            <Send size={15} strokeWidth={2.1} />
                          </button>
                        {:else}
                          <button
                            type="button"
                            class="msg-action-btn is-disabled"
                            aria-disabled="true"
                            title="這封信不是從郵件伺服器同步的，沒有可重抓的原始郵件"
                            aria-label="下載原文（無原始郵件）"
                            onclick={() => pushToast('沒有可重抓的原始郵件', 'info', '這封信不是從郵件伺服器同步的，原文不在伺服器上')}
                          >
                            <Download size={15} strokeWidth={2.1} />
                          </button>
                          <button
                            type="button"
                            class="msg-action-btn is-disabled"
                            aria-disabled="true"
                            title="這封信不是從郵件伺服器同步的，沒有可重抓的原始郵件"
                            aria-label="轉寄原文（無原始郵件）"
                            onclick={() => pushToast('沒有可重抓的原始郵件', 'info', '這封信不是從郵件伺服器同步的，原文不在伺服器上')}
                          >
                            <Send size={15} strokeWidth={2.1} />
                          </button>
                        {/if}
                      </div>
                    {/if}
                    {#if !isLatest}
                      <button
                        type="button"
                        class="msg-action-btn"
                        onclick={() => toggleExpanded(msg.id)}
                        title="收合這封郵件"
                        aria-label="收合這封郵件"
                      >
                        <ChevronUp size={15} />
                      </button>
                    {/if}
                  </div>
                </div>

                  {#if visibleAtts(msg).length > 0}
                    {@const atts = visibleAtts(msg)}
                    {@const attExpanded = expandedAttIds.has(msg.id)}
                    <div class="attachments" role="group" aria-label={`附件（${atts.length}）`}>
                      {#each collapsedAttachments(atts, attExpanded) as att (att.id)}
                        <AttachmentCard
                          attachment={att}
                          emailId={msg.id}
                          onlyofficeEnabled={appInfo?.onlyofficeEnabled ?? false}
                          onView={onViewAttachment}
                          {onOpenOffice}
                          {onDownload}
                        />
                      {/each}
                      {#if atts.length > ATTACHMENT_CHIP_LIMIT}
                        <button
                          type="button"
                          class="att-more-btn"
                          aria-expanded={attExpanded}
                          onclick={() => toggleAttExpanded(msg.id)}
                        >
                          {attExpanded ? '收合附件' : `顯示全部 ${atts.length} 個附件`}
                        </button>
                      {/if}
                      {#if atts.length > 1}
                        <button
                          type="button"
                          class="att-more-btn"
                          disabled={zipBusyId === msg.id}
                          onclick={() => void downloadAllAttachments(msg)}
                          title="把這封信的附件打包成 ZIP 下載"
                        >
                          <Download size={13} />
                          {zipBusyId === msg.id ? '打包中…' : `全部下載（${atts.length}）`}
                        </button>
                      {/if}
                    </div>
                  {/if}

                <div class="msg-body">
                  {#if msg.folder === 'drafts'}
                    <div class="draft-banner">
                      <div>
                        <strong>這是一封草稿</strong>
                        <span>尚未寄出，內容已即時存成 Markdown。</span>
                      </div>
                      <button type="button" class="btn btn-ember" onclick={() => onEditDraft(msg)}>
                        <Pencil size={14} />
                        繼續編輯
                      </button>
                    </div>
                  {/if}

                  {#if msg.remoteDeleted}
                    <div class="remote-deleted-note" role="note">
                      <ShieldAlert size={15} />
                      <span>這封信已不在伺服器的任何同步資料夾中（可能被其他裝置刪除）。本機副本保留，原始郵件無法再從伺服器重抓。</span>
                    </div>
                  {/if}

                  {#if authHasFail(msg.auth)}
                    <div class="auth-warning" role="alert">
                      <ShieldAlert size={15} />
                      <span>這封信的 DKIM/SPF/DMARC 驗證有項目失敗，寄件人可能被偽造，請勿輕信內容中的連結與附件。</span>
                    </div>
                  {/if}

                  {#if msg.calendar}
                    {@const inv = msg.calendar}
                    <section class="invite-card" class:cancelled={inv.status.toUpperCase() === 'CANCELLED' || inv.method.toUpperCase() === 'CANCEL'} class:superseded={inv.superseded} aria-label="行事曆邀請">
                      <div class="invite-head">
                        <span class="invite-icon"><CalendarDays size={18} /></span>
                        <div class="invite-title-block">
                          <strong>{inv.summary || msg.subject}</strong>
                          <span class="invite-method">
                            {#if inv.method.toUpperCase() === 'CANCEL' || inv.status.toUpperCase() === 'CANCELLED'}
                              活動已取消
                            {:else if inv.method.toUpperCase() === 'REPLY'}
                              邀請回覆
                            {:else if inv.superseded}
                              已被更新版邀請取代
                            {:else}
                              行事曆邀請
                            {/if}
                            {#if inv.sequence > 0} · 第 {inv.sequence} 版{/if}
                          </span>
                        </div>
                        {#if inviteRsvp(msg)}
                          <span class="invite-rsvp-state">{partstatLabel(inviteRsvp(msg) === 'accepted' ? 'ACCEPTED' : inviteRsvp(msg) === 'tentative' ? 'TENTATIVE' : 'DECLINED')}</span>
                        {/if}
                      </div>
                      <dl class="invite-meta">
                        <div><dt><Clock size={13} /> 時間</dt><dd>{formatInviteWhen(inv)}{#if inv.rrule}<span class="invite-rrule">重複：{inv.rrule}</span>{/if}</dd></div>
                        {#if inv.location}<div><dt><MapPin size={13} /> 地點</dt><dd>{inv.location}</dd></div>{/if}
                        {#if inv.organizer}<div><dt><Users size={13} /> 組織者</dt><dd>{contactLabel(inv.organizer)}</dd></div>{/if}
                        {#if inv.attendees.length > 0}
                          <div>
                            <dt><Users size={13} /> 參與者</dt>
                            <dd class="invite-attendees">
                              {#each inv.attendees as att (att.email)}
                                <span class="invite-attendee">
                                  {att.name || att.email}{#if isMe(att.email)}（你）{/if}
                                  <em>{partstatLabel(attendeePartstat(msg, att.email, att.partstat))}</em>
                                </span>
                              {/each}
                            </dd>
                          </div>
                        {/if}
                      </dl>
                      {#if canRsvp(msg)}
                        <div class="invite-actions">
                          <button type="button" class="invite-btn accept" class:active={inviteRsvp(msg) === 'accepted'} aria-pressed={inviteRsvp(msg) === 'accepted'} disabled={rsvpBusyId !== null} onclick={() => submitRsvp(msg, 'accepted')}>
                            <Check size={14} /> 接受
                          </button>
                          <button type="button" class="invite-btn" class:active={inviteRsvp(msg) === 'tentative'} aria-pressed={inviteRsvp(msg) === 'tentative'} disabled={rsvpBusyId !== null} onclick={() => submitRsvp(msg, 'tentative')}>
                            <Clock size={14} /> 暫定
                          </button>
                          <button type="button" class="invite-btn decline" class:active={inviteRsvp(msg) === 'declined'} aria-pressed={inviteRsvp(msg) === 'declined'} disabled={rsvpBusyId !== null} onclick={() => submitRsvp(msg, 'declined')}>
                            <X size={14} /> 拒絕
                          </button>
                          {#if rsvpBusyId === msg.id}<span class="invite-busy" role="status">寄送回覆中…</span>{/if}
                        </div>
                      {/if}
                    </section>
                  {/if}

                  {#if remoteCountFor(msg) > 0 && !remoteDecision(msg).load}
                    <div class="remote-img-banner" role="status">
                      <span>
                        已封鎖 {remoteCountFor(msg)} 張遠端圖片，避免寄件人追蹤你是否開啟郵件。
                        {#if remoteDecision(msg).reason === 'junk'}垃圾郵件中的圖片不會自動載入。{/if}
                        {#if remoteDecision(msg).reason === 'auth-fail'}此信寄件人驗證（DKIM/SPF/DMARC）有失敗紀錄，安全寄件人自動載入已停用，請確認寄件人真偽。{/if}
                      </span>
                      <button type="button" onclick={() => showRemoteOnce(msg)}>顯示圖片</button>
                      {#if msg.folder !== 'junk'}
                        <button
                          type="button"
                          disabled={trustingSenderId === msg.id}
                          onclick={() => void trustSenderImages(msg)}
                        >一律顯示此寄件人的圖片</button>
                      {/if}
                    </div>
                  {/if}
                  {#if readerView === 'html' && canShowHtml(msg)}
                    {#if htmlLoadingId === msg.id && !htmlById[msg.id]}
                      <p class="html-view-note" role="status">正在取得原始 HTML…先顯示 Markdown 版（舊信會從伺服器重抓補齊）</p>
                      <MarkdownView markdown={bodyOverrideById[msg.id] ?? msg.bodyMd} blockRemoteImages remoteImagesAllowed={remoteDecision(msg).load} onShowRemoteImages={() => showRemoteOnce(msg)} hideRemoteBanner resetKey={msg.id} searchTerms={bodyTerms} />
                    {:else if htmlErrorById[msg.id]}
                      <p class="html-view-note" role="alert">
                        原始 HTML 取得失敗，已改顯示 Markdown：{htmlErrorById[msg.id]}
                        <button type="button" class="html-retry-btn" onclick={() => retryHtml(msg)}>重試</button>
                      </p>
                      <MarkdownView markdown={bodyOverrideById[msg.id] ?? msg.bodyMd} blockRemoteImages remoteImagesAllowed={remoteDecision(msg).load} onShowRemoteImages={() => showRemoteOnce(msg)} hideRemoteBanner resetKey={msg.id} searchTerms={bodyTerms} />
                    {:else if htmlById[msg.id]}
                      <iframe
                        class="html-view-frame"
                        title="原始 HTML 郵件內容"
                        sandbox={bodyTerms.length > 0
                          ? 'allow-scripts allow-popups allow-popups-to-escape-sandbox'
                          : 'allow-popups allow-popups-to-escape-sandbox'}
                        data-search-hit-count={htmlHitCount(msg)}
                        srcdoc={htmlSrcdoc(msg)}
                        onload={() => applyCurrentHit(false)}
                      ></iframe>
                    {/if}
                  {:else}
                    <MarkdownView markdown={bodyOverrideById[msg.id] ?? msg.bodyMd} blockRemoteImages remoteImagesAllowed={remoteDecision(msg).load} onShowRemoteImages={() => showRemoteOnce(msg)} hideRemoteBanner resetKey={msg.id} searchTerms={bodyTerms} />
                  {/if}

                </div>
              </article>
            {:else}
              <article class="message-card collapsed" data-msg-id={msg.id}>
                <button type="button" class="collapsed-head" onclick={() => expand(msg.id)} aria-expanded="false" title="展開這封郵件">
                  <Avatar name={isMe(msg.from.email) ? accountName : contactName(msg.from)} email={msg.from.email} size={26} />
                  <span class="collapsed-sender">{#each highlightParts(isMe(msg.from.email) ? accountName : contactName(msg.from), searchQuery, 'sender') as part, i (i)}{#if part.hit}<mark class="hit">{part.text}</mark>{:else}{part.text}{/if}{/each}</span>
                  {#if !msg.read}<span class="unread-dot" title="未讀"></span>{/if}
                  <span class="collapsed-snippet truncate">{#each highlightParts(previewText(msg.snippet || msg.bodyMd, 90), searchQuery, 'body') as part, i (i)}{#if part.hit}<mark class="hit">{part.text}</mark>{:else}{part.text}{/if}{/each}</span>
                  {#if visibleAtts(msg).length > 0}
                    <span class="collapsed-att"><Paperclip size={11} /> {visibleAtts(msg).length}</span>
                  {/if}
                  <span class="collapsed-date">{formatShortDate(msg.date)}</span>
                  <span class="collapsed-expand"><ChevronDown size={16} /></span>
                </button>
              </article>
            {/if}
            {/if}
          {/each}
        </div>

        {#if latest && latest.folder !== 'drafts'}
          <div class="quick-reply">
            <Avatar name={accountName} email={accountEmail} size={34} />
            <button type="button" class="quick-reply-box" onclick={() => onReply(latest)}>
              <span class="quick-reply-placeholder">回覆 {firstName(latest.from)}…</span>
              <span class="quick-reply-hint">
                <span class="kbd">R</span>
                以 Markdown 撰寫
              </span>
            </button>
            <button type="button" class="icon-btn quick-reply-icon" onclick={() => onReplyAll(latest)} title="全部回覆" aria-label="全部回覆">
              <ReplyAll size={17} />
            </button>
            <button type="button" class="icon-btn quick-reply-icon" onclick={() => onForward(latest)} title="轉寄" aria-label="轉寄">
              <Forward size={17} />
            </button>
          </div>
        {/if}

        <footer class="reader-foot">
          <span class="foot-dot"></span>
          {displayModeState.mode === 'single' ? '這封郵件已存成 Markdown 檔案' : '此對話的每一封郵件都已存成 Markdown 檔案'}（{rawPath(latest)}）
        </footer>
      </div>
    </div>
  {/if}
  {#if forwardTarget}
    <div
      class="forward-overlay"
      role="presentation"
      data-shortcut-shield
      onclick={() => !forwardBusy && (forwardTarget = null)}
      onkeydowncapture={(e) => {
        if (e.key === 'Escape' && !forwardBusy && !isImeComposing(e)) {
          e.preventDefault()
          e.stopPropagation()
          forwardTarget = null
        }
      }}
    >
      <div
        class="forward-dialog"
        role="dialog"
        aria-modal="true"
        aria-label="轉寄原始郵件"
        use:modalTrap={{ initialFocus: 'input:not([disabled])' }}
        onclick={(e) => e.stopPropagation()}
        onkeydown={(e) => {
          if (e.key === 'Escape' && !forwardBusy && !isImeComposing(e)) forwardTarget = null
          // Enter in the recipient fields submits, like other dialogs;
          // the note textarea keeps Enter for newlines.
          if (
            e.key === 'Enter' &&
            !isImeComposing(e) &&
            (e.target as HTMLElement)?.tagName === 'INPUT'
          ) {
            e.preventDefault()
            void submitForwardOriginal()
          }
        }}
        tabindex="-1"
      >
        <h3>轉寄原始郵件</h3>
        <p class="forward-subject">「{forwardTarget.subject}」將以 .eml 附件寄出，原文從郵件伺服器重抓並驗證雜湊。</p>
        <label>
          <span>收件人</span>
          <input type="text" bind:value={forwardTo} placeholder="name@example.com（多位以逗號分隔）" disabled={forwardBusy} autofocus />
        </label>
        <label>
          <span>副本（選填）</span>
          <input type="text" bind:value={forwardCc} placeholder="cc@example.com" disabled={forwardBusy} />
        </label>
        <label>
          <span>附註（選填）</span>
          <textarea bind:value={forwardNote} rows="3" placeholder="給收件人的話…" disabled={forwardBusy}></textarea>
        </label>
        <div class="forward-actions">
          <button type="button" class="btn btn-soft" onclick={() => (forwardTarget = null)} disabled={forwardBusy}>
            取消
          </button>
          <button type="button" class="btn btn-primary" onclick={submitForwardOriginal} disabled={forwardBusy}>
            <Send size={14} />
            {forwardBusy ? '寄送中…' : '轉寄原文'}
          </button>
        </div>
      </div>
    </div>
  {/if}
</section>

<style>
  .reader {
    display: flex;
    flex-direction: column;
    min-width: 0;
    min-height: 0;
    height: 100%;
    background:
      radial-gradient(720px 420px at 92% -4%, rgba(var(--forest-rgb), 0.12), transparent 65%),
      linear-gradient(180deg, var(--surface) 0%, var(--paper) 100%);
  }

  .reader-bar {
    flex: none;
    display: flex;
    align-items: center;
    gap: 10px;
    height: 52px;
    padding: 0 16px 0 14px;
    background: rgba(var(--surface-rgb), 0.86);
    backdrop-filter: blur(16px);
    border-bottom: 1px solid var(--line);
    position: relative;
    z-index: 10;
  }

  .reader-back {
    display: none;
  }

  .reader-crumb {
    display: flex;
    align-items: center;
    gap: 6px;
    min-width: 0;
    overflow: hidden;
    font-size: 12px;
    font-weight: 650;
    color: var(--muted);
    white-space: nowrap;
  }

  .crumb-folder {
    color: var(--forest);
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .crumb-thread {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .crumb-sep {
    opacity: 0.4;
  }

  .reader-tabs {
    display: inline-flex;
    align-items: center;
    gap: 2px;
    margin: 0 auto;
    padding: 3px;
    border-radius: 11px;
    background: rgba(var(--ink-rgb), 0.055);
  }

  .reader-tabs button {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    height: 27px;
    padding: 0 11px;
    border-radius: 8px;
    font-size: 12px;
    font-weight: 650;
    color: var(--muted);
    white-space: nowrap;
    transition:
      background-color 0.16s var(--ease),
      color 0.16s var(--ease),
      box-shadow 0.16s var(--ease);
  }

  .reader-tabs button:hover {
    color: var(--ink);
  }

  .reader-tabs button.active {
    color: var(--forest);
    font-weight: 750;
    background: var(--card-strong);
    box-shadow: 0 2px 8px -3px rgba(var(--ink-rgb), 0.22);
  }

  .md-tab-mark {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    height: 17px;
    padding: 0 4px;
    border-radius: 5px;
    font-family: var(--font-mono);
    font-size: 9.5px;
    font-weight: 800;
    letter-spacing: -0.02em;
    color: var(--ember-deep);
    background: var(--ember-soft);
  }

  .reader-tabs button.active .md-tab-mark {
    color: #fffaf2;
    background: var(--ember-solid);
  }

  .reader-actions :global(.icon-btn:disabled) {
    opacity: 0.4;
    cursor: not-allowed;
  }

  .reader-actions {
    display: flex;
    align-items: center;
    gap: 4px;
    margin-left: auto;
    flex: none;
  }

  .reader-scroll,
  .raw-view {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
  }

  .reader-inner {
    --reader-pad-y: 16px;
    --reader-pad-x: 34px;
    max-width: 840px;
    margin: 0 auto;
    padding: var(--reader-pad-y) var(--reader-pad-x) 28px;
    animation: fade-up 0.32s var(--ease-out);
  }

  /* Subject row (+ search hit bar when searching) stays pinned at
     the reader top while the body scrolls underneath (Ken:
     郵件標題要一直在最上方，不應該 scroll 跑掉). One sticky wrapper
     for both rows so they never overlap and keep their order.
     Negative margins cancel .reader-inner padding so the opaque
     background spans the full column width and flush to the top;
     scrolled text cannot peek above or beside it. */
  .reader-sticky-head {
    position: sticky;
    top: 0;
    z-index: 7;
    margin: calc(-1 * var(--reader-pad-y)) calc(-1 * var(--reader-pad-x)) 0;
    padding: var(--reader-pad-y) var(--reader-pad-x) 0;
    background: linear-gradient(180deg, var(--surface) 0%, var(--paper) 100%);
  }

  /* ---------- Subject block (Outlook-style single row) ---------- */
  .subject-block {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 6px 8px;
    padding-bottom: 10px;
    border-bottom: 1px solid var(--line);
  }

  .thread-subject {
    flex: 1 1 auto;
    min-width: 120px;
    margin: 0;
    font-size: 19px;
    font-weight: 650;
    line-height: 1.3;
    letter-spacing: -0.01em;
    color: var(--ink);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .subject-label {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    flex: none;
    height: 20px;
    padding: 0 7px;
    border-radius: 6px;
    font-size: 10.5px;
    font-weight: 700;
    color: var(--ink-2);
    background: color-mix(in srgb, var(--tag-color) var(--tag-tint), transparent);
  }

  .subject-label-dot {
    width: 6px;
    height: 6px;
    border-radius: 50%;
  }

  .subject-chip {
    display: inline-flex;
    align-items: center;
    flex: none;
    height: 20px;
    padding: 0 7px;
    border-radius: 6px;
    font-size: 10.5px;
    font-weight: 750;
  }

  .subject-chip.draft {
    color: var(--ember-deep);
    background: var(--ember-soft);
  }

  .subject-chip.important {
    color: var(--warn-text);
    background: rgba(var(--gold-rgb), 0.17);
  }

  .subject-chip.thread-count {
    color: var(--muted);
    background: rgba(var(--ink-rgb), 0.06);
    font-variant-numeric: tabular-nums;
  }

  mark.hit {
    background: rgba(var(--ember-rgb), 0.32);
    color: inherit;
    padding: 0 1px;
    border-radius: 3px;
  }

  /* Sticky: stays at the top of .reader-scroll while the body scrolls
     underneath, so 上一處/下一處 remain reachable mid-mail (Ken:
     導覽列會被 scroll 捲上去). Opaque background (ember tint mixed
     into --card) so scrolled text does not show through; themes all
     redefine --card/--ember, so light/dark both stay readable. */
  .search-hit-bar {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 6px 10px;
    margin-top: 10px;
    padding: 7px 10px;
    border-radius: 11px;
    font-size: 12px;
    font-weight: 650;
    color: var(--ink-2);
    background: color-mix(in srgb, var(--ember) 12%, var(--card));
    border: 1px solid rgba(var(--ember-rgb), 0.32);
    box-shadow: 0 8px 20px -12px rgba(var(--ink-rgb), 0.45);
  }

  .search-hit-count {
    font-variant-numeric: tabular-nums;
    white-space: nowrap;
  }

  .search-hit-breakdown {
    color: var(--muted);
    font-variant-numeric: tabular-nums;
    white-space: nowrap;
  }

  .search-hit-nav {
    margin-left: auto;
    display: inline-flex;
    gap: 6px;
  }

  .search-hit-nav button {
    display: inline-flex;
    align-items: center;
    gap: 2px;
    min-height: 28px;
    padding: 3px 9px;
    border-radius: 8px;
    font-size: 12px;
    font-weight: 750;
    color: var(--ink-2);
    background: rgba(var(--card-rgb), 0.85);
    border: 1px solid rgba(var(--ember-rgb), 0.4);
    cursor: pointer;
  }

  .search-hit-nav button:hover:not(:disabled) {
    background: var(--card);
  }

  .search-hit-nav button:disabled {
    opacity: 0.45;
    cursor: not-allowed;
  }

  /* ---------- Messages ---------- */
  .messages {
    padding-top: 12px;
  }

  .message-card + .message-card {
    margin-top: 14px;
    padding-top: 14px;
    border-top: 1px solid var(--line);
  }

  .message-card.collapsed {
    padding: 0;
    border-top: none !important;
    margin-top: 8px !important;
  }

  .msg-head {
    display: flex;
    align-items: center;
    gap: 10px;
    min-width: 0;
  }

  .msg-from {
    flex: 1;
    min-width: 0;
  }

  .msg-from-line {
    display: flex;
    align-items: center;
    gap: 6px;
    min-height: 22px;
    min-width: 0;
  }

  .msg-sender {
    flex: none;
    max-width: 40%;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-size: 13.5px;
    font-weight: 800;
    color: var(--ink);
    letter-spacing: -0.005em;
  }

  .msg-to {
    flex: 1 1 auto;
    min-width: 0;
    font-size: 11.5px;
    color: var(--muted);
  }

  .you-chip,
  .unread-pill,
  .draft-pill {
    display: inline-flex;
    align-items: center;
    height: 18px;
    padding: 0 6px;
    border-radius: 6px;
    font-size: 10px;
    font-weight: 750;
    line-height: 1;
  }

  .you-chip {
    color: var(--ink-3);
    background: rgba(var(--ink-rgb), 0.07);
  }

  .unread-pill {
    color: #fff;
    background: var(--ember-solid);
  }

  .draft-pill {
    color: var(--ember-deep);
    background: var(--ember-soft);
  }

  .details-toggle {
    display: inline-flex;
    align-items: center;
    gap: 2px;
    flex: none;
    min-height: 24px;
    white-space: nowrap;
    padding: 0 5px;
    border-radius: 6px;
    font-size: 10.5px;
    font-weight: 700;
    color: var(--forest);
    background: rgba(var(--forest-rgb), 0.08);
  }

  .details-toggle:hover {
    background: rgba(var(--forest-rgb), 0.15);
  }

  .msg-details {
    display: grid;
    gap: 5px;
    margin: 9px 0 0;
    padding: 10px 12px;
    border-radius: 11px;
    background: rgba(var(--ink-rgb), 0.035);
    border: 1px solid var(--line-soft);
    font-size: 11.5px;
    animation: fade-in 0.2s var(--ease);
  }

  .msg-details > div {
    display: flex;
    gap: 8px;
  }

  .msg-details dt {
    flex: none;
    width: 58px;
    color: var(--faint);
    font-weight: 650;
  }

  .msg-details dd {
    margin: 0;
    color: var(--ink-2);
    min-width: 0;
    overflow-wrap: anywhere;
  }

  .msg-details dd.mono {
    font-family: var(--font-mono);
    font-size: 10.5px;
  }

  .msg-head-right {
    display: flex;
    align-items: center;
    gap: 6px;
    flex: none;
    margin-left: auto;
  }

  .msg-actions {
    display: flex;
    align-items: center;
    gap: 2px;
  }

  .msg-action-btn {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 28px;
    height: 28px;
    padding: 0;
    border-radius: 8px;
    color: var(--ink-3);
    background: transparent;
    transition:
      background-color 0.15s var(--ease),
      color 0.15s var(--ease);
  }

  .msg-action-btn:hover:not(:disabled) {
    color: var(--ink);
    background: rgba(var(--ink-rgb), 0.08);
  }

  .msg-action-btn.primary {
    color: var(--forest);
  }

  .msg-action-btn.primary:hover:not(:disabled) {
    color: var(--forest);
    background: rgba(var(--forest-rgb), 0.12);
  }

  .msg-action-btn:disabled,
  .msg-action-btn.is-disabled {
    opacity: 0.38;
    cursor: not-allowed;
  }

  .msg-action-btn:focus-visible,
  .details-toggle:focus-visible,
  .reader-view-toggle button:focus-visible {
    outline: 2px solid var(--forest);
    outline-offset: 1px;
  }

  .msg-date {
    font-size: 11.5px;
    font-weight: 600;
    color: var(--faint);
    white-space: nowrap;
    font-variant-numeric: tabular-nums;
  }

  .msg-body {
    margin-top: 10px;
  }

  .draft-banner {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    margin-bottom: 16px;
    padding: 11px 12px 11px 15px;
    border-radius: 14px;
    background: linear-gradient(90deg, var(--ember-soft), rgba(var(--ember-rgb), 0.1));
    border: 1px solid rgba(var(--ember-rgb), 0.18);
  }

  .draft-banner div {
    display: flex;
    flex-direction: column;
    line-height: 1.35;
  }

  .draft-banner strong {
    font-size: 12.5px;
    font-weight: 800;
    color: var(--ember-deep);
  }

  .draft-banner span {
    font-size: 11.5px;
    color: var(--ember-deep);
  }

  .draft-banner .btn {
    height: 32px;
    flex: none;
    padding: 0 12px;
    font-size: 12px;
  }

  /* Outlook-style attachment chips: below the message header, above the body. */
  .attachments {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
    margin-top: 8px;
    min-width: 0;
  }

  .att-more-btn {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    min-height: 32px;
    padding: 0 12px;
    border-radius: 999px;
    border: 1px dashed var(--line-strong);
    font-size: 12px;
    font-weight: 700;
    color: var(--forest);
    background: var(--card);
  }

  .att-more-btn:hover:not(:disabled) {
    border-color: rgba(var(--forest-rgb), 0.45);
    background: var(--forest-mist);
  }

  .att-more-btn:disabled {
    opacity: 0.55;
    cursor: wait;
  }

  /* ---------- Collapsed history ---------- */
  .collapsed-head {
    display: flex;
    align-items: center;
    gap: 8px;
    width: 100%;
    min-width: 0;
    padding: 6px 10px;
    border-radius: 12px;
    background: rgba(var(--card-rgb), 0.7);
    border: 1px solid var(--line);
    text-align: left;
    transition:
      background-color 0.16s var(--ease),
      border-color 0.16s var(--ease),
      box-shadow 0.16s var(--ease);
  }

  .collapsed-head:hover {
    background: var(--card-strong);
    border-color: rgba(var(--forest-rgb), 0.24);
    box-shadow: 0 10px 22px -20px rgba(20, 45, 34, 0.4);
  }

  .collapsed-head:focus-visible {
    outline: 2px solid var(--forest);
    outline-offset: 2px;
  }

  .collapsed-sender {
    flex: none;
    max-width: 30%;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-size: 12.5px;
    font-weight: 750;
    color: var(--ink);
  }

  .collapsed-snippet {
    flex: 1 1 auto;
    min-width: 0;
    font-size: 12px;
    color: var(--muted);
  }

  .collapsed-date {
    flex: none;
    font-size: 11px;
    font-weight: 600;
    color: var(--faint);
    white-space: nowrap;
    font-variant-numeric: tabular-nums;
  }

  .unread-dot {
    flex: none;
    width: 6px;
    height: 6px;
    border-radius: 50%;
    background: var(--ember);
  }

  .collapsed-att {
    display: inline-flex;
    align-items: center;
    gap: 2px;
    flex: none;
    font-size: 11px;
    font-weight: 600;
    color: var(--faint);
  }

  .collapsed-expand {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 24px;
    height: 24px;
    flex: none;
    border-radius: 7px;
    color: var(--muted);
    background: rgba(var(--ink-rgb), 0.045);
  }

  /* One-row summary for the older messages in a thread. */
  .older-row {
    display: flex;
    align-items: center;
    gap: 9px;
    width: 100%;
    min-width: 0;
    padding: 7px 12px;
    border-radius: 12px;
    background: rgba(var(--card-rgb), 0.7);
    border: 1px solid var(--line);
    text-align: left;
    font-size: 12.5px;
    color: var(--muted);
    transition:
      background-color 0.16s var(--ease),
      border-color 0.16s var(--ease),
      box-shadow 0.16s var(--ease);
  }

  .older-row:hover {
    background: var(--card-strong);
    border-color: rgba(var(--forest-rgb), 0.24);
    box-shadow: 0 10px 22px -20px rgba(20, 45, 34, 0.4);
  }

  .older-row:focus-visible {
    outline: 2px solid var(--forest);
    outline-offset: 2px;
  }

  /* Stacked-cards glyph: three offset lines. */
  .older-stack {
    display: inline-flex;
    flex-direction: column;
    gap: 2.5px;
    flex: none;
    padding: 2px 0;
  }

  .older-stack span {
    display: block;
    height: 2px;
    border-radius: 2px;
    background: var(--faint);
  }

  .older-stack span:nth-child(1) {
    width: 11px;
    margin-left: 5px;
    opacity: 0.55;
  }

  .older-stack span:nth-child(2) {
    width: 14px;
    margin-left: 2px;
    opacity: 0.8;
  }

  .older-stack span:nth-child(3) {
    width: 16px;
  }

  .older-label {
    flex: none;
    font-weight: 750;
    color: var(--ink);
    white-space: nowrap;
  }

  .older-range {
    flex: 1;
    min-width: 0;
    font-size: 11.5px;
    font-weight: 600;
    color: var(--faint);
    font-variant-numeric: tabular-nums;
  }

  .older-unread {
    flex: none;
    padding: 1px 7px;
    border-radius: 999px;
    font-size: 10.5px;
    font-weight: 750;
    line-height: 1.5;
    color: #fff;
    background: var(--ember-solid);
    white-space: nowrap;
  }

  .older-row .collapsed-att {
    flex: none;
    font-size: 11px;
    font-weight: 600;
    color: var(--faint);
  }

  /* The latest message follows the row (folded) or the last
     older card (expanded); give it the usual separation. */
  .older-row + .message-card {
    margin-top: 12px;
    padding-top: 12px;
    border-top: 1px solid var(--line);
  }

  /* ---------- Quick reply ---------- */
  .quick-reply {
    display: flex;
    align-items: center;
    gap: 8px;
    margin-top: 20px;
    padding: 9px 10px;
    border-radius: 18px;
    background: var(--card-strong);
    border: 1px solid var(--line);
    box-shadow: 0 14px 30px -24px rgba(20, 40, 30, 0.42);
  }

  .quick-reply-box {
    flex: 1;
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
    height: 38px;
    padding: 0 13px;
    border-radius: 12px;
    background: rgba(var(--ink-rgb), 0.045);
    border: 1px solid transparent;
    color: var(--muted);
    text-align: left;
    min-width: 0;
    transition:
      background-color 0.16s var(--ease),
      border-color 0.16s var(--ease);
  }

  .quick-reply-box:hover {
    background: var(--paper);
    border-color: rgba(var(--forest-rgb), 0.24);
  }

  .quick-reply-placeholder {
    font-size: 12.5px;
    font-weight: 600;
    color: var(--ink-3);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .quick-reply-hint {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    flex: none;
    font-size: 10.5px;
    font-weight: 600;
    color: var(--faint);
    white-space: nowrap;
  }

  .quick-reply-icon {
    background: rgba(var(--ink-rgb), 0.045);
  }

  .reader-foot {
    display: flex;
    align-items: center;
    gap: 7px;
    margin-top: 22px;
    font-size: 10.5px;
    font-weight: 550;
    color: var(--faint);
    overflow-wrap: anywhere;
  }

  .foot-dot {
    width: 6px;
    height: 6px;
    flex: none;
    border-radius: 50%;
    background: var(--forest-bright);
    box-shadow: 0 0 0 3px rgba(var(--forest-bright-rgb), 0.12);
  }

  /* ---------- Raw Markdown ---------- */
  .raw-inner {
    max-width: 840px;
    margin: 0 auto;
    padding: 26px 34px 32px;
    animation: fade-up 0.28s var(--ease-out);
  }

  .raw-card {
    border-radius: 18px;
    overflow: hidden;
    background: linear-gradient(165deg, var(--code-1) 0%, var(--code-2) 100%);
    border: 1px solid rgba(255, 255, 255, 0.07);
    box-shadow: 0 28px 60px -34px rgba(9, 25, 18, 0.8);
  }

  .raw-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    padding: 11px 14px;
    background: rgba(255, 255, 255, 0.045);
    border-bottom: 1px solid rgba(255, 255, 255, 0.07);
  }

  .raw-head-left {
    display: flex;
    align-items: center;
    gap: 10px;
    min-width: 0;
  }

  .raw-dots {
    display: inline-flex;
    gap: 5px;
    flex: none;
  }

  .raw-dots i {
    width: 8px;
    height: 8px;
    border-radius: 50%;
    background: rgba(255, 255, 255, 0.16);
  }

  .raw-dots i:first-child {
    background: #ef7a50;
  }

  .raw-dots i:nth-child(2) {
    background: #e2b64c;
  }

  .raw-dots i:nth-child(3) {
    background: #52a985;
  }

  .raw-path {
    font-family: var(--font-mono);
    font-size: 11px;
    color: rgba(244, 238, 226, 0.6);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .raw-head-actions {
    display: flex;
    align-items: center;
    gap: 5px;
    flex: none;
  }

  .raw-mini-btn {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 27px;
    height: 27px;
    border-radius: 8px;
    color: rgba(244, 238, 226, 0.7);
    background: rgba(255, 255, 255, 0.07);
    transition: background-color 0.15s var(--ease);
  }

  .raw-mini-btn:hover {
    background: rgba(255, 255, 255, 0.14);
    color: #fff;
  }

  .raw-copy-btn {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    height: 27px;
    padding: 0 10px;
    border-radius: 8px;
    font-size: 11.5px;
    font-weight: 700;
    color: #fff7ea;
    background: rgba(var(--ember-rgb), 0.82);
    transition:
      background-color 0.15s var(--ease),
      filter 0.15s var(--ease);
  }

  .raw-copy-btn:hover:not(:disabled) {
    filter: brightness(1.08);
  }

  .raw-copy-btn:disabled {
    opacity: 0.45;
  }

  .raw-pre {
    margin: 0;
    padding: 20px 20px 24px;
    max-height: none;
    overflow-x: auto;
    color: #e7efe6;
    font-family: var(--font-mono);
    font-size: 12.3px;
    line-height: 1.78;
    white-space: pre-wrap;
    word-break: break-word;
    tab-size: 2;
  }

  .raw-pre code {
    font-family: inherit;
  }

  .raw-loading {
    display: flex;
    flex-direction: column;
    gap: 12px;
    padding: 24px 20px 30px;
  }

  .skeleton-raw {
    height: 12px;
    background: rgba(255, 255, 255, 0.09);
  }

  .skeleton-raw::after {
    background: linear-gradient(90deg, transparent, rgba(255, 255, 255, 0.12), transparent);
  }

  .raw-error {
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    gap: 12px;
    padding: 26px 22px;
    color: #ffd9c8;
    font-size: 13px;
  }

  .raw-note {
    margin: 14px 4px 0;
    font-size: 11.5px;
    line-height: 1.7;
    color: var(--muted);
  }

  /* ---------- Empty reader ---------- */
  .reader-empty {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    text-align: center;
    padding: 32px 36px 40px;
    animation: fade-in 0.4s var(--ease);
  }

  .empty-stage {
    position: relative;
    width: 236px;
    height: 190px;
    margin-bottom: 10px;
    flex: none;
  }

  .stage-ring {
    position: absolute;
    border-radius: 50%;
    border: 1.5px dashed rgba(var(--forest-rgb), 0.2);
  }

  .ring-a {
    width: 178px;
    height: 178px;
    left: 29px;
    top: 8px;
  }

  .ring-b {
    width: 216px;
    height: 216px;
    left: 10px;
    top: -11px;
    border-color: rgba(var(--ember-rgb), 0.15);
  }

  .stage-sheet {
    position: absolute;
    display: flex;
    flex-direction: column;
    gap: 8px;
    padding: 18px 18px;
    border-radius: 16px;
    background: var(--menu-bg);
    border: 1px solid rgba(var(--ink-rgb), 0.08);
    box-shadow: 0 24px 44px -28px rgba(20, 40, 30, 0.45);
  }

  .sheet-back {
    width: 132px;
    height: 128px;
    left: 28px;
    top: 42px;
    transform: rotate(-8deg);
    background: linear-gradient(160deg, var(--paper), var(--surface));
  }

  .sheet-front {
    width: 142px;
    height: 140px;
    right: 22px;
    top: 26px;
    transform: rotate(5deg);
    animation: drift 7s ease-in-out infinite;
  }

  .sheet-line {
    height: 8px;
    border-radius: 999px;
    background: rgba(var(--ink-rgb), 0.09);
  }

  .sheet-line.w-70 {
    width: 70%;
  }
  .sheet-line.w-60 {
    width: 60%;
  }
  .sheet-line.w-50 {
    width: 50%;
  }
  .sheet-line.w-45 {
    width: 45%;
  }
  .sheet-line.w-40 {
    width: 40%;
  }

  .sheet-stamp {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 38px;
    height: 38px;
    margin-bottom: 4px;
    border-radius: 12px;
    color: #fffaf2;
    background: linear-gradient(160deg, #2f7d66, var(--forest-solid));
    box-shadow: 0 8px 16px -8px rgba(var(--forest-rgb), 0.6);
  }

  .sheet-dot {
    position: absolute;
    right: 14px;
    bottom: 14px;
    width: 12px;
    height: 12px;
    border-radius: 50%;
    background: var(--ember);
    box-shadow: 0 0 0 4px rgba(var(--ember-rgb), 0.16);
  }

  .stage-chip {
    position: absolute;
    display: inline-flex;
    align-items: center;
    height: 24px;
    padding: 0 9px;
    border-radius: 8px;
    font-size: 10.5px;
    font-weight: 800;
    letter-spacing: 0.03em;
    box-shadow: 0 8px 18px -10px rgba(15, 35, 26, 0.45);
  }

  .chip-md {
    left: 4px;
    top: 18px;
    font-family: var(--font-mono);
    color: #fff7ee;
    background: var(--ember-solid);
    transform: rotate(-5deg);
  }

  .chip-office {
    right: 0;
    bottom: 14px;
    color: var(--forest);
    background: var(--card-strong);
    border: 1px solid rgba(var(--forest-rgb), 0.16);
    transform: rotate(3deg);
  }

  .reader-empty h2 {
    margin: 0;
    font-family: var(--font-display);
    font-size: clamp(25px, 2.6vw, 33px);
    font-weight: 620;
    line-height: 1.24;
    letter-spacing: -0.025em;
    color: var(--ink);
  }

  .reader-empty > p {
    max-width: 440px;
    margin: 12px 0 0;
    font-size: 13px;
    line-height: 1.8;
    color: var(--muted);
  }

  .empty-cta {
    margin-top: 18px;
  }

  .shortcut-sheet {
    display: grid;
    grid-template-columns: repeat(3, minmax(0, 1fr));
    gap: 9px 16px;
    margin-top: 28px;
    padding: 14px 18px;
    max-width: 480px;
    width: 100%;
    border-radius: 16px;
    background: rgba(var(--card-rgb), 0.66);
    border: 1px solid var(--line);
    text-align: left;
  }

  .shortcut-row {
    display: flex;
    align-items: center;
    gap: 7px;
    font-size: 11px;
    font-weight: 600;
    color: var(--muted);
    white-space: nowrap;
  }

  /* ---------- Loading skeleton ---------- */
  .reader-skeleton {
    padding: 34px 38px;
    max-width: 840px;
    width: 100%;
    margin: 0 auto;
  }

  .skeleton-eyebrow {
    width: 110px;
    height: 20px;
    margin-bottom: 16px;
  }

  .skeleton-title {
    width: 82%;
    height: 32px;
    margin-bottom: 12px;
    border-radius: 9px;
  }

  .skeleton-title.short {
    width: 48%;
  }

  .skeleton-meta {
    display: flex;
    align-items: center;
    gap: 10px;
    margin-top: 24px;
  }

  .skeleton-avatar {
    width: 42px;
    height: 42px;
    border-radius: 50%;
    flex: none;
  }

  .skeleton-lines {
    flex: 1;
    display: flex;
    flex-direction: column;
    gap: 8px;
  }

  .skeleton-line {
    height: 11px;
  }

  .skeleton-line.w-30 {
    width: 30%;
  }
  .skeleton-line.w-50 {
    width: 50%;
  }
  .skeleton-line.w-60 {
    width: 60%;
  }
  .skeleton-line.w-80 {
    width: 80%;
  }

  .skeleton-body {
    display: flex;
    flex-direction: column;
    gap: 13px;
    margin-top: 34px;
  }

  .skeleton-block {
    height: 150px;
    margin-top: 10px;
    border-radius: 16px;
  }

  @media (max-width: 1180px) {
    .reader-inner {
      --reader-pad-y: 24px;
      --reader-pad-x: 24px;
    }
    .raw-inner {
      padding: 24px 24px 24px;
    }
    .quick-reply-hint {
      display: none;
    }
  }

  @media (max-width: 860px) {
    .reader-back {
      display: inline-flex;
    }
  }

  @media (max-width: 620px) {
    .reader-inner {
      --reader-pad-y: 20px;
      --reader-pad-x: 16px;
      padding-bottom: 22px;
    }
    .raw-inner {
      padding: 20px 16px 22px;
    }
    .reader-bar {
      padding: 0 10px;
      gap: 6px;
    }
    .crumb-thread,
    .crumb-sep {
      display: none;
    }
    /* Phone width: back + folder crumb + tabs + 5 action icons must
       fit without clipping the folder name (「收件匣」was cut off).
       Tabs collapse to icon/.md mark and actions shrink. */
    .reader-crumb {
      flex: 1 1 auto;
      min-width: 0;
    }
    .reader-tabs {
      margin: 0;
      flex: none;
    }
    .reader-tabs button {
      padding: 0 7px;
      gap: 0;
      font-size: 0;
    }
    .reader-tabs button :global(svg) {
      width: 15px;
      height: 15px;
    }
    .reader-tabs .md-tab-mark {
      font-size: 9.5px;
    }
    .reader-actions {
      gap: 1px;
    }
    .reader-actions :global(.icon-btn),
    .reader-back {
      width: 30px;
      height: 30px;
      padding: 0;
    }
    /* Subject gets its own full row; labels/toggle wrap below
       instead of squeezing it to a few characters. */
    .thread-subject {
      flex: 1 1 100%;
      font-size: 17px;
      min-width: 0;
      white-space: normal;
      overflow-wrap: anywhere;
    }
    /* Narrow: sender line keeps the full row, date + icon actions
       wrap to their own right-aligned row instead of squeezing. */
    .msg-head {
      flex-wrap: wrap;
      row-gap: 4px;
    }
    .msg-from {
      flex: 1 1 calc(100% - 44px);
    }
    .msg-head-right {
      order: 3;
      margin-left: auto;
    }
    .collapsed-snippet {
      display: none;
    }
    .shortcut-sheet {
      grid-template-columns: repeat(2, minmax(0, 1fr));
    }
    .quick-reply-icon {
      display: none;
    }
    /* Narrow: sticky hit bar must stay one compact row — drop the
       breakdown (still in the list chip hover), tighten spacing so
       count + 上一處/下一處 fit without wrapping or overflow. */
    .search-hit-bar {
      gap: 4px 7px;
      padding: 6px 8px;
    }
    .search-hit-breakdown {
      display: none;
    }
    .search-hit-nav {
      gap: 4px;
    }
    .search-hit-nav button {
      padding: 3px 7px;
    }
  }

  .forward-overlay {
    position: fixed;
    inset: 0;
    z-index: 60;
    display: flex;
    align-items: center;
    justify-content: center;
    padding: 20px;
    background: rgba(var(--ink-rgb), 0.42);
    backdrop-filter: blur(3px);
  }

  .forward-dialog {
    width: min(480px, 100%);
    padding: 22px;
    border-radius: 16px;
    background: var(--card-strong, #fffdf8);
    box-shadow: 0 24px 60px -18px rgba(var(--ink-rgb), 0.45);
    display: flex;
    flex-direction: column;
    gap: 12px;
  }

  .forward-dialog h3 {
    margin: 0;
    font-size: 16px;
    color: var(--ink);
  }

  .forward-subject {
    margin: 0;
    font-size: 12.5px;
    line-height: 1.55;
    color: var(--muted);
  }

  .forward-dialog label {
    display: flex;
    flex-direction: column;
    gap: 5px;
    font-size: 12px;
    font-weight: 700;
    color: var(--ink-2);
  }

  .forward-dialog input,
  .forward-dialog textarea {
    padding: 9px 11px;
    border: 1px solid var(--line);
    border-radius: 10px;
    font: inherit;
    font-size: 13.5px;
    font-weight: 400;
    color: var(--ink);
    background: var(--input-bg);
    resize: vertical;
  }

  .forward-dialog input:focus,
  .forward-dialog textarea:focus {
    outline: 2px solid color-mix(in srgb, var(--forest) 45%, transparent);
    border-color: var(--forest);
  }

  .forward-actions {
    display: flex;
    justify-content: flex-end;
    gap: 8px;
    margin-top: 4px;
  }

  .auth-badge {
    display: inline-flex;
    align-items: center;
    gap: 3px;
    height: 18px;
    padding: 0 6px;
    margin-right: 4px;
    border-radius: 6px;
    font-size: 10px;
    font-weight: 750;
    line-height: 1;
    vertical-align: middle;
  }
  .auth-badge.pass {
    color: var(--success-deep);
    background: rgba(34, 197, 94, 0.16);
  }
  .auth-badge.fail {
    color: #fff;
    background: #dc2626;
  }
  .auth-badge.warn {
    color: var(--warn-text);
    background: rgba(245, 158, 11, 0.2);
  }
  .auth-badge.none {
    color: var(--ink-3);
    background: rgba(var(--ink-rgb), 0.07);
  }
  .auth-raw {
    display: block;
    margin-top: 4px;
    font-family: var(--font-mono);
    font-size: 10px;
    color: var(--muted);
    overflow-wrap: anywhere;
    white-space: pre-wrap;
  }
  .remote-deleted-note {
    display: flex;
    align-items: flex-start;
    gap: 8px;
    margin-bottom: 16px;
    padding: 11px 13px;
    border-radius: 12px;
    border: 1px solid rgba(217, 119, 6, 0.35);
    background: rgba(217, 119, 6, 0.08);
    color: var(--warn-text);
    font-size: 12.5px;
    font-weight: 600;
    line-height: 1.5;
  }
  .auth-warning {
    display: flex;
    align-items: flex-start;
    gap: 8px;
    margin-bottom: 16px;
    padding: 11px 13px;
    border-radius: 12px;
    border: 1px solid rgba(220, 38, 38, 0.35);
    background: rgba(220, 38, 38, 0.08);
    color: var(--danger-deep);
    font-size: 12.5px;
    font-weight: 650;
    line-height: 1.5;
  }
  .invite-card {
    margin-bottom: 18px;
    padding: 15px 16px;
    border-radius: 15px;
    border: 1px solid rgba(var(--forest-rgb), 0.22);
    background: linear-gradient(180deg, rgba(var(--forest-rgb), 0.06), rgba(var(--forest-rgb), 0.02));
  }
  .invite-card.cancelled {
    border-color: rgba(220, 38, 38, 0.3);
    background: rgba(220, 38, 38, 0.05);
  }
  .invite-card.superseded {
    opacity: 0.62;
  }
  .invite-head {
    display: flex;
    align-items: flex-start;
    gap: 11px;
  }
  .invite-icon {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    flex: none;
    width: 36px;
    height: 36px;
    border-radius: 10px;
    color: #fff;
    background: var(--forest-solid, #1e5b48);
  }
  .invite-card.cancelled .invite-icon {
    background: #dc2626;
  }
  .invite-title-block {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 2px;
  }
  .invite-title-block strong {
    font-size: 15px;
    color: var(--ink);
    overflow-wrap: anywhere;
  }
  .invite-method {
    font-size: 11.5px;
    font-weight: 700;
    color: var(--muted);
  }
  .invite-rsvp-state {
    flex: none;
    padding: 3px 8px;
    border-radius: 999px;
    font-size: 11px;
    font-weight: 800;
    color: var(--success-deep);
    background: rgba(34, 197, 94, 0.16);
  }
  .invite-meta {
    display: grid;
    gap: 7px;
    margin: 13px 0 0;
    font-size: 12.5px;
  }
  .invite-meta > div {
    display: flex;
    gap: 10px;
  }
  .invite-meta dt {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    flex: none;
    width: 74px;
    color: var(--faint);
    font-weight: 700;
  }
  .invite-meta dd {
    margin: 0;
    color: var(--ink-2);
    min-width: 0;
    overflow-wrap: anywhere;
  }
  .date-suspect {
    margin-left: 6px;
    font-size: 11px;
    color: var(--ember-deep);
  }
  .invite-rrule {
    display: block;
    margin-top: 2px;
    font-size: 11px;
    color: var(--muted);
    font-family: var(--font-mono);
  }
  .invite-attendees {
    display: flex;
    flex-wrap: wrap;
    gap: 5px;
  }
  .invite-attendee {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    padding: 2px 8px;
    border-radius: 999px;
    background: rgba(var(--ink-rgb), 0.06);
    font-size: 11.5px;
  }
  .invite-attendee em {
    font-style: normal;
    font-weight: 750;
    color: var(--muted);
  }
  .invite-actions {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 8px;
    margin-top: 14px;
    padding-top: 12px;
    border-top: 1px dashed rgba(var(--forest-rgb), 0.2);
  }
  .invite-btn {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    height: 32px;
    padding: 0 14px;
    border-radius: 9px;
    border: 1px solid var(--line-strong, rgba(var(--ink-rgb), 0.18));
    background: var(--card);
    font-size: 12.5px;
    font-weight: 750;
    color: var(--ink-2);
    cursor: pointer;
  }
  .invite-btn:hover:not(:disabled) {
    border-color: var(--forest, #1e5b48);
    color: var(--forest, #1e5b48);
  }
  .invite-btn.accept.active {
    background: #15803d;
    border-color: #15803d;
    color: #fff;
  }
  .invite-btn.decline.active {
    background: #dc2626;
    border-color: #dc2626;
    color: #fff;
  }
  .invite-btn.active:not(.accept):not(.decline) {
    background: rgba(245, 158, 11, 0.25);
    border-color: rgba(245, 158, 11, 0.6);
  }
  .invite-btn:disabled {
    opacity: 0.55;
    cursor: default;
  }
  .invite-busy {
    font-size: 11.5px;
    color: var(--muted);
  }
  .subject-label-remove {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 24px;
    height: 24px;
    margin-top: -2px;
    margin-bottom: -2px;
    margin-right: -4px;
    border-radius: 50%;
    color: inherit;
    opacity: 0.55;
    transition: opacity 0.12s var(--ease), background-color 0.12s var(--ease);
  }

  .subject-label-remove:hover:not(:disabled) {
    opacity: 1;
    background: rgba(var(--ink-rgb), 0.14);
  }
  .reader-view-toggle {
    display: inline-flex;
    flex: none;
    gap: 2px;
    margin-left: auto;
    padding: 2px;
    border-radius: 8px;
    border: 1px solid var(--line);
    background: var(--card);
  }
  .reader-view-toggle button {
    min-height: 24px;
    padding: 2px 8px;
    border-radius: 6px;
    font-size: 11px;
    font-weight: 700;
    color: var(--muted);
    white-space: nowrap;
  }
  .reader-view-toggle button.active {
    color: var(--forest);
    background: var(--forest-mist);
  }
  .html-view-frame {
    width: 100%;
    /* Sandboxed without allow-same-origin, so the parent cannot
       measure content height; size to the viewport instead and
       let the frame scroll internally. White paper stays white
       in dark theme so bank/newsletter layouts stay readable. */
    height: clamp(480px, 72vh, 920px);
    border: 1px solid var(--line);
    border-radius: 12px;
    background: #fff;
    color-scheme: light;
  }
  .html-retry-btn {
    margin-left: 8px;
    padding: 2px 10px;
    border-radius: 7px;
    border: 1px solid var(--line);
    background: var(--card);
    color: var(--forest);
    font-size: 12px;
    font-weight: 700;
  }
  .html-view-note {
    font-size: 13px;
    color: var(--muted);
  }
  .remote-img-banner {
    display: flex;
    align-items: center;
    gap: 8px;
    flex-wrap: wrap;
    margin: 0 0 14px;
    padding: 9px 12px;
    border-radius: 11px;
    font-size: 12px;
    font-weight: 600;
    color: var(--ink-2);
    background: rgba(var(--gold-rgb), 0.13);
    border: 1px solid rgba(var(--gold-rgb), 0.35);
  }
  .remote-img-banner span {
    flex: 1;
    min-width: 180px;
  }
  .remote-img-banner button {
    flex: none;
    padding: 5px 11px;
    border-radius: 8px;
    font-size: 12px;
    font-weight: 800;
    color: var(--forest);
    background: rgba(var(--card-rgb), 0.85);
    border: 1px solid rgba(var(--forest-rgb), 0.35);
  }

  /* ---------- Compact density (Outlook-like) ---------- */
  :global(html[data-density='compact']) .reader-inner {
    --reader-pad-y: 10px;
    --reader-pad-x: 26px;
    padding-bottom: 20px;
  }
  :global(html[data-density='compact']) .subject-block {
    padding-bottom: 7px;
  }
  :global(html[data-density='compact']) .thread-subject {
    font-size: 17px;
  }
  :global(html[data-density='compact']) .messages {
    padding-top: 8px;
  }
  :global(html[data-density='compact']) .message-card + .message-card {
    margin-top: 10px;
    padding-top: 10px;
  }
  :global(html[data-density='compact']) .older-row + .message-card {
    margin-top: 8px;
    padding-top: 8px;
  }
  :global(html[data-density='compact']) .msg-head {
    gap: 8px;
  }
  :global(html[data-density='compact']) .msg-action-btn {
    width: 26px;
    height: 26px;
  }
  :global(html[data-density='compact']) .attachments {
    gap: 6px;
    margin-top: 7px;
  }
  :global(html[data-density='compact']) .msg-body {
    margin-top: 8px;
  }
  :global(html[data-density='compact']) .collapsed-head {
    padding: 5px 9px;
  }
  :global(html[data-density='compact']) .older-row {
    padding: 6px 11px;
  }

</style>
