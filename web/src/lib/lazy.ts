import { trackImageLoaded } from './stats.svelte'

/**
 * Svelte action for rendered Markdown: every `img[data-src]` is only assigned a real `src`
 * once it intersects the viewport (no rootMargin preloading). Works inside scroll panes
 * because IntersectionObserver accounts for ancestor clipping.
 */
/**
 * Wide images (bank banners, illustrations) fill the reading
 * column; small ones keep natural size. Natural size is only
 * known after load, so mark them then (CSS: img.md-img-wide).
 */
function markWideImage(img: HTMLImageElement) {
  const apply = () => {
    if (img.naturalWidth >= 480) img.classList.add('md-img-wide')
  }
  if (img.complete && img.naturalWidth > 0) apply()
  else img.addEventListener('load', apply, { once: true })
}

export function lazyMedia(node: HTMLElement, enabled = true) {
  if (!enabled || typeof IntersectionObserver === 'undefined') {
    node.querySelectorAll<HTMLImageElement>('img').forEach(markWideImage)
    node.querySelectorAll<HTMLImageElement>('img[data-src]').forEach((img) => {
      const src = img.dataset.src
      if (src) {
        img.src = src
        img.removeAttribute('data-src')
        trackImageLoaded()
      }
    })
    return { destroy() {} }
  }

  const observer = new IntersectionObserver(
    (entries) => {
      for (const entry of entries) {
        if (!entry.isIntersecting) continue
        const target = entry.target
        if (!(target instanceof HTMLImageElement)) continue
        const src = target.dataset.src
        if (src) {
          target.src = src
          target.removeAttribute('data-src')
          trackImageLoaded()
        }
        observer.unobserve(target)
      }
    },
    { rootMargin: '0px', threshold: 0.01 }
  )

  const observeAll = () => {
    node.querySelectorAll<HTMLImageElement>('img').forEach(markWideImage)
    node.querySelectorAll<HTMLImageElement>('img[data-src]').forEach((img) => observer.observe(img))
  }

  observeAll()

  const mutation = new MutationObserver(() => observeAll())
  mutation.observe(node, { childList: true, subtree: true })

  return {
    update(next: boolean) {
      if (!next) {
        observer.disconnect()
        node.querySelectorAll<HTMLImageElement>('img[data-src]').forEach((img) => {
          const src = img.dataset.src
          if (src) {
            img.src = src
            img.removeAttribute('data-src')
            trackImageLoaded()
          }
        })
      }
    },
    destroy() {
      observer.disconnect()
      mutation.disconnect()
    }
  }
}
