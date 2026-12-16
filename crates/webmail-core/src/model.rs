use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

pub const ACCOUNT_NAME: &str = "Alex Lin";
pub const ACCOUNT_EMAIL: &str = "alex.lin@webmaila.app";

/// Folder ids understood by the core. `starred` and `all` are virtual views.
pub const FOLDERS: &[&str] = &["inbox", "starred", "sent", "drafts", "archive", "junk", "trash"];

/// Label catalog: id, display name, color.
pub const LABELS: &[(&str, &str, &str)] = &[
    ("work", "工作", "#1E5B48"),
    ("design", "設計", "#F26B3A"),
    ("finance", "財務", "#C4952B"),
    ("travel", "旅遊", "#3E7CB1"),
    ("updates", "通知", "#8B6FB0"),
];

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Contact {
    pub name: String,
    pub email: String,
}

impl Contact {
    pub fn new(name: impl Into<String>, email: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            email: email.into(),
        }
    }

    pub fn formatted(&self) -> String {
        if self.name.trim().is_empty() {
            self.email.clone()
        } else if self.email.trim().is_empty() {
            self.name.clone()
        } else {
            format!("{} <{}>", self.name, self.email)
        }
    }

    pub fn is_me(&self) -> bool {
        self.email.eq_ignore_ascii_case(ACCOUNT_EMAIL)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Attachment {
    pub id: String,
    pub name: String,
    pub mime: String,
    pub size: u64,
    /// doc | sheet | slide | pdf | image | text | csv | archive | other
    pub kind: String,
    pub office: bool,
}

/// Response returned after an attachment / inline image is uploaded while composing.
/// The same `id` is later reused as the final attachment id when a draft is saved or the
/// message is sent, so staged uploads and committed attachments share one stable key.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UploadInfo {
    pub id: String,
    pub name: String,
    pub mime: String,
    pub size: u64,
    pub kind: String,
    pub office: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Email {
    pub id: String,
    pub thread_id: String,
    pub folder: String,
    pub from: Contact,
    #[serde(default)]
    pub to: Vec<Contact>,
    #[serde(default)]
    pub cc: Vec<Contact>,
    #[serde(default)]
    pub bcc: Vec<Contact>,
    pub subject: String,
    #[serde(default)]
    pub snippet: String,
    pub date: DateTime<Utc>,
    #[serde(default)]
    pub read: bool,
    #[serde(default)]
    pub starred: bool,
    #[serde(default)]
    pub important: bool,
    #[serde(default)]
    pub labels: Vec<String>,
    #[serde(default)]
    pub attachments: Vec<Attachment>,
    /// primary | updates | social
    #[serde(default = "default_category")]
    pub category: String,
    /// Media artwork key shown on grid cards and inside the message body.
    #[serde(default)]
    pub cover: Option<String>,
    /// RFC 5322 Message-ID header (for mail synced from an IMAP server).
    #[serde(default)]
    pub message_id: Option<String>,
    #[serde(default)]
    pub body_md: String,
}

fn default_category() -> String {
    "primary".to_string()
}

impl Email {
    pub fn is_editable_folder(&self) -> bool {
        self.folder == "drafts"
    }

    /// Thread-level subject: strip common reply / forward prefixes.
    pub fn base_subject(&self) -> String {
        normalize_subject(&self.subject)
    }
}

/// Remove leading Re:/Fwd:/Fw: prefixes (ASCII and full-width colons).
pub fn normalize_subject(subject: &str) -> String {
    let mut s = subject.trim();
    loop {
        let lower = s.to_lowercase();
        let mut stripped = false;
        for prefix in ["re:", "re：", "fwd:", "fwd：", "fw:", "fw：", "回覆:", "回覆：", "轉寄:", "轉寄："] {
            if lower.starts_with(prefix) {
                s = s[prefix.len()..].trim_start();
                stripped = true;
                break;
            }
        }
        if !stripped {
            break;
        }
    }
    if s.is_empty() {
        subject.trim().to_string()
    } else {
        s.to_string()
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadSummary {
    pub id: String,
    pub subject: String,
    pub latest_date: DateTime<Utc>,
    pub latest_email_id: String,
    pub latest_folder: String,
    pub from: Contact,
    pub to: Vec<Contact>,
    /// Unique participants (sender + recipients), for the avatar stack.
    pub participants: Vec<Contact>,
    pub snippet: String,
    /// Number of messages in the whole conversation.
    pub message_count: usize,
    /// Unread messages among the messages matching the current view.
    pub unread_count: usize,
    pub starred: bool,
    pub important: bool,
    pub has_attachments: bool,
    pub labels: Vec<String>,
    pub attachments: Vec<Attachment>,
    pub cover: Option<String>,
    pub category: String,
    /// All message ids in this conversation (used for bulk actions).
    pub email_ids: Vec<String>,
    /// True when the latest matching message lives in Drafts.
    pub draft: bool,
    pub unread: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadDetail {
    pub id: String,
    pub subject: String,
    pub messages: Vec<Email>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FolderInfo {
    pub id: String,
    pub unread: u64,
    pub total: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LabelInfo {
    pub id: String,
    pub name: String,
    pub color: String,
    pub total: u64,
    pub unread: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppInfo {
    pub version: String,
    pub vault_dir: String,
    pub onlyoffice_enabled: bool,
    pub onlyoffice_public_url: Option<String>,
    /// True when an IMAP server is configured for inbox sync.
    pub imap_configured: bool,
    /// True when an SMTP server is configured for outgoing mail.
    pub smtp_configured: bool,
    /// True while the vault is filled with the bundled demo mailbox.
    pub demo: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Bootstrap {
    pub account: Contact,
    pub folders: Vec<FolderInfo>,
    pub labels: Vec<LabelInfo>,
    pub contacts: Vec<Contact>,
    pub app: AppInfo,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BulkResult {
    pub updated: usize,
    pub deleted: Vec<String>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SendRequest {
    #[serde(default)]
    pub to: Vec<String>,
    #[serde(default)]
    pub cc: Vec<String>,
    #[serde(default)]
    pub bcc: Vec<String>,
    #[serde(default)]
    pub subject: String,
    #[serde(default)]
    pub body_md: String,
    #[serde(default)]
    pub reply_to_thread_id: Option<String>,
    #[serde(default)]
    pub reply_to_email_id: Option<String>,
    #[serde(default)]
    pub draft_id: Option<String>,
    /// Upload ids staged via `POST /api/uploads` plus ids of attachments kept from a draft.
    /// `None` falls back to the existing draft attachments for backwards compatibility.
    #[serde(default)]
    pub attachment_ids: Option<Vec<String>>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DraftRequest {
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub to: Vec<String>,
    #[serde(default)]
    pub cc: Vec<String>,
    #[serde(default)]
    pub bcc: Vec<String>,
    #[serde(default)]
    pub subject: String,
    #[serde(default)]
    pub body_md: String,
    #[serde(default)]
    pub reply_to_thread_id: Option<String>,
    /// Upload ids staged via `POST /api/uploads` plus ids of attachments kept from a draft.
    #[serde(default)]
    pub attachment_ids: Option<Vec<String>>,
}
