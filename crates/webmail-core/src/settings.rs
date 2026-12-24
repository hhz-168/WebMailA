//! Mail account settings: IMAP / SMTP server configuration persisted inside the data directory.

use crate::model::{ACCOUNT_EMAIL, ACCOUNT_NAME};
use serde::{Deserialize, Serialize};

pub const DEFAULT_IMAP_PORT: u16 = 993;
pub const DEFAULT_SMTP_PORT: u16 = 465;
pub const DEFAULT_IMAP_FOLDER: &str = "INBOX";
pub const DEFAULT_SYNC_LIMIT: u32 = 100;
pub const MAX_SYNC_LIMIT: u32 = 1000;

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
    pub smtp_host: String,
    pub smtp_port: u16,
    /// tls | starttls | none
    pub smtp_security: String,
}

impl Default for AccountSettings {
    fn default() -> Self {
        Self {
            name: ACCOUNT_NAME.to_string(),
            email: ACCOUNT_EMAIL.to_string(),
            username: ACCOUNT_EMAIL.to_string(),
            password: String::new(),
            imap_host: String::new(),
            imap_port: DEFAULT_IMAP_PORT,
            imap_security: "tls".to_string(),
            imap_folder: DEFAULT_IMAP_FOLDER.to_string(),
            imap_folders: Vec::new(),
            sync_limit: DEFAULT_SYNC_LIMIT,
            auto_sync: true,
            smtp_host: String::new(),
            smtp_port: DEFAULT_SMTP_PORT,
            smtp_security: "tls".to_string(),
        }
    }
}

impl AccountSettings {
    pub fn imap_configured(&self) -> bool {
        !self.imap_host.trim().is_empty() && !self.login_username().is_empty()
    }

    pub fn smtp_configured(&self) -> bool {
        !self.smtp_host.trim().is_empty() && !self.login_username().is_empty()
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
        for name in &self.imap_folders {
            let name = name.trim();
            if !name.is_empty() && !folders.iter().any(|f| f.eq_ignore_ascii_case(name)) {
                folders.push(name.to_string());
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
        self.imap_security = normalize_security(&self.imap_security, "tls");
        self.smtp_security = normalize_security(&self.smtp_security, "tls");
        if self.imap_folder.is_empty() {
            self.imap_folder = DEFAULT_IMAP_FOLDER.to_string();
        }
        let mut seen: Vec<String> = Vec::new();
        self.imap_folders.retain(|name| {
            let name = name.trim().to_string();
            if name.is_empty() || seen.iter().any(|f| f.eq_ignore_ascii_case(&name)) {
                false
            } else {
                seen.push(name);
                true
            }
        });
        self.imap_folders = seen;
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
        self
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.email.trim().is_empty() || !self.email.contains('@') {
            return Err("請填寫有效的電子郵件地址".to_string());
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
        Ok(())
    }

    /// Apply a form submission on top of the stored settings. A blank password keeps the
    /// previously stored secret (the UI never receives it back).
    pub fn apply_update(&self, update: &SettingsUpdate) -> Self {
        let mut next = self.clone();
        next.name = update.name.clone();
        next.email = update.email.clone();
        next.username = update.username.clone();
        if !update.password.is_empty() {
            next.password = update.password.clone();
        }
        next.imap_host = update.imap_host.clone();
        next.imap_port = update.imap_port;
        next.imap_security = update.imap_security.clone();
        next.imap_folder = update.imap_folder.clone();
        // An empty list from an older client means "keep the legacy single
        // folder" — normalized() + sync_folders() handle the fallback.
        next.imap_folders = update.imap_folders.clone();
        next.sync_limit = update.sync_limit;
        next.auto_sync = update.auto_sync;
        next.smtp_host = update.smtp_host.clone();
        next.smtp_port = update.smtp_port;
        next.smtp_security = update.smtp_security.clone();
        next.normalized()
    }
}

fn default_auto_sync() -> bool {
    true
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
    pub smtp_host: String,
    pub smtp_port: u16,
    pub smtp_security: String,
    pub imap_configured: bool,
    pub smtp_configured: bool,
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
            smtp_host: s.smtp_host.clone(),
            smtp_port: s.smtp_port,
            smtp_security: s.smtp_security.clone(),
            imap_configured: s.imap_configured(),
            smtp_configured: s.smtp_configured(),
        }
    }
}

/// Form payload accepted by PUT /api/settings and POST /api/settings/test.
#[derive(Clone, Debug, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct SettingsUpdate {
    pub name: String,
    pub email: String,
    pub username: String,
    pub password: String,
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
    #[serde(default = "default_auto_sync")]
    pub auto_sync: bool,
    pub smtp_host: String,
    pub smtp_port: u16,
    pub smtp_security: String,
}

impl Default for SettingsUpdate {
    fn default() -> Self {
        let base = AccountSettings::default();
        Self {
            name: base.name,
            email: base.email,
            username: base.username,
            password: String::new(),
            imap_host: base.imap_host,
            imap_port: base.imap_port,
            imap_security: base.imap_security,
            imap_folder: base.imap_folder,
            imap_folders: base.imap_folders,
            sync_limit: base.sync_limit,
            auto_sync: base.auto_sync,
            smtp_host: base.smtp_host,
            smtp_port: base.smtp_port,
            smtp_security: base.smtp_security,
        }
    }
}
