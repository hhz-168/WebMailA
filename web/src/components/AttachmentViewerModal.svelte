<script lang="ts">
  import { onMount, tick } from 'svelte'
  import {
    Check,
    ChevronLeft,
    ChevronRight,
    CircleAlert,
    Copy,
    Download,
    File as FileIcon,
    FileImage,
    FileSpreadsheet,
    Eye,
    EyeOff,
    FileText,
    Lock,
    Maximize2,
    Minimize2,
    PanelLeft,
    Presentation,
    RotateCw,
    X,
    ZoomIn,
    ZoomOut
  } from '@lucide/svelte'
  import type { PDFDocumentProxy, RenderTask } from 'pdfjs-dist'
  import MarkdownView from './MarkdownView.svelte'
  import type { AppInfo, Attachment, UploadInfo } from '@/lib/types'
  import { attachmentExt, formatFileSize } from '@/lib/format'
  import { copyText, downloadAttachment, downloadUpload, openExternal } from '@/lib/api'
  import { pushToast } from '@/lib/toast.svelte'
  import { modalTrap } from '@/lib/modal'
  import { isImeComposing } from '@/lib/ime'
  import { t } from '@/lib/i18n.svelte'
  import {
    CSV_EXTS,
    MAX_SHEET_COLS,
    MAX_SHEET_ROWS,
    MAX_TEXT_CHARS,
    fileExtLower,
    parseDelimited,
    pdfPasswordPrompt,
    previewModeFor,
    previewModeLabel,
    sanitizeDocxHtml,
    textFormatLabel,
    type SheetData
  } from '@/lib/attachmentPreview'

  interface Props {
    attachment: Attachment | UploadInfo
    url: string
    downloadUrl: string
    emailId?: string | null
    /// Staged compose upload id when previewing an attachment before it is saved/sent.
    uploadId?: string | null
    appInfo?: AppInfo | null
    onOpenOffice?: (emailId: string, attachment: Attachment, mode: 'edit' | 'view') => void
    onOpenUploadOffice?: (attachment: Attachment | UploadInfo, mode: 'edit' | 'view') => void
    onClose: () => void
  }

  let {
    attachment,
    url,
    emailId = null,
    uploadId = null,
    appInfo = null,
    onOpenOffice,
    onOpenUploadOffice,
    onClose
  }: Props = $props()

  const mode = $derived(previewModeFor(attachment.name, attachment.kind))
  const ext = $derived(attachmentExt(attachment.name))
  const metaLabel = $derived(previewModeLabel(mode, attachment.name))
  const officeAvailable = $derived(
    !!(
      attachment.office &&
      appInfo?.onlyofficeEnabled &&
      ((emailId && onOpenOffice) || (uploadId && onOpenUploadOffice))
    )
  )
  const engineName = $derived(
    mode === 'pdf'
      ? 'PDF.js'
      : mode === 'docx'
        ? 'Mammoth'
        : mode === 'sheet'
          ? CSV_EXTS.has(fileExtLower(attachment.name))
            ? fileExtLower(attachment.name).toUpperCase()
            : 'SheetJS'
          : mode === 'pptx'
            ? 'pptx-preview'
            : mode === 'markdown'
              ? 'Markdown'
              : mode === 'json'
                ? 'JSON'
                : mode === 'text'
                  ? t('純文字')
                  : mode === 'image'
                    ? t('圖片')
                    : ''
  )

  let maximized = $state(false)
  let status = $state<'loading' | 'ready' | 'error' | 'password'>('loading')
  let errorMsg = $state('')
  let abortCtrl: AbortController | null = null

  // Image
  let imageLoaded = $state(false)

  // PDF
  let pdfDoc: PDFDocumentProxy | null = null
  let pdfRenderTask: RenderTask | null = null
  let pdfResizeObs: ResizeObserver | null = null
  let pdfRenderSeq = 0
  let resizeTimer: number | undefined
  let pdfPageCount = $state(0)
  let pdfPage = $state(1)
  let pdfZoom = $state(1)
  let pdfBusy = $state(false)
  let pdfStageEl: HTMLDivElement | undefined = $state()
  let pdfCanvasEl: HTMLCanvasElement | undefined = $state()
  // Encrypted PDF: pdf.js asks via loadingTask.onPassword. The password is
  // handed straight to pdf.js and never stored (no localStorage / state kept
  // after submit); a wrong password re-fires onPassword as INCORRECT.
  let pdfTask: { destroy: () => Promise<void> } | null = null
  let pdfPasswordUpdate: ((password: string) => void) | null = null
  let pdfPasswordInput = $state('')
  let pdfPasswordIncorrect = $state(false)
  let pdfPasswordVisible = $state(false)
  let pdfPasswordEl: HTMLInputElement | undefined = $state()
  // Page thumbnail sidebar (FileMgrA-style): lazy-rendered via
  // IntersectionObserver, click jumps to page, current page highlighted.
  let pdfSidebarOpen = $state(true)
  let pdfThumbHostEl: HTMLElement | undefined = $state()
  let pdfThumbObserver: IntersectionObserver | null = null
  const pdfThumbRendered = new Set<number>()
  const pdfThumbPending = new Set<number>()
  const pdfThumbTasks = new Set<RenderTask>()
  const pdfThumbRetries = new Map<number, number>()
  let pdfPageField = $state('1')
  let pdfPageInputEl: HTMLInputElement | undefined = $state()
  const pdfPageNumbers = $derived(Array.from({ length: pdfPageCount }, (_, i) => i + 1))
  $effect(() => {
    if (pdfThumbHostEl && pdfPageCount > 1 && status === 'ready') {
      attachPdfThumbObserver()
    }
  })

  // DOCX
  let docHtml = $state('')

  // Sheets / CSV
  let sheets = $state<SheetData[]>([])
  let activeSheet = $state(0)
  const activeSheetData = $derived(sheets[activeSheet] ?? null)
  const activeSheetRowCount = $derived(activeSheetData?.rows.length ?? 0)
  const activeSheetColCount = $derived(activeSheetData?.columnCount ?? 0)
  const activeSheetCols = $derived(Array.from({ length: activeSheetColCount }, (_, index) => index))

  function columnName(index: number): string {
    let n = index + 1
    let name = ''
    while (n > 0) {
      const rem = (n - 1) % 26
      name = String.fromCharCode(65 + rem) + name
      n = Math.floor((n - 1) / 26)
    }
    return name
  }

  // PPTX
  let pptxEl: HTMLDivElement | undefined = $state()
  let pptxPreviewer: any = null
  let pptxLoading = $state(false)
  let pptxError = $state('')
  let pptxSlides = $state(0)

  // Text / JSON
  let textContent = $state('')
  let textTruncated = $state(false)
  let textWrap = $state(true)
  let copied = $state(false)
  const isPlainTextFile = $derived(['txt', 'log', 'text', 'nfo', 'srt', 'vtt'].includes(fileExtLower(attachment.name)))

  function close() {
    onClose()
  }

  function openInOffice() {
    // Keep the preview read-only; OnlyOffice's modal offers an explicit switch to edit mode.
    if (uploadId && onOpenUploadOffice) {
      onOpenUploadOffice(attachment, 'view')
      return
    }
    if (!emailId || !onOpenOffice) return
    onOpenOffice(emailId, attachment as Attachment, 'view')
  }

  async function handleDownload() {
    try {
      if (uploadId) {
        await downloadUpload(uploadId, attachment.name)
      } else if (emailId) {
        await downloadAttachment(emailId, attachment.id, attachment.name)
      } else {
        return
      }
      pushToast(t('已下載附件'), 'success', attachment.name)
    } catch (err) {
      pushToast(t('下載附件失敗'), 'error', (err as Error).message)
    }
  }

  async function copyContent() {
    if (!textContent) return
    const ok = await copyText(textContent)
    if (ok) {
      copied = true
      pushToast(t('已複製內容'), 'success')
      setTimeout(() => (copied = false), 1600)
    }
  }

  function docLinkHandler(node: HTMLElement) {
    const onClick = (event: MouseEvent) => {
      const anchor = (event.target as HTMLElement | null)?.closest<HTMLAnchorElement>('a')
      if (!anchor) return
      event.preventDefault()
      const href = anchor.getAttribute('href') ?? ''
      if (/^(https?:|mailto:)/i.test(href)) void openExternal(href)
    }
    node.addEventListener('click', onClick)
    return {
      destroy() {
        node.removeEventListener('click', onClick)
      }
    }
  }

  // ---------- Loading ----------
  async function loadAttachment() {
    status = 'loading'
    errorMsg = ''
    imageLoaded = false
    copied = false
    pdfPasswordInput = ''
    pdfPasswordIncorrect = false
    pdfPasswordVisible = false
    pdfPasswordUpdate = null
    if (mode === 'none' || mode === 'image') {
      status = 'ready'
      return
    }
    const ctrl = new AbortController()
    abortCtrl = ctrl
    try {
      const res = await fetch(url, { signal: ctrl.signal })
      if (!res.ok) throw new Error(t('讀取附件失敗（HTTP {status}）', { status: res.status }))
      if (mode === 'pdf') {
        await loadPdf(await res.arrayBuffer())
        return
      }
      if (mode === 'docx') {
        const buf = await res.arrayBuffer()
        const mod: any = await import('mammoth')
        const mammoth = mod.default ?? mod
        const result = await mammoth.convertToHtml({ arrayBuffer: buf })
        if (ctrl.signal.aborted) return
        docHtml = sanitizeDocxHtml(result?.value ?? '')
        if (!docHtml.trim()) {
          status = 'error'
          errorMsg = t('這份文件沒有可顯示的文字內容')
          return
        }
        status = 'ready'
        return
      }
      if (mode === 'sheet') {
        await loadSheets(await res.arrayBuffer())
        if (ctrl.signal.aborted) return
        status = 'ready'
        return
      }
      if (mode === 'pptx') {
        const buf = await res.arrayBuffer()
        if (ctrl.signal.aborted) return
        status = 'ready'
        await tick()
        await renderPptx(buf, ctrl.signal)
        return
      }
      // Text-ish formats
      const raw = await res.text()
      if (ctrl.signal.aborted) return
      let text = raw.replace(/^\uFEFF/, '').replace(/\r\n?/g, '\n')
      textTruncated = text.length > MAX_TEXT_CHARS
      if (textTruncated) text = text.slice(0, MAX_TEXT_CHARS)
      if (mode === 'json') {
        try {
          text = JSON.stringify(JSON.parse(text), null, 2)
        } catch {
          // keep raw JSON-ish text when it is not strictly valid JSON
        }
      }
      textContent = text
      textWrap = mode === 'text' && isPlainTextFile
      status = 'ready'
    } catch (err) {
      if (ctrl.signal.aborted) return
      status = 'error'
      errorMsg = (err as Error)?.message || t('無法載入附件內容')
    }
  }

  async function loadSheets(buf: ArrayBuffer) {
    const ext = fileExtLower(attachment.name)
    if (CSV_EXTS.has(ext)) {
      const text = new TextDecoder('utf-8').decode(buf)
      const parsed = parseDelimited(text, ext === 'tsv' ? '\t' : ',')
      sheets = [
        {
          name: t('{ext} 內容', { ext: ext.toUpperCase() }),
          rows: parsed.rows,
          totalRows: parsed.totalRows,
          truncated: parsed.truncated,
          columnCount: parsed.columnCount
        }
      ]
      activeSheet = 0
      return
    }
    const mod: any = await import('xlsx')
    const XLSX = mod.default ?? mod
    const wb = XLSX.read(buf, { type: 'array' })
    const names: string[] = wb.SheetNames ?? []
    const out: SheetData[] = []
    for (const name of names) {
      const ws = wb.Sheets[name]
      if (!ws) continue
      const aoa = XLSX.utils.sheet_to_json(ws, { header: 1, raw: false, defval: '', blankrows: false }) as unknown[][]
      const totalRows = Array.isArray(aoa) ? aoa.length : 0
      const shown = Array.isArray(aoa) ? aoa.slice(0, MAX_SHEET_ROWS) : []
      let columnCount = 0
      let truncated = totalRows > MAX_SHEET_ROWS
      const rows = shown.map((r) => {
        if (!Array.isArray(r)) return []
        if (r.length > MAX_SHEET_COLS) truncated = true
        const arr = r.slice(0, MAX_SHEET_COLS).map((c) => String(c ?? ''))
        columnCount = Math.max(columnCount, arr.length)
        return arr
      })
      const width = Math.max(columnCount, 1)
      const normalized = rows.map((r) => (r.length === width ? r : [...r, ...Array<string>(width - r.length).fill('')]))
      out.push({ name, rows: normalized, totalRows, truncated, columnCount: width })
    }
    sheets = out
    activeSheet = 0
  }

  // ---------- PDF rendering ----------
  async function loadPdf(buf: ArrayBuffer) {
    const pdfjs: any = await import('pdfjs-dist')
    const workerUrl = (await import('pdfjs-dist/build/pdf.worker.min.mjs?url')).default
    pdfjs.GlobalWorkerOptions.workerSrc = workerUrl
    const base = `${(import.meta.env.BASE_URL || '/').replace(/\/?$/, '/')}pdfjs/`
    const task = pdfjs.getDocument({
      data: new Uint8Array(buf),
      cMapUrl: `${base}cmaps/`,
      cMapPacked: true,
      standardFontDataUrl: `${base}standard_fonts/`
    })
    pdfTask = task
    task.onPassword = (updatePassword: (password: string) => void, reason: number) => {
      if (abortCtrl?.signal.aborted) return
      pdfPasswordUpdate = updatePassword
      pdfPasswordIncorrect = pdfPasswordPrompt(reason).incorrect
      pdfPasswordInput = ''
      pdfPasswordVisible = false
      status = 'password'
      void tick().then(() => pdfPasswordEl?.focus())
    }
    const doc = (await task.promise) as PDFDocumentProxy
    pdfPasswordUpdate = null
    pdfPasswordInput = ''
    if (abortCtrl?.signal.aborted) {
      try {
        await doc.destroy()
      } catch {
        // ignore
      }
      return
    }
    pdfDoc = doc
    pdfPageCount = doc.numPages
    pdfPage = 1
    pdfPageField = '1'
    pdfZoom = 1
    pdfSidebarOpen = doc.numPages > 1
    pdfThumbRendered.clear()
    status = 'ready'
    await tick()
    attachPdfResizeObserver()
    attachPdfThumbObserver()
    await renderPdfPage()
  }

  function submitPdfPassword() {
    const update = pdfPasswordUpdate
    const password = pdfPasswordInput
    if (!update || !password) return
    // Clear before handing over so the password is not retained in state;
    // a wrong password re-prompts via onPassword with INCORRECT_PASSWORD.
    pdfPasswordInput = ''
    pdfPasswordIncorrect = false
    pdfPasswordVisible = false
    status = 'loading'
    update(password)
  }

  const MAX_CANVAS_PIXELS = 16_000_000

  async function renderPdfPage() {
    const doc = pdfDoc
    const canvas = pdfCanvasEl
    const stage = pdfStageEl
    if (!doc || !canvas || !stage) return
    const seq = ++pdfRenderSeq
    pdfBusy = true
    try {
      const pageNumber = Math.min(Math.max(pdfPage, 1), Math.max(pdfPageCount, 1))
      const page = await doc.getPage(pageNumber)
      if (seq !== pdfRenderSeq) return
      const baseViewport = page.getViewport({ scale: 1 })
      const available = Math.max(stage.clientWidth - 36, 200)
      const fitScale = available / baseViewport.width
      const scale = Math.max(0.1, fitScale * pdfZoom)
      const viewport = page.getViewport({ scale })
      const dpr = Math.min(window.devicePixelRatio || 1, 2)
      const cssWidth = viewport.width
      const cssHeight = viewport.height
      let pixelScale = dpr
      if (cssWidth * dpr * cssHeight * dpr > MAX_CANVAS_PIXELS) {
        pixelScale = Math.sqrt(MAX_CANVAS_PIXELS / Math.max(cssWidth * cssHeight, 1))
      }
      canvas.width = Math.max(1, Math.floor(cssWidth * pixelScale))
      canvas.height = Math.max(1, Math.floor(cssHeight * pixelScale))
      canvas.style.width = `${Math.floor(cssWidth)}px`
      canvas.style.height = `${Math.floor(cssHeight)}px`
      const ctx = canvas.getContext('2d')
      if (!ctx) throw new Error(t('無法建立畫布'))
      pdfRenderTask?.cancel()
      const renderTask = page.render({
        canvasContext: ctx,
        viewport,
        transform: pixelScale !== 1 ? [pixelScale, 0, 0, pixelScale, 0, 0] : undefined
      } as any)
      pdfRenderTask = renderTask
      await renderTask.promise
    } catch (err: any) {
      if (err?.name === 'RenderingCancelledException') return
      if (seq === pdfRenderSeq) {
        status = 'error'
        errorMsg = err?.message || t('PDF 頁面繪製失敗')
      }
    } finally {
      if (seq === pdfRenderSeq) pdfBusy = false
    }
  }

  function attachPdfResizeObserver() {
    pdfResizeObs?.disconnect()
    if (!pdfStageEl || typeof ResizeObserver === 'undefined') return
    let lastWidth = pdfStageEl.clientWidth
    pdfResizeObs = new ResizeObserver(() => {
      if (!pdfStageEl) return
      const width = pdfStageEl.clientWidth
      if (Math.abs(width - lastWidth) < 8) return
      lastWidth = width
      window.clearTimeout(resizeTimer)
      resizeTimer = window.setTimeout(() => {
        void renderPdfPage()
      }, 120)
    })
    pdfResizeObs.observe(pdfStageEl)
  }

  function goPdfPage(delta: number) {
    jumpPdfPage(pdfPage + delta)
  }

  function jumpPdfPage(target: number) {
    if (pdfPageCount <= 1) return
    const next = Math.min(pdfPageCount, Math.max(1, Math.round(target)))
    pdfPageField = String(next)
    if (next === pdfPage) return
    pdfPage = next
    pdfStageEl?.scrollTo({ top: 0, left: 0 })
    void renderPdfPage()
    scrollThumbIntoView(next)
  }

  function scrollThumbIntoView(page: number) {
    const btn = pdfThumbHostEl?.querySelector<HTMLElement>(`[data-thumb-btn="${page}"]`)
    btn?.scrollIntoView({ block: 'nearest' })
  }

  function commitPdfPageField() {
    const parsed = Number.parseInt(pdfPageField, 10)
    if (Number.isFinite(parsed)) jumpPdfPage(parsed)
    else pdfPageField = String(pdfPage)
  }

  function togglePdfSidebar() {
    pdfSidebarOpen = !pdfSidebarOpen
    if (pdfSidebarOpen) {
      void tick().then(() => {
        attachPdfThumbObserver()
        scrollThumbIntoView(pdfPage)
      })
    }
  }

  // Lazy thumbnail rendering: only pages scrolled into the sidebar render.
  function attachPdfThumbObserver() {
    pdfThumbObserver?.disconnect()
    pdfThumbObserver = null
    if (!pdfThumbHostEl || typeof IntersectionObserver === 'undefined') return
    pdfThumbObserver = new IntersectionObserver(
      (entries) => {
        for (const entry of entries) {
          if (!entry.isIntersecting) continue
          const page = Number((entry.target as HTMLElement).dataset.thumbPage)
          if (page >= 1) void renderPdfThumb(page)
        }
      },
      { root: pdfThumbHostEl, rootMargin: '240px 0px' }
    )
    const hostRect = pdfThumbHostEl.getBoundingClientRect()
    pdfThumbHostEl.querySelectorAll('canvas[data-thumb-page]').forEach((c) => {
      const page = Number((c as HTMLElement).dataset.thumbPage)
      if (pdfThumbRendered.has(page)) return
      pdfThumbObserver?.observe(c)
      // Render already-visible thumbs immediately; do not rely solely on
      // IntersectionObserver firing for the initial viewport.
      const r = (c as HTMLElement).getBoundingClientRect()
      if (r.bottom >= hostRect.top - 240 && r.top <= hostRect.bottom + 240) {
        void renderPdfThumb(page)
      }
    })
  }

  async function renderPdfThumb(pageNumber: number) {
    const doc = pdfDoc
    if (!doc || pdfThumbRendered.has(pageNumber) || pdfThumbPending.has(pageNumber)) return
    const canvas = pdfThumbHostEl?.querySelector<HTMLCanvasElement>(`canvas[data-thumb-page="${pageNumber}"]`)
    if (!canvas) return
    pdfThumbPending.add(pageNumber)
    try {
      const page = await doc.getPage(pageNumber)
      if (pdfDoc !== doc) return
      const base = page.getViewport({ scale: 1 })
      const cssWidth = 118
      const scale = cssWidth / base.width
      const viewport = page.getViewport({ scale })
      const dpr = Math.min(window.devicePixelRatio || 1, 2)
      canvas.width = Math.max(1, Math.floor(viewport.width * dpr))
      canvas.height = Math.max(1, Math.floor(viewport.height * dpr))
      canvas.style.width = `${Math.floor(viewport.width)}px`
      canvas.style.height = `${Math.floor(viewport.height)}px`
      const ctx = canvas.getContext('2d')
      if (!ctx) return
      const task = page.render({
        canvasContext: ctx,
        viewport,
        transform: dpr !== 1 ? [dpr, 0, 0, dpr, 0, 0] : undefined
      } as any)
      pdfThumbTasks.add(task)
      try {
        await task.promise
      } finally {
        pdfThumbTasks.delete(task)
      }
      pdfThumbRendered.add(pageNumber)
      pdfThumbRetries.delete(pageNumber)
      pdfThumbObserver?.unobserve(canvas)
    } catch {
      // Thumbnail failure is non-fatal; the main page render still works.
      // Retry a few times: a render cancelled mid-flight leaves a blank
      // canvas and IntersectionObserver will not refire while it stays
      // visible, so without this the thumbnail would stay blank forever.
      const retries = pdfThumbRetries.get(pageNumber) ?? 0
      if (pdfDoc === doc && retries < 3) {
        pdfThumbRetries.set(pageNumber, retries + 1)
        window.setTimeout(() => void renderPdfThumb(pageNumber), 300 * (retries + 1))
      }
    } finally {
      pdfThumbPending.delete(pageNumber)
    }
  }

  function zoomPdf(factor: number) {
    const next = Math.min(4, Math.max(0.4, Math.round(pdfZoom * factor * 100) / 100))
    if (next === pdfZoom) return
    pdfZoom = next
    void renderPdfPage()
  }

  function fitPdfWidth() {
    if (pdfZoom === 1) return
    pdfZoom = 1
    void renderPdfPage()
  }

  // ---------- PPTX rendering ----------
  async function renderPptx(buf: ArrayBuffer, signal: AbortSignal) {
    pptxLoading = true
    pptxError = ''
    pptxSlides = 0
    try {
      await tick()
      const container = pptxEl
      if (!container) throw new Error(t('找不到簡報預覽區'))
      container.innerHTML = ''
      const mod: any = await import('pptx-preview')
      const init = mod.init ?? mod.default?.init
      if (typeof init !== 'function') throw new Error(t('簡報預覽模組載入失敗'))
      if (signal.aborted) return
      const host = container.parentElement ?? container
      const stageWidth = Math.min(Math.max(host.clientWidth - 48, 320), 960)
      const stageHeight = Math.round((stageWidth * 9) / 16)
      const previewer = init(container, { width: stageWidth, height: stageHeight, mode: 'list' })
      pptxPreviewer = previewer
      const result = await previewer.preview(buf.slice(0))
      if (signal.aborted) return
      const slides = result?.slides ?? previewer?.pptx?.slides
      pptxSlides = Array.isArray(slides) ? slides.length : 0
    } catch (err) {
      if (signal.aborted) return
      pptxError = (err as Error)?.message || t('無法解析這份簡報')
    } finally {
      pptxLoading = false
    }
  }

  // ---------- Lifecycle ----------
  function handleKeydown(event: KeyboardEvent) {
    if (event.key === 'Escape' && !isImeComposing(event)) {
      event.preventDefault()
      if (maximized) maximized = false
      else close()
      return
    }
    if (mode !== 'pdf' || status !== 'ready') return
    const target = event.target as HTMLElement | null
    if (target && (target.tagName === 'INPUT' || target.tagName === 'TEXTAREA')) return
    if (event.key === 'ArrowLeft' || event.key === 'PageUp') {
      event.preventDefault()
      goPdfPage(-1)
    } else if (event.key === 'ArrowRight' || event.key === 'PageDown') {
      event.preventDefault()
      goPdfPage(1)
    }
  }

  function cleanup() {
    abortCtrl?.abort()
    pdfPasswordInput = ''
    pdfPasswordUpdate = null
    try {
      void pdfTask?.destroy()
    } catch {
      // ignore
    }
    pdfTask = null
    pdfRenderTask?.cancel()
    pdfThumbObserver?.disconnect()
    pdfThumbObserver = null
    for (const task of pdfThumbTasks) task.cancel()
    pdfThumbTasks.clear()
    pdfResizeObs?.disconnect()
    if (resizeTimer) window.clearTimeout(resizeTimer)
    try {
      pdfDoc?.destroy()
    } catch {
      // ignore
    }
    try {
      pptxPreviewer?.destroy?.()
    } catch {
      // ignore
    }
  }

  onMount(() => {
    window.addEventListener('keydown', handleKeydown)
    void loadAttachment()
    return () => {
      window.removeEventListener('keydown', handleKeydown)
      cleanup()
    }
  })
</script>

<div
  class="viewer-scrim"
  class:maximized
  role="presentation"
  onclick={(e) => {
    if (e.target === e.currentTarget) close()
  }}
>
  <div class="viewer-modal" class:maximized role="dialog" aria-modal="true" aria-label={t('附件檢視：{name}', { name: attachment.name })} use:modalTrap={{ initialFocus: '.viewer-close-btn' }}>
    <header
      class="viewer-head"
      ondblclick={(e) => {
        if (!(e.target as HTMLElement).closest('button')) maximized = !maximized
      }}
    >
      <div class="viewer-file">
        <span class="viewer-file-icon">
          {#if mode === 'image'}
            <FileImage size={19} strokeWidth={1.9} />
          {:else if mode === 'sheet'}
            <FileSpreadsheet size={19} strokeWidth={1.9} />
          {:else if mode === 'pptx'}
            <Presentation size={19} strokeWidth={1.9} />
          {:else if mode === 'pdf' || mode === 'docx' || mode === 'markdown' || mode === 'json' || mode === 'text'}
            <FileText size={19} strokeWidth={1.9} />
          {:else}
            <FileIcon size={19} strokeWidth={1.9} />
          {/if}
        </span>
        <div class="viewer-file-text">
          <h2 title={attachment.name}>{attachment.name}</h2>
          <span>
            {ext} · {t(metaLabel)} · {formatFileSize(attachment.size)}
            <span class="readonly-tag"><Lock size={11} strokeWidth={2.2} /> {t('唯讀檢視')}{engineName ? ` · ${engineName}` : ''}</span>
          </span>
        </div>
      </div>
      <div class="viewer-head-actions">
        {#if officeAvailable}
          <button type="button" class="head-action office-action" onclick={openInOffice} title={t('以 OnlyOffice 檢視（唯讀）')} aria-label={t('以 OnlyOffice 檢視')}>
            <span class="office-mark" aria-hidden="true">O</span>
            <span class="office-action-text">OnlyOffice</span>
          </button>
        {/if}
        <button type="button" class="head-action" onclick={() => void handleDownload()} title={t('下載附件')} aria-label={t('下載附件')}>
          <Download size={16} />
        </button>
        <button
          type="button"
          class="head-action"
          onclick={() => (maximized = !maximized)}
          title={maximized ? t('還原視窗大小') : t('放大檢視（全螢幕）')}
          aria-label={maximized ? t('還原視窗大小') : t('放大檢視')}
          aria-pressed={maximized}
        >
          {#if maximized}<Minimize2 size={16} />{:else}<Maximize2 size={16} />{/if}
        </button>
        <span class="head-sep"></span>
        <button type="button" class="viewer-close-btn" onclick={close} title={t('關閉（Esc）')} aria-label={t('關閉附件檢視')}>
          <X size={18} />
        </button>
      </div>
    </header>

    <div class="viewer-body" class:canvas-mode={mode === 'pdf'}>
      {#if status === 'loading'}
        <div class="state-panel" role="status" aria-busy="true">
          <span class="loader-ring"></span>
          <strong>{t('正在載入附件…')}</strong>
          <span class="state-filename" title={attachment.name}>{attachment.name}</span>
        </div>
      {:else if status === 'password'}
        <div class="state-panel">
          <span class="state-icon"><Lock size={24} strokeWidth={1.9} /></span>
          <strong>{t('這份 PDF 已加密')}</strong>
          <span>{t('請輸入開啟密碼以預覽。密碼只用於這次預覽，不會儲存；下載的仍是原始加密檔案。')}</span>
          {#if pdfPasswordIncorrect}
            <span class="password-error" role="alert">{t('密碼不正確，請再試一次。')}</span>
          {/if}
          <div class="password-row">
            <input
              class="password-input"
              class:incorrect={pdfPasswordIncorrect}
              bind:this={pdfPasswordEl}
              bind:value={pdfPasswordInput}
              type={pdfPasswordVisible ? 'text' : 'password'}
              placeholder={t('PDF 密碼')}
              aria-label={t('PDF 密碼')}
              autocomplete="off"
              autocapitalize="off"
              spellcheck="false"
              onkeydown={(e) => {
                if (e.key === 'Enter' && !isImeComposing(e)) {
                  e.preventDefault()
                  submitPdfPassword()
                }
              }}
            />
            <button
              type="button"
              class="btn btn-soft password-toggle"
              onclick={() => (pdfPasswordVisible = !pdfPasswordVisible)}
              title={pdfPasswordVisible ? t('隱藏密碼') : t('顯示密碼')}
              aria-label={pdfPasswordVisible ? t('隱藏密碼') : t('顯示密碼')}
            >
              {#if pdfPasswordVisible}<EyeOff size={15} />{:else}<Eye size={15} />{/if}
            </button>
          </div>
          <div class="state-actions">
            <button type="button" class="btn btn-primary" disabled={!pdfPasswordInput} onclick={submitPdfPassword}>
              <Lock size={15} />
              {t('解鎖預覽')}
            </button>
            <button type="button" class="btn btn-soft" onclick={() => void handleDownload()}>
              <Download size={15} />
              {t('下載原檔')}
            </button>
            <button type="button" class="btn btn-soft" onclick={close}>{t('取消')}</button>
          </div>
        </div>
      {:else if status === 'error'}
        <div class="state-panel error">
          <span class="state-icon error"><CircleAlert size={24} strokeWidth={1.9} /></span>
          <strong>{t('無法預覽這個附件')}</strong>
          <span>{errorMsg || t('檔案可能已損毀或格式不受支援。')}</span>
          <div class="state-actions">
            <button type="button" class="btn btn-primary" onclick={() => void handleDownload()}>
              <Download size={15} />
              {t('下載附件')}
            </button>
            <button type="button" class="btn btn-soft" onclick={() => void loadAttachment()}>
              <RotateCw size={14} />
              {t('重試')}
            </button>
          </div>
        </div>
      {:else if mode === 'image'}
        <div class="image-stage">
          <img
            src={url}
            alt={attachment.name}
            class:loading={!imageLoaded}
            onload={() => (imageLoaded = true)}
            onerror={() => {
              status = 'error'
              errorMsg = t('無法顯示這張圖片')
            }}
          />
          {#if !imageLoaded}
            <div class="image-loading"><span class="loader-ring"></span></div>
          {/if}
        </div>
      {:else if mode === 'pdf'}
        <div class="pdf-shell">
          <div class="pdf-toolbar" role="toolbar" aria-label={t('PDF 控制列')}>
            {#if pdfPageCount > 1}
              <button
                type="button"
                class="pdf-sidebar-toggle"
                class:active={pdfSidebarOpen}
                onclick={togglePdfSidebar}
                title={pdfSidebarOpen ? t('隱藏頁面預覽') : t('顯示頁面預覽')}
                aria-label={pdfSidebarOpen ? t('隱藏頁面預覽') : t('顯示頁面預覽')}
                aria-pressed={pdfSidebarOpen}
              >
                <PanelLeft size={15} />
              </button>
            {/if}
            <div class="pdf-nav">
              <button type="button" onclick={() => goPdfPage(-1)} disabled={pdfPage <= 1 || pdfBusy} title={t('上一頁（←）')} aria-label={t('上一頁')}>
                <ChevronLeft size={16} />
              </button>
              <span class="pdf-page-indicator">
                <input
                  class="pdf-page-input"
                  type="text"
                  inputmode="numeric"
                  bind:value={pdfPageField}
                  bind:this={pdfPageInputEl}
                  aria-label={t('目前第 {page} 頁，共 {count} 頁，輸入頁碼跳頁', { page: pdfPage, count: pdfPageCount })}
                  onfocus={() => pdfPageInputEl?.select()}
                  onkeydown={(e) => {
                    if (e.key === 'Enter' && !isImeComposing(e)) {
                      e.preventDefault()
                      commitPdfPageField()
                      pdfPageInputEl?.blur()
                    } else if (e.key === 'Escape') {
                      pdfPageField = String(pdfPage)
                      pdfPageInputEl?.blur()
                    }
                    e.stopPropagation()
                  }}
                  onblur={commitPdfPageField}
                />
                <span aria-hidden="true">/ {pdfPageCount}</span>
              </span>
              <button type="button" onclick={() => goPdfPage(1)} disabled={pdfPage >= pdfPageCount || pdfBusy} title={t('下一頁（→）')} aria-label={t('下一頁')}>
                <ChevronRight size={16} />
              </button>
            </div>
            <div class="pdf-zoom">
              <button type="button" onclick={() => zoomPdf(1 / 1.2)} disabled={pdfZoom <= 0.4} title={t('縮小')} aria-label={t('縮小')}>
                <ZoomOut size={15} />
              </button>
              <span class="pdf-zoom-label">{Math.round(pdfZoom * 100)}%</span>
              <button type="button" onclick={() => zoomPdf(1.2)} disabled={pdfZoom >= 4} title={t('放大')} aria-label={t('放大')}>
                <ZoomIn size={15} />
              </button>
              <button type="button" onclick={fitPdfWidth} disabled={pdfZoom === 1} title={t('符合視窗寬度')} aria-label={t('符合視窗寬度')}>
                <Maximize2 size={14} />
              </button>
            </div>
            {#if pdfBusy}
              <span class="pdf-busy" aria-hidden="true"><RotateCw size={13} class="spinning" /> {t('繪製中')}</span>
            {/if}
          </div>
          <div class="pdf-body">
            {#if pdfSidebarOpen && pdfPageCount > 1}
              <aside class="pdf-sidebar scroll-area" bind:this={pdfThumbHostEl} aria-label={t('頁面預覽')}>
                {#each pdfPageNumbers as page (page)}
                  <button
                    type="button"
                    class="pdf-thumb"
                    class:active={page === pdfPage}
                    data-thumb-btn={page}
                    title={t('第 {page} 頁', { page })}
                    aria-label={t('跳到第 {page} 頁', { page })}
                    aria-current={page === pdfPage ? 'page' : undefined}
                    onclick={() => jumpPdfPage(page)}
                  >
                    <canvas class="pdf-thumb-canvas" data-thumb-page={page}></canvas>
                    <span class="pdf-thumb-label">{page}</span>
                  </button>
                {/each}
              </aside>
            {/if}
            <div class="pdf-stage scroll-area" bind:this={pdfStageEl}>
              <div class="pdf-page">
                <canvas bind:this={pdfCanvasEl} aria-label={t('PDF 第 {page} 頁', { page: pdfPage })}></canvas>
              </div>
            </div>
          </div>
        </div>
      {:else if mode === 'docx'}
        <div class="doc-scroll scroll-area">
          <article class="doc-page rich-doc" use:docLinkHandler>
            {@html docHtml}
          </article>
        </div>
      {:else if mode === 'sheet'}
        <div class="sheet-shell">
          {#if sheets.length > 1}
            <div class="sheet-tabs" role="tablist" aria-label={t('工作表')}>
              {#each sheets as sheet, index (sheet.name + index)}
                <button
                  type="button"
                  role="tab"
                  aria-selected={index === activeSheet}
                  class:active={index === activeSheet}
                  onclick={() => (activeSheet = index)}
                >
                  {sheet.name || t('工作表 {n}', { n: index + 1 })}
                </button>
              {/each}
            </div>
          {/if}
          {#if activeSheetData}
            <div class="sheet-meta">
              <span>
                {t('{name} · {rows} 列 × {cols} 欄', { name: activeSheetData.name || t('工作表'), rows: activeSheetData.totalRows, cols: activeSheetData.columnCount })}
                {#if activeSheetData.truncated}
                  <strong>{t('（僅顯示前 {rows} 列、{cols} 欄）', { rows: MAX_SHEET_ROWS, cols: MAX_SHEET_COLS })}</strong>
                {/if}
              </span>
            </div>
            {#if activeSheetRowCount === 0}
              <div class="state-panel compact">
                <FileSpreadsheet size={24} strokeWidth={1.7} />
                <strong>{t('這個工作表沒有內容')}</strong>
              </div>
            {:else}
              <div class="table-scroll scroll-area">
                <table class="data-table">
                  <thead>
                    <tr>
                      <th class="row-num" aria-label={t('列號')}></th>
                      {#each activeSheetCols as c (c)}
                        <th class="col-head" scope="col">{columnName(c)}</th>
                      {/each}
                    </tr>
                  </thead>
                  <tbody>
                    {#each activeSheetData.rows as row, r (r)}
                      <tr>
                        <th class="row-num" scope="row">{r + 1}</th>
                        {#each row as cell, c (c)}
                          <td title={cell}>{cell}</td>
                        {/each}
                      </tr>
                    {/each}
                  </tbody>
                </table>
              </div>
            {/if}
          {:else}
            <div class="state-panel compact">
              <FileSpreadsheet size={24} strokeWidth={1.7} />
              <strong>{t('這份試算表沒有工作表')}</strong>
            </div>
          {/if}
        </div>
      {:else if mode === 'pptx'}
        <div class="pptx-scroll scroll-area">
          <div class="pptx-stage" bind:this={pptxEl}></div>
          {#if pptxLoading}
            <div class="pptx-overlay">
              <span class="loader-ring"></span>
              <strong>{t('正在排版簡報投影片…')}</strong>
            </div>
          {:else if pptxError}
            <div class="state-panel compact error">
              <span class="state-icon error"><CircleAlert size={24} strokeWidth={1.9} /></span>
              <strong>{t('無法預覽這份簡報')}</strong>
              <span>{pptxError}</span>
              <button type="button" class="btn btn-primary" onclick={() => void handleDownload()}>
                <Download size={15} />
                {t('下載附件')}
              </button>
            </div>
          {/if}
        </div>
      {:else if mode === 'markdown'}
        <div class="doc-scroll scroll-area">
          <article class="doc-page md-doc">
            <MarkdownView markdown={textContent} lazy={false} />
          </article>
        </div>
      {:else if mode === 'json' || mode === 'text'}
        <div class="text-shell">
          <div class="text-toolbar">
            <span class="text-lang">{t(textFormatLabel(attachment.name))}</span>
            {#if textTruncated}
              <span class="text-note">{t('檔案較大，僅顯示前 {n} 個字元', { n: MAX_TEXT_CHARS.toLocaleString() })}</span>
            {/if}
            <span class="text-toolbar-spacer"></span>
            <button type="button" class="text-tool" class:active={textWrap} aria-pressed={textWrap} onclick={() => (textWrap = !textWrap)} title={t('切換自動換行')}>
              {textWrap ? t('自動換行：開') : t('自動換行：關')}
            </button>
            <button type="button" class="text-tool" onclick={() => void copyContent()} title={t('複製全部內容')}>
              {#if copied}<Check size={13} strokeWidth={2.4} /> {t('已複製')}{:else}<Copy size={13} /> {t('複製')}{/if}
            </button>
          </div>
          <div class="text-scroll scroll-area">
            <pre class="text-view" class:wrap={textWrap}>{textContent}</pre>
          </div>
        </div>
      {:else}
        <div class="state-panel">
          <span class="state-icon">
            {#if attachment.office}
              <FileText size={24} strokeWidth={1.8} />
            {:else}
              <FileIcon size={24} strokeWidth={1.8} />
            {/if}
          </span>
          <strong>{t('此格式無法在瀏覽器內預覽')}</strong>
          {#if ['HEIC', 'HEIF', 'TIFF', 'TIF'].includes(ext)}
            <span>
              {t('{ext} 圖片無法在瀏覽器內預覽（多數瀏覽器不支援此格式解碼）。請下載後用本機相片程式開啟。', { ext })}
            </span>
          {:else if attachment.office}
            <span>
              {t('這是 {ext} 文件，瀏覽器內沒有唯讀預覽。可下載後用本機程式開啟', { ext })}{#if officeAvailable}{t('，或改用 OnlyOffice 檢視／編輯')}{/if}。
            </span>
          {:else}
            <span>
              {t('{ext} 檔案目前只支援下載。可線上唯讀檢視 PDF、DOCX、XLSX、ODS、PPTX 與常見純文字格式。', { ext })}
            </span>
          {/if}
          <div class="state-actions">
            {#if officeAvailable}
              <button type="button" class="btn btn-primary" onclick={openInOffice}>
                <span class="office-mark" aria-hidden="true">O</span>
                {t('以 OnlyOffice 檢視')}
              </button>
            {/if}
            <button type="button" class="btn btn-soft" class:btn-primary={!officeAvailable} onclick={() => void handleDownload()}>
              <Download size={15} />
              {t('下載附件')}
            </button>
          </div>
        </div>
      {/if}
    </div>

    <footer class="viewer-foot">
      <span class="foot-left">
        <span class="foot-dot"></span>
        {t('唯讀預覽，不會修改原始附件')}
      </span>
      <span class="foot-right">
        {#if mode === 'pptx' && pptxSlides > 0}
          <span>{t('{n} 張投影片', { n: pptxSlides })}</span>
          <span class="foot-sep">·</span>
        {/if}
        {#if mode === 'pdf' && pdfPageCount > 0}
          <span>{t('{n} 頁', { n: pdfPageCount })}</span>
          <span class="foot-sep">·</span>
        {/if}
        {t('需要編輯請下載後使用本機程式')}{#if officeAvailable}{t('，或交給 OnlyOffice')}{/if}
      </span>
    </footer>
  </div>
</div>

<style>
  .viewer-scrim {
    position: fixed;
    inset: 0;
    z-index: 92;
    display: flex;
    align-items: center;
    justify-content: center;
    padding: 22px;
    background: rgba(8, 19, 14, 0.62);
    backdrop-filter: blur(8px);
    animation: fade-in 0.2s var(--ease);
  }

  .viewer-scrim.maximized {
    padding: 0;
  }

  .viewer-modal.maximized {
    width: 100vw;
    height: 100dvh;
    border-radius: 0;
    border: none;
  }

  .viewer-modal {
    display: flex;
    flex-direction: column;
    width: min(1180px, 96vw);
    height: min(90vh, 920px);
    border-radius: 22px;
    overflow: hidden;
    background: var(--card-strong);
    border: 1px solid rgba(255, 255, 255, 0.14);
    box-shadow: 0 50px 110px -34px rgba(0, 0, 0, 0.72);
    animation: pop-in 0.26s var(--ease-out);
  }

  .viewer-head {
    flex: none;
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 14px;
    height: 60px;
    padding: 0 12px 0 16px;
    color: #f8f2e7;
    background:
      radial-gradient(320px 120px at 8% 0%, rgba(var(--band-glow-rgb), 0.45), transparent 70%),
      linear-gradient(120deg, var(--band-1) 0%, var(--band-2) 100%);
  }

  .viewer-file {
    display: flex;
    align-items: center;
    gap: 11px;
    min-width: 0;
  }

  .viewer-file-icon {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 36px;
    height: 36px;
    flex: none;
    border-radius: 11px;
    color: #d9efe4;
    background: rgba(93, 176, 145, 0.2);
    box-shadow: inset 0 0 0 1px rgba(93, 176, 145, 0.28);
  }

  .viewer-file-text {
    display: flex;
    flex-direction: column;
    min-width: 0;
    line-height: 1.35;
  }

  .viewer-file-text h2 {
    margin: 0;
    font-size: 14.5px;
    font-weight: 750;
    letter-spacing: -0.005em;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .viewer-file-text > span {
    display: inline-flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 4px;
    font-size: 11px;
    font-weight: 550;
    color: rgba(248, 242, 231, 0.58);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .readonly-tag {
    display: inline-flex;
    align-items: center;
    gap: 3px;
    margin-left: 4px;
    padding: 1px 6px;
    border-radius: 999px;
    font-size: 10px;
    font-weight: 700;
    color: #bfe6d4;
    background: rgba(93, 176, 145, 0.16);
    box-shadow: inset 0 0 0 1px rgba(93, 176, 145, 0.24);
  }

  .viewer-head-actions {
    display: flex;
    align-items: center;
    gap: 4px;
    flex: none;
  }

  .head-action {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    gap: 6px;
    min-width: 34px;
    height: 34px;
    padding: 0 8px;
    border-radius: 10px;
    color: rgba(248, 242, 231, 0.78);
    transition:
      background-color 0.15s var(--ease),
      color 0.15s var(--ease);
  }

  .head-action:hover {
    background: rgba(255, 255, 255, 0.13);
    color: #fff;
  }

  .office-action {
    padding: 0 11px 0 8px;
    font-size: 11.5px;
    font-weight: 750;
    color: #fff7ea;
    background: rgba(var(--ember-rgb), 0.82);
  }

  .office-action:hover {
    background: rgba(var(--ember-rgb), 1);
  }

  .office-mark {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 18px;
    height: 18px;
    flex: none;
    border-radius: 5px;
    font-size: 10px;
    font-weight: 850;
    color: inherit;
    background: rgba(255, 255, 255, 0.2);
  }

  .head-sep {
    width: 1px;
    height: 20px;
    margin: 0 4px;
    background: rgba(255, 255, 255, 0.14);
  }

  .viewer-close-btn {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 34px;
    height: 34px;
    border-radius: 10px;
    color: rgba(248, 242, 231, 0.88);
    background: rgba(255, 255, 255, 0.09);
    transition:
      background-color 0.15s var(--ease),
      color 0.15s var(--ease);
  }

  .viewer-close-btn:hover {
    background: rgba(var(--ember-rgb), 0.86);
    color: #fff;
  }

  .viewer-body {
    position: relative;
    flex: 1;
    min-height: 0;
    display: flex;
    flex-direction: column;
    background: var(--card-strong);
  }

  .viewer-body.canvas-mode {
    background: #1b2621;
  }

  /* ---------- Loading / error / unsupported panels ---------- */
  .state-panel {
    flex: 1;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 8px;
    padding: 28px;
    text-align: center;
    background:
      radial-gradient(420px 280px at 50% 36%, rgba(var(--forest-rgb), 0.08), transparent 70%),
      var(--surface);
  }

  .viewer-body.canvas-mode .state-panel {
    background:
      radial-gradient(420px 280px at 50% 36%, rgba(93, 176, 145, 0.12), transparent 70%),
      #1b2621;
    color: #f3efe6;
  }

  .viewer-body.canvas-mode .state-panel span {
    color: rgba(243, 239, 230, 0.62);
  }

  .state-panel.compact {
    flex: none;
    padding: 40px 20px;
    background: transparent;
  }

  .state-panel strong {
    font-size: 15px;
    font-weight: 750;
    color: inherit;
  }

  .state-panel > span:not(.loader-ring):not(.state-icon) {
    max-width: min(440px, 100%);
    overflow-wrap: anywhere;
    font-size: 12.5px;
    line-height: 1.7;
    color: var(--muted);
  }

  .state-panel.error strong {
    color: var(--ink);
  }

  .state-icon {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 54px;
    height: 54px;
    margin-bottom: 4px;
    border-radius: 17px;
    color: var(--forest);
    background: var(--forest-soft);
  }

  .state-icon.error {
    color: var(--danger);
    background: rgba(var(--rose-rgb), 0.12);
  }

  .loader-ring {
    width: 34px;
    height: 34px;
    margin-bottom: 6px;
    border-radius: 50%;
    border: 3px solid rgba(var(--forest-rgb), 0.16);
    border-top-color: var(--forest);
    animation: spin 0.85s linear infinite;
  }

  .viewer-body.canvas-mode .loader-ring {
    border-color: rgba(255, 255, 255, 0.16);
    border-top-color: #7cc8aa;
  }

  .state-actions {
    display: flex;
    align-items: center;
    gap: 8px;
    margin-top: 10px;
  }

  .state-actions .office-mark {
    background: rgba(255, 255, 255, 0.18);
  }

  /* ---------- Encrypted PDF password prompt ---------- */
  .password-error {
    font-weight: 700;
    color: #f0a08e !important;
  }

  .password-row {
    display: flex;
    align-items: center;
    gap: 8px;
    width: min(340px, 100%);
    margin-top: 6px;
  }

  .password-input {
    flex: 1;
    min-width: 0;
    height: 40px;
    padding: 0 13px;
    border-radius: 11px;
    font-size: 14px;
    color: var(--ink);
    background: var(--card-strong);
    border: 1px solid var(--line-strong);
    outline: none;
  }

  .password-input:focus {
    border-color: rgba(var(--forest-rgb), 0.55);
    box-shadow: 0 0 0 3px rgba(var(--forest-rgb), 0.18);
  }

  .password-input.incorrect {
    border-color: rgba(var(--rose-rgb), 0.7);
  }

  .password-input.incorrect:focus {
    box-shadow: 0 0 0 3px rgba(var(--rose-rgb), 0.2);
  }

  .password-toggle {
    flex: none;
    height: 40px;
    padding: 0 12px;
  }

  /* The PDF stage is always dark; keep secondary actions legible on it. */
  .viewer-body.canvas-mode .state-panel .btn-soft {
    color: #e8f2ea;
    background: rgba(255, 255, 255, 0.1);
    border: 1px solid rgba(255, 255, 255, 0.18);
  }

  .viewer-body.canvas-mode .state-icon {
    color: #bfe6d4;
    background: rgba(93, 176, 145, 0.18);
  }

  /* ---------- Image ---------- */
  .image-stage {
    position: relative;
    flex: 1;
    min-height: 0;
    display: flex;
    align-items: center;
    justify-content: center;
    padding: 22px;
    overflow: auto;
    background:
      radial-gradient(600px 380px at 50% 40%, rgba(93, 176, 145, 0.14), transparent 72%),
      #16221c;
  }

  .image-stage img {
    max-width: 100%;
    max-height: 100%;
    object-fit: contain;
    border-radius: 12px;
    box-shadow: 0 26px 60px -30px rgba(0, 0, 0, 0.8);
    background: rgba(255, 255, 255, 0.04);
  }

  .image-stage img.loading {
    opacity: 0;
  }

  .image-loading {
    position: absolute;
    inset: 0;
    display: flex;
    align-items: center;
    justify-content: center;
  }

  /* ---------- PDF ---------- */
  .pdf-shell {
    flex: 1;
    min-height: 0;
    display: flex;
    flex-direction: column;
    background: #1b2621;
  }

  .pdf-toolbar {
    flex: none;
    display: flex;
    align-items: center;
    justify-content: center;
    gap: 12px;
    height: 46px;
    padding: 0 16px;
    color: #e9f1ec;
    background: rgba(10, 20, 16, 0.72);
    border-bottom: 1px solid rgba(255, 255, 255, 0.08);
  }

  .pdf-nav,
  .pdf-zoom {
    display: inline-flex;
    align-items: center;
    gap: 2px;
    padding: 3px;
    border-radius: 10px;
    background: rgba(255, 255, 255, 0.07);
    box-shadow: inset 0 0 0 1px rgba(255, 255, 255, 0.06);
  }

  .pdf-toolbar button {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 28px;
    height: 26px;
    border-radius: 7px;
    color: rgba(233, 241, 236, 0.82);
    transition:
      background-color 0.14s var(--ease),
      color 0.14s var(--ease);
  }

  .pdf-toolbar button:hover:not(:disabled) {
    background: rgba(255, 255, 255, 0.12);
    color: #fff;
  }

  .pdf-toolbar button:disabled {
    opacity: 0.32;
  }

  .pdf-page-indicator,
  .pdf-zoom-label {
    min-width: 44px;
    text-align: center;
    font-size: 11.5px;
    font-weight: 700;
    font-variant-numeric: tabular-nums;
    color: #e9f1ec;
    white-space: nowrap;
  }

  .pdf-zoom-label {
    min-width: 46px;
    font-weight: 650;
    color: rgba(233, 241, 236, 0.78);
  }

  .pdf-busy {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    font-size: 11px;
    font-weight: 600;
    color: rgba(233, 241, 236, 0.6);
  }

  .pdf-body {
    flex: 1;
    min-height: 0;
    display: flex;
  }

  .pdf-sidebar {
    flex: none;
    width: 154px;
    overflow-y: auto;
    display: flex;
    flex-direction: column;
    align-items: stretch;
    gap: 6px;
    padding: 10px 8px;
    background: rgba(10, 20, 16, 0.55);
    border-right: 1px solid rgba(255, 255, 255, 0.08);
  }

  .pdf-thumb {
    display: flex;
    flex: none;
    flex-direction: column;
    align-items: center;
    gap: 4px;
    padding: 6px;
    border-radius: 8px;
    color: rgba(233, 241, 236, 0.62);
    font-size: 11px;
    font-variant-numeric: tabular-nums;
    transition:
      background-color 0.14s var(--ease),
      color 0.14s var(--ease);
  }

  .pdf-thumb:hover {
    background: rgba(255, 255, 255, 0.09);
    color: #fff;
  }

  .pdf-thumb.active {
    background: rgba(93, 176, 145, 0.22);
    color: #bfe6d4;
  }

  .pdf-thumb-canvas {
    display: block;
    width: 118px;
    min-height: 80px;
    max-width: 100%;
    background: #fff;
    border-radius: 2px;
    box-shadow: 0 2px 8px rgba(0, 0, 0, 0.4);
  }

  .pdf-thumb.active .pdf-thumb-canvas {
    outline: 2px solid #7cc8aa;
    outline-offset: 1px;
  }

  .pdf-sidebar-toggle.active {
    background: rgba(93, 176, 145, 0.3);
    color: #fff;
  }

  .pdf-page-input {
    width: 34px;
    height: 22px;
    padding: 0 2px;
    text-align: center;
    font-size: 11.5px;
    font-weight: 700;
    font-variant-numeric: tabular-nums;
    color: #e9f1ec;
    background: rgba(255, 255, 255, 0.1);
    border: 1px solid rgba(255, 255, 255, 0.14);
    border-radius: 6px;
    outline: none;
  }

  .pdf-page-input:focus {
    border-color: rgba(124, 200, 170, 0.7);
  }

  .pdf-stage {
    flex: 1;
    min-width: 0;
    min-height: 0;
    overflow: auto;
    padding: 18px;
    display: flex;
    align-items: flex-start;
    justify-content: center;
  }

  .pdf-page {
    flex: none;
    margin: 0 auto;
    border-radius: 4px;
    background: #fff;
    box-shadow: 0 24px 60px -30px rgba(0, 0, 0, 0.85);
    line-height: 0;
  }

  .pdf-page canvas {
    display: block;
    border-radius: 4px;
  }

  /* ---------- Document pages (DOCX / Markdown) ---------- */
  .doc-scroll {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    padding: 22px 20px 30px;
    background:
      radial-gradient(700px 360px at 50% 0%, rgba(var(--forest-rgb), 0.05), transparent 70%),
      var(--linen);
  }

  .doc-page {
    width: min(820px, 100%);
    margin: 0 auto;
    padding: 40px 46px 46px;
    border-radius: 14px;
    background: var(--card-strong);
    border: 1px solid rgba(var(--ink-rgb), 0.09);
    box-shadow: 0 26px 60px -38px rgba(20, 40, 30, 0.55);
    font-family: var(--font-ui);
    font-size: 14.5px;
    line-height: 1.85;
    color: var(--ink);
    overflow-wrap: break-word;
  }

  .rich-doc :global(h1),
  .rich-doc :global(h2),
  .rich-doc :global(h3),
  .rich-doc :global(h4),
  .md-doc :global(h1),
  .md-doc :global(h2),
  .md-doc :global(h3),
  .md-doc :global(h4) {
    margin: 1.2em 0 0.5em;
    font-family: var(--font-display);
    font-weight: 640;
    line-height: 1.35;
    color: var(--ink);
    letter-spacing: -0.015em;
  }

  .rich-doc :global(h1),
  .md-doc :global(h1) {
    margin-top: 0;
    font-size: 26px;
  }

  .rich-doc :global(h2),
  .md-doc :global(h2) {
    font-size: 21px;
  }

  .rich-doc :global(h3),
  .md-doc :global(h3) {
    font-size: 17px;
  }

  .rich-doc :global(h4),
  .md-doc :global(h4) {
    font-size: 15px;
  }

  .rich-doc :global(p),
  .md-doc :global(p) {
    margin: 0 0 0.85em;
  }

  .rich-doc :global(td p),
  .rich-doc :global(th p) {
    margin: 0;
  }

  .rich-doc :global(ul),
  .rich-doc :global(ol),
  .md-doc :global(ul),
  .md-doc :global(ol) {
    margin: 0 0 0.9em;
    padding-left: 1.5em;
  }

  .rich-doc :global(ul),
  .md-doc :global(ul) {
    list-style: disc;
  }

  .rich-doc :global(ol),
  .md-doc :global(ol) {
    list-style: decimal;
  }

  .rich-doc :global(li),
  .md-doc :global(li) {
    margin: 0.22em 0;
  }

  .rich-doc :global(a),
  .md-doc :global(a) {
    color: var(--forest);
    text-decoration: underline;
    text-decoration-color: rgba(var(--forest-rgb), 0.35);
    text-underline-offset: 2px;
  }

  .rich-doc :global(img),
  .md-doc :global(img) {
    display: block;
    max-width: 100%;
    height: auto;
    margin: 14px auto;
    border-radius: 8px;
  }

  .rich-doc :global(table),
  .md-doc :global(table) {
    width: 100%;
    margin: 14px 0;
    border-collapse: collapse;
    font-size: 13px;
  }

  .rich-doc :global(th),
  .rich-doc :global(td),
  .md-doc :global(th),
  .md-doc :global(td) {
    padding: 7px 10px;
    border: 1px solid var(--line);
    text-align: left;
    vertical-align: top;
  }

  .rich-doc :global(th),
  .md-doc :global(th) {
    background: rgba(var(--ink-rgb), 0.05);
    font-weight: 700;
  }

  .rich-doc :global(blockquote),
  .md-doc :global(blockquote) {
    margin: 0.9em 0;
    padding: 6px 14px;
    border-left: 3px solid var(--forest);
    border-radius: 0 8px 8px 0;
    background: rgba(var(--forest-rgb), 0.055);
    color: var(--ink-3);
  }

  .rich-doc :global(pre),
  .md-doc :global(pre) {
    margin: 0.9em 0;
    padding: 12px 14px;
    border-radius: 10px;
    background: #14261e;
    color: #e9f2ed;
    font-family: var(--font-mono);
    font-size: 12.5px;
    line-height: 1.65;
    overflow-x: auto;
  }

  .rich-doc :global(code),
  .md-doc :global(code) {
    padding: 1px 5px;
    border-radius: 5px;
    background: rgba(var(--ink-rgb), 0.07);
    font-family: var(--font-mono);
    font-size: 0.92em;
  }

  .rich-doc :global(pre code),
  .md-doc :global(pre code) {
    padding: 0;
    background: transparent;
    color: inherit;
  }

  .rich-doc :global(hr),
  .md-doc :global(hr) {
    margin: 18px 0;
    border: none;
    border-top: 1px solid var(--line);
  }

  .rich-doc :global(strong),
  .rich-doc :global(b) {
    font-weight: 750;
  }

  .md-doc :global(.md-body) {
    font-size: inherit;
    line-height: inherit;
  }

  /* ---------- Spreadsheet / CSV ---------- */
  .sheet-shell {
    flex: 1;
    min-height: 0;
    display: flex;
    flex-direction: column;
    background: var(--card-strong);
  }

  .sheet-tabs {
    flex: none;
    display: flex;
    align-items: center;
    gap: 4px;
    padding: 8px 14px;
    overflow-x: auto;
    border-bottom: 1px solid var(--line);
    background: rgba(var(--paper-rgb), 0.72);
  }

  .sheet-tabs button {
    height: 28px;
    padding: 0 12px;
    border-radius: 8px;
    font-size: 12px;
    font-weight: 650;
    color: var(--muted);
    white-space: nowrap;
    transition:
      background-color 0.14s var(--ease),
      color 0.14s var(--ease);
  }

  .sheet-tabs button:hover {
    color: var(--ink);
    background: rgba(var(--ink-rgb), 0.06);
  }

  .sheet-tabs button.active {
    color: var(--forest);
    background: var(--forest-soft);
    font-weight: 750;
  }

  .sheet-meta {
    flex: none;
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: 8px 16px;
    font-size: 11px;
    font-weight: 600;
    color: var(--muted);
    border-bottom: 1px solid var(--line-soft);
    background: var(--card-strong);
  }

  .sheet-meta strong {
    color: var(--ember-deep);
    font-weight: 700;
  }

  .table-scroll {
    flex: 1;
    min-height: 0;
    overflow: auto;
    background: var(--card);
  }

  .data-table {
    border-collapse: separate;
    border-spacing: 0;
    font-size: 12.5px;
    color: var(--ink);
    min-width: 100%;
    font-variant-numeric: tabular-nums;
  }

  .data-table th,
  .data-table td {
    padding: 6px 10px;
    border-right: 1px solid rgba(var(--ink-rgb), 0.08);
    border-bottom: 1px solid rgba(var(--ink-rgb), 0.08);
    white-space: pre-wrap;
    vertical-align: top;
    max-width: 420px;
    overflow-wrap: anywhere;
    text-align: left;
  }

  .data-table thead th {
    position: sticky;
    top: 0;
    z-index: 2;
    background: var(--paper);
    font-size: 10.5px;
    font-weight: 800;
    color: var(--ink-3);
    letter-spacing: 0.02em;
    text-align: center;
  }

  .data-table .row-num {
    position: sticky;
    left: 0;
    z-index: 1;
    min-width: 44px;
    width: 44px;
    padding: 6px 8px;
    text-align: right;
    font-size: 10.5px;
    font-weight: 650;
    color: var(--faint);
    background: var(--surface);
    border-right: 1px solid rgba(var(--ink-rgb), 0.1);
  }

  .data-table thead .row-num {
    z-index: 3;
    background: var(--linen);
  }

  .data-table tbody tr:nth-child(even) td {
    background: var(--card);
  }

  .data-table tbody tr:hover td {
    background: var(--forest-mist);
  }

  /* ---------- PPTX ---------- */
  .pptx-scroll {
    position: relative;
    flex: 1;
    min-height: 0;
    overflow: auto;
    padding: 22px 16px 30px;
    background:
      radial-gradient(700px 360px at 50% 0%, rgba(var(--forest-rgb), 0.06), transparent 70%),
      var(--linen);
  }

  .pptx-stage {
    width: fit-content;
    max-width: 100%;
    margin: 0 auto;
    border-radius: 8px;
  }

  .pptx-stage :global(.pptx-preview-wrapper) {
    height: auto !important;
    overflow: visible !important;
    background: transparent !important;
  }

  .pptx-stage :global(.pptx-preview-slide-wrapper) {
    border-radius: 8px;
    overflow: hidden;
    box-shadow: 0 20px 44px -26px rgba(10, 25, 18, 0.6);
    background: #fff;
  }

  .pptx-overlay {
    position: absolute;
    inset: 0;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 8px;
    background: rgba(var(--surface-rgb), 0.86);
    backdrop-filter: blur(3px);
    color: var(--ink);
  }

  .pptx-overlay strong {
    font-size: 13.5px;
    font-weight: 750;
  }

  .pptx-overlay span:last-child {
    font-size: 11.5px;
    color: var(--muted);
  }

  /* ---------- Text / JSON ---------- */
  .text-shell {
    flex: 1;
    min-height: 0;
    display: flex;
    flex-direction: column;
    background: var(--card);
  }

  .text-toolbar {
    flex: none;
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 7px 14px;
    border-bottom: 1px solid var(--line);
    background: rgba(var(--paper-rgb), 0.72);
  }

  .text-lang {
    display: inline-flex;
    align-items: center;
    height: 22px;
    padding: 0 8px;
    border-radius: 6px;
    font-family: var(--font-mono);
    font-size: 10.5px;
    font-weight: 750;
    letter-spacing: 0.03em;
    color: var(--forest);
    background: var(--forest-soft);
  }

  .text-note {
    font-size: 11px;
    font-weight: 600;
    color: var(--ember-deep);
  }

  .text-toolbar-spacer {
    flex: 1;
  }

  .text-tool {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    height: 26px;
    padding: 0 9px;
    border-radius: 7px;
    font-size: 11px;
    font-weight: 650;
    color: var(--muted);
    white-space: nowrap;
    transition:
      background-color 0.14s var(--ease),
      color 0.14s var(--ease);
  }

  .text-tool:hover {
    color: var(--ink);
    background: rgba(var(--ink-rgb), 0.06);
  }

  .text-tool.active {
    color: var(--forest);
    background: var(--forest-soft);
  }

  .text-scroll {
    flex: 1;
    min-height: 0;
    overflow: auto;
  }

  .text-view {
    margin: 0;
    padding: 18px 22px 28px;
    font-family: var(--font-mono);
    font-size: 12.5px;
    line-height: 1.75;
    color: var(--ink);
    tab-size: 4;
    white-space: pre;
  }

  .text-view.wrap {
    white-space: pre-wrap;
    overflow-wrap: anywhere;
  }

  .viewer-foot {
    flex: none;
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 16px;
    height: 40px;
    padding: 0 18px;
    background: var(--surface);
    border-top: 1px solid var(--line);
    font-size: 11px;
    color: var(--muted);
  }

  .foot-left {
    display: inline-flex;
    align-items: center;
    gap: 7px;
    flex: none;
    font-weight: 650;
    color: var(--ink-3);
  }

  .foot-dot {
    width: 7px;
    height: 7px;
    border-radius: 50%;
    background: var(--forest-bright);
    box-shadow: 0 0 0 3px rgba(var(--forest-bright-rgb), 0.14);
  }

  .foot-right {
    display: inline-flex;
    align-items: center;
    gap: 7px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-weight: 550;
  }

  .foot-sep {
    opacity: 0.5;
  }

  @media (max-width: 720px) {
    .viewer-scrim {
      padding: 0;
    }
    .viewer-modal {
      width: 100vw;
      height: 100dvh;
      border-radius: 0;
    }
    .viewer-file-text > span,
    .foot-right,
    .office-action-text {
      display: none;
    }
    .office-action {
      padding: 0 8px;
    }
    .doc-page {
      padding: 24px 20px 30px;
      border-radius: 10px;
    }
    .doc-scroll {
      padding: 12px 10px 20px;
    }
    .pdf-toolbar {
      gap: 6px;
      padding: 0 8px;
    }
    .pdf-busy {
      display: none;
    }
  }
</style>
