<script lang="ts">
  import { tick } from 'svelte'
  import {
    Bold,
    Code,
    Eye,
    Heading2,
    Italic,
    Link,
    List,
    ListOrdered,
    Pencil,
    Quote,
    RotateCw,
    Save,
    Send,
    SquarePen,
    X
  } from '@lucide/svelte'
  import RecipientField from './RecipientField.svelte'
  import MarkdownView from './MarkdownView.svelte'
  import type { ComposeMode, Contact } from '@/lib/types'
  import { MOD_KEY } from '@/lib/format'
  import { api } from '@/lib/api'
  import { pushToast } from '@/lib/toast.svelte'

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
    contacts: Contact[]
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
    contacts,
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
  let tab = $state<'edit' | 'preview'>('edit')
  let touched = $state(false)
  let sending = $state(false)
  let saving = $state(false)
  let closing = $state(false)
  let errorMessage = $state('')

  let bodyEl: HTMLTextAreaElement | undefined = $state()
  let toField: any = $state()
  let ccField: any = $state()
  let bccField: any = $state()

  const title = $derived(
    mode === 'reply'
      ? '回覆'
      : mode === 'replyAll'
        ? '全部回覆'
        : mode === 'forward'
          ? '轉寄'
          : mode === 'draft'
            ? '編輯草稿'
            : '新郵件'
  )

  const submitHint = $derived(`${MOD_KEY} ↵`)

  function markTouched() {
    touched = true
    errorMessage = ''
  }

  function applyWrap(before: string, after: string, placeholder: string) {
    if (tab !== 'edit') tab = 'edit'
    const el = bodyEl
    if (!el) {
      bodyMd = `${bodyMd}${before}${placeholder}${after}`
      markTouched()
      return
    }
    const start = el.selectionStart ?? bodyMd.length
    const end = el.selectionEnd ?? bodyMd.length
    const selected = bodyMd.slice(start, end) || placeholder
    bodyMd = `${bodyMd.slice(0, start)}${before}${selected}${after}${bodyMd.slice(end)}`
    markTouched()
    void tick().then(() => {
      el.focus()
      const s = start + before.length
      el.setSelectionRange(s, s + selected.length)
    })
  }

  function applyLinePrefix(prefix: string) {
    if (tab !== 'edit') tab = 'edit'
    const el = bodyEl
    if (!el) {
      bodyMd = `${prefix}${bodyMd}`
      markTouched()
      return
    }
    const start = el.selectionStart ?? bodyMd.length
    const end = el.selectionEnd ?? bodyMd.length
    const lineStart = bodyMd.lastIndexOf('\n', Math.max(0, start - 1)) + 1
    const nextBreak = bodyMd.indexOf('\n', end)
    const lineEnd = nextBreak === -1 ? bodyMd.length : nextBreak
    const block = bodyMd.slice(lineStart, lineEnd) || '文字'
    const prefixed = block
      .split('\n')
      .map((line) => `${prefix}${line}`)
      .join('\n')
    bodyMd = `${bodyMd.slice(0, lineStart)}${prefixed}${bodyMd.slice(lineEnd)}`
    markTouched()
    void tick().then(() => {
      el.focus()
      el.setSelectionRange(lineStart + prefixed.length, lineStart + prefixed.length)
    })
  }

  function insertLink() {
    applyWrap('[', '](https://)', '連結文字')
  }

  async function handleSend() {
    if (sending || closing) return
    errorMessage = ''
    const okTo = toField ? await toField.flush() : true
    const okCc = showCc && ccField ? await ccField.flush() : true
    const okBcc = showBcc && bccField ? await bccField.flush() : true
    if (!okTo || !okCc || !okBcc) return
    if (to.length === 0) {
      toField?.setError('請至少填寫一位收件人')
      toField?.focus?.()
      return
    }
    if (!bodyMd.trim()) {
      errorMessage = '請輸入郵件內容再傳送'
      tab = 'edit'
      bodyEl?.focus()
      return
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
        draftId: draftId ?? null
      })
      if (result.smtpConfigured && result.delivered) {
        pushToast('郵件已透過 SMTP 寄出', 'success', `「${subject.trim() || '（無主旨）'}」已送出，副本存成 Markdown 並加入已寄出`)
      } else {
        pushToast('郵件已存到「已寄出」', 'info', `「${subject.trim() || '（無主旨）'}」目前為純本機模式；可在設定頁填入 SMTP 後真正寄出`)
      }
      sending = false
      onSent(result, mode)
    } catch (err) {
      sending = false
      errorMessage = (err as Error).message || '傳送失敗，請稍後再試'
    }
  }

  async function saveDraft(options?: { silent?: boolean; closeAfter?: boolean }): Promise<boolean> {
    if (saving || sending) return false
    saving = true
    errorMessage = ''
    try {
      if (toField) await toField.flush()
      if (showCc && ccField) await ccField.flush()
      if (showBcc && bccField) await bccField.flush()
      const saved = await api.saveDraft({
        id: draftId,
        to,
        cc: showCc ? cc : [],
        bcc: showBcc ? bcc : [],
        subject: subject.trim(),
        bodyMd,
        replyToThreadId: replyToThreadId ?? null
      })
      draftId = saved.id
      touched = false
      saving = false
      if (!options?.silent) {
        pushToast('草稿已儲存', 'success', '草稿以 Markdown 存放於「草稿」資料夾')
      }
      if (options?.closeAfter) {
        closing = true
        onClosed({ draftSaved: true })
      }
      return true
    } catch (err) {
      saving = false
      errorMessage = (err as Error).message || '草稿儲存失敗'
      return false
    }
  }

  function isDirty(): boolean {
    if (touched) return true
    if (to.join() !== initialTo.join()) return true
    if (cc.join() !== initialCc.join()) return true
    if (bcc.join() !== initialBcc.join()) return true
    if (subject !== initialSubject) return true
    if (bodyMd !== initialBody) return true
    return false
  }

  async function requestClose() {
    if (sending || closing) return
    const hasContent = to.length > 0 || subject.trim().length > 0 || bodyMd.trim().length > 0
    if (draftId) {
      if (isDirty() && hasContent) {
        await saveDraft({ silent: true, closeAfter: true })
      } else {
        closing = true
        onClosed({ draftSaved: false })
      }
      return
    }
    if (isDirty() && hasContent) {
      const ok = await saveDraft({ silent: true, closeAfter: false })
      if (ok) {
        closing = true
        pushToast('已自動儲存為草稿', 'info', '下次可以從「草稿」資料夾繼續編輯')
        onClosed({ draftSaved: true })
      }
      return
    }
    closing = true
    onClosed({ draftSaved: false })
  }

  function discardDraft() {
    if (sending || closing) return
    if (confirm('確定要捨棄這封草稿嗎？已儲存的草稿不會被刪除，但這次的修改會遺失。')) {
      closing = true
      onClosed({ draftSaved: false })
    }
  }

  function handleWindowKeydown(event: KeyboardEvent) {
    const mod = event.metaKey || event.ctrlKey
    if (mod && event.key === 'Enter') {
      event.preventDefault()
      void handleSend()
    } else if (mod && event.key.toLowerCase() === 's') {
      event.preventDefault()
      if (tab === 'edit') void saveDraft()
    } else if (event.key === 'Escape') {
      event.preventDefault()
      void requestClose()
    }
  }
</script>

<svelte:window onkeydown={handleWindowKeydown} />

<div
  class="compose-scrim"
  role="presentation"
  onclick={(e) => {
    if (e.target === e.currentTarget) void requestClose()
  }}
>
  <section class="compose-panel" role="dialog" aria-modal="true" aria-label={title}>
    <header class="compose-head">
      <div class="compose-head-left">
        <span class="compose-head-icon"><SquarePen size={16} strokeWidth={2.2} /></span>
        <div class="compose-head-text">
          <h2>{title}</h2>
          <span>以 Markdown 撰寫 · 寄出時同步存入郵件庫</span>
        </div>
      </div>
      <div class="compose-head-actions">
        <button
          type="button"
          class="head-btn"
          onclick={() => void saveDraft()}
          disabled={saving || sending}
          title={`儲存草稿（${MOD_KEY} S）`}
          aria-label="儲存草稿"
        >
          {#if saving}
            <RotateCw size={15} class="spinning" />
          {:else}
            <Save size={15} />
          {/if}
        </button>
        <button type="button" class="head-btn" onclick={() => void requestClose()} disabled={sending} title="關閉（Esc）" aria-label="關閉">
          <X size={17} />
        </button>
      </div>
    </header>

    <div class="compose-fields">
      <RecipientField bind:this={toField} bind:recipients={to} {contacts} label="收件人" placeholder="輸入姓名或 Email…" onchange={markTouched} onsubmit={handleSend} autofocus={mode === 'new' || mode === 'forward' || mode === 'draft'} />
      {#if showCc}
        <RecipientField bind:this={ccField} bind:recipients={cc} {contacts} label="副本" placeholder="新增副本收件人…" onchange={markTouched} onsubmit={handleSend} />
      {/if}
      {#if showBcc}
        <RecipientField bind:this={bccField} bind:recipients={bcc} {contacts} label="密件" placeholder="新增密件副本收件人…" onchange={markTouched} onsubmit={handleSend} />
      {/if}
      <div class="cc-links">
        <button type="button" class:on={showCc} onclick={() => (showCc = !showCc)}>副本</button>
        <button type="button" class:on={showBcc} onclick={() => (showBcc = !showBcc)}>密件副本</button>
      </div>

      <div class="subject-field">
        <span class="field-label">主旨</span>
        <input
          type="text"
          bind:value={subject}
          oninput={markTouched}
          placeholder="輸入主旨…"
          aria-label="主旨"
          autocomplete="off"
          spellcheck="false"
        />
      </div>
    </div>

    <div class="editor-tabs">
      <div class="mode-tabs" role="tablist">
        <button type="button" role="tab" aria-selected={tab === 'edit'} class:active={tab === 'edit'} onclick={() => (tab = 'edit')}>
          <Pencil size={13} />
          編輯
        </button>
        <button type="button" role="tab" aria-selected={tab === 'preview'} class:active={tab === 'preview'} onclick={() => (tab = 'preview')}>
          <Eye size={13} />
          預覽
        </button>
      </div>

      {#if tab === 'edit'}
        <div class="format-bar" role="toolbar" aria-label="Markdown 格式">
          <button type="button" title="粗體（**文字**）" aria-label="粗體" onclick={() => applyWrap('**', '**', '粗體文字')}>
            <Bold size={14} />
          </button>
          <button type="button" title="斜體（*文字*）" aria-label="斜體" onclick={() => applyWrap('*', '*', '斜體文字')}>
            <Italic size={14} />
          </button>
          <button type="button" title="標題" aria-label="標題" onclick={() => applyLinePrefix('## ')}>
            <Heading2 size={15} />
          </button>
          <span class="format-sep"></span>
          <button type="button" title="項目清單" aria-label="項目清單" onclick={() => applyLinePrefix('- ')}>
            <List size={15} />
          </button>
          <button type="button" title="編號清單" aria-label="編號清單" onclick={() => applyLinePrefix('1. ')}>
            <ListOrdered size={15} />
          </button>
          <button type="button" title="引用" aria-label="引用" onclick={() => applyLinePrefix('> ')}>
            <Quote size={14} />
          </button>
          <button type="button" title="程式碼區塊" aria-label="程式碼區塊" onclick={() => applyWrap('\n```\n', '\n```\n', '程式碼')}>
            <Code size={15} />
          </button>
          <button type="button" title="連結" aria-label="插入連結" onclick={insertLink}>
            <Link size={14} />
          </button>
        </div>
      {:else}
        <span class="preview-note">寄出前先看看實際閱讀的樣子</span>
      {/if}
    </div>

    <div class="editor-body">
      {#if tab === 'edit'}
        <textarea
          bind:this={bodyEl}
          bind:value={bodyMd}
          oninput={markTouched}
          class="compose-textarea scroll-area"
          placeholder="在這裡以 Markdown 撰寫郵件內容…&#10;&#10;支援 **粗體**、清單、表格、程式碼區塊與圖片語法。"
          aria-label="郵件內容（Markdown）"
          spellcheck="false"
        ></textarea>
      {:else}
        <div class="compose-preview scroll-area">
          {#if bodyMd.trim()}
            <MarkdownView markdown={bodyMd} />
          {:else}
            <div class="preview-empty">
              <Eye size={24} strokeWidth={1.6} />
              <span>還沒有內容可以預覽</span>
            </div>
          {/if}
        </div>
      {/if}
    </div>

    {#if errorMessage}
      <div class="compose-error" role="alert">{errorMessage}</div>
    {/if}

    <footer class="compose-foot">
      <div class="foot-left">
        <button type="button" class="btn btn-ember send-btn" onclick={handleSend} disabled={sending || closing}>
          {#if sending}
            <RotateCw size={15} class="spinning" />
            傳送中…
          {:else}
            <Send size={15} />
            傳送
          {/if}
        </button>
        <button type="button" class="btn btn-soft draft-btn" onclick={() => void saveDraft()} disabled={saving || sending || closing}>
          <Save size={14} />
          儲存草稿
        </button>
        <span class="send-hint" aria-hidden="true"><span class="kbd">{submitHint}</span> 傳送</span>
      </div>
      <div class="foot-right">
        <span class="char-count">{bodyMd.length} 字</span>
        {#if draftId}
          <button type="button" class="text-btn danger" onclick={discardDraft} disabled={sending || closing}>捨棄修改</button>
        {:else}
          <button type="button" class="text-btn" onclick={() => void requestClose()} disabled={sending || closing}>關閉</button>
        {/if}
      </div>
    </footer>
  </section>
</div>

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
    border: 1px solid rgba(20, 33, 26, 0.12);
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
      radial-gradient(260px 100px at 6% 0%, rgba(72, 152, 126, 0.5), transparent 70%),
      linear-gradient(120deg, #1b3d30 0%, #12271e 100%);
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
    background: rgba(20, 33, 26, 0.055);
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
    background: rgba(20, 33, 26, 0.035);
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
    border-color: rgba(30, 91, 72, 0.34);
    box-shadow: 0 0 0 3px rgba(30, 91, 72, 0.08);
  }

  .editor-tabs {
    flex: none;
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
    padding: 6px 16px 6px;
    margin-top: 2px;
    border-top: 1px solid var(--line);
    border-bottom: 1px solid var(--line);
    background: rgba(247, 243, 236, 0.66);
  }

  .mode-tabs {
    display: inline-flex;
    align-items: center;
    gap: 2px;
    padding: 2px;
    border-radius: 9px;
    background: rgba(20, 33, 26, 0.06);
  }

  .mode-tabs button {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    height: 25px;
    padding: 0 9px;
    border-radius: 7px;
    font-size: 11.5px;
    font-weight: 650;
    color: var(--muted);
    transition:
      background-color 0.15s var(--ease),
      color 0.15s var(--ease),
      box-shadow 0.15s var(--ease);
  }

  .mode-tabs button.active {
    color: var(--forest);
    background: var(--card-strong);
    font-weight: 750;
    box-shadow: 0 2px 6px -2px rgba(20, 33, 26, 0.2);
  }

  .format-bar {
    display: flex;
    align-items: center;
    gap: 1px;
  }

  .format-bar button {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 28px;
    height: 28px;
    border-radius: 8px;
    color: var(--ink-3);
    transition:
      background-color 0.14s var(--ease),
      color 0.14s var(--ease);
  }

  .format-bar button:hover {
    background: rgba(20, 33, 26, 0.075);
    color: var(--ink);
  }

  .format-sep {
    width: 1px;
    height: 16px;
    margin: 0 4px;
    background: var(--line);
  }

  .preview-note {
    font-size: 11px;
    font-weight: 550;
    color: var(--faint);
  }

  .editor-body {
    flex: 1;
    min-height: 0;
    display: flex;
    background: var(--card-strong);
  }

  .compose-textarea {
    flex: 1;
    width: 100%;
    height: 100%;
    min-height: 150px;
    padding: 16px 18px;
    border: none;
    outline: none;
    resize: none;
    background: transparent;
    font-family: var(--font-ui);
    font-size: 14px;
    font-weight: 500;
    line-height: 1.78;
    color: var(--ink);
  }

  .compose-textarea::placeholder {
    color: var(--faint);
    line-height: 1.8;
  }

  .compose-preview {
    flex: 1;
    overflow-y: auto;
    padding: 18px 20px 24px;
  }

  .preview-empty {
    height: 100%;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 8px;
    color: var(--faint);
    font-size: 12.5px;
  }

  .compose-error {
    flex: none;
    margin: 0 16px 8px;
    padding: 8px 11px;
    border-radius: 10px;
    font-size: 12px;
    font-weight: 650;
    color: #8f2f41;
    background: rgba(180, 72, 90, 0.1);
    border: 1px solid rgba(180, 72, 90, 0.16);
  }

  .compose-foot {
    flex: none;
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
    padding: 10px 14px 11px 16px;
    border-top: 1px solid var(--line);
    background: rgba(247, 243, 236, 0.55);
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
    background: rgba(20, 33, 26, 0.06);
  }

  .text-btn.danger:hover:not(:disabled) {
    color: var(--rose);
    background: rgba(180, 72, 90, 0.09);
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
    .preview-note {
      display: none;
    }
    .format-bar {
      overflow-x: auto;
      max-width: 58vw;
    }
    .compose-foot {
      padding: 10px 12px;
    }
    .draft-btn {
      padding: 0 10px;
    }
  }
</style>
