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
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub color: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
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
    /// Set when the local change succeeded but writing the keyword change
    /// back to the IMAP server failed; the op stays queued for retry.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sync_error: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Contact {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub email: String,
}

impl Default for Contact {
    fn default() -> Self {
        Self { name: String::new(), email: String::new() }
    }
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
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub mime: String,
    #[serde(default)]
    pub size: u64,
    /// doc | sheet | slide | pdf | image | text | csv | archive | other
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub office: bool,
    /// MIME Content-ID for inline parts referenced as `cid:` from
    /// the HTML body; lets import rewrite those references to this
    /// attachment's local URL. `None` for ordinary file attachments
    /// and mail imported before this field existed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_id: Option<String>,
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
    #[serde(default)]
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
    #[serde(default)]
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
    /// Zone `dtstart` is expressed in (IANA name when recognised; a
    /// Windows TZID is mapped to IANA at parse time, an unrecognised
    /// TZID is kept verbatim so the UI can name it instead of guessing).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timezone: Option<String>,
    /// Zone `dtend` is expressed in, when DTEND carried its own TZID
    /// (it may differ from DTSTART's). `None` on invites stored before
    /// this field existed: readers then fall back to `timezone`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dtend_timezone: Option<String>,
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
    #[serde(default)]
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
    #[serde(default)]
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
    #[serde(default)]
    pub name: String,
    /// Human-readable name (modified UTF-7 decoded).
    #[serde(default)]
    pub display_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delimiter: Option<String>,
    /// sent | drafts | trash | junk | archive | all | flagged (SPECIAL-USE
    /// attribute, or guessed from a conventional name when unsupported).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub special_use: Option<String>,
    /// True when `special_use` came from a real RFC 6154 LIST attribute
    /// (not a name guess). Attribute folders win special-use conflicts
    /// against guessed ones (e.g. `Deleted Items \Trash` beats a
    /// guessed `[Gmail]/Trash`). Old indexes default to false and are
    /// refreshed on the next discovery/sync.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub special_use_from_attributes: bool,
    /// Local view id this folder maps to: inbox/sent/drafts/archive/junk/
    /// trash, or `imap:<server name>` for custom folders.
    #[serde(default)]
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

/// Encode a display folder name to IMAP modified UTF-7 (RFC 3501 §5.1.3)
/// for CREATE/RENAME/MOVE. Printable ASCII passes through (so hierarchy
/// delimiters stay intact), `&` becomes `&-`, and runs of other characters
/// become `&<base64 of UTF-16BE, ',' for '/'>-` without padding.
pub fn encode_modified_utf7(input: &str) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+,";
    let mut out = String::new();
    let mut run: Vec<u16> = Vec::new();
    let flush = |out: &mut String, run: &mut Vec<u16>| {
        if run.is_empty() {
            return;
        }
        let bytes: Vec<u8> = run.iter().flat_map(|u| u.to_be_bytes()).collect();
        out.push('&');
        for chunk in bytes.chunks(3) {
            let mut acc: u32 = 0;
            for (i, b) in chunk.iter().enumerate() {
                acc |= (*b as u32) << (16 - 8 * i);
            }
            let chars = match chunk.len() {
                1 => 2,
                2 => 3,
                _ => 4,
            };
            for i in 0..chars {
                out.push(TABLE[((acc >> (18 - 6 * i)) & 0x3f) as usize] as char);
            }
        }
        out.push('-');
        run.clear();
    };
    for ch in input.chars() {
        if ch == '&' {
            flush(&mut out, &mut run);
            out.push_str("&-");
        } else if (' '..='~').contains(&ch) {
            flush(&mut out, &mut run);
            out.push(ch);
        } else {
            let mut buf = [0u16; 2];
            run.extend_from_slice(ch.encode_utf16(&mut buf));
        }
    }
    flush(&mut out, &mut run);
    out
}

/// True when `path` equals `ancestor` or lives under it (display names,
/// delimiter-aware so 專案2 is not under 專案). Segment comparison is
/// exact except for `INBOX` (see [`folder_names_equal`]): servers may
/// hold distinct folders differing only by case (`Foo` vs `foo`), and a
/// case-insensitive subtree match could rename/delete the wrong one.
pub fn path_is_in_subtree(path: &str, ancestor: &str, delimiter: &str) -> bool {
    if delimiter.is_empty() {
        return folder_names_equal(path, ancestor);
    }
    let path_segments: Vec<&str> = path.split(delimiter).collect();
    let ancestor_segments: Vec<&str> = ancestor.split(delimiter).collect();
    ancestor_segments.len() <= path_segments.len()
        && ancestor_segments
            .iter()
            .zip(path_segments.iter())
            .all(|(a, p)| folder_names_equal(a, p))
}

/// Rewrite a display path prefix (folder rename/move): `專案/曜星/2027`
/// under old `專案/曜星` renamed to `客戶/曜星` becomes `客戶/曜星/2027`.
/// Returns None when `path` is outside the renamed subtree.
pub fn rewrite_path_prefix(
    path: &str,
    old_prefix: &str,
    new_prefix: &str,
    delimiter: &str,
) -> Option<String> {
    if !path_is_in_subtree(path, old_prefix, delimiter) {
        return None;
    }
    // Slice by chars of the old prefix; case may differ but lengths of the
    // matched prefix in chars are the same for the names we handle.
    let suffix: String = path.chars().skip(old_prefix.chars().count()).collect();
    Some(format!("{new_prefix}{suffix}"))
}

/// Validate one folder name segment (a leaf, not a path). Returns the
/// trimmed name or a user-facing error.
pub fn validate_folder_segment(name: &str, delimiter: &str) -> Result<String, String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("資料夾名稱不能是空的".to_string());
    }
    if name.chars().count() > 100 {
        return Err("資料夾名稱太長（最多 100 個字）".to_string());
    }
    if !delimiter.is_empty() && name.contains(delimiter) {
        return Err(format!(
            "資料夾名稱不能包含階層分隔符「{delimiter}」；要建子資料夾請在父資料夾上按右鍵選「新增子資料夾」"
        ));
    }
    if name.chars().any(|c| c.is_control()) {
        return Err("資料夾名稱不能包含控制字元".to_string());
    }
    // IMAP quoted-string specials: the imap crate does not escape them in
    // CREATE/RENAME/DELETE, so a quote creates a malformed mailbox whose
    // real server name differs from the recorded path (found by stress
    // test: creating 壞"名字 made a root mailbox named 名字).
    if name.contains('"') || name.contains('\\') {
        return Err("資料夾名稱不能包含引號或反斜線".to_string());
    }
    if name == "." || name == ".." {
        return Err("資料夾名稱不能是「.」或「..」".to_string());
    }
    if name.eq_ignore_ascii_case("INBOX") {
        return Err("INBOX 是系統保留名稱，不能使用".to_string());
    }
    Ok(name.to_string())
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
///
/// Case: only `INBOX` is case-insensitive (RFC 3501 §5.1); every other
/// folder name compares exactly, because a server may hold distinct
/// folders differing only by case (`Foo` vs `foo`) and treating them as
/// one folder can sync/move/delete the wrong one. An `INBOX` first
/// segment (`INBOX/Archive` vs `inbox/Archive`) is likewise insensitive,
/// with the remaining segments exact.
pub fn folder_names_equal(a: &str, b: &str) -> bool {
    if a == b {
        return true;
    }
    let decoded_a = decode_modified_utf7(a);
    let decoded_b = decode_modified_utf7(b);
    if decoded_a == decoded_b {
        return true;
    }
    if decoded_a.eq_ignore_ascii_case("INBOX") && decoded_b.eq_ignore_ascii_case("INBOX") {
        return true;
    }
    for delimiter in ['/', '.'] {
        if let (Some((head_a, rest_a)), Some((head_b, rest_b))) =
            (decoded_a.split_once(delimiter), decoded_b.split_once(delimiter))
        {
            if head_a.eq_ignore_ascii_case("INBOX")
                && head_b.eq_ignore_ascii_case("INBOX")
                && rest_a == rest_b
            {
                return true;
            }
        }
    }
    false
}

/// True for local view ids that represent a custom server folder.
pub fn is_custom_folder_id(id: &str) -> bool {
    id.starts_with("imap:")
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Email {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub thread_id: String,
    /// Missing folder in a damaged/legacy index must not brick the whole
    /// vault; the message lands in the inbox view.
    #[serde(default = "default_folder")]
    pub folder: String,
    #[serde(default)]
    pub from: Contact,
    /// Every mailbox in the From header (multi-From mail keeps all
    /// senders; `from` stays the first for display). Empty = legacy.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub from_all: Vec<Contact>,
    /// Reply-To header mailboxes; replies go here instead of From.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reply_to: Vec<Contact>,
    #[serde(default)]
    pub to: Vec<Contact>,
    #[serde(default)]
    pub cc: Vec<Contact>,
    #[serde(default)]
    pub bcc: Vec<Contact>,
    #[serde(default)]
    pub subject: String,
    #[serde(default)]
    pub snippet: String,
    #[serde(default = "default_date")]
    pub date: DateTime<Utc>,
    /// True when the sender's Date header was implausible (far future /
    /// absurd year) and `date` was replaced by the server INTERNALDATE
    /// (or arrival time), so a forged future date cannot pin the mail
    /// to the top of the list forever.
    #[serde(default, skip_serializing_if = "is_false")]
    pub date_suspect: bool,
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
    /// Account identity (see `AccountSettings::account_key`) this message
    /// was synced from; `None` for local/demo mail and pre-account-key
    /// indexes (backfilled once at open when settings are configured).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account_key: Option<String>,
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
    /// True when the original HTML body is stored beside the vault
    /// `.md` (vault/html/<id>.html) and the reader can offer the
    /// original-HTML view. Transient: derived from the sidecar
    /// file's existence on read, never written to the index.
    #[serde(default, skip_serializing_if = "is_false")]
    pub has_html: bool,
    #[serde(default)]
    pub body_md: String,
    /// False when `body_md` is NOT loaded: since index v2 the body
    /// lives only in the vault `.md` file and is loaded on demand
    /// (read / search / send). True means `body_md` is authoritative
    /// (it may still be legitimately empty). Never serialized: the
    /// API always sends `bodyMd`, the index never does.
    #[serde(skip)]
    pub body_loaded: bool,
}

fn is_false(value: &bool) -> bool {
    !*value
}

fn default_folder() -> String {
    "inbox".to_string()
}

fn default_date() -> DateTime<Utc> {
    Utc::now()
}

fn default_category() -> String {
    "primary".to_string()
}

impl Email {
    /// True when this message was synced from a different account than
    /// `current_account_key`, or is legacy synced mail whose account
    /// cannot be confirmed (no stamp, but server locations exist).
    /// Local/demo mail (no stamp, no locations) belongs to no account
    /// and is never "foreign", so local-only actions keep working.
    pub fn belongs_to_other_account(&self, current_account_key: &str) -> bool {
        match &self.account_key {
            Some(key) => key != current_account_key,
            None => !self.imap_locations.is_empty(),
        }
    }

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

/// Search hit counts for one list row, split by field. Present only
/// when the query has highlightable terms (free text / quoted phrase /
/// from: / subject:); filter-only queries (tag:/is:/has:) omit it.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchMatchCounts {
    pub subject: usize,
    pub sender: usize,
    pub body: usize,
    pub total: usize,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadSummary {
    /// Row id: the thread id in conversation mode, the email id in
    /// single-message mode (`mode=single`).
    pub id: String,
    /// The real conversation this row belongs to (== `id` in
    /// conversation mode). Lets the UI map a single-message row back
    /// to its thread (notifications, mode switches).
    #[serde(default)]
    pub thread_id: String,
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
    /// Folder of each entry in `email_ids` (parallel array), so bulk
    /// capability/undo use every message's real folder, not only the
    /// latest message's.
    #[serde(default)]
    pub email_folders: Vec<String>,
    /// True when the latest matching message lives in Drafts.
    pub draft: bool,
    pub unread: bool,
    /// Hit counts across the messages matching the search (the whole
    /// conversation in conversation mode sums its matching messages).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub search_match_counts: Option<SearchMatchCounts>,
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
    /// Unread conversations (conversation-mode count).
    pub unread: u64,
    /// Total conversations (conversation-mode count).
    pub total: u64,
    /// Unread messages (single-message-mode count).
    #[serde(default)]
    pub email_unread: u64,
    /// Total messages (single-message-mode count).
    #[serde(default)]
    pub email_total: u64,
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
    /// True when this server folder is checked for sync in settings.
    #[serde(default, skip_serializing_if = "is_false")]
    pub synced: bool,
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
    /// Total conversations carrying the label.
    pub total: u64,
    /// Unread conversations carrying the label.
    pub unread: u64,
    /// Total messages carrying the label (single-message mode).
    #[serde(default)]
    pub email_total: u64,
    /// Unread messages carrying the label (single-message mode).
    #[serde(default)]
    pub email_unread: u64,
    /// Set on rename/recolor responses when the local change succeeded but
    /// the IMAP keyword write-back failed (queued for retry).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sync_error: Option<String>,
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

/// Data-aging scan taken at startup: vault files that no longer line
/// up with the index. Surfaced in bootstrap/health and as a UI warning
/// strip instead of being silently ignored, so a damaged or externally
/// edited vault is visible before it turns into data loss.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VaultHealth {
    /// `.md` files under vault/mail with no index entry (orphans).
    #[serde(default)]
    pub orphan_md: usize,
    /// Index entries whose `.md` was missing at startup. Since index
    /// v2 the body lives only in the `.md`, so a missing file means
    /// the body is lost; a placeholder `.md` is written so the loss
    /// is visible instead of silently healed over.
    #[serde(default)]
    pub missing_md_healed: usize,
    /// Attachments listed in the index whose file is gone.
    #[serde(default)]
    pub missing_attachments: usize,
    /// The index was loaded from `index.json.bak` because the primary
    /// was missing/corrupt/empty.
    #[serde(default)]
    pub index_from_backup: bool,
    /// settings.json was missing at startup while an index/vault
    /// existed: the app is running on default (demo) account settings
    /// and will not sync until the user re-enters them. Never silent.
    #[serde(default)]
    pub settings_missing: bool,
    /// Human-readable warning lines (empty when healthy).
    #[serde(default)]
    pub warnings: Vec<String>,
}

impl VaultHealth {
    pub fn refresh_warnings(&mut self) {
        let mut warnings = Vec::new();
        if self.settings_missing {
            warnings.push(
                "找不到 settings.json，已用預設帳號設定啟動（不會同步）；郵件庫資料還在，請到「帳號與 IMAP/SMTP 設定」重新填寫，或還原 settings.json 後重新啟動"
                    .to_string(),
            );
        }
        if self.index_from_backup {
            warnings.push(
                "index.json 無法使用，已用備份 index.json.bak 載入；最近的變更可能遺失，請檢查 data 目錄"
                    .to_string(),
            );
        }
        if self.orphan_md > 0 {
            warnings.push(format!(
                "郵件庫有 {} 個 .md 檔不在 index 中（孤兒檔，未刪除）；可能是外部編輯或 index 損壞，可用重建 index 找回",
                self.orphan_md
            ));
        }
        if self.missing_md_healed > 0 {
            warnings.push(format!(
                "啟動時有 {} 封郵件的 .md 檔缺失：內文只存在 .md，已遺失無法由 index 補回（已寫入佔位 .md 保留主旨/摘要；同步郵件可下載 .eml 找回原文）",
                self.missing_md_healed
            ));
        }
        if self.missing_attachments > 0 {
            warnings.push(format!(
                "有 {} 個附件檔案缺失（index 有記錄但檔案不在郵件庫中），下載會失敗",
                self.missing_attachments
            ));
        }
        self.warnings = warnings;
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Bootstrap {
    pub account: Contact,
    pub folders: Vec<FolderInfo>,
    pub labels: Vec<LabelInfo>,
    pub contacts: Vec<Contact>,
    pub app: AppInfo,
    #[serde(default)]
    pub vault_health: VaultHealth,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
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
    /// Server-sync failures only (IMAP move/flag write-back), kept
    /// separate from local errors so the UI can say which side failed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sync_errors: Vec<String>,
    /// Move-to-folder: target was not checked for sync and has been added
    /// (so moved mail stays visible instead of vanishing from local views).
    #[serde(default, skip_serializing_if = "is_false")]
    pub added_to_sync: bool,
    /// Move-to-folder: display path of the target folder.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_path: Option<String>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SendRequest {
    /// `None` (field absent) falls back to the draft/reply target;
    /// `Some(vec![])` is an explicit empty list and must NOT resurrect
    /// draft cc/bcc the user cleared.
    #[serde(default)]
    pub to: Option<Vec<String>>,
    #[serde(default)]
    pub cc: Option<Vec<String>>,
    #[serde(default)]
    pub bcc: Option<Vec<String>>,
    #[serde(default)]
    pub subject: Option<String>,
    #[serde(default)]
    pub body_md: Option<String>,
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
#[serde(rename_all = "camelCase", deny_unknown_fields)]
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

// ---------------------------------------------------------------------------
// Server folder management (create / rename / move / delete / move mail)
// ---------------------------------------------------------------------------

/// Create a server folder. `parent_path` is the display path of the parent
/// (None/empty = root); `name` is one leaf segment.
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FolderCreateRequest {
    #[serde(default)]
    pub parent_path: Option<String>,
    pub name: String,
}

/// Rename and/or re-parent a server folder: display paths, whole subtree
/// follows (IMAP RENAME).
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FolderRenameRequest {
    pub path: String,
    pub new_path: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FolderDeleteRequest {
    pub path: String,
}

/// Move messages to an arbitrary server folder. `target_path` is the
/// display path; `target_local_id` (inbox/archive/trash/junk/sent/drafts/
/// imap:…) disambiguates special views and lets the server create a
/// missing special folder (e.g. Archive) like the fixed move actions do.
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MoveToFolderRequest {
    pub ids: Vec<String>,
    #[serde(default)]
    pub target_path: Option<String>,
    #[serde(default)]
    pub target_local_id: Option<String>,
    /// Local view id the user is acting FROM, when the move came
    /// from a plain folder view. Only the copy in that view moves;
    /// copies in other folders (self-sent mail also in Sent) stay.
    /// `None` falls back to each message's primary folder.
    #[serde(default)]
    pub source_folder: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FolderOpResult {
    /// Display path after the operation (deleted path for delete).
    pub path: String,
    pub local_id: String,
    /// The folder was not checked for sync and has been added.
    #[serde(default)]
    pub added_to_sync: bool,
    /// Local copies removed (folder delete only).
    #[serde(default)]
    pub removed_emails: usize,
    pub message: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folder_names_equal_only_inbox_is_case_insensitive() {
        assert!(folder_names_equal("INBOX", "inbox"));
        assert!(folder_names_equal("Inbox", "INBOX"));
        assert!(folder_names_equal("INBOX/Archive", "inbox/Archive"));
        assert!(folder_names_equal("INBOX.Archive", "inbox.Archive"));
        // Distinct folders differing only by case must not merge.
        assert!(!folder_names_equal("Foo", "foo"));
        assert!(!folder_names_equal("Sent Items", "sent items"));
        assert!(!folder_names_equal("INBOX/Archive", "inbox/archive"));
        assert!(!folder_names_equal("專案/Foo", "專案/foo"));
        assert!(folder_names_equal("Foo", "Foo"));
        // Encoding variants of the same folder still match.
        assert!(folder_names_equal("&XAhoSA-", "專案"));
        assert!(!folder_names_equal("&XAhoSA-", "專案2"));
    }

    #[test]
    fn folder_segment_rejects_dot_names_and_email_defaults() {
        assert!(validate_folder_segment(".", "/").is_err());
        assert!(validate_folder_segment("..", "/").is_err());
        assert!(validate_folder_segment(" . ", "/").is_err());
        assert_eq!(validate_folder_segment("專案", "/").unwrap(), "專案");
        // A damaged index entry missing folder/from/subject/date still loads.
        let email: Email = serde_json::from_str(r#"{"id":"m-1"}"#).unwrap();
        assert_eq!(email.folder, "inbox");
        assert!(email.account_key.is_none());
        let email: Email =
            serde_json::from_str(r#"{"id":"m-1","accountKey":"a|b"}"#).unwrap();
        assert_eq!(email.account_key.as_deref(), Some("a|b"));
        // Foreign-account detection: stamped-other and legacy synced
        // (locations but no stamp) are foreign; local/demo and
        // stamped-current are not.
        assert!(email.belongs_to_other_account("c|d"));
        assert!(!email.belongs_to_other_account("a|b"));
        let local: Email = serde_json::from_str(r#"{"id":"m-2"}"#).unwrap();
        assert!(!local.belongs_to_other_account("a|b"));
        let legacy: Email = serde_json::from_str(
            r#"{"id":"m-3","imapLocations":[{"folder":"INBOX","uid":1,"uidValidity":7}]}"#,
        )
        .unwrap();
        assert!(legacy.belongs_to_other_account("a|b"));
    }

    #[test]
    fn path_is_in_subtree_is_case_exact_except_inbox() {
        assert!(path_is_in_subtree("專案/曜星/2027", "專案/曜星", "/"));
        assert!(!path_is_in_subtree("專案2/曜星", "專案", "/"));
        assert!(!path_is_in_subtree("foo/bar", "Foo", "/"));
        assert!(!path_is_in_subtree("Foo/bar", "foo", "/"));
        assert!(path_is_in_subtree("inbox/Archive/2027", "INBOX/Archive", "/"));
        assert!(!path_is_in_subtree("inbox/archive/2027", "INBOX/Archive", "/"));
        assert!(path_is_in_subtree("Foo", "Foo", ""));
        assert!(!path_is_in_subtree("Foo", "foo", ""));
    }
}
