//! Mail account settings: IMAP / SMTP server configuration persisted inside the data directory.

use crate::model::{ACCOUNT_EMAIL, ACCOUNT_NAME};
use serde::{Deserialize, Serialize};

pub const DEFAULT_IMAP_PORT: u16 = 993;
pub const DEFAULT_SMTP_PORT: u16 = 465;
pub const DEFAULT_IMAP_FOLDER: &str = "INBOX";
pub const DEFAULT_SYNC_LIMIT: u32 = 100;
pub const MAX_SYNC_LIMIT: u32 = 1000;
/// Poll cadence for checked folders beyond the IDLE cap, and for the
/// IDLE folders' periodic fallback catch-up sync. User-selectable in
/// settings (sync category); 120s preserves the historical behaviour
/// for settings files written before the option existed.
pub const DEFAULT_POLL_INTERVAL_SECS: u32 = 120;
pub const POLL_INTERVAL_OPTIONS_SECS: [u32; 5] = [30, 60, 120, 300, 600];

pub fn is_valid_poll_interval_secs(value: u32) -> bool {
    POLL_INTERVAL_OPTIONS_SECS.contains(&value)
}

/// Stored/hand-edited values outside the option list fall back to the
/// default instead of polling at an untested cadence (e.g. 1s hammering
/// the server, or hours of staleness).
pub fn normalize_poll_interval_secs(value: u32) -> u32 {
    if is_valid_poll_interval_secs(value) {
        value
    } else {
        DEFAULT_POLL_INTERVAL_SECS
    }
}
/// Sync-checklist caps: an unbounded `imap_folders` made every
/// sync_folders()/supervisor tick quadratic and could spawn unbounded
/// watcher work. 200 folders is far beyond real mailboxes.
pub const MAX_IMAP_FOLDERS: usize = 200;
pub const MAX_FOLDER_NAME_CHARS: usize = 512;
pub const MAX_DISPLAY_NAME_CHARS: usize = 200;
/// Remote-image policy (Outlook-style): "block" (default; safe
/// senders auto-load) or "always" (every sender auto-loads).
/// Junk-folder mail never auto-loads regardless (enforced in UI).
pub const REMOTE_IMAGES_BLOCK: &str = "block";
pub const REMOTE_IMAGES_ALWAYS: &str = "always";
pub const MAX_SAFE_IMAGE_SENDERS: usize = 1000;

/// Canonical safe-image-sender entry: a full address
/// (`user@example.com`) or a domain (`@example.com`, Outlook's
/// "add the domain" form; a bare `example.com` input is stored
/// with the `@`). Lowercased; `None` when malformed.
pub fn normalize_safe_image_sender(raw: &str) -> Option<String> {
    let value = raw.trim().to_ascii_lowercase();
    if value.is_empty() || value.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return None;
    }
    if let Some(domain) = value.strip_prefix('@') {
        return is_valid_host(domain).then(|| format!("@{domain}"));
    }
    if value.contains('@') {
        return is_valid_email_address(&value).then_some(value);
    }
    // Bare domain input.
    is_valid_host(&value).then(|| format!("@{value}"))
}

pub fn normalize_safe_image_senders(list: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for entry in list {
        if let Some(entry) = normalize_safe_image_sender(entry) {
            if !out.contains(&entry) {
                out.push(entry);
                if out.len() >= MAX_SAFE_IMAGE_SENDERS {
                    break;
                }
            }
        }
    }
    out
}

/// True when `from_email` matches a safe entry (exact address or
/// domain entry). Case-insensitive.
pub fn is_safe_image_sender(safe: &[String], from_email: &str) -> bool {
    let from = from_email.trim().to_ascii_lowercase();
    if from.is_empty() {
        return false;
    }
    safe.iter().any(|entry| {
        let entry = entry.trim().to_ascii_lowercase();
        if let Some(domain) = entry.strip_prefix('@') {
            from.rsplit('@').next().is_some_and(|d| d == domain)
        } else {
            entry == from
        }
    })
}

/// Normalized dedupe key matching `folder_names_equal` semantics:
/// modified-UTF-7 decoded, exact case except an INBOX head segment.
pub(crate) fn folder_dedupe_key(name: &str) -> String {
    let decoded = crate::model::decode_modified_utf7(name.trim());
    if decoded.eq_ignore_ascii_case("INBOX") {
        return "INBOX".to_string();
    }
    for delimiter in ['/', '.'] {
        if let Some((head, rest)) = decoded.split_once(delimiter) {
            if head.eq_ignore_ascii_case("INBOX") {
                return format!("INBOX{delimiter}{rest}");
            }
        }
    }
    decoded
}

/// Full account settings, including the mail password. Persisted to `data/settings.json`
/// and never returned verbatim by the API.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct AccountSettings {
    pub name: String,
    pub email: String,
    pub username: String,
    #[serde(default)]
    pub password: String,
    /// password | microsoftOAuth2. Personal Hotmail/Outlook.com accounts
    /// require OAuth2; other providers keep password/app-password auth.
    #[serde(default = "default_auth_mode")]
    pub auth_mode: String,
    /// Microsoft Entra application (client) ID. Not a secret (public
    /// client + PKCE, no client secret is ever stored).
    #[serde(default)]
    pub microsoft_client_id: String,
    /// OAuth refresh token. Persisted in settings.json (DPAPI-encrypted
    /// on Windows, see oauth::protect_secret); never returned by the API.
    #[serde(default)]
    pub microsoft_refresh_token: String,
    #[serde(default)]
    pub microsoft_access_token: String,
    /// Access-token expiry, Unix seconds (0 = none/expired).
    #[serde(default)]
    pub microsoft_access_token_expires_at: i64,
    /// Account email confirmed from the id_token at sign-in.
    #[serde(default)]
    pub microsoft_account_email: String,
    /// Refresh token revoked/expired: UI must ask for a fresh Microsoft
    /// sign-in instead of retrying mail operations.
    #[serde(default)]
    pub microsoft_needs_relogin: bool,
    pub imap_host: String,
    pub imap_port: u16,
    /// tls | starttls | none
    pub imap_security: String,
    pub imap_folder: String,
    /// Server folders selected for sync (wire names). Empty = legacy
    /// single-folder settings; `sync_folders()` then falls back to
    /// `imap_folder` so old settings keep behaving exactly as before.
    #[serde(default)]
    pub imap_folders: Vec<String>,
    pub sync_limit: u32,
    /// Watch the IMAP folder with IDLE and sync automatically on new mail.
    #[serde(default = "default_auto_sync")]
    pub auto_sync: bool,
    /// Seconds between polls of folders beyond the IDLE cap (and
    /// between IDLE fallback catch-up syncs). One of
    /// [`POLL_INTERVAL_OPTIONS_SECS`]; absent in old settings files.
    #[serde(
        default = "default_poll_interval_secs",
        rename = "pollIntervalSeconds"
    )]
    pub poll_interval_secs: u32,
    /// block | always (see REMOTE_IMAGES_*).
    #[serde(default = "default_remote_images_mode")]
    pub remote_images_mode: String,
    /// Safe senders/domains whose remote images auto-load in
    /// block mode (Outlook Safe Senders, images only: this list
    /// never affects junk filtering or mail movement).
    #[serde(default)]
    pub safe_image_senders: Vec<String>,
    pub smtp_host: String,
    pub smtp_port: u16,
    /// tls | starttls | none
    pub smtp_security: String,
    /// Unknown fields found in settings.json (e.g. written by a newer
    /// version). Preserved verbatim on save instead of being silently
    /// dropped; never exposed through the API.
    #[serde(skip)]
    pub extra: serde_json::Map<String, serde_json::Value>,
}

/// Keys this version knows; anything else in settings.json is kept in
/// `AccountSettings::extra` across saves.
pub const KNOWN_SETTINGS_KEYS: &[&str] = &[
    "name", "email", "username", "password", "imapHost", "imapPort",
    "imapSecurity", "imapFolder", "imapFolders", "syncLimit", "autoSync",
    "pollIntervalSeconds",
    "smtpHost", "smtpPort", "smtpSecurity", "authMode", "microsoftClientId",
    "remoteImagesMode", "safeImageSenders",
    "microsoftRefreshToken", "microsoftAccessToken",
    "microsoftAccessTokenExpiresAt", "microsoftAccountEmail",
    "microsoftNeedsRelogin",
];

pub const AUTH_MODE_PASSWORD: &str = "password";
pub const AUTH_MODE_MICROSOFT_OAUTH2: &str = "microsoftOAuth2";

/// Microsoft 365 work/school mailboxes reject the password IMAP/SMTP
/// login this app can offer, and the bundled Microsoft OAuth2 flow is
/// personal-account only. The exact host pair is therefore unsupported;
/// personal Outlook shares the IMAP host but uses smtp-mail.outlook.com
/// and must remain usable.
pub const MICROSOFT365_UNSUPPORTED_MESSAGE: &str =
    "Microsoft 365 商務／學校帳號封鎖 IMAP 與 SMTP 密碼登入，本程式無法使用這組伺服器設定；請改用 Outlook 網頁版或桌面版。為避免覆寫既有帳號，這組設定不能測試、儲存或同步。";

pub fn is_microsoft365_hosts(imap_host: &str, smtp_host: &str) -> bool {
    imap_host.trim().eq_ignore_ascii_case("outlook.office365.com")
        && smtp_host.trim().eq_ignore_ascii_case("smtp.office365.com")
}

fn default_auth_mode() -> String {
    AUTH_MODE_PASSWORD.to_string()
}

impl Default for AccountSettings {
    fn default() -> Self {
        Self {
            name: ACCOUNT_NAME.to_string(),
            email: ACCOUNT_EMAIL.to_string(),
            username: ACCOUNT_EMAIL.to_string(),
            password: String::new(),
            auth_mode: default_auth_mode(),
            microsoft_client_id: String::new(),
            microsoft_refresh_token: String::new(),
            microsoft_access_token: String::new(),
            microsoft_access_token_expires_at: 0,
            microsoft_account_email: String::new(),
            microsoft_needs_relogin: false,
            imap_host: String::new(),
            imap_port: DEFAULT_IMAP_PORT,
            imap_security: "tls".to_string(),
            imap_folder: DEFAULT_IMAP_FOLDER.to_string(),
            imap_folders: Vec::new(),
            sync_limit: DEFAULT_SYNC_LIMIT,
            auto_sync: true,
            poll_interval_secs: DEFAULT_POLL_INTERVAL_SECS,
            remote_images_mode: default_remote_images_mode(),
            safe_image_senders: Vec::new(),
            smtp_host: String::new(),
            smtp_port: DEFAULT_SMTP_PORT,
            smtp_security: "tls".to_string(),
            extra: serde_json::Map::new(),
        }
    }
}

impl AccountSettings {
    /// Effective poll cadence; normalized even for a hand-built or
    /// not-yet-normalized settings value.
    pub fn poll_interval(&self) -> std::time::Duration {
        std::time::Duration::from_secs(u64::from(normalize_poll_interval_secs(
            self.poll_interval_secs,
        )))
    }

    pub fn imap_configured(&self) -> bool {
        !self.imap_host.trim().is_empty() && !self.login_username().is_empty()
    }

    pub fn smtp_configured(&self) -> bool {
        !self.smtp_host.trim().is_empty() && !self.login_username().is_empty()
    }

    pub fn is_microsoft_oauth(&self) -> bool {
        self.auth_mode == AUTH_MODE_MICROSOFT_OAUTH2
    }

    pub fn is_microsoft365_unsupported(&self) -> bool {
        is_microsoft365_hosts(&self.imap_host, &self.smtp_host)
    }

    pub fn ensure_supported_mail_hosts(&self) -> Result<(), String> {
        if self.is_microsoft365_unsupported() {
            Err(MICROSOFT365_UNSUPPORTED_MESSAGE.to_string())
        } else {
            Ok(())
        }
    }

    /// The single credential-readiness check for every mail path.
    /// Password mode needs a stored password; Microsoft OAuth2 mode
    /// needs a client ID plus a refresh token that has not been
    /// revoked/expired.
    pub fn credential_ready(&self) -> bool {
        if self.is_microsoft_oauth() {
            !self.microsoft_client_id.trim().is_empty()
                && !self.microsoft_refresh_token.is_empty()
                && !self.microsoft_needs_relogin
        } else {
            !self.password.is_empty()
        }
    }

    /// User-facing reason credentials are not ready (empty when ready).
    pub fn credential_missing_message(&self) -> String {
        if self.credential_ready() {
            return String::new();
        }
        if self.is_microsoft_oauth() {
            if self.microsoft_needs_relogin {
                crate::oauth::RELOGIN_MESSAGE.to_string()
            } else if self.microsoft_client_id.trim().is_empty() {
                "尚未填寫 Microsoft 應用程式（client）ID，請到「帳號與郵件伺服器」設定填寫後使用 Microsoft 帳號登入".to_string()
            } else {
                "尚未使用 Microsoft 帳號登入，請到「帳號與郵件伺服器」設定點「使用 Microsoft 帳號登入」".to_string()
            }
        } else {
            "尚未設定信箱密碼（或應用程式密碼），請先到「帳號與 IMAP/SMTP 設定」填寫".to_string()
        }
    }

    pub fn clear_microsoft_tokens(&mut self) {
        self.microsoft_refresh_token.clear();
        self.microsoft_access_token.clear();
        self.microsoft_access_token_expires_at = 0;
        self.microsoft_account_email.clear();
    }

    /// Stable identity of the configured IMAP account. Email alone is not
    /// enough: pointing the same address at a different server/port (or a
    /// different login) is a different account for sync cursors and for
    /// stamping imported mail (`Email::account_key`).
    pub fn account_key(&self) -> String {
        format!(
            "{}|{}|{}|{}|{}",
            self.email.trim().to_ascii_lowercase(),
            self.login_username().to_ascii_lowercase(),
            self.imap_host.trim().to_ascii_lowercase(),
            self.imap_port,
            self.imap_security
        )
    }

    pub fn login_username(&self) -> String {
        let u = self.username.trim();
        if !u.is_empty() {
            u.to_string()
        } else {
            self.email.trim().to_string()
        }
    }

    /// Folders to sync: the checked list when present, else the legacy
    /// single folder. INBOX is always first (IDLE priority).
    pub fn sync_folders(&self) -> Vec<String> {
        let mut folders: Vec<String> = Vec::new();
        let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
        for name in &self.imap_folders {
            let name = name.trim();
            if name.is_empty() || name.chars().count() > MAX_FOLDER_NAME_CHARS {
                continue;
            }
            if seen.insert(folder_dedupe_key(name)) {
                folders.push(name.to_string());
                if folders.len() >= MAX_IMAP_FOLDERS {
                    break;
                }
            }
        }
        if folders.is_empty() {
            let folder = self.imap_folder.trim();
            folders.push(if folder.is_empty() { DEFAULT_IMAP_FOLDER.to_string() } else { folder.to_string() });
        }
        folders.sort_by_key(|f| if f.eq_ignore_ascii_case("INBOX") { 0 } else { 1 });
        folders
    }

    pub fn display_name(&self) -> String {
        let name = self.name.trim();
        if !name.is_empty() {
            return name.to_string();
        }
        let email = self.email.trim();
        email.split('@').next().unwrap_or(email).to_string()
    }

    pub fn normalized(mut self) -> Self {
        self.name = self.name.trim().to_string();
        self.email = self.email.trim().to_string();
        self.username = self.username.trim().to_string();
        self.imap_host = self.imap_host.trim().to_string();
        self.imap_folder = self.imap_folder.trim().to_string();
        self.smtp_host = self.smtp_host.trim().to_string();
        self.auth_mode = if self.auth_mode.trim() == AUTH_MODE_MICROSOFT_OAUTH2 {
            AUTH_MODE_MICROSOFT_OAUTH2.to_string()
        } else {
            AUTH_MODE_PASSWORD.to_string()
        };
        self.microsoft_client_id = self.microsoft_client_id.trim().to_string();
        self.microsoft_account_email = self.microsoft_account_email.trim().to_string();
        self.imap_security = normalize_security(&self.imap_security, "tls");
        self.smtp_security = normalize_security(&self.smtp_security, "tls");
        if self.imap_folder.is_empty() {
            self.imap_folder = DEFAULT_IMAP_FOLDER.to_string();
        }
        // HashSet dedupe (was O(n^2) via folder_names_equal per pair) and
        // hard caps so a hostile/corrupt settings file cannot make every
        // later sync_folders() call quadratic.
        let mut seen_keys: std::collections::HashSet<String> = std::collections::HashSet::new();
        let mut seen: Vec<String> = Vec::new();
        for name in std::mem::take(&mut self.imap_folders) {
            let name = name.trim().to_string();
            if name.is_empty() || name.chars().count() > MAX_FOLDER_NAME_CHARS {
                continue;
            }
            if seen_keys.insert(folder_dedupe_key(&name)) {
                seen.push(name);
                if seen.len() >= MAX_IMAP_FOLDERS {
                    break;
                }
            }
        }
        self.imap_folders = seen;
        if self.imap_folder.chars().count() > MAX_FOLDER_NAME_CHARS {
            self.imap_folder = DEFAULT_IMAP_FOLDER.to_string();
        }
        if self.name.chars().count() > MAX_DISPLAY_NAME_CHARS {
            self.name = self.name.chars().take(MAX_DISPLAY_NAME_CHARS).collect();
        }
        if self.imap_port == 0 {
            self.imap_port = DEFAULT_IMAP_PORT;
        }
        if self.smtp_port == 0 {
            self.smtp_port = DEFAULT_SMTP_PORT;
        }
        if self.sync_limit == 0 {
            self.sync_limit = DEFAULT_SYNC_LIMIT;
        }
        self.sync_limit = self.sync_limit.min(MAX_SYNC_LIMIT);
        self.poll_interval_secs = normalize_poll_interval_secs(self.poll_interval_secs);
        self.remote_images_mode = if self.remote_images_mode.trim() == REMOTE_IMAGES_ALWAYS {
            REMOTE_IMAGES_ALWAYS.to_string()
        } else {
            REMOTE_IMAGES_BLOCK.to_string()
        };
        self.safe_image_senders = normalize_safe_image_senders(&self.safe_image_senders);
        self
    }

    pub fn validate(&self) -> Result<(), String> {
        self.ensure_supported_mail_hosts()?;
        if !is_valid_email_address(self.email.trim()) {
            return Err("請填寫有效的電子郵件地址".to_string());
        }
        if !matches!(
            self.auth_mode.as_str(),
            AUTH_MODE_PASSWORD | AUTH_MODE_MICROSOFT_OAUTH2
        ) {
            return Err("登入方式無效".to_string());
        }
        if !self.microsoft_client_id.is_empty()
            && (self.microsoft_client_id.len() > 128
                || !self
                    .microsoft_client_id
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '-'))
        {
            return Err("Microsoft 應用程式（client）ID 格式無效".to_string());
        }
        if !matches!(self.imap_security.as_str(), "tls" | "starttls" | "none") {
            return Err("IMAP 加密方式無效".to_string());
        }
        if !matches!(self.smtp_security.as_str(), "tls" | "starttls" | "none") {
            return Err("SMTP 加密方式無效".to_string());
        }
        if self.imap_port == 0 || self.smtp_port == 0 {
            return Err("連接埠必須大於 0".to_string());
        }
        if self.imap_folders.len() > MAX_IMAP_FOLDERS {
            return Err(format!("同步資料夾最多 {MAX_IMAP_FOLDERS} 個"));
        }
        if self
            .imap_folders
            .iter()
            .any(|name| name.chars().count() > MAX_FOLDER_NAME_CHARS)
            || self.imap_folder.chars().count() > MAX_FOLDER_NAME_CHARS
        {
            return Err(format!("資料夾名稱太長（最多 {MAX_FOLDER_NAME_CHARS} 個字）"));
        }
        if self.name.chars().count() > MAX_DISPLAY_NAME_CHARS {
            return Err(format!("顯示名稱太長（最多 {MAX_DISPLAY_NAME_CHARS} 個字）"));
        }
        if !is_valid_poll_interval_secs(self.poll_interval_secs) {
            return Err("輪詢間隔無效".to_string());
        }
        if !matches!(
            self.remote_images_mode.as_str(),
            REMOTE_IMAGES_BLOCK | REMOTE_IMAGES_ALWAYS
        ) {
            return Err("遠端圖片模式無效".to_string());
        }
        if self.safe_image_senders.len() > MAX_SAFE_IMAGE_SENDERS
            || self
                .safe_image_senders
                .iter()
                .any(|e| normalize_safe_image_sender(e).is_none())
        {
            return Err("安全寄件人清單無效".to_string());
        }
        Ok(())
    }

    /// Apply a form submission on top of the stored settings. Fields the
    /// client did not send (`None`) keep their stored values, so a partial
    /// update (e.g. only the display name) cannot reset hosts/ports/folders
    /// to defaults. A blank/absent password keeps the previously stored
    /// secret (the UI never receives it back).
    ///
    /// Raw values are validated BEFORE `normalized()` runs: an unknown
    /// security mode or a zero port is an error, not silently rewritten to
    /// tls/default (which would mask a client bug or a downgrade attempt).
    pub fn apply_update(&self, update: &SettingsUpdate) -> Result<Self, String> {
        if let Some(mode) = &update.auth_mode {
            if !matches!(mode.trim(), AUTH_MODE_PASSWORD | AUTH_MODE_MICROSOFT_OAUTH2) {
                return Err(format!("登入方式無效：{mode}"));
            }
        }
        if let Some(client_id) = &update.microsoft_client_id {
            let client_id = client_id.trim();
            if client_id.len() > 128
                || !client_id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
            {
                return Err("Microsoft 應用程式（client）ID 格式無效".to_string());
            }
        }
        if let Some(security) = &update.imap_security {
            validate_security_raw(security, "IMAP")?;
        }
        if let Some(security) = &update.smtp_security {
            validate_security_raw(security, "SMTP")?;
        }
        if update.imap_port == Some(0) {
            return Err("IMAP 連接埠必須大於 0".to_string());
        }
        if update.smtp_port == Some(0) {
            return Err("SMTP 連接埠必須大於 0".to_string());
        }
        if let Some(email) = &update.email {
            if !is_valid_email_address(email.trim()) {
                return Err("請填寫有效的電子郵件地址".to_string());
            }
        }
        if let Some(limit) = update.sync_limit {
            if limit == 0 || limit > MAX_SYNC_LIMIT {
                return Err(format!("同步封數上限必須介於 1 與 {MAX_SYNC_LIMIT} 之間"));
            }
        }
        if let Some(secs) = update.poll_interval_secs {
            if !is_valid_poll_interval_secs(secs) {
                return Err(format!(
                    "輪詢間隔必須是 {} 秒其中之一",
                    POLL_INTERVAL_OPTIONS_SECS
                        .iter()
                        .map(u32::to_string)
                        .collect::<Vec<_>>()
                        .join(" / ")
                ));
            }
        }
        for (host, label) in [(&update.imap_host, "IMAP"), (&update.smtp_host, "SMTP")] {
            if let Some(host) = host {
                if !host.trim().is_empty() && !is_valid_host(host.trim()) {
                    return Err(format!("{label} 伺服器位址無效：{}", host.trim()));
                }
            }
        }
        for (value, label) in [
            (&update.name, "顯示名稱"),
            (&update.username, "登入帳號"),
            (&update.imap_folder, "IMAP 資料夾"),
        ] {
            if let Some(value) = value {
                if value.chars().any(|c| c.is_control()) {
                    return Err(format!("{label}不能包含控制字元"));
                }
            }
        }
        if let Some(username) = &update.username {
            if username.trim().chars().any(|c| c.is_whitespace()) {
                return Err("登入帳號不能包含空白".to_string());
            }
        }
        if let Some(folders) = &update.imap_folders {
            if folders.iter().any(|name| name.chars().any(|c| c.is_control())) {
                return Err("同步資料夾名稱不能包含控制字元".to_string());
            }
            if folders.len() > MAX_IMAP_FOLDERS {
                return Err(format!("同步資料夾最多 {MAX_IMAP_FOLDERS} 個"));
            }
            if folders
                .iter()
                .any(|name| name.trim().chars().count() > MAX_FOLDER_NAME_CHARS)
            {
                return Err(format!("資料夾名稱太長（最多 {MAX_FOLDER_NAME_CHARS} 個字）"));
            }
        }
        if let Some(folder) = &update.imap_folder {
            if folder.trim().chars().count() > MAX_FOLDER_NAME_CHARS {
                return Err(format!("資料夾名稱太長（最多 {MAX_FOLDER_NAME_CHARS} 個字）"));
            }
        }
        if let Some(name) = &update.name {
            if name.trim().chars().count() > MAX_DISPLAY_NAME_CHARS {
                return Err(format!("顯示名稱太長（最多 {MAX_DISPLAY_NAME_CHARS} 個字）"));
            }
        }
        if let Some(mode) = &update.remote_images_mode {
            if !matches!(mode.trim(), REMOTE_IMAGES_BLOCK | REMOTE_IMAGES_ALWAYS) {
                return Err(format!("遠端圖片模式無效：{mode}"));
            }
        }
        if let Some(safe) = &update.safe_image_senders {
            if safe.len() > MAX_SAFE_IMAGE_SENDERS {
                return Err(format!("安全寄件人最多 {MAX_SAFE_IMAGE_SENDERS} 個"));
            }
            for entry in safe {
                if normalize_safe_image_sender(entry).is_none() {
                    return Err(format!("安全寄件人格式無效：{}", entry.trim()));
                }
            }
        }
        let mut next = self.clone();
        if let Some(v) = &update.name {
            next.name = v.clone();
        }
        if let Some(v) = &update.email {
            next.email = v.clone();
        }
        if let Some(v) = &update.username {
            next.username = v.clone();
        }
        if let Some(password) = &update.password {
            if !password.is_empty() {
                next.password = password.clone();
            }
        }
        if let Some(v) = &update.imap_host {
            next.imap_host = v.clone();
        }
        if let Some(v) = update.imap_port {
            next.imap_port = v;
        }
        if let Some(v) = &update.imap_security {
            next.imap_security = v.clone();
        }
        if let Some(v) = &update.imap_folder {
            next.imap_folder = v.clone();
        }
        // `Some(vec![])` keeps the legacy meaning "fall back to the single
        // imap_folder" (normalized() + sync_folders() handle it); only an
        // absent field preserves the stored checklist.
        if let Some(v) = &update.imap_folders {
            next.imap_folders = v.clone();
        }
        if let Some(v) = update.sync_limit {
            next.sync_limit = v;
        }
        if let Some(v) = update.auto_sync {
            next.auto_sync = v;
        }
        if let Some(v) = update.poll_interval_secs {
            next.poll_interval_secs = v;
        }
        if let Some(v) = &update.smtp_host {
            next.smtp_host = v.clone();
        }
        if let Some(v) = update.smtp_port {
            next.smtp_port = v;
        }
        if let Some(v) = &update.smtp_security {
            next.smtp_security = v.clone();
        }
        if let Some(v) = &update.auth_mode {
            next.auth_mode = v.trim().to_string();
        }
        if let Some(v) = &update.microsoft_client_id {
            next.microsoft_client_id = v.trim().to_string();
        }
        if let Some(v) = &update.remote_images_mode {
            next.remote_images_mode = v.trim().to_string();
        }
        if let Some(v) = &update.safe_image_senders {
            next.safe_image_senders = v.clone();
        }
        // Tokens are bound to (client ID, account email). Changing either
        // invalidates the stored grant: drop the tokens so mail paths
        // ask for a fresh Microsoft sign-in instead of presenting a
        // token issued for a different app/account.
        let client_changed =
            next.microsoft_client_id != self.microsoft_client_id.trim();
        let email_changed = !next.email.trim().eq_ignore_ascii_case(self.email.trim());
        if (client_changed || email_changed) && !next.microsoft_refresh_token.is_empty() {
            next.clear_microsoft_tokens();
            next.microsoft_needs_relogin = false;
        }
        // Same binding for the password: a preset/account switch that
        // changes the email or either mail host without supplying a new
        // password must not present the old account's secret to the new
        // server (test-settings merges through this same path). A blank
        // password only means "keep" when the account identity is
        // unchanged.
        let host_changed = !next.imap_host.trim().eq_ignore_ascii_case(self.imap_host.trim())
            || !next.smtp_host.trim().eq_ignore_ascii_case(self.smtp_host.trim());
        let password_supplied = update
            .password
            .as_deref()
            .map(|p| !p.is_empty())
            .unwrap_or(false);
        if (email_changed || host_changed) && !password_supplied {
            next.password.clear();
        }
        let next = next.normalized();
        next.ensure_supported_mail_hosts()?;
        Ok(next)
    }
}

fn default_auto_sync() -> bool {
    true
}

fn default_poll_interval_secs() -> u32 {
    DEFAULT_POLL_INTERVAL_SECS
}

fn default_remote_images_mode() -> String {
    REMOTE_IMAGES_BLOCK.to_string()
}

/// Single-@ address with non-empty local/domain parts and no whitespace or
/// control characters (header-injection safe). Deliberately not a full
/// RFC 5322 parser: quoted local parts are rejected rather than misparsed.
pub fn is_valid_email_address(value: &str) -> bool {
    if value.is_empty()
        || value.chars().any(|c| c.is_control() || c.is_whitespace())
        || value.matches('@').count() != 1
    {
        return false;
    }
    let (local, domain) = value.split_once('@').unwrap();
    value.len() <= 254
        && !local.is_empty()
        && local.len() <= 64
        && !domain.is_empty()
        && domain.len() <= 253
        && !local.starts_with('.')
        && !local.ends_with('.')
        && !local.contains("..")
        && !domain.starts_with('.')
        && !domain.ends_with('.')
        && !domain.contains("..")
        && domain.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
        })
        && local.chars().all(|c| {
            c.is_ascii_alphanumeric()
                || matches!(
                    c,
                    '.' | '!' | '#' | '$' | '%' | '&' | '\'' | '*' | '+' | '-' | '/' | '='
                        | '?' | '^' | '_' | '`' | '{' | '|' | '}' | '~'
                )
        })
}

/// A bare hostname / IPv4 / IPv6 literal for IMAP/SMTP connection.
/// Schemes, userinfo, paths and host:port forms are rejected instead of
/// being handed to the resolver/TLS layer to misinterpret.
pub fn is_valid_host(host: &str) -> bool {
    if host.is_empty() || host.len() > 253 || host.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return false;
    }
    let inner = host
        .strip_prefix('[')
        .and_then(|rest| rest.strip_suffix(']'))
        .unwrap_or(host);
    if inner.contains(':') {
        // IPv6 literal (bracketed or bare): hex groups and colons only.
        return inner.parse::<std::net::Ipv6Addr>().is_ok();
    }
    if host.starts_with('[') || host.contains(['@', '/', '\\', '?', '#']) {
        return false;
    }
    let name = host.strip_suffix('.').unwrap_or(host);
    !name.is_empty()
        && name.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        })
}

/// Accept the canonical modes plus the aliases `normalize_security` maps;
/// anything else is rejected instead of silently becoming "tls".
fn validate_security_raw(value: &str, label: &str) -> Result<(), String> {
    match value.trim().to_ascii_lowercase().as_str() {
        "tls" | "ssl" | "smtps" | "imaps" | "starttls" | "start_tls" | "start-tls" | "none"
        | "plain" | "insecure" => Ok(()),
        _ => Err(format!("{label} 加密方式無效：{value}")),
    }
}

fn normalize_security(value: &str, fallback: &str) -> String {
    match value.trim().to_ascii_lowercase().as_str() {
        "tls" | "ssl" | "smtps" | "imaps" => "tls".to_string(),
        "starttls" | "start_tls" | "start-tls" => "starttls".to_string(),
        "none" | "plain" | "insecure" => "none".to_string(),
        _ => fallback.to_string(),
    }
}

/// API-safe view of the account settings (no password, only a `hasPassword` flag).
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PublicSettings {
    pub name: String,
    pub email: String,
    pub username: String,
    pub has_password: bool,
    pub imap_host: String,
    pub imap_port: u16,
    pub imap_security: String,
    pub imap_folder: String,
    /// Server folders selected for sync (wire names). Empty = legacy
    /// single-folder settings; `sync_folders()` then falls back to
    /// `imap_folder` so old settings keep behaving exactly as before.
    #[serde(default)]
    pub imap_folders: Vec<String>,
    pub sync_limit: u32,
    pub auto_sync: bool,
    /// One of POLL_INTERVAL_OPTIONS_SECS.
    #[serde(rename = "pollIntervalSeconds")]
    pub poll_interval_secs: u32,
    /// block | always
    pub remote_images_mode: String,
    pub safe_image_senders: Vec<String>,
    pub smtp_host: String,
    pub smtp_port: u16,
    pub smtp_security: String,
    pub imap_configured: bool,
    pub smtp_configured: bool,
    /// password | microsoftOAuth2
    pub auth_mode: String,
    pub microsoft_client_id: String,
    /// True when a Microsoft refresh token is stored (never the token).
    pub microsoft_connected: bool,
    pub microsoft_account_email: String,
    pub microsoft_access_token_expires_at: i64,
    pub microsoft_needs_relogin: bool,
    pub credential_ready: bool,
    /// Local vault directory (settings 資料 page). Filled by the store;
    /// empty when constructed from settings alone.
    #[serde(default)]
    pub vault_path: String,
    /// Total bytes under the data directory (vault + index + settings).
    #[serde(default)]
    pub storage_bytes: u64,
}

impl From<&AccountSettings> for PublicSettings {
    fn from(s: &AccountSettings) -> Self {
        Self {
            name: s.name.clone(),
            email: s.email.clone(),
            username: s.username.clone(),
            has_password: !s.password.is_empty(),
            imap_host: s.imap_host.clone(),
            imap_port: s.imap_port,
            imap_security: s.imap_security.clone(),
            imap_folder: s.imap_folder.clone(),
            imap_folders: s.sync_folders(),
            sync_limit: s.sync_limit,
            auto_sync: s.auto_sync,
            poll_interval_secs: normalize_poll_interval_secs(s.poll_interval_secs),
            remote_images_mode: s.remote_images_mode.clone(),
            safe_image_senders: s.safe_image_senders.clone(),
            smtp_host: s.smtp_host.clone(),
            smtp_port: s.smtp_port,
            smtp_security: s.smtp_security.clone(),
            imap_configured: s.imap_configured(),
            smtp_configured: s.smtp_configured(),
            auth_mode: s.auth_mode.clone(),
            microsoft_client_id: s.microsoft_client_id.clone(),
            microsoft_connected: !s.microsoft_refresh_token.is_empty(),
            microsoft_account_email: s.microsoft_account_email.clone(),
            microsoft_access_token_expires_at: s.microsoft_access_token_expires_at,
            microsoft_needs_relogin: s.microsoft_needs_relogin,
            credential_ready: s.credential_ready(),
            vault_path: String::new(),
            storage_bytes: 0,
        }
    }
}

/// Form payload accepted by PUT /api/settings and POST /api/settings/test.
///
/// Every field is optional: an absent field means "keep the stored value"
/// (partial update), never "reset to the factory default". The settings UI
/// still sends the full form; API clients may send a subset.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct SettingsUpdate {
    pub name: Option<String>,
    pub email: Option<String>,
    pub username: Option<String>,
    /// Absent or blank keeps the stored secret.
    pub password: Option<String>,
    pub imap_host: Option<String>,
    pub imap_port: Option<u16>,
    pub imap_security: Option<String>,
    pub imap_folder: Option<String>,
    /// Server folders selected for sync (wire names). `Some(vec![])` =
    /// legacy single-folder settings (`sync_folders()` falls back to
    /// `imap_folder`); absent = keep the stored checklist.
    pub imap_folders: Option<Vec<String>>,
    pub sync_limit: Option<u32>,
    pub auto_sync: Option<bool>,
    /// One of POLL_INTERVAL_OPTIONS_SECS; absent keeps stored value.
    #[serde(rename = "pollIntervalSeconds")]
    pub poll_interval_secs: Option<u32>,
    pub smtp_host: Option<String>,
    pub smtp_port: Option<u16>,
    pub smtp_security: Option<String>,
    /// password | microsoftOAuth2
    pub auth_mode: Option<String>,
    pub microsoft_client_id: Option<String>,
    /// block | always; absent keeps stored value.
    pub remote_images_mode: Option<String>,
    /// Full replacement list; absent keeps stored list.
    pub safe_image_senders: Option<Vec<String>>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stored() -> AccountSettings {
        AccountSettings {
            name: "Ming".into(),
            email: "ming@example.com".into(),
            username: "ming@example.com".into(),
            password: "secret".into(),
            imap_host: "imap.example.com".into(),
            imap_port: 1993,
            imap_security: "starttls".into(),
            imap_folder: "INBOX".into(),
            imap_folders: vec!["INBOX".into(), "專案".into()],
            sync_limit: 250,
            auto_sync: false,
            poll_interval_secs: 300,
            remote_images_mode: "block".into(),
            safe_image_senders: vec!["bank@example.com".into()],
            smtp_host: "smtp.example.com".into(),
            smtp_port: 1587,
            smtp_security: "starttls".into(),
            auth_mode: "password".into(),
            microsoft_client_id: String::new(),
            microsoft_refresh_token: String::new(),
            microsoft_access_token: String::new(),
            microsoft_access_token_expires_at: 0,
            microsoft_account_email: String::new(),
            microsoft_needs_relogin: false,
            extra: serde_json::Map::new(),
        }
    }

    #[test]
    fn partial_update_keeps_unsent_fields() {
        let update: SettingsUpdate =
            serde_json::from_str(r#"{"name":"小明"}"#).unwrap();
        let next = stored().apply_update(&update).unwrap();
        assert_eq!(next.name, "小明");
        assert_eq!(next.email, "ming@example.com");
        assert_eq!(next.password, "secret");
        assert_eq!(next.imap_host, "imap.example.com");
        assert_eq!(next.imap_port, 1993);
        assert_eq!(next.imap_security, "starttls");
        assert_eq!(next.imap_folders, vec!["INBOX".to_string(), "專案".to_string()]);
        assert_eq!(next.sync_limit, 250);
        assert!(!next.auto_sync);
        assert_eq!(next.smtp_host, "smtp.example.com");
        assert_eq!(next.smtp_port, 1587);
    }

    #[test]
    fn remote_image_settings_partial_update_and_validation() {
        // Absent fields keep stored values.
        let update: SettingsUpdate = serde_json::from_str(r#"{"name":"小明"}"#).unwrap();
        let next = stored().apply_update(&update).unwrap();
        assert_eq!(next.remote_images_mode, "block");
        assert_eq!(next.safe_image_senders, vec!["bank@example.com".to_string()]);
        // Explicit replace normalizes case/domain form and dedupes.
        let update: SettingsUpdate = serde_json::from_str(
            r#"{"remoteImagesMode":"always","safeImageSenders":["News@Example.COM","example.org","@example.org"]}"#,
        )
        .unwrap();
        let next = stored().apply_update(&update).unwrap();
        assert_eq!(next.remote_images_mode, "always");
        assert_eq!(
            next.safe_image_senders,
            vec!["news@example.com".to_string(), "@example.org".to_string()]
        );
        // Invalid mode / entry rejected, not silently rewritten.
        let bad: SettingsUpdate =
            serde_json::from_str(r#"{"remoteImagesMode":"sometimes"}"#).unwrap();
        assert!(stored().apply_update(&bad).is_err());
        let bad: SettingsUpdate =
            serde_json::from_str(r#"{"safeImageSenders":["not an address"]}"#).unwrap();
        assert!(stored().apply_update(&bad).is_err());
        // Matching: exact address and domain entry, case-insensitive.
        let safe = vec!["bank@example.com".to_string(), "@news.example".to_string()];
        assert!(is_safe_image_sender(&safe, "Bank@Example.com"));
        assert!(is_safe_image_sender(&safe, "anyone@news.example"));
        assert!(!is_safe_image_sender(&safe, "other@example.com"));
        assert!(!is_safe_image_sender(&safe, "anyone@sub.news.example"));
    }

    #[test]
    fn probe_account_or_host_change_without_password_clears_old_secret() {
        let stored = AccountSettings {
            email: "old@example.com".into(),
            username: "old@example.com".into(),
            password: "secret".into(),
            imap_host: "imap.old.example".into(),
            smtp_host: "smtp.old.example".into(),
            ..AccountSettings::default()
        };
        // Preset switch: new account + hosts, password field left blank.
        // The old password must not be presented to the new server.
        let update: SettingsUpdate = serde_json::from_str(
            r#"{"email":"new@other.example","username":"new@other.example","password":"","imapHost":"imap.other.example","smtpHost":"smtp.other.example"}"#,
        ).unwrap();
        let next = stored.apply_update(&update).unwrap();
        assert_eq!(next.password, "", "old password must not carry to new account/host");
        // Same account, unrelated change: blank keeps the secret.
        let update: SettingsUpdate = serde_json::from_str(r#"{"syncLimit":50}"#).unwrap();
        assert_eq!(stored.apply_update(&update).unwrap().password, "secret");
    }

    #[test]
    fn explicit_values_still_replace_and_blank_password_keeps_secret() {
        let update: SettingsUpdate = serde_json::from_str(
            r#"{"password":"","imapPort":993,"autoSync":true,"imapFolders":[]}"#,
        )
        .unwrap();
        let next = stored().apply_update(&update).unwrap();
        assert_eq!(next.password, "secret");
        assert_eq!(next.imap_port, 993);
        assert!(next.auto_sync);
        assert!(next.imap_folders.is_empty());
    }

    #[test]
    fn invalid_security_and_zero_port_are_errors_not_silent_defaults() {
        for json in [
            r#"{"imapSecurity":"bogus"}"#,
            r#"{"smtpSecurity":""}"#,
            r#"{"imapPort":0}"#,
            r#"{"smtpPort":0}"#,
            r#"{"email":"not-an-address"}"#,
            r#"{"email":"a@@example.com"}"#,
            r#"{"email":"a@example.com\r\nBcc: x@y.z"}"#,
        ] {
            let update: SettingsUpdate = serde_json::from_str(json).unwrap();
            assert!(stored().apply_update(&update).is_err(), "{json}");
        }
        // Known aliases still normalize instead of erroring.
        let update: SettingsUpdate =
            serde_json::from_str(r#"{"imapSecurity":"SSL"}"#).unwrap();
        assert_eq!(stored().apply_update(&update).unwrap().imap_security, "tls");
    }

    #[test]
    fn email_address_validation() {
        assert!(is_valid_email_address("ming.wang+tag@example.co.jp"));
        assert!(!is_valid_email_address("@example.com"));
        assert!(!is_valid_email_address("ming@"));
        assert!(!is_valid_email_address("ming@@example.com"));
        assert!(!is_valid_email_address("ming wang@example.com"));
        assert!(!is_valid_email_address("ming@example.com\n"));
    }

    #[test]
    fn imap_folders_capped_and_deduped_linearly() {
        let many: Vec<String> = (0..5000).map(|i| format!("Folder{i}")).collect();
        let update = SettingsUpdate { imap_folders: Some(many), ..Default::default() };
        assert!(stored().apply_update(&update).is_err());
        let long = SettingsUpdate {
            imap_folders: Some(vec!["x".repeat(MAX_FOLDER_NAME_CHARS + 1)]),
            ..Default::default()
        };
        assert!(stored().apply_update(&long).is_err());
        // A corrupt/hostile stored file is capped by normalized() instead.
        let mut s = stored();
        s.imap_folders = (0..5000).map(|i| format!("Folder{i}")).collect();
        s.imap_folders.push("INBOX".into());
        s.imap_folders.push("inbox".into());
        let s = s.normalized();
        assert!(s.imap_folders.len() <= MAX_IMAP_FOLDERS);
        assert!(s.sync_folders().len() <= MAX_IMAP_FOLDERS);
        // Dedupe keeps folder_names_equal semantics (INBOX case-insensitive,
        // other folders exact).
        let mut s = stored();
        s.imap_folders = vec!["INBOX".into(), "inbox".into(), "Foo".into(), "foo".into()];
        assert_eq!(s.normalized().imap_folders.len(), 3);
        // account_key identity changes with host/port/login/security.
        let base = stored().account_key();
        let mut other = stored();
        other.imap_port = 1143;
        assert_ne!(base, other.account_key());
    }

    #[test]
    fn probe_invalid_host_sync_limit_and_unknown_field() {
        for json in [
            r#"{"syncLimit":0}"#,
            r#"{"imapHost":"imap.example.com:993"}"#,
            r#"{"imapHost":"https://imap.example.com"}"#,
            r#"{"smtpHost":"smtp example.com"}"#,
            r#"{"email":"a..b@example.com"}"#,
            r#"{"email":"a@exa_mple.com"}"#,
        ] {
            let update: SettingsUpdate = serde_json::from_str(json).unwrap();
            assert!(stored().apply_update(&update).is_err(), "{json}");
        }
        assert!(serde_json::from_str::<SettingsUpdate>(r#"{"imapHostt":"x"}"#).is_err());
    }

    #[test]
    fn poll_interval_defaults_options_and_validation() {
        // Old settings files (no field) keep the historical 120s.
        let old: AccountSettings =
            serde_json::from_str(r#"{"email":"ming@example.com"}"#).unwrap();
        assert_eq!(old.poll_interval_secs, DEFAULT_POLL_INTERVAL_SECS);
        assert_eq!(old.poll_interval(), std::time::Duration::from_secs(120));
        // Every offered option round-trips through an update + public view.
        for secs in POLL_INTERVAL_OPTIONS_SECS {
            let update: SettingsUpdate =
                serde_json::from_str(&format!(r#"{{"pollIntervalSeconds":{secs}}}"#)).unwrap();
            let next = stored().apply_update(&update).unwrap();
            assert_eq!(next.poll_interval_secs, secs);
            let public = serde_json::to_value(PublicSettings::from(&next)).unwrap();
            assert_eq!(public["pollIntervalSeconds"], secs);
            assert!(next.validate().is_ok());
        }
        // Absent field keeps the stored value (partial update).
        let update: SettingsUpdate = serde_json::from_str(r#"{"syncLimit":50}"#).unwrap();
        assert_eq!(stored().apply_update(&update).unwrap().poll_interval_secs, 300);
        // Off-list values are an error on update, never silently stored:
        // 1s would hammer the server, 99999 would look like sync is dead.
        for json in [
            r#"{"pollIntervalSeconds":0}"#,
            r#"{"pollIntervalSeconds":1}"#,
            r#"{"pollIntervalSeconds":45}"#,
            r#"{"pollIntervalSeconds":99999}"#,
        ] {
            let update: SettingsUpdate = serde_json::from_str(json).unwrap();
            assert!(stored().apply_update(&update).is_err(), "{json}");
        }
        // A hand-edited stored value normalizes back to the default.
        let mut bad = stored();
        bad.poll_interval_secs = 45;
        assert_eq!(
            bad.clone().normalized().poll_interval_secs,
            DEFAULT_POLL_INTERVAL_SECS
        );
        assert!(bad.validate().is_err());
        // Persisted form uses the API key name and is a known key (not
        // preserved-as-unknown in `extra`).
        let stored_json = serde_json::to_value(stored()).unwrap();
        assert_eq!(stored_json["pollIntervalSeconds"], 300);
        assert!(KNOWN_SETTINGS_KEYS.contains(&"pollIntervalSeconds"));
    }

    #[test]
    fn microsoft365_host_pair_is_rejected_but_personal_outlook_is_not() {
        let update: SettingsUpdate = serde_json::from_str(
            r#"{"imapHost":"outlook.office365.com","smtpHost":"smtp.office365.com","authMode":"password"}"#,
        )
        .unwrap();
        let err = stored().apply_update(&update).unwrap_err();
        assert!(err.contains("Microsoft 365"), "{err}");

        // Case/whitespace variants cannot bypass the guard.
        let update: SettingsUpdate = serde_json::from_str(
            r#"{"imapHost":" OUTLOOK.Office365.com ","smtpHost":"SMTP.Office365.com"}"#,
        )
        .unwrap();
        assert!(stored().apply_update(&update).is_err());

        // Personal Outlook/Hotmail: same IMAP host, different SMTP host.
        let update: SettingsUpdate = serde_json::from_str(
            r#"{"imapHost":"outlook.office365.com","smtpHost":"smtp-mail.outlook.com","authMode":"microsoftOAuth2"}"#,
        )
        .unwrap();
        assert!(stored().apply_update(&update).is_ok());
        assert!(is_microsoft365_hosts(
            "outlook.office365.com",
            "smtp.office365.com"
        ));
        assert!(!is_microsoft365_hosts(
            "outlook.office365.com",
            "smtp-mail.outlook.com"
        ));
    }

    #[test]
    fn oauth_credential_readiness_and_token_invalidation() {
        let mut s = stored();
        assert!(s.credential_ready(), "password mode with password");
        s.auth_mode = "microsoftOAuth2".into();
        assert!(!s.credential_ready(), "no client id / token yet");
        assert!(s.credential_missing_message().contains("client"));
        s.microsoft_client_id = "abc-123".into();
        assert!(!s.credential_ready());
        assert!(s.credential_missing_message().contains("使用 Microsoft 帳號登入"));
        s.microsoft_refresh_token = "refresh".into();
        assert!(s.credential_ready());
        s.microsoft_needs_relogin = true;
        assert!(!s.credential_ready());
        assert!(s.credential_missing_message().contains("重新使用 Microsoft 帳號登入"));
        s.microsoft_needs_relogin = false;
        // Public view never carries tokens.
        let public = serde_json::to_string(&PublicSettings::from(&s)).unwrap();
        assert!(!public.contains("refresh"), "{public}");
        assert!(public.contains("\"microsoftConnected\":true"));
        // Changing client ID or email drops the stored grant.
        let update: SettingsUpdate =
            serde_json::from_str(r#"{"microsoftClientId":"other-456"}"#).unwrap();
        let next = s.apply_update(&update).unwrap();
        assert!(next.microsoft_refresh_token.is_empty());
        let update: SettingsUpdate =
            serde_json::from_str(r#"{"email":"new@example.com"}"#).unwrap();
        assert!(s.apply_update(&update).unwrap().microsoft_refresh_token.is_empty());
        // Unrelated update keeps the grant; bogus auth mode is an error.
        let update: SettingsUpdate = serde_json::from_str(r#"{"name":"小明"}"#).unwrap();
        assert_eq!(s.apply_update(&update).unwrap().microsoft_refresh_token, "refresh");
        let update: SettingsUpdate =
            serde_json::from_str(r#"{"authMode":"bogus"}"#).unwrap();
        assert!(s.apply_update(&update).is_err());
    }
}
