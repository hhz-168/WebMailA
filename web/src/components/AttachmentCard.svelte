<script lang="ts">
  import {
    Download,
    Eye,
    File,
    FileArchive,
    FileImage,
    FileSpreadsheet,
    FileText,
    Presentation
  } from '@lucide/svelte'
  import type { Attachment } from '@/lib/types'
  import { attachmentExt, attachmentKindLabel, formatFileSize, isEditableOffice } from '@/lib/format'
  import { isPreviewableAttachment } from '@/lib/attachmentPreview'

  interface Props {
    attachment: Attachment
    emailId: string
    onlyofficeEnabled: boolean
    onView: (emailId: string, attachment: Attachment) => void
    onOpenOffice: (emailId: string, attachment: Attachment, mode: 'edit' | 'view') => void
    onDownload: (emailId: string, attachment: Attachment) => void
  }

  let { attachment, emailId, onlyofficeEnabled, onView, onOpenOffice, onDownload }: Props = $props()

  const ext = $derived(attachmentExt(attachment.name))
  const editable = $derived(isEditableOffice(attachment.name))
  const mode = $derived<'edit' | 'view'>(attachment.office && editable ? 'edit' : 'view')
  const previewable = $derived(isPreviewableAttachment(attachment.name, attachment.kind))
  // When OnlyOffice Document Server is connected, Office files open in OnlyOffice first;
  // the built-in read-only viewer stays available as a secondary action.
  const officePrimary = $derived(attachment.office && onlyofficeEnabled)
  const showOfficeButton = $derived(attachment.office && !onlyofficeEnabled && !previewable)
  const kindClass = $derived(
    attachment.kind === 'doc'
      ? 'doc'
      : attachment.kind === 'sheet'
        ? 'sheet'
        : attachment.kind === 'slide'
          ? 'slide'
          : attachment.kind === 'pdf'
            ? 'pdf'
            : attachment.kind === 'image'
              ? 'image'
              : attachment.kind === 'archive'
                ? 'archive'
                : 'other'
  )

  const officeLabel = $derived(officePrimary ? '以 OnlyOffice 檢視' : mode === 'edit' ? '以 OnlyOffice 編輯' : '以 OnlyOffice 檢視')
</script>

<div class="attachment-card" class:office={attachment.office}>
  <span class="file-icon {kindClass}" aria-hidden="true">
    {#if attachment.kind === 'slide'}
      <Presentation size={21} strokeWidth={1.8} />
    {:else if attachment.kind === 'sheet' || attachment.kind === 'csv'}
      <FileSpreadsheet size={21} strokeWidth={1.8} />
    {:else if attachment.kind === 'image'}
      <FileImage size={21} strokeWidth={1.8} />
    {:else if attachment.kind === 'archive'}
      <FileArchive size={21} strokeWidth={1.8} />
    {:else if attachment.kind === 'doc' || attachment.kind === 'pdf' || attachment.kind === 'text'}
      <FileText size={21} strokeWidth={1.8} />
    {:else}
      <File size={21} strokeWidth={1.8} />
    {/if}
  </span>

  <div class="file-info">
    <span class="file-name" title={attachment.name}>{attachment.name}</span>
    <span class="file-meta">
      <span class="file-ext">{ext}</span>
      <span class="meta-dot">·</span>
      {attachmentKindLabel(attachment.kind)}
      <span class="meta-dot">·</span>
      {formatFileSize(attachment.size)}
      {#if attachment.office && !onlyofficeEnabled && !previewable}
        <span class="meta-dot">·</span>
        <span class="office-off" title="後端尚未設定 OnlyOffice Document Server，點擊開啟後會顯示設定說明">OnlyOffice 未連線</span>
      {/if}
    </span>
  </div>

  <div class="file-actions">
    {#if officePrimary}
      <button
        type="button"
        class="office-btn"
        onclick={() => onOpenOffice(emailId, attachment, 'view')}
        title={`以 OnlyOffice 檢視：${attachment.name}（唯讀）`}
        aria-label={`以 OnlyOffice 檢視 ${attachment.name}`}
      >
        <span class="office-mark" aria-hidden="true">O</span>
        <span class="office-btn-text">{officeLabel}</span>
      </button>
      {#if previewable}
        <button
          type="button"
          class="view-btn compact"
          onclick={() => onView(emailId, attachment)}
          title={`內建檢視：${attachment.name}（唯讀）`}
          aria-label={`內建檢視 ${attachment.name}`}
        >
          <Eye size={15} strokeWidth={2} />
        </button>
      {/if}
    {:else}
      {#if previewable}
        <button
          type="button"
          class="view-btn"
          onclick={() => onView(emailId, attachment)}
          title={`檢視 ${attachment.name}（唯讀）`}
          aria-label={`檢視 ${attachment.name}`}
        >
          <Eye size={15} strokeWidth={2} />
          <span class="view-btn-text">檢視</span>
        </button>
      {/if}
      {#if showOfficeButton}
        <button
          type="button"
          class="office-btn"
          class:view-only={mode === 'view'}
          onclick={() => onOpenOffice(emailId, attachment, mode)}
          title={`${officeLabel}：${attachment.name}`}
          aria-label={officeLabel}
        >
          <span class="office-mark" aria-hidden="true">O</span>
          <span class="office-btn-text">{officeLabel}</span>
        </button>
      {/if}
    {/if}
    <button
      type="button"
      class="icon-btn download-btn"
      onclick={() => onDownload(emailId, attachment)}
      title="下載附件"
      aria-label={`下載 ${attachment.name}`}
    >
      <Download size={16} />
    </button>
  </div>
</div>

<style>
  .attachment-card {
    display: flex;
    align-items: center;
    gap: 11px;
    min-width: 0;
    padding: 9px 10px 9px 10px;
    border-radius: 15px;
    background: var(--card-strong);
    border: 1px solid var(--line);
    box-shadow: 0 8px 20px -18px rgba(var(--ink-rgb), 0.3);
    transition:
      border-color 0.16s var(--ease),
      box-shadow 0.16s var(--ease),
      transform 0.16s var(--ease);
  }

  .attachment-card:hover {
    border-color: rgba(var(--forest-rgb), 0.26);
    box-shadow: 0 14px 26px -20px rgba(20, 45, 34, 0.42);
    transform: translateY(-1px);
  }

  .file-icon {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 40px;
    height: 40px;
    flex: none;
    border-radius: 12px;
    color: var(--ink-2);
    background: rgba(var(--ink-rgb), 0.055);
  }

  .file-icon.doc {
    color: var(--sky);
    background: color-mix(in srgb, var(--sky) 15%, transparent);
  }

  .file-icon.sheet {
    color: var(--forest);
    background: color-mix(in srgb, var(--forest) 14%, transparent);
  }

  .file-icon.slide {
    color: var(--ember-deep);
    background: var(--ember-soft);
  }

  .file-icon.pdf {
    color: var(--danger);
    background: color-mix(in srgb, var(--rose) 15%, transparent);
  }

  .file-icon.image {
    color: var(--violet);
    background: color-mix(in srgb, var(--violet) 15%, transparent);
  }

  .file-icon.archive {
    color: var(--warn-text);
    background: color-mix(in srgb, var(--gold) 18%, transparent);
  }

  .file-info {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 2px;
  }

  .file-name {
    font-size: 13px;
    font-weight: 700;
    color: var(--ink);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    letter-spacing: -0.005em;
  }

  .file-meta {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 4px;
    font-size: 11px;
    font-weight: 550;
    color: var(--muted);
  }

  .file-ext {
    font-size: 9.5px;
    font-weight: 800;
    letter-spacing: 0.05em;
    padding: 1px 5px;
    border-radius: 5px;
    color: var(--ink-3);
    background: rgba(var(--ink-rgb), 0.06);
  }

  .meta-dot {
    opacity: 0.45;
    margin: 0 1px;
  }

  .office-off {
    color: var(--ember-deep);
    font-weight: 650;
  }

  .file-actions {
    display: flex;
    align-items: center;
    gap: 4px;
    flex: none;
  }

  .view-btn,
  .office-btn {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    height: 32px;
    padding: 0 11px 0 9px;
    border-radius: 10px;
    font-size: 11.5px;
    font-weight: 750;
    color: #fffaf3;
    white-space: nowrap;
    transition:
      filter 0.16s var(--ease),
      transform 0.16s var(--ease);
  }

  .view-btn {
    background: linear-gradient(180deg, #2b7560, var(--forest-solid));
    box-shadow:
      0 8px 16px -10px rgba(var(--forest-rgb), 0.7),
      inset 0 1px 0 rgba(255, 255, 255, 0.14);
  }

  .office-btn {
    padding: 0 11px 0 8px;
    color: #fff6ee;
    background: linear-gradient(180deg, #f67b4d, #e75d2d);
    box-shadow:
      0 8px 16px -10px rgba(226, 92, 42, 0.65),
      inset 0 1px 0 rgba(255, 255, 255, 0.2);
  }

  .view-btn.compact {
    width: 32px;
    padding: 0;
    justify-content: center;
  }

  .view-btn:hover,
  .office-btn:hover {
    filter: brightness(1.07);
    transform: translateY(-1px);
  }

  .view-btn:active,
  .office-btn:active {
    transform: translateY(0) scale(0.985);
  }

  .office-mark {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 18px;
    height: 18px;
    border-radius: 5px;
    font-size: 10px;
    font-weight: 850;
    color: inherit;
    background: rgba(255, 255, 255, 0.17);
  }

  .download-btn {
    width: 32px;
    height: 32px;
    border-radius: 10px;
  }

  @media (max-width: 560px) {
    .office-btn-text,
    .view-btn-text {
      display: none;
    }
    .office-btn,
    .view-btn {
      padding: 0 8px;
    }
  }
</style>
