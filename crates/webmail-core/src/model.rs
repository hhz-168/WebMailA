use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

pub const ACCOUNT_NAME: &str = "Alex Lin";
pub const ACCOUNT_EMAIL: &str = "alex.lin@webmaila.app";

/// Folder ids understood by the core. `starred` and `all` are virtual views.
pub const FOLDERS: &[&str] = &["inbox", "starred", "sent", "drafts", "archive", "junk", "trash"];

/// Built-in label presets seeded on first run: id, display name, color.
/// After seeding, labels are user-owned objects (create / rename / recolor /
/// delete) persisted in the index; this constant is only the initial set
/// and the migration source for vaults created before custom labels.
pub const LABELS: &[(&str, &str, &str)] = &[
    ("work", "工作", "#1E5B48"),
    ("design", "設計", "#F26B3A"),
    ("finance", "財務", "#C4952B"),
    ("travel", "旅遊", "#3E7CB1"),
    ("updates", "通知", "#8B6FB0"),
];

/// A user-defined label. Emails store the stable `id` in front matter, so
/// renaming or recoloring never rewrites mail files. Reserved for future
/// nesting / auto-rules: add optional fields with serde defaults.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct LabelDef {
    pub id: String,
    pub name: String,
    pub color: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LabelRequest {
    pub name: String,
    #[serde(default)]
    pub color: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LabelDeleteResult {
    pub id: String,
    /// Messages that had the label removed (mail itself is never deleted).
    pub affected_emails: usize,
    pub affected_threads: usize,
}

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


/// One attendee of a calendar invite (iCalendar ATTENDEE).
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CalendarAttendee {
    #[serde(default)]
    pub name: String,
    pub email: String,
    /// NEEDS-ACTION | ACCEPTED | TENTATIVE | DECLINED | DELEGATED (upper-case, as sent)
    #[serde(default)]
    pub partstat: String,
    /// REQ-PARTICIPANT | OPT-PARTICIPANT | CHAIR | NON-PARTICIPANT
    #[serde(default)]
    pub role: String,
}

/// Structured calendar invite parsed from a text/calendar part or .ics
/// attachment at sync time. The original .ics is also kept as an attachment.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CalendarInvite {
    pub uid: String,
    /// REQUEST | CANCEL | REPLY | PUBLISH (upper-case; empty when unknown)
    #[serde(default)]
    pub method: String,
    #[serde(default)]
    pub sequence: u32,
    #[serde(default)]
    pub summary: String,
    /// ISO date (all-day) or naive/UTC ISO datetime, e.g. 2026-12-25T10:00:00
    /// with `timezone` naming the zone, or ...Z for UTC.
    #[serde(default)]
    pub dtstart: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dtend: Option<String>,
    /// Original DTSTART/DTEND property lines, echoed verbatim in RSVP replies.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dtstart_raw: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dtend_raw: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timezone: Option<String>,
    #[serde(default)]
    pub all_day: bool,
    #[serde(default)]
    pub location: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub organizer: Option<Contact>,
    #[serde(default)]
    pub attendees: Vec<CalendarAttendee>,
    #[serde(default)]
    pub description: String,
    /// CONFIRMED | TENTATIVE | CANCELLED (upper-case, as sent)
    #[serde(default)]
    pub status: String,
    /// RRULE value kept verbatim (not expanded).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rrule: Option<String>,
    /// Local RSVP state: accepted | tentative | declined (set after replying).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rsvp: Option<String>,
    /// True when a newer SEQUENCE for the same UID has been imported.
    #[serde(default)]
    pub superseded: bool,
}

/// One method result inside Authentication-Results (dkim/spf/dmarc).
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AuthMethodResult {
    /// pass | fail | softfail | neutral | none | temperror | permerror | ...
    pub result: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub domain: Option<String>,
}

/// Authentication evidence recorded at sync time. `source` distinguishes the
/// receiving server's verdict ("server", from Authentication-Results) from a
/// future local cryptographic verification ("local-verify"). When the server
/// gave no verdict but the message carries a DKIM-Signature, only
/// `dkim_signed`/`dkim_domain` are set — that is NOT a pass.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AuthResults {
    #[serde(default = "default_auth_source")]
    pub source: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dkim: Option<AuthMethodResult>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spf: Option<AuthMethodResult>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dmarc: Option<AuthMethodResult>,
    /// Authentication-Results header value(s) verbatim, for the detail view.
    #[serde(default)]
    pub raw: String,
    #[serde(default)]
    pub dkim_signed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dkim_domain: Option<String>,
}

fn default_auth_source() -> String {
    "server".to_string()
}

/// One server-side location of a synced message. The same message can live
/// in several IMAP folders at once (Gmail-style labels / All Mail); the
/// vault keeps ONE local copy and records every known location so folder
/// views, moves and .eml re-fetch stay correct.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ImapLocation {
    /// Server folder name exactly as returned by LIST (wire form).
    pub folder: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub uid: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub uid_validity: Option<u32>,
}

/// A server folder discovered via IMAP LIST, persisted in the index so the
/// sidebar can show custom folders without a live connection.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ServerFolderDef {
    /// Server folder name (wire form, used for SELECT/MOVE).
    pub name: String,
    /// Human-readable name (modified UTF-7 decoded).
    pub display_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delimiter: Option<String>,
    /// sent | drafts | trash | junk | archive | all | flagged (SPECIAL-USE
    /// attribute, or guessed from a conventional name when unsupported).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub special_use: Option<String>,
    /// Local view id this folder maps to: inbox/sent/drafts/archive/junk/
    /// trash, or `imap:<server name>` for custom folders.
    pub local_id: String,
    /// False for \Noselect hierarchy nodes (expandable, not a mailbox).
    /// Defaults true so indexes written before this field still load.
    #[serde(default = "default_true")]
    pub selectable: bool,
}

fn default_true() -> bool {
    true
}

/// Map a server folder to its local view id.
pub fn local_folder_id(server_name: &str, special_use: Option<&str>) -> String {
    if server_name.eq_ignore_ascii_case("INBOX") {
        return "inbox".to_string();
    }
    match special_use {
        Some("sent") => "sent".to_string(),
        Some("drafts") => "drafts".to_string(),
        Some("trash") => "trash".to_string(),
        Some("junk") => "junk".to_string(),
        Some("archive") => "archive".to_string(),
        // Custom id uses the decoded (display) name so the UI and stored
        // mail agree whether the server speaks modified UTF-7 or UTF-8.
        _ => format!("imap:{}", decode_modified_utf7(server_name)),
    }
}


/// Decode IMAP modified UTF-7 (RFC 3501 §5.1.3) for display. Servers with
/// UTF8=ACCEPT may return raw UTF-8 instead; that passes through unchanged.
pub fn decode_modified_utf7(input: &str) -> String {
    if !input.contains('&') {
        return input.to_string();
    }
    let mut out = String::new();
    let mut chars = input.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch != '&' {
            out.push(ch);
            continue;
        }
        let mut encoded = String::new();
        let mut terminated = false;
        for next in chars.by_ref() {
            if next == '-' {
                terminated = true;
                break;
            }
            encoded.push(next);
        }
        if !terminated {
            out.push('&');
            out.push_str(&encoded);
            break;
        }
        if encoded.is_empty() {
            out.push('&');
            continue;
        }
        let b64 = encoded.replace(',', "/");
        match base64_decode(&b64) {
            Some(bytes) if bytes.len() % 2 == 0 => {
                let units: Vec<u16> = bytes
                    .chunks_exact(2)
                    .map(|c| u16::from_be_bytes([c[0], c[1]]))
                    .collect();
                match String::from_utf16(&units) {
                    Ok(decoded) => out.push_str(&decoded),
                    Err(_) => {
                        out.push('&');
                        out.push_str(&encoded);
                        out.push('-');
                    }
                }
            }
            _ => {
                out.push('&');
                out.push_str(&encoded);
                out.push('-');
            }
        }
    }
    out
}

fn base64_decode(input: &str) -> Option<Vec<u8>> {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut values = Vec::with_capacity(input.len());
    for ch in input.bytes() {
        if ch == b'=' {
            break;
        }
        values.push(TABLE.iter().position(|&c| c == ch)? as u32);
    }
    let mut out = Vec::new();
    for chunk in values.chunks(4) {
        let mut acc: u32 = 0;
        for (i, v) in chunk.iter().enumerate() {
            acc |= v << (18 - 6 * i);
        }
        out.push((acc >> 16) as u8);
        if chunk.len() > 2 {
            out.push((acc >> 8) as u8);
        }
        if chunk.len() > 3 {
            out.push(acc as u8);
        }
    }
    Some(out)
}

/// Folder-name equality across encodings: the same folder may be recorded
/// as modified UTF-7 (LIST without UTF8=ACCEPT) or raw UTF-8 (user-typed
/// settings, UTF8=ACCEPT servers).
pub fn folder_names_equal(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
        || decode_modified_utf7(a).eq_ignore_ascii_case(&decode_modified_utf7(b))
}

/// True for local view ids that represent a custom server folder.
pub fn is_custom_folder_id(id: &str) -> bool {
    id.starts_with("imap:")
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
    /// IMAP UID on the source server (synced mail only); with `uid_validity` and
    /// `imap_folder` this pinpoints the original message for a later .eml re-fetch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub imap_uid: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub uid_validity: Option<u32>,
    /// Source IMAP folder the message was synced from (e.g. "INBOX").
    /// Mirrors the primary entry of `imap_locations` for older readers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub imap_folder: Option<String>,
    /// Every known server location of this message (multi-folder sync).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub imap_locations: Vec<ImapLocation>,
    /// The message disappeared from every synced server folder (moved to an
    /// unsynced folder or permanently deleted elsewhere). The local copy is
    /// kept — it may be the only one left — and flagged instead of deleted.
    #[serde(default, skip_serializing_if = "is_false")]
    pub remote_deleted: bool,
    /// SHA-256 (hex) of the raw RFC 822 bytes as fetched, for re-fetch verification.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_sha256: Option<String>,
    /// Size in bytes of the raw RFC 822 message as fetched.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_size: Option<u64>,
    /// Calendar invite parsed at sync time (text/calendar or .ics part).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub calendar: Option<CalendarInvite>,
    /// DKIM/SPF/DMARC evidence recorded at sync time.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auth: Option<AuthResults>,
    #[serde(default)]
    pub body_md: String,
}

fn is_false(value: &bool) -> bool {
    !*value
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
    /// First few attachments only (list chips); full list lives in ThreadDetail.
    pub attachments: Vec<Attachment>,
    /// Total attachment count across the thread (attachments above is capped).
    #[serde(default)]
    pub attachment_count: usize,
    pub cover: Option<String>,
    pub category: String,
    /// All message ids in this conversation (used for bulk actions).
    pub email_ids: Vec<String>,
    /// True when the latest matching message lives in Drafts.
    pub draft: bool,
    pub unread: bool,
}

/// One page of thread summaries for the virtualized list. `next_cursor` is an
/// opaque position in the current sort order; pass it back to fetch the next
/// page without duplicates or gaps even when new mail arrives at the top.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadPage {
    pub threads: Vec<ThreadSummary>,
    pub total: usize,
    pub next_cursor: Option<String>,
    pub has_more: bool,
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
    /// Display name for custom server folders (leaf name for the sidebar).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Full server folder name for custom folders (tooltip / path).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub imap_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub special_use: Option<String>,
    /// True when this is a custom IMAP server folder (`imap:<name>` id).
    #[serde(default, skip_serializing_if = "is_false")]
    pub custom: bool,
    /// Hierarchy delimiter for custom folders ("/" or "."), so the
    /// sidebar can render the server folder tree.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delimiter: Option<String>,
    /// False for \Noselect / unsynced intermediate nodes: shown in the
    /// tree for hierarchy, but clicking only expands/collapses.
    #[serde(default = "default_true", skip_serializing_if = "is_true")]
    pub selectable: bool,
}

fn is_true(v: &bool) -> bool {
    *v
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
    /// Messages whose move/delete was also applied on the IMAP server.
    #[serde(default)]
    pub server_moved: usize,
    /// Per-message server failures; those messages were left unchanged
    /// locally as well (no pretending the move succeeded).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub errors: Vec<String>,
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
