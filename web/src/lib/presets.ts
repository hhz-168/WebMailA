/**
 * Mail provider presets (verified 2026-12-28). Selecting one fills
 * IMAP/SMTP host, port, encryption and login method, and shows the
 * provider's authentication requirement explicitly — most providers
 * no longer accept the account password directly.
 */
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
  hint: string
}

export const MAIL_PRESETS: MailPreset[] = [
  {
    id: 'gmail',
    label: 'Gmail',
    imapHost: 'imap.gmail.com',
    imapPort: 993,
    imapSecurity: 'tls',
    smtpHost: 'smtp.gmail.com',
    smtpPort: 465,
    smtpSecurity: 'tls',
    authMode: 'password',
    hint: 'Gmail 優先使用 OAuth；本版以應用程式密碼登入：先開啟兩步驟驗證，在 Google 帳號產生「應用程式密碼」填入密碼欄（一般帳號密碼無法登入）。'
  },
  {
    id: 'outlook-personal',
    label: 'Outlook.com / Hotmail（個人）',
    imapHost: 'outlook.office365.com',
    imapPort: 993,
    imapSecurity: 'tls',
    smtpHost: 'smtp-mail.outlook.com',
    smtpPort: 587,
    smtpSecurity: 'starttls',
    authMode: 'microsoftOAuth2',
    hint: '個人 Hotmail / Outlook.com 強制 OAuth2（密碼與應用程式密碼已停用）：填入 Entra 應用程式（client）ID 後點「使用 Microsoft 帳號登入」，並先在 Outlook.com 設定開啟 IMAP 存取。'
  },
  {
    id: 'microsoft365',
    label: 'Microsoft 365（商務）',
    imapHost: 'outlook.office365.com',
    imapPort: 993,
    imapSecurity: 'tls',
    smtpHost: 'smtp.office365.com',
    smtpPort: 587,
    smtpSecurity: 'starttls',
    authMode: 'password',
    hint: '商務 Microsoft 365 強制 OAuth2，但本版 Microsoft OAuth2 僅支援個人帳號（consumers），商務帳號尚不支援；只有組織仍允許基本驗證時才可填密碼，否則請洽管理員或改用 Outlook 網頁版。'
  },
  {
    id: 'yahoo',
    label: 'Yahoo',
    imapHost: 'imap.mail.yahoo.com',
    imapPort: 993,
    imapSecurity: 'tls',
    smtpHost: 'smtp.mail.yahoo.com',
    smtpPort: 465,
    smtpSecurity: 'tls',
    authMode: 'password',
    hint: 'Yahoo 需在帳號安全設定產生「應用程式密碼」填入密碼欄，一般帳號密碼無法登入。'
  },
  {
    id: 'icloud',
    label: 'iCloud',
    imapHost: 'imap.mail.me.com',
    imapPort: 993,
    imapSecurity: 'tls',
    smtpHost: 'smtp.mail.me.com',
    smtpPort: 587,
    smtpSecurity: 'starttls',
    authMode: 'password',
    hint: 'iCloud 需在 Apple ID 管理頁產生「App 專用密碼」。IMAP 登入帳號通常是 Email 的 @ 前名稱（已自動帶入登入帳號，可修改）。'
  },
  {
    id: 'qq',
    label: 'QQ 信箱',
    imapHost: 'imap.qq.com',
    imapPort: 993,
    imapSecurity: 'tls',
    smtpHost: 'smtp.qq.com',
    smtpPort: 465,
    smtpSecurity: 'tls',
    authMode: 'password',
    hint: '先到 QQ 信箱「設定 → 帳戶」開啟 IMAP/SMTP 服務，再把取得的 16 位授權碼填入密碼欄（不是 QQ 密碼）。'
  },
  {
    id: '163',
    label: '163 信箱',
    imapHost: 'imap.163.com',
    imapPort: 993,
    imapSecurity: 'tls',
    smtpHost: 'smtp.163.com',
    smtpPort: 465,
    smtpSecurity: 'tls',
    authMode: 'password',
    hint: '先開啟 IMAP/SMTP 服務，並使用「授權碼」作為密碼（不是登入密碼）。'
  },
  {
    id: '126',
    label: '126 信箱',
    imapHost: 'imap.126.com',
    imapPort: 993,
    imapSecurity: 'tls',
    smtpHost: 'smtp.126.com',
    smtpPort: 465,
    smtpSecurity: 'tls',
    authMode: 'password',
    hint: '先開啟 IMAP/SMTP 服務，並使用「授權碼」作為密碼（不是登入密碼）。'
  },
  {
    id: '263-cn',
    label: '263 信箱（中國）',
    imapHost: 'imap.263.net',
    imapPort: 993,
    imapSecurity: 'tls',
    smtpHost: 'smtp.263.net',
    smtpPort: 465,
    smtpSecurity: 'tls',
    authMode: 'password',
    hint: '263 中國站：使用信箱密碼或管理員開啟的授權碼登入；若管理員要求授權碼，請勿填一般密碼。'
  },
  {
    id: '263-global',
    label: '263 信箱（海外）',
    imapHost: 'imapw.263.net',
    imapPort: 993,
    imapSecurity: 'tls',
    smtpHost: 'smtpw.263.net',
    smtpPort: 465,
    smtpSecurity: 'tls',
    authMode: 'password',
    hint: '263 海外站（imapw/smtpw）：使用信箱密碼或管理員開啟的授權碼登入。'
  },
  {
    id: 'custom',
    label: '自訂',
    imapHost: '',
    imapPort: 993,
    imapSecurity: 'tls',
    smtpHost: '',
    smtpPort: 465,
    smtpSecurity: 'tls',
    hint: '自訂伺服器：請向服務商確認 IMAP/SMTP 主機、連接埠、加密方式與是否需應用程式密碼／授權碼。'
  }
]

export function matchPreset(form: {
  imapHost: string
  imapPort: number
  smtpHost: string
  smtpPort: number
}): MailPreset | null {
  return (
    MAIL_PRESETS.find(
      (p) =>
        p.id !== 'custom' &&
        p.imapHost === form.imapHost.trim() &&
        p.smtpHost === form.smtpHost.trim() &&
        p.imapPort === Number(form.imapPort) &&
        p.smtpPort === Number(form.smtpPort)
    ) ?? null
  )
}
