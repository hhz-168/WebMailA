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
  import { attachmentChipAction, isPreviewableAttachment, previewModeFor } from '@/lib/attachmentPreview'
  import { attachmentUrl } from '@/lib/api'
  import { t } from '@/lib/i18n.svelte'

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
  const officeMode = $derived<'edit' | 'view'>(attachment.office && editable ? 'edit' : 'view')
  const previewable = $derived(isPreviewableAttachment(attachment.name, attachment.kind))
  const isImage = $derived(previewModeFor(attachment.name, attachment.kind) === 'image')
  // Outlook-style chip: clicking the chip previews (or opens Office / downloads
  // when there is no built-in preview). OnlyOffice stays as its own button for
  // previewable Office files; for non-previewable Office files the chip itself
  // is the OnlyOffice entry (including the not-connected setup explanation).
  const primary = $derived(attachmentChipAction({ previewable, office: attachment.office }))
  const showOfficeButton = $derived(attachment.office && primary !== 'office' && onlyofficeEnabled)
  const officeLabel = $derived(
    primary === 'office' && !onlyofficeEnabled
      ? t('以 OnlyOffice 開啟')
      : officeMode === 'edit' && primary === 'office'
        ? t('以 OnlyOffice 編輯')
        : t('以 OnlyOffice 檢視')
  )
  const primaryTitle = $derived(
    primary === 'preview'
      ? t('檢視 {name}（唯讀）', { name: attachment.name })
      : primary === 'office'
        ? t('{label}：{name}', { label: officeLabel, name: attachment.name })
        : t('下載 {name}', { name: attachment.name })
  )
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

  let thumbFailed = $state(false)

  function openPrimary() {
    if (primary === 'preview') onView(emailId, attachment)
    else if (primary === 'office') onOpenOffice(emailId, attachment, onlyofficeEnabled ? 'view' : officeMode)
    else onDownload(emailId, attachment)
  }
</script>

<div class="attachment-chip" class:office={attachment.office}>
  <button
    type="button"
    class="chip-main"
    onclick={openPrimary}
    title={primaryTitle}
    aria-label={primaryTitle}
  >
    {#if isImage && !thumbFailed}
      <img
        class="chip-thumb"
        src={attachmentUrl(emailId, attachment.id)}
        alt=""
        loading="lazy"
        decoding="async"
        onerror={() => (thumbFailed = true)}
      />
    {:else}
      <span class="file-icon {kindClass}" aria-hidden="true">
        {#if attachment.kind === 'slide'}
          <Presentation size={19} strokeWidth={1.8} />
        {:else if attachment.kind === 'sheet' || attachment.kind === 'csv'}
          <FileSpreadsheet size={19} strokeWidth={1.8} />
        {:else if attachment.kind === 'image'}
          <FileImage size={19} strokeWidth={1.8} />
        {:else if attachment.kind === 'archive'}
          <FileArchive size={19} strokeWidth={1.8} />
        {:else if attachment.kind === 'doc' || attachment.kind === 'pdf' || attachment.kind === 'text'}
          <FileText size={19} strokeWidth={1.8} />
        {:else}
          <File size={19} strokeWidth={1.8} />
        {/if}
      </span>
    {/if}
    <span class="file-info">
      <span class="file-name" title={attachment.name}>{attachment.name}</span>
      <span class="file-meta">
        {formatFileSize(attachment.size)}
        <span class="meta-dot">·</span>
        {t(attachmentKindLabel(attachment.kind))}
        {#if ext}<span class="meta-dot">·</span><span class="file-ext">{ext}</span>{/if}
        {#if attachment.office && !onlyofficeEnabled && !previewable}
          <span class="meta-dot">·</span>
          <span class="office-off" title={t('後端尚未設定 OnlyOffice Document Server，點擊開啟後會顯示設定說明')}>{t('OnlyOffice 未連線')}</span>
        {:else if primary === 'office'}
          <span class="meta-dot">·</span>
          <span class="office-hint">OnlyOffice</span>
        {/if}
      </span>
    </span>
  </button>

  <div class="chip-actions">
    {#if showOfficeButton}
      <button
        type="button"
        class="office-btn"
        onclick={() => onOpenOffice(emailId, attachment, 'view')}
        title={t('以 OnlyOffice 檢視：{name}（唯讀）', { name: attachment.name })}
        aria-label={t('以 OnlyOffice 檢視 {name}', { name: attachment.name })}
      >
        <span class="office-mark" aria-hidden="true">O</span>
      </button>
    {/if}
    <button
      type="button"
      class="icon-btn download-btn"
      onclick={() => onDownload(emailId, attachment)}
      title={t('下載附件')}
      aria-label={t('下載 {name}', { name: attachment.name })}
    >
      <Download size={15} />
    </button>
  </div>
</div>

<style>
  .attachment-chip {
    display: flex;
    align-items: stretch;
    flex: 0 1 264px;
    min-width: min(216px, 100%);
    max-width: 100%;
    border-radius: 12px;
    background: var(--card-strong);
    border: 1px solid var(--line);
    box-shadow: 0 8px 20px -18px rgba(var(--ink-rgb), 0.3);
    overflow: hidden;
    transition:
      border-color 0.16s var(--ease),
      box-shadow 0.16s var(--ease),
      transform 0.16s var(--ease);
  }

  .attachment-chip:hover {
    border-color: rgba(var(--forest-rgb), 0.3);
    box-shadow: 0 14px 26px -20px rgba(20, 45, 34, 0.42);
    transform: translateY(-1px);
  }

  .chip-main {
    display: flex;
    align-items: center;
    gap: 10px;
    flex: 1;
    min-width: 0;
    padding: 7px 4px 7px 8px;
    text-align: left;
    cursor: pointer;
  }

  .chip-thumb {
    width: 38px;
    height: 38px;
    flex: none;
    border-radius: 9px;
    object-fit: cover;
    background: rgba(var(--ink-rgb), 0.055);
  }

  .file-icon {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 38px;
    height: 38px;
    flex: none;
    border-radius: 9px;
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
    gap: 1px;
  }

  .file-name {
    font-size: 12.5px;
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
    gap: 3px;
    font-size: 11px;
    font-weight: 550;
    color: var(--muted);
    white-space: nowrap;
  }

  .file-ext {
    font-size: 9.5px;
    font-weight: 800;
    letter-spacing: 0.05em;
    color: var(--ink-3);
  }

  .meta-dot {
    opacity: 0.45;
  }

  .office-off {
    color: var(--ember-deep);
    font-weight: 650;
  }

  .office-hint {
    color: var(--ember-deep);
    font-weight: 700;
  }

  .chip-actions {
    display: flex;
    align-items: center;
    gap: 2px;
    flex: none;
    padding-right: 5px;
  }

  .office-btn {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 30px;
    height: 30px;
    border-radius: 9px;
    color: #fff6ee;
    background: linear-gradient(180deg, var(--btn-ember-top), var(--btn-ember-bottom));
    box-shadow: 0 8px 16px -10px rgba(226, 92, 42, 0.65);
    transition:
      filter 0.16s var(--ease),
      transform 0.16s var(--ease);
  }

  .office-btn:hover {
    filter: brightness(1.07);
    transform: translateY(-1px);
  }

  .office-mark {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 17px;
    height: 17px;
    border-radius: 5px;
    font-size: 10px;
    font-weight: 850;
    color: inherit;
    background: rgba(255, 255, 255, 0.17);
  }

  .download-btn {
    width: 30px;
    height: 30px;
    border-radius: 9px;
  }

  /* ---------- Compact density (Outlook-like) ---------- */
  :global(html[data-density='compact']) .attachment-chip {
    flex-basis: 232px;
    min-width: min(196px, 100%);
    border-radius: 10px;
  }
  :global(html[data-density='compact']) .chip-main {
    gap: 8px;
    padding: 5px 2px 5px 6px;
  }
  :global(html[data-density='compact']) .chip-thumb,
  :global(html[data-density='compact']) .file-icon {
    width: 32px;
    height: 32px;
    border-radius: 8px;
  }
  :global(html[data-density='compact']) .file-name {
    font-size: 12px;
  }


  @media (max-width: 560px) {
    .attachment-chip,
    :global(html[data-density='compact']) .attachment-chip {
      flex-basis: 100%;
      max-width: none;
    }
  }
</style>
