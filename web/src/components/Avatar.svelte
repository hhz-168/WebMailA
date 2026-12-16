<script lang="ts">
  import { avatarPalette, initials } from '@/lib/format'

  interface Props {
    name: string
    email?: string
    size?: number
    title?: string
  }
  let { name, email = '', size = 40, title = '' }: Props = $props()

  const pal = $derived(avatarPalette(email || name))
  const label = $derived(initials(name, email))
  const cjk = $derived(/[\u3400-\u9FFF\uF900-\uFAFF]/.test(name) && label.length <= 1)
</script>

<span
  class="avatar"
  style:width={`${size}px`}
  style:height={`${size}px`}
  style:font-size={`${cjk ? Math.round(size * 0.4) : Math.round(size * 0.345)}px`}
  style:background-color={pal.bg}
  style:color={pal.fg}
  style:box-shadow={`inset 0 0 0 1px ${pal.ring}`}
  title={title || (email ? `${name} <${email}>` : name)}
  aria-hidden="true"
>
  {label}
</span>

<style>
  .avatar {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    flex: none;
    border-radius: 50%;
    font-weight: 800;
    letter-spacing: -0.02em;
    line-height: 1;
    user-select: none;
  }
</style>
