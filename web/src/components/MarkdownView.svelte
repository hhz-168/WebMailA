<script lang="ts">
  import { copyText, openExternal } from '@/lib/api'
  import { lazyMedia } from '@/lib/lazy'
  import { renderMarkdown } from '@/lib/markdown'

  interface Props {
    markdown: string
    class?: string
    lazy?: boolean
  }
  let { markdown, class: className = '', lazy = true }: Props = $props()

  const html = $derived(renderMarkdown(markdown, { lazyImages: lazy }))

  function handleClick(event: MouseEvent) {
    const target = event.target as HTMLElement | null
    if (!target) return

    const copyBtn = target.closest<HTMLButtonElement>('button[data-code-copy]')
    if (copyBtn) {
      const code = copyBtn.closest('pre')?.querySelector('code')?.textContent ?? ''
      void copyText(code).then((ok) => {
        const original = copyBtn.textContent
        copyBtn.textContent = ok ? '已複製 ✓' : '複製失敗'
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
    if (/^https?:/i.test(href)) {
      event.preventDefault()
      void openExternal(href)
    } else if (/^mailto:/i.test(href)) {
      event.preventDefault()
      window.location.href = href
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

<div class="md-body {className}" onclick={handleClick} use:lazyMedia={lazy}>
  {@html html}
</div>
