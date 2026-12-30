<script lang="ts">
  import { ImageOff } from '@lucide/svelte'
  import { trackImageLoaded } from '@/lib/stats.svelte'
  import { t } from '@/lib/i18n.svelte'

  interface Props {
    src: string
    alt?: string
    /** Classes applied to the clipping wrapper. */
    class?: string
    imgClass?: string
    objectPosition?: string
    eager?: boolean
    /** Fired once the bitmap has actually decoded. */
    onready?: () => void
  }
  let { src, alt = '', class: className = '', imgClass = '', objectPosition = 'center', eager = false }: Props = $props()

  let el: HTMLDivElement | undefined = $state()
  let visible = $state(false)
  let loaded = $state(false)
  let failed = $state(false)
  let lastSrc = ''
  let lastCounted = ''

  $effect(() => {
    if (src !== lastSrc) {
      lastSrc = src
      loaded = false
      failed = false
    }
  })

  // Viewport-only loading: rootMargin stays 0px and the observer disconnects right after the
  // image enters the visible area, so off-screen rows / cards never trigger a request.
  $effect(() => {
    if (!el || visible || eager || !src) return
    if (typeof IntersectionObserver === 'undefined') {
      visible = true
      return
    }
    const target = el
    const observer = new IntersectionObserver(
      (entries) => {
        for (const entry of entries) {
          if (entry.isIntersecting) {
            visible = true
            observer.disconnect()
            break
          }
        }
      },
      { rootMargin: '0px', threshold: 0.01 }
    )
    observer.observe(target)
    return () => observer.disconnect()
  })

  const shouldLoad = $derived(eager || visible)

  function handleLoad() {
    loaded = true
    if (src && lastCounted !== src) {
      lastCounted = src
      trackImageLoaded()
    }
  }
</script>

<div class="lazy-image {className}" bind:this={el} data-loaded={loaded ? 'true' : 'false'} data-visible={shouldLoad ? 'true' : 'false'}>
  {#if shouldLoad && !failed}
    <img
      src={src}
      {alt}
      class="lazy-img {imgClass}"
      style:object-position={objectPosition}
      loading={eager ? 'eager' : 'lazy'}
      decoding="async"
      draggable="false"
      onload={handleLoad}
      onerror={() => (failed = true)}
    />
  {:else if failed}
    <div class="lazy-fallback" aria-label={t('圖片載入失敗')}>
      <ImageOff size={18} strokeWidth={1.75} />
    </div>
  {/if}
</div>

<style>
  .lazy-image {
    position: relative;
    overflow: hidden;
    background:
      radial-gradient(120% 120% at 18% 12%, rgba(var(--card-rgb), 0.55), transparent 55%),
      linear-gradient(135deg, var(--linen) 0%, var(--paper) 48%, var(--linen) 100%);
    isolation: isolate;
  }

  .lazy-image::before {
    content: '';
    position: absolute;
    inset: 0;
    background: linear-gradient(100deg, transparent 28%, rgba(255, 255, 255, 0.42) 50%, transparent 72%);
    transform: translateX(-100%);
    animation: lazy-sweep 1.6s var(--ease) infinite;
    pointer-events: none;
  }

  .lazy-image[data-visible='true']::before {
    animation: none;
    opacity: 0;
  }

  .lazy-img {
    width: 100%;
    height: 100%;
    object-fit: cover;
    opacity: 0;
    transform: scale(1.03);
    transition:
      opacity 0.45s var(--ease),
      transform 0.8s var(--ease-out);
  }

  .lazy-image[data-loaded='true'] .lazy-img {
    opacity: 1;
    transform: scale(1);
  }

  .lazy-fallback {
    position: absolute;
    inset: 0;
    display: flex;
    align-items: center;
    justify-content: center;
    color: rgba(var(--ink-rgb), 0.35);
    background: repeating-linear-gradient(
      -45deg,
      rgba(var(--ink-rgb), 0.035),
      rgba(var(--ink-rgb), 0.035) 8px,
      transparent 8px,
      transparent 16px
    );
  }

  @keyframes lazy-sweep {
    100% {
      transform: translateX(100%);
    }
  }
</style>
