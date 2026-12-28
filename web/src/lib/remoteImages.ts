/**
 * Outlook-style remote-image policy.
 *
 * Verified against Outlook.com / new Outlook behavior
 * (2026-12-28): a safety banner offers per-message "Show
 * content"; Settings > Mail > Junk email holds the Safe senders
 * and domains list plus the block-unless-safe security option;
 * newer Outlook on the web adds External content visibility
 * (Show when safe / Always block / Always allow). Outlook.com
 * personal accounts load images through Microsoft's proxy by
 * default, so its default is NOT block-all.
 *
 * WebMailA follows Ken's chosen stricter default instead:
 * block remote images, banner with 顯示圖片 (once) and
 * 一律顯示此寄件人的圖片 (safe-sender list, persisted in
 * settings), a global 阻擋/一律顯示 setting, and junk-folder
 * mail never auto-loads (safe/global do not apply there; the
 * per-message show-once still works, like Outlook's Show
 * content). The safe list affects images only — unlike
 * Outlook it never changes junk filtering or mail movement.
 */
export type RemoteImagesMode = 'block' | 'always'

export function parseRemoteImagesMode(raw: string | null | undefined): RemoteImagesMode {
  return raw === 'always' ? 'always' : 'block'
}

/** Canonical safe entry: `user@example.com` or `@example.com`. */
export function normalizeSafeImageSender(raw: string): string | null {
  const value = raw.trim().toLowerCase()
  if (!value || /[\s\x00-\x1f\x7f]/.test(value)) return null
  const domainOk = (d: string) =>
    d.length > 0 &&
    d.length <= 253 &&
    d.split('.').every(
      (label) =>
        label.length > 0 &&
        label.length <= 63 &&
        !label.startsWith('-') &&
        !label.endsWith('-') &&
        /^[a-z0-9-]+$/.test(label)
    )
  if (value.startsWith('@')) {
    const domain = value.slice(1)
    return domainOk(domain) ? `@${domain}` : null
  }
  if (value.includes('@')) {
    const parts = value.split('@')
    if (parts.length !== 2) return null
    const [local, domain] = parts
    if (!local || local.length > 64 || value.length > 254) return null
    return domainOk(domain) ? value : null
  }
  return domainOk(value) ? `@${value}` : null
}

export function isSafeImageSender(safe: string[], fromEmail: string): boolean {
  const from = fromEmail.trim().toLowerCase()
  if (!from) return false
  const domain = from.split('@').pop() ?? ''
  return safe.some((entry) => {
    const e = entry.trim().toLowerCase()
    return e.startsWith('@') ? domain === e.slice(1) : e === from
  })
}

export interface RemoteImageDecisionInput {
  mode: RemoteImagesMode
  safeSenders: string[]
  fromEmail: string
  /** Local folder id of the message ('junk' never auto-loads). */
  folder: string
  /** User clicked 顯示圖片 for this message (this session). */
  shownOnce: boolean
  /** Authentication-Results contained a fail (DKIM/SPF/DMARC):
   *  safe-sender/global auto-load must not apply — the From may be
   *  spoofed. Per-message show-once still works. */
  authFailed?: boolean
}

export type RemoteImageDecision =
  | { load: true; reason: 'shown-once' | 'safe-sender' | 'global-always' }
  | { load: false; reason: 'blocked' | 'junk' | 'auth-fail' }

export function decideRemoteImages(input: RemoteImageDecisionInput): RemoteImageDecision {
  if (input.shownOnce) return { load: true, reason: 'shown-once' }
  if (input.folder === 'junk') return { load: false, reason: 'junk' }
  if (input.authFailed) return { load: false, reason: 'auth-fail' }
  if (input.mode === 'always') return { load: true, reason: 'global-always' }
  if (isSafeImageSender(input.safeSenders, input.fromEmail)) {
    return { load: true, reason: 'safe-sender' }
  }
  return { load: false, reason: 'blocked' }
}

/** Count remote images in Markdown body (banner for MD view). */
export function countRemoteImagesInMarkdown(md: string): number {
  return (md.match(/!\[[^\]]*\]\(\s*(?:https?:)?\/\//gi) ?? []).length
}
