<script lang="ts">
  import {
    Check,
    Copy,
    Download,
    ExternalLink,
    FileSpreadsheet,
    FileText,
    Pencil,
    Presentation,
    RotateCw,
    Server,
    X
  } from '@lucide/svelte'
  import type { AppInfo, Attachment, UploadInfo } from '@/lib/types'
  import { attachmentExt, formatFileSize, isEditableOffice } from '@/lib/format'
  import { copyText, downloadAttachment, downloadUpload, officeEditorUrl, officeUploadEditorUrl, openExternal } from '@/lib/api'
  import { pushToast } from '@/lib/toast.svelte'
  import { modalTrap } from '@/lib/modal'
  import { isImeComposing } from '@/lib/ime'
  import { t } from '@/lib/i18n.svelte'

  interface Props {
    emailId?: string | null
    uploadId?: string | null
    attachment: Attachment | UploadInfo
    mode: 'edit' | 'view'
    appInfo: AppInfo
    onClose: () => void
  }

  let { emailId = null, uploadId = null, attachment, mode, appInfo, onClose }: Props = $props()

  const enabled = $derived(appInfo.onlyofficeEnabled)
  const ext = $derived(attachmentExt(attachment.name))

  let frameKey = $state(0)
  let frameLoading = $state(true)
  let copied = $state(false)
  let editOverride = $state(false)

  const activeMode = $derived<'edit' | 'view'>(editOverride ? 'edit' : mode)
  const editorUrl = $derived(
    uploadId ? officeUploadEditorUrl(uploadId, activeMode) : officeEditorUrl(emailId ?? '', attachment.id, activeMode)
  )
  const canSwitchToEdit = $derived(enabled && activeMode === 'view' && isEditableOffice(attachment.name))

  // Reset the local mode override whenever a different attachment (or requested mode) opens.
  $effect(() => {
    void emailId
    void uploadId
    void attachment.id
    void mode
    editOverride = false
  })

  function switchToEdit() {
    if (!canSwitchToEdit) return
    editOverride = true
    frameLoading = true
    frameKey += 1
  }

  function reload() {
    frameLoading = true
    frameKey += 1
  }

  function handleKeydown(event: KeyboardEvent) {
    if (event.key === 'Escape' && !isImeComposing(event)) {
      event.preventDefault()
      event.stopPropagation()
      onClose()
    }
  }

  async function openInNewTab() {
    await openExternal(editorUrl)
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

  async function copyCommand() {
    const ok = await copyText('docker compose up -d --build')
    if (ok) {
      copied = true
      pushToast(t('已複製啟動指令'), 'success')
      setTimeout(() => (copied = false), 1600)
    }
  }
</script>

<svelte:window onkeydown={handleKeydown} />

<div
  class="office-scrim"
  role="presentation"
  onclick={(e) => {
    if (e.target === e.currentTarget) onClose()
  }}
>
  <section class="office-modal" role="dialog" aria-modal="true" aria-label={t('OnlyOffice：{name}', { name: attachment.name })} use:modalTrap={{ initialFocus: '.office-close-btn' }}>
    <header class="office-head">
      <div class="office-file">
        <span class="office-file-icon">
          {#if attachment.kind === 'slide'}
            <Presentation size={19} strokeWidth={1.9} />
          {:else if attachment.kind === 'sheet' || attachment.kind === 'csv'}
            <FileSpreadsheet size={19} strokeWidth={1.9} />
          {:else}
            <FileText size={19} strokeWidth={1.9} />
          {/if}
        </span>
        <div class="office-file-text">
          <h2>{attachment.name}</h2>
          <span>
            {ext} · {formatFileSize(attachment.size)}
            {#if enabled}
              · <strong class:editing={activeMode === 'edit'}>{activeMode === 'edit' ? t('OnlyOffice 編輯中，儲存會自動寫回附件') : t('OnlyOffice 唯讀檢視')}</strong>
            {/if}
          </span>
        </div>
      </div>
      <div class="office-head-actions">
        {#if enabled}
          {#if canSwitchToEdit}
            <button type="button" class="office-mode-btn" onclick={switchToEdit} title={t('切換為編輯模式')} aria-label={t('切換為編輯模式')}>
              <Pencil size={14} />
              <span>{t('編輯')}</span>
            </button>
          {/if}
          <button type="button" class="office-action-btn" onclick={reload} title={t('重新載入編輯器')} aria-label={t('重新載入編輯器')}>
            <RotateCw size={15} />
          </button>
          <button type="button" class="office-action-btn" onclick={() => void openInNewTab()} title={t('在瀏覽器新分頁開啟')} aria-label={t('在新分頁開啟')}>
            <ExternalLink size={15} />
          </button>
        {/if}
        <button type="button" class="office-action-btn" onclick={() => void handleDownload()} title={t('下載附件')} aria-label={t('下載附件')}>
          <Download size={15} />
        </button>
        <span class="head-sep"></span>
        <button type="button" class="office-close-btn" onclick={onClose} title={t('關閉（Esc）')} aria-label={t('關閉 OnlyOffice')}>
          <X size={18} />
        </button>
      </div>
    </header>

    {#if enabled}
      <div class="office-body">
        {#if frameLoading}
          <div class="office-loading">
            <span class="loader-ring"></span>
            <strong>{t('正在啟動 OnlyOffice 文件引擎…')}</strong>
            <span>{t('第一次開啟文件時，Document Server 需要幾秒鐘載入字型與編輯器。')}</span>
          </div>
        {/if}
        {#key frameKey}
          <iframe
            src={editorUrl}
            title={`OnlyOffice — ${attachment.name}`}
            class="office-frame"
            allow="clipboard-read; clipboard-write; fullscreen; autoplay"
            onload={() => (frameLoading = false)}
          ></iframe>
        {/key}
      </div>
      <footer class="office-foot">
        <span class="foot-live"><span class="live-dot"></span> {t('Document Server：{url}', { url: appInfo.onlyofficePublicUrl || '—' })}</span>
        <a
          class="foot-about"
          href={`${appInfo.onlyofficePublicUrl || ''}/about`}
          target="_blank"
          rel="noopener noreferrer"
          title={t('onlyoffice-lite：基於 ONLYOFFICE（Ascensio System SIA）的修改版，AGPL-3.0 授權與原始碼資訊')}
        >{t('關於／授權')}</a>
        <span class="foot-note">{t('OnlyOffice 透過簽章回呼把編輯結果存回郵件庫中的原始附件，Markdown 記錄也會同步更新。')}</span>
      </footer>
    {:else}
      <div class="office-setup">
        <div class="setup-art" aria-hidden="true">
          <span class="setup-ring"></span>
          <span class="setup-icon"><Server size={28} strokeWidth={1.7} /></span>
          <span class="setup-badge">.docx</span>
        </div>
        <h3>{t('OnlyOffice 尚未連線')}</h3>
        <p>
          {t('這個 WebMailA 後端還沒有設定 OnlyOffice Document Server，所以附件目前只能下載。')}<br />
          {t('請先啟動獨立的 {path} 專案建立共用容器與網路，再啟動 WebMailA：', { path: '../onlyoffice-lite' })}
        </p>
        <div class="setup-code">
          <code>docker compose up -d --build</code>
          <button type="button" onclick={() => void copyCommand()} title={t('複製指令')}>
            {#if copied}<Check size={14} strokeWidth={2.5} />{:else}<Copy size={14} />{/if}
            {copied ? t('已複製') : t('複製')}
          </button>
        </div>
        <div class="setup-env">
          <div><span>WEBMAIL_ONLYOFFICE_PUBLIC_URL</span><code>http://localhost:8082</code></div>
          <div><span>WEBMAIL_ONLYOFFICE_JWT_SECRET</span><code>{t('與 OnlyOffice 的 JWT_SECRET 相同')}</code></div>
          <div><span>WEBMAIL_BACKEND_URL</span><code>http://webmaila:8080</code></div>
        </div>
        <div class="setup-actions">
          <button type="button" class="btn btn-primary" onclick={() => void handleDownload()}>
            <Download size={15} />
            {t('先下載附件')}
          </button>
          <button type="button" class="btn btn-soft" onclick={onClose}>{t('關閉')}</button>
        </div>
      </div>
    {/if}
  </section>
</div>

<style>
  .office-scrim {
    position: fixed;
    inset: 0;
    z-index: 90;
    display: flex;
    align-items: center;
    justify-content: center;
    padding: 22px;
    background: rgba(8, 19, 14, 0.58);
    backdrop-filter: blur(8px);
    animation: fade-in 0.2s var(--ease);
  }

  .office-modal {
    display: flex;
    flex-direction: column;
    width: min(1320px, 96vw);
    height: min(88vh, 900px);
    border-radius: 22px;
    overflow: hidden;
    background: var(--card-strong);
    border: 1px solid rgba(255, 255, 255, 0.14);
    box-shadow: 0 50px 110px -34px rgba(0, 0, 0, 0.7);
    animation: pop-in 0.26s var(--ease-out);
  }

  .office-head {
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

  .office-file {
    display: flex;
    align-items: center;
    gap: 11px;
    min-width: 0;
  }

  .office-file-icon {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 36px;
    height: 36px;
    flex: none;
    border-radius: 11px;
    color: #ffd9c4;
    background: rgba(var(--ember-rgb), 0.2);
    box-shadow: inset 0 0 0 1px rgba(var(--ember-rgb), 0.25);
  }

  .office-file-text {
    display: flex;
    flex-direction: column;
    min-width: 0;
    line-height: 1.3;
  }

  .office-file-text h2 {
    margin: 0;
    font-size: 14.5px;
    font-weight: 750;
    letter-spacing: -0.005em;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .office-file-text span {
    font-size: 11px;
    font-weight: 550;
    color: rgba(248, 242, 231, 0.55);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .office-file-text strong {
    font-weight: 650;
    color: rgba(248, 242, 231, 0.82);
  }

  .office-file-text strong.editing {
    color: #ffbe9c;
  }

  .office-head-actions {
    display: flex;
    align-items: center;
    gap: 4px;
    flex: none;
  }

  .office-action-btn {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 34px;
    height: 34px;
    border-radius: 10px;
    color: rgba(248, 242, 231, 0.76);
    transition:
      background-color 0.15s var(--ease),
      color 0.15s var(--ease);
  }

  .office-mode-btn {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    gap: 5px;
    height: 34px;
    padding: 0 11px;
    border-radius: 10px;
    font-size: 11.5px;
    font-weight: 750;
    color: #ffd9c4;
    background: rgba(var(--ember-rgb), 0.24);
    box-shadow: inset 0 0 0 1px rgba(var(--ember-rgb), 0.32);
    transition:
      background-color 0.15s var(--ease),
      color 0.15s var(--ease);
  }

  .office-mode-btn:hover {
    background: rgba(var(--ember-rgb), 0.9);
    color: #fff;
  }

  .office-action-btn:hover {
    background: rgba(255, 255, 255, 0.13);
    color: #fff;
  }

  .head-sep {
    width: 1px;
    height: 20px;
    margin: 0 4px;
    background: rgba(255, 255, 255, 0.14);
  }

  .office-close-btn {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 34px;
    height: 34px;
    border-radius: 10px;
    color: rgba(248, 242, 231, 0.86);
    background: rgba(255, 255, 255, 0.09);
    transition:
      background-color 0.15s var(--ease),
      color 0.15s var(--ease);
  }

  .office-close-btn:hover {
    background: rgba(var(--ember-rgb), 0.86);
    color: #fff;
  }

  .office-body {
    position: relative;
    flex: 1;
    min-height: 0;
    background: #f4f5f7;
  }

  .office-frame {
    position: relative;
    z-index: 2;
    width: 100%;
    height: 100%;
    border: none;
    background: #fff;
  }

  .office-loading {
    position: absolute;
    inset: 0;
    z-index: 1;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 8px;
    padding: 24px;
    text-align: center;
    background:
      radial-gradient(420px 280px at 50% 36%, rgba(var(--forest-rgb), 0.08), transparent 70%),
      var(--surface);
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

  .office-loading strong {
    font-size: 14px;
    font-weight: 750;
    color: var(--ink);
  }

  .office-loading span:last-child {
    max-width: 360px;
    font-size: 12px;
    line-height: 1.65;
    color: var(--muted);
  }

  .office-foot {
    flex: none;
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 16px;
    height: 42px;
    padding: 0 18px;
    background: var(--surface);
    border-top: 1px solid var(--line);
    font-size: 11px;
    color: var(--muted);
  }

  .foot-live {
    display: inline-flex;
    align-items: center;
    gap: 7px;
    flex: none;
    font-weight: 650;
    color: var(--ink-3);
    font-family: var(--font-mono);
    font-size: 10.5px;
  }

  .live-dot {
    width: 7px;
    height: 7px;
    border-radius: 50%;
    background: var(--forest-bright);
    box-shadow: 0 0 0 3px rgba(var(--forest-bright-rgb), 0.14);
  }

  .foot-about {
    flex: none;
    color: var(--muted);
    text-decoration: underline;
    text-underline-offset: 2px;
    white-space: nowrap;
  }

  .foot-about:hover {
    color: var(--ink-2);
  }

  .foot-note {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-weight: 550;
  }

  /* ---------- Setup panel when OnlyOffice is disabled ---------- */
  .office-setup {
    flex: 1;
    overflow-y: auto;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    text-align: center;
    padding: 30px 36px 38px;
    background:
      radial-gradient(520px 320px at 50% 12%, rgba(var(--forest-rgb), 0.08), transparent 70%),
      var(--card-strong);
  }

  .setup-art {
    position: relative;
    width: 112px;
    height: 112px;
    display: flex;
    align-items: center;
    justify-content: center;
    margin-bottom: 12px;
  }

  .setup-ring {
    position: absolute;
    inset: 0;
    border-radius: 50%;
    border: 1.5px dashed rgba(var(--forest-rgb), 0.25);
  }

  .setup-icon {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 72px;
    height: 72px;
    border-radius: 22px;
    color: var(--forest);
    background: linear-gradient(160deg, var(--card), var(--paper));
    box-shadow:
      0 18px 34px -20px rgba(20, 40, 30, 0.45),
      inset 0 0 0 1px rgba(var(--ink-rgb), 0.07);
  }

  .setup-badge {
    position: absolute;
    right: 6px;
    top: 10px;
    display: inline-flex;
    align-items: center;
    height: 22px;
    padding: 0 7px;
    border-radius: 7px;
    font-family: var(--font-mono);
    font-size: 9.5px;
    font-weight: 800;
    color: #fff;
    background: var(--ember-solid);
    box-shadow: 0 6px 12px -6px rgba(var(--ember-rgb), 0.6);
    transform: rotate(5deg);
  }

  .office-setup h3 {
    margin: 0;
    font-family: var(--font-display);
    font-size: 24px;
    font-weight: 640;
    letter-spacing: -0.02em;
    color: var(--ink);
  }

  .office-setup p {
    max-width: 520px;
    margin: 10px 0 0;
    font-size: 13px;
    line-height: 1.8;
    color: var(--muted);
  }

  .setup-code {
    display: flex;
    align-items: center;
    gap: 12px;
    margin-top: 18px;
    padding: 8px 8px 8px 16px;
    border-radius: 13px;
    background: linear-gradient(160deg, var(--code-1), var(--code-2));
    box-shadow: 0 18px 34px -22px rgba(9, 25, 18, 0.75);
  }

  .setup-code code {
    font-family: var(--font-mono);
    font-size: 12px;
    color: #e8f0e7;
    white-space: nowrap;
  }

  .setup-code button {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    height: 29px;
    padding: 0 10px;
    border-radius: 8px;
    font-size: 11.5px;
    font-weight: 700;
    color: #fff7ea;
    background: rgba(var(--ember-rgb), 0.85);
    transition: filter 0.15s var(--ease);
  }

  .setup-code button:hover {
    filter: brightness(1.08);
  }

  .setup-env {
    display: flex;
    flex-direction: column;
    gap: 5px;
    margin-top: 14px;
    max-width: 560px;
    width: 100%;
    text-align: left;
    font-size: 11.5px;
  }

  .setup-env > div {
    display: flex;
    align-items: baseline;
    gap: 10px;
    padding: 6px 10px;
    border-radius: 8px;
    background: rgba(var(--ink-rgb), 0.035);
  }

  .setup-env span {
    flex: none;
    width: 230px;
    font-family: var(--font-mono);
    font-size: 10px;
    font-weight: 650;
    color: var(--forest);
    overflow-wrap: anywhere;
  }

  .setup-env code {
    font-family: var(--font-mono);
    font-size: 10.5px;
    color: var(--ink-3);
    overflow-wrap: anywhere;
  }

  .setup-actions {
    display: flex;
    gap: 8px;
    margin-top: 20px;
  }

  @media (max-width: 720px) {
    .office-scrim {
      padding: 0;
    }
    .office-modal {
      width: 100vw;
      height: 100dvh;
      border-radius: 0;
    }
    .office-file-text span,
    .foot-note {
      display: none;
    }
    .setup-env > div {
      flex-direction: column;
      gap: 2px;
    }
    .setup-env span {
      width: auto;
    }
  }
</style>
