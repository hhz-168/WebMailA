<script lang="ts">
  interface Props {
    size?: number
    decorative?: boolean
  }
  let { size = 38, decorative = false }: Props = $props()
</script>

<svg
  class="brand-mark"
  width={size}
  height={size}
  viewBox="0 0 1024 1024"
  role={decorative ? undefined : 'img'}
  aria-label={decorative ? undefined : 'WebMailA'}
  aria-hidden={decorative ? 'true' : undefined}
>
  <defs>
    <linearGradient id="wm-brand-bg" x1="0" y1="0" x2="1" y2="1">
      <stop offset="0" stop-color="#2A7460" />
      <stop offset="0.55" stop-color="#1E5B48" />
      <stop offset="1" stop-color="#123A2F" />
    </linearGradient>
    <linearGradient id="wm-brand-paper" x1="0" y1="0" x2="0" y2="1">
      <stop offset="0" stop-color="#FFFDF8" />
      <stop offset="1" stop-color="#F1E8D8" />
    </linearGradient>
  </defs>
  <rect width="1024" height="1024" rx="238" fill="url(#wm-brand-bg)" />
  <circle cx="858" cy="176" r="150" fill="#3C8B72" opacity="0.45" />
  <circle cx="128" cy="886" r="210" fill="#0C2A21" opacity="0.55" />
  <rect x="186" y="286" width="652" height="452" rx="72" fill="url(#wm-brand-paper)" />
  <path
    d="M220 344 L512 566 L804 344"
    fill="none"
    stroke="#1E5B48"
    stroke-width="40"
    stroke-linecap="round"
    stroke-linejoin="round"
  />
  <path d="M232 690 L406 512 M792 690 L618 512" fill="none" stroke="#D9CEBB" stroke-width="30" stroke-linecap="round" />
  <circle cx="728" cy="300" r="78" fill="#F26B3A" stroke="#FFFDF8" stroke-width="22" />
  <circle cx="728" cy="300" r="24" fill="#FFFDF8" />
</svg>

<style>
  .brand-mark {
    flex: none;
    border-radius: 26%;
    filter: drop-shadow(0 6px 12px rgba(15, 38, 28, 0.22));
  }
</style>
