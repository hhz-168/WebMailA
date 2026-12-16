<script lang="ts">
  import {
    Download,
    File,
    FileArchive,
    FileImage,
    FileSpreadsheet,
    FileText,
    Presentation
  } from '@lucide/svelte'
  import type { Attachment } from '@/lib/types'
  import { attachmentExt, attachmentKindLabel, formatFileSize, isEditableOffice } from '@/lib/format'

  interface Props {
    attachment: Attachment
    emailId: string
    onlyofficeEnabled: boolean
    onOpenOffice: (emailId: string, attachment: Attachment, mode: 'edit' | 'view') => void
    onDownload: (emailId: string, attachment: Attachment) => void
  }

  let { attachment, emailId, onlyofficeEnabled, onOpenOffice, onDownload }: Props = $props()

  const ext = $derived(attachmentExt(attachment.name))
  const editable = $derived(isEditableOffice(attachment.name))
  const mode = $derived<'edit' | 'view'>(attachment.office && editable ? 'edit' : 'view')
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

  const officeLabel = $derived(mode === 'edit' ? '以 OnlyOffice 編輯' : '以 OnlyOffice 檢視')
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
      {#if attachment.office && !onlyofficeEnabled}
        <span class="meta-dot">·</span>
        <span class="office-off" title="後端尚未設定 OnlyOffice Document Server，點擊開啟後會顯示設定說明">OnlyOffice 未連線</span>
      {/if}
    </span>
  </div>

  <div class="file-actions">
    {#if attachment.office}
      <button
        type="button"
        class="office-btn"
        class:view-only={mode === 'view'}
        onclick={() => onOpenOffice(emailId, attachment, mode)}
        title={`${officeLabel}：${attachment.name}`}
      >
        <span class="office-mark" aria-hidden="true">O</span>
        <span class="office-btn-text">{officeLabel}</span>
      </button>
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
    box-shadow: 0 8px 20px -18px rgba(20, 33, 26, 0.3);
    transition:
      border-color 0.16s var(--ease),
      box-shadow 0.16s var(--ease),
      transform 0.16s var(--ease);
  }

  .attachment-card:hover {
    border-color: rgba(30, 91, 72, 0.26);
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
    background: rgba(20, 33, 26, 0.055);
  }

  .file-icon.doc {
    color: #1d5a8c;
    background: #e4eef7;
  }

  .file-icon.sheet {
    color: #1c6a4f;
    background: #e2f1e9;
  }

  .file-icon.slide {
    color: #c04c23;
    background: #fce7db;
  }

  .file-icon.pdf {
    color: #a2384a;
    background: #f8e3e7;
  }

  .file-icon.image {
    color: #6a4b91;
    background: #efe7f7;
  }

  .file-icon.archive {
    color: #7c5a13;
    background: #f5ebd2;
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
    background: rgba(20, 33, 26, 0.06);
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

  .office-btn {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    height: 32px;
    padding: 0 11px 0 8px;
    border-radius: 10px;
    font-size: 11.5px;
    font-weight: 750;
    color: #fffaf3;
    background: linear-gradient(180deg, #2b7560, var(--forest));
    box-shadow:
      0 8px 16px -10px rgba(30, 91, 72, 0.7),
      inset 0 1px 0 rgba(255, 255, 255, 0.14);
    white-space: nowrap;
    transition:
      filter 0.16s var(--ease),
      transform 0.16s var(--ease);
  }

  .office-btn:hover {
    filter: brightness(1.07);
    transform: translateY(-1px);
  }

  .office-btn:active {
    transform: translateY(0) scale(0.985);
  }

  .office-btn.view-only {
    color: #fff6ee;
    background: linear-gradient(180deg, #f67b4d, #e75d2d);
    box-shadow:
      0 8px 16px -10px rgba(226, 92, 42, 0.65),
      inset 0 1px 0 rgba(255, 255, 255, 0.2);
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
    .office-btn-text {
      display: none;
    }
    .office-btn {
      padding: 0 8px;
    }
  }
</style>
