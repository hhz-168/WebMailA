//! Real mail transport: IMAP inbox syncing into the Markdown vault and SMTP delivery.

use crate::markdown::{html_to_markdown, make_snippet};
use crate::calendar::parse_calendar_invite;
use crate::model::{
    normalize_subject, Attachment, AuthMethodResult, AuthResults, CalendarInvite, Contact, Email,
};
use crate::settings::AccountSettings;
use crate::store::Store;
use chrono::{DateTime, TimeZone, Utc};
use imap::types::Flag;
use imap::{ClientBuilder, ConnectionMode, TlsKind};
use lettre::message::header::{ContentTransferEncoding, ContentType};
use lettre::message::Body as LettreBody;
use lettre::message::{Attachment as LettreAttachment, Mailbox, MultiPart, SinglePart};
use lettre::transport::smtp::authentication::Credentials;
use lettre::{Message, SmtpTransport, Transport};
use mail_parser::{AddressList, MessageParser, PartKind};
use pulldown_cmark::{html, Options, Parser};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::time::Duration;

const IMAP_TIMEOUT_NOTE: &str = "請確認伺服器位址、連接埠、加密方式與帳號密碼（部分信箱需要「應用程式密碼」）";

// ---------------------------------------------------------------------------
// Shared import models
// ---------------------------------------------------------------------------
#[derive(Clone, Debug)]
pub struct IncomingAttachment {
    pub name: String,
    pub mime: String,
    pub bytes: Vec<u8>,
}

#[derive(Clone, Debug)]
pub struct IncomingMessage {
    /// Stable key used to derive the local email id (Message-ID, or content hash).
    pub dedupe_key: String,
    /// Message-ID header without angle brackets.
    pub message_id: Option<String>,
    #[allow(dead_code)]
    pub references: Vec<String>,
    #[allow(dead_code)]
    pub in_reply_to: Vec<String>,
    pub folder: String,
    pub from: Contact,
    pub to: Vec<Contact>,
    pub cc: Vec<Contact>,
    pub subject: String,
    pub date: DateTime<Utc>,
    pub read: bool,
    pub starred: bool,
    pub body_md: String,
    pub attachments: Vec<IncomingAttachment>,
    /// IMAP UID / UIDVALIDITY on the source server (for incremental sync and for
    /// re-fetching the original .eml later).
    pub imap_uid: Option<u32>,
    pub uid_validity: Option<u32>,
    /// SHA-256 (hex) and size of the raw RFC 822 bytes.
    pub raw_sha256: String,
    pub raw_size: u64,
    /// Calendar invite parsed from a text/calendar part or .ics attachment.
    pub calendar: Option<CalendarInvite>,
    /// DKIM/SPF/DMARC evidence from Authentication-Results / DKIM-Signature.
    pub auth: Option<AuthResults>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncReport {
    pub folder: String,
    pub total_in_mailbox: u32,
    pub fetched: usize,
    pub added: usize,
    pub updated: usize,
    pub skipped: usize,
    pub errors: Vec<String>,
    /// True when this run only fetched UIDs newer than the saved sync state.
    pub incremental: bool,
    /// Highest IMAP UID now covered by the saved sync state (0 when unknown).
    pub last_uid: u32,
}

// ---------------------------------------------------------------------------
// IMAP
// ---------------------------------------------------------------------------
pub(crate) fn connect_imap(settings: &AccountSettings) -> Result<imap::Session<imap::Connection>, String> {
    let host = settings.imap_host.trim();
    if host.is_empty() {
        return Err("尚未填寫 IMAP 伺服器".to_string());
    }
    let mode = match settings.imap_security.as_str() {
        "starttls" => ConnectionMode::StartTls,
        "none" => ConnectionMode::Plaintext,
        _ => ConnectionMode::Tls,
    };
    let client = ClientBuilder::new(host, settings.imap_port)
        .mode(mode)
        .tls_kind(TlsKind::Rust)
        .connect()
        .map_err(|e| format!("無法連線到 IMAP {host}:{}（{e}）。{IMAP_TIMEOUT_NOTE}", settings.imap_port))?;
    let username = settings.login_username();
    if username.is_empty() {
        return Err("尚未填寫帳號電子郵件".to_string());
    }
    client
        .login(&username, &settings.password)
        .map_err(|(e, _)| format!("IMAP 登入失敗（{username}）：{e}。{IMAP_TIMEOUT_NOTE}"))
}

/// Connect and log into the configured IMAP server, reporting mailbox size.
pub fn test_imap(settings: &AccountSettings) -> Result<String, String> {
    let mut session = connect_imap(settings)?;
    let folder = if settings.imap_folder.trim().is_empty() { "INBOX" } else { settings.imap_folder.trim() };
    let result = session
        .select(folder)
        .map_err(|e| format!("IMAP 登入成功，但無法開啟資料夾「{folder}」：{e}"));
    let _ = session.logout();
    let mailbox = result?;
    Ok(format!("IMAP 連線成功：{folder} 共 {} 封郵件", mailbox.exists))
}

/// Incremental sync state persisted next to settings.json (never inside it): which
/// account/folder/UIDVALIDITY the saved `last_uid` belongs to.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SyncState {
    account: String,
    folder: String,
    uid_validity: Option<u32>,
    last_uid: u32,
    updated_at: String,
}

fn sync_state_path(store: &Store) -> std::path::PathBuf {
    store.data_dir().join("sync-state.json")
}

fn load_sync_state(store: &Store) -> Option<SyncState> {
    let raw = std::fs::read(sync_state_path(store)).ok()?;
    serde_json::from_slice(&raw).ok()
}

fn save_sync_state(store: &Store, state: &SyncState) {
    // A failed state save only costs a re-fetch next time (Message-ID dedupe keeps
    // the vault correct), so warn instead of failing an otherwise good sync.
    let result = serde_json::to_vec_pretty(state)
        .map_err(|e| e.to_string())
        .and_then(|bytes| std::fs::write(sync_state_path(store), bytes).map_err(|e| e.to_string()));
    if let Err(e) = result {
        eprintln!("[webmaila] 無法寫入 sync-state.json：{e}");
    }
}

/// Decide the incremental starting point: only when the saved state belongs to the
/// same account + folder, the server UIDVALIDITY still matches, and we have a
/// non-zero last UID. Anything else means a full "latest sync_limit" fetch.
fn incremental_from(
    state: Option<&SyncState>,
    account: &str,
    folder: &str,
    uid_validity: Option<u32>,
) -> Option<u32> {
    let state = state?;
    if state.account != account || state.folder != folder {
        return None;
    }
    match (state.uid_validity, uid_validity) {
        (Some(saved), Some(current)) if saved == current && state.last_uid > 0 => Some(state.last_uid),
        _ => None,
    }
}

/// Sync the configured folder into the Markdown vault (deduplicated by Message-ID).
///
/// Incremental: when `sync-state.json` matches account + folder + UIDVALIDITY, only
/// UIDs greater than the saved `last_uid` are fetched (`UID FETCH last+1:*`; the
/// trailing `*` may return the newest message again when there is nothing new, so
/// UIDs <= last_uid are filtered out). First sync, a UIDVALIDITY change, or an
/// account/folder change falls back to fetching the latest `sync_limit` messages
/// and resets the state. `last_uid` only advances after a successful import, and
/// only up to the highest UID that parsed cleanly.
pub fn sync_mailbox(store: &Store, settings: &AccountSettings) -> Result<SyncReport, String> {
    let folder = if settings.imap_folder.trim().is_empty() { "INBOX" } else { settings.imap_folder.trim() }.to_string();
    let account = settings.email.trim().to_ascii_lowercase();
    let limit = settings.sync_limit.clamp(1, 1000);
    let mut session = connect_imap(settings)?;

    let mailbox = session
        .select(&folder)
        .map_err(|e| format!("無法開啟 IMAP 資料夾「{folder}」：{e}"))?;
    let exists = mailbox.exists;
    let uid_validity = mailbox.uid_validity;
    let saved_state = load_sync_state(store);
    let incremental_from = incremental_from(saved_state.as_ref(), &account, &folder, uid_validity);
    let mut report = SyncReport {
        folder: folder.clone(),
        total_in_mailbox: exists,
        fetched: 0,
        added: 0,
        updated: 0,
        skipped: 0,
        errors: Vec::new(),
        incremental: incremental_from.is_some(),
        last_uid: incremental_from.unwrap_or(0),
    };
    if exists == 0 {
        let _ = session.logout();
        save_sync_state(store, &SyncState {
            account,
            folder,
            uid_validity,
            last_uid: incremental_from.unwrap_or(0),
            updated_at: Utc::now().to_rfc3339(),
        });
        return Ok(report);
    }

    let query = "(UID FLAGS INTERNALDATE BODY.PEEK[])";
    let fetches = match incremental_from {
        Some(last_uid) => session
            .uid_fetch(format!("{}:*", last_uid.saturating_add(1)), query)
            .map_err(|e| format!("增量下載郵件失敗：{e}"))?,
        None => {
            let start = exists.saturating_sub(limit.saturating_sub(1)).max(1);
            session
                .fetch(format!("{start}:*"), query)
                .map_err(|e| format!("下載郵件失敗：{e}"))?
        }
    };

    let mut incoming: Vec<IncomingMessage> = Vec::new();
    let mut max_parsed_uid = incremental_from.unwrap_or(0);
    for fetch in fetches.iter() {
        let uid = fetch.uid;
        if let (Some(last_uid), Some(uid)) = (incremental_from, uid) {
            if uid <= last_uid {
                // `UID FETCH n:*` returns the newest message even when n is past
                // the end; that one is already synced.
                continue;
            }
        }
        let raw = match fetch.body() {
            Some(body) => body,
            None => {
                report.errors.push("伺服器回傳的郵件缺少內容，已略過".to_string());
                continue;
            }
        };
        let seen = fetch.flags().iter().any(|f| matches!(f, Flag::Seen));
        let flagged = fetch.flags().iter().any(|f| matches!(f, Flag::Flagged));
        let internal_date = fetch.internal_date().map(|d| d.with_timezone(&Utc));
        match parse_fetched_message(raw, &folder, seen, flagged, internal_date, uid, uid_validity) {
            Some(msg) => {
                report.fetched += 1;
                if let Some(uid) = uid {
                    max_parsed_uid = max_parsed_uid.max(uid);
                }
                incoming.push(msg);
            }
            None => report.errors.push("無法解析一封郵件內容，已略過".to_string()),
        }
    }
    let _ = session.logout();

    let result = store
        .import_incoming(incoming)
        .map_err(|e| format!("寫入 Markdown 郵件庫失敗：{e}"))?;
    report.added = result.added;
    report.updated = result.updated;
    report.skipped = result.skipped;
    report.last_uid = max_parsed_uid;
    // Only advance the saved state after the import succeeded.
    save_sync_state(store, &SyncState {
        account,
        folder,
        uid_validity,
        last_uid: max_parsed_uid,
        updated_at: Utc::now().to_rfc3339(),
    });
    Ok(report)
}

/// Parse one raw RFC 822 message fetched from IMAP. Returns `None` when the parser cannot
/// make sense of the payload at all.
pub fn parse_fetched_message(
    raw: &[u8],
    folder: &str,
    seen: bool,
    flagged: bool,
    internal_date: Option<DateTime<Utc>>,
    imap_uid: Option<u32>,
    uid_validity: Option<u32>,
) -> Option<IncomingMessage> {
    let parsed = MessageParser::default().parse(raw)?;

    let message_id = parsed.message_id().map(normalize_message_id).filter(|s| !s.is_empty());
    let dedupe_key = message_id.clone().unwrap_or_else(|| {
        let mut hasher = Sha256::new();
        hasher.update(raw);
        format!("raw-{}", hex::encode(&hasher.finalize()[..16]))
    });

    let subject = parsed.subject().map(|s| s.trim().to_string()).unwrap_or_default();
    let from_list = parsed.from().map(contacts_from_list).unwrap_or_default();
    let from = from_list
        .first()
        .cloned()
        .or_else(|| parsed.sender().map(contacts_from_list).and_then(|l| l.into_iter().next()))
        .unwrap_or_else(|| Contact::new("未知寄件人", "unknown@localhost"));
    let to = parsed.to().map(contacts_from_list).unwrap_or_default();
    let cc = parsed.cc().map(contacts_from_list).unwrap_or_default();

    let date = parsed
        .date()
        .and_then(|d| Utc.timestamp_opt(d.to_timestamp(), 0).single())
        .or(internal_date)
        .unwrap_or_else(Utc::now);

    let references = parsed
        .references()
        .map(|list| list.iter().map(normalize_message_id).filter(|s| !s.is_empty()).collect())
        .unwrap_or_default();
    let in_reply_to = parsed
        .in_reply_to()
        .map(|list| list.iter().map(normalize_message_id).filter(|s| !s.is_empty()).collect())
        .unwrap_or_default();

    // Prefer HTML (converted to Markdown) for rich formatting, falling back to plain text.
    let html_text: Option<String> = parsed
        .html_bodies()
        .map(|c| c.into_owned())
        .find(|s| !s.trim().is_empty());
    let plain_text: Option<String> = parsed
        .text_bodies()
        .map(|c| c.into_owned())
        .find(|s| !s.trim().is_empty() && !s.contains("BEGIN:VCALENDAR"));
    let body_md = match (html_text, plain_text) {
        (Some(html), Some(plain)) => {
            let converted = html_to_markdown(&html);
            if converted.trim().is_empty() {
                plain.trim().to_string()
            } else {
                converted
            }
        }
        (Some(html), None) => html_to_markdown(&html),
        (None, Some(plain)) => plain.trim().to_string(),
        (None, None) => String::new(),
    };

    // Calendar invite: a text/calendar part (method parameter) or an .ics
    // attachment. Search every part; the .ics bytes are also kept as a
    // downloadable attachment below.
    let mut calendar: Option<CalendarInvite> = None;
    let mut calendar_bytes: Option<Vec<u8>> = None;
    for part in parsed.parts() {
        let ct = part.content_type();
        let mime = ct
            .as_ref()
            .map(|c| format!("{}/{}", c.ctype(), c.subtype().unwrap_or("")))
            .unwrap_or_default();
        let name = part.attachment_name().unwrap_or_default().to_ascii_lowercase();
        if mime.eq_ignore_ascii_case("text/calendar")
            || mime.eq_ignore_ascii_case("application/ics")
            || name.ends_with(".ics")
        {
            let bytes = part.decoded().to_vec();
            if bytes.is_empty() {
                continue;
            }
            let method = ct.as_ref().and_then(|c| c.attribute("method")).map(|s| s.to_string());
            let text = String::from_utf8_lossy(&bytes);
            if let Some(invite) = parse_calendar_invite(&text, method.as_deref()) {
                calendar = Some(invite);
                calendar_bytes = Some(bytes);
                break;
            }
        }
    }
    let auth = parse_auth_results(raw);

    let mut attachments = Vec::new();
    for (idx, part) in parsed.attachments().enumerate() {
        let mime = part
            .content_type()
            .map(|ct| {
                let base = ct.ctype();
                let sub = ct.subtype().unwrap_or("octet-stream");
                format!("{base}/{sub}")
            })
            .unwrap_or_else(|| "application/octet-stream".to_string());
        let name = part
            .attachment_name()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        if name.is_none() && matches!(part.kind(), PartKind::Text | PartKind::Html) {
            continue;
        }
        let name = name.unwrap_or_else(|| format!("attachment-{}.{}", idx + 1, extension_for_mime(&mime)));
        let bytes = part.decoded().to_vec();
        if bytes.is_empty() {
            continue;
        }
        attachments.push(IncomingAttachment { name, mime, bytes });
    }

    if let Some(bytes) = calendar_bytes {
        let already = attachments.iter().any(|a| {
            a.mime.eq_ignore_ascii_case("text/calendar")
                || a.name.to_ascii_lowercase().ends_with(".ics")
        });
        if !already {
            attachments.push(IncomingAttachment {
                name: "invite.ics".to_string(),
                mime: "text/calendar".to_string(),
                bytes,
            });
        }
    }

    Some(IncomingMessage {
        dedupe_key,
        message_id,
        references,
        in_reply_to,
        folder: folder.to_string(),
        from,
        to,
        cc,
        subject,
        date,
        read: seen,
        starred: flagged,
        body_md,
        attachments,
        imap_uid,
        uid_validity,
        raw_sha256: hex::encode(Sha256::digest(raw)),
        raw_size: raw.len() as u64,
        calendar,
        auth,
    })
}

fn contacts_from_list(list: AddressList<'_>) -> Vec<Contact> {
    let mut out: Vec<Contact> = Vec::new();
    for mailbox in list.mailboxes() {
        let Some(email) = mailbox.address().map(|s| s.trim().to_string()) else {
            continue;
        };
        if email.is_empty() || !email.contains('@') {
            continue;
        }
        if out.iter().any(|c| c.email.eq_ignore_ascii_case(&email)) {
            continue;
        }
        let name = mailbox.name().map(|s| s.trim().to_string()).unwrap_or_default();
        out.push(Contact::new(name, email));
    }
    out
}

fn normalize_message_id(raw: &str) -> String {
    raw.trim().trim_start_matches('<').trim_end_matches('>').trim().to_string()
}

fn extension_for_mime(mime: &str) -> &'static str {
    match mime {
        "image/png" => "png",
        "image/jpeg" => "jpg",
        "image/gif" => "gif",
        "image/webp" => "webp",
        "image/svg+xml" => "svg",
        "application/pdf" => "pdf",
        "text/plain" => "txt",
        "text/html" => "html",
        "text/csv" => "csv",
        "message/rfc822" => "eml",
        _ => "bin",
    }
}


// ---------------------------------------------------------------------------
// Authentication-Results / DKIM-Signature evidence
// ---------------------------------------------------------------------------

/// Split the raw header block into (name, unfolded value) pairs.
fn raw_headers(raw: &[u8]) -> Vec<(String, String)> {
    let text = String::from_utf8_lossy(raw);
    let head = text
        .split("\r\n\r\n")
        .next()
        .unwrap_or_default()
        .split("\n\n")
        .next()
        .unwrap_or_default();
    let mut out: Vec<(String, String)> = Vec::new();
    for line in head.replace("\r\n", "\n").lines() {
        if (line.starts_with(' ') || line.starts_with('\t')) && !out.is_empty() {
            out.last_mut().unwrap().1.push(' ');
            out.last_mut().unwrap().1.push_str(line.trim());
        } else if let Some((name, value)) = line.split_once(':') {
            out.push((name.trim().to_ascii_lowercase(), value.trim().to_string()));
        }
    }
    out
}

/// Split on `delim` outside double quotes and parentheses (comments).
fn split_auth_segments(s: &str, delim: char) -> Vec<String> {
    let mut parts = Vec::new();
    let mut cur = String::new();
    let mut in_quote = false;
    let mut depth = 0i32;
    for ch in s.chars() {
        match ch {
            '"' => {
                in_quote = !in_quote;
                cur.push(ch);
            }
            '(' if !in_quote => {
                depth += 1;
                cur.push(ch);
            }
            ')' if !in_quote => {
                depth = (depth - 1).max(0);
                cur.push(ch);
            }
            c if c == delim && !in_quote && depth == 0 => {
                parts.push(cur.clone());
                cur.clear();
            }
            c => cur.push(c),
        }
    }
    parts.push(cur);
    parts
}

fn strip_comments(s: &str) -> String {
    let mut out = String::new();
    let mut depth = 0i32;
    let mut in_quote = false;
    for ch in s.chars() {
        match ch {
            '"' if depth == 0 => {
                in_quote = !in_quote;
                out.push(ch);
            }
            '(' if !in_quote => depth += 1,
            ')' if !in_quote => depth = (depth - 1).max(0),
            c if depth == 0 => out.push(c),
            _ => {}
        }
    }
    out
}

/// Parse one Authentication-Results value into dkim/spf/dmarc results.
/// Grammar (RFC 8601): authserv-id [version]; method=result (comment)
/// prop=value prop=value; method=result ...
fn parse_one_auth_results(
    value: &str,
) -> (Option<AuthMethodResult>, Option<AuthMethodResult>, Option<AuthMethodResult>) {
    let mut dkim = None;
    let mut spf = None;
    let mut dmarc = None;
    for (idx, segment) in split_auth_segments(value, ';').into_iter().enumerate() {
        if idx == 0 {
            continue; // authserv-id
        }
        let segment = strip_comments(&segment);
        let mut tokens = segment.split_whitespace();
        let Some(first) = tokens.next() else { continue };
        let Some((method, result)) = first.split_once('=') else { continue };
        let method = method.trim().to_ascii_lowercase();
        let result = result.trim().trim_matches('"').to_ascii_lowercase();
        if result.is_empty() {
            continue;
        }
        // Properties: header.d= / header.from= / smtp.mailfrom= / header.i=
        let mut domain: Option<String> = None;
        for token in tokens {
            if let Some((key, val)) = token.split_once('=') {
                let key = key.trim().to_ascii_lowercase();
                let val = val.trim().trim_matches(|c| c == '"' || c == '<' || c == '>');
                let domain_of = |v: &str| {
                    v.rsplit_once('@')
                        .map(|(_, d)| d.trim().to_string())
                        .unwrap_or_else(|| v.trim().to_string())
                };
                match (method.as_str(), key.as_str()) {
                    ("dkim", "header.d") => domain = Some(domain_of(val)),
                    ("dkim", "header.i") if domain.is_none() => domain = Some(domain_of(val)),
                    ("spf", "smtp.mailfrom") | ("spf", "smtp.helo") => {
                        if domain.is_none() || key == "smtp.mailfrom" {
                            domain = Some(domain_of(val));
                        }
                    }
                    ("dmarc", "header.from") => domain = Some(domain_of(val)),
                    _ => {}
                }
            }
        }
        let entry = AuthMethodResult {
            result,
            domain: domain.filter(|d| !d.is_empty()),
        };
        match method.as_str() {
            "dkim" if dkim.is_none() => dkim = Some(entry),
            "spf" if spf.is_none() => spf = Some(entry),
            "dmarc" if dmarc.is_none() => dmarc = Some(entry),
            _ => {}
        }
    }
    (dkim, spf, dmarc)
}

/// Extract authentication evidence from raw message headers.
///
/// The topmost Authentication-Results header is the receiving server's own
/// verdict (later ones may have been added upstream / forged), so results are
/// taken from the first header that yields any; all values are kept in `raw`.
/// DKIM-Signature presence alone is recorded separately and is NOT a pass.
pub fn parse_auth_results(raw: &[u8]) -> Option<AuthResults> {
    let headers = raw_headers(raw);
    let auth_values: Vec<&str> = headers
        .iter()
        .filter(|(name, _)| name == "authentication-results")
        .map(|(_, v)| v.as_str())
        .collect();
    let mut dkim_signed = false;
    let mut dkim_domain: Option<String> = None;
    for (name, value) in &headers {
        if name == "dkim-signature" {
            dkim_signed = true;
            if dkim_domain.is_none() {
                for tag in value.split(';') {
                    if let Some((k, v)) = tag.trim().split_once('=') {
                        if k.trim().eq_ignore_ascii_case("d") {
                            dkim_domain = Some(v.trim().to_string());
                        }
                    }
                }
            }
        }
    }
    if auth_values.is_empty() && !dkim_signed {
        return None;
    }
    let mut parsed = (None, None, None);
    for value in &auth_values {
        let candidate = parse_one_auth_results(value);
        if candidate.0.is_some() || candidate.1.is_some() || candidate.2.is_some() {
            parsed = candidate;
            break;
        }
    }
    Some(AuthResults {
        source: "server".to_string(),
        dkim: parsed.0,
        spf: parsed.1,
        dmarc: parsed.2,
        raw: auth_values.join("\n"),
        dkim_signed,
        dkim_domain,
    })
}

/// Parse calendar invite + auth evidence from a raw original (used to
/// backfill legacy mail when its .eml is re-fetched).
pub fn parse_calendar_auth(raw: &[u8]) -> (Option<CalendarInvite>, Option<AuthResults>) {
    let auth = parse_auth_results(raw);
    let calendar = MessageParser::default().parse(raw).and_then(|parsed| {
        for part in parsed.parts() {
            let ct = part.content_type();
            let mime = ct
                .as_ref()
                .map(|c| format!("{}/{}", c.ctype(), c.subtype().unwrap_or("")))
                .unwrap_or_default();
            let name = part.attachment_name().unwrap_or_default().to_ascii_lowercase();
            if mime.eq_ignore_ascii_case("text/calendar")
                || mime.eq_ignore_ascii_case("application/ics")
                || name.ends_with(".ics")
            {
                let bytes = part.decoded();
                if bytes.is_empty() {
                    continue;
                }
                let method = ct.as_ref().and_then(|c| c.attribute("method")).map(|s| s.to_string());
                let text = String::from_utf8_lossy(&bytes);
                if let Some(invite) = parse_calendar_invite(&text, method.as_deref()) {
                    return Some(invite);
                }
            }
        }
        None
    });
    (calendar, auth)
}

// ---------------------------------------------------------------------------
// Raw .eml re-fetch (original stays on the mail server; fetch single message)
// ---------------------------------------------------------------------------

/// One original message re-fetched from the IMAP server, hash-verified when a
/// baseline SHA-256 was recorded at sync time.
#[derive(Clone, Debug)]
pub struct RawEml {
    pub bytes: Vec<u8>,
    pub filename: String,
    pub sha256: String,
    pub size: u64,
    pub imap_uid: Option<u32>,
    pub uid_validity: Option<u32>,
    pub folder: String,
    /// True when the caller should backfill imap_uid/uid_validity/folder/hash
    /// into the vault record (legacy mail, or the message was found elsewhere).
    pub backfill: bool,
    /// Calendar/auth parsed from the re-fetched original, for backfilling
    /// legacy mail that was imported before those fields existed.
    pub calendar: Option<CalendarInvite>,
    pub auth: Option<AuthResults>,
}

#[derive(Clone, Debug)]
pub enum RawEmlError {
    /// The original is no longer on the server (deleted / moved away).
    NotFound(String),
    /// Fetched bytes do not match the SHA-256 recorded at sync time.
    HashMismatch(String),
    /// This email can never be re-fetched (local/demo mail, IMAP unconfigured).
    Invalid(String),
    /// IMAP connection / protocol failure.
    Upstream(String),
}

impl RawEmlError {
    pub fn message(&self) -> &str {
        match self {
            RawEmlError::NotFound(m)
            | RawEmlError::HashMismatch(m)
            | RawEmlError::Invalid(m)
            | RawEmlError::Upstream(m) => m,
        }
    }
}

/// Download filename for an original message: sanitized subject + ".eml".
pub fn eml_filename(subject: &str) -> String {
    let mut cleaned = String::new();
    let mut last_space = false;
    for ch in subject.trim().chars() {
        let ch = if ch.is_control() || matches!(ch, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') {
            ' '
        } else {
            ch
        };
        if ch.is_whitespace() {
            if !last_space && !cleaned.is_empty() {
                cleaned.push(' ');
            }
            last_space = true;
        } else {
            cleaned.push(ch);
            last_space = false;
        }
    }
    let mut base: String = cleaned.trim().trim_matches('.').chars().take(80).collect();
    base = base.trim().trim_matches('.').to_string();
    if base.is_empty() {
        base = "原始郵件".to_string();
    }
    format!("{base}.eml")
}

/// IMAP SEARCH query locating one message by its Message-ID header.
fn message_id_search_query(message_id: &str) -> String {
    let id = normalize_message_id(message_id);
    let escaped = id.replace('\\', "\\\\").replace('"', "\\\"");
    format!("HEADER Message-ID \"<{escaped}>\"")
}

fn verify_raw_hash(expected: Option<&str>, bytes: &[u8]) -> Result<String, RawEmlError> {
    let sha256 = hex::encode(Sha256::digest(bytes));
    if let Some(expected) = expected.map(str::trim).filter(|s| !s.is_empty()) {
        if !sha256.eq_ignore_ascii_case(expected) {
            return Err(RawEmlError::HashMismatch(
                "伺服器上的原始郵件與同步當下記錄的 SHA-256 雜湊不符，原文可能已被變更，已停止提供下載/轉寄。本地 Markdown 仍可正常閱讀。".to_string(),
            ));
        }
    }
    Ok(sha256)
}

fn fetch_uid_raw(session: &mut imap::Session<imap::Connection>, uid: u32) -> Option<Vec<u8>> {
    // BODY.PEEK[] fetches the full RFC 822 original without marking it read.
    let fetches = session.uid_fetch(uid.to_string(), "(UID BODY.PEEK[])").ok()?;
    fetches.iter().find_map(|f| f.body().map(|b| b.to_vec()))
}

fn raw_message_id_matches(raw: &[u8], message_id: &str) -> bool {
    let Some(parsed) = MessageParser::default().parse(raw) else {
        return false;
    };
    match parsed.message_id() {
        Some(found) => normalize_message_id(found).eq_ignore_ascii_case(&normalize_message_id(message_id)),
        None => false,
    }
}


/// Some servers (observed: Stalwart) return nothing for
/// `UID SEARCH HEADER Message-ID`, so fall back to scanning message headers
/// in batches. Headers only — bodies/attachments are never downloaded here.
fn scan_folder_for_message_id(
    session: &mut imap::Session<imap::Connection>,
    message_id: &str,
) -> Option<u32> {
    let needle = normalize_message_id(message_id).to_ascii_lowercase();
    let mut uids: Vec<u32> = session.uid_search("ALL").ok()?.into_iter().collect();
    uids.sort_unstable_by(|a, b| b.cmp(a));
    for chunk in uids.chunks(100) {
        let set = chunk.iter().map(|u| u.to_string()).collect::<Vec<_>>().join(",");
        let Ok(fetches) = session.uid_fetch(&set, "(UID BODY.PEEK[HEADER])") else {
            continue;
        };
        for fetch in fetches.iter() {
            let Some(uid) = fetch.uid else { continue };
            let header = fetch.header().or_else(|| fetch.body());
            if let Some(header) = header {
                if String::from_utf8_lossy(header).to_ascii_lowercase().contains(&needle) {
                    return Some(uid);
                }
            }
        }
    }
    None
}

/// Re-fetch the original .eml for one synced email from the IMAP server.
///
/// Fast path: stored UID + UIDVALIDITY in the source folder (`UID FETCH` of
/// exactly that one message). Fallback (legacy mail without UID, UIDVALIDITY
/// changed, message moved): `UID SEARCH HEADER Message-ID` across the source
/// folder, the configured folder, INBOX, then every other listed folder.
/// The fetched bytes are verified against the SHA-256 recorded at sync time;
/// legacy mail without a baseline gets one computed (caller backfills it).
pub fn fetch_raw_eml(settings: &AccountSettings, email: &Email) -> Result<RawEml, RawEmlError> {
    let message_id = email
        .message_id
        .as_deref()
        .map(normalize_message_id)
        .filter(|s| !s.is_empty());
    if email.imap_uid.is_none() && message_id.is_none() {
        return Err(RawEmlError::Invalid(
            "這封郵件不是從 IMAP 同步進來的（本地或示範郵件），伺服器上沒有原始郵件可下載。".to_string(),
        ));
    }
    if !settings.imap_configured() {
        return Err(RawEmlError::Invalid(
            "尚未設定 IMAP 收信伺服器，請先到「帳號與 IMAP/SMTP 設定」填寫，才能從伺服器重抓原始郵件。".to_string(),
        ));
    }
    if settings.password.is_empty() {
        return Err(RawEmlError::Invalid(
            "尚未設定信箱密碼（或應用程式密碼），請先到「帳號與 IMAP/SMTP 設定」填寫。".to_string(),
        ));
    }

    let configured_folder = if settings.imap_folder.trim().is_empty() {
        "INBOX".to_string()
    } else {
        settings.imap_folder.trim().to_string()
    };
    let source_folder = email
        .imap_folder
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(&configured_folder)
        .to_string();

    let mut session = connect_imap(settings).map_err(RawEmlError::Upstream)?;
    let result = fetch_raw_eml_inner(
        &mut session,
        email,
        message_id.as_deref(),
        &source_folder,
        &configured_folder,
    );
    let _ = session.logout();
    result
}

fn fetch_raw_eml_inner(
    session: &mut imap::Session<imap::Connection>,
    email: &Email,
    message_id: Option<&str>,
    source_folder: &str,
    configured_folder: &str,
) -> Result<RawEml, RawEmlError> {
    // Fast path: exact UID in the source folder, UIDVALIDITY must still match.
    if let (Some(uid), Some(validity)) = (email.imap_uid, email.uid_validity) {
        if let Ok(mailbox) = session.examine(source_folder) {
            if mailbox.uid_validity == Some(validity) {
                if let Some(bytes) = fetch_uid_raw(session, uid) {
                    // Guard against a UID that now points at a different message.
                    let id_ok = message_id.map(|mid| raw_message_id_matches(&bytes, mid)).unwrap_or(true);
                    if id_ok {
                        let sha256 = verify_raw_hash(email.raw_sha256.as_deref(), &bytes)?;
                        let (calendar, auth) = parse_calendar_auth(&bytes);
                        return Ok(RawEml {
                            size: bytes.len() as u64,
                            bytes,
                            filename: eml_filename(&email.subject),
                            sha256,
                            imap_uid: Some(uid),
                            uid_validity: Some(validity),
                            folder: source_folder.to_string(),
                            backfill: email.raw_sha256.is_none(),
                            calendar,
                            auth,
                        });
                    }
                }
            }
        }
    }

    // Fallback: locate by Message-ID. Candidate folders first, then the rest.
    let Some(message_id) = message_id else {
        return Err(RawEmlError::NotFound(
            "伺服器上找不到這封郵件的原文（可能已被刪除或搬移），且本地沒有 Message-ID 可供搜尋。本地 Markdown 仍可正常閱讀。".to_string(),
        ));
    };
    let mut folders: Vec<String> = Vec::new();
    for folder in [source_folder, configured_folder, "INBOX"] {
        if !folders.iter().any(|f| f.eq_ignore_ascii_case(folder)) {
            folders.push(folder.to_string());
        }
    }
    if let Ok(names) = session.list(None, Some("*")) {
        for name in names.iter() {
            let folder = name.name().to_string();
            if !folder.is_empty() && !folders.iter().any(|f| f.eq_ignore_ascii_case(&folder)) {
                folders.push(folder);
            }
        }
    }
    folders.truncate(60);

    let query = message_id_search_query(message_id);
    for folder in &folders {
        let mailbox = match session.examine(folder) {
            Ok(mailbox) => mailbox,
            Err(_) => continue,
        };
        let uid_validity = mailbox.uid_validity;
        let mut uids: Vec<u32> = session
            .uid_search(&query)
            .map(|set| set.into_iter().collect())
            .unwrap_or_default();
        if uids.is_empty() {
            if let Some(uid) = scan_folder_for_message_id(session, message_id) {
                uids.push(uid);
            }
        }
        uids.sort_unstable();
        for uid in uids {
            let Some(bytes) = fetch_uid_raw(session, uid) else {
                continue;
            };
            // SEARCH is a substring match on some servers; confirm identity.
            if !raw_message_id_matches(&bytes, message_id) {
                continue;
            }
            let sha256 = verify_raw_hash(email.raw_sha256.as_deref(), &bytes)?;
            let (calendar, auth) = parse_calendar_auth(&bytes);
            return Ok(RawEml {
                size: bytes.len() as u64,
                bytes,
                filename: eml_filename(&email.subject),
                sha256,
                imap_uid: Some(uid),
                uid_validity,
                folder: folder.clone(),
                backfill: true,
                calendar,
                auth,
            });
        }
    }

    Err(RawEmlError::NotFound(
        "伺服器上找不到這封郵件的原文（可能已被刪除或搬移到其他帳號）。本地 Markdown 與附件仍可正常閱讀。".to_string(),
    ))
}

// ---------------------------------------------------------------------------
// SMTP
// ---------------------------------------------------------------------------
fn build_smtp_transport(settings: &AccountSettings) -> Result<SmtpTransport, String> {
    let host = settings.smtp_host.trim();
    if host.is_empty() {
        return Err("尚未填寫 SMTP 伺服器".to_string());
    }
    let mut builder = match settings.smtp_security.as_str() {
        "none" => SmtpTransport::builder_dangerous(host),
        "starttls" => SmtpTransport::starttls_relay(host).map_err(|e| format!("無法建立 SMTP STARTTLS 連線：{e}"))?,
        _ => SmtpTransport::relay(host).map_err(|e| format!("無法建立 SMTP TLS 連線：{e}"))?,
    };
    builder = builder.port(settings.smtp_port).timeout(Some(Duration::from_secs(30)));
    let username = settings.login_username();
    if !username.is_empty() && !settings.password.is_empty() {
        builder = builder.credentials(Credentials::new(username, settings.password.clone()));
    }
    Ok(builder.build())
}

/// Connect to the SMTP server and verify that authentication works.
pub fn test_smtp(settings: &AccountSettings) -> Result<String, String> {
    let transport = build_smtp_transport(settings)?;
    match transport.test_connection() {
        Ok(true) => Ok(format!(
            "SMTP 連線與認證成功（{}:{}）",
            settings.smtp_host.trim(),
            settings.smtp_port
        )),
        Ok(false) => Err("SMTP 伺服器有回應，但連線測試未通過".to_string()),
        Err(e) => Err(format!("SMTP 連線失敗：{e}。{IMAP_TIMEOUT_NOTE}")),
    }
}

/// Actually deliver an email through the configured SMTP server.
pub fn send_via_smtp(
    settings: &AccountSettings,
    email: &Email,
    in_reply_to: Option<&str>,
    attachments: &[(Attachment, Vec<u8>)],
) -> Result<(), String> {
    send_via_smtp_calendar(settings, email, in_reply_to, attachments, None)
}

/// Like `send_via_smtp`, plus an optional iCalendar part
/// (`text/calendar; method=...`) for RSVP replies. The calendar part is sent
/// inline (not as a file attachment) so mail clients recognise the reply.
pub fn send_via_smtp_calendar(
    settings: &AccountSettings,
    email: &Email,
    in_reply_to: Option<&str>,
    attachments: &[(Attachment, Vec<u8>)],
    calendar: Option<(&str, &str)>, // (ics text, method e.g. "REPLY")
) -> Result<(), String> {
    let from_address: lettre::Address = email
        .from
        .email
        .trim()
        .parse()
        .map_err(|_| format!("寄件人電子郵件格式無效：{}", email.from.email))?;
    let from_name = {
        let name = email.from.name.trim();
        if name.is_empty() {
            None
        } else {
            Some(name.to_string())
        }
    };
    let mut builder = Message::builder()
        .from(Mailbox::new(from_name, from_address))
        .subject(email.subject.clone());

    if let Some(id) = &email.message_id {
        let id = normalize_message_id(id);
        if !id.is_empty() {
            builder = builder.message_id(Some(format!("<{id}>")));
        }
    }
    if let Some(parent) = in_reply_to {
        let parent = normalize_message_id(parent);
        if !parent.is_empty() {
            builder = builder.in_reply_to(format!("<{parent}>"));
        }
    }
    for c in &email.to {
        if let Some(mb) = contact_to_mailbox(c) {
            builder = builder.to(mb);
        }
    }
    for c in &email.cc {
        if let Some(mb) = contact_to_mailbox(c) {
            builder = builder.cc(mb);
        }
    }
    for c in &email.bcc {
        if let Some(mb) = contact_to_mailbox(c) {
            builder = builder.bcc(mb);
        }
    }

    let plain = if email.body_md.trim().is_empty() {
        email.snippet.clone()
    } else {
        email.body_md.trim().to_string()
    };

    // Inline images referenced from the Markdown body are sent as CID parts inside a
    // multipart/related block; everything else becomes a regular attachment.
    let mut html_md = plain.clone();
    let mut inline_parts: Vec<SinglePart> = Vec::new();
    let mut file_parts: Vec<SinglePart> = Vec::new();
    for (att, bytes) in attachments {
        let is_image = att.mime.starts_with("image/");
        let email_url = format!("/api/emails/{}/attachments/{}", email.id, att.id);
        let upload_url = format!("/api/uploads/{}", att.id);
        let referenced = email.body_md.contains(&email_url) || email.body_md.contains(&upload_url);
        if is_image && referenced {
            html_md = html_md.replace(&email_url, &format!("cid:{}", att.id));
            html_md = html_md.replace(&upload_url, &format!("cid:{}", att.id));
        }
        let content_type = ContentType::parse(&att.mime)
            .unwrap_or_else(|_| ContentType::parse("application/octet-stream").expect("valid fallback content type"));
        if is_image && referenced {
            inline_parts.push(
                LettreAttachment::new_inline_with_name(att.id.clone(), att.name.clone())
                    .body(bytes.clone(), content_type),
            );
        } else if att.mime == "message/rfc822" {
            // Forwarded originals must round-trip byte-for-byte: force base64
            // (lettre would otherwise pick quoted-printable, which mail parsers
            // do not decode for message/rfc822 parts).
            match LettreBody::new_with_encoding(bytes.clone(), ContentTransferEncoding::Base64) {
                Ok(body) => file_parts.push(LettreAttachment::new(att.name.clone()).body(body, content_type)),
                Err(_) => file_parts.push(LettreAttachment::new(att.name.clone()).body(bytes.clone(), content_type)),
            }
        } else {
            file_parts.push(LettreAttachment::new(att.name.clone()).body(bytes.clone(), content_type));
        }
    }
    let html_body = markdown_to_html(&html_md);

    if let Some((ics, method)) = calendar {
        let content_type = ContentType::parse(&format!(
            "text/calendar; method={}; charset=utf-8",
            method.trim().to_ascii_uppercase()
        ))
        .unwrap_or_else(|_| ContentType::parse("text/calendar").expect("valid calendar content type"));
        file_parts.push(
            SinglePart::builder()
                .header(content_type)
                .body(ics.to_string()),
        );
    }

    let message = if inline_parts.is_empty() && file_parts.is_empty() {
        builder
            .multipart(MultiPart::alternative_plain_html(plain, html_body))
            .map_err(|e| format!("建立郵件內容失敗：{e}"))?
    } else if inline_parts.is_empty() {
        let mut root = MultiPart::mixed().multipart(MultiPart::alternative_plain_html(plain, html_body));
        for part in file_parts {
            root = root.singlepart(part);
        }
        builder.multipart(root).map_err(|e| format!("建立郵件內容失敗：{e}"))?
    } else {
        let mut related = MultiPart::related().multipart(MultiPart::alternative_plain_html(plain, html_body));
        for part in inline_parts {
            related = related.singlepart(part);
        }
        if file_parts.is_empty() {
            builder.multipart(related).map_err(|e| format!("建立郵件內容失敗：{e}"))?
        } else {
            let mut root = MultiPart::mixed().multipart(related);
            for part in file_parts {
                root = root.singlepart(part);
            }
            builder.multipart(root).map_err(|e| format!("建立郵件內容失敗：{e}"))?
        }
    };

    let transport = build_smtp_transport(settings)?;
    transport
        .send(&message)
        .map(|_| ())
        .map_err(|e| format!("SMTP 寄送失敗：{e}"))
}

fn contact_to_mailbox(c: &Contact) -> Option<Mailbox> {
    let address: lettre::Address = c.email.trim().parse().ok()?;
    let name = c.name.trim();
    let name = if name.is_empty() { None } else { Some(name.to_string()) };
    Some(Mailbox::new(name, address))
}

/// Render outgoing Markdown into a clean, mail-client friendly HTML body.
pub fn markdown_to_html(md: &str) -> String {
    let mut options = Options::empty();
    options.insert(Options::ENABLE_TABLES);
    options.insert(Options::ENABLE_STRIKETHROUGH);
    options.insert(Options::ENABLE_TASKLISTS);
    let parser = Parser::new_ext(md, options);
    let mut body = String::new();
    html::push_html(&mut body, parser);
    format!(
        "<!doctype html><html><head><meta charset=\"utf-8\"></head><body style=\"font-family:-apple-system,BlinkMacSystemFont,'Segoe UI','Noto Sans TC',sans-serif;font-size:14px;line-height:1.65;color:#1f2a24;\">{body}</body></html>"
    )
}

/// Snippet helper used by tests and callers that only need a preview before storing.
#[allow(dead_code)]
pub fn preview_snippet(body_md: &str) -> String {
    make_snippet(body_md)
}

/// Re-exported for thread grouping in the store.
#[allow(dead_code)]
pub fn subject_thread_key(subject: &str) -> String {
    normalize_subject(subject).to_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &[u8] = b"From: Alice Wang <alice@example.com>\r\n\
To: Alex Lin <alex.lin@webmaila.app>\r\n\
Cc: Bob <bob@example.com>\r\n\
Subject: =?UTF-8?B?5ris6Kmm6YO15Lu2?=\r\n\
Date: Tue, 15 Dec 2026 09:30:00 +0800\r\n\
Message-ID: <msg-123@example.com>\r\n\
In-Reply-To: <parent-1@example.com>\r\n\
References: <root-1@example.com> <parent-1@example.com>\r\n\
MIME-Version: 1.0\r\n\
Content-Type: multipart/mixed; boundary=\"outer\"\r\n\
\r\n\
--outer\r\n\
Content-Type: multipart/alternative; boundary=\"inner\"\r\n\
\r\n\
--inner\r\n\
Content-Type: text/plain; charset=utf-8\r\n\
\r\n\
Hello plain body\r\n\
\r\n\
--inner\r\n\
Content-Type: text/html; charset=utf-8\r\n\
\r\n\
<h1>Hello HTML</h1><p>This is <strong>rich</strong> mail.</p>\r\n\
\r\n\
--inner--\r\n\
\r\n\
--outer\r\n\
Content-Type: application/pdf; name=\"report.pdf\"\r\n\
Content-Disposition: attachment; filename=\"report.pdf\"\r\n\
Content-Transfer-Encoding: base64\r\n\
\r\n\
JVBERi0xLjQ=\r\n\
--outer--\r\n";

    #[test]
    fn parses_headers_body_and_attachments() {
        let msg = parse_fetched_message(SAMPLE, "INBOX", false, true, None, Some(42), Some(7)).unwrap();
        assert_eq!(msg.message_id.as_deref(), Some("msg-123@example.com"));
        assert_eq!(msg.dedupe_key, "msg-123@example.com");
        assert_eq!(msg.subject, "測試郵件");
        assert_eq!(msg.from.name, "Alice Wang");
        assert_eq!(msg.from.email, "alice@example.com");
        assert_eq!(msg.to.len(), 1);
        assert_eq!(msg.cc[0].email, "bob@example.com");
        assert!(msg.read == false);
        assert!(msg.starred == true);
        assert_eq!(msg.references, vec!["root-1@example.com", "parent-1@example.com"]);
        assert_eq!(msg.in_reply_to, vec!["parent-1@example.com"]);
        assert_eq!(msg.date.to_rfc3339(), "2026-12-15T01:30:00+00:00");
        // HTML is converted to Markdown.
        assert!(msg.body_md.contains("Hello HTML"));
        assert!(msg.body_md.contains("**rich**") || msg.body_md.contains("<strong>rich</strong>"));
        assert_eq!(msg.attachments.len(), 1);
        assert_eq!(msg.attachments[0].name, "report.pdf");
        assert_eq!(msg.attachments[0].mime, "application/pdf");
        assert_eq!(msg.attachments[0].bytes, b"%PDF-1.4");
        assert_eq!(msg.imap_uid, Some(42));
        assert_eq!(msg.uid_validity, Some(7));
        assert_eq!(msg.raw_size, SAMPLE.len() as u64);
        assert_eq!(msg.raw_sha256.len(), 64);
    }

    #[test]
    fn plain_text_fallback_and_content_hash_dedupe() {
        let raw = b"From: bob@example.com\r\nTo: alex.lin@webmaila.app\r\nSubject: Plain\r\nDate: Tue, 15 Dec 2026 10:00:00 +0000\r\n\r\nJust text body\r\n";
        let msg = parse_fetched_message(raw, "INBOX", true, false, None, None, None).unwrap();
        assert_eq!(msg.message_id, None);
        assert!(msg.dedupe_key.starts_with("raw-"));
        assert_eq!(msg.body_md, "Just text body");
        assert!(msg.read);
        assert_eq!(msg.from.email, "bob@example.com");
        // Same content gives the same dedupe key.
        let again = parse_fetched_message(raw, "INBOX", true, false, None, None, None).unwrap();
        assert_eq!(again.dedupe_key, msg.dedupe_key);
    }

    #[test]
    fn markdown_to_html_renders_markup() {
        let out = markdown_to_html("# 標題\n\n**粗體** 與 [連結](https://example.com)\n\n- 項目一\n- 項目二");
        assert!(out.contains("<h1>標題</h1>"));
        assert!(out.contains("<strong>粗體</strong>"));
        assert!(out.contains("href=\"https://example.com\""));
        assert!(out.contains("<li>項目一</li>"));
    }


    #[test]
    fn eml_filename_sanitizes_subject() {
        assert_eq!(eml_filename("2027 投資報告初稿 — 請確認"), "2027 投資報告初稿 — 請確認.eml");
        assert_eq!(eml_filename("a/b\\c:d*e?f\"g<h>i|j"), "a b c d e f g h i j.eml");
        assert_eq!(eml_filename("   "), "原始郵件.eml");
        assert_eq!(eml_filename("..."), "原始郵件.eml");
        let long = "標".repeat(120);
        assert_eq!(eml_filename(&long).chars().count(), 84);
    }

    #[test]
    fn message_id_search_query_escapes() {
        assert_eq!(
            message_id_search_query("<msg-123@example.com>"),
            "HEADER Message-ID \"<msg-123@example.com>\""
        );
        assert_eq!(
            message_id_search_query("we\"ird\\id@example.com"),
            "HEADER Message-ID \"<we\\\"ird\\\\id@example.com>\""
        );
    }

    #[test]
    fn raw_hash_verification() {
        let sha = verify_raw_hash(None, b"hello").unwrap();
        assert_eq!(sha.len(), 64);
        assert!(verify_raw_hash(Some(&sha), b"hello").is_ok());
        assert!(verify_raw_hash(Some(&sha.to_uppercase()), b"hello").is_ok());
        match verify_raw_hash(Some(&sha), b"tampered") {
            Err(RawEmlError::HashMismatch(_)) => {}
            other => panic!("expected hash mismatch, got {other:?}"),
        }
    }

    #[test]
    fn incremental_sync_decision() {
        let state = SyncState {
            account: "ming@example.com".to_string(),
            folder: "INBOX".to_string(),
            uid_validity: Some(99),
            last_uid: 123,
            updated_at: String::new(),
        };
        // Same account/folder/UIDVALIDITY -> incremental from last_uid.
        assert_eq!(
            incremental_from(Some(&state), "ming@example.com", "INBOX", Some(99)),
            Some(123)
        );
        // UIDVALIDITY changed -> full fetch.
        assert_eq!(incremental_from(Some(&state), "ming@example.com", "INBOX", Some(100)), None);
        // Account or folder changed -> full fetch.
        assert_eq!(incremental_from(Some(&state), "hua@example.com", "INBOX", Some(99)), None);
        assert_eq!(incremental_from(Some(&state), "ming@example.com", "Archive", Some(99)), None);
        // No saved state / server without UIDVALIDITY -> full fetch.
        assert_eq!(incremental_from(None, "ming@example.com", "INBOX", Some(99)), None);
        assert_eq!(incremental_from(Some(&state), "ming@example.com", "INBOX", None), None);
        // last_uid 0 means nothing synced yet -> full fetch.
        let fresh = SyncState { last_uid: 0, ..state.clone() };
        assert_eq!(incremental_from(Some(&fresh), "ming@example.com", "INBOX", Some(99)), None);
    }

    #[test]
    fn parses_authentication_results_pass_and_fail() {
        let raw = b"From: a@example.com\r\nAuthentication-Results: mx.webmaila.test; dkim=pass header.d=example.com header.s=sel1; spf=pass smtp.mailfrom=example.com; dmarc=pass header.from=example.com\r\nDKIM-Signature: v=1; a=rsa-sha256; d=example.com; s=sel1; h=from; bh=abc=; b=def=\r\nSubject: x\r\n\r\nbody\r\n";
        let auth = parse_auth_results(raw).unwrap();
        assert_eq!(auth.source, "server");
        assert_eq!(auth.dkim.as_ref().unwrap().result, "pass");
        assert_eq!(auth.dkim.as_ref().unwrap().domain.as_deref(), Some("example.com"));
        assert_eq!(auth.spf.as_ref().unwrap().result, "pass");
        assert_eq!(auth.spf.as_ref().unwrap().domain.as_deref(), Some("example.com"));
        assert_eq!(auth.dmarc.as_ref().unwrap().result, "pass");
        assert!(auth.dkim_signed);
        assert_eq!(auth.dkim_domain.as_deref(), Some("example.com"));

        let raw_fail = b"From: a@evil.example\r\nAuthentication-Results: mx.test; dkim=fail (signature did not verify) header.d=example.com; spf=softfail smtp.mailfrom=evil.example; dmarc=fail header.from=example.com\r\nSubject: x\r\n\r\nbody\r\n";
        let auth = parse_auth_results(raw_fail).unwrap();
        assert_eq!(auth.dkim.as_ref().unwrap().result, "fail");
        assert_eq!(auth.spf.as_ref().unwrap().result, "softfail");
        assert_eq!(auth.dmarc.as_ref().unwrap().result, "fail");
        assert!(!auth.dkim_signed);
    }

    #[test]
    fn auth_results_topmost_wins_and_signed_only_is_not_pass() {
        // Topmost header is the receiving server's verdict; a lower forged
        // "pass" header must not override it.
        let raw = b"From: a@example.com\r\nAuthentication-Results: mx.test; dkim=fail header.d=example.com\r\nAuthentication-Results: forged; dkim=pass header.d=example.com; spf=pass smtp.mailfrom=example.com\r\nSubject: x\r\n\r\nbody\r\n";
        let auth = parse_auth_results(raw).unwrap();
        assert_eq!(auth.dkim.as_ref().unwrap().result, "fail");
        assert!(auth.spf.is_none());
        assert!(auth.raw.contains("forged"));

        let signed_only = b"From: a@example.com\r\nDKIM-Signature: v=1; d=example.com; s=s1; bh=x=; b=y=\r\nSubject: x\r\n\r\nbody\r\n";
        let auth = parse_auth_results(signed_only).unwrap();
        assert!(auth.dkim.is_none());
        assert!(auth.dkim_signed);
        assert_eq!(auth.dkim_domain.as_deref(), Some("example.com"));

        assert!(parse_auth_results(b"From: a@example.com\r\nSubject: x\r\n\r\nbody\r\n").is_none());
    }

    #[test]
    fn parses_calendar_invite_message_and_keeps_ics_attachment() {
        let ics = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nMETHOD:REQUEST\r\nBEGIN:VEVENT\r\nUID:evt-1@webmaila.test\r\nSEQUENCE:0\r\nDTSTART;TZID=Asia/Taipei:20261225T100000\r\nDTEND;TZID=Asia/Taipei:20261225T110000\r\nSUMMARY:會議\r\nORGANIZER;CN=李小華:mailto:hua.li@webmaila.test\r\nATTENDEE;CN=王小明;PARTSTAT=NEEDS-ACTION:mailto:ming.wang@webmaila.test\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";
        let raw = format!(
            "From: hua.li@webmaila.test\r\nTo: ming.wang@webmaila.test\r\nSubject: 邀請\r\nMessage-ID: <inv-1@webmaila.test>\r\nMIME-Version: 1.0\r\nContent-Type: multipart/alternative; boundary=\"b1\"\r\n\r\n--b1\r\nContent-Type: text/plain; charset=utf-8\r\n\r\n請參加會議\r\n--b1\r\nContent-Type: text/calendar; method=REQUEST; charset=utf-8\r\n\r\n{ics}--b1--\r\n"
        );
        let msg = parse_fetched_message(raw.as_bytes(), "INBOX", false, false, None, Some(5), Some(9)).unwrap();
        let cal = msg.calendar.expect("calendar parsed");
        assert_eq!(cal.uid, "evt-1@webmaila.test");
        assert_eq!(cal.method, "REQUEST");
        assert_eq!(cal.timezone.as_deref(), Some("Asia/Taipei"));
        assert!(msg.body_md.contains("請參加會議"));
        assert!(!msg.body_md.contains("BEGIN:VCALENDAR"));
        assert!(
            msg.attachments.iter().any(|a| a.name.ends_with(".ics")),
            "ics kept as attachment: {:?}",
            msg.attachments.iter().map(|a| &a.name).collect::<Vec<_>>()
        );
    }
}
