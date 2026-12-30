<script lang="ts">
  import { onMount } from 'svelte'
  import {
    AtSign,
    CheckCircle2,
    CircleAlert,
    Eye,
    EyeOff,
    Globe,
    Inbox,
    KeyRound,
    Languages,
    LayoutTemplate,
    Mail,
    MessagesSquare,
    Palette,
    Rows2,
    Rows3,
    RefreshCw,
    RotateCw,
    Save,
    Send,
    Server,
    Settings,
    FileText,
    Sun,
    X
  } from '@lucide/svelte'
  import type { ImapFolderInfo, ProtocolCheck, SettingsPublic, SettingsUpdate, SyncReport, SyncStatus } from '@/lib/types'
  import { api, openExternal } from '@/lib/api'
  import { pushToast } from '@/lib/toast.svelte'
  import { isImeComposing } from '@/lib/ime'
  import { modalTrap } from '@/lib/modal'
  import { folderPathsEqual } from '@/lib/folderOps'
  import { saveWarning } from '@/lib/settingsGuard'
  import { changedSettingsFields } from '@/lib/settingsDirty'
  import {
    normalizePollIntervalSeconds,
    POLL_INTERVAL_OPTIONS_SECONDS,
    pollIntervalLabelKey
  } from '@/lib/pollInterval'
  import { confirmDialog } from '@/lib/confirm.svelte'
  import { setThemeMode, themeState, THEME_CATALOG, type ThemeMode } from '@/lib/theme.svelte'
  import { readerViewState, setReaderViewPref, type ReaderView } from '@/lib/readerView.svelte'
  import { densityState, setDensityMode, type DensityMode } from '@/lib/density.svelte'
  import { displayModeState, setDisplayMode, type DisplayMode } from '@/lib/displayMode.svelte'
  import { normalizeSafeImageSender } from '@/lib/remoteImages'
  import {
    isMicrosoft365Hosts,
    M365_UNSUPPORTED_MESSAGE,
    MAIL_PRESETS,
    presetWouldOverwriteManualConfig,
    resolveActivePreset,
    usernameForPreset,
    type MailPreset
  } from '@/lib/presets'
  import {
    accountIdentityKey,
    foldFoldersIntoBaseline,
    folderPickerMessage,
    folderPickerState,
    orphanSelectedFolders,
    preserveDirtyFields
  } from '@/lib/settingsFolders'
  import { applyRemoteImageSettings } from '@/lib/remoteImages.svelte'
  import { SYNC_WAIT_TIMEOUT_MS, syncTimeoutMessage, syncWaitText } from '@/lib/syncUi'
  import { LOCALES, intlLocale, localeState, setLocaleMode, t, translateServerError, type LocaleMode } from '@/lib/i18n.svelte'

  type SettingsCategory = 'account' | 'sync' | 'appearance' | 'security' | 'data'
  const CATEGORIES = $derived<Array<{ id: SettingsCategory; label: string; hint: string }>>([
    { id: 'account', label: t('帳號'), hint: t('preset、登入、IMAP/SMTP') },
    { id: 'sync', label: t('同步'), hint: t('資料夾、封數、自動同步') },
    { id: 'appearance', label: t('外觀與閱讀'), hint: t('語言、主題、密度、顯示方式') },
    { id: 'security', label: t('遠端圖片與安全'), hint: t('圖片模式、安全清單') },
    { id: 'data', label: t('資料'), hint: t('郵件庫、匯入、備份') }
  ])
  let activeCategory = $state<SettingsCategory>('account')
  // ≤720px the nav becomes a horizontal strip (see CSS); keep the
  // tablist orientation truthful for assistive tech.
  let narrowNav = $state(false)
  let categoryNavEl: HTMLElement | null = null

  function selectCategory(id: SettingsCategory, focus = false) {
    activeCategory = id
    const item = categoryNavEl?.querySelector<HTMLElement>(`[data-category="${id}"]`)
    // Narrow windows turn the nav into a horizontal strip; keep the
    // active tab in view when arrow-keying across it.
    item?.scrollIntoView({ block: 'nearest', inline: 'nearest' })
    if (focus) item?.focus()
  }

  function handleCategoryKeydown(event: KeyboardEvent) {
    if (isImeComposing(event)) return
    const idx = CATEGORIES.findIndex((c) => c.id === activeCategory)
    let next: number | null = null
    if (event.key === 'ArrowDown' || event.key === 'ArrowRight') next = (idx + 1) % CATEGORIES.length
    else if (event.key === 'ArrowUp' || event.key === 'ArrowLeft')
      next = (idx - 1 + CATEGORIES.length) % CATEGORIES.length
    else if (event.key === 'Home') next = 0
    else if (event.key === 'End') next = CATEGORIES.length - 1
    if (next !== null) {
      event.preventDefault()
      selectCategory(CATEGORIES[next].id, true)
    }
  }

  // Only backend-persisted fields can be dirty. Appearance settings
  // (language/theme/density/display/reader) live in localStorage and
  // apply instantly, so they never light a dot or enable Save.
  function categoryDirty(id: SettingsCategory): boolean {
    return changedFields[id].length > 0
  }

  // Theme picker: every catalog theme plus 跟隨系統 (resolves to the
  // default 暖紙淺色 / 深綠夜 pair). Cards show a mini preview built
  // from the theme's swatch colours.
  const THEME_OPTIONS = $derived<
    Array<{
      mode: ThemeMode
      label: string
      hint: string
      swatch: { sidebar: string; paper: string; card: string; accent: string; ink: string }
    }>
  >([
    ...THEME_CATALOG.map((theme) => ({
      mode: theme.id as ThemeMode,
      label: t(theme.label),
      hint: t(theme.hint),
      swatch: theme.swatch
    })),
    {
      mode: 'system' as ThemeMode,
      label: t('跟隨系統'),
      hint: t('淺色用暖紙、深色用深綠夜'),
      swatch: { sidebar: '#11241c', paper: '#f6f2ea', card: '#fffefb', accent: '#1e5b48', ink: '#14211a' }
    }
  ])

  // Language labels stay bilingual on purpose: whichever language is
  // active, every option remains recognizable.
  const LANGUAGE_OPTIONS = $derived<
    Array<{ mode: LocaleMode; label: string; hint: string; icon: typeof Sun }>
  >([
    { mode: 'auto', label: '跟隨瀏覽器 (Auto)', hint: t('依瀏覽器語言自動選擇'), icon: Globe },
    ...LOCALES.map((l) => ({ mode: l.id as LocaleMode, label: l.label, hint: l.hint, icon: Languages }))
  ])

  // Radiogroup arrow-key navigation: arrows move focus and select,
  // Home/End jump to the ends (buttons stay Tab-reachable too).
  function themeGridKeydown(event: KeyboardEvent) {
    const keys = ['ArrowRight', 'ArrowDown', 'ArrowLeft', 'ArrowUp', 'Home', 'End']
    if (!keys.includes(event.key)) return
    const grid = (event.currentTarget as HTMLElement).closest('[role="radiogroup"]')
    const buttons = Array.from(grid?.querySelectorAll<HTMLButtonElement>('[role="radio"]') ?? [])
    const index = buttons.indexOf(event.currentTarget as HTMLButtonElement)
    if (index < 0 || buttons.length === 0) return
    event.preventDefault()
    const next =
      event.key === 'Home'
        ? 0
        : event.key === 'End'
          ? buttons.length - 1
          : (index + (event.key === 'ArrowRight' || event.key === 'ArrowDown' ? 1 : -1) + buttons.length) %
            buttons.length
    buttons[next].focus()
    buttons[next].click()
  }

  const DENSITY_OPTIONS = $derived<
    Array<{ mode: DensityMode; label: string; hint: string; icon: typeof Sun }>
  >([
    { mode: 'normal', label: t('一般'), hint: t('目前的寬鬆間距'), icon: Rows2 },
    { mode: 'compact', label: t('緊湊'), hint: t('比照 Outlook，間距更密'), icon: Rows3 }
  ])

  const DISPLAY_MODE_OPTIONS = $derived<
    Array<{ mode: DisplayMode; label: string; hint: string; icon: typeof Sun }>
  >([
    { mode: 'thread', label: t('會話'), hint: t('同串郵件合併成一列（預設）'), icon: MessagesSquare },
    { mode: 'single', label: t('逐封'), hint: t('每封郵件獨立一列，計數以封數計'), icon: Mail }
  ])

  const READER_VIEW_OPTIONS = $derived<
    Array<{ view: ReaderView; label: string; hint: string; icon: typeof Sun }>
  >([
    { view: 'html', label: t('原始 HTML'), hint: t('原版排版（預設）'), icon: LayoutTemplate },
    { view: 'markdown', label: 'Markdown', hint: t('純文字版面，搜尋/AI 資料層'), icon: FileText }
  ])

  interface Props {
    onClose: () => void
    onSaved: (settings: SettingsPublic) => Promise<void> | void
    onSynced: (report: SyncReport) => Promise<void> | void
    onImported?: () => void
  }

  let { onClose, onSaved, onSynced, onImported }: Props = $props()
  let importingEml = $state(false)

  async function handleImportEml(event: Event) {
    const input = event.currentTarget as HTMLInputElement
    const file = input.files?.[0]
    input.value = ''
    if (!file || importingEml) return
    importingEml = true
    try {
      const result = await api.importEml(file)
      if (result.added > 0) {
        pushToast(t('已匯入 .eml 郵件'), 'success', result.warnings.join(t('；')) || t('已存入收件匣（本機郵件，不會同步回伺服器）'))
        onImported?.()
      } else {
        pushToast(t('這封郵件已存在'), 'info', t('相同郵件已在郵件庫中，未重複匯入'))
      }
    } catch (err) {
      pushToast(t('匯入 .eml 失敗'), 'error', translateServerError(err instanceof Error ? err.message : String(err)))
    } finally {
      importingEml = false
    }
  }

  const POLL_INTERVAL_OPTIONS = $derived(
    POLL_INTERVAL_OPTIONS_SECONDS.map((value) => ({
      value,
      label: t(pollIntervalLabelKey(value))
    }))
  )

  const SECURITY_OPTIONS = $derived([
    { value: 'tls', label: t('SSL/TLS（隱式加密）') },
    { value: 'starttls', label: t('STARTTLS（連線後升級）') },
    { value: 'none', label: t('無加密（僅限內網）') }
  ])

  let loading = $state(true)
  let loadError = $state('')
  let errorMessage = $state('')
  let saving = $state(false)
  let testing = $state(false)
  let syncing = $state(false)
  let syncElapsedSec = $state(0)
  let syncTimeoutNotice = $state('')
  let showPassword = $state(false)
  let hasPassword = $state(false)
  let microsoftConnected = $state(false)
  let microsoftAccountEmail = $state('')
  let microsoftNeedsRelogin = $state(false)
  let microsoftWaiting = $state(false)
  let microsoftStarting = $state(false)
  let microsoftDisconnecting = $state(false)
  let newSafeSender = $state('')
  let safeSenderError = $state('')
  let microsoftPollTimer: ReturnType<typeof setInterval> | null = null
  let testResult = $state<{ imap: ProtocolCheck; smtp: ProtocolCheck } | null>(null)
  // Guard state for "test failed, save anyway?": the last failure is
  // remembered (and marked stale once fields change) instead of being
  // wiped on the first edit, so saving can warn about it.
  let testError = $state('')
  let testStale = $state(false)
  let testAcknowledged = $state(false)
  let syncResult = $state<SyncReport | null>(null)
  let idleStatus = $state<SyncStatus | null>(null)
  let justSaved = $state(false)
  let serverFolders = $state<ImapFolderInfo[]>([])
  let foldersLoading = $state(false)
  let foldersError = $state('')
  // Account identity the loaded folder list belongs to (state machine).
  let foldersLoadedKey = $state('')
  // Identity whose server defaults were already adopted once; a manual
  // refresh must not resurrect defaults over a deliberate uncheck-all.
  let foldersAdoptedKey = $state('')
  let vaultPath = $state('')
  let storageBytes = $state(0)
  let selectedPresetId = $state('')
  // Snapshot of the last loaded/saved form, for unsaved-changes checks.
  // `editVersion` bumps on every edit so a slow test/save response can
  // tell whether the form changed underneath it.
  let baselineJson = $state('')
  let editVersion = 0

  function formJson(): string {
    return JSON.stringify({ ...form, password: form.password ? '•' : '' })
  }
  const changedFields = $derived(
    changedSettingsFields(baselineJson, formJson(), newSafeSender)
  )
  const unsavedCount = $derived(
    Object.values(changedFields).reduce((sum, fields) => sum + fields.length, 0)
  )
  const isDirty = $derived(unsavedCount > 0)
  // Footer buttons follow the category they belong to: testing the
  // connection is an account action, syncing is a sync/account
  // action. While one is running it stays visible on every category
  // so its progress/result feedback is never hidden by a tab switch.
  const showTestButton = $derived(activeCategory === 'account' || testing)
  const showSyncButton = $derived(
    activeCategory === 'account' || activeCategory === 'sync' || syncing
  )

  const SPECIAL_LABELS = $derived<Record<string, string>>({
    sent: t('已寄出'),
    drafts: t('草稿'),
    trash: t('刪除的郵件'),
    junk: t('垃圾郵件'),
    archive: t('封存'),
    all: t('全部郵件（虛擬）'),
    flagged: t('已加星號（虛擬）')
  })

  async function loadServerFolders(options?: { adoptDefaults?: boolean }) {
    if (foldersLoading || !form.imapHost.trim()) return
    foldersLoading = true
    foldersError = ''
    const keyAtLoad = accountIdentityKey(form)
    try {
      const folders = await api.imapFolders(buildPayload())
      serverFolders = folders
      foldersLoadedKey = keyAtLoad
      // First discovery with no stored selection: adopt the server-side
      // defaults (INBOX + special-use folders) into the form. Only on
      // initial/test/OAuth loads (never a manual refresh, which would
      // resurrect defaults over a deliberate uncheck-all), only once
      // per account identity, and only if the identity did not change
      // while loading (otherwise these are another account's folders).
      if (
        options?.adoptDefaults &&
        form.imapFolders.length === 0 &&
        foldersAdoptedKey !== keyAtLoad &&
        keyAtLoad === accountIdentityKey(form) &&
        !saving &&
        !syncing &&
        !justSaved
      ) {
        foldersAdoptedKey = keyAtLoad
        form.imapFolders = folders.filter((f) => f.selected && f.selectable).map((f) => f.name)
        // Adopting server defaults on open is not a user edit; fold
        // only the folder selection into the baseline so closing does
        // not prompt about it — other unsaved edits stay dirty.
        baselineJson = foldFoldersIntoBaseline(baselineJson, form.imapFolders)
      }
    } catch (err) {
      foldersError = (err as Error).message || t('無法列出伺服器資料夾')
    } finally {
      foldersLoading = false
    }
  }

  // Case-exact folder matching (only INBOX folds case, mirroring the
  // backend folder_names_equal): Foo and foo may be distinct folders.
  function syncFolderSelected(folder: ImapFolderInfo): boolean {
    return form.imapFolders.some((f) => folderPathsEqual(f, folder.name, folder.delimiter ?? ''))
  }

  function toggleSyncFolder(folder: ImapFolderInfo) {
    if (!folder.selectable || folderState !== 'ready') return
    if (syncFolderSelected(folder)) {
      form.imapFolders = form.imapFolders.filter(
        (f) => !folderPathsEqual(f, folder.name, folder.delimiter ?? '')
      )
    } else {
      form.imapFolders = [...form.imapFolders, folder.name]
    }
    markDirty()
  }

  function removeOrphanFolder(name: string) {
    form.imapFolders = form.imapFolders.filter((f) => f !== name)
    markDirty()
  }

  function folderChecked(folder: ImapFolderInfo): boolean {
    return syncFolderSelected(folder)
  }

  function folderDepth(folder: ImapFolderInfo): number {
    if (!folder.delimiter) return 0
    return folder.displayName.split(folder.delimiter).length - 1
  }

  function folderLeafName(folder: ImapFolderInfo): string {
    if (!folder.delimiter) return folder.displayName
    const parts = folder.displayName.split(folder.delimiter)
    return parts[parts.length - 1] || folder.displayName
  }

  let form = $state<SettingsUpdate>({
    name: '',
    email: '',
    username: '',
    password: '',
    imapHost: '',
    imapPort: 993,
    imapSecurity: 'tls',
    imapFolder: 'INBOX',
    imapFolders: [],
    syncLimit: 100,
    autoSync: true,
    pollIntervalSeconds: 120,
    remoteImagesMode: 'block',
    safeImageSenders: [],
    smtpHost: '',
    smtpPort: 465,
    smtpSecurity: 'tls',
    authMode: 'password',
    microsoftClientId: ''
  })

  const busy = $derived(
    saving || testing || syncing || microsoftStarting || microsoftDisconnecting
  )
  // While waiting for the browser OAuth grant the form is locked (but
  // the dialog can still be closed after a confirm, and categories can
  // be browsed): editing/saving/testing underneath the poll would race
  // the hydrate that lands when the grant arrives.
  const formLocked = $derived(busy || microsoftWaiting)

  const imapReady = $derived(form.imapHost.trim().length > 0)
  const smtpReady = $derived(form.smtpHost.trim().length > 0)
  const activePreset = $derived(resolveActivePreset(selectedPresetId, form))
  const microsoft365Blocked = $derived(isMicrosoft365Hosts(form.imapHost, form.smtpHost))
  const footerDisabledReason = $derived.by(() => {
    if (microsoft365Blocked) return t(M365_UNSUPPORTED_MESSAGE)
    if (loading) return t('設定載入中，請稍候')
    if (microsoftWaiting) return t('等待 Microsoft 登入完成中；可先關閉設定，授權完成後重新開啟確認')
    if (busy) return t('目前有設定作業進行中，請等它完成')
    if (loadError) return t('設定載入失敗：{error}', { error: translateServerError(loadError) })
    if (!imapReady) return t('請先填寫 IMAP 伺服器')
    return ''
  })
  const credentialReadyNow = $derived(
    form.authMode === 'microsoftOAuth2'
      ? microsoftConnected && !microsoftNeedsRelogin
      : hasPassword || form.password.length > 0
  )
  const folderState = $derived(
    folderPickerState({
      configured: Boolean(form.imapHost.trim()) && credentialReadyNow,
      loading: foldersLoading,
      error: foldersError,
      loadedKey: foldersLoadedKey,
      currentKey: accountIdentityKey(form),
      hasFolders: serverFolders.length > 0
    })
  )
  const folderStateMessage = $derived(folderPickerMessage(folderState))
  const orphanFolders = $derived(
    orphanSelectedFolders(
      form.imapFolders,
      serverFolders.map((f) => f.name)
    )
  )
  // Backend contract: if account identity (email or either host)
  // changes and no new password is supplied, the stored password is
  // cleared rather than sent to the new server. Warn in those terms.
  const passwordForOtherServer = $derived.by(() => {
    if (form.authMode !== 'password') return false
    if (!hasPassword || form.password) return false
    if (!baselineJson) return false
    try {
      const base = JSON.parse(baselineJson) as {
        email?: string
        imapHost?: string
        smtpHost?: string
      }
      const norm = (v: string | undefined) => (v ?? '').trim().toLowerCase()
      return (
        norm(base.email) !== norm(form.email) ||
        norm(base.imapHost) !== norm(form.imapHost) ||
        norm(base.smtpHost) !== norm(form.smtpHost)
      )
    } catch {
      return false
    }
  })

  const testRows = $derived(
    testResult
      ? [
          { key: 'imap', label: t('IMAP 收信連線'), icon: Inbox, res: testResult.imap },
          { key: 'smtp', label: t('SMTP 寄信連線'), icon: Send, res: testResult.smtp }
        ]
      : []
  )

  onMount(() => {
    const mq = window.matchMedia('(max-width: 720px)')
    narrowNav = mq.matches
    const onMq = (e: MediaQueryListEvent) => (narrowNav = e.matches)
    mq.addEventListener('change', onMq)
    void loadSettings()
    void refreshIdleStatus()
    const timer = setInterval(() => void refreshIdleStatus(), 5000)
    return () => {
      mq.removeEventListener('change', onMq)
      clearInterval(timer)
      stopMicrosoftPolling()
    }
  })

  async function refreshIdleStatus() {
    try {
      idleStatus = await api.syncStatus()
    } catch {
      // status display is best-effort; keep the last known value
    }
  }

  const idleStatusText = $derived.by(() => {
    if (!idleStatus) return t('正在查詢即時推播狀態…')
    if (!idleStatus.enabled || idleStatus.state === 'disabled') return t('即時推播已停用')
    switch (idleStatus.state) {
      case 'idle': {
        const watched = idleStatus.folders?.filter((f) => f.mode === 'idle').length ?? 1
        const polled = idleStatus.folders?.filter((f) => f.mode === 'poll').length ?? 0
        return polled > 0
          ? t('已連線即時推播（{watched} 個資料夾，另 {polled} 個定期輪詢），新信會自動同步', { watched, polled })
          : t('已連線即時推播（{watched} 個資料夾），新信會自動同步', { watched })
      }
      case 'syncing':
        return t('正在同步收信…')
      case 'connecting':
        return t('正在連線即時推播…')
      case 'backoff':
        return t('即時推播連線失敗，稍後自動重連')
      default:
        return t('即時推播狀態：{state}', { state: idleStatus.state })
    }
  })

  const labelSyncText = $derived.by(() => {
    if (!idleStatus) return ''
    const pending =
      (idleStatus.pendingFlagOps ?? 0) > 0
        ? t('（{n} 項待同步）', { n: idleStatus.pendingFlagOps ?? 0 })
        : ''
    if (idleStatus.labelSyncSupported === false) {
      return t('伺服器不支援標籤同步，標籤僅存本機；已讀/星號仍會同步{pending}', { pending })
    }
    if (idleStatus.labelSyncSupported === true) {
      return t('標籤、已讀、星號會同步到伺服器（IMAP keyword），換電腦同步後標籤自動重建{pending}', { pending })
    }
    return t('標籤同步支援將於下次同步時確認{pending}', { pending })
  })

  const idleLastSyncText = $derived.by(() => {
    if (!idleStatus?.lastSyncAt) return ''
    const when = new Date(idleStatus.lastSyncAt)
    if (Number.isNaN(when.getTime())) return ''
    return t('上次同步 {when}{added}', {
      when: when.toLocaleString(intlLocale()),
      added: idleStatus.lastAdded > 0 ? t('（新增 {n} 封）', { n: idleStatus.lastAdded }) : ''
    })
  })

  function hydrate(s: SettingsPublic, options?: { preserveDirty?: boolean }) {
    if (s.vaultPath) vaultPath = s.vaultPath
    if (s.storageBytes) storageBytes = s.storageBytes
    hasPassword = s.hasPassword
    microsoftConnected = s.microsoftConnected ?? false
    microsoftAccountEmail = s.microsoftAccountEmail ?? ''
    microsoftNeedsRelogin = s.microsoftNeedsRelogin ?? false
    const fresh: SettingsUpdate = {
      name: s.name ?? '',
      email: s.email ?? '',
      username: s.username ?? '',
      password: '',
      imapHost: s.imapHost ?? '',
      imapPort: Number(s.imapPort) || 993,
      imapSecurity: s.imapSecurity || 'tls',
      imapFolder: s.imapFolder || 'INBOX',
      imapFolders: s.imapFolders ?? [],
      syncLimit: Number(s.syncLimit) || 100,
      autoSync: s.autoSync !== false,
      pollIntervalSeconds: normalizePollIntervalSeconds(s.pollIntervalSeconds),
      remoteImagesMode: s.remoteImagesMode === 'always' ? 'always' : 'block',
      safeImageSenders: [...(s.safeImageSenders ?? [])],
      smtpHost: s.smtpHost ?? '',
      smtpPort: Number(s.smtpPort) || 465,
      smtpSecurity: s.smtpSecurity || 'tls',
      authMode: s.authMode || 'password',
      microsoftClientId: s.microsoftClientId ?? ''
    }
    // Background refreshes (OAuth grant landing, disconnect) must not
    // silently reset unsaved edits in other categories.
    form = options?.preserveDirty
      ? preserveDirtyFields(
          baselineJson,
          form as unknown as Record<string, unknown>,
          fresh as unknown as Record<string, unknown>
        ) as unknown as SettingsUpdate
      : fresh
    baselineJson = JSON.stringify({ ...fresh, password: fresh.password ? '•' : '' })
    applyRemoteImageSettings(s)
  }

  async function loadSettings() {
    loading = true
    loadError = ''
    try {
      const settings = await api.getSettings()
      hydrate(settings)
      if (settings.imapConfigured && settings.credentialReady) {
        void loadServerFolders({ adoptDefaults: true })
      }
    } catch (err) {
      loadError = (err as Error).message || t('無法載入帳號設定')
    } finally {
      loading = false
    }
  }

  function buildPayload(): SettingsUpdate {
    return {
      name: form.name.trim(),
      email: form.email.trim(),
      username: form.username.trim(),
      password: form.password,
      imapHost: form.imapHost.trim(),
      imapPort: Number(form.imapPort) || 0,
      imapSecurity: form.imapSecurity,
      imapFolder: form.imapFolder.trim() || 'INBOX',
      imapFolders: [...form.imapFolders],
      syncLimit: Math.min(1000, Math.max(1, Number(form.syncLimit) || 100)),
      autoSync: form.autoSync,
      pollIntervalSeconds: normalizePollIntervalSeconds(form.pollIntervalSeconds),
      remoteImagesMode: form.remoteImagesMode,
      safeImageSenders: [...form.safeImageSenders],
      smtpHost: form.smtpHost.trim(),
      smtpPort: Number(form.smtpPort) || 0,
      smtpSecurity: form.smtpSecurity,
      authMode: form.authMode,
      microsoftClientId: form.microsoftClientId.trim()
    }
  }

  async function applyPreset(preset: MailPreset) {
    if (preset.unsupported) {
      // Explanation only: never mutate hosts/authMode, so an existing
      // personal Outlook OAuth setup cannot be overwritten by a click.
      selectedPresetId = preset.id
      errorMessage = ''
      return
    }
    // Switching between known presets is reversible (click the old
    // chip back; email/name/password/client ID are never touched), but
    // a hand-entered server config matches no chip and would be lost.
    if (presetWouldOverwriteManualConfig(form, preset)) {
      const ok = await confirmDialog({
        title: t('覆寫手動伺服器設定'),
        message: t(
          '目前的 IMAP/SMTP 伺服器是手動填寫的（{imapHost} / {smtpHost}），套用「{preset}」會覆寫主機、連接埠與加密方式，且無法復原。電子郵件、顯示名稱、密碼與 client ID 不會被更動。確定套用？',
          { imapHost: form.imapHost || '—', smtpHost: form.smtpHost || '—', preset: t(preset.label) }
        ),
        confirmLabel: t('套用 preset'),
        danger: true
      })
      if (!ok) return
    }
    editVersion += 1
    selectedPresetId = preset.id
    if (preset.id === 'custom') {
      form.username = usernameForPreset(preset, form.email, form.username)
    }
    if (preset.id !== 'custom') {
      form.imapHost = preset.imapHost
      form.imapPort = preset.imapPort
      form.imapSecurity = preset.imapSecurity
      form.smtpHost = preset.smtpHost
      form.smtpPort = preset.smtpPort
      form.smtpSecurity = preset.smtpSecurity
      if (preset.authMode) form.authMode = preset.authMode
      form.username = usernameForPreset(preset, form.email, form.username)
    }
    markTestStale()
    errorMessage = ''
    justSaved = false
  }

  function formatBytes(bytes: number): string {
    if (!bytes) return '—'
    const units = ['B', 'KB', 'MB', 'GB']
    let value = bytes
    let unit = 0
    while (value >= 1024 && unit < units.length - 1) {
      value /= 1024
      unit += 1
    }
    return `${value >= 100 ? Math.round(value) : value.toFixed(1)} ${units[unit]}`
  }

  /** Fields changed after a test: keep the result visible but stale. */
  function markTestStale() {
    if (testResult || testError) testStale = true
    testAcknowledged = false
  }

  function markDirty() {
    editVersion += 1
    justSaved = false
    errorMessage = ''
    markTestStale()
  }

  function addSafeSender() {
    const entry = normalizeSafeImageSender(newSafeSender)
    if (!entry) {
      safeSenderError = t('請輸入有效的寄件人地址或網域（例如 bank@example.com 或 example.com）')
      return
    }
    safeSenderError = ''
    if (!form.safeImageSenders.includes(entry)) {
      form.safeImageSenders = [...form.safeImageSenders, entry]
      markDirty()
    }
    newSafeSender = ''
  }

  function removeSafeSender(entry: string) {
    form.safeImageSenders = form.safeImageSenders.filter((e) => e !== entry)
    markDirty()
  }

  /**
   * Saving after a failed connection test needs an explicit confirm;
   * silently persisting a known-broken configuration left users with
   * a mailbox that neither receives nor sends and no explanation.
   */
  async function confirmSaveDespiteTestFailure(): Promise<boolean> {
    const warning = saveWarning({
      result: testResult,
      testError,
      stale: testStale,
      acknowledged: testAcknowledged
    })
    if (!warning) return true
    const ok = await confirmDialog({
      title: t('連線測試未通過'),
      message: t(warning),
      confirmLabel: t('仍要儲存'),
      danger: true
    })
    if (!ok) return false
    testAcknowledged = true
    return true
  }

  const isMicrosoftOAuth = $derived(form.authMode === 'microsoftOAuth2')

  function stopMicrosoftPolling() {
    if (microsoftPollTimer) {
      clearInterval(microsoftPollTimer)
      microsoftPollTimer = null
    }
    microsoftWaiting = false
  }

  /**
   * Start Microsoft sign-in: the backend saves the form, issues a
   * single-use state + PKCE pair and returns the authorize URL. The
   * browser tab Microsoft redirects back to shows the result; this
   * modal polls settings until the grant lands (or 5 minutes pass).
   */
  async function handleMicrosoftLogin() {
    if (busy || microsoftWaiting || rejectMicrosoft365()) return
    microsoftStarting = true
    errorMessage = ''
    try {
      const { authorizeUrl } = await api.microsoftOAuthStart(buildPayload())
      // The start call saved the form; refresh local state/baseline.
      hydrate(await api.getSettings())
      await openExternal(authorizeUrl)
      microsoftWaiting = true
      pushToast(
        t('已開啟 Microsoft 登入頁'),
        'info',
        t('請在瀏覽器完成登入與同意；完成後這裡會自動更新狀態（逾時 5 分鐘）')
      )
      const startedAt = Date.now()
      stopMicrosoftPolling()
      microsoftWaiting = true
      microsoftPollTimer = setInterval(() => {
        void (async () => {
          try {
            const settings = await api.getSettings()
            if (settings.microsoftConnected && !settings.microsoftNeedsRelogin) {
              stopMicrosoftPolling()
              hydrate(settings, { preserveDirty: true })
              await onSaved(settings)
              pushToast(
                t('Microsoft 登入成功'),
                'success',
                t('已連結 {email}，可以開始同步', { email: settings.microsoftAccountEmail || settings.email })
              )
              void loadServerFolders({ adoptDefaults: true })
            } else if (Date.now() - startedAt > 5 * 60 * 1000) {
              stopMicrosoftPolling()
              errorMessage = t(
                '等待 Microsoft 登入逾時。若已在瀏覽器完成登入，請關閉並重新開啟設定確認狀態；否則請重新點「使用 Microsoft 帳號登入」。'
              )
            }
          } catch {
            // polling is best-effort; keep waiting until timeout
          }
        })()
      }, 2000)
    } catch (err) {
      stopMicrosoftPolling()
      errorMessage = (err as Error).message || t('無法開始 Microsoft 登入')
    } finally {
      microsoftStarting = false
    }
  }

  async function handleMicrosoftDisconnect() {
    if (busy || microsoftWaiting) return
    const ok = await confirmDialog({
      title: t('解除 Microsoft 授權'),
      message: t(
        '將清除本機儲存的 Microsoft 授權 token，之後需重新登入才能收發信。Microsoft 個人帳號沒有撤銷端點；若要完全撤銷同意，還需到 Microsoft 帳號「隱私權 → 應用程式與服務」移除此應用程式。{dirtyNote}確定解除？',
        { dirtyNote: isDirty ? t('表單中未儲存的變更會保留，不會被清除。') : '' }
      ),
      confirmLabel: t('解除授權'),
      danger: true
    })
    if (!ok) return
    microsoftDisconnecting = true
    try {
      const { settings, message } = await api.microsoftOAuthDisconnect()
      hydrate(settings, { preserveDirty: true })
      await onSaved(settings)
      pushToast(t('已解除 Microsoft 授權'), 'success', translateServerError(message))
    } catch (err) {
      errorMessage = (err as Error).message || t('解除授權失敗')
    } finally {
      microsoftDisconnecting = false
    }
  }

  function rejectMicrosoft365(): boolean {
    if (!microsoft365Blocked) return false
    errorMessage = t(M365_UNSUPPORTED_MESSAGE)
    pushToast(t('Microsoft 365 商務帳號無法使用'), 'error', t(M365_UNSUPPORTED_MESSAGE))
    return true
  }

  async function handleTest() {
    if (busy || microsoftWaiting || rejectMicrosoft365()) return
    testing = true
    errorMessage = ''
    testResult = null
    testError = ''
    testStale = false
    testAcknowledged = false
    justSaved = false
    const version = editVersion
    try {
      const result = await api.testSettings(buildPayload())
      // The form changed while testing (inputs are disabled during the
      // test, but presets/folder toggles race the same way): a result
      // for the old payload must not pose as current.
      if (version !== editVersion) {
        testError = t('設定在測試期間已變更，請重新測試連線')
        testStale = true
        errorMessage = testError
        return
      }
      testResult = result
      if (result.imap.ok) void loadServerFolders({ adoptDefaults: true })
    } catch (err) {
      testError = (err as Error).message || t('連線測試失敗')
      errorMessage = testError
    } finally {
      testing = false
    }
  }

  async function handleSave(options?: { silent?: boolean }): Promise<SettingsPublic | null> {
    if (busy || microsoftWaiting || rejectMicrosoft365()) return null
    if (!(await confirmSaveDespiteTestFailure())) return null
    saving = true
    errorMessage = ''
    try {
      const saved = await api.saveSettings(buildPayload())
      hydrate(saved)
      testStale = false
      justSaved = true
      await onSaved(saved)
      void refreshIdleStatus()
      if (!options?.silent) {
        pushToast(t('帳號設定已儲存'), 'success', imapReady && smtpReady ? t('IMAP 與 SMTP 設定已寫入 data/settings.json') : t('已更新帳號顯示資訊'))
      }
      return saved
    } catch (err) {
      errorMessage = (err as Error).message || t('儲存設定失敗')
      return null
    } finally {
      saving = false
    }
  }

  async function handleSync() {
    if (busy || microsoftWaiting || rejectMicrosoft365()) return
    // Sync saves first, so the failed-test guard applies here too.
    if (!(await confirmSaveDespiteTestFailure())) return
    syncing = true
    syncElapsedSec = 0
    syncTimeoutNotice = ''
    errorMessage = ''
    syncResult = null
    // A manual sync walks every checked folder (plus discovery and
    // flag write-back), so it can legitimately take minutes. Show
    // elapsed seconds + the backend's per-folder state (the existing
    // 5s idleStatus poll) instead of a bare spinner, and stop
    // *waiting* after SYNC_WAIT_TIMEOUT_MS: aborting the fetch does
    // not cancel the backend sync, and clearing `syncing` re-enables
    // the close button instead of locking the dialog forever.
    const startedAt = Date.now()
    const tickTimer = setInterval(() => {
      syncElapsedSec = Math.floor((Date.now() - startedAt) / 1000)
    }, 1000)
    const controller = new AbortController()
    let timedOut = false
    let timeoutTimer: ReturnType<typeof setTimeout> | null = null
    try {
      const saved = await api.saveSettings(buildPayload())
      hydrate(saved)
      testStale = false
      justSaved = true
      await onSaved(saved)
      timeoutTimer = setTimeout(() => {
        timedOut = true
        controller.abort()
      }, SYNC_WAIT_TIMEOUT_MS)
      const report = await api.sync(controller.signal)
      syncResult = report
      await onSynced(report)
      void refreshIdleStatus()
      const addedText =
        (report.added > 0 ? t('新增 {n} 封郵件', { n: report.added }) : t('沒有新郵件')) +
        (report.backfilled ? t('，補抓舊信 {n} 封', { n: report.backfilled }) : '')
      pushToast(
        t('同步完成：{added}', { added: addedText }),
        'success',
        t('{folders} 個資料夾共 {total} 封，檢查 {fetched} 封，略過 {skipped} 封已存在郵件', {
          folders: report.folders?.length ?? 1,
          total: report.totalInMailbox,
          fetched: report.fetched,
          skipped: report.skipped
        })
      )
    } catch (err) {
      if (timedOut) {
        syncTimeoutNotice = syncTimeoutMessage(Math.round(SYNC_WAIT_TIMEOUT_MS / 1000))
        pushToast(t('同步等待逾時'), 'info', t(syncTimeoutNotice))
        void refreshIdleStatus()
      } else {
        errorMessage = (err as Error).message || t('同步郵件失敗')
        pushToast(t('同步郵件失敗'), 'error', translateServerError(errorMessage))
      }
    } finally {
      if (timeoutTimer) clearTimeout(timeoutTimer)
      clearInterval(tickTimer)
      syncing = false
    }
  }

  async function requestClose() {
    if (busy) return
    if (microsoftWaiting) {
      const ok = await confirmDialog({
        title: t('Microsoft 授權進行中'),
        message: t(
          '正在等待瀏覽器完成 Microsoft 登入。關閉設定不會取消瀏覽器那邊的授權，但這裡會停止等待；完成登入後重新開啟設定即可看到連結狀態。確定關閉？'
        ),
        confirmLabel: t('關閉設定'),
        danger: true
      })
      if (!ok) return
    }
    if (isDirty) {
      const ok = await confirmDialog({
        title: t('捨棄未儲存的變更'),
        message: t('設定有 {n} 項未儲存的變更，確定要關閉並捨棄嗎？', { n: unsavedCount }),
        confirmLabel: t('捨棄變更'),
        cancelLabel: t('繼續編輯'),
        danger: true
      })
      if (!ok) return
    }
    stopMicrosoftPolling()
    onClose()
  }

  let scrollEl: HTMLDivElement | null = null

  function handleKeydown(event: KeyboardEvent) {
    // Category tabs / confirm dialog already handled (and prevented)
    // this key: arrows/Home/End there must not also scroll the body.
    if (event.defaultPrevented) return
    if (event.key === 'Escape' && !isImeComposing(event)) {
      event.preventDefault()
      void requestClose()
      return
    }
    // Keyboard scrolling for the settings body: when focus sits on the
    // panel/a button (not an editable field), PageUp/PageDown/arrows
    // otherwise do nothing because the scroll container is a plain div.
    if (!scrollEl || isImeComposing(event)) return
    if (event.metaKey || event.ctrlKey || event.altKey) return
    const target = event.target as HTMLElement | null
    if (target && (target.tagName === 'INPUT' || target.tagName === 'TEXTAREA' || target.tagName === 'SELECT' || target.isContentEditable)) return
    const page = Math.max(120, scrollEl.clientHeight * 0.9)
    const delta =
      event.key === 'PageDown' ? page
      : event.key === 'PageUp' ? -page
      : event.key === 'ArrowDown' ? 56
      : event.key === 'ArrowUp' ? -56
      : null
    if (delta !== null) {
      event.preventDefault()
      scrollEl.scrollBy({ top: delta })
    } else if (event.key === 'Home') {
      event.preventDefault()
      scrollEl.scrollTo({ top: 0 })
    } else if (event.key === 'End') {
      event.preventDefault()
      scrollEl.scrollTo({ top: scrollEl.scrollHeight })
    }
  }
</script>

<svelte:window onkeydown={handleKeydown} />

<div
  class="settings-scrim"
  role="presentation"
  onclick={(e) => {
    if (e.target === e.currentTarget) void requestClose()
  }}
>
  <section class="settings-panel" role="dialog" aria-modal="true" aria-label={t('帳號與 IMAP/SMTP 設定')} use:modalTrap={{ initialFocus: '.settings-body input:not([disabled])' }}>
    <header class="settings-head">
      <div class="head-left">
        <span class="head-icon"><Settings size={17} strokeWidth={2.1} /></span>
        <div class="head-text">
          <h2>{t('帳號與郵件伺服器')}</h2>
          <span>{t('IMAP 收信轉 Markdown · SMTP 真正寄出 · 密碼與授權只存在本機')}</span>
        </div>
      </div>
      <button type="button" class="head-close" onclick={requestClose} disabled={busy} aria-label={t('關閉設定')}>
        <X size={18} />
      </button>
    </header>

    <!-- Scroll container must be a div: Chrome does not scroll a
         <fieldset> even with overflow-y:auto (scrollTop stays 0),
         which clipped everything below the fold. The fieldset
         inside only carries the busy-disabled semantics. -->
    <div class="settings-layout">
      <nav
        class="settings-nav"
        role="tablist"
        aria-orientation={narrowNav ? 'horizontal' : 'vertical'}
        aria-label={t('設定分類')}
        bind:this={categoryNavEl}
        onkeydown={handleCategoryKeydown}
      >
        {#each CATEGORIES as cat (cat.id)}
          <button
            type="button"
            role="tab"
            id={`settings-tab-${cat.id}`}
            aria-controls="settings-category-panel"
            data-category={cat.id}
            aria-selected={activeCategory === cat.id}
            tabindex={activeCategory === cat.id ? 0 : -1}
            class="settings-nav-item"
            class:active={activeCategory === cat.id}
            onclick={() => selectCategory(cat.id)}
          >
            <span class="nav-label">{cat.label}{#if categoryDirty(cat.id)}<span class="dirty-dot" title={t('有未儲存變更')}></span>{/if}</span>
            <span class="nav-hint">{cat.hint}</span>
          </button>
        {/each}
        {#if isDirty}
          <p class="nav-dirty-note">{t('有 {n} 項未儲存變更，儲存會一次套用所有分類。', { n: unsavedCount })}</p>
        {/if}
      </nav>
    <div
      class="settings-scroll scroll-area"
      id="settings-category-panel"
      role="tabpanel"
      aria-labelledby={`settings-tab-${activeCategory}`}
      bind:this={scrollEl}
    >
    <fieldset class="settings-body" disabled={formLocked}>
      {#if loading}
        <div class="state-box" role="status">
          <RotateCw size={20} class="spinning" />
          <span>{t('正在載入帳號設定…')}</span>
        </div>
      {:else if loadError}
        <div class="state-box error" role="alert">
          <CircleAlert size={20} />
          <div>
            <strong>{t('無法載入設定')}</strong>
            <p>{translateServerError(loadError)}</p>
            <button type="button" class="btn btn-soft" onclick={() => void loadSettings()}>
              <RefreshCw size={14} />
              {t('重試')}
            </button>
          </div>
        </div>
      {:else}
        {#if activeCategory === 'account'}
        <div class="status-strip">
          <div class="status-chip" class:ready={imapReady}>
            <span class="status-icon"><Inbox size={15} /></span>
            <div class="status-text">
              <strong>{t('IMAP 收信')}</strong>
              <span>{imapReady ? `${form.imapHost.trim()}:${form.imapPort}` : t('尚未設定伺服器')}</span>
            </div>
            <span class="badge" class:on={imapReady}>{imapReady ? t('已設定') : t('未設定')}</span>
          </div>
          <div class="status-chip" class:ready={smtpReady}>
            <span class="status-icon"><Send size={15} /></span>
            <div class="status-text">
              <strong>{t('SMTP 寄信')}</strong>
              <span>{smtpReady ? `${form.smtpHost.trim()}:${form.smtpPort}` : t('尚未設定伺服器')}</span>
            </div>
            <span class="badge" class:on={smtpReady}>{smtpReady ? t('已設定') : t('未設定')}</span>
          </div>
          {#if isMicrosoftOAuth}
            <div class="status-chip" class:ready={microsoftConnected && !microsoftNeedsRelogin}>
              <span class="status-icon"><KeyRound size={15} /></span>
              <div class="status-text">
                <strong>{t('Microsoft 授權')}</strong>
                <span>
                  {microsoftNeedsRelogin
                    ? t('授權已過期或被撤銷，請重新登入')
                    : microsoftConnected
                      ? t('已連結 {email}', { email: microsoftAccountEmail || form.email })
                      : t('尚未使用 Microsoft 帳號登入')}
                </span>
              </div>
              <span class="badge" class:on={microsoftConnected && !microsoftNeedsRelogin}>
                {microsoftNeedsRelogin ? t('需重新登入') : microsoftConnected ? t('可用') : t('未設定')}
              </span>
            </div>
          {:else}
            <div class="status-chip" class:ready={hasPassword || form.password.length > 0}>
              <span class="status-icon"><KeyRound size={15} /></span>
              <div class="status-text">
                <strong>{t('信箱密碼')}</strong>
                <span>{form.password ? t('將使用新輸入的密碼') : hasPassword ? t('已安全儲存在本機') : t('尚未設定')}</span>
              </div>
              <span class="badge" class:on={hasPassword || form.password.length > 0}>
                {hasPassword || form.password.length > 0 ? t('可用') : t('未設定')}
              </span>
            </div>
          {/if}
        </div>
        <section class="card">
          <div class="card-head">
            <span class="card-icon ember"><Server size={16} /></span>
            <div>
              <h3>{t('快速填入常用信箱')}</h3>
              <p>{t('選擇服務商會自動帶入 IMAP / SMTP 伺服器與連接埠，仍可手動修改。')}</p>
            </div>
          </div>
          <div class="preset-row">
            {#each MAIL_PRESETS as preset (preset.id)}
              <button
                type="button"
                class="preset-chip"
                class:active={activePreset?.id === preset.id}
                class:unsupported={preset.unsupported}
                aria-pressed={activePreset?.id === preset.id}
                aria-disabled={preset.unsupported || undefined}
                title={preset.unsupported ? t('無法使用：點選查看說明（不會套用或覆寫目前設定）') : undefined}
                onclick={() => void applyPreset(preset)}
              >
                {t(preset.label)}{preset.unsupported ? t('（無法使用）') : ''}
              </button>
            {/each}
          </div>
          {#if activePreset?.hint}
            <p class="preset-hint" role={activePreset.unsupported ? 'alert' : undefined}>
              <CircleAlert size={13} />{t(activePreset.hint)}
            </p>
          {/if}
          {#if microsoft365Blocked}
            <p class="preset-hint" role="alert"><CircleAlert size={13} />{t(M365_UNSUPPORTED_MESSAGE)}</p>
          {/if}
        </section>
        <section class="card">
          <div class="card-head">
            <span class="card-icon forest"><Mail size={16} /></span>
            <div>
              <h3>{t('帳號與登入')}</h3>
              <p>{t('顯示名稱與寄件地址會用在新寄出的郵件與介面右上角。')}</p>
            </div>
          </div>
          <div class="grid">
            <label class="field">
              <span class="label">{t('顯示名稱')}</span>
              <input
                type="text"
                bind:value={form.name}
                oninput={markDirty}
                placeholder={t('例如 Alex Lin')}
                autocomplete="name"
                spellcheck="false"
              />
            </label>
            <label class="field">
              <span class="label">{t('電子郵件地址')} <em>*</em></span>
              <input
                type="email"
                bind:value={form.email}
                oninput={markDirty}
                placeholder="you@example.com"
                autocomplete="email"
                spellcheck="false"
              />
            </label>
            <label class="field">
              <span class="label">{t('登入帳號（選填）')}</span>
              <input
                type="text"
                bind:value={form.username}
                oninput={markDirty}
                placeholder={t('留空則使用上面的 Email')}
                autocomplete="username"
                spellcheck="false"
              />
            </label>
            <label class="field">
              <span class="label">{t('登入方式')}</span>
              <select bind:value={form.authMode} onchange={markDirty}>
                <option value="password">{t('密碼 / 應用程式密碼')}</option>
                <option value="microsoftOAuth2">{t('Microsoft OAuth2（Hotmail / Outlook.com 個人帳號）')}</option>
              </select>
            </label>
            {#if !isMicrosoftOAuth}
            <label class="field">
              <span class="label">{t('密碼 / 應用程式密碼')}</span>
              <div class="password-wrap">
                <input
                  type={showPassword ? 'text' : 'password'}
                  bind:value={form.password}
                  oninput={markDirty}
                  placeholder={hasPassword ? t('已儲存，留空表示不變更') : t('輸入信箱密碼或授權碼')}
                  autocomplete="current-password"
                  spellcheck="false"
                />
                <button
                  type="button"
                  class="eye-btn"
                  onclick={() => (showPassword = !showPassword)}
                  aria-label={showPassword ? t('隱藏密碼') : t('顯示密碼')}
                  title={showPassword ? t('隱藏密碼') : t('顯示密碼')}
                >
                  {#if showPassword}<EyeOff size={16} />{:else}<Eye size={16} />{/if}
                </button>
              </div>
            </label>
            {/if}
          </div>
          {#if passwordForOtherServer}
            <p class="preset-hint" role="alert">
              <CircleAlert size={13} />
              {t('帳號或伺服器已變更：若密碼欄留空，儲存／測試時本機舊密碼會被清除、不會送到新伺服器。請填入此帳號／服務商的新密碼、應用程式密碼或授權碼。')}
            </p>
          {/if}
          {#if isMicrosoftOAuth}
            <div class="oauth-panel">
              <label class="field wide">
                <span class="label">{t('Microsoft 應用程式（client）ID')}</span>
                <input
                  type="text"
                  bind:value={form.microsoftClientId}
                  oninput={markDirty}
                  placeholder={t('例如 00000000-0000-0000-0000-000000000000')}
                  autocomplete="off"
                  spellcheck="false"
                />
              </label>
              {#if microsoftNeedsRelogin}
                <p class="preset-hint">
                  <CircleAlert size={13} />
                  {t('Microsoft 授權已過期或被撤銷，請重新使用 Microsoft 帳號登入。')}
                </p>
              {:else if microsoftConnected}
                <p class="card-note">
                  <CheckCircle2 size={13} />
                  {t('已連結 Microsoft 帳號 {email}；access token 過期會自動更新，不需重複登入。', { email: microsoftAccountEmail || form.email })}
                </p>
              {/if}
              <div class="oauth-actions">
                <button
                  type="button"
                  class="btn btn-primary"
                  onclick={() => void handleMicrosoftLogin()}
                  disabled={busy || microsoftWaiting || !form.microsoftClientId.trim() || !form.email.trim()}
                  title={!form.microsoftClientId.trim()
                    ? t('請先填入 Entra 應用程式（client）ID（步驟見 docs/microsoft-oauth.md）')
                    : t('開啟 Microsoft 登入頁完成授權')}
                >
                  <KeyRound size={14} />
                  {microsoftWaiting
                    ? t('等待 Microsoft 登入完成…')
                    : microsoftConnected
                      ? t('重新使用 Microsoft 帳號登入')
                      : t('使用 Microsoft 帳號登入')}
                </button>
              </div>
              <p class="card-note">
                <AtSign size={13} />
                {t('個人 Hotmail / Outlook.com 已停用密碼登入，必須用 OAuth2。首次使用需先在 Microsoft Entra 註冊應用程式並把 Application (client) ID 貼到上方（完整步驟見')}<code>docs/microsoft-oauth.md</code>{t('），且在 Outlook.com 開啟 IMAP 存取。授權 token 只存在本機')}<code>data/settings.json</code>{t('（Windows 以 DPAPI 加密，其他平台為明文、權限 600），API 不會回傳 token；備份或複製 settings.json 時請視為機密檔案。')}
              </p>
            </div>
          {:else}
            <p class="card-note">
              <AtSign size={13} />
              {t('密碼只寫入本機的 ')}<code>data/settings.json</code>{t('（Windows 以 DPAPI 加密、其他平台權限 600），API 不會回傳密碼明文；若你的信箱啟用兩步驟驗證，請改用「應用程式密碼」。個人 Hotmail / Outlook.com 不支援密碼登入，請改用上方 Microsoft OAuth2。')}
            </p>
          {/if}
        </section>
        <section class="card">
          <div class="card-head">
            <span class="card-icon forest"><Inbox size={16} /></span>
            <div>
              <h3>{t('IMAP 收信伺服器')}</h3>
              <p>{t('從伺服器下載最新郵件，解析後存成 YAML front matter + Markdown 的 ')}<code>.md</code>{t(' 檔。')}</p>
            </div>
          </div>
          <div class="grid">
            <label class="field wide">
              <span class="label">{t('IMAP 伺服器')}</span>
              <input
                type="text"
                bind:value={form.imapHost}
                oninput={markDirty}
                placeholder={t('例如 imap.gmail.com')}
                autocomplete="off"
                spellcheck="false"
              />
            </label>
            <label class="field">
              <span class="label">{t('連接埠')}</span>
              <input type="number" min="1" max="65535" bind:value={form.imapPort} oninput={markDirty} placeholder="993" />
            </label>
            <label class="field">
              <span class="label">{t('加密方式')}</span>
              <select bind:value={form.imapSecurity} onchange={markDirty}>
                {#each SECURITY_OPTIONS as opt (opt.value)}
                  <option value={opt.value}>{opt.label}</option>
                {/each}
              </select>
            </label>
          </div>
        </section>
        <section class="card">
          <div class="card-head">
            <span class="card-icon ember"><Send size={16} /></span>
            <div>
              <h3>{t('SMTP 寄信')}</h3>
              <p>{t('撰寫視窗按下傳送時會真正透過 SMTP 寄出，成功後再把副本存進「已寄出」的 Markdown 檔。')}</p>
            </div>
          </div>
          <div class="grid">
            <label class="field wide">
              <span class="label">{t('SMTP 伺服器')}</span>
              <input
                type="text"
                bind:value={form.smtpHost}
                oninput={markDirty}
                placeholder={t('例如 smtp.gmail.com')}
                autocomplete="off"
                spellcheck="false"
              />
            </label>
            <label class="field">
              <span class="label">{t('連接埠')}</span>
              <input type="number" min="1" max="65535" bind:value={form.smtpPort} oninput={markDirty} placeholder="465" />
            </label>
            <label class="field">
              <span class="label">{t('加密方式')}</span>
              <select bind:value={form.smtpSecurity} onchange={markDirty}>
                {#each SECURITY_OPTIONS as opt (opt.value)}
                  <option value={opt.value}>{opt.label}</option>
                {/each}
              </select>
            </label>
          </div>
          <p class="card-note">
            <Send size={13} />
            {t('一般建議：')}<code>SSL/TLS</code>{t(' 用 465 埠、')}<code>STARTTLS</code>{t(' 用 587 埠。若未設定 SMTP，傳送仍會把郵件存到「已寄出」資料夾（純本機模式）。')}
          </p>
        </section>
        {#if isMicrosoftOAuth && (microsoftConnected || microsoftNeedsRelogin)}
          <section class="card danger-zone">
            <div class="card-head">
              <div>
                <h3>{t('解除授權')}</h3>
                <p>{t('清除本機 Microsoft 授權 token；本機郵件不會被刪除，之後需重新登入才能收發信。')}</p>
              </div>
            </div>
            <button
              type="button"
              class="btn btn-outline danger-btn"
              onclick={() => void handleMicrosoftDisconnect()}
              disabled={busy || microsoftWaiting}
            >
              {t('解除 Microsoft 授權')}
            </button>
          </section>
        {/if}
        {:else if activeCategory === 'sync'}
        <section class="card">
          <div class="card-head">
            <span class="card-icon forest"><Inbox size={16} /></span>
            <div>
              <h3>{t('同步資料夾與封數')}</h3>
              <p>{t('調高封數後下次同步會分批補抓舊信；調低不會刪除本機已同步郵件。搜尋只涵蓋本機已同步郵件。')}</p>
            </div>
          </div>
          <div class="grid">
            <label class="field">
              <span class="label">{t('收件匣資料夾')}</span>
              <input
                type="text"
                bind:value={form.imapFolder}
                oninput={markDirty}
                placeholder="INBOX"
                autocomplete="off"
                spellcheck="false"
              />
            </label>
            <label class="field">
              <span class="label">{t('每資料夾同步最新封數')}</span>
              <input type="number" min="1" max="1000" bind:value={form.syncLimit} oninput={markDirty} placeholder="100" />
            </label>
            <label class="field toggle-field">
              <span class="label">{t('即時推播同步（IMAP IDLE）')}</span>
              <span class="toggle-row">
                <button
                  type="button"
                  class="toggle"
                  class:on={form.autoSync}
                  role="switch"
                  aria-checked={form.autoSync}
                  aria-label={t('即時推播同步')}
                  onclick={() => {
                    form.autoSync = !form.autoSync
                    markDirty()
                  }}
                >
                  <span class="toggle-knob"></span>
                </button>
                <span class="toggle-text">{form.autoSync ? t('開啟：新信到達自動同步') : t('關閉：只在手動同步時收信')}</span>
              </span>
            </label>
            <label class="field">
              <span class="label">{t('輪詢間隔')}</span>
              <select bind:value={form.pollIntervalSeconds} onchange={markDirty}>
                {#each POLL_INTERVAL_OPTIONS as opt (opt.value)}
                  <option value={opt.value}>{opt.label}</option>
                {/each}
              </select>
            </label>
          </div>
          <p class="card-note">
            <Inbox size={13} />
            {t('超過 5 個的同步資料夾、以及即時推播資料夾的定期補同步，都依此間隔檢查新信；儲存後立即套用，不需重啟。間隔越短越即時，但連線與耗電越多。')}
          </p>
          <div class="folder-picker">
            <div class="folder-picker-head">
              <span class="label">{t('同步資料夾（可複選）')}</span>
              <button
                type="button"
                class="folder-refresh"
                onclick={() => void loadServerFolders()}
                disabled={foldersLoading || folderState === 'unconfigured'}
                title={folderState === 'unconfigured'
                  ? t('先完成帳號設定並測試連線成功')
                  : t('重新向伺服器查詢資料夾清單')}
              >
                <RotateCw size={13} class={foldersLoading ? 'spinning' : ''} />
                {foldersLoading ? t('查詢中…') : t('重新整理清單')}
              </button>
            </div>
            {#if folderState !== 'ready'}
              <p class="folder-empty" class:folder-error={folderState === 'error'} role={folderState === 'error' ? 'alert' : 'status'}>
                <CircleAlert size={13} />
                {t(folderStateMessage)}
                {#if folderState === 'error' && foldersError}<br />{translateServerError(foldersError)}{/if}
                {#if form.imapFolders.length > 0}<br />{t('已保留勾選 {n} 個資料夾。', { n: form.imapFolders.length })}{/if}
              </p>
              {#if folderState === 'error' || folderState === 'stale' || folderState === 'untested' || folderState === 'empty'}
                <button
                  type="button"
                  class="btn btn-soft folder-retry"
                  onclick={() => void loadServerFolders()}
                  disabled={foldersLoading}
                >
                  <RefreshCw size={13} /> {folderState === 'error' ? t('重試載入資料夾') : t('測試並載入資料夾')}
                </button>
              {/if}
            {/if}
            {#if folderState === 'ready' && foldersError}
              <p class="folder-error" role="alert">
                <CircleAlert size={13} />
                {t('重新整理清單失敗，顯示的是上次載入的清單，勾選仍可修改：{error}', { error: translateServerError(foldersError) })}
              </p>
            {/if}
            {#if (folderState === 'ready' || folderState === 'empty') && orphanFolders.length > 0}
              <p class="folder-error" role="alert">
                <CircleAlert size={13} />
                {t('以下已勾選資料夾不在伺服器清單中（可能已刪除/改名，或是其他帳號留下的），儲存會繼續保留它們：')}
              </p>
              <ul class="safe-sender-list orphan-list">
                {#each orphanFolders as name (name)}
                  <li>
                    <span>{name}</span>
                    <button type="button" aria-label={t('移除已勾選資料夾 {name}', { name })} onclick={() => removeOrphanFolder(name)}>
                      <X size={13} /> {t('移除勾選')}
                    </button>
                  </li>
                {/each}
              </ul>
            {/if}
            {#if serverFolders.length > 0}
              <ul class="folder-list">
                {#each serverFolders as folder (folder.name)}
                  <li>
                    <label
                      class="folder-row"
                      class:disabled={!folder.selectable || folderState !== 'ready'}
                      style:padding-left="{10 + folderDepth(folder) * 16}px"
                      title={folder.selectable ? folder.displayName : t('{name}（不可選取）', { name: folder.displayName })}
                    >
                      <input
                        type="checkbox"
                        checked={folderChecked(folder)}
                        disabled={!folder.selectable || folderState !== 'ready'}
                        onchange={() => toggleSyncFolder(folder)}
                      />
                      <span class="folder-name">{folderLeafName(folder)}</span>
                      {#if folder.specialUse}
                        <span class="folder-special">{SPECIAL_LABELS[folder.specialUse] ?? folder.specialUse}</span>
                      {/if}
                      <span class="folder-count">
                        {#if folder.messages !== null}
                          {t('{n} 封', { n: folder.messages })}{#if folder.unseen}{t(' · {n} 未讀', { n: folder.unseen })}{/if}
                        {/if}
                      </span>
                    </label>
                  </li>
                {/each}
              </ul>
              <p class="folder-note">
                {t('已勾選 {n} 個資料夾；前 5 個即時推播（IDLE），其餘依輪詢間隔（{interval}）檢查。勾選父資料夾不會自動勾選子資料夾（反之亦然），每個資料夾獨立同步。封存/刪除/垃圾郵件會同步移動伺服器上的郵件。', { n: form.imapFolders.length, interval: t(pollIntervalLabelKey(form.pollIntervalSeconds)) })}
                {#if labelSyncText}<br />{labelSyncText}{/if}
              </p>
            {/if}
          </div>
          <p class="card-note idle-status" class:ready={idleStatus?.state === 'idle'}>
            <Inbox size={13} />
            <span>
              {idleStatusText}{#if idleLastSyncText} · {idleLastSyncText}{/if}
              {#if idleStatus?.lastError}<br />{t('最近錯誤：{error}', { error: translateServerError(idleStatus.lastError) })}{/if}
            </span>
          </p>
          <p class="card-note">
            <Inbox size={13} />
            {t('使用 ')}<code>BODY.PEEK[]</code>{t(' 下載，不會改動伺服器上的已讀狀態；已同步過的郵件以 Message-ID 去重，不會重複建立 Markdown 檔。')}
          </p>
        </section>
        {:else if activeCategory === 'appearance'}
        <section class="card">
          <div class="card-head">
            <span class="card-icon forest"><Palette size={16} /></span>
            <div>
              <h3>{t('外觀與閱讀')}<span class="instant-tag">{t('即時生效')}</span></h3>
              <p>{t('語言與主題立即套用並記在本機；頂欄的圖示也能快速切換主題。')}</p>
            </div>
          </div>
          <p class="card-note language-note">{t('語言 / Language（立即套用並記在本機，其他分頁同步）：')}<span class="instant-tag">{t('即時生效')}</span></p>
          <div class="theme-row language-row" role="radiogroup" aria-label="語言 / Language">
            {#each LANGUAGE_OPTIONS as option (option.mode)}
              {@const Icon = option.icon}
              <button
                type="button"
                class="theme-choice"
                class:selected={localeState.mode === option.mode}
                role="radio"
                aria-checked={localeState.mode === option.mode}
                onclick={() => setLocaleMode(option.mode)}
                onkeydown={themeGridKeydown}
              >
                <span class="theme-choice-icon"><Icon size={17} strokeWidth={2.1} /></span>
                <span class="theme-choice-text">
                  <strong>{option.label}</strong>
                  <span>{option.hint}</span>
                </span>
                {#if localeState.mode === option.mode}
                  <CheckCircle2 size={16} class="theme-choice-check" />
                {/if}
              </button>
            {/each}
          </div>
          <p class="card-note">{t('外觀主題')}<span class="instant-tag">{t('即時生效')}</span></p>
          <div class="theme-grid" role="radiogroup" aria-label={t('外觀主題')}>
            {#each THEME_OPTIONS as option (option.mode)}
              <button
                type="button"
                class="theme-card"
                class:selected={themeState.mode === option.mode}
                role="radio"
                aria-checked={themeState.mode === option.mode}
                aria-label={t('{label}：{hint}', { label: option.label, hint: option.hint })}
                onclick={() => setThemeMode(option.mode)}
                onkeydown={themeGridKeydown}
              >
                <span
                  class="theme-preview"
                  class:system={option.mode === 'system'}
                  aria-hidden="true"
                  style={`--sw-sidebar:${option.swatch.sidebar};--sw-paper:${option.swatch.paper};--sw-card:${option.swatch.card};--sw-accent:${option.swatch.accent};--sw-ink:${option.swatch.ink}`}
                >
                  <span class="theme-preview-sidebar"></span>
                  <span class="theme-preview-main">
                    <span class="theme-preview-bar"></span>
                    <span class="theme-preview-line strong"></span>
                    <span class="theme-preview-line"></span>
                    <span class="theme-preview-line short"></span>
                  </span>
                </span>
                <span class="theme-card-text">
                  <strong>{option.label}</strong>
                  <span>{option.hint}</span>
                </span>
                {#if themeState.mode === option.mode}
                  <CheckCircle2 size={16} class="theme-choice-check theme-card-check" />
                {/if}
              </button>
            {/each}
          </div>
          {#if themeState.mode === 'system'}
            <p class="card-note">{t('目前系統為{mode}模式，介面隨之顯示{theme}。', { mode: t(themeState.scheme === 'dark' ? '深色' : '淺色'), theme: t(themeState.scheme === 'dark' ? '深綠夜' : '暖紙淺色') })}</p>
          {/if}
          <p class="card-note">{t('介面密度（立即套用並記在本機，其他分頁同步）：')}<span class="instant-tag">{t('即時生效')}</span></p>
          <div class="theme-row" role="radiogroup" aria-label={t('介面密度')}>
            {#each DENSITY_OPTIONS as option (option.mode)}
              {@const Icon = option.icon}
              <button
                type="button"
                class="theme-choice"
                class:selected={densityState.mode === option.mode}
                role="radio"
                aria-checked={densityState.mode === option.mode}
                onclick={() => setDensityMode(option.mode)}
              >
                <span class="theme-choice-icon"><Icon size={17} strokeWidth={2.1} /></span>
                <span class="theme-choice-text">
                  <strong>{option.label}</strong>
                  <span>{option.hint}</span>
                </span>
                {#if densityState.mode === option.mode}
                  <CheckCircle2 size={16} class="theme-choice-check" />
                {/if}
              </button>
            {/each}
          </div>
          <p class="card-note">{t('顯示方式（立即套用並記在本機，其他分頁同步）：')}<span class="instant-tag">{t('即時生效')}</span></p>
          <div class="theme-row" role="radiogroup" aria-label={t('顯示方式')}>
            {#each DISPLAY_MODE_OPTIONS as option (option.mode)}
              {@const Icon = option.icon}
              <button
                type="button"
                class="theme-choice"
                class:selected={displayModeState.mode === option.mode}
                role="radio"
                aria-checked={displayModeState.mode === option.mode}
                onclick={() => setDisplayMode(option.mode)}
              >
                <span class="theme-choice-icon"><Icon size={17} strokeWidth={2.1} /></span>
                <span class="theme-choice-text">
                  <strong>{option.label}</strong>
                  <span>{option.hint}</span>
                </span>
                {#if displayModeState.mode === option.mode}
                  <CheckCircle2 size={16} class="theme-choice-check" />
                {/if}
              </button>
            {/each}
          </div>
          <p class="card-note">{t('郵件內文預設檢視（純文字信一律 Markdown；閱讀區也能隨時切換）：')}<span class="instant-tag">{t('即時生效')}</span></p>
          <div class="theme-row" role="radiogroup" aria-label={t('郵件內文預設檢視')}>
            {#each READER_VIEW_OPTIONS as option (option.view)}
              {@const Icon = option.icon}
              <button
                type="button"
                class="theme-choice"
                class:selected={readerViewState.view === option.view}
                role="radio"
                aria-checked={readerViewState.view === option.view}
                onclick={() => setReaderViewPref(option.view)}
              >
                <span class="theme-choice-icon"><Icon size={17} strokeWidth={2.1} /></span>
                <span class="theme-choice-text">
                  <strong>{option.label}</strong>
                  <span>{option.hint}</span>
                </span>
                {#if readerViewState.view === option.view}
                  <CheckCircle2 size={16} class="theme-choice-check" />
                {/if}
              </button>
            {/each}
          </div>
        </section>
        {:else if activeCategory === 'security'}
        <section class="card">
          <div class="card-head">
            <span class="card-icon forest"><Eye size={16} /></span>
            <div>
              <h3>{t('遠端圖片與安全')}</h3>
              <p>{t('比照 Outlook：預設阻擋遠端圖片並在信件上方提示；安全寄件人的圖片自動載入。垃圾郵件中的圖片永遠不會自動載入。此清單只影響圖片，不影響垃圾郵件判定。')}</p>
            </div>
          </div>
          <div class="theme-row" role="radiogroup" aria-label={t('遠端圖片預設')}>
            <button
              type="button"
              class="theme-choice"
              class:selected={form.remoteImagesMode === 'block'}
              role="radio"
              aria-checked={form.remoteImagesMode === 'block'}
              onclick={() => { form.remoteImagesMode = 'block'; markDirty() }}
            >
              <span class="theme-choice-text">
                <strong>{t('阻擋（建議）')}</strong>
                <span>{t('顯示提示列，可顯示一次或信任寄件人')}</span>
              </span>
              {#if form.remoteImagesMode === 'block'}
                <CheckCircle2 size={16} class="theme-choice-check" />
              {/if}
            </button>
            <button
              type="button"
              class="theme-choice"
              class:selected={form.remoteImagesMode === 'always'}
              role="radio"
              aria-checked={form.remoteImagesMode === 'always'}
              onclick={() => { form.remoteImagesMode = 'always'; markDirty() }}
            >
              <span class="theme-choice-text">
                <strong>{t('一律顯示')}</strong>
                <span>{t('所有寄件人的遠端圖片自動載入（垃圾郵件除外）')}</span>
              </span>
              {#if form.remoteImagesMode === 'always'}
                <CheckCircle2 size={16} class="theme-choice-check" />
              {/if}
            </button>
          </div>
          <p class="card-note">{t('安全寄件人清單（地址或 @網域；儲存後生效）：')}</p>
          {#if form.safeImageSenders.length === 0}
            <p class="card-note">{t('目前沒有安全寄件人。在信件提示列點「一律顯示此寄件人的圖片」即可加入。')}</p>
          {:else}
            <ul class="safe-sender-list">
              {#each form.safeImageSenders as entry (entry)}
                <li>
                  <span>{entry}</span>
                  <button type="button" aria-label={t('移除 {entry}', { entry })} onclick={() => removeSafeSender(entry)}>
                    <X size={13} /> {t('移除')}
                  </button>
                </li>
              {/each}
            </ul>
          {/if}
          <div class="safe-sender-add">
            <input
              type="text"
              bind:value={newSafeSender}
              placeholder={t('bank@example.com 或 example.com')}
              aria-label={t('新增安全寄件人')}
              onkeydown={(e) => {
                if (e.key === 'Enter' && !isImeComposing(e)) {
                  e.preventDefault()
                  addSafeSender()
                }
              }}
            />
            <button type="button" onclick={addSafeSender}>{t('加入清單')}</button>
          </div>
          {#if safeSenderError}
            <p class="card-note safe-sender-error" role="alert">{safeSenderError}</p>
          {/if}
        </section>
        {:else}
        <section class="card">
          <div class="card-head">
            <span class="card-icon forest"><FileText size={16} /></span>
            <div>
              <h3>{t('郵件庫資料')}</h3>
              <p>{t('每封郵件存成 Markdown（.md）＋原始 HTML 副本，附件放在同一資料夾。')}</p>
            </div>
          </div>
          <dl class="data-list">
            <div><dt>{t('郵件庫路徑')}</dt><dd><code>{vaultPath || 'data/vault'}</code></dd></div>
            <div><dt>{t('儲存大小')}</dt><dd>{formatBytes(storageBytes)}{t('（含郵件庫、索引與設定）')}</dd></div>
          </dl>
          <p class="card-note">
            {t('備份說明：複製整個 ')}<code>data/</code>{t(' 目錄即可備份郵件庫與設定；')}<code>settings.json</code>{t(' 含密碼／授權（Windows DPAPI 加密，換電腦或使用者無法解密），請視為機密檔案保管。還原時把備份的 ')}<code>data/</code>{t(' 放回原位置再啟動。')}
          </p>
        </section>
        <section class="card">
          <div class="card-head">
            <span class="card-icon forest"><Inbox size={16} /></span>
            <div>
              <h3>{t('匯入 .eml 檔案')}</h3>
              <p>{t('把單封 .eml 郵件匯入收件匣，成為本機郵件（不會同步回伺服器）。重複郵件會自動略過，上限 50MB。')}</p>
            </div>
          </div>
          <label class="btn btn-outline" style="cursor: pointer; align-self: flex-start">
            {importingEml ? t('匯入中…') : t('選擇 .eml 檔案')}
            <input
              type="file"
              accept=".eml,message/rfc822"
              style="display: none"
              disabled={importingEml}
              onchange={(e) => void handleImportEml(e)}
            />
          </label>
        </section>
        {/if}

      {/if}
    </fieldset>
    </div>
    </div>

    {#if errorMessage || justSaved || testRows.length > 0 || syncResult}
      <!-- Results dock: pinned above the footer, outside the scrolling
           body, so a test/save outcome is never below the fold or
           hidden behind the sticky footer. -->
      <div class="settings-dock">
      {#if errorMessage}
        <div class="alert-banner" role="alert">
          <CircleAlert size={16} />
          <span>{translateServerError(errorMessage)}</span>
        </div>
      {/if}

      {#if justSaved && !errorMessage}
        <div class="saved-banner" role="status">
          <CheckCircle2 size={16} />
          <span>{t('設定已儲存。可以按「測試連線」確認伺服器，或直接「立即同步收信」。')}</span>
        </div>
      {/if}
      {#if testRows.length > 0}
        <section class="result-card" class:stale={testStale} aria-live="polite">
          <h3>{t('連線測試結果')}{#if testStale}<span class="stale-tag">{t('設定已變更，結果已失效，請重新測試')}</span>{/if}</h3>
          <div class="result-list">
            {#each testRows as row (row.key)}
              {@const Icon = row.icon}
              <div class="result-row" class:ok={row.res.ok} class:skipped={row.res.skipped}>
                <span class="result-icon"><Icon size={15} /></span>
                <div class="result-text">
                  <strong>{row.label}</strong>
                  <span>{translateServerError(row.res.message)}</span>
                </div>
                {#if row.res.ok}
                  <CheckCircle2 size={18} class="result-mark ok" />
                {:else if row.res.skipped}
                  <span class="skip-tag">{t('略過')}</span>
                {:else}
                  <CircleAlert size={18} class="result-mark bad" />
                {/if}
              </div>
            {/each}
          </div>
        </section>
      {/if}

      {#if syncResult}
        <section class="result-card sync-result" aria-live="polite">
          <h3>{t('同步結果 · {n} 個資料夾', { n: syncResult.folders?.length ?? 1 })}</h3>
          {#if syncResult.folders?.length}
            <ul class="sync-folder-rows">
              {#each syncResult.folders as fr (fr.folder)}
                <li>
                  <strong>{fr.folder}</strong>
                  <span>{t('共 {total} 封 · 新增 {added} · 更新 {updated} · 略過 {skipped}{reconciled}', { total: fr.totalInMailbox, added: fr.added, updated: fr.updated, skipped: fr.skipped, reconciled: fr.reconciled ? t(' · 校正 {n}', { n: fr.reconciled }) : '' })}</span>
                </li>
              {/each}
            </ul>
          {/if}
          <div class="sync-stats">
            <div><span>{t('信箱總數')}</span><strong>{syncResult.totalInMailbox}</strong></div>
            <div><span>{t('下載解析')}</span><strong>{syncResult.fetched}</strong></div>
            <div class="accent"><span>{t('新增郵件')}</span><strong>+{syncResult.added}</strong></div>
            <div><span>{t('更新狀態')}</span><strong>{syncResult.updated}</strong></div>
            <div><span>{t('已存在略過')}</span><strong>{syncResult.skipped}</strong></div>
          </div>
          {#if syncResult.notices?.length}
            <ul class="sync-notices">
              {#each syncResult.notices.slice(0, 5) as msg, i (i)}
                <li>{translateServerError(msg)}</li>
              {/each}
            </ul>
          {/if}
          {#if syncResult.errors.length > 0}
            <ul class="sync-errors">
              {#each syncResult.errors.slice(0, 5) as msg, i (i)}
                <li>{translateServerError(msg)}</li>
              {/each}
            </ul>
          {/if}
        </section>
      {/if}
      </div>
    {/if}

    <footer class="settings-foot">
      {#if syncing}
        <p class="sync-wait" role="status" aria-live="polite">{t(syncWaitText(syncElapsedSec, idleStatus))}</p>
      {:else if syncTimeoutNotice}
        <p class="sync-wait" role="status">{t(syncTimeoutNotice)}</p>
      {/if}
      {#if footerDisabledReason}
        <p id="settings-foot-reason" class="sr-only" role="status">{footerDisabledReason}</p>
      {/if}
      {#if !isDirty}
        <p id="settings-save-reason" class="sr-only" role="status">{t('沒有未儲存變更；即時生效的設定不需儲存')}</p>
      {/if}
      <div class="foot-left">
        {#if showSyncButton}
        <button
          type="button"
          class="btn btn-ember"
          onclick={() => void handleSync()}
          disabled={loading || busy || microsoftWaiting || !imapReady || microsoft365Blocked}
          title={footerDisabledReason || t('儲存設定並立即從 IMAP 收信')}
          aria-describedby={footerDisabledReason ? 'settings-foot-reason' : undefined}
        >
          {#if syncing}
            <RotateCw size={15} class="spinning" />
            {t('正在同步收信…（已等待 {n} 秒）', { n: syncElapsedSec })}
          {:else}
            <RefreshCw size={15} />
            {t('立即同步收信')}
          {/if}
        </button>
        {/if}
        {#if showTestButton}
        <button
          type="button"
          class="btn btn-outline"
          onclick={() => void handleTest()}
          disabled={loading || busy || microsoftWaiting || microsoft365Blocked}
          title={footerDisabledReason || t('測試 IMAP 與 SMTP 連線')}
          aria-describedby={footerDisabledReason ? 'settings-foot-reason' : undefined}
        >
          {#if testing}
            <RotateCw size={15} class="spinning" />
            {t('測試中…')}
          {:else}
            <Server size={15} />
            {t('測試連線')}
          {/if}
        </button>
        {/if}
        {#if activeCategory === 'appearance' || activeCategory === 'data'}
          <p class="foot-instant-note">{t('此分類的變更即時生效，不需儲存')}</p>
        {/if}
      </div>
      <div class="foot-right">
        <button type="button" class="btn btn-soft" onclick={requestClose} disabled={busy}>{t('關閉')}</button>
        <button
          type="button"
          class="btn btn-primary"
          onclick={() => void handleSave()}
          disabled={loading || busy || microsoftWaiting || Boolean(loadError) || microsoft365Blocked || !isDirty}
          title={!isDirty ? t('沒有未儲存變更；即時生效的設定不需儲存') : footerDisabledReason || t('儲存帳號設定')}
          aria-describedby={!isDirty ? 'settings-save-reason' : footerDisabledReason ? 'settings-foot-reason' : undefined}
        >
          {#if saving}
            <RotateCw size={15} class="spinning" />
            {t('儲存中…')}
          {:else}
            <Save size={15} />
            {isDirty ? t('儲存設定（{n} 項未存）', { n: unsavedCount }) : t('儲存設定')}
          {/if}
        </button>
      </div>
    </footer>
  </section>
</div>

<style>
  .settings-scrim {
    position: fixed;
    inset: 0;
    z-index: 85;
    display: flex;
    align-items: center;
    justify-content: center;
    padding: 22px;
    background: rgba(11, 24, 18, 0.42);
    backdrop-filter: blur(5px);
    animation: fade-in 0.18s var(--ease);
  }

  .settings-panel {
    width: min(980px, calc(100vw - 28px));
    height: min(860px, calc(100dvh - 40px));
    max-height: calc(100dvh - 40px);
    display: flex;
    flex-direction: column;
    overflow: hidden;
    border-radius: 24px;
    background: var(--surface);
    border: 1px solid rgba(var(--ink-rgb), 0.12);
    box-shadow:
      0 52px 110px -34px rgba(7, 21, 15, 0.66),
      0 0 0 1px rgba(255, 255, 255, 0.42) inset;
    animation: settings-in 0.28s var(--ease-out);
  }

  @keyframes settings-in {
    from {
      opacity: 0;
      transform: translateY(18px) scale(0.98);
    }
    to {
      opacity: 1;
      transform: translateY(0) scale(1);
    }
  }

  .settings-head {
    flex: none;
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    padding: 16px 16px 16px 20px;
    color: #f8f2e7;
    background:
      radial-gradient(300px 120px at 8% 0%, rgba(var(--band-glow-rgb), 0.52), transparent 72%),
      radial-gradient(260px 130px at 96% 110%, rgba(var(--ember-rgb), 0.28), transparent 70%),
      linear-gradient(120deg, var(--band-1) 0%, var(--band-2) 100%);
  }

  .head-left {
    display: flex;
    align-items: center;
    gap: 12px;
    min-width: 0;
  }

  .head-icon {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 36px;
    height: 36px;
    flex: none;
    border-radius: 12px;
    color: #fff7ec;
    background: rgba(255, 255, 255, 0.12);
    box-shadow: inset 0 0 0 1px rgba(255, 255, 255, 0.12);
  }

  .head-text {
    display: flex;
    flex-direction: column;
    gap: 3px;
    min-width: 0;
  }

  .head-text h2 {
    margin: 0;
    font-family: var(--font-display);
    font-size: 20px;
    font-weight: 620;
    letter-spacing: -0.015em;
    line-height: 1.1;
  }

  .head-text span {
    font-size: 11.5px;
    font-weight: 550;
    line-height: 1.35;
    color: rgba(248, 242, 231, 0.62);
  }

  .head-close {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 34px;
    height: 34px;
    flex: none;
    border-radius: 11px;
    color: rgba(248, 242, 231, 0.78);
    transition:
      background-color 0.15s var(--ease),
      color 0.15s var(--ease);
  }

  .head-close:hover:not(:disabled) {
    background: rgba(255, 255, 255, 0.14);
    color: #fff;
  }

  .settings-scroll {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    overscroll-behavior: contain;
    scroll-padding-top: 16px;
    scroll-padding-bottom: 24px;
  }

  .settings-body {
    /* fieldset reset: it only exists to disable inputs while busy, so a
       save/test response can never hydrate over in-flight edits. */
    border: 0;
    margin: 0;
    min-width: 0;
    padding: 16px 18px 24px;
    display: flex;
    flex-direction: column;
    gap: 13px;
  }

  .state-box {
    display: flex;
    align-items: center;
    justify-content: center;
    gap: 10px;
    min-height: 200px;
    color: var(--muted);
    font-size: 13.5px;
    font-weight: 600;
  }

  .state-box.error {
    flex-direction: column;
    text-align: center;
    color: var(--rose);
  }

  .state-box p {
    margin: 4px 0 12px;
    color: var(--ink-3);
    font-size: 12.5px;
  }

  .status-strip {
    display: grid;
    grid-template-columns: repeat(3, minmax(0, 1fr));
    gap: 10px;
  }

  .status-chip {
    display: flex;
    align-items: center;
    gap: 9px;
    padding: 10px 11px;
    border-radius: 14px;
    background: var(--card);
    border: 1px solid var(--line);
    box-shadow: var(--shadow-xs);
    min-width: 0;
  }

  .status-chip.ready {
    border-color: rgba(var(--forest-rgb), 0.22);
    background: linear-gradient(180deg, var(--input-bg) 0%, var(--forest-mist) 100%);
  }

  .status-icon {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 30px;
    height: 30px;
    flex: none;
    border-radius: 10px;
    color: var(--muted);
    background: rgba(var(--ink-rgb), 0.055);
  }

  .status-chip.ready .status-icon {
    color: var(--forest);
    background: var(--forest-soft);
  }

  .status-text {
    display: flex;
    flex-direction: column;
    gap: 1px;
    min-width: 0;
    flex: 1;
  }

  .status-text strong {
    font-size: 12px;
    font-weight: 750;
    color: var(--ink);
  }

  .status-text span {
    font-size: 10.5px;
    font-weight: 550;
    line-height: 1.35;
    color: var(--muted);
    overflow-wrap: anywhere;
  }

  .badge {
    flex: none;
    padding: 3px 7px;
    line-height: 1.3;
    text-align: center;
    border-radius: 999px;
    font-size: 10px;
    font-weight: 750;
    color: var(--muted);
    background: rgba(var(--ink-rgb), 0.07);
  }

  .badge.on {
    color: var(--forest);
    background: var(--forest-soft);
  }

  .alert-banner,
  .saved-banner {
    display: flex;
    align-items: flex-start;
    gap: 8px;
    padding: 10px 13px;
    border-radius: 13px;
    font-size: 12.5px;
    font-weight: 600;
    line-height: 1.5;
  }

  .alert-banner {
    color: var(--danger);
    background: rgba(var(--rose-rgb), 0.1);
    border: 1px solid rgba(var(--rose-rgb), 0.18);
  }

  .saved-banner {
    color: var(--forest);
    background: var(--forest-soft);
    border: 1px solid rgba(var(--forest-rgb), 0.16);
  }

  .alert-banner :global(svg),
  .saved-banner :global(svg) {
    flex: none;
    margin-top: 1px;
  }

  .card {
    padding: 15px 16px 14px;
    border-radius: 18px;
    background: var(--card);
    border: 1px solid var(--line);
    box-shadow: var(--shadow-xs);
  }

  .card-head {
    display: flex;
    align-items: flex-start;
    gap: 10px;
    margin-bottom: 12px;
  }

  .card-icon {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 32px;
    height: 32px;
    flex: none;
    border-radius: 11px;
  }

  .card-icon.forest {
    color: var(--forest);
    background: var(--forest-soft);
  }

  .card-icon.ember {
    color: var(--ember-deep);
    background: var(--ember-soft);
  }

  .card-head h3 {
    margin: 0;
    font-size: 14px;
    font-weight: 760;
    color: var(--ink);
    letter-spacing: -0.005em;
  }

  .card-head p {
    margin: 3px 0 0;
    font-size: 11.5px;
    line-height: 1.5;
    color: var(--muted);
  }

  .grid {
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr));
    gap: 11px 12px;
  }

  .field {
    display: flex;
    flex-direction: column;
    gap: 5px;
    min-width: 0;
  }

  .field.wide {
    grid-column: 1 / -1;
  }

  .label {
    overflow-wrap: break-word;
    font-size: 11.5px;
    font-weight: 700;
    color: var(--ink-2);
    letter-spacing: 0.005em;
  }

  .label em {
    font-style: normal;
    color: var(--ember-deep);
  }

  .field input,
  .field select {
    width: 100%;
    height: 39px;
    padding: 0 11px;
    border-radius: 11px;
    border: 1px solid var(--line);
    background: rgba(var(--ink-rgb), 0.032);
    font-size: 13px;
    font-weight: 550;
    color: var(--ink);
    outline: none;
    transition:
      border-color 0.16s var(--ease),
      background-color 0.16s var(--ease),
      box-shadow 0.16s var(--ease);
  }

  .field select {
    appearance: none;
    background-image: url("data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' width='12' height='12' viewBox='0 0 24 24' fill='none' stroke='%236f7c73' stroke-width='2.4' stroke-linecap='round' stroke-linejoin='round'%3E%3Cpolyline points='6 9 12 15 18 9'/%3E%3C/svg%3E");
    background-repeat: no-repeat;
    background-position: right 11px center;
    padding-right: 30px;
    cursor: pointer;
  }

  .field input::placeholder {
    color: var(--faint);
    font-weight: 500;
  }

  .field input:focus,
  .field select:focus {
    background-color: var(--card-strong);
    border-color: rgba(var(--forest-rgb), 0.38);
    box-shadow: 0 0 0 3px rgba(var(--forest-rgb), 0.09);
  }

  .password-wrap {
    position: relative;
    display: flex;
    align-items: center;
  }

  .password-wrap input {
    padding-right: 40px;
  }

  .eye-btn {
    position: absolute;
    right: 5px;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 29px;
    height: 29px;
    border-radius: 8px;
    color: var(--muted);
    transition:
      background-color 0.15s var(--ease),
      color 0.15s var(--ease);
  }

  .eye-btn:hover {
    color: var(--ink);
    background: rgba(var(--ink-rgb), 0.07);
  }

  .folder-picker {
    margin-top: 14px;
    padding-top: 12px;
    border-top: 1px solid rgba(var(--ink-rgb), 0.08);
  }

  .folder-picker-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
  }

  .folder-refresh {
    display: inline-flex;
    align-items: center;
    line-height: 1.3;
    text-align: center;
    gap: 5px;
    padding: 5px 10px;
    border: 1px solid rgba(var(--ink-rgb), 0.14);
    border-radius: 999px;
    background: transparent;
    color: var(--ink-2);
    font-size: 11.5px;
    cursor: pointer;
  }

  .folder-refresh:disabled {
    opacity: 0.5;
    cursor: default;
  }

  .folder-list {
    list-style: none;
    margin: 9px 0 0;
    padding: 0;
    max-height: min(38vh, 340px);
    overflow-y: auto;
    border: 1px solid rgba(var(--ink-rgb), 0.09);
    border-radius: 10px;
  }

  .folder-row {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 7px 10px;
    font-size: 12.5px;
    color: var(--ink);
    cursor: pointer;
  }

  .folder-row:hover {
    background: rgba(var(--ink-rgb), 0.04);
  }

  .folder-row.disabled {
    opacity: 0.45;
    cursor: default;
  }

  .folder-name {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .folder-special {
    flex: none;
    padding: 1px 7px;
    line-height: 1.3;
    text-align: center;
    border-radius: 999px;
    background: rgba(var(--forest-rgb), 0.1);
    color: var(--forest);
    font-size: 10.5px;
  }

  .folder-count {
    margin-left: auto;
    flex: none;
    font-size: 11px;
    color: var(--muted);
  }

  .folder-empty,
  .folder-note {
    margin: 8px 0 0;
    font-size: 11px;
    line-height: 1.6;
    color: var(--muted);
  }

  .folder-error {
    display: flex;
    align-items: center;
    gap: 6px;
    margin: 8px 0 0;
    font-size: 11.5px;
    color: var(--danger);
  }

  .sync-folder-rows {
    list-style: none;
    margin: 8px 0 0;
    padding: 0;
    font-size: 12px;
    color: var(--ink-2);
  }

  .sync-folder-rows li {
    display: flex;
    gap: 10px;
    padding: 3px 0;
  }

  .card-note {
    display: flex;
    align-items: flex-start;
    gap: 6px;
    margin: 11px 0 0;
    font-size: 11px;
    line-height: 1.6;
    color: var(--muted);
  }

  .card-note :global(svg) {
    flex: none;
    margin-top: 2px;
    color: var(--forest);
    opacity: 0.8;
  }

  .card-note code {
    padding: 1px 5px;
    border-radius: 5px;
    font-family: var(--font-mono);
    font-size: 10.5px;
    color: var(--ink-2);
    background: rgba(var(--ink-rgb), 0.06);
  }

  .preset-row {
    display: flex;
    flex-wrap: wrap;
    gap: 7px;
  }

  .preset-chip {
    min-height: 31px;
    padding: 5px 13px;
    line-height: 1.3;
    text-align: center;
    border-radius: 999px;
    font-size: 12px;
    font-weight: 700;
    color: var(--ink-2);
    background: rgba(var(--ink-rgb), 0.055);
    border: 1px solid transparent;
    transition:
      background-color 0.15s var(--ease),
      color 0.15s var(--ease),
      border-color 0.15s var(--ease);
  }

  .preset-chip:hover {
    background: rgba(var(--ink-rgb), 0.09);
    color: var(--ink);
  }

  .preset-chip.active {
    color: var(--forest);
    background: var(--forest-soft);
    border-color: rgba(var(--forest-rgb), 0.24);
  }

  .preset-chip.unsupported {
    opacity: 0.72;
    text-decoration: line-through;
    text-decoration-thickness: 1px;
  }

  .sr-only {
    position: absolute;
    width: 1px;
    height: 1px;
    overflow: hidden;
    clip: rect(0 0 0 0);
    white-space: nowrap;
  }

  .preset-hint {
    display: flex;
    align-items: flex-start;
    gap: 6px;
    margin: 10px 0 0;
    padding: 8px 10px;
    border-radius: 10px;
    font-size: 11.5px;
    line-height: 1.55;
    color: var(--warn-text);
    background: rgba(var(--gold-rgb), 0.12);
  }

  .preset-hint :global(svg) {
    flex: none;
    margin-top: 1px;
  }

  .result-card {
    padding: 13px 15px;
    border-radius: 16px;
    background: var(--card);
    border: 1px solid var(--line);
    box-shadow: var(--shadow-xs);
  }

  .result-card h3 {
    margin: 0 0 9px;
    font-size: 12.5px;
    font-weight: 760;
    color: var(--ink-2);
  }

  .result-list {
    display: flex;
    flex-direction: column;
    gap: 7px;
  }

  .result-row {
    display: flex;
    align-items: center;
    gap: 9px;
    padding: 9px 10px;
    border-radius: 12px;
    background: rgba(var(--rose-rgb), 0.07);
    border: 1px solid rgba(var(--rose-rgb), 0.14);
  }

  .result-row.ok {
    background: var(--forest-soft);
    border-color: rgba(var(--forest-rgb), 0.16);
  }

  .result-row.skipped {
    background: rgba(var(--ink-rgb), 0.045);
    border-color: var(--line);
  }

  .result-icon {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 28px;
    height: 28px;
    flex: none;
    border-radius: 9px;
    color: var(--rose);
    background: rgba(var(--card-rgb), 0.6);
  }

  .result-row.ok .result-icon {
    color: var(--forest);
  }

  .result-row.skipped .result-icon {
    color: var(--muted);
  }

  .result-text {
    display: flex;
    flex-direction: column;
    gap: 1px;
    min-width: 0;
    flex: 1;
  }

  .result-text strong {
    font-size: 12px;
    font-weight: 750;
    color: var(--ink);
  }

  .result-text span {
    font-size: 11.5px;
    line-height: 1.45;
    color: var(--ink-3);
    word-break: break-word;
  }

  .result-mark {
    flex: none;
  }

  .result-mark.ok {
    color: var(--forest);
  }

  .result-mark.bad {
    color: var(--rose);
  }

  .skip-tag {
    flex: none;
    padding: 3px 8px;
    border-radius: 999px;
    font-size: 10.5px;
    font-weight: 700;
    color: var(--muted);
    background: rgba(var(--ink-rgb), 0.07);
  }

  .sync-stats {
    display: grid;
    grid-template-columns: repeat(5, minmax(0, 1fr));
    gap: 8px;
  }

  .sync-stats > div {
    display: flex;
    flex-direction: column;
    gap: 2px;
    padding: 9px 10px;
    border-radius: 11px;
    background: rgba(var(--ink-rgb), 0.04);
  }

  .sync-stats span {
    font-size: 10.5px;
    font-weight: 600;
    color: var(--muted);
  }

  .sync-stats strong {
    font-size: 17px;
    font-weight: 760;
    color: var(--ink);
    font-variant-numeric: tabular-nums;
    line-height: 1.15;
  }

  .sync-stats .accent {
    background: var(--ember-soft);
  }

  .sync-stats .accent strong {
    color: var(--ember-deep);
  }

  .sync-errors {
    margin: 9px 0 0;
    padding-left: 18px;
    font-size: 11.5px;
    line-height: 1.6;
    color: var(--danger);
  }

  .sync-notices {
    margin: 9px 0 0;
    padding-left: 18px;
    font-size: 11.5px;
    line-height: 1.6;
    color: var(--muted, inherit);
  }

  .sync-wait {
    flex: 1 1 100%;
    margin: 0;
    font-size: 12px;
    line-height: 1.5;
    color: var(--muted, inherit);
  }

  .settings-dock {
    flex: none;
    display: flex;
    flex-direction: column;
    gap: 10px;
    max-height: 40vh;
    overflow-y: auto;
    padding: 12px 18px 4px;
    border-top: 1px solid var(--line);
    background: rgba(var(--surface-rgb), 0.96);
  }

  .result-card.stale {
    opacity: 0.62;
  }

  .stale-tag {
    display: inline-block;
    line-height: 1.4;
    margin-left: 8px;
    padding: 2px 8px;
    border-radius: 999px;
    font-size: 10.5px;
    font-weight: 700;
    color: var(--danger);
    background: rgba(var(--rose-rgb), 0.1);
    border: 1px solid rgba(var(--rose-rgb), 0.2);
    vertical-align: 1px;
  }

  .instant-tag {
    display: inline-block;
    line-height: 1.4;
    margin-left: 8px;
    padding: 2px 8px;
    border-radius: 999px;
    font-size: 10.5px;
    font-weight: 700;
    color: var(--forest);
    background: rgba(var(--forest-rgb, 30, 91, 72), 0.1);
    border: 1px solid rgba(var(--forest-rgb, 30, 91, 72), 0.25);
    vertical-align: 1px;
    white-space: nowrap;
  }

  .foot-instant-note {
    margin: 0;
    font-size: 12px;
    line-height: 1.5;
    color: var(--muted, inherit);
  }

  .settings-foot {
    flex: none;
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
    flex-wrap: wrap;
    padding: 12px 16px;
    border-top: 1px solid var(--line);
    background: rgba(var(--surface-rgb), 0.92);
    backdrop-filter: blur(14px);
  }

  .foot-left,
  .foot-right {
    display: flex;
    align-items: center;
    gap: 8px;
    flex-wrap: wrap;
  }

  .settings-panel :global(.btn) {
    white-space: normal;
    height: auto;
    min-height: 38px;
    padding-top: 6px;
    padding-bottom: 6px;
    line-height: 1.3;
    text-align: center;
  }

  .spinning {
    animation: spin 0.9s linear infinite;
  }

  @keyframes spin {
    to {
      transform: rotate(360deg);
    }
  }

  @media (max-width: 720px) {
    .settings-scrim {
      padding: 0;
      align-items: flex-end;
    }

    .settings-panel {
      width: 100%;
      max-height: calc(100vh - 24px);
      border-radius: 22px 22px 0 0;
    }

    .status-strip {
      grid-template-columns: 1fr;
    }

    .grid {
      grid-template-columns: 1fr;
    }

    .sync-stats {
      grid-template-columns: repeat(3, minmax(0, 1fr));
    }

    .head-text span {
      display: none;
    }

    .settings-foot {
      justify-content: stretch;
    }

    .foot-left,
    .foot-right {
      width: 100%;
    }

    .foot-left :global(.btn),
    .foot-right :global(.btn) {
      flex: 1;
    }
  }
  .toggle-row {
    display: flex;
    align-items: center;
    gap: 9px;
    min-height: 36px;
  }

  .toggle {
    position: relative;
    flex: none;
    width: 42px;
    height: 24px;
    padding: 0;
    border: 1px solid rgba(var(--ink-rgb), 0.18);
    border-radius: 999px;
    background: rgba(var(--ink-rgb), 0.14);
    cursor: pointer;
    transition: background 0.16s var(--ease);
  }

  .toggle.on {
    background: var(--forest-solid, #1e5b48);
    border-color: transparent;
  }

  .toggle-knob {
    position: absolute;
    top: 2px;
    left: 2px;
    width: 18px;
    height: 18px;
    border-radius: 50%;
    background: #fff;
    box-shadow: 0 1px 4px rgba(0, 0, 0, 0.25);
    transition: transform 0.16s var(--ease);
  }

  .toggle.on .toggle-knob {
    transform: translateX(18px);
  }

  .toggle-text {
    font-size: 12px;
    line-height: 1.4;
    color: var(--ink-2);
  }

  .language-note {
    margin-top: 0;
  }
  .language-row {
    margin-bottom: 14px;
    grid-template-columns: repeat(auto-fill, minmax(168px, 1fr));
  }

  .idle-status.ready {
    color: var(--forest, #2e6b4f);
  }

  .theme-grid {
    display: grid;
    grid-template-columns: repeat(3, 1fr);
    gap: 10px;
  }

  .theme-card {
    position: relative;
    display: flex;
    flex-direction: column;
    gap: 9px;
    padding: 10px;
    border-radius: 13px;
    border: 1px solid var(--line-strong);
    background: var(--card);
    text-align: left;
    transition:
      border-color 0.15s var(--ease),
      background-color 0.15s var(--ease),
      box-shadow 0.15s var(--ease);
  }

  .theme-card:hover {
    border-color: rgba(var(--forest-rgb), 0.45);
  }

  .theme-card.selected {
    border-color: var(--forest);
    background: var(--forest-soft);
    box-shadow: 0 0 0 3px rgba(var(--forest-rgb), 0.12);
  }

  .theme-card:focus-visible {
    outline: 2px solid var(--forest);
    outline-offset: 2px;
  }

  /* Mini window preview painted from the theme's own swatch colours:
     dark sidebar strip + paper area + card bar + text lines. */
  .theme-preview {
    display: flex;
    height: 54px;
    border-radius: 9px;
    overflow: hidden;
    border: 1px solid var(--line-strong);
    background: var(--sw-paper);
  }

  .theme-preview-sidebar {
    flex: none;
    width: 26%;
    background: var(--sw-sidebar);
  }

  .theme-preview-main {
    flex: 1;
    display: flex;
    flex-direction: column;
    gap: 5px;
    padding: 8px 9px;
    min-width: 0;
  }

  .theme-preview-bar {
    height: 9px;
    border-radius: 4px;
    background: var(--sw-card);
    border: 1px solid rgba(0, 0, 0, 0.08);
  }

  .theme-preview-line {
    height: 5px;
    border-radius: 3px;
    background: var(--sw-ink);
    opacity: 0.35;
  }

  .theme-preview-line.strong {
    width: 62%;
    background: var(--sw-accent);
    opacity: 1;
  }

  .theme-preview-line.short {
    width: 45%;
  }

  /* 跟隨系統：half light paper, half dark night. */
  .theme-preview.system .theme-preview-main {
    background: linear-gradient(90deg, transparent 50%, #101c15 50%);
  }

  .theme-preview.system .theme-preview-bar {
    background: linear-gradient(90deg, #fffefb 50%, #1a2b21 50%);
  }

  .theme-card-text {
    display: flex;
    flex-direction: column;
    line-height: 1.3;
    min-width: 0;
  }

  .theme-card-text strong {
    font-size: 13.5px;
    color: var(--ink);
    overflow-wrap: break-word;
  }

  .theme-card-text span {
    font-size: 11.5px;
    color: var(--muted);
    overflow-wrap: break-word;
  }

  :global(.theme-card-check) {
    position: absolute;
    top: 8px;
    right: 8px;
  }

  .theme-row {
    display: grid;
    grid-template-columns: repeat(3, 1fr);
    gap: 10px;
  }

  .theme-choice {
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 12px;
    border-radius: 13px;
    border: 1px solid var(--line-strong);
    background: var(--card);
    text-align: left;
    transition:
      border-color 0.15s var(--ease),
      background-color 0.15s var(--ease),
      box-shadow 0.15s var(--ease);
  }

  .theme-choice:hover {
    border-color: rgba(var(--forest-rgb), 0.45);
  }

  .theme-choice.selected {
    border-color: var(--forest);
    background: var(--forest-soft);
    box-shadow: 0 0 0 3px rgba(var(--forest-rgb), 0.12);
  }

  .theme-choice-icon {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 34px;
    height: 34px;
    flex: none;
    border-radius: 10px;
    color: var(--forest);
    background: var(--forest-soft);
  }

  .theme-choice.selected .theme-choice-icon {
    background: var(--card);
  }

  .theme-choice-text {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    line-height: 1.3;
  }

  .theme-choice-text strong {
    font-size: 13.5px;
    color: var(--ink);
    overflow-wrap: break-word;
  }

  .theme-choice-text span {
    font-size: 11.5px;
    color: var(--muted);
    overflow-wrap: break-word;
  }

  :global(.theme-choice-check) {
    flex: none;
    color: var(--forest);
  }

  @media (max-width: 640px) {
    .theme-row {
      grid-template-columns: 1fr;
    }

    .theme-grid {
      grid-template-columns: repeat(2, 1fr);
    }
  }
  .oauth-panel {
    margin-top: 14px;
    display: flex;
    flex-direction: column;
    gap: 10px;
  }
  .oauth-actions {
    display: flex;
    gap: 10px;
    flex-wrap: wrap;
    align-items: center;
  }
  .safe-sender-list {
    list-style: none;
    margin: 0 0 10px;
    padding: 0;
    display: flex;
    flex-direction: column;
    gap: 6px;
  }
  .safe-sender-list li {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
    padding: 7px 10px;
    border: 1px solid var(--line);
    border-radius: 9px;
    font-size: 13px;
    font-weight: 600;
  }
  .safe-sender-list button,
  .safe-sender-add button {
    display: inline-flex;
    align-items: center;
    line-height: 1.3;
    text-align: center;
    gap: 4px;
    padding: 5px 11px;
    border-radius: 8px;
    border: 1px solid var(--line);
    background: var(--card);
    color: var(--forest);
    font-size: 12px;
    font-weight: 800;
    cursor: pointer;
  }
  .safe-sender-add {
    display: flex;
    gap: 8px;
  }
  .safe-sender-add input {
    flex: 1;
    min-width: 0;
    padding: 8px 10px;
    border: 1px solid var(--line);
    border-radius: 9px;
    background: var(--card);
    color: var(--ink);
    font-size: 13px;
  }
  .safe-sender-error {
    color: var(--danger, #b42318);
  }

  .settings-layout {
    flex: 1;
    min-height: 0;
    display: grid;
    grid-template-columns: 188px minmax(0, 1fr);
  }
  .settings-nav {
    display: flex;
    flex-direction: column;
    gap: 4px;
    padding: 14px 10px;
    border-right: 1px solid var(--line);
    overflow-y: auto;
  }
  .settings-nav-item {
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    gap: 2px;
    padding: 9px 11px;
    border: 1px solid transparent;
    border-radius: 10px;
    background: transparent;
    color: var(--ink);
    text-align: left;
    cursor: pointer;
  }
  .settings-nav-item:hover { background: rgba(var(--ink-rgb), 0.05); }
  .settings-nav-item.active {
    background: rgba(var(--forest-rgb, 46, 125, 50), 0.12);
    border-color: rgba(var(--ink-rgb), 0.12);
  }
  .settings-nav-item:focus-visible { outline: 2px solid var(--forest); outline-offset: 1px; }
  .nav-label { font-size: 13.5px; font-weight: 750; display: inline-flex; align-items: center; gap: 6px; line-height: 1.3; overflow-wrap: break-word; }
  .nav-hint { font-size: 11px; color: var(--muted); line-height: 1.35; overflow-wrap: break-word; }
  .dirty-dot { width: 7px; height: 7px; border-radius: 50%; background: var(--ember, #d97706); display: inline-block; }
  .nav-dirty-note { font-size: 11px; color: var(--muted); line-height: 1.5; margin: 8px 4px 0; }
  .settings-scroll { min-height: 0; }
  .danger-zone { border-color: rgba(var(--rose-rgb), 0.35); margin-top: 18px; }
  .danger-btn { color: var(--danger); align-self: flex-start; }
  .data-list { display: grid; gap: 8px; margin: 0; }
  .data-list div { display: grid; grid-template-columns: 96px minmax(0, 1fr); gap: 10px; font-size: 13px; }
  .data-list dt { color: var(--muted); font-weight: 700; overflow-wrap: break-word; }
  .data-list dd { margin: 0; overflow-wrap: anywhere; }
  .folder-retry { margin-top: 8px; }
  .orphan-list { margin-top: 8px; }
  @media (max-width: 720px) {
    .settings-layout { grid-template-columns: 1fr; grid-template-rows: auto minmax(0, 1fr); }
    .settings-nav {
      flex-direction: row;
      overflow-x: auto;
      overflow-y: hidden;
      border-right: none;
      border-bottom: 1px solid var(--line);
      padding: 8px;
    }
    .settings-nav-item { flex: none; }
    .nav-hint, .nav-dirty-note { display: none; }
    .settings-panel { height: calc(100dvh - 24px); }
  }
</style>
