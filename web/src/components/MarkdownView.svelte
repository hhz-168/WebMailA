<script lang="ts">
  import { ImageOff } from '@lucide/svelte'
  import { copyText, openExternal } from '@/lib/api'
  import { lazyMedia } from '@/lib/lazy'
  import { renderMarkdown } from '@/lib/markdown'
  import { highlightSearchInDom } from '@/lib/searchHighlight'
  import { t } from '@/lib/i18n.svelte'

  interface Props {
    markdown: string
    class?: string
    lazy?: boolean
    /** Block third-party images until the user loads them for this message. */
    blockRemoteImages?: boolean
    /** Identity of the message; changing it re-blocks remote images. */
    resetKey?: string
    /** Controlled opt-in from the reader (shared with HTML view so
     * both views load/block identically). Undefined = internal. */
    remoteImagesAllowed?: boolean
    onShowRemoteImages?: () => void
    /** Reader renders the unified banner itself. */
    hideRemoteBanner?: boolean
    /** Normalized search terms to highlight in the body. */
    searchTerms?: string[]
  }
  let {
    markdown,
    class: className = '',
    lazy = true,
    blockRemoteImages = false,
    resetKey = '',
    remoteImagesAllowed,
    onShowRemoteImages,
    hideRemoteBanner = false,
    searchTerms = []
  }: Props = $props()

  // Per-message opt-in: loadedFor remembers which message the user
  // approved, so switching messages blocks remote images again.
  let loadedFor = $state<string | null>(null)
  const remoteAllowed = $derived(
    remoteImagesAllowed ?? (!blockRemoteImages || loadedFor === resetKey)
  )
  function showRemoteImages() {
    if (onShowRemoteImages) onShowRemoteImages()
    else loadedFor = resetKey
  }
  const html = $derived(
    renderMarkdown(markdown, { lazyImages: lazy, blockRemoteImages: !remoteAllowed })
  )
  const blockedCount = $derived((html.match(/data-remote-src=/g) ?? []).length)

  let bodyEl: HTMLDivElement | undefined = $state()
  // Highlight after every render: {@html} replaces the DOM, so marks
  // are re-applied to the fresh text nodes. Text-node splitting only
  // — links/images/structure untouched. Clearing the search passes
  // no terms and the marks come off.
  $effect(() => {
    void html
    const terms = searchTerms
    if (!bodyEl) return
    highlightSearchInDom(bodyEl, terms)
  })

  function handleClick(event: MouseEvent) {
    const target = event.target as HTMLElement | null
    if (!target) return

    const blockedImg = target.closest<HTMLImageElement>('img[data-remote-src]')
    if (blockedImg) {
      showRemoteImages()
      return
    }

    const copyBtn = target.closest<HTMLButtonElement>('button[data-code-copy]')
    if (copyBtn) {
      const code = copyBtn.closest('pre')?.querySelector('code')?.textContent ?? ''
      void copyText(code).then((ok) => {
        const original = copyBtn.textContent
        copyBtn.textContent = ok ? t('已複製 ✓') : t('複製失敗')
        setTimeout(() => {
          copyBtn.textContent = original
        }, 1400)
      })
      return
    }

    const anchor = target.closest<HTMLAnchorElement>('a')
    if (!anchor) return
    const href = anchor.getAttribute('href') ?? ''
    if (!href) {
      event.preventDefault()
      return
    }
    if (/^(https?:|mailto:|tel:|sms:)/i.test(href)) {
      event.preventDefault()
      void openExternal(href)
    } else if (href.startsWith('#')) {
      event.preventDefault()
      const id = href.slice(1)
      const root = anchor.closest('.md-body') ?? document
      root.querySelector(`#${CSS.escape(id)}`)?.scrollIntoView({ behavior: 'smooth', block: 'start' })
    } else {
      event.preventDefault()
    }
  }
</script>

{#if blockedCount > 0 && !hideRemoteBanner}
  <div class="remote-img-banner" role="status">
    <ImageOff size={15} strokeWidth={2} />
    <span>{t('已封鎖 {n} 張遠端圖片，避免寄件人追蹤你是否開啟郵件。', { n: blockedCount })}</span>
    <button type="button" onclick={showRemoteImages}>{t('顯示圖片')}</button>
  </div>
{/if}
<div class="md-body {className}" bind:this={bodyEl} onclick={handleClick} use:lazyMedia={lazy}>
  {@html html}
</div>

<style>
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

  .remote-img-banner button:hover {
    background: var(--card);
  }

  :global(.md-body img.remote-img-blocked) {
    display: block;
    width: 100%;
    min-width: 120px;
    min-height: 72px;
    cursor: pointer;
    text-align: center;
    line-height: 72px;
    border: 1px dashed rgba(var(--ink-rgb), 0.3);
    border-radius: 8px;
    background: rgba(var(--ink-rgb), 0.05);
    color: var(--muted);
    font-size: 11px;
  }
</style>
