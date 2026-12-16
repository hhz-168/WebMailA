//! Real mail transport: IMAP inbox syncing into the Markdown vault and SMTP delivery.

use crate::markdown::{html_to_markdown, make_snippet};
use crate::model::{normalize_subject, Attachment, Contact, Email};
use crate::settings::AccountSettings;
use crate::store::Store;
use chrono::{DateTime, TimeZone, Utc};
use imap::types::Flag;
use imap::{ClientBuilder, ConnectionMode, TlsKind};
use lettre::message::header::ContentType;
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
}

// ---------------------------------------------------------------------------
// IMAP
// ---------------------------------------------------------------------------
fn connect_imap(settings: &AccountSettings) -> Result<imap::Session<imap::Connection>, String> {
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

/// Fetch the latest `sync_limit` messages of the configured folder, then import them into
/// the Markdown vault (deduplicated by Message-ID).
pub fn sync_mailbox(store: &Store, settings: &AccountSettings) -> Result<SyncReport, String> {
    let folder = if settings.imap_folder.trim().is_empty() { "INBOX" } else { settings.imap_folder.trim() }.to_string();
    let limit = settings.sync_limit.clamp(1, 1000);
    let mut session = connect_imap(settings)?;

    let mailbox = session
        .select(&folder)
        .map_err(|e| format!("無法開啟 IMAP 資料夾「{folder}」：{e}"))?;
    let exists = mailbox.exists;
    let mut report = SyncReport {
        folder: folder.clone(),
        total_in_mailbox: exists,
        fetched: 0,
        added: 0,
        updated: 0,
        skipped: 0,
        errors: Vec::new(),
    };
    if exists == 0 {
        let _ = session.logout();
        return Ok(report);
    }

    let start = exists.saturating_sub(limit.saturating_sub(1)).max(1);
    let range = format!("{start}:*");
    let fetches = session
        .fetch(&range, "(UID FLAGS INTERNALDATE BODY.PEEK[])")
        .map_err(|e| format!("下載郵件失敗：{e}"))?;

    let mut incoming: Vec<IncomingMessage> = Vec::new();
    for fetch in fetches.iter() {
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
        match parse_fetched_message(raw, &folder, seen, flagged, internal_date) {
            Some(msg) => {
                report.fetched += 1;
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
        .find(|s| !s.trim().is_empty());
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
        } else {
            file_parts.push(LettreAttachment::new(att.name.clone()).body(bytes.clone(), content_type));
        }
    }
    let html_body = markdown_to_html(&html_md);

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
        let msg = parse_fetched_message(SAMPLE, "INBOX", false, true, None).unwrap();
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
    }

    #[test]
    fn plain_text_fallback_and_content_hash_dedupe() {
        let raw = b"From: bob@example.com\r\nTo: alex.lin@webmaila.app\r\nSubject: Plain\r\nDate: Tue, 15 Dec 2026 10:00:00 +0000\r\n\r\nJust text body\r\n";
        let msg = parse_fetched_message(raw, "INBOX", true, false, None).unwrap();
        assert_eq!(msg.message_id, None);
        assert!(msg.dedupe_key.starts_with("raw-"));
        assert_eq!(msg.body_md, "Just text body");
        assert!(msg.read);
        assert_eq!(msg.from.email, "bob@example.com");
        // Same content gives the same dedupe key.
        let again = parse_fetched_message(raw, "INBOX", true, false, None).unwrap();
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
}
