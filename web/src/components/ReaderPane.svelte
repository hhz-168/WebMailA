<script lang="ts">
  import {
    Archive,
    Check,
    ChevronDown,
    ChevronLeft,
    ChevronUp,
    Copy,
    Flag,
    Forward,
    Inbox,
    Mail,
    MailOpen,
    Paperclip,
    Pencil,
    Reply,
    ReplyAll,
    RotateCcw,
    RotateCw,
    Star,
    Trash2
  } from '@lucide/svelte'
  import Avatar from './Avatar.svelte'
  import MarkdownView from './MarkdownView.svelte'
  import AttachmentCard from './AttachmentCard.svelte'
  import type { AppInfo, Attachment, BulkAction, Email, LabelInfo, ThreadDetail, ThreadSummary } from '@/lib/types'
  import { isPreviewableAttachment } from '@/lib/attachmentPreview'
  import {
    KEYBOARD_HINTS,
    contactLabel,
    contactName,
    firstName,
    folderLabel,
    formatFullDate,
    formatRelative,
    formatShortDate,
    previewText
  } from '@/lib/format'
  import { api, copyText } from '@/lib/api'
  import { pushToast } from '@/lib/toast.svelte'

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
    onViewAttachment: (emailId: string, attachment: Attachment) => void
    onOpenOffice: (emailId: string, attachment: Attachment, mode: 'edit' | 'view') => void
    onDownload: (emailId: string, attachment: Attachment) => void
    onBack: () => void
    onCompose: () => void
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
    onViewAttachment,
    onOpenOffice,
    onDownload,
    onBack,
    onCompose
  }: Props = $props()

  let expandedIds = $state<Set<string>>(new Set())
  let detailIds = $state<Set<string>>(new Set())
  let tab = $state<'message' | 'markdown'>('message')
  let scrollEl: HTMLDivElement | undefined = $state()
  let markdownText = $state('')
  let markdownLoading = $state(false)
  let markdownError = $state('')
  let markdownEmailId = $state<string | null>(null)
  let copiedRaw = $state(false)
  let copyTimer: ReturnType<typeof setTimeout> | undefined

  let lastThreadId: string | null = null
  let lastLatestId: string | null = null
  let lastScrollThreadId: string | null = null
  let markdownSeq = 0

  const messages = $derived(thread?.messages ?? [])
  const latest = $derived(messages.length > 0 ? messages[messages.length - 1] : null)
  const latestFolder = $derived(latest?.folder ?? summary?.latestFolder ?? 'inbox')
  const moveToInbox = $derived(
    latestFolder === 'trash' || latestFolder === 'junk' || latestFolder === 'archive'
  )
  const participants = $derived(summary?.participants ?? [])

  $effect(() => {
    const id = thread?.id ?? null
    const msgs = thread?.messages ?? []
    const latestId = msgs.length > 0 ? msgs[msgs.length - 1].id : null
    if (id !== lastThreadId) {
      lastThreadId = id
      lastLatestId = latestId
      expandedIds = new Set(latestId ? [latestId] : [])
      detailIds = new Set()
      tab = 'message'
      markdownText = ''
      markdownError = ''
      markdownEmailId = null
      markdownLoading = false
      markdownSeq += 1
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
  $effect(() => {
    if (tab !== 'markdown') return
    const target = latest
    if (!target) return
    if (markdownEmailId === target.id && (markdownText || markdownLoading)) return
    void loadMarkdown(target.id)
  })

  async function loadMarkdown(emailId: string) {
    const seq = ++markdownSeq
    markdownEmailId = emailId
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

  function previewNames(list: Array<{ name: string; email: string }>): string {
    const names = list.map((c) => contactName(c))
    if (names.length === 0) return '你'
    if (names.length === 1) return names[0]
    if (names.length === 2) return `${names[0]}、${names[1]}`
    return `${names[0]}、${names[1]} 等 ${names.length} 人`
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
</script>

<section class="reader" aria-label="閱讀窗格">
  <div class="reader-bar">
    <button type="button" class="icon-btn reader-back" onclick={onBack} title="回到郵件列表" aria-label="回到郵件列表">
      <ChevronLeft size={19} />
    </button>
    <div class="reader-crumb">
      <span class="crumb-folder">{folderLabel(latestFolder)}</span>
      {#if messages.length > 1}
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
        {#if tab === 'message'}
          <button
            type="button"
            class="icon-btn"
            class:is-starred={summary.starred}
            onclick={() => onToggleStar(summary)}
            title={summary.starred ? '移除星號' : '加上星號 (S)'}
            aria-label={summary.starred ? '移除星號' : '加上星號'}
            aria-pressed={summary.starred}
          >
            <Star size={17} strokeWidth={2} fill={summary.starred ? 'currentColor' : 'none'} />
          </button>
          <button
            type="button"
            class="icon-btn"
            class:is-important={summary.important}
            onclick={() => onToggleImportant(summary)}
            title={summary.important ? '取消重要標記' : '標示為重要'}
            aria-label={summary.important ? '取消重要標記' : '標示為重要'}
            aria-pressed={summary.important}
          >
            <Flag size={16} strokeWidth={2} fill={summary.important ? 'currentColor' : 'none'} />
          </button>
          <button
            type="button"
            class="icon-btn"
            onclick={() => onQuickAction(summary, summary.unread ? 'markRead' : 'markUnread')}
            title={summary.unread ? '標示為已讀' : '標示為未讀'}
            aria-label={summary.unread ? '標示為已讀' : '標示為未讀'}
          >
            {#if summary.unread}
              <MailOpen size={16} />
            {:else}
              <Mail size={16} />
            {/if}
          </button>
          {#if latestFolder === 'drafts'}
            <button
              type="button"
              class="icon-btn"
              onclick={() => onQuickAction(summary, 'delete')}
              title="刪除草稿"
              aria-label="刪除草稿"
            >
              <Trash2 size={16} />
            </button>
          {:else}
            {#if latestFolder !== 'sent'}
              {#if moveToInbox}
                <button
                  type="button"
                  class="icon-btn"
                  onclick={() => onQuickAction(summary, 'inbox')}
                  title="移回收件匣"
                  aria-label="移回收件匣"
                >
                  <RotateCcw size={16} />
                </button>
              {:else}
                <button
                  type="button"
                  class="icon-btn"
                  onclick={() => onQuickAction(summary, 'archive')}
                  title="封存 (E)"
                  aria-label="封存"
                >
                  <Archive size={16} />
                </button>
              {/if}
            {/if}
            <button
              type="button"
              class="icon-btn"
              onclick={() => onQuickAction(summary, latestFolder === 'trash' ? 'delete' : 'trash')}
              title={latestFolder === 'trash' ? '永久刪除' : '移至垃圾桶 (#)'}
              aria-label={latestFolder === 'trash' ? '永久刪除' : '移至垃圾桶'}
            >
              <Trash2 size={16} />
            </button>
          {/if}
        {/if}
      {/if}
    </div>
  </div>

  {#if loading && !thread}
    <div class="reader-skeleton" aria-label="正在載入郵件" aria-busy="true">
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
        在左側挑選對話開始閱讀。信件會以 Markdown 儲存在你的硬碟，插圖只在你看到時才載入，Office 附件可直接用 OnlyOffice 開啟。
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
        <header class="subject-block">
          <div class="subject-eyebrow">
            {#if summary}
              {#each summary.labels as lid (lid)}
                {@const lm = labelMeta(lid)}
                <span class="subject-label" style={`--tag-color:${lm.color}`}>
                  <span class="subject-label-dot" style:background={lm.color}></span>
                  {lm.name}
                </span>
              {/each}
              {#if summary.draft}<span class="subject-chip draft">草稿</span>{/if}
              {#if summary.important}<span class="subject-chip important">重要</span>{/if}
            {/if}
            <span class="subject-eyebrow-date">{latest ? formatFullDate(latest.date) : ''}</span>
          </div>

          <h1 class="thread-subject">{thread.subject}</h1>

          <div class="subject-meta">
            <div class="subject-people">
              <div class="avatar-stack" aria-hidden="true">
                {#each participants.slice(0, 4) as p, i (p.email + i)}
                  <span class="stack-item" style={`z-index:${10 - i}`}>
                    <Avatar name={contactName(p)} email={p.email} size={26} />
                  </span>
                {/each}
              </div>
              <div class="subject-people-text">
                <span class="people-names">{previewNames(participants)}</span>
                <span class="people-sub">
                  {messages.length > 1 ? `共 ${messages.length} 封郵件 · ` : ''}最後更新 {latest ? formatRelative(latest.date) : ''}
                </span>
              </div>
            </div>
            {#if latest && latest.folder !== 'drafts'}
              <div class="subject-actions">
                <button type="button" class="subject-action-btn primary" onclick={() => onReply(latest)}>
                  <Reply size={14} strokeWidth={2.1} />
                  回覆
                </button>
                <button type="button" class="subject-action-btn" onclick={() => onReplyAll(latest)} title="全部回覆">
                  <ReplyAll size={14} strokeWidth={2.1} />
                  <span class="action-label">全部回覆</span>
                </button>
                <button type="button" class="subject-action-btn" onclick={() => onForward(latest)} title="轉寄">
                  <Forward size={14} strokeWidth={2.1} />
                  <span class="action-label">轉寄</span>
                </button>
              </div>
            {/if}
          </div>
        </header>

        <div class="messages">
          {#each messages as msg, idx (msg.id)}
            {@const isLatest = idx === messages.length - 1}
            {@const expanded = expandedIds.has(msg.id)}
            {@const detailsOpen = detailIds.has(msg.id)}
            {#if expanded}
              <article class="message-card expanded" class:latest={isLatest}>
                <div class="msg-head">
                  <Avatar name={isMe(msg.from.email) ? accountName : contactName(msg.from)} email={msg.from.email} size={42} />
                  <div class="msg-from">
                    <div class="msg-from-line">
                      <span class="msg-sender">{isMe(msg.from.email) ? accountName : contactName(msg.from)}</span>
                      {#if isMe(msg.from.email)}<span class="you-chip">你</span>{/if}
                      {#if !msg.read}<span class="unread-pill">未讀</span>{/if}
                      {#if msg.folder === 'drafts'}<span class="draft-pill">草稿</span>{/if}
                    </div>
                    <div class="msg-to-line">
                      <span class="truncate">寄給 {joinedRecipients(msg.to)}{#if msg.cc.length > 0} · 副本 {joinedRecipients(msg.cc)}{/if}</span>
                      <button type="button" class="details-toggle" onclick={() => toggleDetails(msg.id)} aria-expanded={detailsOpen}>
                        {detailsOpen ? '收起' : '詳細'}
                        {#if detailsOpen}<ChevronUp size={12} />{:else}<ChevronDown size={12} />{/if}
                      </button>
                    </div>
                    {#if detailsOpen}
                      <dl class="msg-details">
                        <div><dt>寄件人</dt><dd>{contactLabel(msg.from)}</dd></div>
                        <div><dt>收件人</dt><dd>{msg.to.map(contactLabel).join('、') || '（無）'}</dd></div>
                        {#if msg.cc.length > 0}<div><dt>副本</dt><dd>{msg.cc.map(contactLabel).join('、')}</dd></div>{/if}
                        {#if msg.bcc.length > 0}<div><dt>密件副本</dt><dd>{msg.bcc.map(contactLabel).join('、')}</dd></div>{/if}
                        <div><dt>日期</dt><dd>{formatFullDate(msg.date)}</dd></div>
                        <div><dt>檔案</dt><dd class="mono">{rawPath(msg)}</dd></div>
                      </dl>
                    {/if}
                  </div>
                  <div class="msg-head-right">
                    <span class="msg-date" title={formatFullDate(msg.date)}>{formatShortDate(msg.date)}</span>
                    {#if !isLatest}
                      <button
                        type="button"
                        class="icon-btn icon-btn-sm"
                        onclick={() => toggleExpanded(msg.id)}
                        title="收合這封郵件"
                        aria-label="收合這封郵件"
                      >
                        <ChevronUp size={15} />
                      </button>
                    {/if}
                  </div>
                </div>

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

                  <MarkdownView markdown={msg.bodyMd} />

                  {#if msg.attachments.length > 0}
                    <div class="attachments">
                      <div class="attachments-title">
                        <Paperclip size={14} strokeWidth={2.1} />
                        <span>附件</span>
                        <span class="attachments-count">{msg.attachments.length}</span>
                        {#if msg.attachments.some((a) => isPreviewableAttachment(a.name, a.kind))}
                          <span class="attachments-hint">點「檢視」免下載唯讀開啟</span>
                        {/if}
                      </div>
                      <div class="attachment-grid">
                        {#each msg.attachments as att (att.id)}
                          <AttachmentCard
                            attachment={att}
                            emailId={msg.id}
                            onlyofficeEnabled={appInfo?.onlyofficeEnabled ?? false}
                            onView={onViewAttachment}
                            {onOpenOffice}
                            {onDownload}
                          />
                        {/each}
                      </div>
                    </div>
                  {/if}

                  {#if !isLatest && msg.folder !== 'drafts'}
                    <div class="msg-inline-actions">
                      <button type="button" class="inline-reply-btn" onclick={() => onReply(msg)}>
                        <Reply size={14} />
                        回覆這封
                      </button>
                      <button type="button" class="inline-reply-btn" onclick={() => toggleExpanded(msg.id)}>
                        <ChevronUp size={14} />
                        收合
                      </button>
                    </div>
                  {/if}
                </div>
              </article>
            {:else}
              <article class="message-card collapsed">
                <button type="button" class="collapsed-head" onclick={() => expand(msg.id)} aria-expanded="false">
                  <Avatar name={isMe(msg.from.email) ? accountName : contactName(msg.from)} email={msg.from.email} size={30} />
                  <div class="collapsed-main">
                    <div class="collapsed-line">
                      <span class="collapsed-sender">{isMe(msg.from.email) ? accountName : contactName(msg.from)}</span>
                      <span class="collapsed-snippet truncate">{previewText(msg.snippet || msg.bodyMd, 90)}</span>
                    </div>
                    <div class="collapsed-sub">
                      {#if !msg.read}<span class="unread-dot"></span>{/if}
                      {formatShortDate(msg.date)}
                      {#if msg.attachments.length > 0}
                        <span class="collapsed-att"><Paperclip size={11} /> {msg.attachments.length}</span>
                      {/if}
                    </div>
                  </div>
                  <span class="collapsed-expand"><ChevronDown size={16} /></span>
                </button>
              </article>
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
          此對話的每一封郵件都已存成 Markdown 檔案（{rawPath(latest)}）
        </footer>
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
      radial-gradient(720px 420px at 92% -4%, rgba(230, 240, 233, 0.7), transparent 65%),
      linear-gradient(180deg, #fcfaf6 0%, #faf7f1 100%);
  }

  .reader-bar {
    flex: none;
    display: flex;
    align-items: center;
    gap: 10px;
    height: 52px;
    padding: 0 16px 0 14px;
    background: rgba(252, 250, 246, 0.86);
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
    font-size: 12px;
    font-weight: 650;
    color: var(--muted);
    white-space: nowrap;
  }

  .crumb-folder {
    color: var(--forest);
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
    background: rgba(20, 33, 26, 0.055);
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
    box-shadow: 0 2px 8px -3px rgba(20, 33, 26, 0.22);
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
    background: var(--ember);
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
    max-width: 840px;
    margin: 0 auto;
    padding: 30px 34px 28px;
    animation: fade-up 0.32s var(--ease-out);
  }

  /* ---------- Subject block ---------- */
  .subject-block {
    padding-bottom: 22px;
    border-bottom: 1px solid var(--line);
  }

  .subject-eyebrow {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 6px;
    min-height: 22px;
  }

  .subject-label {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    height: 22px;
    padding: 0 8px;
    border-radius: 7px;
    font-size: 11px;
    font-weight: 700;
    color: var(--ink-2);
    background: color-mix(in srgb, var(--tag-color) 11%, transparent);
  }

  .subject-label-dot {
    width: 6px;
    height: 6px;
    border-radius: 50%;
  }

  .subject-chip {
    display: inline-flex;
    align-items: center;
    height: 22px;
    padding: 0 8px;
    border-radius: 7px;
    font-size: 11px;
    font-weight: 750;
  }

  .subject-chip.draft {
    color: var(--ember-deep);
    background: var(--ember-soft);
  }

  .subject-chip.important {
    color: #855c0d;
    background: rgba(196, 149, 43, 0.17);
  }

  .subject-eyebrow-date {
    margin-left: auto;
    font-size: 11.5px;
    font-weight: 600;
    color: var(--faint);
    font-variant-numeric: tabular-nums;
  }

  .thread-subject {
    margin: 10px 0 0;
    font-family: var(--font-display);
    font-size: clamp(26px, 2.4vw, 34px);
    font-weight: 620;
    line-height: 1.22;
    letter-spacing: -0.025em;
    color: var(--ink);
    text-wrap: balance;
    overflow-wrap: anywhere;
  }

  .subject-meta {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 14px;
    margin-top: 18px;
    flex-wrap: wrap;
  }

  .subject-people {
    display: flex;
    align-items: center;
    gap: 10px;
    min-width: 0;
  }

  .avatar-stack {
    display: flex;
    align-items: center;
    padding-left: 4px;
    flex: none;
  }

  .stack-item {
    margin-left: -6px;
    border-radius: 50%;
    box-shadow: 0 0 0 2px var(--surface);
  }

  .subject-people-text {
    display: flex;
    flex-direction: column;
    line-height: 1.3;
    min-width: 0;
  }

  .people-names {
    font-size: 13px;
    font-weight: 750;
    color: var(--ink);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .people-sub {
    font-size: 11.5px;
    font-weight: 550;
    color: var(--muted);
  }

  .subject-actions {
    display: flex;
    align-items: center;
    gap: 5px;
    flex: none;
  }

  .subject-action-btn {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    height: 32px;
    padding: 0 11px;
    border-radius: 10px;
    font-size: 12px;
    font-weight: 700;
    color: var(--ink-2);
    background: rgba(20, 33, 26, 0.055);
    transition:
      background-color 0.15s var(--ease),
      color 0.15s var(--ease),
      transform 0.15s var(--ease);
  }

  .subject-action-btn:hover {
    background: rgba(20, 33, 26, 0.095);
    color: var(--ink);
  }

  .subject-action-btn:active {
    transform: scale(0.97);
  }

  .subject-action-btn.primary {
    color: #fffaf3;
    background: linear-gradient(180deg, #2b7560, var(--forest));
    box-shadow: 0 8px 16px -10px rgba(30, 91, 72, 0.65);
  }

  .subject-action-btn.primary:hover {
    color: #fffaf3;
    filter: brightness(1.07);
  }

  /* ---------- Messages ---------- */
  .messages {
    padding-top: 22px;
  }

  .message-card + .message-card {
    margin-top: 22px;
    padding-top: 22px;
    border-top: 1px solid var(--line);
  }

  .message-card.collapsed {
    padding: 0;
    border-top: none !important;
    margin-top: 8px !important;
  }

  .msg-head {
    display: flex;
    align-items: flex-start;
    gap: 12px;
  }

  .msg-from {
    flex: 1;
    min-width: 0;
  }

  .msg-from-line {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 6px;
    min-height: 21px;
  }

  .msg-sender {
    font-size: 14px;
    font-weight: 800;
    color: var(--ink);
    letter-spacing: -0.005em;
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
    background: rgba(20, 33, 26, 0.07);
  }

  .unread-pill {
    color: #fff;
    background: var(--ember);
  }

  .draft-pill {
    color: var(--ember-deep);
    background: var(--ember-soft);
  }

  .msg-to-line {
    display: flex;
    align-items: center;
    gap: 6px;
    margin-top: 1px;
    font-size: 11.5px;
    color: var(--muted);
    min-width: 0;
  }

  .details-toggle {
    display: inline-flex;
    align-items: center;
    gap: 2px;
    flex: none;
    height: 20px;
    padding: 0 5px;
    border-radius: 6px;
    font-size: 10.5px;
    font-weight: 700;
    color: var(--forest);
    background: rgba(30, 91, 72, 0.08);
  }

  .details-toggle:hover {
    background: rgba(30, 91, 72, 0.15);
  }

  .msg-details {
    display: grid;
    gap: 5px;
    margin: 9px 0 0;
    padding: 10px 12px;
    border-radius: 11px;
    background: rgba(20, 33, 26, 0.035);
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
    gap: 2px;
    flex: none;
  }

  .msg-date {
    font-size: 11.5px;
    font-weight: 600;
    color: var(--faint);
    white-space: nowrap;
    font-variant-numeric: tabular-nums;
  }

  .msg-body {
    margin-top: 18px;
  }

  .draft-banner {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    margin-bottom: 16px;
    padding: 11px 12px 11px 15px;
    border-radius: 14px;
    background: linear-gradient(90deg, var(--ember-soft), rgba(252, 232, 220, 0.45));
    border: 1px solid rgba(242, 107, 58, 0.18);
  }

  .draft-banner div {
    display: flex;
    flex-direction: column;
    line-height: 1.35;
  }

  .draft-banner strong {
    font-size: 12.5px;
    font-weight: 800;
    color: #8f371a;
  }

  .draft-banner span {
    font-size: 11.5px;
    color: #9b5537;
  }

  .draft-banner .btn {
    height: 32px;
    flex: none;
    padding: 0 12px;
    font-size: 12px;
  }

  .attachments {
    margin-top: 26px;
    padding-top: 18px;
    border-top: 1px dashed var(--line-strong);
  }

  .attachments-title {
    display: flex;
    align-items: center;
    gap: 6px;
    margin-bottom: 10px;
    font-size: 12px;
    font-weight: 750;
    color: var(--ink-2);
    letter-spacing: 0.01em;
  }

  .attachments-title :global(svg) {
    color: var(--muted);
  }

  .attachments-count {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    min-width: 19px;
    height: 18px;
    padding: 0 5px;
    border-radius: 6px;
    font-size: 10px;
    font-weight: 750;
    color: var(--ink-3);
    background: rgba(20, 33, 26, 0.07);
  }

  .attachments-hint {
    margin-left: auto;
    font-size: 10.5px;
    font-weight: 600;
    color: var(--faint);
  }

  .attachment-grid {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(280px, 1fr));
    gap: 8px;
  }

  .msg-inline-actions {
    display: flex;
    align-items: center;
    gap: 6px;
    margin-top: 20px;
  }

  .inline-reply-btn {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    height: 30px;
    padding: 0 10px;
    border-radius: 9px;
    font-size: 11.5px;
    font-weight: 650;
    color: var(--ink-3);
    background: rgba(20, 33, 26, 0.05);
    transition:
      background-color 0.15s var(--ease),
      color 0.15s var(--ease);
  }

  .inline-reply-btn:hover {
    color: var(--ink);
    background: rgba(20, 33, 26, 0.09);
  }

  /* ---------- Collapsed history ---------- */
  .collapsed-head {
    display: flex;
    align-items: center;
    gap: 10px;
    width: 100%;
    padding: 10px 12px;
    border-radius: 14px;
    background: rgba(255, 254, 251, 0.7);
    border: 1px solid var(--line);
    text-align: left;
    transition:
      background-color 0.16s var(--ease),
      border-color 0.16s var(--ease),
      box-shadow 0.16s var(--ease);
  }

  .collapsed-head:hover {
    background: var(--card-strong);
    border-color: rgba(30, 91, 72, 0.24);
    box-shadow: 0 10px 22px -20px rgba(20, 45, 34, 0.4);
  }

  .collapsed-main {
    flex: 1;
    min-width: 0;
  }

  .collapsed-line {
    display: flex;
    align-items: baseline;
    gap: 7px;
    min-width: 0;
  }

  .collapsed-sender {
    flex: none;
    font-size: 12.5px;
    font-weight: 750;
    color: var(--ink);
  }

  .collapsed-snippet {
    font-size: 12px;
    color: var(--muted);
  }

  .collapsed-sub {
    display: flex;
    align-items: center;
    gap: 6px;
    margin-top: 2px;
    font-size: 10.5px;
    font-weight: 600;
    color: var(--faint);
  }

  .unread-dot {
    width: 6px;
    height: 6px;
    border-radius: 50%;
    background: var(--ember);
  }

  .collapsed-att {
    display: inline-flex;
    align-items: center;
    gap: 2px;
  }

  .collapsed-expand {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 26px;
    height: 26px;
    flex: none;
    border-radius: 8px;
    color: var(--muted);
    background: rgba(20, 33, 26, 0.045);
  }

  /* ---------- Quick reply ---------- */
  .quick-reply {
    display: flex;
    align-items: center;
    gap: 8px;
    margin-top: 28px;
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
    background: rgba(20, 33, 26, 0.045);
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
    border-color: rgba(30, 91, 72, 0.24);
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
    background: rgba(20, 33, 26, 0.045);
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
    box-shadow: 0 0 0 3px rgba(42, 122, 98, 0.12);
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
    background: linear-gradient(165deg, #162a22 0%, #0d1c16 100%);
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
    background: rgba(242, 107, 58, 0.82);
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
    border: 1.5px dashed rgba(30, 91, 72, 0.2);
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
    border-color: rgba(242, 107, 58, 0.15);
  }

  .stage-sheet {
    position: absolute;
    display: flex;
    flex-direction: column;
    gap: 8px;
    padding: 18px 18px;
    border-radius: 16px;
    background: #fffdf8;
    border: 1px solid rgba(20, 33, 26, 0.08);
    box-shadow: 0 24px 44px -28px rgba(20, 40, 30, 0.45);
  }

  .sheet-back {
    width: 132px;
    height: 128px;
    left: 28px;
    top: 42px;
    transform: rotate(-8deg);
    background: linear-gradient(160deg, #f1eadc, #faf5eb);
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
    background: rgba(20, 33, 26, 0.09);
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
    background: linear-gradient(160deg, #2f7d66, var(--forest));
    box-shadow: 0 8px 16px -8px rgba(30, 91, 72, 0.6);
  }

  .sheet-dot {
    position: absolute;
    right: 14px;
    bottom: 14px;
    width: 12px;
    height: 12px;
    border-radius: 50%;
    background: var(--ember);
    box-shadow: 0 0 0 4px rgba(242, 107, 58, 0.16);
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
    background: var(--ember);
    transform: rotate(-5deg);
  }

  .chip-office {
    right: 0;
    bottom: 14px;
    color: var(--forest);
    background: var(--card-strong);
    border: 1px solid rgba(30, 91, 72, 0.16);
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
    background: rgba(255, 254, 251, 0.66);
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
    .reader-inner,
    .raw-inner {
      padding: 24px 24px 24px;
    }
    .action-label {
      display: none;
    }
    .subject-action-btn {
      padding: 0 9px;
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
    .reader-inner,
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
    .subject-eyebrow-date {
      display: none;
    }
    .shortcut-sheet {
      grid-template-columns: repeat(2, minmax(0, 1fr));
    }
    .attachment-grid {
      grid-template-columns: minmax(0, 1fr);
    }
    .msg-head-right {
      flex-direction: column-reverse;
      align-items: flex-end;
    }
    .quick-reply-icon {
      display: none;
    }
  }
</style>
