/**
 * Mail provider presets (verified 2026-12-28). Selecting one fills
 * IMAP/SMTP host, port, encryption and login method, and shows the
 * provider's authentication requirement explicitly — most providers
 * no longer accept the account password directly.
 */
import { t } from './i18n.svelte'

export interface MailPreset {
  id: string
  label: string
  imapHost: string
  imapPort: number
  imapSecurity: string
  smtpHost: string
  smtpPort: number
  smtpSecurity: string
  /** Login method to select; undefined = leave current. */
  authMode?: 'password' | 'microsoftOAuth2'
  /**
   * Known-unusable provider setup. The chip remains clickable so its
   * explanation is reachable, but applying it must not mutate the form
   * or overwrite an existing OAuth/password account.
   */
  unsupported?: boolean
  hint: string
}

export const MAIL_PRESETS: MailPreset[] = [
  {
    id: 'gmail',
    get label() {
      return t('Gmail')
    },
    imapHost: 'imap.gmail.com',
    imapPort: 993,
    imapSecurity: 'tls',
    smtpHost: 'smtp.gmail.com',
    smtpPort: 465,
    smtpSecurity: 'tls',
    authMode: 'password',
    get hint() {
      return t('Gmail 優先使用 OAuth；本版以應用程式密碼登入：先開啟兩步驟驗證，在 Google 帳號產生「應用程式密碼」填入密碼欄（一般帳號密碼無法登入）。Google Workspace 帳號可能被管理員停用應用程式密碼或 IMAP，如無法使用請洽管理員。')
    }
  },
  {
    id: 'outlook-personal',
    get label() {
      return t('Outlook.com / Hotmail（個人）')
    },
    imapHost: 'outlook.office365.com',
    imapPort: 993,
    imapSecurity: 'tls',
    smtpHost: 'smtp-mail.outlook.com',
    smtpPort: 587,
    smtpSecurity: 'starttls',
    authMode: 'microsoftOAuth2',
    get hint() {
      return t('個人 Hotmail / Outlook.com 強制 OAuth2（密碼與應用程式密碼已停用）：填入 Entra 應用程式（client）ID 後點「使用 Microsoft 帳號登入」，並先在 Outlook.com 設定開啟 IMAP 存取。')
    }
  },
  {
    id: 'microsoft365',
    get label() {
      return t('Microsoft 365（商務）')
    },
    imapHost: 'outlook.office365.com',
    imapPort: 993,
    imapSecurity: 'tls',
    smtpHost: 'smtp.office365.com',
    smtpPort: 587,
    smtpSecurity: 'starttls',
    authMode: 'password',
    unsupported: true,
    get hint() {
      return t('商務 Microsoft 365 IMAP 強制 OAuth2，基本驗證已在所有租戶停用且無法重新開啟，應用程式密碼也無效；本版 Microsoft OAuth2 僅支援個人帳號，商務帳號目前無法使用。此選項只顯示說明，不會套用或儲存，以免覆寫既有帳號設定。')
    }
  },
  {
    id: 'yahoo',
    get label() {
      return t('Yahoo')
    },
    imapHost: 'imap.mail.yahoo.com',
    imapPort: 993,
    imapSecurity: 'tls',
    smtpHost: 'smtp.mail.yahoo.com',
    smtpPort: 465,
    smtpSecurity: 'tls',
    authMode: 'password',
    get hint() {
      return t('Yahoo 需在帳號安全設定產生「應用程式密碼」填入密碼欄，一般帳號密碼無法登入。若無法產生應用程式密碼，請用平常登入的瀏覽器再試。')
    }
  },
  {
    id: 'icloud',
    get label() {
      return t('iCloud')
    },
    imapHost: 'imap.mail.me.com',
    imapPort: 993,
    imapSecurity: 'tls',
    smtpHost: 'smtp.mail.me.com',
    smtpPort: 587,
    smtpSecurity: 'starttls',
    authMode: 'password',
    get hint() {
      return t('iCloud 需先開啟 Apple 帳號雙重認證，才能在 Apple ID 管理頁產生「App 專用密碼」。IMAP 登入帳號通常是 Email 的 @ 前名稱（已自動帶入登入帳號，可修改）。')
    }
  },
  {
    id: 'qq',
    get label() {
      return t('QQ 信箱')
    },
    imapHost: 'imap.qq.com',
    imapPort: 993,
    imapSecurity: 'tls',
    smtpHost: 'smtp.qq.com',
    smtpPort: 465,
    smtpSecurity: 'tls',
    authMode: 'password',
    get hint() {
      return t('先到 QQ 信箱「設定 → 帳戶」開啟 IMAP/SMTP 服務，再把取得的 16 位授權碼填入密碼欄（不是 QQ 密碼）。')
    }
  },
  {
    id: '163',
    get label() {
      return t('163 信箱')
    },
    imapHost: 'imap.163.com',
    imapPort: 993,
    imapSecurity: 'tls',
    smtpHost: 'smtp.163.com',
    smtpPort: 465,
    smtpSecurity: 'tls',
    authMode: 'password',
    get hint() {
      return t('先開啟 IMAP/SMTP 服務，並使用「授權碼」作為密碼（不是登入密碼）。')
    }
  },
  {
    id: '126',
    get label() {
      return t('126 信箱')
    },
    imapHost: 'imap.126.com',
    imapPort: 993,
    imapSecurity: 'tls',
    smtpHost: 'smtp.126.com',
    smtpPort: 465,
    smtpSecurity: 'tls',
    authMode: 'password',
    get hint() {
      return t('先開啟 IMAP/SMTP 服務，並使用「授權碼」作為密碼（不是登入密碼）。')
    }
  },
  {
    id: '263-cn',
    get label() {
      return t('263 信箱（中國）')
    },
    imapHost: 'imap.263.net',
    imapPort: 993,
    imapSecurity: 'tls',
    smtpHost: 'smtp.263.net',
    smtpPort: 465,
    smtpSecurity: 'tls',
    authMode: 'password',
    get hint() {
      return t('263 中國站：客戶端授權碼預設關閉，需先到網頁版「設定 → 帳號安全」開通客戶端授權碼功能並新增授權碼，密碼欄填授權碼（不是信箱登入密碼）。')
    }
  },
  {
    id: '263-global',
    get label() {
      return t('263 信箱（海外）')
    },
    imapHost: 'imapw.263.net',
    imapPort: 993,
    imapSecurity: 'tls',
    smtpHost: 'smtpw.263.net',
    smtpPort: 465,
    smtpSecurity: 'tls',
    authMode: 'password',
    get hint() {
      return t('263 海外站（imapw/smtpw）：客戶端授權碼預設關閉，需先到網頁版「設定 → 帳號安全」開通客戶端授權碼功能並新增授權碼，密碼欄填授權碼（不是信箱登入密碼）。')
    }
  },
  {
    id: 'custom',
    get label() {
      return t('自訂')
    },
    imapHost: '',
    imapPort: 993,
    imapSecurity: 'tls',
    smtpHost: '',
    smtpPort: 465,
    smtpSecurity: 'tls',
    get hint() {
      return t('自訂伺服器：請向服務商確認 IMAP/SMTP 主機、連接埠、加密方式與是否需應用程式密碼／授權碼。')
    }
  }
]

export interface PresetFormFields {
  imapHost: string
  imapPort: number
  imapSecurity?: string
  smtpHost: string
  smtpPort: number
  smtpSecurity?: string
  authMode?: string
}

function sameHost(a: string, b: string): boolean {
  return a.trim().toLowerCase() === b.trim().toLowerCase()
}

/** The Microsoft 365 work/school host pair, however it was entered. */
export function isMicrosoft365Hosts(imapHost: string, smtpHost: string): boolean {
  return sameHost(imapHost, 'outlook.office365.com') && sameHost(smtpHost, 'smtp.office365.com')
}

/** Source text; display sites wrap it in t() (see en-lib entry). */
export const M365_UNSUPPORTED_MESSAGE =
  'Microsoft 365 商務／學校帳號封鎖 IMAP 與 SMTP 密碼登入，本程式無法使用這組伺服器設定；請改用 Outlook 網頁版或桌面版。為避免覆寫既有帳號，這組設定不能測試、儲存或同步。'

/**
 * Username to keep when switching presets. iCloud derives the local
 * part; switching away must not leave that residue behind (blank means
 * use the email address). A hand-typed different username is preserved.
 */
export function usernameForPreset(preset: MailPreset, email: string, username: string): string {
  const trimmedEmail = email.trim()
  const local = trimmedEmail.split('@')[0] ?? ''
  const trimmedUsername = username.trim()
  if (preset.id === 'icloud') {
    return local && (!trimmedUsername || trimmedUsername === trimmedEmail)
      ? local
      : username
  }
  return trimmedUsername && !trimmedUsername.includes('@') && trimmedUsername === local
    ? ''
    : username
}

export function matchPreset(form: PresetFormFields): MailPreset | null {
  const imapHost = form.imapHost.trim().toLowerCase()
  const smtpHost = form.smtpHost.trim().toLowerCase()
  return (
    MAIL_PRESETS.find(
      (p) =>
        p.id !== 'custom' &&
        p.imapHost === imapHost &&
        p.smtpHost === smtpHost &&
        p.imapPort === Number(form.imapPort) &&
        p.smtpPort === Number(form.smtpPort) &&
        // Encryption is part of the preset's promise: Gmail hosts with
        // "none" must not light the Gmail chip or show its hint as if
        // the form matched the provider's documented setup.
        (form.imapSecurity === undefined || p.imapSecurity === form.imapSecurity) &&
        (form.smtpSecurity === undefined || p.smtpSecurity === form.smtpSecurity) &&
        // A preset that fixes the auth mode only matches a form
        // actually in that mode; identical hosts in password mode must
        // not light the OAuth Outlook chip (or vice versa).
        (p.authMode === undefined || form.authMode === undefined || form.authMode === p.authMode)
    ) ?? null
  )
}

/**
 * Which preset chip/hint to show. An exact field match always wins over
 * the last clicked chip: after manually editing the hosts to another
 * provider (or clicking a chip, then editing away), showing the stale
 * chip would claim a provider the form no longer points at. The clicked
 * chip is only the fallback while fields are mid-edit and match nothing
 * (so its hint stays visible), and 'custom' only while nothing matches.
 */
export function resolveActivePreset(
  selectedPresetId: string,
  form: PresetFormFields
): MailPreset | null {
  return (
    matchPreset(form) ??
    MAIL_PRESETS.find((p) => p.id === selectedPresetId) ??
    null
  )
}

/**
 * True when applying `preset` would destroy a hand-entered server
 * configuration: the current hosts are non-empty, differ from the
 * target, and match no known preset (so there is no chip to click to
 * get them back). Switching between known presets needs no confirm —
 * it is reversible by clicking the previous chip. 'custom' never
 * overwrites fields.
 */
export function presetWouldOverwriteManualConfig(
  form: PresetFormFields,
  preset: MailPreset
): boolean {
  if (preset.id === 'custom' || preset.unsupported) return false
  if (!form.imapHost.trim() && !form.smtpHost.trim()) return false
  if (matchPreset(form)) return false
  return (
    form.imapHost.trim().toLowerCase() !== preset.imapHost ||
    form.smtpHost.trim().toLowerCase() !== preset.smtpHost ||
    Number(form.imapPort) !== preset.imapPort ||
    Number(form.smtpPort) !== preset.smtpPort
  )
}
