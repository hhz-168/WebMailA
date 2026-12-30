<script lang="ts">
  import { onDestroy, onMount, tick } from 'svelte'
  import {
    Bold,
    Code,
    Eye,
    File as FileIcon,
    FileArchive,
    FileImage,
    FileSpreadsheet,
    FileText,
    Heading2,
    ImagePlus,
    Italic,
    Link,
    List,
    ListOrdered,
    Paperclip,
    Presentation,
    Quote,
    RotateCw,
    Save,
    Send,
    SquarePen,
    Strikethrough,
    Trash2,
    UploadCloud,
    X
  } from '@lucide/svelte'
  import RecipientField from './RecipientField.svelte'
  import AttachmentViewerModal from './AttachmentViewerModal.svelte'
  import OnlyOfficeModal from './OnlyOfficeModal.svelte'
  import type { AppInfo, Attachment, ComposeMode, Contact, UploadInfo } from '@/lib/types'
  import { MOD_KEY } from '@/lib/format'
  import { api, apiUrl, attachmentUrl, uploadAttachment, uploadUrl } from '@/lib/api'
  import { pushToast } from '@/lib/toast.svelte'
  import { pushNotification } from '@/lib/notifications.svelte'
  import { confirmDialog } from '@/lib/confirm.svelte'
  import { isImeComposing } from '@/lib/ime'
  import {
    dataUriToFile,
    planClipboardPaste,
    preparePastedHtml,
    resolvePastedImageToken,
    type PastedImageUpload
  } from '@/lib/clipboardPaste'
  import { modalTrap } from '@/lib/modal'
  import { isPreviewableAttachment } from '@/lib/attachmentPreview'
  import { currentLocale, intlLocale, t, translateServerError } from '@/lib/i18n.svelte'
  import {
    editorHtmlToMarkdown,
    escapeHtml,
    htmlAttr,
    markdownToEditorHtml,
    sanitizeEditorHtml,
    toEditorImageSrc
  } from '@/lib/richEditor'

  interface ComposeAttachment extends UploadInfo {
    previewUrl: string
    /** True for staged uploads; false for attachments already committed to a draft. */
    staged: boolean
  }

  interface OfficeTarget {
    uploadId: string | null
    emailId: string | null
    attachment: Attachment | UploadInfo
  }

  const AUTO_SAVE_MS = 12_000

  interface Props {
    mode: ComposeMode
    initialTo: string[]
    initialCc?: string[]
    initialBcc?: string[]
    initialSubject?: string
    initialBody?: string
    replyToThreadId?: string | null
    replyToEmailId?: string | null
    draftId?: string | null
    initialAttachments?: Attachment[]
    contacts: Contact[]
    appInfo?: AppInfo | null
    onSent: (result: { id: string; threadId: string }, mode: ComposeMode) => void
    onClosed: (info: { draftSaved: boolean }) => void
  }

  let {
    mode,
    initialTo,
    initialCc = [],
    initialBcc = [],
    initialSubject = '',
    initialBody = '',
    replyToThreadId = null,
    replyToEmailId = null,
    draftId: incomingDraftId = null,
    initialAttachments = [],
    contacts,
    appInfo = null,
    onSent,
    onClosed
  }: Props = $props()

  let to = $state<string[]>([...initialTo])
  let cc = $state<string[]>([...initialCc])
  let bcc = $state<string[]>([...initialBcc])
  let subject = $state(initialSubject)
  let bodyMd = $state(initialBody)
  let draftId = $state<string | null>(incomingDraftId)

  let showCc = $state(initialCc.length > 0)
  let showBcc = $state(initialBcc.length > 0)
  let touched = $state(false)
  let sending = $state(false)
  // Synchronous send guard: set before any await (recipient flush,
  // no-subject confirm) so a double-click / Ctrl+Enter repeat during
  // those awaits cannot start a second send of the same draft.
  let sendGuard = false
  // Edit version for baseline snapshots: a save that raced further
  // typing must not mark the newer edits as saved.
  let editVersion = 0
  let saving = $state(false)
  let lastSavedAt = $state<Date | null>(null)
  let saveFailed = $state(false)
  let closing = $state(false)
  let errorMessage = $state('')
  let uploading = $state(0)
  let pasteSeq = 0
  let dragOver = $state(false)
  let previewAtt = $state<ComposeAttachment | null>(null)
  let officeTarget = $state<OfficeTarget | null>(null)
  let autoSaveTimer: ReturnType<typeof setTimeout> | undefined

  // ----- WYSIWYG editor state -----
  let sourceMode = $state(false)
  let editorEmpty = $state(!initialBody.trim())
  let editorEl: HTMLDivElement | undefined = $state()
  let sourceEl: HTMLTextAreaElement | undefined = $state()
  let savedRange: Range | null = null
  let linkBarOpen = $state(false)
  let linkUrl = $state('')
  let linkInputEl: HTMLInputElement | undefined = $state()

  let fmtBold = $state(false)
  let fmtItalic = $state(false)
  let fmtStrike = $state(false)
  let fmtUl = $state(false)
  let fmtOl = $state(false)
  let fmtH2 = $state(false)
  let fmtQuote = $state(false)
  let fmtPre = $state(false)
  let fmtLink = $state(false)

  let attachments = $state<ComposeAttachment[]>(
    initialAttachments.map((a) => ({
      id: a.id,
      name: a.name,
      mime: a.mime,
      size: a.size,
      kind: a.kind,
      office: a.office,
      staged: false,
      previewUrl: incomingDraftId ? attachmentUrl(incomingDraftId, a.id) : apiUrl(`/api/uploads/${a.id}`)
    }))
  )

  // Snapshots used to detect edits after a save/auto-save; compared with current fields.
  let baselineTo = [...initialTo]
  let baselineCc = [...initialCc]
  let baselineBcc = [...initialBcc]
  let baselineSubject = initialSubject
  let baselineBody = initialBody
  let baselineAttachmentKey = initialAttachments.map((a) => a.id).join('|')

  let fileInput: HTMLInputElement | undefined = $state()
  let imageInput: HTMLInputElement | undefined = $state()
  let toField: any = $state()
  let ccField: any = $state()
  let bccField: any = $state()

  const title = $derived(
    mode === 'reply'
      ? t('回覆')
      : mode === 'replyAll'
        ? t('全部回覆')
        : mode === 'forward'
          ? t('轉寄')
          : mode === 'draft'
            ? t('編輯草稿')
            : t('新郵件')
  )

  const submitHint = $derived(`${MOD_KEY} ↵`)

  function snapshotBaseline() {
    baselineTo = [...to]
    baselineCc = [...cc]
    baselineBcc = [...bcc]
    baselineSubject = subject
    baselineBody = bodyMd
    baselineAttachmentKey = attachments.map((a) => a.id).join('|')
    touched = false
  }

  function hasContent(): boolean {
    return (
      to.length > 0 ||
      subject.trim().length > 0 ||
      bodyMd.trim().length > 0 ||
      attachments.length > 0
    )
  }

  function scheduleAutoSave() {
    if (autoSaveTimer) clearTimeout(autoSaveTimer)
    autoSaveTimer = setTimeout(() => {
      autoSaveTimer = undefined
      void autoSaveDraft()
    }, AUTO_SAVE_MS)
  }

  async function autoSaveDraft() {
    if (saving || sending || closing || uploading > 0) return
    if (!sourceMode) syncFromEditor({ mark: false })
    if (!hasContent() || !isDirty()) return
    await saveDraft({ silent: true })
  }

  function markTouched() {
    editVersion += 1
    touched = true
    saveFailed = false
    errorMessage = ''
    scheduleAutoSave()
  }

  // ---------- WYSIWYG helpers ----------
  function isHtmlElement(node: Node | null): node is HTMLElement {
    return !!node && node.nodeType === Node.ELEMENT_NODE
  }

  function selectionInsideEditor(): Selection | null {
    if (!editorEl) return null
    const sel = window.getSelection()
    if (!sel || sel.rangeCount === 0) return null
    const range = sel.getRangeAt(0)
    if (!editorEl.contains(range.commonAncestorContainer)) return null
    return sel
  }

  function rememberSelection() {
    const sel = selectionInsideEditor()
    if (!sel) return
    savedRange = sel.getRangeAt(0).cloneRange()
  }

  function restoreSavedSelection() {
    if (!editorEl) return
    editorEl.focus()
    const sel = window.getSelection()
    if (!sel) return
    let range: Range | null = null
    if (savedRange && editorEl.contains(savedRange.commonAncestorContainer)) {
      range = savedRange.cloneRange()
    }
    if (!range) {
      range = document.createRange()
      range.selectNodeContents(editorEl)
      range.collapse(false)
    }
    sel.removeAllRanges()
    sel.addRange(range)
  }

  function ensureEditorSelection() {
    if (!editorEl) return
    const sel = window.getSelection()
    const inside =
      sel && sel.rangeCount > 0 && editorEl.contains(sel.getRangeAt(0).commonAncestorContainer)
    if (inside && sel) {
      savedRange = sel.getRangeAt(0).cloneRange()
    } else {
      restoreSavedSelection()
    }
  }

  function placeCaretAtEnd() {
    if (!editorEl) return
    editorEl.focus()
    const sel = window.getSelection()
    if (!sel) return
    const range = document.createRange()
    range.selectNodeContents(editorEl)
    range.collapse(false)
    sel.removeAllRanges()
    sel.addRange(range)
    savedRange = range.cloneRange()
  }

  /** Replies and forwards write above the quoted conversation, like Gmail/Hotmail. */
  function placeCaretAtStart() {
    if (!editorEl) return
    editorEl.focus()
    const sel = window.getSelection()
    if (!sel) return
    const range = document.createRange()
    range.setStart(editorEl, 0)
    range.collapse(true)
    sel.removeAllRanges()
    sel.addRange(range)
    savedRange = range.cloneRange()
  }

  function saveRangeFromPoint(x: number, y: number) {
    if (!editorEl || sourceMode) return
    const doc = document as Document & {
      caretRangeFromPoint?: (x: number, y: number) => Range | null
      caretPositionFromPoint?: (x: number, y: number) => { offsetNode: Node; offset: number } | null
    }
    let range: Range | null = doc.caretRangeFromPoint?.(x, y) ?? null
    if (!range && doc.caretPositionFromPoint) {
      const pos = doc.caretPositionFromPoint(x, y)
      if (pos) {
        range = document.createRange()
        range.setStart(pos.offsetNode, pos.offset)
        range.collapse(true)
      }
    }
    if (range && editorEl && editorEl.contains(range.commonAncestorContainer)) {
      savedRange = range.cloneRange()
    }
  }

  function insertHtmlAtSelection(html: string) {
    if (!editorEl) return
    restoreSavedSelection()
    let inserted = false
    try {
      inserted = document.execCommand('insertHTML', false, html)
    } catch {
      inserted = false
    }
    if (!inserted) {
      const sel = window.getSelection()
      if (sel && sel.rangeCount > 0) {
        const range = sel.getRangeAt(0)
        range.deleteContents()
        const tpl = document.createElement('template')
        tpl.innerHTML = html
        const frag = tpl.content
        const last = frag.lastChild
        range.insertNode(frag)
        if (last) {
          const after = document.createRange()
          after.setStartAfter(last)
          after.collapse(true)
          sel.removeAllRanges()
          sel.addRange(after)
        }
      }
    }
    rememberSelection()
  }

  function currentBlockTag(): string {
    if (!editorEl) return ''
    const sel = window.getSelection()
    let node: Node | null = sel?.anchorNode ?? null
    while (node && node !== editorEl) {
      if (isHtmlElement(node)) {
        const tag = node.tagName.toLowerCase()
        if (['h1', 'h2', 'h3', 'h4', 'h5', 'h6', 'blockquote', 'pre', 'p', 'div', 'li'].includes(tag)) {
          return tag
        }
      }
      node = node.parentNode
    }
    return ''
  }

  function nearestLink(): HTMLAnchorElement | null {
    if (!editorEl) return null
    const sel = window.getSelection()
    let node: Node | null = sel?.anchorNode ?? null
    while (node && node !== editorEl) {
      if (isHtmlElement(node) && node.tagName === 'A') return node as HTMLAnchorElement
      node = node.parentNode
    }
    return null
  }

  function resetFormatState() {
    fmtBold = false
    fmtItalic = false
    fmtStrike = false
    fmtUl = false
    fmtOl = false
    fmtH2 = false
    fmtQuote = false
    fmtPre = false
    fmtLink = false
  }

  function refreshFormatState() {
    if (!editorEl || sourceMode) {
      resetFormatState()
      return
    }
    const sel = window.getSelection()
    if (!sel || !sel.anchorNode || !editorEl.contains(sel.anchorNode)) return
    try {
      fmtBold = document.queryCommandState('bold')
      fmtItalic = document.queryCommandState('italic')
      fmtStrike = document.queryCommandState('strikeThrough')
      fmtUl = document.queryCommandState('insertUnorderedList')
      fmtOl = document.queryCommandState('insertOrderedList')
    } catch {
      // ignore unsupported queryCommandState
    }
    const block = currentBlockTag()
    fmtH2 = block === 'h2'
    fmtQuote = block === 'blockquote'
    fmtPre = block === 'pre'
    fmtLink = !!nearestLink()
  }

  function syncFromEditor(options?: { mark?: boolean }) {
    if (!editorEl || sourceMode) return
    const md = editorHtmlToMarkdown(editorEl)
    bodyMd = md
    editorEmpty = !md.trim()
    if (options?.mark !== false) markTouched()
    refreshFormatState()
  }

  function handleEditorInput() {
    syncFromEditor()
  }

  function handleEditorKeydown(event: KeyboardEvent) {
    const mod = event.metaKey || event.ctrlKey
    if (!mod) return
    const key = event.key.toLowerCase()
    if (key === 'b') {
      event.preventDefault()
      runCommand('bold')
    } else if (key === 'i') {
      event.preventDefault()
      runCommand('italic')
    } else if (key === 'k') {
      event.preventDefault()
      openLinkBar()
    }
  }

  function runCommand(command: string, value?: string) {
    if (sourceMode || !editorEl) return
    editorEl.focus()
    ensureEditorSelection()
    try {
      document.execCommand(command, false, value)
    } catch {
      // ignore
    }
    syncFromEditor()
  }

  function toggleBlock(tag: 'h2' | 'blockquote' | 'pre') {
    if (sourceMode || !editorEl) return
    editorEl.focus()
    ensureEditorSelection()
    const current = currentBlockTag()
    const next = current === tag ? 'p' : tag
    try {
      document.execCommand('formatBlock', false, `<${next}>`)
    } catch {
      // ignore
    }
    syncFromEditor()
  }

  // ---------- Link popover ----------
  function normalizeLinkUrl(raw: string): string {
    const value = raw.trim()
    if (!value) return ''
    if (/^(https?:|mailto:|#)/i.test(value)) return value
    if (/^[^\s@]+@[^\s@]+\.[^\s@]+$/.test(value)) return `mailto:${value}`
    return `https://${value}`
  }

  function openLinkBar() {
    if (sourceMode || !editorEl) return
    if (linkBarOpen) {
      closeLinkBar()
      return
    }
    rememberSelection()
    linkUrl = nearestLink()?.getAttribute('href') ?? ''
    linkBarOpen = true
    void tick().then(() => {
      linkInputEl?.focus()
      linkInputEl?.select()
    })
  }

  function closeLinkBar(focusEditor = true) {
    linkBarOpen = false
    linkUrl = ''
    if (focusEditor && !sourceMode) {
      void tick().then(() => editorEl?.focus())
    }
  }

  function insertHtmlIntoEditor(html: string) {
    insertHtmlAtSelection(html)
  }

  function submitLink() {
    const url = normalizeLinkUrl(linkUrl)
    if (!url || !editorEl) {
      closeLinkBar()
      return
    }
    editorEl.focus()
    restoreSavedSelection()
    const sel = window.getSelection()
    const selectedText = sel && !sel.isCollapsed ? sel.toString() : ''
    if (selectedText.trim()) {
      try {
        document.execCommand('createLink', false, url)
      } catch {
        // ignore
      }
    } else {
      insertHtmlIntoEditor(`<a href="${htmlAttr(url)}">${escapeHtml(url)}</a>`)
    }
    linkBarOpen = false
    linkUrl = ''
    syncFromEditor()
    editorEl.focus()
  }

  function handleLinkInputKeydown(event: KeyboardEvent) {
    if (event.key === 'Enter' && !isImeComposing(event)) {
      event.preventDefault()
      submitLink()
    } else if (event.key === 'Escape' && !isImeComposing(event)) {
      event.preventDefault()
      event.stopPropagation()
      closeLinkBar()
    }
  }

  // ---------- Attachments & inline images ----------
  function formatBytes(size: number): string {
    if (!Number.isFinite(size) || size <= 0) return '0 B'
    if (size < 1024) return `${size} B`
    if (size < 1024 * 1024) return `${(size / 1024).toFixed(size < 10 * 1024 ? 1 : 0)} KB`
    return `${(size / (1024 * 1024)).toFixed(1)} MB`
  }

  function escapeRegExp(value: string): string {
    return value.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')
  }

  function escapeBrackets(value: string): string {
    return (value || t('圖片')).replace(/[\r\n]+/g, ' ').replace(/[\[\]]/g, '').trim() || t('圖片')
  }

  function isImageFile(file: File): boolean {
    return file.type.startsWith('image/') || /\.(png|jpe?g|gif|webp|bmp|svg)$/i.test(file.name)
  }

  function insertIntoSourceTextarea(snippet: string) {
    const el = sourceEl
    const text = bodyMd
    const start = el ? el.selectionStart ?? text.length : text.length
    const end = el ? el.selectionEnd ?? start : start
    const before = text.slice(0, start)
    const after = text.slice(end)
    const lead = before && !before.endsWith('\n\n') ? (before.endsWith('\n') ? '\n' : '\n\n') : ''
    const trail = after && !after.startsWith('\n') ? '\n\n' : ''
    const insert = `${lead}${snippet}${trail}`
    bodyMd = `${before}${insert}${after}`
    const caret = before.length + insert.length
    markTouched()
    void tick().then(() => {
      if (!sourceEl) return
      sourceEl.focus()
      const pos = Math.min(caret, sourceEl.value.length)
      sourceEl.setSelectionRange(pos, pos)
    })
  }

  function moveCaretOutOfHeadingOrLink() {
    if (!editorEl) return
    const sel = window.getSelection()
    if (!sel || sel.rangeCount === 0) return
    let node: Node | null = sel.anchorNode
    let target: HTMLElement | null = null
    while (node && node !== editorEl) {
      if (isHtmlElement(node) && (/^H[1-6]$/.test(node.tagName) || node.tagName === 'A')) {
        target = node
        break
      }
      node = node.parentNode
    }
    if (!target || !target.parentNode) return
    const range = document.createRange()
    range.setStartAfter(target)
    range.collapse(true)
    sel.removeAllRanges()
    sel.addRange(range)
    savedRange = range.cloneRange()
  }

  function insertUploadedInlineImage(info: UploadInfo) {
    if (sourceMode) {
      insertIntoSourceTextarea(`![${escapeBrackets(info.name)}](/api/uploads/${info.id})`)
      return
    }
    const path = `/api/uploads/${info.id}`
    const html = `<img src="${htmlAttr(toEditorImageSrc(path))}" data-path="${htmlAttr(path)}" alt="${htmlAttr(escapeBrackets(info.name))}">`
    restoreSavedSelection()
    moveCaretOutOfHeadingOrLink()
    insertHtmlIntoEditor(html)
    syncFromEditor()
    void tick().then(() => {
      const images = editorEl?.querySelectorAll('img')
      const last = images && images.length > 0 ? images[images.length - 1] : null
      last?.scrollIntoView({ block: 'nearest' })
    })
  }

  async function uploadFileList(files: File[], mode: 'attach' | 'inline' | 'auto') {
    const list = files.filter((f) => f && f.size > 0)
    if (list.length === 0) return
    uploading += list.length
    errorMessage = ''
    if (!sourceMode) rememberSelection()
    const failures: string[] = []
    for (const file of list) {
      try {
        const info = await uploadAttachment(file)
        const item: ComposeAttachment = { ...info, staged: true, previewUrl: uploadUrl(info.id) }
        attachments = [...attachments, item]
        const inline = mode === 'inline' || (mode === 'auto' && isImageFile(file))
        if (inline) {
          insertUploadedInlineImage(info)
        } else {
          markTouched()
        }
      } catch (err) {
        failures.push(
          t('{name}：{error}', {
            name: file.name || t('檔案'),
            error: translateServerError((err as Error).message) || t('上傳失敗')
          })
        )
      } finally {
        uploading = Math.max(0, uploading - 1)
      }
    }
    if (failures.length > 0) {
      errorMessage = failures.join(t('；'))
      pushToast(t('部分附件上傳失敗'), 'error', failures[0])
    }
  }

  function handleFileInput(event: Event) {
    const input = event.currentTarget as HTMLInputElement
    const files = Array.from(input.files ?? [])
    input.value = ''
    if (files.length > 0) void uploadFileList(files, 'attach')
  }

  function handleImageInput(event: Event) {
    const input = event.currentTarget as HTMLInputElement
    const files = Array.from(input.files ?? [])
    input.value = ''
    if (files.length > 0) void uploadFileList(files, 'inline')
  }

  function pickImage() {
    if (uploading > 0) return
    rememberSelection()
    imageInput?.click()
  }

  function pickFile() {
    if (uploading > 0) return
    rememberSelection()
    fileInput?.click()
  }

  function collectClipboardFiles(data: DataTransfer): File[] {
    const files: File[] = []
    for (const item of Array.from(data.items ?? [])) {
      if (item.kind !== 'file') continue
      const file = item.getAsFile()
      if (file && file.size > 0) files.push(file)
    }
    if (files.length === 0 && data.files) {
      for (const file of Array.from(data.files)) {
        if (file && file.size > 0) files.push(file)
      }
    }
    return files
  }

  // Clipboard representations are alternatives for one selection:
  // GitNoteA multi-image copy carries only the first image as a
  // file, with the text and every image (data URIs) in text/html.
  // planClipboardPaste picks the representation that loses nothing;
  // data-URI / file: / relative images in the HTML are uploaded
  // through the normal inline-attachment path, in place and in
  // order, so sending keeps using inline CIDs.
  async function uploadPastedImage(
    upload: PastedImageUpload,
    files: File[]
  ): Promise<UploadInfo> {
    const file =
      upload.source.kind === 'data-uri'
        ? dataUriToFile(upload.source.dataUri, upload.source.fileName)
        : files[upload.source.fileIndex]
    if (!file) throw new Error(t('上傳失敗'))
    return uploadAttachment(file)
  }

  function reportPasteFailures(failures: string[], droppedImages: number) {
    if (failures.length > 0) {
      errorMessage = failures.join(t('；'))
      pushToast(t('部分附件上傳失敗'), 'error', failures[0])
    } else if (droppedImages > 0) {
      // Alt text was left in the body where the image could not be
      // carried over, so the loss is visible rather than silent.
      pushToast(t('部分附件上傳失敗'), 'error')
    }
  }

  function findPastedPlaceholder(token: string): HTMLImageElement | null {
    // execCommand insertHTML may drop data-path in some WebViews;
    // the placeholder path also ends the src, so match either.
    return (
      editorEl?.querySelector<HTMLImageElement>(
        `img[data-path="${token}"], img[src$="${token}"]`
      ) ?? null
    )
  }

  async function pasteHtmlIntoEditor(html: string, files: File[]) {
    const prepared = preparePastedHtml(html, files, `${Date.now().toString(36)}-${++pasteSeq}`)
    const clean = sanitizeEditorHtml(prepared.html)
    if (!clean) return
    // Count uploads before inserting: send/save/close all block on
    // uploading > 0, so a placeholder token can never be persisted.
    uploading += prepared.uploads.length
    insertHtmlIntoEditor(clean)
    syncFromEditor()
    const failures: string[] = []
    for (const upload of prepared.uploads) {
      try {
        const info = await uploadPastedImage(upload, files)
        const img = findPastedPlaceholder(upload.token)
        if (img) {
          attachments = [
            ...attachments,
            { ...info, staged: true, previewUrl: uploadUrl(info.id) }
          ]
          const path = `/api/uploads/${info.id}`
          img.setAttribute('data-path', path)
          img.setAttribute('src', toEditorImageSrc(path))
        }
        // Placeholder deleted while uploading: drop the attachment
        // instead of sending an image the user removed.
      } catch (err) {
        failures.push(
          t('{name}：{error}', {
            name: upload.alt || t('圖片'),
            error: translateServerError((err as Error).message) || t('上傳失敗')
          })
        )
        const img = findPastedPlaceholder(upload.token)
        if (img && upload.source.kind === 'data-uri') {
          // Keep the image as a data URI (still sendable) rather
          // than losing it because the upload failed.
          img.setAttribute('data-path', upload.source.dataUri)
          img.setAttribute('src', upload.source.dataUri)
        } else {
          img?.remove()
        }
      } finally {
        uploading = Math.max(0, uploading - 1)
        syncFromEditor()
      }
    }
    reportPasteFailures(failures, prepared.droppedImages)
  }

  async function pasteHtmlIntoSource(html: string, files: File[]) {
    const prepared = preparePastedHtml(html, files, `${Date.now().toString(36)}-${++pasteSeq}`)
    uploading += prepared.uploads.length
    let resolved = prepared.html
    const failures: string[] = []
    for (const upload of prepared.uploads) {
      try {
        const info = await uploadPastedImage(upload, files)
        attachments = [
          ...attachments,
          { ...info, staged: true, previewUrl: uploadUrl(info.id) }
        ]
        const path = `/api/uploads/${info.id}`
        resolved = resolvePastedImageToken(resolved, upload.token, {
          src: path,
          dataPath: path
        })
      } catch (err) {
        failures.push(
          t('{name}：{error}', {
            name: upload.alt || t('圖片'),
            error: translateServerError((err as Error).message) || t('上傳失敗')
          })
        )
        resolved = resolvePastedImageToken(
          resolved,
          upload.token,
          upload.source.kind === 'data-uri'
            ? { src: upload.source.dataUri, dataPath: upload.source.dataUri }
            : null
        )
      } finally {
        uploading = Math.max(0, uploading - 1)
      }
    }
    const clean = sanitizeEditorHtml(resolved)
    if (clean) {
      const holder = document.createElement('div')
      holder.innerHTML = clean
      const md = editorHtmlToMarkdown(holder)
      if (md) insertIntoSourceTextarea(md)
    }
    reportPasteFailures(failures, prepared.droppedImages)
  }

  function handlePaste(event: ClipboardEvent) {
    const data = event.clipboardData
    if (!data) return
    const files = collectClipboardFiles(data)
    const html = data.getData('text/html')
    const plan = planClipboardPaste({ files, html })
    if (plan === 'files') {
      event.preventDefault()
      rememberSelection()
      void uploadFileList(files, 'auto')
      return
    }
    if (plan === 'html') {
      event.preventDefault()
      rememberSelection()
      void pasteHtmlIntoEditor(html, files)
      return
    }
    rememberSelection()
  }

  function handleSourcePaste(event: ClipboardEvent) {
    const data = event.clipboardData
    if (!data) return
    const files = collectClipboardFiles(data)
    if (files.length === 0) return
    const html = data.getData('text/html')
    event.preventDefault()
    // Only intercept the HTML when the file representation would
    // lose content (GitNoteA multi-image); a plain rich-text paste
    // into the Markdown source stays the browser's text/plain.
    if (planClipboardPaste({ files, html }) === 'html') {
      void pasteHtmlIntoSource(html, files)
    } else {
      void uploadFileList(files, 'auto')
    }
  }

  function handleDragOver(event: DragEvent) {
    const types = event.dataTransfer?.types
    if (types && Array.from(types).includes('Files')) {
      event.preventDefault()
      if (event.dataTransfer) event.dataTransfer.dropEffect = 'copy'
      dragOver = true
    }
  }

  function handleDragLeave(event: DragEvent) {
    const related = event.relatedTarget as Node | null
    if (related && (event.currentTarget as HTMLElement).contains(related)) return
    dragOver = false
  }

  function handleDrop(event: DragEvent) {
    event.preventDefault()
    dragOver = false
    const files = Array.from(event.dataTransfer?.files ?? [])
    if (files.length === 0) return
    if (!sourceMode) {
      saveRangeFromPoint(event.clientX, event.clientY)
      if (!savedRange) rememberSelection()
    }
    void uploadFileList(files, 'auto')
  }

  function removeAttachment(att: ComposeAttachment) {
    attachments = attachments.filter((a) => a.id !== att.id)
    if (sourceMode) {
      const pattern = new RegExp(`!\\[[^\\]]*\\]\\([^)]*${escapeRegExp(att.id)}[^)]*\\)\\n?`, 'g')
      bodyMd = bodyMd.replace(pattern, '').replace(/\n{3,}/g, '\n\n')
      markTouched()
      return
    }
    if (editorEl) {
      editorEl.querySelectorAll('img').forEach((img) => {
        const path = img.getAttribute('data-path') || img.getAttribute('src') || ''
        if (path.includes(att.id)) img.remove()
      })
      syncFromEditor()
    }
  }

  function toggleSourceMode() {
    // Switching mid-upload would strand paste placeholders (rich
    // DOM) or lose the pending insert (source Markdown).
    if (saving || sending || uploading > 0) return
    if (!sourceMode) {
      syncFromEditor({ mark: false })
      linkBarOpen = false
      sourceMode = true
      resetFormatState()
      return
    }
    sourceMode = false
    void tick().then(() => {
      if (editorEl) {
        editorEl.innerHTML = markdownToEditorHtml(bodyMd)
        editorEmpty = !bodyMd.trim()
        placeCaretAtEnd()
      }
      refreshFormatState()
    })
  }

  // ---------- Send / draft / close ----------
  async function handleSend() {
    if (sendGuard || sending || closing) return
    sendGuard = true
    try {
      await handleSendInner()
    } finally {
      sendGuard = false
    }
  }

  async function handleSendInner() {
    errorMessage = ''
    if (!sourceMode) syncFromEditor({ mark: false })
    if (uploading > 0) {
      errorMessage = t('附件仍在上傳中，請稍候再傳送')
      return
    }
    const okTo = toField ? await toField.flush() : true
    const okCc = showCc && ccField ? await ccField.flush() : true
    const okBcc = showBcc && bccField ? await bccField.flush() : true
    if (!okTo || !okCc || !okBcc) return
    if (to.length === 0) {
      toField?.setError(t('請至少填寫一位收件人'))
      toField?.focus?.()
      return
    }
    if (!bodyMd.trim()) {
      errorMessage = t('請輸入郵件內容再傳送')
      if (sourceMode) sourceEl?.focus()
      else editorEl?.focus()
      return
    }
    if (!subject.trim()) {
      const ok = await confirmDialog({
        title: t('沒有主旨'),
        message: t('這封郵件沒有主旨，確定要直接寄出嗎？'),
        confirmLabel: t('直接寄出')
      })
      if (!ok) {
        document.querySelector<HTMLInputElement>('.subject-field input')?.focus()
        return
      }
    }
    sending = true
    try {
      const result = await api.send({
        to,
        cc: showCc ? cc : [],
        bcc: showBcc ? bcc : [],
        subject: subject.trim(),
        bodyMd,
        replyToThreadId: replyToThreadId ?? null,
        replyToEmailId: replyToEmailId ?? null,
        draftId: draftId ?? null,
        attachmentIds: attachments.map((a) => a.id)
      })
      if (result.smtpConfigured && result.delivered) {
        pushToast(
          t('郵件已透過 SMTP 寄出'),
          'success',
          t('「{subject}」已送出，副本存成 Markdown 並加入已寄出', {
            subject: subject.trim() || t('（無主旨）')
          })
        )
      } else {
        pushToast(
          t('郵件已存到「已寄出」'),
          'info',
          t('「{subject}」目前為純本機模式；可在設定頁填入 SMTP 後真正寄出', {
            subject: subject.trim() || t('（無主旨）')
          })
        )
      }
      sending = false
      onSent(result, mode)
    } catch (err) {
      sending = false
      errorMessage = translateServerError((err as Error).message) || t('傳送失敗，請稍後再試')
      pushNotification({
        kind: 'send-failed',
        title: t('寄送失敗：{subject}', { subject: subject.trim() || t('（無主旨）') }),
        detail: errorMessage,
        action: 'settings'
      })
    }
  }

  async function saveDraft(options?: { silent?: boolean; closeAfter?: boolean }): Promise<boolean> {
    if (saving || sending) return false
    if (!sourceMode) syncFromEditor({ mark: false })
    if (uploading > 0 && !options?.silent) {
      errorMessage = t('附件仍在上傳中，請稍候再儲存草稿')
      return false
    }
    saving = true
    errorMessage = ''
    const versionAtSave = editVersion
    try {
      if (!options?.silent) {
        if (toField) await toField.flush()
        if (showCc && ccField) await ccField.flush()
        if (showBcc && bccField) await bccField.flush()
      }
      const saved = await api.saveDraft({
        id: draftId,
        to,
        cc: showCc ? cc : [],
        bcc: showBcc ? bcc : [],
        subject: subject.trim(),
        bodyMd,
        replyToThreadId: replyToThreadId ?? null,
        attachmentIds: attachments.map((a) => a.id)
      })
      draftId = saved.id
      lastSavedAt = new Date()
      saveFailed = false
      // Only fold into the baseline when nothing changed during the
      // save; otherwise the newer edits stay dirty and autosave
      // will persist them (instead of being silently dropped).
      if (editVersion === versionAtSave) {
        snapshotBaseline()
      } else {
        scheduleAutoSave()
      }
      if (autoSaveTimer) {
        clearTimeout(autoSaveTimer)
        autoSaveTimer = undefined
      }
      saving = false
      if (!options?.silent) {
        pushToast(t('草稿已儲存'), 'success', t('草稿以 Markdown 存放於「草稿」資料夾'))
      }
      if (options?.closeAfter) {
        closing = true
        onClosed({ draftSaved: true })
      }
      return true
    } catch (err) {
      saving = false
      saveFailed = true
      errorMessage = translateServerError((err as Error).message) || t('草稿儲存失敗')
      return false
    }
  }

  function isDirty(): boolean {
    if (touched) return true
    if (to.join() !== baselineTo.join()) return true
    if (cc.join() !== baselineCc.join()) return true
    if (bcc.join() !== baselineBcc.join()) return true
    if (subject !== baselineSubject) return true
    if (bodyMd !== baselineBody) return true
    if (attachments.map((a) => a.id).join('|') !== baselineAttachmentKey) return true
    return false
  }

  async function requestClose() {
    if (sending || closing) return
    if (uploading > 0) {
      // Closing now would save the draft without the in-flight
      // attachment (and the upload would land in a closed drawer).
      errorMessage = t('附件仍在上傳中，請稍候再關閉')
      pushToast(t('附件仍在上傳中，請稍候再關閉'), 'info')
      return
    }
    if (!sourceMode) syncFromEditor({ mark: false })
    if (autoSaveTimer) {
      clearTimeout(autoSaveTimer)
      autoSaveTimer = undefined
    }
    const content = hasContent()
    if (draftId) {
      if (isDirty() && content) {
        await saveDraft({ silent: true, closeAfter: true })
      } else {
        closing = true
        onClosed({ draftSaved: true })
      }
      return
    }
    if (isDirty() && content) {
      const ok = await saveDraft({ silent: true, closeAfter: false })
      if (ok) {
        closing = true
        pushToast(t('已自動儲存為草稿'), 'info', t('下次可以從「草稿」資料夾繼續編輯'))
        onClosed({ draftSaved: true })
      }
      return
    }
    closing = true
    onClosed({ draftSaved: false })
  }

  async function discardDraft() {
    if (sending || closing || saving) return
    const savedDraft = Boolean(draftId)
    const message = savedDraft
      ? t('確定要捨棄這封草稿嗎？草稿會從「草稿」資料夾移除，無法復原。')
      : t('確定要捨棄這封尚未寄出的郵件嗎？')
    const ok = await confirmDialog({
      title: t('捨棄草稿'),
      message,
      confirmLabel: t('捨棄'),
      danger: true
    })
    if (!ok) return
    if (draftId) {
      saving = true
      try {
        const result = await api.bulk([draftId], 'delete')
        if (result.updated <= 0 || (result.errors?.length ?? 0) > 0) {
          // The draft was not actually deleted; closing with a
          // "discarded" toast would fake success.
          throw new Error(result.errors?.[0] ?? t('草稿未被刪除，請重新整理後再試一次'))
        }
      } catch (err) {
        saving = false
        errorMessage = translateServerError((err as Error).message) || t('無法刪除草稿')
        return
      }
      saving = false
    }
    if (autoSaveTimer) {
      clearTimeout(autoSaveTimer)
      autoSaveTimer = undefined
    }
    closing = true
    if (savedDraft) pushToast(t('草稿已捨棄'), 'info')
    onClosed({ draftSaved: savedDraft })
  }

  function handleWindowKeydown(event: KeyboardEvent) {
    if (previewAtt || officeTarget) return
    // Escape/Enter that confirms or cancels an IME composition is
    // typing, not a command: it must not close the drawer or send.
    if (isImeComposing(event)) return
    const mod = event.metaKey || event.ctrlKey
    if (mod && event.key === 'Enter') {
      event.preventDefault()
      void handleSend()
    } else if (mod && event.key.toLowerCase() === 's') {
      event.preventDefault()
      void saveDraft()
    } else if (event.key === 'Escape') {
      if (linkBarOpen) {
        event.preventDefault()
        closeLinkBar()
        return
      }
      event.preventDefault()
      void requestClose()
    }
  }

  onMount(() => {
    if (editorEl) {
      editorEl.innerHTML = markdownToEditorHtml(bodyMd)
      // Normalize the initial Markdown so a pristine reply/forward does not look "dirty".
      const normalized = editorHtmlToMarkdown(editorEl)
      bodyMd = normalized
      baselineBody = normalized
      editorEmpty = !normalized.trim()
    }
    if (mode === 'reply' || mode === 'replyAll' || mode === 'forward') {
      void tick().then(() => placeCaretAtStart())
    }
    const onSelectionChange = () => {
      if (document.activeElement === editorEl) refreshFormatState()
    }
    document.addEventListener('selectionchange', onSelectionChange)
    return () => {
      document.removeEventListener('selectionchange', onSelectionChange)
      if (autoSaveTimer) clearTimeout(autoSaveTimer)
    }
  })

  onDestroy(() => {
    if (autoSaveTimer) clearTimeout(autoSaveTimer)
  })
</script>

<svelte:window onkeydown={handleWindowKeydown} />

<div
  class="compose-scrim"
  role="presentation"
  onclick={(e) => {
    if (e.target === e.currentTarget) void requestClose()
  }}
>
  <section
    class="compose-panel"
    role="dialog"
    aria-modal="true"
    aria-label={title}
    use:modalTrap
    ondragover={handleDragOver}
    ondragleave={handleDragLeave}
    ondrop={handleDrop}
  >
    {#if dragOver}
      <div class="drop-overlay" aria-hidden="true">
        <span class="drop-icon"><UploadCloud size={26} strokeWidth={1.9} /></span>
        <strong>{t('放開即可加入附件或圖片')}</strong>
        <span>{t('圖片會直接插入郵件內文，其他檔案會列在附件區')}</span>
      </div>
    {/if}
    <header class="compose-head">
      <div class="compose-head-left">
        <span class="compose-head-icon"><SquarePen size={16} strokeWidth={2.2} /></span>
        <div class="compose-head-text">
          <h2>{title}</h2>
          <span>{t('所見即所得編輯 · 寄出時同步存成 Markdown 郵件')}</span>
        </div>
      </div>
      <div class="compose-head-actions">
        <button
          type="button"
          class="head-btn"
          onclick={() => void discardDraft()}
          disabled={sending || saving || uploading > 0}
          title={t('捨棄草稿')}
          aria-label={t('捨棄草稿')}
        >
          <Trash2 size={15} />
        </button>
        <button
          type="button"
          class="head-btn"
          onclick={() => void saveDraft()}
          disabled={saving || sending || uploading > 0}
          title={t('儲存草稿（{key} S）', { key: MOD_KEY })}
          aria-label={t('儲存草稿')}
        >
          {#if saving}
            <RotateCw size={15} class="spinning" />
          {:else}
            <Save size={15} />
          {/if}
        </button>
        <button type="button" class="head-btn" onclick={() => void requestClose()} disabled={sending} title={t('關閉（Esc）')} aria-label={t('關閉')}>
          <X size={17} />
        </button>
      </div>
    </header>

    <div class="compose-fields" inert={sending || undefined} aria-busy={sending}>
      <RecipientField bind:this={toField} bind:recipients={to} {contacts} label={t('收件人')} placeholder={t('輸入姓名或 Email…')} onchange={markTouched} onsubmit={handleSend} autofocus={mode === 'new' || mode === 'forward' || mode === 'draft'} />
      {#if showCc}
        <RecipientField bind:this={ccField} bind:recipients={cc} {contacts} label={t('副本')} placeholder={t('新增副本收件人…')} onchange={markTouched} onsubmit={handleSend} />
      {/if}
      {#if showBcc}
        <RecipientField bind:this={bccField} bind:recipients={bcc} {contacts} label={t('密件')} placeholder={t('新增密件副本收件人…')} onchange={markTouched} onsubmit={handleSend} />
      {/if}
      <div class="cc-links">
        <button type="button" class:on={showCc} onclick={() => (showCc = !showCc)}>{t('副本')}</button>
        <button type="button" class:on={showBcc} onclick={() => (showBcc = !showBcc)}>{t('密件副本')}</button>
      </div>

      <div class="subject-field">
        <span class="field-label">{t('主旨')}</span>
        <input
          type="text"
          bind:value={subject}
          oninput={markTouched}
          placeholder={t('輸入主旨…')}
          aria-label={t('主旨')}
          autocomplete="off"
          spellcheck="false"
        />
      </div>
    </div>

    <div class="editor-tabs" inert={sending || undefined}>
      <div class="format-bar" role="toolbar" aria-label={t('文字格式')}>
        <button
          type="button"
          class:active={fmtBold}
          title={t('粗體（Ctrl+B）')}
          aria-label={t('粗體')}
          aria-pressed={fmtBold}
          disabled={sourceMode}
          onmousedown={(e) => e.preventDefault()}
          onclick={() => runCommand('bold')}
        >
          <Bold size={14} />
        </button>
        <button
          type="button"
          class:active={fmtItalic}
          title={t('斜體（Ctrl+I）')}
          aria-label={t('斜體')}
          aria-pressed={fmtItalic}
          disabled={sourceMode}
          onmousedown={(e) => e.preventDefault()}
          onclick={() => runCommand('italic')}
        >
          <Italic size={14} />
        </button>
        <button
          type="button"
          class:active={fmtStrike}
          title={t('刪除線')}
          aria-label={t('刪除線')}
          aria-pressed={fmtStrike}
          disabled={sourceMode}
          onmousedown={(e) => e.preventDefault()}
          onclick={() => runCommand('strikeThrough')}
        >
          <Strikethrough size={14} />
        </button>
        <button
          type="button"
          class:active={fmtH2}
          title={t('大標題')}
          aria-label={t('大標題')}
          aria-pressed={fmtH2}
          disabled={sourceMode}
          onmousedown={(e) => e.preventDefault()}
          onclick={() => toggleBlock('h2')}
        >
          <Heading2 size={15} />
        </button>
        <span class="format-sep"></span>
        <button
          type="button"
          class:active={fmtUl}
          title={t('項目符號清單')}
          aria-label={t('項目符號清單')}
          aria-pressed={fmtUl}
          disabled={sourceMode}
          onmousedown={(e) => e.preventDefault()}
          onclick={() => runCommand('insertUnorderedList')}
        >
          <List size={15} />
        </button>
        <button
          type="button"
          class:active={fmtOl}
          title={t('編號清單')}
          aria-label={t('編號清單')}
          aria-pressed={fmtOl}
          disabled={sourceMode}
          onmousedown={(e) => e.preventDefault()}
          onclick={() => runCommand('insertOrderedList')}
        >
          <ListOrdered size={15} />
        </button>
        <button
          type="button"
          class:active={fmtQuote}
          title={t('引用區塊')}
          aria-label={t('引用區塊')}
          aria-pressed={fmtQuote}
          disabled={sourceMode}
          onmousedown={(e) => e.preventDefault()}
          onclick={() => toggleBlock('blockquote')}
        >
          <Quote size={14} />
        </button>
        <button
          type="button"
          class:active={fmtPre}
          title={t('程式碼區塊')}
          aria-label={t('程式碼區塊')}
          aria-pressed={fmtPre}
          disabled={sourceMode}
          onmousedown={(e) => e.preventDefault()}
          onclick={() => toggleBlock('pre')}
        >
          <Code size={15} />
        </button>
        <button
          type="button"
          class:active={fmtLink}
          title={t('插入連結')}
          aria-label={t('插入連結')}
          aria-pressed={fmtLink}
          disabled={sourceMode}
          onmousedown={(e) => e.preventDefault()}
          onclick={openLinkBar}
        >
          <Link size={14} />
        </button>
        <span class="format-sep"></span>
        <button
          type="button"
          title={t('插入圖片（上傳，或直接在編輯區貼上截圖）')}
          aria-label={t('插入圖片')}
          onmousedown={(e) => e.preventDefault()}
          onclick={pickImage}
          disabled={uploading > 0}
        >
          {#if uploading > 0}
            <RotateCw size={14} class="spinning" />
          {:else}
            <ImagePlus size={15} />
          {/if}
        </button>
        <button
          type="button"
          title={t('附加檔案（也可以把檔案拖放到編輯器）')}
          aria-label={t('附加檔案')}
          onmousedown={(e) => e.preventDefault()}
          onclick={pickFile}
          disabled={uploading > 0}
        >
          <Paperclip size={15} />
        </button>
        <span class="format-tip" aria-hidden="true">{t('所見即所得・可貼上截圖')}</span>
      </div>
      <button
        type="button"
        class="source-toggle"
        class:active={sourceMode}
        onclick={toggleSourceMode}
        disabled={saving || sending || uploading > 0}
        title={sourceMode ? t('回到所見即所得編輯') : t('切換 Markdown 原始碼')}
      >
        {sourceMode ? t('回到編輯') : t('原始碼')}
      </button>
    </div>

    {#if linkBarOpen}
      <div class="link-bar">
        <Link size={13} />
        <input
          bind:this={linkInputEl}
          bind:value={linkUrl}
          type="text"
          inputmode="url"
          placeholder={t('貼上連結網址，例如 https://example.com')}
          aria-label={t('連結網址')}
          autocomplete="off"
          spellcheck="false"
          onkeydown={handleLinkInputKeydown}
        />
        <button type="button" class="link-apply" onclick={submitLink}>{t('套用')}</button>
        <button type="button" class="link-cancel" onclick={() => closeLinkBar()} aria-label={t('取消新增連結')}>
          <X size={13} />
        </button>
      </div>
    {/if}

    <div class="editor-body" inert={sending || undefined}>
      {#if !sourceMode}
        <div
          bind:this={editorEl}
          class="rich-editor scroll-area"
          class:is-empty={editorEmpty}
          contenteditable="true"
          role="textbox"
          tabindex="0"
          aria-multiline="true"
          aria-label={t('郵件內容')}
          data-placeholder={t('在這裡撰寫郵件內容… 可直接貼上截圖或拖放檔案；選取文字後用上方工具列調整格式。')}
          spellcheck="false"
          oninput={handleEditorInput}
          onkeydown={handleEditorKeydown}
          onpaste={handlePaste}
          onkeyup={rememberSelection}
          onmouseup={rememberSelection}
          onfocus={rememberSelection}
        ></div>
      {:else}
        <textarea
          bind:this={sourceEl}
          bind:value={bodyMd}
          oninput={() => {
            markTouched()
            editorEmpty = !bodyMd.trim()
          }}
          onpaste={handleSourcePaste}
          class="source-textarea scroll-area"
          placeholder={t('Markdown 原始碼…')}
          aria-label={t('郵件內容（Markdown 原始碼）')}
          spellcheck="false"
        ></textarea>
      {/if}
      <input bind:this={fileInput} class="hidden-input" type="file" multiple onchange={handleFileInput} />
      <input bind:this={imageInput} class="hidden-input" type="file" accept="image/*" multiple onchange={handleImageInput} />
    </div>

    {#if attachments.length > 0 || uploading > 0}
      <div class="attachment-tray" aria-label={t('附件')}>
        {#if uploading > 0}
          <span class="uploading-chip">
            <RotateCw size={13} class="spinning" />
            {t('上傳中（{n}）', { n: uploading })}
          </span>
        {/if}
        {#each attachments as att (att.id)}
          {@const inline = att.kind === 'image' && bodyMd.includes(att.id)}
          <div class="attachment-chip" class:is-image={att.kind === 'image'} class:is-inline={inline}>
            {#if att.kind === 'image'}
              <img class="attachment-thumb" src={att.previewUrl} alt={att.name} loading="lazy" />
            {:else if att.kind === 'sheet'}
              <span class="attachment-kind"><FileSpreadsheet size={16} /></span>
            {:else if att.kind === 'slide'}
              <span class="attachment-kind"><Presentation size={16} /></span>
            {:else if att.kind === 'archive'}
              <span class="attachment-kind"><FileArchive size={16} /></span>
            {:else if att.kind === 'image'}
              <span class="attachment-kind"><FileImage size={16} /></span>
            {:else if att.kind === 'text'}
              <span class="attachment-kind"><FileText size={16} /></span>
            {:else}
              <span class="attachment-kind"><FileIcon size={16} /></span>
            {/if}
            <span class="attachment-info">
              <span class="attachment-name" title={att.name}>{att.name}</span>
              <span class="attachment-meta">
                {formatBytes(att.size)}
                {#if inline}{t('・內嵌圖片')}{:else if att.kind === 'image'}{t('・圖片')}{/if}
              </span>
            </span>
            {#if appInfo?.onlyofficeEnabled && att.office}
              <button
                type="button"
                class="attachment-office"
                onclick={() => {
                  previewAtt = null
                  officeTarget = {
                    uploadId: att.staged ? att.id : null,
                    emailId: att.staged ? null : draftId,
                    attachment: att
                  }
                }}
                aria-label={t('以 OnlyOffice 檢視 {name}', { name: att.name })}
                title={t('以 OnlyOffice 檢視（唯讀）')}
              >
                O
              </button>
            {/if}
            {#if isPreviewableAttachment(att.name, att.kind)}
              <button
                type="button"
                class="attachment-view"
                onclick={() => {
                  officeTarget = null
                  previewAtt = att
                }}
                aria-label={t('檢視 {name}', { name: att.name })}
                title={appInfo?.onlyofficeEnabled && att.office ? t('內建檢視（唯讀）') : t('檢視附件（唯讀）')}
              >
                <Eye size={13} />
              </button>
            {/if}
            <button
              type="button"
              class="attachment-remove"
              onclick={() => removeAttachment(att)}
              aria-label={t('移除 {name}', { name: att.name })}
              title={t('移除附件')}
            >
              <X size={13} />
            </button>
          </div>
        {/each}
      </div>
    {/if}

    {#if errorMessage}
      <div class="compose-error" role="alert">{errorMessage}</div>
    {/if}

    <footer class="compose-foot">
      <div class="foot-left">
        <button type="button" class="btn btn-ember send-btn" onclick={handleSend} disabled={sending || closing || uploading > 0}>
          {#if sending}
            <RotateCw size={15} class="spinning" />
            {t('傳送中…')}
          {:else}
            <Send size={15} />
            {t('傳送')}
          {/if}
        </button>
        <button type="button" class="btn btn-soft draft-btn" onclick={() => void saveDraft()} disabled={saving || sending || closing || uploading > 0}>
          <Save size={14} />
          {t('儲存草稿')}
        </button>
        <span class="send-hint" aria-hidden="true"><span class="kbd">{submitHint}</span> {t('傳送')}</span>
      </div>
      <div class="foot-right">
        <span class="draft-save-state" role="status" aria-live="polite">
          {#if saving}
            {t('草稿儲存中…')}
          {:else if touched}
            {t('有未儲存變更，將自動儲存草稿')}
          {:else if saveFailed}
            {t('草稿儲存失敗')}
          {:else if lastSavedAt}
            {t('草稿已儲存 {time}', {
              time: lastSavedAt.toLocaleTimeString(intlLocale(), {
                hour: '2-digit',
                minute: '2-digit',
                second: '2-digit',
                hour12: false
              })
            })}
          {/if}
        </span>
        <span class="char-count">{t('{n} 字', { n: bodyMd.length })}</span>
        {#if draftId}
          <button type="button" class="text-btn danger" onclick={discardDraft} disabled={sending || closing || saving}>{t('捨棄草稿')}</button>
        {:else}
          <button type="button" class="text-btn" onclick={() => void requestClose()} disabled={sending || closing}>{t('關閉')}</button>
        {/if}
      </div>
    </footer>
  </section>
</div>

{#if previewAtt}
  {@const previewStaged = previewAtt.staged}
  {#key previewAtt.id}
    <AttachmentViewerModal
      attachment={previewAtt}
      url={previewAtt.previewUrl}
      downloadUrl={`${previewAtt.previewUrl}${previewAtt.previewUrl.includes('?') ? '&' : '?'}download=1`}
      emailId={previewStaged ? null : draftId}
      uploadId={previewStaged ? previewAtt.id : null}
      appInfo={appInfo}
      onOpenOffice={(emailId, att) => {
        previewAtt = null
        officeTarget = { uploadId: null, emailId, attachment: att }
      }}
      onOpenUploadOffice={(att) => {
        previewAtt = null
        officeTarget = { uploadId: att.id, emailId: null, attachment: att }
      }}
      onClose={() => (previewAtt = null)}
    />
  {/key}
{/if}

{#if officeTarget && appInfo}
  {#key `${officeTarget.emailId ?? ''}:${officeTarget.uploadId ?? ''}:${officeTarget.attachment.id}`}
    <OnlyOfficeModal
      emailId={officeTarget.emailId}
      uploadId={officeTarget.uploadId}
      attachment={officeTarget.attachment}
      mode="view"
      appInfo={appInfo}
      onClose={() => (officeTarget = null)}
    />
  {/key}
{/if}

<style>
  .compose-scrim {
    position: fixed;
    inset: 0;
    z-index: 75;
    background: rgba(11, 24, 18, 0.28);
    backdrop-filter: blur(3px);
    animation: fade-in 0.18s var(--ease);
  }

  .compose-panel {
    position: absolute;
    right: 22px;
    bottom: 22px;
    width: min(680px, calc(100vw - 32px));
    height: min(78vh, 742px);
    max-height: calc(100vh - 92px);
    display: flex;
    flex-direction: column;
    border-radius: 22px;
    overflow: hidden;
    background: var(--card-strong);
    border: 1px solid rgba(var(--ink-rgb), 0.12);
    box-shadow:
      0 44px 90px -28px rgba(7, 21, 15, 0.62),
      0 0 0 1px rgba(255, 255, 255, 0.4) inset;
    animation: compose-in 0.3s var(--ease-out);
  }

  @keyframes compose-in {
    from {
      opacity: 0;
      transform: translateY(22px) scale(0.975);
    }
    to {
      opacity: 1;
      transform: translateY(0) scale(1);
    }
  }

  .compose-head {
    flex: none;
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    height: 54px;
    padding: 0 10px 0 16px;
    color: #f8f2e7;
    background:
      radial-gradient(260px 100px at 6% 0%, rgba(var(--band-glow-rgb), 0.5), transparent 70%),
      linear-gradient(120deg, var(--band-1) 0%, var(--band-2) 100%);
  }

  .compose-head-left {
    display: flex;
    align-items: center;
    gap: 10px;
    min-width: 0;
  }

  .compose-head-icon {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 30px;
    height: 30px;
    flex: none;
    border-radius: 10px;
    color: #fff7ec;
    background: rgba(255, 255, 255, 0.11);
    box-shadow: inset 0 0 0 1px rgba(255, 255, 255, 0.1);
  }

  .compose-head-text {
    display: flex;
    align-items: baseline;
    gap: 9px;
    min-width: 0;
  }

  .compose-head-text h2 {
    margin: 0;
    font-family: var(--font-display);
    font-size: 18px;
    font-weight: 620;
    letter-spacing: -0.015em;
    white-space: nowrap;
  }

  .compose-head-text span {
    font-size: 11px;
    font-weight: 550;
    color: rgba(248, 242, 231, 0.56);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .compose-head-actions {
    display: flex;
    align-items: center;
    gap: 3px;
    flex: none;
  }

  .head-btn {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 32px;
    height: 32px;
    border-radius: 10px;
    color: rgba(248, 242, 231, 0.78);
    transition:
      background-color 0.15s var(--ease),
      color 0.15s var(--ease);
  }

  .head-btn:hover:not(:disabled) {
    background: rgba(255, 255, 255, 0.13);
    color: #fff;
  }

  .head-btn:disabled {
    opacity: 0.5;
  }

  .compose-fields {
    flex: none;
    display: flex;
    flex-direction: column;
    gap: 2px;
    padding: 10px 14px 4px;
  }

  .cc-links {
    display: flex;
    align-items: center;
    gap: 4px;
    padding-left: 50px;
    margin-top: -1px;
  }

  .cc-links button {
    height: 21px;
    padding: 0 7px;
    border-radius: 6px;
    font-size: 11px;
    font-weight: 650;
    color: var(--muted);
    transition:
      background-color 0.14s var(--ease),
      color 0.14s var(--ease);
  }

  .cc-links button:hover {
    color: var(--ink);
    background: rgba(var(--ink-rgb), 0.055);
  }

  .cc-links button.on {
    color: var(--forest);
    background: var(--forest-soft);
    font-weight: 750;
  }

  .subject-field {
    display: flex;
    align-items: center;
    gap: 6px;
    margin-top: 1px;
  }

  .field-label {
    flex: none;
    width: 44px;
    font-size: 12px;
    font-weight: 700;
    color: var(--muted);
  }

  .subject-field input {
    flex: 1;
    min-width: 0;
    height: 34px;
    padding: 0 8px;
    border-radius: 10px;
    border: 1px solid transparent;
    background: rgba(var(--ink-rgb), 0.035);
    font-size: 13.5px;
    font-weight: 650;
    color: var(--ink);
    outline: none;
    transition:
      border-color 0.16s var(--ease),
      background-color 0.16s var(--ease),
      box-shadow 0.16s var(--ease);
  }

  .subject-field input::placeholder {
    color: var(--faint);
    font-weight: 500;
  }

  .subject-field input:focus {
    background: var(--card-strong);
    border-color: rgba(var(--forest-rgb), 0.34);
    box-shadow: 0 0 0 3px rgba(var(--forest-rgb), 0.08);
  }

  .editor-tabs {
    flex: none;
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    padding: 6px 14px 6px 16px;
    margin-top: 2px;
    border-top: 1px solid var(--line);
    border-bottom: 1px solid var(--line);
    background: rgba(var(--paper-rgb), 0.66);
  }

  .format-bar {
    display: flex;
    align-items: center;
    gap: 1px;
    min-width: 0;
    flex: 1;
  }

  .format-bar button {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 28px;
    height: 28px;
    flex: none;
    border-radius: 8px;
    color: var(--ink-3);
    transition:
      background-color 0.14s var(--ease),
      color 0.14s var(--ease);
  }

  .format-bar button:hover:not(:disabled) {
    background: rgba(var(--ink-rgb), 0.075);
    color: var(--ink);
  }

  .format-bar button.active,
  .format-bar button.active:hover:not(:disabled) {
    color: var(--forest);
    background: var(--forest-soft);
  }

  .format-bar button:disabled {
    opacity: 0.4;
  }

  .format-sep {
    width: 1px;
    height: 16px;
    margin: 0 4px;
    flex: none;
    background: var(--line);
  }

  .format-tip {
    margin-left: 6px;
    font-size: 10px;
    font-weight: 600;
    color: var(--faint);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .source-toggle {
    flex: none;
    height: 25px;
    padding: 0 9px;
    border-radius: 8px;
    font-size: 10.5px;
    font-weight: 700;
    color: var(--muted);
    white-space: nowrap;
    transition:
      background-color 0.14s var(--ease),
      color 0.14s var(--ease);
  }

  .source-toggle:hover:not(:disabled) {
    color: var(--ink);
    background: rgba(var(--ink-rgb), 0.06);
  }

  .source-toggle.active {
    color: var(--forest);
    background: var(--forest-soft);
  }

  .source-toggle:disabled {
    opacity: 0.5;
  }

  .link-bar {
    flex: none;
    display: flex;
    align-items: center;
    gap: 6px;
    padding: 6px 14px;
    color: var(--muted);
    border-bottom: 1px solid var(--line);
    background: rgba(var(--paper-rgb), 0.5);
  }

  .link-bar input {
    flex: 1;
    min-width: 0;
    height: 28px;
    padding: 0 9px;
    border-radius: 8px;
    border: 1px solid var(--line);
    background: var(--card-strong);
    font-size: 12px;
    font-weight: 600;
    color: var(--ink);
    outline: none;
    transition:
      border-color 0.16s var(--ease),
      box-shadow 0.16s var(--ease);
  }

  .link-bar input:focus {
    border-color: rgba(var(--forest-rgb), 0.4);
    box-shadow: 0 0 0 3px rgba(var(--forest-rgb), 0.08);
  }

  .link-apply {
    height: 28px;
    padding: 0 11px;
    border-radius: 8px;
    font-size: 11.5px;
    font-weight: 750;
    color: #fff;
    background: var(--forest-solid);
    white-space: nowrap;
    transition: filter 0.14s var(--ease);
  }

  .link-apply:hover {
    filter: brightness(1.07);
  }

  .link-cancel {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 26px;
    height: 26px;
    flex: none;
    border-radius: 8px;
    color: var(--muted);
  }

  .link-cancel:hover {
    color: var(--ink);
    background: rgba(var(--ink-rgb), 0.06);
  }

  .hidden-input {
    display: none;
  }

  .editor-body {
    position: relative;
    flex: 1;
    min-height: 0;
    display: flex;
    background: var(--card-strong);
  }

  .rich-editor {
    flex: 1;
    width: 100%;
    height: 100%;
    min-height: 150px;
    padding: 16px 18px;
    outline: none;
    overflow-y: auto;
    background: transparent;
    font-family: var(--font-ui);
    font-size: 14px;
    font-weight: 500;
    line-height: 1.78;
    color: var(--ink);
    word-break: break-word;
    caret-color: var(--forest);
  }

  .rich-editor.is-empty::before {
    content: attr(data-placeholder);
    position: absolute;
    top: 16px;
    left: 18px;
    right: 18px;
    color: var(--faint);
    line-height: 1.8;
    pointer-events: none;
  }

  .rich-editor :global(p),
  .rich-editor :global(div) {
    margin: 0 0 0.55em;
  }

  .rich-editor > :global(:last-child) {
    margin-bottom: 0;
  }

  .rich-editor :global(h1),
  .rich-editor :global(h2),
  .rich-editor :global(h3),
  .rich-editor :global(h4) {
    margin: 0.7em 0 0.4em;
    font-family: var(--font-display);
    font-weight: 650;
    line-height: 1.35;
    color: var(--ink);
    letter-spacing: -0.01em;
  }

  .rich-editor :global(h1) {
    font-size: 21px;
  }

  .rich-editor :global(h2) {
    font-size: 18px;
  }

  .rich-editor :global(h3) {
    font-size: 15.5px;
  }

  .rich-editor > :global(:first-child) {
    margin-top: 0;
  }

  .rich-editor :global(ul),
  .rich-editor :global(ol) {
    margin: 0 0 0.6em;
    padding-left: 1.45em;
  }

  .rich-editor :global(ul) {
    list-style: disc;
  }

  .rich-editor :global(ol) {
    list-style: decimal;
  }

  .rich-editor :global(li) {
    margin: 0.18em 0;
  }

  .rich-editor :global(li > p) {
    margin: 0;
  }

  .rich-editor :global(blockquote) {
    margin: 0.55em 0;
    padding: 5px 12px;
    border-left: 3px solid var(--forest);
    border-radius: 0 8px 8px 0;
    background: rgba(var(--forest-rgb), 0.055);
    color: var(--ink-3);
  }

  .rich-editor :global(pre) {
    margin: 0.6em 0;
    padding: 10px 12px;
    border-radius: 10px;
    background: #14261e;
    color: #e9f2ed;
    font-family: ui-monospace, SFMono-Regular, Menlo, Consolas, monospace;
    font-size: 12.5px;
    line-height: 1.6;
    white-space: pre-wrap;
    overflow-x: auto;
  }

  .rich-editor :global(code) {
    padding: 1px 5px;
    border-radius: 5px;
    background: rgba(var(--ink-rgb), 0.07);
    font-family: ui-monospace, SFMono-Regular, Menlo, Consolas, monospace;
    font-size: 0.92em;
  }

  .rich-editor :global(pre code) {
    padding: 0;
    background: transparent;
    color: inherit;
    font-size: inherit;
  }

  .rich-editor :global(a) {
    color: var(--forest);
    text-decoration: underline;
    text-decoration-color: rgba(var(--forest-rgb), 0.35);
    text-underline-offset: 2px;
  }

  .rich-editor :global(img) {
    display: block;
    max-width: 100%;
    height: auto;
    margin: 10px 0;
    border-radius: 10px;
    border: 1px solid var(--line);
    box-shadow: 0 6px 18px -12px rgba(7, 21, 15, 0.4);
  }

  .rich-editor :global(hr) {
    margin: 14px 0;
    border: none;
    border-top: 1px solid var(--line);
  }

  .rich-editor :global(table) {
    width: auto;
    max-width: 100%;
    margin: 8px 0;
    border-collapse: collapse;
  }

  .rich-editor :global(th),
  .rich-editor :global(td) {
    padding: 5px 9px;
    border: 1px solid var(--line);
    font-size: 12.5px;
    text-align: left;
  }

  .rich-editor :global(th) {
    background: rgba(var(--ink-rgb), 0.05);
    font-weight: 700;
  }

  .source-textarea {
    flex: 1;
    width: 100%;
    height: 100%;
    min-height: 150px;
    padding: 16px 18px;
    border: none;
    outline: none;
    resize: none;
    background: transparent;
    font-family: ui-monospace, SFMono-Regular, Menlo, Consolas, monospace;
    font-size: 12.5px;
    line-height: 1.7;
    color: var(--ink);
  }

  .source-textarea::placeholder {
    color: var(--faint);
  }

  @media (max-height: 600px) {
    .compose-panel {
      right: 12px;
      bottom: 12px;
      height: calc(100dvh - 24px);
      max-height: calc(100dvh - 24px);
    }
    .rich-editor,
    .source-textarea {
      min-height: 60px;
    }
  }

  .attachment-tray {
    flex: none;
    display: flex;
    align-items: center;
    gap: 7px;
    flex-wrap: wrap;
    max-height: 112px;
    overflow-y: auto;
    padding: 8px 14px;
    border-top: 1px solid var(--line);
    background: rgba(var(--paper-rgb), 0.5);
  }

  .uploading-chip {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    height: 30px;
    padding: 0 10px;
    border-radius: 999px;
    font-size: 11px;
    font-weight: 700;
    color: var(--ember-deep);
    background: var(--ember-soft);
  }

  .attachment-chip {
    display: inline-flex;
    align-items: center;
    gap: 8px;
    min-width: 0;
    max-width: 248px;
    height: 44px;
    padding: 4px 5px 4px 6px;
    border-radius: 12px;
    background: var(--card);
    border: 1px solid var(--line);
    box-shadow: var(--shadow-xs);
  }

  .attachment-chip.is-inline {
    border-color: rgba(var(--forest-rgb), 0.2);
    background: linear-gradient(180deg, var(--input-bg) 0%, var(--forest-mist) 100%);
  }

  .attachment-thumb {
    width: 34px;
    height: 34px;
    flex: none;
    border-radius: 8px;
    object-fit: cover;
    background: rgba(var(--ink-rgb), 0.06);
    border: 1px solid var(--line-soft);
  }

  .attachment-kind {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 34px;
    height: 34px;
    flex: none;
    border-radius: 9px;
    color: var(--forest);
    background: var(--forest-soft);
  }

  .attachment-info {
    display: flex;
    flex-direction: column;
    gap: 1px;
    min-width: 0;
    flex: 1;
  }

  .attachment-name {
    font-size: 11.5px;
    font-weight: 700;
    color: var(--ink);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .attachment-meta {
    font-size: 10px;
    font-weight: 600;
    color: var(--muted);
    white-space: nowrap;
  }

  .attachment-remove,
  .attachment-office,
  .attachment-view {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 24px;
    height: 24px;
    flex: none;
    border-radius: 8px;
    color: var(--muted);
    transition:
      background-color 0.14s var(--ease),
      color 0.14s var(--ease);
  }

  .attachment-office {
    font-size: 11px;
    font-weight: 850;
    line-height: 1;
    color: #fff6ee;
    background: linear-gradient(180deg, var(--btn-ember-top), var(--btn-ember-bottom));
    box-shadow: 0 4px 10px -6px rgba(226, 92, 42, 0.7);
  }

  .attachment-office:hover {
    filter: brightness(1.07);
    color: #fff;
  }

  .attachment-view:hover {
    color: var(--forest);
    background: var(--forest-soft);
  }

  .attachment-remove:hover {
    color: var(--rose);
    background: rgba(var(--rose-rgb), 0.1);
  }

  .drop-overlay {
    position: absolute;
    inset: 0;
    z-index: 5;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 6px;
    padding: 24px;
    text-align: center;
    border-radius: 22px;
    color: var(--forest);
    background: rgba(var(--surface-rgb), 0.93);
    border: 2px dashed rgba(var(--forest-rgb), 0.4);
    backdrop-filter: blur(4px);
    pointer-events: none;
  }

  .drop-icon {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 52px;
    height: 52px;
    margin-bottom: 4px;
    border-radius: 16px;
    color: var(--forest);
    background: var(--forest-soft);
  }

  .drop-overlay strong {
    font-size: 14px;
    font-weight: 750;
  }

  .drop-overlay span:last-child {
    font-size: 11.5px;
    font-weight: 550;
    color: var(--muted);
  }

  .compose-error {
    flex: none;
    margin: 0 16px 8px;
    padding: 8px 11px;
    border-radius: 10px;
    font-size: 12px;
    font-weight: 650;
    color: var(--danger);
    background: rgba(var(--rose-rgb), 0.1);
    border: 1px solid rgba(var(--rose-rgb), 0.16);
  }

  .compose-foot {
    flex: none;
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
    padding: 10px 14px 11px 16px;
    border-top: 1px solid var(--line);
    background: rgba(var(--paper-rgb), 0.55);
  }

  .foot-left {
    display: flex;
    align-items: center;
    gap: 7px;
    min-width: 0;
  }

  .send-btn {
    height: 36px;
    padding: 0 17px 0 14px;
    border-radius: 11px;
  }

  .draft-btn {
    height: 36px;
    padding: 0 12px;
    font-size: 12.5px;
  }

  .send-hint {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    margin-left: 3px;
    font-size: 10.5px;
    font-weight: 600;
    color: var(--faint);
    white-space: nowrap;
  }

  .foot-right {
    display: flex;
    align-items: center;
    gap: 8px;
    flex: none;
  }

  .draft-save-state {
    font-size: 11px;
    font-weight: 650;
    color: var(--muted);
    font-variant-numeric: tabular-nums;
    white-space: nowrap;
  }

  .draft-save-state:empty {
    display: none;
  }

  .char-count {
    font-size: 10.5px;
    font-weight: 600;
    color: var(--faint);
    font-variant-numeric: tabular-nums;
    white-space: nowrap;
  }

  .text-btn {
    height: 30px;
    padding: 0 8px;
    border-radius: 8px;
    font-size: 11.5px;
    font-weight: 650;
    color: var(--muted);
    white-space: nowrap;
  }

  .text-btn:hover:not(:disabled) {
    color: var(--ink);
    background: rgba(var(--ink-rgb), 0.06);
  }

  .text-btn.danger:hover:not(:disabled) {
    color: var(--rose);
    background: rgba(var(--rose-rgb), 0.09);
  }

  @media (max-width: 720px) {
    .compose-scrim {
      background: rgba(11, 24, 18, 0.45);
    }
    .compose-panel {
      inset: 0;
      width: 100%;
      height: 100%;
      max-height: none;
      border-radius: 0;
      border: none;
    }
    .compose-head-text span,
    .send-hint,
    .format-tip {
      display: none;
    }
    .attachment-chip {
      max-width: 100%;
    }
    .format-bar {
      overflow-x: auto;
      max-width: none;
    }
    .compose-foot {
      padding: 10px 12px;
    }
    .draft-btn {
      padding: 0 10px;
    }
  }
</style>
