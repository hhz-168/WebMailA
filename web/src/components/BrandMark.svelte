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
      <stop offset="0" stop-color="#FBD020" />
      <stop offset="1" stop-color="#F59E0B" />
    </linearGradient>
    <linearGradient id="wm-brand-env" x1="0" y1="0" x2="0" y2="1">
      <stop offset="0" stop-color="#2B7CD3" />
      <stop offset="1" stop-color="#1E6EB4" />
    </linearGradient>
    <clipPath id="wm-brand-round"><rect width="1024" height="1024" rx="236" /></clipPath>
  </defs>
  <g clip-path="url(#wm-brand-round)">
    <rect width="1024" height="1024" fill="url(#wm-brand-bg)" />
    <circle cx="880" cy="120" r="260" fill="#FFFFFF" opacity="0.16" />
    <ellipse cx="512" cy="610" rx="300" ry="340" fill="#FFFDF8" />
    <circle cx="389" cy="205" r="92" fill="#E12832" />
    <circle cx="512" cy="143" r="108" fill="#E12832" />
    <circle cx="635" cy="205" r="92" fill="#E12832" />
    <ellipse cx="300" cy="604" rx="54" ry="34" fill="#FFC9D4" opacity="0.85" />
    <ellipse cx="724" cy="604" rx="54" ry="34" fill="#FFC9D4" opacity="0.85" />
    <ellipse cx="369" cy="492" rx="40" ry="50" fill="#232028" />
    <ellipse cx="655" cy="492" rx="40" ry="50" fill="#232028" />
    <circle cx="357" cy="476" r="11" fill="#FFFDF8" />
    <circle cx="643" cy="476" r="11" fill="#FFFDF8" />
    <path
      d="M430 573 L594 573 L512 717 Z"
      fill="#F98C14"
      stroke="#F98C14"
      stroke-width="26"
      stroke-linejoin="round"
    />
    <ellipse cx="478" cy="748" rx="34" ry="72" fill="#E12832" />
    <ellipse cx="546" cy="748" rx="34" ry="72" fill="#E12832" />
    <rect x="297" y="799" width="430" height="246" rx="34" fill="url(#wm-brand-env)" />
    <path
      d="M315 817 L512 922 L709 817"
      fill="none"
      stroke="#FFFDF8"
      stroke-width="24"
      stroke-linecap="round"
      stroke-linejoin="round"
    />
  </g>
</svg>

<style>
  .brand-mark {
    flex: none;
    border-radius: 26%;
    filter: drop-shadow(0 6px 12px rgba(80, 52, 4, 0.22));
  }
</style>
