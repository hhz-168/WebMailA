//! Real mail transport: IMAP inbox syncing into the Markdown vault and SMTP delivery.

use crate::markdown::{html_to_markdown, make_snippet};
use crate::calendar::parse_calendar_invite;
use crate::model::{
    decode_modified_utf7, encode_modified_utf7, folder_names_equal, local_folder_id, normalize_subject,
    path_is_in_subtree, rewrite_path_prefix, validate_folder_segment, Attachment, AuthMethodResult,
    AuthResults, CalendarInvite, Contact, Email, FolderOpResult, ImapLocation, ServerFolderDef,
};
use crate::settings::AccountSettings;
use crate::store::{ServerFlagEntry, Store};
use chrono::{DateTime, TimeZone, Utc};
use imap::types::Flag;
use imap::{ClientBuilder, ConnectionMode, TlsKind};
use lettre::message::header::{ContentTransferEncoding, ContentType};
use lettre::message::Body as LettreBody;
use lettre::message::{Attachment as LettreAttachment, Mailbox, MultiPart, SinglePart};
use lettre::transport::smtp::authentication::{Credentials, Mechanism};
use lettre::{Message, SmtpTransport, Transport};
use mail_parser::{AddressList, MessageParser, PartKind};
use pulldown_cmark::{html, Event, Options, Parser, Tag, TagEnd};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::time::{Duration, SystemTime};

const IMAP_TIMEOUT_NOTE: &str = "請確認伺服器位址、連接埠、加密方式與帳號密碼（部分信箱需要「應用程式密碼」）";

// ---------------------------------------------------------------------------
// Shared import models
// ---------------------------------------------------------------------------
#[derive(Clone, Debug)]
pub struct IncomingAttachment {
    pub name: String,
    pub mime: String,
    pub bytes: Vec<u8>,
    /// MIME Content-ID (without angle brackets) for inline parts
    /// referenced as `cid:` from the HTML body.
    pub content_id: Option<String>,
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
    /// Server folder name the message was fetched from.
    pub folder: String,
    /// Local view id that server folder maps to (inbox/sent/.../imap:<name>).
    pub local_folder: String,
    pub from: Contact,
    pub from_all: Vec<Contact>,
    pub reply_to: Vec<Contact>,
    pub to: Vec<Contact>,
    pub cc: Vec<Contact>,
    pub subject: String,
    pub date: DateTime<Utc>,
    /// Sender Date header was implausible; `date` is INTERNALDATE/now.
    pub date_suspect: bool,
    pub read: bool,
    pub starred: bool,
    /// Custom IMAP keywords on the server copy (label sync: $WMA1-*,
    /// Thunderbird $labelN, foreign keywords kept for reference).
    pub keywords: Vec<String>,
    pub body_md: String,
    /// Original HTML body (capped), stored beside the vault `.md`
    /// for the original-HTML reader view. `None` for plain-text
    /// mail or HTML beyond the storage cap.
    pub body_html: Option<String>,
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
    /// Account identity stamped at sync time (see
    /// `AccountSettings::account_key`); `None` when parsed standalone.
    pub account_key: Option<String>,
    /// Non-fatal import warnings (oversized attachment skipped etc.).
    /// The message still imports and the sync cursor still advances.
    pub warnings: Vec<String>,
    /// Imported from a local .eml file: no server location, no
    /// account stamp, never queued for flag write-back and never
    /// treated as synced mail (no .eml re-fetch from a server).
    pub local_only: bool,
}

/// Import caps for poison mail: one message must not bloat the index,
/// the vault, or memory beyond these bounds.
pub(crate) const MAX_SUBJECT_CHARS: usize = 1000;
pub(crate) const MAX_RECIPIENTS_PER_FIELD: usize = 200;
pub(crate) const MAX_ATTACHMENTS_PER_MESSAGE: usize = 100;
pub(crate) const MAX_ATTACHMENT_TOTAL_BYTES: usize = 50 * 1024 * 1024;
pub(crate) const MAX_RAW_BYTES_FOR_ATTACHMENTS: usize = 64 * 1024 * 1024;
pub(crate) const MAX_BODY_CHARS: usize = 1_000_000;
/// Original-HTML sidecar storage cap; larger HTML still converts
/// to Markdown but is not kept for the HTML view.
pub(crate) const MAX_HTML_STORAGE_BYTES: usize = 2_000_000;

pub(crate) fn truncate_chars(value: String, max: usize) -> String {
    if value.chars().count() <= max {
        value
    } else {
        value.chars().take(max).collect()
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FolderSyncReport {
    pub folder: String,
    pub local_folder: String,
    pub total_in_mailbox: u32,
    pub fetched: usize,
    pub added: usize,
    pub updated: usize,
    pub skipped: usize,
    /// Records changed by server-side move/delete reconciliation.
    pub reconciled: usize,
    /// Messages whose read/star/labels changed from server flag reconcile.
    #[serde(default)]
    pub flags_changed: usize,
    pub errors: Vec<String>,
    /// True when this run only fetched UIDs newer than the saved sync state.
    pub incremental: bool,
    /// Highest IMAP UID now covered by the saved sync state (0 when unknown).
    pub last_uid: u32,
    /// Older messages backfilled this run because syncLimit was raised
    /// beyond the previously covered window.
    #[serde(default)]
    pub backfilled: usize,
}

/// Aggregate report for a multi-folder sync. The flat fields are totals
/// across folders (kept for older clients); `folders` has the breakdown.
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
    pub incremental: bool,
    pub last_uid: u32,
    /// Messages whose read/star/labels changed from server flag reconcile.
    #[serde(default)]
    pub flags_changed: usize,
    /// Keyword label-sync support on this server (None = not probed).
    #[serde(default)]
    pub label_sync_supported: Option<bool>,
    #[serde(default)]
    pub folders: Vec<FolderSyncReport>,
    /// Total older messages backfilled after a syncLimit raise.
    #[serde(default)]
    pub backfilled: usize,
    /// Non-error explanations (e.g. queued flag ops that turned out to
    /// be already applied / gone on the server and were auto-cleared).
    /// Kept out of `errors` so they never block flag reconcile.
    #[serde(default)]
    pub notices: Vec<String>,
}

impl SyncReport {
    fn aggregate(folders: Vec<FolderSyncReport>) -> Self {
        let mut report = SyncReport {
            folder: folders
                .iter()
                .map(|f| f.folder.clone())
                .collect::<Vec<_>>()
                .join(", "),
            total_in_mailbox: folders.iter().map(|f| f.total_in_mailbox).sum(),
            fetched: folders.iter().map(|f| f.fetched).sum(),
            added: folders.iter().map(|f| f.added).sum(),
            updated: folders.iter().map(|f| f.updated).sum(),
            skipped: folders.iter().map(|f| f.skipped).sum(),
            errors: folders.iter().flat_map(|f| f.errors.clone()).collect(),
            incremental: !folders.is_empty() && folders.iter().all(|f| f.incremental),
            last_uid: folders.iter().map(|f| f.last_uid).max().unwrap_or(0),
            flags_changed: folders.iter().map(|f| f.flags_changed).sum(),
            label_sync_supported: None,
            backfilled: folders.iter().map(|f| f.backfilled).sum(),
            notices: Vec::new(),
            folders,
        };
        if report.folder.is_empty() {
            report.folder = "INBOX".to_string();
        }
        report
    }
}

// ---------------------------------------------------------------------------
// IMAP
// ---------------------------------------------------------------------------
/// Per-read IMAP timeout. Without it a half-open connection (server
/// greeted, then went silent — NAT drop, dead host) blocks LOGIN /
/// FETCH / IDLE-DONE forever, holding the sync lock and wedging every
/// later sync. 60s of *silence* between reads is far beyond a healthy
/// server's behaviour even mid-FETCH of a large mailbox (data streams
/// continuously), and IDLE waits set their own shorter wake timeout.
pub(crate) const IMAP_READ_TIMEOUT: Duration = Duration::from_secs(60);

/// Stream wrapper that guarantees a read timeout is always armed.
///
/// The imap crate exposes `SetReadTimeout` on the boxed connection but
/// no write timeout (writes are small commands; APPEND is the only
/// large one), and its IDLE `wait_while` *clears* the read timeout to
/// `None` when it returns — after which the handle's Drop writes DONE
/// and reads the tagged response with no timeout at all, hanging
/// forever on a half-open connection. Translating `None` back to the
/// default here keeps every phase bounded, IDLE included, while the
/// crate's own short IDLE wake timeout still passes through.
struct TimeoutStream {
    inner: imap::Connection,
    default_timeout: Duration,
}

impl std::io::Read for TimeoutStream {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        self.inner.read(buf)
    }
}

impl std::io::Write for TimeoutStream {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.inner.write(buf)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.inner.flush()
    }
}

impl imap::extensions::idle::SetReadTimeout for TimeoutStream {
    fn set_read_timeout(&mut self, timeout: Option<Duration>) -> imap::Result<()> {
        self.inner
            .set_read_timeout(Some(timeout.unwrap_or(self.default_timeout)))
    }
}

pub(crate) fn connect_imap(settings: &AccountSettings) -> Result<imap::Session<imap::Connection>, String> {
    connect_imap_with_timeout(settings, IMAP_READ_TIMEOUT)
}

fn connect_imap_with_timeout(
    settings: &AccountSettings,
    read_timeout: Duration,
) -> Result<imap::Session<imap::Connection>, String> {
    // OAuth auth rejection (token revoked/rotated server-side while our
    // cache still calls it fresh): invalidate the rejected token,
    // force one refresh, and retry the login exactly once. Password
    // mode never retries (a wrong password stays wrong and repeated
    // attempts can lock the account).
    match connect_imap_once(settings, read_timeout) {
        Ok(session) => Ok(session),
        Err(err) if settings.is_microsoft_oauth() && err.auth_rejected => {
            if let Some(token) = &err.rejected_token {
                crate::oauth::invalidate_access_token(token);
            }
            connect_imap_once(settings, read_timeout).map_err(|e| e.message)
        }
        Err(err) => Err(err.message),
    }
}

struct ImapConnectError {
    message: String,
    /// The server refused the credentials (tagged NO/BAD on LOGIN or
    /// AUTHENTICATE), as opposed to a transport failure.
    auth_rejected: bool,
    rejected_token: Option<String>,
}

fn connect_imap_once(
    settings: &AccountSettings,
    read_timeout: Duration,
) -> Result<imap::Session<imap::Connection>, ImapConnectError> {
    let plain = |message: String| ImapConnectError { message, auth_rejected: false, rejected_token: None };
    let host = settings.imap_host.trim();
    if host.is_empty() {
        return Err(plain("尚未填寫 IMAP 伺服器".to_string()));
    }
    let username = settings.login_username();
    if username.is_empty() {
        return Err(plain("尚未填寫帳號電子郵件".to_string()));
    }
    let mode = match settings.imap_security.as_str() {
        "starttls" => ConnectionMode::StartTls,
        "none" => ConnectionMode::Plaintext,
        _ => ConnectionMode::Tls,
    };
    // ClientBuilder owns TCP connect + TLS + greeting and offers no
    // timeout knob for that phase; the read timeout is armed on the
    // stream immediately afterwards, before LOGIN, so a server that
    // greets then goes silent fails (and releases the sync lock)
    // instead of hanging. `into_inner` discards the greeting read
    // buffer: a compliant server sends nothing more before LOGIN.
    let client = ClientBuilder::new(host, settings.imap_port)
        .mode(mode)
        .tls_kind(TlsKind::Rust)
        .connect()
        .map_err(|e| plain(format!("無法連線到 IMAP {host}:{}（{e}）。{IMAP_TIMEOUT_NOTE}", settings.imap_port)))?;
    let stream = client
        .into_inner()
        .map_err(|e| plain(format!("無法連線到 IMAP {host}:{}（{e}）。{IMAP_TIMEOUT_NOTE}", settings.imap_port)))?;
    let mut stream = TimeoutStream {
        inner: stream,
        default_timeout: read_timeout,
    };
    use imap::extensions::idle::SetReadTimeout as _;
    stream
        .set_read_timeout(Some(read_timeout))
        .map_err(|e| plain(format!("無法連線到 IMAP {host}:{}（{e}）。{IMAP_TIMEOUT_NOTE}", settings.imap_port)))?;
    let client = imap::Client::new(Box::new(stream) as imap::Connection);
    let mut session = if settings.is_microsoft_oauth() {
        // Personal Hotmail/Outlook.com: XOAUTH2 only. The access token
        // is resolved centrally (cache + single-flight refresh +
        // rotation persistence); refresh failure already carries the
        // "sign in with Microsoft again" message.
        let access_token = crate::oauth::ensure_access_token(settings).map_err(plain)?;
        let authenticator = crate::oauth::Xoauth2Authenticator::new(&username, &access_token);
        client.authenticate("XOAUTH2", &authenticator).map_err(|(e, _)| ImapConnectError {
            message: format!(
                "IMAP Microsoft OAuth2 登入失敗（{username}）：{e}。請確認 Outlook.com 已開啟 IMAP 存取，且授權未被撤銷；若持續失敗，請重新使用 Microsoft 帳號登入"
            ),
            auth_rejected: matches!(e, imap::Error::No(_) | imap::Error::Bad(_)),
            rejected_token: Some(access_token.clone()),
        })?
    } else {
        client
            .login(&username, &settings.password)
            .map_err(|(e, _)| plain(format!("IMAP 登入失敗（{username}）：{e}。{IMAP_TIMEOUT_NOTE}")))?
    };
    send_imap_id(&mut session, settings);
    Ok(session)
}

/// RFC 2971 ID command after login. NetEase (163/126) servers reject
/// or flag clients that never identify themselves ("Unsafe Login");
/// QQ and others accept it too. Best-effort: servers without ID
/// support answer BAD, which must not fail an otherwise good login.
fn imap_id_command(email: &str) -> String {
    // RFC 2971 field list; NetEase's Unsafe-Login check expects the
    // support-email field too. The address is quoted-string escaped
    // and dropped entirely if it contains controls/quotes.
    let email = email.trim();
    let support = if !email.is_empty()
        && email.contains('@')
        && !email.chars().any(|c| c.is_control() || c == '"' || c == '\\' || c.is_whitespace())
    {
        format!(" \"support-email\" \"{email}\"")
    } else {
        String::new()
    };
    format!(
        "ID (\"name\" \"WebMailA\" \"version\" \"{}\" \"vendor\" \"WebMailA\"{support})",
        env!("CARGO_PKG_VERSION")
    )
}

fn send_imap_id(session: &mut imap::Session<imap::Connection>, settings: &AccountSettings) {
    let _ = session.run_command_and_check_ok(imap_id_command(&settings.email));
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

// ---------------------------------------------------------------------------
// IMAP command safety helpers
// ---------------------------------------------------------------------------

/// True when `flag` is safe to interpolate into a STORE flag list: either
/// a system flag (`\` + ASCII letters, e.g. `\Seen`) or a keyword made
/// only of RFC 3501 atom characters. Anything else (spaces, parentheses,
/// quotes, CR/LF, non-ASCII, `\*`) could break out of the flag list and
/// inject extra command text, so callers drop such ops instead.
fn valid_store_flag(flag: &str) -> bool {
    if let Some(system) = flag.strip_prefix('\\') {
        return !system.is_empty() && system.chars().all(|c| c.is_ascii_alphabetic());
    }
    !flag.is_empty()
        && flag.bytes().all(|b| {
            // atom-char = <any CHAR except atom-specials>; atom-specials
            // are "(" / ")" / "{" / SP / CTL / "%" / "*" / '"' / "\" / "]".
            b.is_ascii_graphic() && !matches!(b, b'(' | b')' | b'{' | b'%' | b'*' | b'"' | b'\\' | b']')
        })
}

/// Quote a mailbox name as an IMAP quoted string. The imap crate's
/// `uid_copy` interpolates the mailbox unquoted (unlike `uid_mv`, which
/// validates/quotes), so a folder name containing a space fails and one
/// containing CR/LF could inject a second command. Control characters
/// are rejected outright; `\` and `"` are escaped.
fn quote_mailbox(name: &str) -> Result<String, String> {
    if name.is_empty() || name.chars().any(|c| c.is_control()) {
        return Err(format!("資料夾名稱「{name}」含有不合法字元，無法在伺服器上操作"));
    }
    Ok(format!("\"{}\"", name.replace('\\', "\\\\").replace('"', "\\\"")))
}

/// UID COPY with a properly quoted destination (see [`quote_mailbox`]).
/// `run_command_and_check_ok` is the crate's public raw-command entry
/// point on `Session`; plain `run_command` only writes without reading
/// the tagged response, so it must not be used here.
fn uid_copy_quoted(
    session: &mut imap::Session<imap::Connection>,
    uid: u32,
    target_folder: &str,
) -> Result<(), String> {
    let quoted = quote_mailbox(target_folder)?;
    session
        .run_command_and_check_ok(format!("UID COPY {uid} {quoted}"))
        .map_err(|e| format!("伺服器複製郵件失敗（UID COPY）：{e}"))
}

/// Refuse a UID-addressed write when the recorded UIDVALIDITY does not
/// match the SELECTed mailbox (or either side is unknown): after a
/// UIDVALIDITY change the same UID number is a different message, so
/// STORE/MOVE/DELETE would hit the wrong mail.
fn check_uid_validity(
    recorded: Option<u32>,
    current: Option<u32>,
    folder: &str,
) -> Result<(), String> {
    match (recorded, current) {
        (Some(recorded), Some(current)) if recorded == current => Ok(()),
        (Some(_), Some(_)) => Err(format!(
            "資料夾「{folder}」的 UIDVALIDITY 已變更，本地記錄的 UID 可能指向別封郵件，請先同步再操作"
        )),
        _ => Err(format!(
            "資料夾「{folder}」缺少 UIDVALIDITY 記錄，無法確認 UID 指向正確郵件，請先同步再操作"
        )),
    }
}

/// Confirm a UID still exists in the SELECTed mailbox. UID MOVE/COPY/
/// STORE/EXPUNGE against a nonexistent UID return OK on many servers,
/// which would falsely report success for mail that is already gone.
fn uid_exists(session: &mut imap::Session<imap::Connection>, uid: u32) -> Result<bool, String> {
    let fetches = session
        .uid_fetch(uid.to_string(), "(UID)")
        .map_err(|e| format!("確認郵件是否存在失敗（UID {uid}）：{e}"))?;
    Ok(fetches.iter().any(|f| f.uid == Some(uid)))
}

fn require_uid_exists(
    session: &mut imap::Session<imap::Connection>,
    uid: u32,
    folder: &str,
) -> Result<(), String> {
    if uid_exists(session, uid)? {
        Ok(())
    } else {
        Err(format!(
            "郵件已不存在於伺服器資料夾「{folder}」（UID {uid}，可能已被其他裝置移動或刪除），請先同步"
        ))
    }
}

/// Keyword-creation support from PERMANENTFLAGS: only `\*`
/// (`Flag::MayCreate`) means new keywords may be created. A `Custom`
/// entry merely lists a keyword that already exists on some message;
/// it does not prove the server accepts creating new ones.
fn keyword_support_from_permanent_flags(
    has_may_create: bool,
    permanent_flags_empty: bool,
) -> Option<bool> {
    if has_may_create {
        Some(true)
    } else if permanent_flags_empty {
        None
    } else {
        Some(false)
    }
}

/// Aggregate per-folder PERMANENTFLAGS probes: keyword support is a
/// per-mailbox property, so one folder without `\*` must not globally
/// degrade label sync (its ops fail per-group and stay queued).
/// Only when every probed folder lacks `\*` (e.g. Gmail) is the server
/// treated as keyword-unsupported.
fn aggregate_keyword_support(probes: &[Option<bool>]) -> Option<bool> {
    if probes.iter().any(|probe| *probe == Some(true)) {
        Some(true)
    } else if probes.iter().any(|probe| *probe == Some(false)) {
        Some(false)
    } else {
        None
    }
}

/// UID range for an incremental fetch, or `None` when no newer UID can
/// exist (`last_uid == u32::MAX`: `MAX + 1` is not a valid nz-number).
fn incremental_fetch_range(last_uid: u32) -> Option<String> {
    last_uid.checked_add(1).map(|next| format!("{next}:*"))
}

/// Highest UID the saved sync state may advance to after one fetch batch.
///
/// Two failure kinds are treated differently:
/// * Parse failures (`parse_failed_uids`) are deterministic for the same
///   bytes: re-fetching the poison message every sync would wedge the
///   folder forever (every later sync re-downloads it and the cursor
///   never moves). The caller records the failure in the sync report
///   and the cursor advances past it; the message is skipped, not
///   imported.
/// * Other failures (`blocking_failed_uids`, e.g. the server returned a
///   FETCH with no body) may be transient: advancement stops below the
///   lowest such UID so the next sync retries it (successes above it
///   are re-fetched and deduped). A failure with unknown UID blocks
///   advancement entirely, since there is no UID to advance past.
///
/// `base` is the previous `last_uid` for incremental fetches and 0 for a
/// latest-`limit` fetch.
fn advance_last_uid(
    base: u32,
    success_uids: &[u32],
    parse_failed_uids: &[u32],
    blocking_failed_uids: &[u32],
    unknown_uid_failure: bool,
) -> u32 {
    if unknown_uid_failure {
        return base;
    }
    // Backfill failures sit at/below `base`: their retry is governed by
    // oldest_uid, so they must not freeze the new-mail cursor (a
    // permanently body-less old message would re-download every new
    // message on every sync).
    let cap = blocking_failed_uids.iter().copied().filter(|uid| *uid > base).min();
    success_uids
        .iter()
        .chain(parse_failed_uids.iter())
        .copied()
        .filter(|uid| cap.map(|cap| *uid < cap).unwrap_or(true))
        .max()
        .unwrap_or(base)
        .max(base)
}

/// Whether folder reconciliation may run after a sync.
///
/// - No trustworthy present-UID snapshot (`present` is `None`, e.g.
///   `UID SEARCH ALL` failed): never reconcile — an empty/partial set
///   would strip every location.
/// - UIDVALIDITY changed and old locations are being retained
///   (`deferred`): only reconcile once a fetch covered the whole
///   folder (`full_coverage`), so every surviving message was
///   re-imported under the new validity first. Otherwise the store
///   would drop every not-yet-refetched old-validity location.
fn reconcile_allowed(present_available: bool, deferred: bool, full_coverage: bool) -> bool {
    present_available && (!deferred || full_coverage)
}

// ---------------------------------------------------------------------------
// Folder discovery (LIST + SPECIAL-USE + STATUS)
// ---------------------------------------------------------------------------

/// One server folder as shown in the settings folder picker.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImapFolderInfo {
    /// Server folder name (wire form; stored in settings when checked).
    pub name: String,
    /// Human-readable name (modified UTF-7 decoded).
    pub display_name: String,
    pub delimiter: Option<String>,
    /// sent | drafts | trash | junk | archive | all | flagged
    pub special_use: Option<String>,
    /// True when `special_use` is a real LIST attribute, not a guess.
    #[serde(default)]
    pub special_use_from_attributes: bool,
    /// Local view id this folder maps to.
    pub local_id: String,
    pub selectable: bool,
    pub messages: Option<u32>,
    pub unseen: Option<u32>,
    /// Checked in the current settings (or a sensible default when the
    /// settings have never stored a folder list).
    pub selected: bool,
}

impl ImapFolderInfo {
    pub fn def(&self) -> ServerFolderDef {
        ServerFolderDef {
            name: self.name.clone(),
            display_name: self.display_name.clone(),
            delimiter: self.delimiter.clone(),
            special_use: self.special_use.clone(),
            special_use_from_attributes: self.special_use_from_attributes,
            local_id: self.local_id.clone(),
            selectable: self.selectable,
        }
    }
}

/// Guess SPECIAL-USE from a conventional folder name (servers without
/// RFC 6154). Matches the leaf segment, case-insensitively.
pub fn guess_special_use(name: &str, delimiter: Option<&str>) -> Option<&'static str> {
    let leaf = match delimiter {
        Some(d) if !d.is_empty() => name.rsplit(d).next().unwrap_or(name),
        _ => name.rsplit(['/', '.']).next().unwrap_or(name),
    };
    let leaf = decode_modified_utf7(leaf).trim().to_ascii_lowercase();
    match leaf.as_str() {
        "sent" | "sent items" | "sent mail" | "sent messages" | "已寄出" | "寄件備份" | "已傳送郵件" | "已傳送的郵件" => Some("sent"),
        "drafts" | "draft" | "草稿" | "草稿匣" => Some("drafts"),
        "trash" | "deleted" | "deleted items" | "deleted messages" | "deleted mail" | "垃圾桶" | "刪除的郵件" | "已刪除" | "已刪除的郵件" | "已刪除郵件" => {
            Some("trash")
        }
        "junk" | "junk mail" | "junk email" | "junk e-mail" | "spam" | "垃圾郵件" | "垃圾郵件匣" => Some("junk"),
        "archive" | "archives" | "封存" => Some("archive"),
        "all mail" | "all" => Some("all"),
        "flagged" | "starred" | "important" => Some("flagged"),
        _ => None,
    }
}

fn special_use_from_attributes(attributes: &[String]) -> Option<String> {
    for attr in attributes {
        let value = match attr.as_str() {
            "Sent" => Some("sent"),
            "Drafts" => Some("drafts"),
            "Trash" => Some("trash"),
            "Junk" => Some("junk"),
            "Archive" => Some("archive"),
            "All" => Some("all"),
            "Flagged" => Some("flagged"),
            _ => None,
        };
        if let Some(value) = value {
            return Some(value.to_string());
        }
    }
    None
}

/// One special-use role, one winner. When several folders claim the
/// same role (a real `\Trash` attribute on `Deleted Items` plus a
/// name-guessed `[Gmail]/Trash`), the attribute folder keeps the role
/// and the local standard view; guessed losers are demoted to plain
/// custom folders so two server folders never feed one local view and
/// move targets never resolve to the guessed copy. Among equals the
/// exact conventional name wins, then the shortest path.
fn resolve_special_use_conflicts(folders: &mut [ImapFolderInfo]) {
    let mut winners: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    for (idx, folder) in folders.iter().enumerate() {
        let Some(role) = &folder.special_use else { continue };
        if !folder.selectable {
            continue;
        }
        let better = |a: &ImapFolderInfo, b: &ImapFolderInfo| -> bool {
            if a.special_use_from_attributes != b.special_use_from_attributes {
                return a.special_use_from_attributes;
            }
            let conventional = |f: &ImapFolderInfo| {
                f.special_use
                    .as_deref()
                    .map(|role| {
                        f.name.eq_ignore_ascii_case(conventional_folder_name(role))
                            || (role == "all" && f.name.eq_ignore_ascii_case("All Mail"))
                    })
                    .unwrap_or(false)
            };
            if conventional(a) != conventional(b) {
                return conventional(a);
            }
            a.name.len() < b.name.len()
        };
        match winners.get(role) {
            Some(&current) if !better(folder, &folders[current]) => {}
            _ => {
                winners.insert(role.clone(), idx);
            }
        }
    }
    for (idx, folder) in folders.iter_mut().enumerate() {
        let Some(role) = folder.special_use.clone() else { continue };
        if winners.get(&role) != Some(&idx) {
            folder.special_use = None;
            folder.special_use_from_attributes = false;
            folder.local_id = local_folder_id(&folder.name, None);
        }
    }
}

/// LIST all server folders with SPECIAL-USE + STATUS counts.
pub fn list_imap_folders(settings: &AccountSettings) -> Result<Vec<ImapFolderInfo>, String> {
    let mut session = connect_imap(settings)?;
    let result = list_folders_on_session(&mut session, settings);
    let _ = session.logout();
    result
}

fn list_folders_on_session(
    session: &mut imap::Session<imap::Connection>,
    settings: &AccountSettings,
) -> Result<Vec<ImapFolderInfo>, String> {
    list_folders_on_session_counts(session, settings, true)
}

/// LIST folders; STATUS counts only when the caller displays them.
/// Folder operations and sync def refresh do not need counts, and one
/// STATUS per folder per operation trips server rate limits under
/// rapid folder/mail moves.
fn list_folders_on_session_counts(
    session: &mut imap::Session<imap::Connection>,
    settings: &AccountSettings,
    with_counts: bool,
) -> Result<Vec<ImapFolderInfo>, String> {
    let names = session
        .list(None, Some("*"))
        .map_err(|e| format!("無法列出 IMAP 資料夾：{e}"))?;
    let checked = settings.sync_folders();
    let legacy = settings.imap_folders.is_empty();
    let mut folders: Vec<ImapFolderInfo> = Vec::new();
    for name in names.iter() {
        // The imap crate does not re-export NameAttribute; its Debug form is
        // the variant name (Sent/Drafts/Trash/Junk/Archive/All/Flagged/
        // NoSelect/...), which is stable enough to match on.
        let attributes: Vec<String> = name
            .attributes()
            .iter()
            .map(|a| format!("{a:?}"))
            .collect();
        let server_name = name.name().to_string();
        let delimiter = name.delimiter().map(|d| d.to_string());
        let selectable = !attributes.iter().any(|a| a == "NoSelect");
        let attribute_special_use = special_use_from_attributes(&attributes);
        let special_use_from_attributes = attribute_special_use.is_some();
        let special_use = attribute_special_use
            .or_else(|| guess_special_use(&server_name, delimiter.as_deref()).map(str::to_string));
        let local_id = local_folder_id(&server_name, special_use.as_deref());
        let (messages, unseen) = if selectable && with_counts {
            match session.status(&server_name, "(MESSAGES UNSEEN)") {
                Ok(mailbox) => (Some(mailbox.exists), mailbox.unseen),
                Err(_) => (None, None),
            }
        } else {
            (None, None)
        };
        // Default selection for legacy settings: INBOX + special-use
        // folders (except virtual All/Flagged, which duplicate other mail).
        let selected = if legacy {
            server_name.eq_ignore_ascii_case("INBOX")
                || matches!(
                    special_use.as_deref(),
                    Some("sent" | "drafts" | "trash" | "junk" | "archive")
                )
                || checked.iter().any(|f| folder_names_equal(f, &server_name))
        } else {
            checked.iter().any(|f| folder_names_equal(f, &server_name))
        };
        folders.push(ImapFolderInfo {
            display_name: decode_modified_utf7(&server_name),
            name: server_name,
            delimiter,
            special_use,
            special_use_from_attributes,
            local_id,
            selectable,
            messages,
            unseen,
            selected,
        });
    }
    resolve_special_use_conflicts(&mut folders);
    // Stable, useful order: INBOX, special-use in view order, then custom A-Z.
    let rank = |f: &ImapFolderInfo| -> (u8, String) {
        let order = if f.name.eq_ignore_ascii_case("INBOX") {
            0
        } else {
            match f.special_use.as_deref() {
                Some("sent") => 1,
                Some("drafts") => 2,
                Some("archive") => 3,
                Some("junk") => 4,
                Some("trash") => 5,
                Some("all") => 7,
                Some("flagged") => 8,
                _ => 6,
            }
        };
        (order, f.display_name.to_lowercase())
    };
    folders.sort_by_key(rank);
    Ok(folders)
}

// ---------------------------------------------------------------------------
// Incremental sync state (per folder)
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct FolderSyncState {
    uid_validity: Option<u32>,
    last_uid: u32,
    /// UIDVALIDITY changed while the folder held more mail than one
    /// latest-`limit` fetch covers: old-validity locations of
    /// not-yet-refetched mail are retained (not reconciled away) until
    /// a fetch covers the whole folder. See `reconcile_allowed`.
    #[serde(default)]
    reconcile_deferred: bool,
    /// Oldest UID covered by the local window (the syncLimit window's
    /// lower edge). Raising syncLimit backfills below this, in batches.
    /// `None` = legacy state; derived from local locations on first use.
    #[serde(default)]
    oldest_uid: Option<u32>,
}

/// Max older messages fetched per folder per sync when backfilling
/// after a syncLimit raise; the rest continue on later syncs.
const BACKFILL_BATCH: usize = 200;

/// Plan one backfill batch: UIDs below `oldest_uid` down to the
/// latest-`limit` window edge, newest first batch only. Empty when
/// the window already covers `limit` messages (or the whole folder),
/// and when the limit was lowered (local mail is never deleted).
fn plan_backfill(present_sorted: &[u32], limit: u32, oldest_uid: u32) -> Vec<u32> {
    if present_sorted.is_empty() || limit == 0 {
        return Vec::new();
    }
    let boundary = present_sorted[present_sorted.len().saturating_sub(limit as usize)];
    if oldest_uid <= boundary {
        return Vec::new();
    }
    let mut batch: Vec<u32> = present_sorted
        .iter()
        .copied()
        .filter(|uid| *uid >= boundary && *uid < oldest_uid)
        .collect();
    if batch.len() > BACKFILL_BATCH {
        batch = batch.split_off(batch.len() - BACKFILL_BATCH);
    }
    batch
}

/// New oldest covered UID after a backfill batch: only advance past
/// the contiguous run of covered UIDs starting at the batch's newest
/// end, so a transient failure inside the batch is retried next sync
/// instead of being skipped forever.
fn advance_oldest_uid(oldest_uid: u32, batch: &[u32], covered: &std::collections::HashSet<u32>) -> u32 {
    let mut sorted: Vec<u32> = batch.to_vec();
    sorted.sort_unstable();
    let mut next = oldest_uid;
    for uid in sorted.iter().rev() {
        if covered.contains(uid) {
            next = *uid;
        } else {
            break;
        }
    }
    next
}

/// Incremental sync state persisted next to settings.json: per-folder
/// UIDVALIDITY + last synced UID. The v1 single-folder shape
/// ({account, folder, uidValidity, lastUid}) is migrated on load.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SyncState {
    account: String,
    #[serde(default)]
    folders: std::collections::HashMap<String, FolderSyncState>,
    updated_at: String,
}

fn sync_state_path(store: &Store) -> std::path::PathBuf {
    store.data_dir().join("sync-state.json")
}

fn parse_sync_state(raw: &[u8]) -> Option<SyncState> {
    let value: serde_json::Value = serde_json::from_slice(raw).ok()?;
    if value.get("folders").is_some() {
        return serde_json::from_value(value).ok();
    }
    // v1: {account, folder, uidValidity, lastUid, updatedAt}
    let account = value.get("account")?.as_str()?.to_string();
    let folder = value.get("folder")?.as_str()?.to_string();
    let mut folders = std::collections::HashMap::new();
    folders.insert(
        folder,
        FolderSyncState {
            uid_validity: value
                .get("uidValidity")
                .and_then(|v| v.as_u64())
                .map(|v| v as u32),
            last_uid: value
                .get("lastUid")
                .and_then(|v| v.as_u64())
                .unwrap_or(0) as u32,
            reconcile_deferred: false,
            oldest_uid: None,
        },
    );
    Some(SyncState {
        account,
        folders,
        updated_at: value
            .get("updatedAt")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string(),
    })
}

/// Identity the incremental cursors belong to. Email alone is not
/// enough: pointing the same address at a different server/port (or a
/// different login) must not reuse UID cursors, or incremental sync
/// would skip mail and reconciliation would strip locations.
fn sync_account_key(settings: &AccountSettings) -> String {
    settings.account_key()
}

fn load_sync_state(store: &Store, account: &str) -> SyncState {
    // A damaged sync-state silently resetting the incremental cursors
    // costs a full re-fetch (dedupe keeps the vault correct), but it
    // must not be silent: repeated resets are how a corrupt file or a
    // failing disk first shows up.
    let loaded = match std::fs::read(sync_state_path(store)) {
        Ok(raw) => match parse_sync_state(&raw) {
            Some(state) => Some(state),
            None => {
                eprintln!(
                    "[webmaila] sync-state.json 無法解析，增量同步游標已重置（下次同步將重新抓取最近郵件，本機郵件不受影響）"
                );
                None
            }
        },
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => None,
        Err(err) => {
            eprintln!(
                "[webmaila] sync-state.json 無法讀取（{err}），增量同步游標已重置（本機郵件不受影響）"
            );
            None
        }
    };
    match loaded {
        Some(state) if state.account == account => state,
        Some(state) => {
            eprintln!(
                "[webmaila] sync-state.json 屬於其他帳號（{}），增量同步游標已重置",
                state.account
            );
            SyncState {
                account: account.to_string(),
                folders: std::collections::HashMap::new(),
                updated_at: String::new(),
            }
        }
        None => SyncState {
            account: account.to_string(),
            folders: std::collections::HashMap::new(),
            updated_at: String::new(),
        },
    }
}

fn save_sync_state(store: &Store, state: &SyncState) {
    // A failed state save only costs a re-fetch next time (Message-ID dedupe
    // keeps the vault correct), so warn instead of failing a good sync.
    let result = serde_json::to_vec_pretty(state)
        .map_err(|e| e.to_string())
        .and_then(|bytes| crate::store::write_atomic(&sync_state_path(store), &bytes).map_err(|e| e.to_string()));
    if let Err(e) = result {
        eprintln!("[webmaila] 無法寫入 sync-state.json：{e}");
    }
}

fn saved_folder_state<'a>(state: &'a SyncState, folder: &str) -> Option<&'a FolderSyncState> {
    state
        .folders
        .iter()
        .find(|(name, _)| folder_names_equal(name, folder))
        .map(|(_, s)| s)
}

/// Decide the incremental starting point for one folder: only when the saved
/// UIDVALIDITY still matches and we have a non-zero last UID. Anything else
/// means a full "latest sync_limit" fetch for that folder.
fn incremental_from(
    state: &SyncState,
    folder: &str,
    uid_validity: Option<u32>,
) -> Option<u32> {
    let saved = saved_folder_state(state, folder)?;
    match (saved.uid_validity, uid_validity) {
        (Some(saved_v), Some(current)) if saved_v == current && saved.last_uid > 0 => {
            Some(saved.last_uid)
        }
        _ => None,
    }
}

/// Sync every checked folder into the Markdown vault.
pub fn sync_mailbox(store: &Store, settings: &AccountSettings) -> Result<SyncReport, String> {
    sync_folders(store, settings, None)
}

/// Sync the given folders (or all checked folders when `only` is None).
///
/// Each folder syncs incrementally with its own saved state; `sync_limit`
/// applies per folder on first sync / UIDVALIDITY change. After importing,
/// each folder is reconciled against the UIDs still on the server so
/// server-side moves/deletes by other clients are reflected locally.
/// One folder failing does not stop the others; errors land in the report.
pub fn sync_folders(
    store: &Store,
    settings: &AccountSettings,
    only: Option<&[String]>,
) -> Result<SyncReport, String> {
    let account = sync_account_key(settings);
    let limit = settings.sync_limit.clamp(1, 1000);
    let targets: Vec<String> = match only {
        Some(folders) => folders.to_vec(),
        None => settings.sync_folders(),
    };
    if targets.is_empty() {
        return Err("沒有指定要同步的資料夾".to_string());
    }
    let mut session = connect_imap(settings)?;

    // Refresh folder defs (special-use mapping for local views + moves).
    // Discovery failure is non-fatal: fall back to stored defs / guessing.
    let mut discovery_error: Option<String> = None;
    let defs: Vec<ServerFolderDef> = match list_folders_on_session_counts(&mut session, settings, false) {
        Ok(folders) => {
            let defs: Vec<ServerFolderDef> = folders.iter().map(|f| f.def()).collect();
            if let Err(e) = store.save_server_folders(defs.clone()) {
                discovery_error = Some(format!("儲存伺服器資料夾定義失敗：{e}"));
            }
            defs
        }
        Err(e) => {
            discovery_error = Some(format!(
                "探索伺服器資料夾失敗，本次使用先前儲存的定義：{e}"
            ));
            store.server_folders()
        }
    };
    // Resolve a checked folder (possibly user-typed UTF-8) to the
    // server's canonical protocol name (modified UTF-7 from LIST).
    let resolve = |target: &str| -> (String, String) {
        match defs.iter().find(|d| folder_names_equal(&d.name, target)) {
            Some(def) => (def.name.clone(), def.local_id.clone()),
            None => (
                target.to_string(),
                local_folder_id(target, guess_special_use(target, None)),
            ),
        }
    };

    let mut state = load_sync_state(store, &account);

    // Flush queued local flag changes (read/star/label keywords) BEFORE
    // treating server flags as authoritative below, so offline edits are
    // not reverted by the reconcile. Failures keep the ops queued and
    // skip the flag reconcile this run (import still proceeds).
    let flush = push_flag_ops_on_session(store, &mut session, &account);
    let flush_failed = !flush.errors.is_empty();
    let mut flag_notices = flush.notices.clone();

    let mut reports: Vec<FolderSyncReport> = Vec::new();
    // (report index, folder, uid_validity): the report index is kept
    // explicitly because a folder that failed to open still gets a
    // report but no synced entry, so positions in the two lists differ.
    let mut synced_folders: Vec<(usize, String, Option<u32>)> = Vec::new();
    let mut support_probes: Vec<Option<bool>> = Vec::new();
    for target in &targets {
        let (folder, local_folder) = resolve(target);
        let outcome = sync_one_folder(
            store,
            &mut session,
            &folder,
            &local_folder,
            limit,
            &mut state,
        );
        support_probes.push(outcome.keyword_support);
        if outcome.report.errors.is_empty() || outcome.uid_validity.is_some() {
            synced_folders.push((reports.len(), folder.clone(), outcome.uid_validity));
        }
        reports.push(outcome.report);
        // Persist after each folder so one failure keeps the others' state.
        state.updated_at = Utc::now().to_rfc3339();
        save_sync_state(store, &state);
    }
    if let Some(supported) = aggregate_keyword_support(&support_probes) {
        let _ = store.set_label_sync_supported(Some(supported));
    }
    let label_sync_supported = store.label_sync_supported();

    // Flag reconcile: fetch FLAGS (never bodies) for messages we hold in
    // each synced folder, in UID-set chunks. Cost is one small response
    // line per message (~50 bytes), independent of body/attachment size;
    // it runs on every sync (manual, IDLE-triggered, poll) so other
    // clients' read/star/label changes show up without a full refetch.
    // CONDSTORE/QRESYNC would trim this further but the imap crate does
    // not expose mod-sequence fetching, so chunked UID FETCH is used.
    if !flush_failed {
        let fetch_entries = |session: &mut imap::Session<imap::Connection>,
                             reports: &mut Vec<FolderSyncReport>|
         -> (Vec<ServerFlagEntry>, Vec<String>) {
            let mut entries = Vec::new();
            let mut ok_folders = Vec::new();
            for (idx, folder, uid_validity) in synced_folders.iter() {
                match fetch_folder_flags(store, session, folder, *uid_validity) {
                    Ok(mut folder_entries) => {
                        entries.append(&mut folder_entries);
                        ok_folders.push(folder.clone());
                    }
                    Err(message) => {
                        if let Some(report) = reports.get_mut(*idx) {
                            report.errors.push(message);
                        }
                    }
                }
            }
            (entries, ok_folders)
        };
        let (mut entries, flag_ok_folders) = fetch_entries(&mut session, &mut reports);

        // One-time migration: push pre-existing local read/star/label
        // state up (union only) before server flags become authoritative,
        // so labels applied before keyword sync existed are not wiped.
        // Server labels may only become authoritative once the one-time
        // migration actually pushed local state up; if migration failed,
        // applying server flags authoritatively would strip local labels.
        let mut migration_ok = store.flags_migrated();
        if !migration_ok {
            let include_labels = label_sync_supported != Some(false);
            match store.queue_flag_migration(&entries, include_labels) {
                Ok(_) => {
                    let migration_flush = push_flag_ops_on_session(store, &mut session, &account);
                    flag_notices.extend(migration_flush.notices.iter().cloned());
                    if migration_flush.errors.is_empty() {
                        migration_ok = true;
                        // Only folders whose flags were actually read
                        // count as migration-covered.
                        let _ = store.mark_flags_migrated(&flag_ok_folders, &settings.sync_folders());
                        // Server state changed under us; re-read flags.
                        entries = fetch_entries(&mut session, &mut reports).0;
                    } else if let Some(report) = reports.first_mut() {
                        report.errors.extend(migration_flush.errors);
                    }
                }
                Err(e) => {
                    if let Some(report) = reports.first_mut() {
                        report.errors.push(format!("標籤同步遷移失敗：{e}"));
                    }
                }
            }
        }

        let authoritative = store.label_sync_supported() != Some(false) && migration_ok;
        match store.apply_server_flags(&entries, authoritative) {
            Ok(applied) => {
                if let Some(report) = reports.first_mut() {
                    report.flags_changed = applied.changed;
                }
                // Converge minority color variants of the same label name.
                // Same write guards as every other STORE: valid flags,
                // UIDVALIDITY must still match, UID must still exist —
                // otherwise the STORE could land on a different message.
                for op in &applied.normalize_ops {
                    if !valid_store_flag(&op.add) || !valid_store_flag(&op.remove) {
                        continue;
                    }
                    for loc in &op.locations {
                        if let Some(uid) = loc.uid {
                            let Ok(mailbox) = session.select(&loc.folder) else {
                                continue;
                            };
                            if check_uid_validity(loc.uid_validity, mailbox.uid_validity, &loc.folder)
                                .is_err()
                            {
                                continue;
                            }
                            if !matches!(uid_exists(&mut session, uid), Ok(true)) {
                                continue;
                            }
                            let _ = session
                                .uid_store(uid.to_string(), format!("+FLAGS ({})", op.add));
                            let _ = session
                                .uid_store(uid.to_string(), format!("-FLAGS ({})", op.remove));
                        }
                    }
                }
            }
            Err(e) => {
                if let Some(report) = reports.first_mut() {
                    report.errors.push(format!("已讀/星號/標籤狀態校正失敗：{e}"));
                }
            }
        }
    } else if let Some(report) = reports.first_mut() {
        report.errors.extend(flush.errors);
    }

    let _ = session.logout();
    if let Some(message) = discovery_error {
        if let Some(report) = reports.first_mut() {
            report.errors.push(message);
        }
    }
    let mut report = SyncReport::aggregate(reports);
    report.notices = flag_notices;
    report.label_sync_supported = store.label_sync_supported();
    Ok(report)
}

struct FolderSyncOutcome {
    report: FolderSyncReport,
    uid_validity: Option<u32>,
    /// Keyword support from PERMANENTFLAGS: Some(true) = `\*` present,
    /// Some(false) = permanent flags listed without it, None = unknown.
    keyword_support: Option<bool>,
}

/// Fetch FLAGS for every locally held message in one folder.
fn fetch_folder_flags(
    store: &Store,
    session: &mut imap::Session<imap::Connection>,
    folder: &str,
    uid_validity: Option<u32>,
) -> Result<Vec<ServerFlagEntry>, String> {
    let known = store.known_uid_map(folder, uid_validity);
    if known.is_empty() {
        return Ok(Vec::new());
    }
    let mailbox = session
        .select(folder)
        .map_err(|e| format!("無法開啟 IMAP 資料夾「{folder}」讀取旗標：{e}"))?;
    if let (Some(expected), Some(current)) = (uid_validity, mailbox.uid_validity) {
        if expected != current {
            return Err(format!(
                "資料夾「{folder}」的 UIDVALIDITY 已變更，略過旗標校正，請重新同步"
            ));
        }
    }
    let mut uids: Vec<u32> = known.keys().cloned().collect();
    uids.sort_unstable();
    let mut entries = Vec::new();
    for chunk in uids.chunks(500) {
        let set = chunk
            .iter()
            .map(|uid| uid.to_string())
            .collect::<Vec<_>>()
            .join(",");
        let fetches = session
            .uid_fetch(&set, "(UID FLAGS)")
            .map_err(|e| format!("讀取郵件旗標失敗（{folder}）：{e}"))?;
        for fetch in fetches.iter() {
            let Some(uid) = fetch.uid else { continue };
            let Some(email_id) = known.get(&uid) else { continue };
            entries.push(ServerFlagEntry {
                email_id: email_id.clone(),
                seen: fetch.flags().iter().any(|f| matches!(f, Flag::Seen)),
                flagged: fetch.flags().iter().any(|f| matches!(f, Flag::Flagged)),
                keywords: fetch
                    .flags()
                    .iter()
                    .filter_map(|f| match f {
                        Flag::Custom(name) => Some(name.to_string()),
                        _ => None,
                    })
                    .collect(),
            });
        }
    }
    Ok(entries)
}

fn sync_one_folder(
    store: &Store,
    session: &mut imap::Session<imap::Connection>,
    folder: &str,
    local_folder: &str,
    limit: u32,
    state: &mut SyncState,
) -> FolderSyncOutcome {
    let mut report = FolderSyncReport {
        folder: folder.to_string(),
        local_folder: local_folder.to_string(),
        total_in_mailbox: 0,
        fetched: 0,
        added: 0,
        updated: 0,
        skipped: 0,
        reconciled: 0,
        flags_changed: 0,
        errors: Vec::new(),
        incremental: false,
        last_uid: 0,
        backfilled: 0,
    };
    let mailbox = match session.select(folder) {
        Ok(mailbox) => mailbox,
        Err(e) => {
            report.errors.push(format!("無法開啟 IMAP 資料夾「{folder}」：{e}"));
            return FolderSyncOutcome {
                report,
                uid_validity: None,
                keyword_support: None,
            };
        }
    };
    let keyword_support = keyword_support_from_permanent_flags(
        mailbox
            .permanent_flags
            .iter()
            .any(|f| matches!(f, Flag::MayCreate)),
        mailbox.permanent_flags.is_empty(),
    );
    let exists = mailbox.exists;
    let uid_validity = mailbox.uid_validity;
    report.total_in_mailbox = exists;

    // UIDVALIDITY change: UIDs from the old validity are meaningless and
    // this sync only re-fetches the latest `limit` messages. Reconciling
    // now would strip the old-validity location of every message that
    // was not re-fetched, so reconciliation is deferred (old locations
    // retained for later matching) until a fetch covers the whole
    // folder. Trade-off: server-side deletes in this folder are not
    // reflected locally while deferred; mail itself is never lost.
    let saved = saved_folder_state(state, folder);
    let validity_changed = match (saved.and_then(|s| s.uid_validity), uid_validity) {
        (Some(old), Some(new)) => old != new,
        // Server stopped reporting UIDVALIDITY: old UIDs cannot be
        // trusted to mean the same messages either.
        (Some(_), None) => true,
        _ => false,
    };
    let mut reconcile_deferred =
        validity_changed || saved.map(|s| s.reconcile_deferred).unwrap_or(false);
    if validity_changed && exists > limit {
        report.errors.push(format!(
            "資料夾「{folder}」的 UIDVALIDITY 已變更，本次只重抓最新 {limit} 封；未重抓郵件的舊位置先保留，暫停刪除校正"
        ));
    }

    let incremental_from = incremental_from(state, folder, uid_validity);
    // While deferred, a folder that now fits in one fetch is fetched in
    // full (not incrementally) so reconciliation can safely resume.
    let fetch_from = if reconcile_deferred && exists <= limit {
        None
    } else {
        incremental_from
    };
    report.incremental = fetch_from.is_some();
    report.last_uid = fetch_from.unwrap_or(0);

    // Current UID set for reconciliation (server-side moves/deletes).
    // A failed SEARCH must not look like an empty folder: `None` skips
    // reconciliation entirely instead of stripping every location.
    let mut present_uids: Option<std::collections::HashSet<u32>> = if exists == 0 {
        Some(std::collections::HashSet::new())
    } else {
        match session.uid_search("ALL") {
            // EXISTS > 0 but SEARCH ALL empty is an inconsistent
            // snapshot (or a race with expunges); do not reconcile
            // against it this run.
            Ok(set) if set.is_empty() => {
                report.errors.push(format!(
                    "資料夾「{folder}」的郵件清單查詢結果不一致（EXISTS {exists} 但 SEARCH 為空），本次略過刪除校正"
                ));
                None
            }
            Ok(set) => Some(set.into_iter().collect()),
            Err(e) => {
                report.errors.push(format!(
                    "查詢資料夾「{folder}」的郵件清單失敗（UID SEARCH），本次略過刪除校正：{e}"
                ));
                None
            }
        }
    };

    // syncLimit raise backfill: when the covered window (oldest_uid..)
    // holds fewer than `limit` present messages, fetch the next older
    // batch below oldest_uid. Legacy state derives oldest_uid from
    // local locations; without either, the window edge is assumed to
    // be the latest-`limit` boundary (no backfill this run).
    let present_sorted: Vec<u32> = present_uids
        .as_ref()
        .map(|present| {
            let mut uids: Vec<u32> = present.iter().copied().collect();
            uids.sort_unstable();
            uids
        })
        .unwrap_or_default();
    let saved_oldest_uid: Option<u32> = if validity_changed {
        None
    } else {
        saved
            .and_then(|s| s.oldest_uid)
            .or_else(|| store.oldest_local_uid(folder, uid_validity, &state.account))
    };
    let backfill_uids: Vec<u32> = match (fetch_from, saved_oldest_uid) {
        (Some(_), Some(oldest)) => plan_backfill(&present_sorted, limit, oldest),
        _ => Vec::new(),
    };
    let backfill_set: std::collections::HashSet<u32> = backfill_uids.iter().copied().collect();

    let base_uid = fetch_from.unwrap_or(0);
    let mut success_uids: Vec<u32> = Vec::new();
    // Parse failures: skipped permanently (cursor advances past them).
    let mut parse_failed_uids: Vec<u32> = Vec::new();
    // Transient failures (e.g. FETCH without a body): cursor must not
    // pass them, so the next sync retries.
    let mut blocking_failed_uids: Vec<u32> = Vec::new();
    let mut unknown_uid_failure = false;
    let mut fetched_uids: std::collections::HashSet<u32> = std::collections::HashSet::new();
    if exists > 0 {
        let query = "(UID FLAGS INTERNALDATE BODY.PEEK[])";
        // `None` only when last_uid == u32::MAX (no newer UID can exist).
        let fetches = match fetch_from {
            Some(last_uid) if !backfill_uids.is_empty() => {
                // One explicit UID set: backfill batch + everything
                // newer than the incremental cursor.
                let mut set: Vec<u32> = backfill_uids.clone();
                set.extend(present_sorted.iter().copied().filter(|uid| *uid > last_uid));
                set.sort_unstable();
                set.dedup();
                let set = set.iter().map(|uid| uid.to_string()).collect::<Vec<_>>().join(",");
                Some(session.uid_fetch(set, query))
            }
            Some(last_uid) => incremental_fetch_range(last_uid)
                .map(|range| session.uid_fetch(range, query)),
            None => {
                // Latest `limit` by UID when the SEARCH snapshot is
                // available; sequence-number fetch only as a fallback.
                let latest: Vec<u32> = match &present_uids {
                    Some(present) if !present.is_empty() => {
                        let mut uids: Vec<u32> = present.iter().copied().collect();
                        uids.sort_unstable();
                        uids.split_off(uids.len().saturating_sub(limit as usize))
                    }
                    _ => Vec::new(),
                };
                if latest.is_empty() {
                    let start = exists.saturating_sub(limit.saturating_sub(1)).max(1);
                    Some(session.fetch(format!("{start}:*"), query))
                } else {
                    let set = latest
                        .iter()
                        .map(|uid| uid.to_string())
                        .collect::<Vec<_>>()
                        .join(",");
                    Some(session.uid_fetch(set, query))
                }
            }
        };
        if let Some(fetches) = fetches {
            eprintln!(
                "[webmaila] sync {folder}: exists={exists} fetch_from={fetch_from:?} downloading"
            );
            match fetches {
                Ok(fetches) => {
                    eprintln!(
                        "[webmaila] sync {folder}: downloaded {} messages, parsing",
                        fetches.len()
                    );
                    let mut incoming: Vec<IncomingMessage> = Vec::new();
                    for fetch in fetches.iter() {
                        let uid = fetch.uid;
                        if let (Some(last_uid), Some(uid)) = (fetch_from, uid) {
                            if uid <= last_uid && !backfill_set.contains(&uid) {
                                continue;
                            }
                        }
                        if let Some(uid) = uid {
                            fetched_uids.insert(uid);
                        }
                        let raw = match fetch.body() {
                            Some(body) => body,
                            None => {
                                report
                                    .errors
                                    .push("伺服器回傳的郵件缺少內容，本次略過，下次同步會重試".to_string());
                                match uid {
                                    Some(uid) => blocking_failed_uids.push(uid),
                                    None => unknown_uid_failure = true,
                                }
                                continue;
                            }
                        };
                        let seen = fetch.flags().iter().any(|f| matches!(f, Flag::Seen));
                        let flagged =
                            fetch.flags().iter().any(|f| matches!(f, Flag::Flagged));
                        let keywords: Vec<String> = fetch
                            .flags()
                            .iter()
                            .filter_map(|f| match f {
                                Flag::Custom(name) => Some(name.to_string()),
                                _ => None,
                            })
                            .collect();
                        let internal_date =
                            fetch.internal_date().map(|d| d.with_timezone(&Utc));
                        let parse_started = std::time::Instant::now();
                        let parsed = parse_fetched_message(
                            raw,
                            folder,
                            local_folder,
                            seen,
                            flagged,
                            keywords,
                            internal_date,
                            uid,
                            uid_validity,
                        );
                        if parse_started.elapsed() > std::time::Duration::from_secs(2) {
                            eprintln!(
                                "[webmaila] sync {folder}: slow parse uid={uid:?} raw={} bytes in {:?}",
                                raw.len(),
                                parse_started.elapsed()
                            );
                        }
                        match parsed {
                            Some(mut msg) => {
                                report.fetched += 1;
                                if !state.account.is_empty() {
                                    msg.account_key = Some(state.account.clone());
                                }
                                for warning in &msg.warnings {
                                    report.errors.push(warning.clone());
                                }
                                match uid {
                                    Some(uid) => success_uids.push(uid),
                                    // Imported without a UID: advancing
                                    // last_uid could skip it for good.
                                    None => unknown_uid_failure = true,
                                }
                                incoming.push(msg);
                            }
                            None => {
                                // Poison message: parsing the same bytes
                                // will fail again next sync, so record it
                                // explicitly and let the cursor advance
                                // past it instead of wedging the folder.
                                match uid {
                                    Some(uid) => {
                                        report.errors.push(format!(
                                            "無法解析一封郵件內容（資料夾「{folder}」UID {uid}），已略過並推進同步游標；這封郵件不會匯入本機，如需查看請用其他郵件程式開啟伺服器上的原件"
                                        ));
                                        parse_failed_uids.push(uid);
                                    }
                                    None => {
                                        report.errors.push(
                                            "無法解析一封郵件內容（伺服器未回傳 UID），已略過；同步游標本次不推進".to_string(),
                                        );
                                        unknown_uid_failure = true;
                                    }
                                }
                            }
                        }
                    }
                    match store.import_incoming(incoming) {
                        Ok(result) => {
                            report.added = result.added;
                            report.updated = result.updated;
                            report.skipped = result.skipped;
                        }
                        Err(e) => {
                            report.errors.push(format!("寫入 Markdown 郵件庫失敗：{e}"));
                            return FolderSyncOutcome {
                                report,
                                uid_validity,
                                keyword_support,
                            };
                        }
                    }
                }
                Err(e) => {
                    report.errors.push(format!("下載郵件失敗（{folder}）：{e}"));
                    return FolderSyncOutcome {
                        report,
                        uid_validity,
                        keyword_support,
                    };
                }
            }
        }
    }

    // The present snapshot predates the FETCH: mail that arrived (or was
    // first seen) during the fetch must not be reconciled away.
    if let Some(present) = &mut present_uids {
        present.extend(fetched_uids.iter().copied());
    }
    // Full coverage: a non-incremental fetch that saw every present UID
    // with no parse failures, so every surviving message now holds a
    // current-validity location and old locations may be dropped.
    let full_coverage = exists == 0
        || (fetch_from.is_none()
        && blocking_failed_uids.is_empty()
        && parse_failed_uids.is_empty()
        && !unknown_uid_failure
        && present_uids
            .as_ref()
            .map(|present| fetched_uids.is_superset(present))
            .unwrap_or(false));
    if reconcile_allowed(present_uids.is_some(), reconcile_deferred, full_coverage) {
        if let Some(present) = &present_uids {
            match store.reconcile_folder(folder, present, uid_validity) {
                Ok(changed) => {
                    report.reconciled = changed;
                    reconcile_deferred = false;
                }
                Err(e) => {
                    report.errors.push(format!("資料夾狀態校正失敗（{folder}）：{e}"))
                }
            }
        }
    }

    let last_uid = advance_last_uid(
        base_uid,
        &success_uids,
        &parse_failed_uids,
        &blocking_failed_uids,
        unknown_uid_failure,
    );
    report.last_uid = last_uid;
    // Covered window lower edge for the next run.
    let covered: std::collections::HashSet<u32> = success_uids
        .iter()
        .chain(parse_failed_uids.iter())
        .copied()
        .collect();
    report.backfilled = backfill_uids.iter().filter(|uid| covered.contains(uid)).count();
    let oldest_uid = if fetch_from.is_none() {
        // Latest-`limit` fetch: window edge is the oldest UID it saw
        // (or the boundary when the folder was empty/unchanged).
        success_uids
            .iter()
            .chain(parse_failed_uids.iter())
            .min()
            .copied()
            .or(saved_oldest_uid)
            .or_else(|| {
                present_sorted
                    .get(present_sorted.len().saturating_sub(limit as usize))
                    .copied()
            })
    } else {
        match saved_oldest_uid {
            Some(oldest) if !backfill_uids.is_empty() => {
                Some(advance_oldest_uid(oldest, &backfill_uids, &covered))
            }
            other => other.or_else(|| {
                present_sorted
                    .get(present_sorted.len().saturating_sub(limit as usize))
                    .copied()
            }),
        }
    };
    state
        .folders
        .retain(|name, _| name == folder || !folder_names_equal(name, folder));
    state.folders.insert(
        folder.to_string(),
        FolderSyncState {
            uid_validity,
            last_uid,
            reconcile_deferred,
            oldest_uid,
        },
    );
    FolderSyncOutcome {
        report,
        uid_validity,
        keyword_support,
    }
}

// ---------------------------------------------------------------------------
// Flag write-back (read / star / label keywords)
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Default)]
pub struct FlagPushReport {
    /// Messages whose queued ops were fully written back.
    pub pushed: usize,
    /// Human-readable failures; those ops stay queued for the next sync.
    pub errors: Vec<String>,
    /// Ops resolved without a (further) STORE: the server flags already
    /// matched, or the UID no longer exists in that folder (moved /
    /// deleted elsewhere). Informational only — these must NOT count
    /// as failures, or one already-applied flag would block the flag
    /// reconcile and be retried forever.
    pub notices: Vec<String>,
}

/// Outcome of checking one queued flag op against the flags the server
/// currently reports for that UID.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FlagVerify {
    /// Server flags already match the op (add present, remove absent).
    Satisfied,
    /// UID not present in the folder any more (moved / deleted by
    /// another client); that location can never be STOREd again.
    Gone,
    /// UID exists but the flags do not match yet; STORE / retry.
    Unsatisfied,
}

/// Wire names for the flags a FETCH returned (`\Seen`, keywords, ...).
fn flag_names(flags: &[Flag]) -> Vec<String> {
    flags
        .iter()
        .filter_map(|flag| match flag {
            Flag::Seen => Some("\\Seen".to_string()),
            Flag::Answered => Some("\\Answered".to_string()),
            Flag::Flagged => Some("\\Flagged".to_string()),
            Flag::Deleted => Some("\\Deleted".to_string()),
            Flag::Draft => Some("\\Draft".to_string()),
            Flag::Recent => Some("\\Recent".to_string()),
            Flag::Custom(name) => Some(name.to_string()),
            _ => None,
        })
        .collect()
}

/// Decide whether a queued op is done, given the server's current flags
/// for the UID (`None` = UID absent from the folder). Used both as the
/// pre-STORE check (already-applied flags need no STORE — Outlook in
/// particular sends no untagged FETCH for a no-change STORE, which used
/// to look like a failure and retry forever) and to verify after a
/// STORE whose FETCH response never arrived.
fn decide_flag_verify(
    current: Option<&[String]>,
    add: &[String],
    remove: &[String],
) -> FlagVerify {
    let Some(current) = current else {
        return FlagVerify::Gone;
    };
    let present = |wanted: &str| current.iter().any(|f| f.eq_ignore_ascii_case(wanted));
    if add.iter().all(|f| present(f)) && remove.iter().all(|f| !present(f)) {
        FlagVerify::Satisfied
    } else {
        FlagVerify::Unsatisfied
    }
}

/// Flush queued local flag changes to the IMAP server on a fresh
/// connection. Local state already reflects the change (local-first);
/// failures leave the ops queued and are reported, never faked.
pub fn push_flag_ops(store: &Store, settings: &AccountSettings) -> Result<FlagPushReport, String> {
    if store.pending_flag_op_count() == 0 {
        return Ok(FlagPushReport::default());
    }
    let mut session = connect_imap(settings)?;
    let report = push_flag_ops_on_session(store, &mut session, &settings.account_key());
    let _ = session.logout();
    Ok(report)
}

/// Batched write-back: ops are grouped by (folder, UIDVALIDITY, add-set,
/// remove-set) and applied with UID STORE over UID sets (chunked), so
/// renaming a label mounted on thousands of messages is a handful of
/// commands per folder. Current FLAGS are fetched first: locations
/// whose flags already match are completed without a STORE (Outlook
/// sends no untagged FETCH for a no-change STORE, so STOREing them
/// looked like a permanent failure), and locations whose UID is gone
/// (moved/deleted elsewhere) are cleared instead of retried forever.
/// A STORE whose FETCH response is missing is verified by re-fetching
/// FLAGS before anything is failed. Only a flag that verifiably did
/// not stick (or a transport error) leaves its ops queued — one
/// group's keyword failure must not globally degrade label sync or
/// drop other ops. (The PERMANENTFLAGS probe during sync is the
/// authoritative signal for servers that cannot create keywords.)
fn push_flag_ops_on_session(
    store: &Store,
    session: &mut imap::Session<imap::Connection>,
    current_account_key: &str,
) -> FlagPushReport {
    let mut report = FlagPushReport::default();
    let ops = store.pending_flag_ops();
    if ops.is_empty() {
        return report;
    }
    let ids: Vec<String> = ops.iter().map(|op| op.email_id.clone()).collect();
    let emails: std::collections::HashMap<String, Email> = store
        .emails_by_ids(&ids)
        .into_iter()
        .map(|e| (e.id.clone(), e))
        .collect();

    // (folder, uid_validity, add, remove) -> [(email_id, uid)]
    type GroupKey = (String, Option<u32>, Vec<String>, Vec<String>);
    let mut groups: std::collections::HashMap<GroupKey, Vec<(String, u32)>> =
        std::collections::HashMap::new();
    let mut done: std::collections::HashMap<String, (Vec<String>, Vec<String>)> =
        std::collections::HashMap::new();
    let mut failed_emails: std::collections::HashSet<String> = std::collections::HashSet::new();

    for op in &ops {
        // A flag that is not a system flag or atom-safe keyword can
        // never be STOREd safely; drop the op instead of retrying (or
        // worse, interpolating it into the command).
        if let Some(invalid) = op
            .add
            .iter()
            .chain(op.remove.iter())
            .find(|flag| !valid_store_flag(flag))
        {
            report.errors.push(format!(
                "旗標「{invalid}」格式不合法，已捨棄該筆旗標同步"
            ));
            done.insert(op.email_id.clone(), (op.add.clone(), op.remove.clone()));
            continue;
        }
        let Some(email) = emails.get(&op.email_id) else {
            // Message deleted locally; drop the op.
            done.insert(op.email_id.clone(), (op.add.clone(), op.remove.clone()));
            continue;
        };
        if email.imap_locations.is_empty() || email.remote_deleted {
            done.insert(op.email_id.clone(), (op.add.clone(), op.remove.clone()));
            continue;
        }
        // Mail from a previous account: its folder/UID locations belong
        // to the old server, so STOREing them here could flag an
        // unrelated message on the current account. Drop the op (the
        // queue is cleared on account switch anyway, so it could never
        // be replayed against the original account) and say so.
        if email.belongs_to_other_account(current_account_key) {
            report.errors.push(format!(
                "「{}」屬於其他帳號（切換帳號前的郵件），旗標同步已捨棄，未變更目前帳號的伺服器；切回原帳號後再操作",
                email.subject
            ));
            done.insert(op.email_id.clone(), (op.add.clone(), op.remove.clone()));
            continue;
        }
        for loc in &email.imap_locations {
            match loc.uid {
                Some(uid) => {
                    groups
                        .entry((
                            loc.folder.clone(),
                            loc.uid_validity,
                            op.add.clone(),
                            op.remove.clone(),
                        ))
                        .or_default()
                        .push((op.email_id.clone(), uid));
                }
                None => {
                    failed_emails.insert(op.email_id.clone());
                    report.errors.push(format!(
                        "「{}」在資料夾「{}」沒有 IMAP UID，旗標同步待下次同步校正",
                        email.subject, loc.folder
                    ));
                }
            }
        }
    }

    let is_keyword = |flag: &str| !flag.starts_with('\\');

    // Currently SELECTed folder and its UIDVALIDITY.
    let mut selected: Option<(String, Option<u32>)> = None;
    for ((folder, recorded_validity, add, remove), members) in groups {
        if selected.as_ref().map(|(name, _)| name.as_str()) != Some(folder.as_str()) {
            match session.select(&folder) {
                Ok(mailbox) => selected = Some((folder.clone(), mailbox.uid_validity)),
                Err(e) => {
                    report
                        .errors
                        .push(format!("無法開啟 IMAP 資料夾「{folder}」同步旗標：{e}"));
                    for (email_id, _) in &members {
                        failed_emails.insert(email_id.clone());
                    }
                    continue;
                }
            }
        }
        let current_validity = selected.as_ref().and_then(|(_, validity)| *validity);
        if let Err(message) = check_uid_validity(recorded_validity, current_validity, &folder) {
            report.errors.push(message);
            for (email_id, _) in &members {
                failed_emails.insert(email_id.clone());
            }
            continue;
        }
        // UID STORE against a nonexistent UID returns OK on many
        // servers, and a no-change STORE may return no FETCH at all
        // (Outlook), so fetch current FLAGS first: gone locations are
        // cleared (that copy was moved/deleted; retrying can never
        // succeed), already-matching locations complete without a
        // STORE, and only the rest are STOREd below.
        let mut member_failed: std::collections::HashSet<String> =
            std::collections::HashSet::new();
        let mut existing: Vec<(String, u32)> = Vec::new();
        let mut current_flags: std::collections::HashMap<u32, Vec<String>> =
            std::collections::HashMap::new();
        let mut gone_locations = 0usize;
        let mut existence_check_failed = false;
        for chunk in members.chunks(500) {
            let set = chunk
                .iter()
                .map(|(_, uid)| uid.to_string())
                .collect::<Vec<_>>()
                .join(",");
            match session.uid_fetch(&set, "(UID FLAGS)") {
                Ok(fetches) => {
                    for fetch in fetches.iter() {
                        if let Some(uid) = fetch.uid {
                            current_flags.insert(uid, flag_names(fetch.flags()));
                        }
                    }
                    for (email_id, uid) in chunk {
                        if current_flags.contains_key(uid) {
                            existing.push((email_id.clone(), *uid));
                        } else {
                            gone_locations += 1;
                        }
                    }
                }
                Err(e) => {
                    existence_check_failed = true;
                    report.errors.push(format!(
                        "確認郵件是否存在失敗（資料夾「{folder}」）：{e}，旗標同步保留待重試"
                    ));
                    break;
                }
            }
        }
        if existence_check_failed {
            for (email_id, _) in &members {
                failed_emails.insert(email_id.clone());
            }
            continue;
        }
        if gone_locations > 0 {
            report.notices.push(format!(
                "有 {gone_locations} 個郵件位置已不存在於伺服器資料夾「{folder}」（可能已搬移或刪除），該位置的旗標同步已清除，不再重試"
            ));
        }
        let already_satisfied = existing
            .iter()
            .filter(|(_, uid)| {
                decide_flag_verify(
                    current_flags.get(uid).map(|flags| flags.as_slice()),
                    &add,
                    &remove,
                ) == FlagVerify::Satisfied
            })
            .count();
        if already_satisfied > 0 {
            report.notices.push(format!(
                "有 {already_satisfied} 個郵件位置的旗標在伺服器資料夾「{folder}」已是目標狀態，已自動清除待同步，不再重試"
            ));
        }

        // Split system flags from keywords so a keyword rejection is
        // distinguishable from a system-flag failure in the report.
        let add_system: Vec<&String> = add.iter().filter(|f| !is_keyword(f)).collect();
        let add_keywords: Vec<&String> = add.iter().filter(|f| is_keyword(f)).collect();
        let remove_system: Vec<&String> = remove.iter().filter(|f| !is_keyword(f)).collect();
        let remove_keywords: Vec<&String> = remove.iter().filter(|f| is_keyword(f)).collect();

        // Locations resolved by re-verification after a STORE whose
        // FETCH response never arrived (counted for the notice below).
        let mut verified_after_missing = 0usize;
        let mut gone_after_store = 0usize;
        let mut run_store = |session: &mut imap::Session<imap::Connection>,
                             members: &[(String, u32)],
                             sign: char,
                             flags: &[&String],
                             expect_present: bool,
                             member_failed: &mut std::collections::HashSet<String>,
                             report: &mut FlagPushReport| {
            if flags.is_empty() || members.is_empty() {
                return;
            }
            let flag_strings: Vec<String> = flags.iter().map(|f| (*f).clone()).collect();
            let (want_add, want_remove): (&[String], &[String]) = if expect_present {
                (&flag_strings, &[])
            } else {
                (&[], &flag_strings)
            };
            // Skip locations already in the target state for this
            // subset: STOREing them is a no-change STORE, which some
            // servers (Outlook) answer without any FETCH response.
            let pending: Vec<(String, u32)> = members
                .iter()
                .filter(|(_, uid)| {
                    decide_flag_verify(
                        current_flags.get(uid).map(|current| current.as_slice()),
                        want_add,
                        want_remove,
                    ) != FlagVerify::Satisfied
                })
                .cloned()
                .collect();
            if pending.is_empty() {
                return;
            }
            let flag_list = flag_strings.join(" ");
            let mut reported_not_stuck = false;
            let mut reported_missing_unsatisfied = false;
            for chunk in pending.chunks(200) {
                let set = chunk
                    .iter()
                    .map(|(_, uid)| uid.to_string())
                    .collect::<Vec<_>>()
                    .join(",");
                match session.uid_store(&set, format!("{sign}FLAGS ({flag_list})")) {
                    Ok(fetches) => {
                        let mut by_uid: std::collections::HashMap<u32, Vec<String>> =
                            std::collections::HashMap::new();
                        for fetch in fetches.iter() {
                            if let Some(uid) = fetch.uid {
                                by_uid.insert(uid, flag_names(fetch.flags()));
                            }
                        }
                        let mut missing: Vec<(String, u32)> = Vec::new();
                        for (email_id, uid) in chunk {
                            match by_uid.get(uid) {
                                Some(flags_now) => {
                                    if decide_flag_verify(
                                        Some(flags_now.as_slice()),
                                        want_add,
                                        want_remove,
                                    ) != FlagVerify::Satisfied
                                    {
                                        member_failed.insert(email_id.clone());
                                        if !reported_not_stuck {
                                            reported_not_stuck = true;
                                            report.errors.push(format!(
                                                "伺服器回傳的旗標仍未生效（{flag_list}，資料夾「{folder}」），該批旗標同步保留待重試"
                                            ));
                                        }
                                    }
                                }
                                None => missing.push((email_id.clone(), *uid)),
                            }
                        }
                        // No FETCH response for these UIDs. That alone
                        // is not a failure (no-change STOREs do this):
                        // re-fetch FLAGS and decide from the truth.
                        for verify_chunk in missing.chunks(500) {
                            let verify_set = verify_chunk
                                .iter()
                                .map(|(_, uid)| uid.to_string())
                                .collect::<Vec<_>>()
                                .join(",");
                            match session.uid_fetch(&verify_set, "(UID FLAGS)") {
                                Ok(refetches) => {
                                    let mut now_by_uid: std::collections::HashMap<
                                        u32,
                                        Vec<String>,
                                    > = std::collections::HashMap::new();
                                    for fetch in refetches.iter() {
                                        if let Some(uid) = fetch.uid {
                                            now_by_uid
                                                .insert(uid, flag_names(fetch.flags()));
                                        }
                                    }
                                    for (email_id, uid) in verify_chunk {
                                        match decide_flag_verify(
                                            now_by_uid.get(uid).map(|f| f.as_slice()),
                                            want_add,
                                            want_remove,
                                        ) {
                                            FlagVerify::Satisfied => {
                                                verified_after_missing += 1;
                                            }
                                            FlagVerify::Gone => {
                                                gone_after_store += 1;
                                            }
                                            FlagVerify::Unsatisfied => {
                                                member_failed.insert(email_id.clone());
                                                if !reported_missing_unsatisfied {
                                                    reported_missing_unsatisfied = true;
                                                    report.errors.push(format!(
                                                        "伺服器未回傳部分郵件的旗標狀態，重新確認後仍未生效（資料夾「{folder}」），該批旗標同步保留待重試"
                                                    ));
                                                }
                                            }
                                        }
                                    }
                                }
                                Err(e) => {
                                    for (email_id, _) in verify_chunk {
                                        member_failed.insert(email_id.clone());
                                    }
                                    report.errors.push(format!(
                                        "伺服器未回傳部分郵件的旗標狀態，且重新確認失敗（資料夾「{folder}」）：{e}，該批旗標同步保留待重試"
                                    ));
                                }
                            }
                        }
                    }
                    Err(e) => {
                        for (email_id, _) in chunk {
                            member_failed.insert(email_id.clone());
                        }
                        report.errors.push(format!(
                            "同步旗標到伺服器失敗（資料夾「{folder}」）：{e}，該批旗標同步保留待重試"
                        ));
                    }
                }
            }
        };

        run_store(session, &existing, '+', &add_system, true, &mut member_failed, &mut report);
        run_store(session, &existing, '-', &remove_system, false, &mut member_failed, &mut report);
        run_store(session, &existing, '+', &add_keywords, true, &mut member_failed, &mut report);
        run_store(session, &existing, '-', &remove_keywords, false, &mut member_failed, &mut report);

        if verified_after_missing > 0 {
            report.notices.push(format!(
                "伺服器未回傳 {verified_after_missing} 個郵件位置的旗標變更回應（資料夾「{folder}」），重新確認旗標已生效，已自動清除待同步"
            ));
        }
        if gone_after_store > 0 {
            report.notices.push(format!(
                "有 {gone_after_store} 個郵件位置在同步旗標後確認已不存在於伺服器資料夾「{folder}」（可能已搬移或刪除），該位置的旗標同步已清除，不再重試"
            ));
        }

        for (email_id, _) in &members {
            if member_failed.contains(email_id) {
                failed_emails.insert(email_id.clone());
            } else {
                let entry = done.entry(email_id.clone()).or_default();
                for flag in &add {
                    if !entry.0.contains(flag) {
                        entry.0.push(flag.clone());
                    }
                }
                for flag in &remove {
                    if !entry.1.contains(flag) {
                        entry.1.push(flag.clone());
                    }
                }
            }
        }
    }

    // Only complete ops that succeeded in every folder they live in.
    // Ops that failed (including keyword-only failures) stay queued.
    let done_list: Vec<(String, Vec<String>, Vec<String>)> = done
        .into_iter()
        .filter(|(email_id, _)| !failed_emails.contains(email_id))
        .map(|(email_id, (add, remove))| (email_id, add, remove))
        .collect();
    report.pushed = done_list.len();
    if let Err(e) = store.complete_flag_ops(&done_list) {
        report.errors.push(format!("清除已同步旗標佇列失敗：{e}"));
    }
    report
}

// ---------------------------------------------------------------------------
// Server-side moves / permanent deletes (bulk actions sync back)
// ---------------------------------------------------------------------------

/// One message to move (or permanently delete) on the server.
#[derive(Clone, Debug)]
pub struct ServerMoveItem {
    pub email: Email,
    /// Target local view (archive/trash/junk/inbox) or "delete" for
    /// permanent deletion. For move-to-arbitrary-folder this is the
    /// target's local id and `target_folder` carries the exact server
    /// folder (wire name).
    pub target: String,
    pub target_folder: Option<String>,
    /// Local view id the user is acting FROM, when known. The copy
    /// in that view is the one that moves; copies in other folders
    /// (self-sent mail also in Sent) stay put. `None` falls back to
    /// the primary folder's copy.
    pub source_folder: Option<String>,
}

#[derive(Clone, Debug)]
pub struct ServerMoveOutcome {
    pub email_id: String,
    pub target: String,
    /// Source server folder the message was moved from.
    pub source_folder: String,
    /// Local view the user acted from (effective source view), so
    /// the local mirror knows which copy's view was consumed.
    pub source_view: String,
    /// New location after the move (None for delete, or when the new UID
    /// could not be determined yet).
    pub new_location: Option<ImapLocation>,
    /// Highest UID in the target folder before the move; lets the caller
    /// safely advance incremental sync state past the moved message.
    pub target_max_uid_before: Option<u32>,
    pub error: Option<String>,
}

fn conventional_folder_name(special_use: &str) -> &'static str {
    match special_use {
        "archive" => "Archive",
        "trash" => "Trash",
        "junk" => "Junk",
        "sent" => "Sent",
        "drafts" => "Drafts",
        _ => "Archive",
    }
}

/// Resolve the server folder for a local target view: special-use match
/// first (All Mail counts as archive), conventional name second, creating
/// the folder when the server has neither.
fn resolve_target_folder(
    session: &mut imap::Session<imap::Connection>,
    defs: &[ServerFolderDef],
    target: &str,
) -> Result<String, String> {
    if target == "inbox" {
        return Ok("INBOX".to_string());
    }
    if !matches!(target, "archive" | "trash" | "junk" | "sent" | "drafts") {
        return Err(format!("不支援的移動目標：{target}"));
    }
    // Attribute-backed special-use beats a name guess when persisted
    // defs still carry both (pre-conflict-resolution indexes).
    if let Some(def) = defs
        .iter()
        .filter(|d| d.special_use.as_deref() == Some(target) && d.selectable)
        .max_by_key(|d| d.special_use_from_attributes)
    {
        return Ok(def.name.clone());
    }
    if target == "archive" {
        if let Some(def) = defs
            .iter()
            .filter(|d| d.special_use.as_deref() == Some("all") && d.selectable)
            .max_by_key(|d| d.special_use_from_attributes)
        {
            return Ok(def.name.clone());
        }
    }
    let conventional = conventional_folder_name(target);
    // Exact conventional name first: a server may hold both `Archive`
    // and `archive` as distinct folders.
    if let Some(def) = defs
        .iter()
        .find(|d| d.name == conventional)
        .or_else(|| {
            defs.iter()
                .find(|d| d.name.eq_ignore_ascii_case(conventional))
        })
    {
        return Ok(def.name.clone());
    }
    session
        .create(conventional)
        .map_err(|e| format!("伺服器沒有對應的「{target}」資料夾，建立「{conventional}」也失敗：{e}"))?;
    Ok(conventional.to_string())
}

/// (MOVE, UIDPLUS) support from one CAPABILITY query. A failed query
/// (e.g. server rate limit) must surface as an error: treating it as
/// "neither supported" misreports a transient failure as a permanent
/// server limitation and refuses every move.
fn move_capabilities(
    session: &mut imap::Session<imap::Connection>,
) -> Result<(bool, bool), String> {
    let caps = session
        .capabilities()
        .map_err(|e| format!("查詢伺服器能力（CAPABILITY）失敗，請稍後重試：{e}"))?;
    let has = |wanted: &str| {
        caps.iter()
            .any(|cap| format!("{cap:?}").to_ascii_uppercase().contains(wanted))
    };
    Ok((has("MOVE"), has("UIDPLUS")))
}

/// Move one message between server folders; returns the new UID when it can
/// be determined (searched by Message-ID in the target afterwards).
fn move_one_on_server(
    session: &mut imap::Session<imap::Connection>,
    email: &Email,
    source: &ImapLocation,
    target_folder: &str,
    has_move: bool,
    has_uidplus: bool,
) -> Result<(Option<ImapLocation>, Option<u32>), String> {
    let uid = source
        .uid
        .ok_or_else(|| "本地沒有記錄這封郵件的 IMAP UID，無法在伺服器上移動".to_string())?;
    // Without MOVE, moving is COPY + delete-source; without UIDPLUS
    // the delete step would need a bare EXPUNGE, which also permanently
    // removes every other \Deleted message in the folder. Refuse
    // before copying so no duplicate is left behind either.
    if !has_move && !has_uidplus {
        return Err(
            "伺服器不支援 UID MOVE 也不支援 UIDPLUS，無法安全移動郵件（裸 EXPUNGE 會一併永久刪除資料夾中其他已標記刪除的郵件），已取消移動"
                .to_string(),
        );
    }
    let mailbox = session
        .select(&source.folder)
        .map_err(|e| format!("無法開啟來源資料夾「{}」：{e}", source.folder))?;
    check_uid_validity(source.uid_validity, mailbox.uid_validity, &source.folder)?;
    // Snapshot the target's highest UID before the move so the moved
    // message's new UID can be identified afterwards even when it has no
    // Message-ID (the imap crate does not expose COPYUID). Without this,
    // a second move of the same message would fail for lack of a UID.
    let target_max_uid_before = session
        .examine(target_folder)
        .ok()
        .and_then(|_| {
            session
                .uid_search("ALL")
                .ok()
                .and_then(|set| set.into_iter().max())
        })
        .unwrap_or(0);
    // Re-select the source (examine switched the selected mailbox) and
    // re-verify validity + existence: UID MOVE/COPY against a
    // nonexistent UID returns OK on many servers.
    let mailbox = session
        .select(&source.folder)
        .map_err(|e| format!("無法開啟來源資料夾「{}」：{e}", source.folder))?;
    check_uid_validity(source.uid_validity, mailbox.uid_validity, &source.folder)?;
    require_uid_exists(session, uid, &source.folder)?;
    if has_move {
        session
            .uid_mv(uid.to_string(), target_folder)
            .map_err(|e| format!("伺服器移動郵件失敗（UID MOVE）：{e}"))?;
    } else {
        uid_copy_quoted(session, uid, target_folder)?;
        // From here the copy exists in the target; failures must say
        // so, because retrying the move would create another copy.
        session
            .uid_store(uid.to_string(), "+FLAGS.SILENT (\\Deleted)")
            .map_err(|e| {
                format!(
                    "郵件已複製到目標資料夾，但標記刪除來源失敗，來源可能留有重複副本，請勿直接重試移動：{e}"
                )
            })?;
        session.uid_expunge(uid.to_string()).map_err(|e| {
            format!(
                "郵件已複製到目標資料夾，但清除來源失敗（UID EXPUNGE），來源可能留有重複副本，請勿直接重試移動：{e}"
            )
        })?;
    }
    // Find the new UID in the target folder (best effort; sync reconciles).
    let target_mailbox = session.examine(target_folder).ok();
    let target_validity = target_mailbox.and_then(|m| m.uid_validity);
    // Candidates: UIDs that appeared in the target during the move.
    let mut candidates: Vec<u32> = session
        .uid_search("ALL")
        .map(|set| {
            set.into_iter()
                .filter(|u| *u > target_max_uid_before)
                .collect()
        })
        .unwrap_or_default();
    candidates.sort_unstable();
    let candidate_uid = if candidates.len() == 1
        && email.raw_size.map(|size| size > 8 * 1024 * 1024).unwrap_or(false)
    {
        // Single arrival and a huge message: accept without downloading
        // the original just to hash it.
        candidates.first().copied()
    } else if let Some(expected) = email.raw_sha256.as_deref().filter(|h| !h.is_empty()) {
        // Definitive: the candidate whose raw bytes hash to the recorded
        // SHA-256 is the moved message.
        candidates.iter().copied().find(|candidate| {
            fetch_uid_raw(session, *candidate)
                .map(|raw| hex::encode(Sha256::digest(&raw)).eq_ignore_ascii_case(expected))
                .unwrap_or(false)
        })
    } else if candidates.len() == 1 {
        candidates.first().copied()
    } else {
        None
    };
    let new_uid = candidate_uid.or_else(|| email.message_id.as_deref().and_then(|mid| {
        // Unsafe Message-IDs (control chars / whitespace) skip SEARCH
        // and go straight to the header scan.
        let mut uids: Vec<u32> = match message_id_search_query(mid) {
            Some(query) => session
                .uid_search(&query)
                .map(|set| set.into_iter().collect())
                .unwrap_or_default(),
            None => Vec::new(),
        };
        if uids.is_empty() {
            // Header scan is a substring match (References etc. count);
            // verify the Message-ID before trusting the UID.
            if let Some(found) = scan_folder_for_message_id(session, mid) {
                if fetch_uid_raw(session, found)
                    .map(|raw| raw_message_id_matches(&raw, mid))
                    .unwrap_or(false)
                {
                    uids.push(found);
                }
            }
        }
        uids.into_iter().max()
    }));
    Ok((
        Some(ImapLocation {
            folder: target_folder.to_string(),
            uid: new_uid,
            uid_validity: target_validity,
        }),
        Some(target_max_uid_before),
    ))
}

fn delete_one_on_server(
    session: &mut imap::Session<imap::Connection>,
    source: &ImapLocation,
    has_uidplus: bool,
) -> Result<(), String> {
    let uid = source
        .uid
        .ok_or_else(|| "本地沒有記錄這封郵件的 IMAP UID，無法在伺服器上刪除".to_string())?;
    // Without UIDPLUS, permanent deletion would need a bare EXPUNGE,
    // which also permanently removes every other \Deleted message in
    // the folder (possibly marked by another client). Refuse before
    // marking anything.
    if !has_uidplus {
        return Err(
            "伺服器不支援 UIDPLUS，無法只永久刪除這一封郵件（裸 EXPUNGE 會一併永久刪除資料夾中其他已標記刪除的郵件），已取消永久刪除"
                .to_string(),
        );
    }
    let mailbox = session
        .select(&source.folder)
        .map_err(|e| format!("無法開啟來源資料夾「{}」：{e}", source.folder))?;
    check_uid_validity(source.uid_validity, mailbox.uid_validity, &source.folder)?;
    require_uid_exists(session, uid, &source.folder)?;
    session
        .uid_store(uid.to_string(), "+FLAGS.SILENT (\\Deleted)")
        .map_err(|e| format!("標記刪除失敗：{e}"))?;
    session
        .uid_expunge(uid.to_string())
        .map_err(|e| format!("永久刪除失敗（UID EXPUNGE）：{e}"))?;
    Ok(())
}

/// How one server move should be executed, decided from the recorded
/// locations before any IMAP command is issued.
#[derive(Clone, Debug, PartialEq, Eq)]
enum MovePlan {
    /// Source already is the target folder: nothing to do.
    AlreadyThere(ImapLocation),
    /// The message already has a copy in the target folder (Gmail-style
    /// multi-location mail, e.g. INBOX + [Gmail]/Trash). Moving must
    /// only expunge the source-view copy: a real MOVE would create a
    /// second copy in the target that no recorded location points at —
    /// an orphan that permanent delete cannot reach and a full refetch
    /// resurrects. Other locations (copies the user deliberately keeps
    /// in other folders) are preserved; only the copy in the folder
    /// the user is acting from is removed, which is exactly the
    /// Gmail "remove from this view" semantics for archive/trash/junk
    /// and for move-to-folder from the current view.
    DeleteSourceOnly(ImapLocation),
    /// No target copy yet: a real UID MOVE of the source copy.
    Move,
}

/// Local view id one recorded location belongs to: discovered
/// defs first, else the conventional-name guess, so source
/// selection works before the first folder discovery too.
fn location_view(loc_folder: &str, defs: &[ServerFolderDef]) -> String {
    if let Some(def) = defs
        .iter()
        .find(|d| folder_names_equal(&d.name, loc_folder))
    {
        return def.local_id.clone();
    }
    local_folder_id(loc_folder, guess_special_use(loc_folder, None))
}

/// Which recorded copy a move/delete operates on: the copy in the
/// view the user is acting from when the message lives there,
/// else the primary folder's copy, else the first location.
/// Choosing by primary alone was the self-sent delete bug: acting
/// from the inbox moved the Sent copy to Deleted and left the
/// INBOX copy behind.
fn choose_source_location(
    email: &Email,
    defs: &[ServerFolderDef],
    source_folder: Option<&str>,
) -> Option<ImapLocation> {
    let in_view = |view: &str| {
        email
            .imap_locations
            .iter()
            .find(|loc| location_view(&loc.folder, defs) == view)
            .cloned()
    };
    source_folder
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .and_then(in_view)
        .or_else(|| in_view(&email.folder))
        .or_else(|| email.imap_locations.first().cloned())
}

fn plan_move(email: &Email, source: &ImapLocation, target_folder: &str) -> MovePlan {
    if folder_names_equal(&source.folder, target_folder) {
        return MovePlan::AlreadyThere(source.clone());
    }
    if let Some(existing) = email
        .imap_locations
        .iter()
        .find(|loc| folder_names_equal(&loc.folder, target_folder))
    {
        return MovePlan::DeleteSourceOnly(existing.clone());
    }
    MovePlan::Move
}

/// Apply bulk move/delete actions on the IMAP server. Each item succeeds or
/// fails independently; the caller only mirrors successes locally.
pub fn apply_server_moves(
    settings: &AccountSettings,
    defs: &[ServerFolderDef],
    items: &[ServerMoveItem],
) -> Result<Vec<ServerMoveOutcome>, String> {
    let mut session = connect_imap(settings)?;
    // Use the caller's cached defs (kept current by discovery and folder
    // operations). Re-listing every folder with STATUS on each move batch
    // costs ~2 commands per folder and trips server rate limits under
    // rapid moves; only discover when we have nothing cached.
    let defs: Vec<ServerFolderDef> = if defs.is_empty() {
        match list_folders_on_session_counts(&mut session, settings, false) {
            Ok(folders) => folders.iter().map(|f| f.def()).collect(),
            Err(_) => Vec::new(),
        }
    } else {
        defs.to_vec()
    };
    let (has_move, has_uidplus) = move_capabilities(&mut session)?;
    let mut outcomes = Vec::new();
    for item in items {
        let email = &item.email;
        // Source: the copy in the view the user is acting from
        // (falling back to the primary folder's copy). Other copies
        // of the same message stay where they are.
        let source = choose_source_location(email, &defs, item.source_folder.as_deref());
        let Some(source) = source else {
            outcomes.push(ServerMoveOutcome {
                email_id: email.id.clone(),
                target: item.target.clone(),
                source_folder: String::new(),
                source_view: item
                    .source_folder
                    .clone()
                    .unwrap_or_else(|| email.folder.clone()),
                new_location: None,
                target_max_uid_before: None,
                error: Some("這封郵件沒有伺服器位置記錄".to_string()),
            });
            continue;
        };
        let result = if item.target == "delete" {
            // Permanent delete removes every server copy.
            let mut first_error: Option<String> = None;
            for loc in &email.imap_locations {
                if let Err(e) = delete_one_on_server(&mut session, loc, has_uidplus) {
                    first_error = Some(e);
                    break;
                }
            }
            first_error.map_or(Ok((None, None)), Err)
        } else {
            let resolved = match &item.target_folder {
                // Move to an arbitrary folder: it must exist on the server
                // (never silently create a typo'd target).
                Some(folder) => defs
                    .iter()
                    .find(|d| folder_names_equal(&d.name, folder))
                    .map(|d| d.name.clone())
                    .ok_or_else(|| {
                        format!(
                            "目標資料夾「{}」不存在於伺服器（可能已被刪除或改名），請重新整理後再試",
                            decode_modified_utf7(folder)
                        )
                    }),
                None => resolve_target_folder(&mut session, &defs, &item.target),
            };
            match resolved {
                Ok(target_folder) => match plan_move(email, &source, &target_folder) {
                    MovePlan::AlreadyThere(loc) => Ok((Some(loc), None)),
                    MovePlan::DeleteSourceOnly(existing) => {
                        // Target copy already exists: expunge only the
                        // source-view copy (UIDPLUS-guarded inside
                        // delete_one_on_server) instead of MOVEing a
                        // duplicate into the target. The local mirror
                        // then points at the pre-existing target copy.
                        delete_one_on_server(&mut session, &source, has_uidplus)
                            .map(|()| (Some(existing), None))
                    }
                    MovePlan::Move => move_one_on_server(
                        &mut session,
                        email,
                        &source,
                        &target_folder,
                        has_move,
                        has_uidplus,
                    ),
                },
                Err(e) => Err(e),
            }
        };
        match result {
            Ok((new_location, target_max_uid_before)) => outcomes.push(ServerMoveOutcome {
                email_id: email.id.clone(),
                target: item.target.clone(),
                source_folder: source.folder.clone(),
                source_view: item
                    .source_folder
                    .clone()
                    .unwrap_or_else(|| email.folder.clone()),
                new_location,
                target_max_uid_before,
                error: None,
            }),
            Err(message) => outcomes.push(ServerMoveOutcome {
                email_id: email.id.clone(),
                target: item.target.clone(),
                source_folder: source.folder.clone(),
                source_view: item
                    .source_folder
                    .clone()
                    .unwrap_or_else(|| email.folder.clone()),
                new_location: None,
                target_max_uid_before: None,
                error: Some(message),
            }),
        }
    }
    let _ = session.logout();
    Ok(outcomes)
}

fn advance_sync_state_past_move(
    state: &mut SyncState,
    location: &ImapLocation,
    max_before: u32,
) -> bool {
    let (Some(uid), Some(validity)) = (location.uid, location.uid_validity) else {
        return false;
    };
    if max_before.checked_add(1) != Some(uid) {
        return false;
    }
    // The same folder may appear under both its display name and its
    // modified-UTF-7 wire name (settings entries come in both forms);
    // consider every matching entry and update them all, or a stale
    // duplicate would block the advance / resurrect the old last_uid.
    let matching: Vec<(String, FolderSyncState)> = state
        .folders
        .iter()
        .filter(|(name, _)| folder_names_equal(name, &location.folder))
        .map(|(name, saved)| (name.clone(), saved.clone()))
        .collect();
    if matching.is_empty()
        || !matching
            .iter()
            .any(|(_, saved)| saved.uid_validity == Some(validity) && saved.last_uid >= max_before)
    {
        return false;
    }
    let reconcile_deferred = matching.iter().any(|(_, saved)| saved.reconcile_deferred);
    let oldest_uid = matching.iter().filter_map(|(_, saved)| saved.oldest_uid).min();
    for (name, _) in &matching {
        state.folders.insert(
            name.clone(),
            FolderSyncState {
                uid_validity: Some(validity),
                last_uid: uid,
                reconcile_deferred,
                oldest_uid,
            },
        );
    }
    state.folders.insert(
        location.folder.clone(),
        FolderSyncState {
            uid_validity: Some(validity),
            last_uid: uid,
            reconcile_deferred,
            oldest_uid,
        },
    );
    true
}

/// Advance incremental sync state past a message we just moved into a
/// folder, so the next sync does not re-fetch it. Only when provably
/// gap-free: the moved UID is exactly one past the target's pre-move
/// maximum and saved state already covered that maximum. Otherwise an
/// unseen message in between could be skipped forever.
pub fn note_moved_location(
    store: &Store,
    settings: &AccountSettings,
    location: &ImapLocation,
    target_max_uid_before: Option<u32>,
) {
    let (Some(uid), Some(max_before)) = (location.uid, target_max_uid_before)
    else {
        return;
    };
    if max_before.checked_add(1) != Some(uid) {
        return;
    }
    let account = sync_account_key(settings);
    let mut state = load_sync_state(store, &account);
    if advance_sync_state_past_move(&mut state, location, max_before) {
        state.updated_at = Utc::now().to_rfc3339();
        save_sync_state(store, &state);
    }
}

// ---------------------------------------------------------------------------
// Server folder management (CREATE / RENAME / DELETE)
// ---------------------------------------------------------------------------

fn server_delimiter(folders: &[ImapFolderInfo]) -> String {
    folders
        .iter()
        .find_map(|f| f.delimiter.clone())
        .filter(|d| !d.is_empty())
        .unwrap_or_else(|| "/".to_string())
}

fn find_folder<'a>(folders: &'a [ImapFolderInfo], display_path: &str) -> Option<&'a ImapFolderInfo> {
    // Exact (INBOX aside): `Foo` and `foo` may be distinct folders, and
    // this lookup drives rename/delete.
    folders
        .iter()
        .find(|f| folder_names_equal(&f.display_name, display_path))
}

fn is_protected_folder(folder: &ImapFolderInfo) -> Option<String> {
    if folder.name.eq_ignore_ascii_case("INBOX") {
        return Some("收件匣（INBOX）是系統資料夾，不能改名、搬移或刪除".to_string());
    }
    if let Some(special) = &folder.special_use {
        let label = match special.as_str() {
            "sent" => "已寄出",
            "drafts" => "草稿",
            "trash" => "刪除的郵件",
            "junk" => "垃圾郵件",
            "archive" => "封存",
            "all" => "全部郵件",
            "flagged" => "已加星號",
            _ => "系統",
        };
        return Some(format!(
            "「{}」是系統資料夾（{label}），不能改名、搬移或刪除；但可以在它底下新增子資料夾",
            folder.display_name
        ));
    }
    None
}

/// Rewrite sync-state keys under a renamed prefix / drop a deleted subtree.
fn rewrite_sync_state(
    store: &Store,
    settings: &AccountSettings,
    old_display: &str,
    new_display: Option<&str>,
    delimiter: &str,
) {
    let account = sync_account_key(settings);
    let mut state = load_sync_state(store, &account);
    let mut folders = std::collections::HashMap::new();
    for (name, value) in state.folders.drain() {
        let display = decode_modified_utf7(&name);
        match rewrite_path_prefix(&display, old_display, new_display.unwrap_or(""), delimiter) {
            Some(rewritten) if new_display.is_some() => {
                folders.insert(encode_modified_utf7(&rewritten), value);
            }
            Some(_) => { /* deleted subtree: drop state */ }
            None => {
                folders.insert(name, value);
            }
        }
    }
    state.folders = folders;
    state.updated_at = Utc::now().to_rfc3339();
    save_sync_state(store, &state);
}

/// Create a server folder (root or under `parent_path`, display form),
/// add it to the sync checklist and refresh folder defs. The caller syncs
/// it (through the coordinator) so IDLE/poll pick it up with fresh settings.
pub fn create_server_folder(
    store: &Store,
    settings: &AccountSettings,
    parent_path: Option<&str>,
    name: &str,
) -> Result<FolderOpResult, String> {
    let mut session = connect_imap(settings)?;
    let folders = list_folders_on_session_counts(&mut session, settings, false)?;
    let delimiter = server_delimiter(&folders);
    let leaf = validate_folder_segment(name, &delimiter)?;
    let parent = parent_path.map(str::trim).filter(|p| !p.is_empty());
    if let Some(parent) = parent {
        if find_folder(&folders, parent).is_none() {
            let _ = session.logout();
            return Err(format!("父資料夾「{parent}」不存在於伺服器，請重新整理後再試"));
        }
    }
    let display_path = match parent {
        Some(parent) => format!("{parent}{delimiter}{leaf}"),
        None => leaf.clone(),
    };
    if find_folder(&folders, &display_path).is_some() {
        let _ = session.logout();
        return Err(format!("已經有同名資料夾「{display_path}」"));
    }
    let wire = encode_modified_utf7(&display_path);
    let created = session
        .create(&wire)
        .map_err(|e| format!("在伺服器建立資料夾「{display_path}」失敗：{e}"));
    if let Err(message) = created {
        let _ = session.logout();
        return Err(message);
    }
    // Refresh defs from the server so the sidebar tree is authoritative.
    // The folder already exists at this point: a refresh failure is a
    // warning, not a reason to report the create as failed.
    let (folders, refresh_warning) =
        match list_folders_on_session_counts(&mut session, settings, false) {
            Ok(folders) => (folders, None),
            Err(e) => (Vec::new(), Some(e)),
        };
    let _ = session.logout();
    if refresh_warning.is_none() {
        let defs: Vec<ServerFolderDef> = folders.iter().map(|f| f.def()).collect();
        store
            .save_server_folders(defs)
            .map_err(|e| e.to_string())?;
    }
    let def = find_folder(&folders, &display_path);
    let wire_name = def.map(|f| f.name.clone()).unwrap_or(wire);
    let local_id = def
        .map(|f| f.local_id.clone())
        .unwrap_or_else(|| local_folder_id(&wire_name, None));
    let added_to_sync = store.add_sync_folder(&wire_name).map_err(|e| e.to_string())?;
    Ok(FolderOpResult {
        path: display_path.clone(),
        local_id,
        added_to_sync,
        removed_emails: 0,
        message: match &refresh_warning {
            Some(e) => format!(
                "已建立資料夾「{display_path}」並加入同步（重新整理資料夾清單失敗：{e}）"
            ),
            None => format!("已建立資料夾「{display_path}」並加入同步"),
        },
    })
}

/// Rename and/or re-parent a server folder (whole subtree follows).
/// Local references (sync checklist, sync state, message locations, view
/// ids) are rewritten to the new prefix; UIDs and labels are untouched.
pub fn rename_server_folder(
    store: &Store,
    settings: &AccountSettings,
    old_display: &str,
    new_display: &str,
) -> Result<FolderOpResult, String> {
    let old_display = old_display.trim();
    let new_display = new_display.trim();
    let mut session = connect_imap(settings)?;
    let folders = list_folders_on_session_counts(&mut session, settings, false)?;
    let delimiter = server_delimiter(&folders);
    let Some(folder) = find_folder(&folders, old_display) else {
        let _ = session.logout();
        return Err(format!("資料夾「{old_display}」不存在於伺服器，請重新整理後再試"));
    };
    if let Some(reason) = is_protected_folder(folder) {
        let _ = session.logout();
        return Err(reason);
    }
    // Validate every segment of the new path.
    let segments: Vec<&str> = new_display.split(&delimiter).collect();
    if segments.iter().any(|s| s.trim().is_empty()) {
        let _ = session.logout();
        return Err("新路徑不能有空白的層級".to_string());
    }
    for segment in &segments {
        if let Err(message) = validate_folder_segment(segment, &delimiter) {
            let _ = session.logout();
            return Err(message);
        }
    }
    let new_display = segments
        .iter()
        .map(|s| s.trim())
        .collect::<Vec<_>>()
        .join(&delimiter);
    if new_display == old_display {
        let _ = session.logout();
        return Err("新名稱與目前相同，沒有變更".to_string());
    }
    if path_is_in_subtree(&new_display, old_display, &delimiter) {
        let _ = session.logout();
        return Err("不能把資料夾搬到它自己的子資料夾底下".to_string());
    }
    if find_folder(&folders, &new_display).is_some() {
        let _ = session.logout();
        return Err(format!("已經有同名資料夾「{new_display}」"));
    }
    if segments.len() > 1 {
        let parent = segments[..segments.len() - 1].join(&delimiter);
        if find_folder(&folders, &parent).is_none() {
            let _ = session.logout();
            return Err(format!("目標父資料夾「{parent}」不存在於伺服器"));
        }
    }
    let old_wire = folder.name.clone();
    let new_wire = encode_modified_utf7(&new_display);
    let renamed = session
        .rename(&old_wire, &new_wire)
        .map_err(|e| format!("在伺服器改名/搬移資料夾「{old_display}」失敗：{e}"));
    if let Err(message) = renamed {
        let _ = session.logout();
        return Err(message);
    }
    let (folders, refresh_warning) =
        match list_folders_on_session_counts(&mut session, settings, false) {
            Ok(folders) => (folders, None),
            Err(e) => (Vec::new(), Some(e)),
        };
    let _ = session.logout();
    // Local bookkeeping follows the new prefix (the rename already
    // happened on the server, so it must follow even if re-listing
    // failed).
    store
        .rename_sync_folder_prefix(old_display, &new_display, &delimiter)
        .map_err(|e| e.to_string())?;
    rewrite_sync_state(store, settings, old_display, Some(&new_display), &delimiter);
    store
        .rename_folder_paths(old_display, &new_display, &delimiter)
        .map_err(|e| e.to_string())?;
    if refresh_warning.is_none() {
        let defs: Vec<ServerFolderDef> = folders.iter().map(|f| f.def()).collect();
        store
            .save_server_folders(defs)
            .map_err(|e| e.to_string())?;
    }
    let local_id = find_folder(&folders, &new_display)
        .map(|f| f.local_id.clone())
        .unwrap_or_else(|| format!("imap:{new_display}"));
    Ok(FolderOpResult {
        path: new_display.clone(),
        local_id,
        added_to_sync: false,
        removed_emails: 0,
        message: match &refresh_warning {
            Some(e) => format!(
                "資料夾已改為「{new_display}」，子資料夾與郵件位置已跟著更新（重新整理資料夾清單失敗：{e}）"
            ),
            None => format!("資料夾已改為「{new_display}」，子資料夾與郵件位置已跟著更新"),
        },
    })
}

/// Delete a server folder and its whole subtree (deepest first; mail in
/// them is deleted on the server — standard IMAP DELETE semantics, the UI
/// confirms with counts first). Local copies that only lived there are
/// removed too; copies in other folders survive.
pub fn delete_server_folder(
    store: &Store,
    settings: &AccountSettings,
    display_path: &str,
) -> Result<FolderOpResult, String> {
    let display_path = display_path.trim();
    let mut session = connect_imap(settings)?;
    let folders = list_folders_on_session_counts(&mut session, settings, false)?;
    let delimiter = server_delimiter(&folders);
    let Some(folder) = find_folder(&folders, display_path) else {
        let _ = session.logout();
        return Err(format!("資料夾「{display_path}」不存在於伺服器，請重新整理後再試"));
    };
    if let Some(reason) = is_protected_folder(folder) {
        let _ = session.logout();
        return Err(reason);
    }
    let mut subtree: Vec<&ImapFolderInfo> = folders
        .iter()
        .filter(|f| path_is_in_subtree(&f.display_name, display_path, &delimiter))
        .collect();
    // Deepest first: many servers refuse to delete a folder that still
    // has inferior hierarchical names.
    subtree.sort_by_key(|f| std::cmp::Reverse(f.display_name.matches(&delimiter).count()));
    let mut errors: Vec<String> = Vec::new();
    for target in &subtree {
        if let Err(e) = session.delete(&target.name) {
            errors.push(format!("刪除「{}」失敗：{e}", target.display_name));
        }
    }
    // Re-list: local cleanup follows what actually disappeared.
    let folders_after = list_folders_on_session_counts(&mut session, settings, false)?;
    let _ = session.logout();
    let still_there = find_folder(&folders_after, display_path).is_some();
    let mut removed_emails = 0usize;
    if !still_there {
        store
            .remove_sync_folder_subtree(display_path, &delimiter)
            .map_err(|e| e.to_string())?;
        rewrite_sync_state(store, settings, display_path, None, &delimiter);
        removed_emails = store
            .delete_folder_local(display_path, &delimiter)
            .map_err(|e| e.to_string())?;
    }
    let defs: Vec<ServerFolderDef> = folders_after.iter().map(|f| f.def()).collect();
    store
        .save_server_folders(defs)
        .map_err(|e| e.to_string())?;
    if !errors.is_empty() {
        return Err(format!(
            "刪除資料夾未完全成功：{}。{}",
            errors.join("；"),
            if still_there {
                "資料夾仍在伺服器上，本機資料未變更"
            } else {
                "資料夾已刪除，本機已同步清理"
            }
        ));
    }
    Ok(FolderOpResult {
        path: display_path.to_string(),
        local_id: format!("imap:{display_path}"),
        added_to_sync: false,
        removed_emails,
        message: format!(
            "已刪除資料夾「{display_path}」及其子資料夾，本機移除 {removed_emails} 封只存在該處的郵件副本"
        ),
    })
}

/// Rough visible-text length: strip tags / Markdown image and
/// link syntax, count non-whitespace characters. Used only to
/// choose between alternative bodies, never for display.
fn visible_text_len(s: &str) -> usize {
    let mut out = String::with_capacity(s.len());
    let mut in_tag = false;
    for ch in s.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    // Drop Markdown link/image destinations: ](url)
    let mut text = String::with_capacity(out.len());
    let mut rest = out.as_str();
    while let Some(pos) = rest.find("](") {
        text.push_str(&rest[..pos]);
        match rest[pos..].find(')') {
            Some(end) => rest = &rest[pos + end + 1..],
            None => {
                rest = "";
                break;
            }
        }
    }
    text.push_str(rest);
    text.chars().filter(|c| !c.is_whitespace()).count()
}

/// HTML bodies, rescuing parts whose Content-Type has no charset
/// but whose <meta charset> declares one (legacy Big5/GBK mail:
/// mail-parser decodes those as lossy UTF-8 and the body becomes
/// replacement characters). Parts with a header charset keep the
/// parser's decoding (Big5/GBK/ISO-2022-JP/UTF-7 all verified).
fn html_body_with_meta_charset(parsed: &mail_parser::Message<'_>) -> Vec<String> {
    let mut bodies: Vec<String> = parsed
        .html_bodies()
        .map(|c| c.into_owned())
        .collect();
    for part in parsed.parts() {
        if !matches!(part.kind(), PartKind::Html) {
            continue;
        }
        let header_charset = part
            .content_type()
            .and_then(|ct| ct.attribute("charset").map(|v| v.to_string()));
        if header_charset.is_some() {
            continue;
        }
        let bytes = part.decoded();
        let head = &bytes[..bytes.len().min(4096)];
        let head_text = String::from_utf8_lossy(head).to_ascii_lowercase();
        let Some(meta_pos) = head_text.find("charset") else {
            continue;
        };
        let tail = &head_text[meta_pos + "charset".len()..];
        let label: String = tail
            .trim_start_matches(|c: char| c == '=' || c.is_whitespace() || c == '"' || c == '\'')
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | ':'))
            .collect();
        let Some(encoding) = encoding_rs::Encoding::for_label(label.as_bytes()) else {
            continue;
        };
        if encoding == encoding_rs::UTF_8 {
            continue;
        }
        let (decoded, _, _) = encoding.decode(&bytes);
        let decoded = decoded.into_owned();
        // Replace the lossy copy of this part (same visible
        // skeleton, fewer replacement characters).
        if let Some(slot) = bodies
            .iter_mut()
            .find(|b| b.matches('\u{fffd}').count() > decoded.matches('\u{fffd}').count())
        {
            *slot = decoded;
        } else if bodies.is_empty() {
            bodies.push(decoded);
        }
    }
    bodies
}

/// Parse one raw RFC 822 message fetched from IMAP. Returns `None` when the parser cannot
/// make sense of the payload at all.
pub fn parse_fetched_message(
    raw: &[u8],
    folder: &str,
    local_folder: &str,
    seen: bool,
    flagged: bool,
    keywords: Vec<String>,
    internal_date: Option<DateTime<Utc>>,
    imap_uid: Option<u32>,
    uid_validity: Option<u32>,
) -> Option<IncomingMessage> {
    let parsed = MessageParser::default().parse(raw)?;

    let mut warnings: Vec<String> = Vec::new();
    let message_id = parsed
        .message_id()
        .map(normalize_message_id)
        .map(|s| truncate_chars(s, 1000))
        .filter(|s| !s.is_empty());
    // Message-IDs are matched case-insensitively everywhere else
    // (References threading already is), so the dedupe key is too:
    // `<CaseID@x>` and `<caseid@x>` are the same message, not two.
    let dedupe_key = message_id
        .as_ref()
        .map(|mid| mid.to_ascii_lowercase())
        .unwrap_or_else(|| {
            let mut hasher = Sha256::new();
            hasher.update(raw);
            format!("raw-{}", hex::encode(&hasher.finalize()[..16]))
        });

    let subject = truncate_chars(
        parsed.subject().map(|s| s.trim().to_string()).unwrap_or_default(),
        MAX_SUBJECT_CHARS,
    );
    let from_list = parsed.from().map(contacts_from_list).unwrap_or_default();
    let from = from_list
        .first()
        .cloned()
        .or_else(|| parsed.sender().map(contacts_from_list).and_then(|l| l.into_iter().next()))
        .unwrap_or_else(|| Contact::new("未知寄件人", "unknown@localhost"));
    let reply_to = parsed.reply_to().map(contacts_from_list).unwrap_or_default();
    let to = parsed.to().map(contacts_from_list).unwrap_or_default();
    let cc = parsed.cc().map(contacts_from_list).unwrap_or_default();

    let (date, date_suspect) = sane_message_date(
        parsed
            .date()
            .and_then(|d| Utc.timestamp_opt(d.to_timestamp(), 0).single()),
        raw_header_year(raw),
        internal_date,
        Utc::now(),
    );

    let references = parsed
        .references()
        .map(|list| {
            list.iter()
                .take(100)
                .map(normalize_message_id)
                .map(|s| truncate_chars(s, 1000))
                .filter(|s| !s.is_empty())
                .collect()
        })
        .unwrap_or_default();
    let in_reply_to = parsed
        .in_reply_to()
        .map(|list| {
            list.iter()
                .take(100)
                .map(normalize_message_id)
                .map(|s| truncate_chars(s, 1000))
                .filter(|s| !s.is_empty())
                .collect()
        })
        .unwrap_or_default();

    // Prefer HTML (converted to Markdown) for rich formatting, falling back to plain text.
    // With several HTML parts (stub + full version) the longest
    // visible text wins instead of whichever came first.
    let html_text: Option<String> = html_body_with_meta_charset(&parsed)
        .into_iter()
        .filter(|s| !s.trim().is_empty())
        .max_by_key(|s| visible_text_len(s));
    let plain_text: Option<String> = parsed
        .text_bodies()
        .map(|c| c.into_owned())
        .find(|s| !s.trim().is_empty() && !s.contains("BEGIN:VCALENDAR"));
    let body_html = html_text
        .as_ref()
        .filter(|h| h.len() <= MAX_HTML_STORAGE_BYTES)
        .cloned();
    let body_md = truncate_chars(match (html_text, plain_text) {
        (Some(html), Some(plain)) => {
            let converted = html_to_markdown(&html);
            if converted.trim().is_empty() {
                plain.trim().to_string()
            } else if visible_text_len(&converted) < 30
                && plain.trim().chars().count() > 60
                && !plain.trim().contains(converted.trim())
            {
                // Image-only / "view in browser" HTML stub with a
                // full plain alternative: the Markdown data layer
                // must not lose the only readable text. Keep the
                // converted stub (banner image) plus the plain body.
                format!("{}\n\n{}", converted.trim(), plain.trim())
            } else {
                converted
            }
        }
        (Some(html), None) => html_to_markdown(&html),
        (None, Some(plain)) => plain.trim().to_string(),
        (None, None) => String::new(),
    }, MAX_BODY_CHARS);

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
            if part.decoded().len() > 1024 * 1024 {
                continue;
            }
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
    let mut attachment_total: usize = 0;
    let raw_too_large = raw.len() > MAX_RAW_BYTES_FOR_ATTACHMENTS;
    if raw_too_large {
        warnings.push(format!(
            "郵件原始大小 {} bytes 超過上限，附件已略過（郵件本文仍匯入）",
            raw.len()
        ));
    }
    for (idx, part) in parsed.attachments().enumerate() {
        if attachments.len() >= MAX_ATTACHMENTS_PER_MESSAGE {
            warnings.push(format!(
                "附件數量超過 {MAX_ATTACHMENTS_PER_MESSAGE} 個上限，其餘附件已略過"
            ));
            break;
        }
        let mime = part
            .content_type()
            .map(|ct| {
                let base = ct.ctype();
                let sub = ct.subtype().unwrap_or("octet-stream");
                format!("{base}/{sub}")
            })
            .unwrap_or_else(|| "application/octet-stream".to_string());
        let mime = truncate_chars(
            mime.chars().filter(|c| !c.is_control()).collect::<String>().to_ascii_lowercase(),
            200,
        );
        let name = part
            .attachment_name()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        if name.is_none() && matches!(part.kind(), PartKind::Text | PartKind::Html) {
            continue;
        }
        // Incoming names get the same sanitization as uploads (path
        // separators, Windows reserved names, control chars, length).
        let raw_name = name.unwrap_or_else(|| {
            format!("attachment-{}.{}", idx + 1, extension_for_mime(&mime))
        });
        let name = crate::store::upload_file_name(Some(&raw_name), extension_for_mime(&mime));
        if raw_too_large {
            continue;
        }
        let decoded_len = part.decoded().len();
        if attachment_total.saturating_add(decoded_len) > MAX_ATTACHMENT_TOTAL_BYTES {
            warnings.push(format!(
                "附件「{name}」使單封附件總量超過 {}MB 上限，已略過該附件",
                MAX_ATTACHMENT_TOTAL_BYTES / (1024 * 1024)
            ));
            continue;
        }
        // Zero-byte attachments are real attachments; keep them.
        let bytes = part.decoded().to_vec();
        attachment_total += bytes.len();
        let content_id = part
            .content_id()
            .map(|c| c.trim().trim_start_matches('<').trim_end_matches('>').trim().to_string())
            .filter(|c| !c.is_empty() && c.chars().count() <= 512);
        attachments.push(IncomingAttachment { name, mime, bytes, content_id });
    }

    if let Some(bytes) = calendar_bytes {
        let already = attachments.iter().any(|a| {
            a.mime.eq_ignore_ascii_case("text/calendar")
                || a.name.to_ascii_lowercase().ends_with(".ics")
        });
        if !already
            && attachments.len() < MAX_ATTACHMENTS_PER_MESSAGE
            && attachment_total.saturating_add(bytes.len()) <= MAX_ATTACHMENT_TOTAL_BYTES
            && !raw_too_large
        {
            attachments.push(IncomingAttachment {
                name: "invite.ics".to_string(),
                mime: "text/calendar".to_string(),
                bytes,
                content_id: None,
            });
        }
    }

    Some(IncomingMessage {
        dedupe_key,
        message_id,
        references,
        in_reply_to,
        folder: folder.to_string(),
        local_folder: local_folder.to_string(),
        from,
        from_all: from_list,
        reply_to,
        to,
        cc,
        subject,
        date,
        date_suspect,
        read: seen,
        starred: flagged,
        keywords: keywords
            .into_iter()
            .take(200)
            .map(|k| truncate_chars(k, 255))
            .collect(),
        body_md,
        body_html,
        attachments,
        imap_uid,
        uid_validity,
        raw_sha256: hex::encode(Sha256::digest(raw)),
        raw_size: raw.len() as u64,
        calendar,
        auth,
        account_key: None,
        warnings,
        local_only: false,
    })
}

/// Parse a user-uploaded .eml file as a local-only message for the
/// inbox. Same poison-mail caps as IMAP import (attachment count /
/// size, subject/recipient truncation, HTML nesting degrade).
pub fn parse_eml_bytes(raw: &[u8]) -> Option<IncomingMessage> {
    // Reject non-mail uploads: a real .eml starts with an RFC 822
    // header block containing at least one well-known header.
    let head = &raw[..raw.len().min(64 * 1024)];
    let head_text = String::from_utf8_lossy(head);
    let has_mail_header = head_text.lines().take_while(|line| !line.trim().is_empty()).any(|line| {
        line.split_once(':').is_some_and(|(key, _)| {
            matches!(
                key.trim().to_ascii_lowercase().as_str(),
                "from" | "subject" | "date" | "message-id" | "to" | "mime-version" | "content-type"
            )
        })
    });
    if !has_mail_header {
        return None;
    }
    let mut msg = parse_fetched_message(raw, "", "inbox", false, false, Vec::new(), None, None, None)?;
    msg.local_only = true;
    Some(msg)
}

fn contacts_from_list(list: AddressList<'_>) -> Vec<Contact> {
    let mut out: Vec<Contact> = Vec::new();
    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
    for mailbox in list.mailboxes() {
        if out.len() >= MAX_RECIPIENTS_PER_FIELD {
            break;
        }
        let Some(email) = mailbox.address().map(|s| s.trim().to_string()) else {
            continue;
        };
        if email.is_empty()
            || !email.contains('@')
            || email.chars().count() > 320
            || email.chars().any(|c| c.is_control() || c.is_whitespace())
        {
            continue;
        }
        if !seen.insert(email.to_ascii_lowercase()) {
            continue;
        }
        // Strip controls/bidi format chars from untrusted display
        // names (From/Reply-To spoofing surface).
        let name = truncate_chars(
            crate::store::strip_header_controls(
                mailbox.name().map(|s| s.trim()).unwrap_or_default(),
            ),
            200,
        );
        out.push(Contact::new(name, email));
    }
    out
}

fn normalize_message_id(raw: &str) -> String {
    raw.trim().trim_start_matches('<').trim_end_matches('>').trim().to_string()
}

/// How far ahead of the server's INTERNALDATE a sender Date may be
/// before it stops being clock skew and starts being a pin-to-top
/// forgery. Two days covers badly set sender clocks and time zones.
const DATE_FUTURE_TOLERANCE_SECS: i64 = 2 * 24 * 60 * 60;

/// Decide the stored date for an incoming message. The sender's Date
/// header is untrusted: a far-future date would pin the mail to the
/// top of every list forever, and lenient parsers turn absurd years
/// (0001, 9999) into plausible-looking ones. Implausible header dates
/// fall back to the server INTERNALDATE (or now) and are flagged.
/// Returns (date, suspect).
fn sane_message_date(
    header_date: Option<DateTime<Utc>>,
    header_year: Option<i64>,
    internal_date: Option<DateTime<Utc>>,
    now: DateTime<Utc>,
) -> (DateTime<Utc>, bool) {
    // The server clock is not fully trusted either, but it is the
    // arrival evidence we have; only a wildly future INTERNALDATE is
    // replaced by local now.
    let arrival = match internal_date {
        Some(internal) if internal.timestamp() <= now.timestamp() + DATE_FUTURE_TOLERANCE_SECS => {
            internal
        }
        _ => now,
    };
    let Some(header) = header_date else {
        return (arrival, false);
    };
    let year_implausible = header_year
        .map(|year| !(1970..=2100).contains(&year))
        .unwrap_or(false);
    let reference = arrival;
    let future_implausible =
        header.timestamp() > reference.timestamp() + DATE_FUTURE_TOLERANCE_SECS;
    let past_implausible = header.timestamp() < 0;
    if year_implausible || future_implausible || past_implausible {
        (arrival, true)
    } else {
        (header, false)
    }
}

/// The year of the raw `Date:` header, if recognisable. The parsed
/// date alone cannot reveal `0001` (lenient parsers map it to 2001),
/// so the raw header is checked for absurd years directly. The year
/// is located relative to the month name so a `+0800` zone or a
/// two-digit obsolete year is not mistaken for it.
fn raw_header_year(raw: &[u8]) -> Option<i64> {
    let text = String::from_utf8_lossy(raw);
    let mut value = String::new();
    let mut in_date = false;
    for line in text.lines() {
        if line.is_empty() {
            break; // end of headers
        }
        if line.starts_with([' ', '\t']) {
            if in_date {
                value.push(' ');
                value.push_str(line.trim());
            }
            continue;
        }
        in_date = line
            .split(':')
            .next()
            .map(|name| name.trim().eq_ignore_ascii_case("date"))
            .unwrap_or(false);
        if in_date {
            if let Some((_, rest)) = line.split_once(':') {
                value = rest.trim().to_string();
            }
        }
    }
    if value.is_empty() {
        return None;
    }
    const MONTHS: [&str; 12] = [
        "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
    ];
    let tokens: Vec<&str> = value
        .split(|c: char| c.is_whitespace() || c == ',')
        .filter(|t| !t.is_empty())
        .collect();
    let month_idx = tokens.iter().position(|t| {
        MONTHS.contains(&t.trim_matches(|c: char| !c.is_ascii_alphabetic()).to_ascii_lowercase().as_str())
    })?;
    // Year follows the month: `15 Jan 2027` or `Jan 15 2027`; an
    // obsolete two-digit year (`15 Jan 99`) maps per RFC 5322.
    for token in tokens.iter().skip(month_idx + 1).take(2) {
        let token = token.trim_matches(|c: char| !c.is_ascii_digit());
        if token.len() == 4 {
            return token.parse::<i64>().ok();
        }
    }
    let year_token = tokens.get(month_idx + 2).or_else(|| tokens.get(month_idx + 1))?;
    let year_token = year_token.trim_matches(|c: char| !c.is_ascii_digit());
    if year_token.len() == 2 {
        let yy: i64 = year_token.parse().ok()?;
        return Some(if yy < 50 { 2000 + yy } else { 1900 + yy });
    }
    None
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
        let segment = strip_comments(&segment);
        if idx == 0 {
            // Normally the first segment is the authserv-id. Some
            // servers omit it and start directly with a method result
            // (`spf=pass ...`); only skip the segment when it is not
            // a known dkim/spf/dmarc method result.
            let first = segment.split_whitespace().next().unwrap_or_default();
            let is_method = first
                .split_once('=')
                .map(|(method, result)| {
                    matches!(
                        method.trim().to_ascii_lowercase().as_str(),
                        "dkim" | "spf" | "dmarc"
                    ) && !result.trim().trim_matches('"').is_empty()
                })
                .unwrap_or(false);
            if !is_method {
                continue; // authserv-id
            }
        }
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

/// Re-parse stored Authentication-Results raw value(s) (joined by
/// newlines in `AuthResults::raw`) and fill only missing methods.
/// Used by the startup backfill for mail imported before the
/// first-segment method fix; existing verdicts are never overwritten.
pub fn backfill_auth_from_raw(auth: &mut AuthResults) -> bool {
    if auth.raw.trim().is_empty() {
        return false;
    }
    let mut changed = false;
    for value in auth.raw.lines() {
        let (dkim, spf, dmarc) = parse_one_auth_results(value);
        if auth.dkim.is_none() && dkim.is_some() {
            auth.dkim = dkim;
            changed = true;
        }
        if auth.spf.is_none() && spf.is_some() {
            auth.spf = spf;
            changed = true;
        }
        if auth.dmarc.is_none() && dmarc.is_some() {
            auth.dmarc = dmarc;
            changed = true;
        }
        if auth.dkim.is_some() && auth.spf.is_some() && auth.dmarc.is_some() {
            break;
        }
    }
    changed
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
    // Cap the whole filename at 200 bytes (filesystem limits are in
    // bytes, and 80 CJK chars alone are 240 bytes), never splitting a
    // multi-byte character.
    let mut base = String::new();
    for ch in cleaned.trim().trim_matches('.').chars() {
        if base.len() + ch.len_utf8() > 200 - ".eml".len() {
            break;
        }
        base.push(ch);
    }
    base = base.trim().trim_matches('.').to_string();
    if base.is_empty() {
        base = "原始郵件".to_string();
    }
    format!("{base}.eml")
}

/// IMAP SEARCH query locating one message by its Message-ID header, or
/// `None` when the ID is not safe to interpolate: Message-IDs come from
/// untrusted mail, and control characters (CR/LF) or whitespace could
/// inject extra SEARCH criteria or a whole second command. Callers
/// fall back to scanning headers for those.
fn message_id_search_query(message_id: &str) -> Option<String> {
    let id = normalize_message_id(message_id);
    if id.is_empty() || id.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return None;
    }
    let escaped = id.replace('\\', "\\\\").replace('"', "\\\"");
    Some(format!("HEADER Message-ID \"<{escaped}>\""))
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
    if needle.is_empty() {
        return None;
    }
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
    if !settings.credential_ready() {
        return Err(RawEmlError::Invalid(settings.credential_missing_message()));
    }

    let configured_folder = if settings.imap_folder.trim().is_empty() {
        "INBOX".to_string()
    } else {
        settings.imap_folder.trim().to_string()
    };
    let checked_folders = settings.sync_folders();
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
        &checked_folders,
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
    checked_folders: &[String],
) -> Result<RawEml, RawEmlError> {
    // Fast path: exact UID in any recorded location, UIDVALIDITY must match.
    let mut locations: Vec<(String, u32, u32)> = email
        .imap_locations
        .iter()
        .filter_map(|loc| Some((loc.folder.clone(), loc.uid?, loc.uid_validity?)))
        .collect();
    if let (Some(uid), Some(validity)) = (email.imap_uid, email.uid_validity) {
        if !locations
            .iter()
            .any(|(f, u, _)| folder_names_equal(f, source_folder) && *u == uid)
        {
            locations.push((source_folder.to_string(), uid, validity));
        }
    }
    for (loc_folder, uid, validity) in &locations {
        let (uid, validity) = (*uid, *validity);
        if let Ok(mailbox) = session.examine(loc_folder) {
            if mailbox.uid_validity == Some(validity) {
                if let Some(bytes) = fetch_uid_raw(session, uid) {
                    // Guard against a UID that now points at a different message.
                    let id_ok = message_id.map(|mid| raw_message_id_matches(&bytes, mid)).unwrap_or(true);
                    if id_ok {
                        // A hash mismatch on this copy may just mean a
                        // different copy of the same Message-ID; keep
                        // looking instead of failing outright.
                        let Ok(sha256) = verify_raw_hash(email.raw_sha256.as_deref(), &bytes)
                        else {
                            continue;
                        };
                        let (calendar, auth) = parse_calendar_auth(&bytes);
                        return Ok(RawEml {
                            size: bytes.len() as u64,
                            bytes,
                            filename: eml_filename(&email.subject),
                            sha256,
                            imap_uid: Some(uid),
                            uid_validity: Some(validity),
                            folder: loc_folder.clone(),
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
    let mut candidates: Vec<&str> = vec![source_folder, configured_folder, "INBOX"];
    candidates.extend(email.imap_locations.iter().map(|loc| loc.folder.as_str()));
    candidates.extend(checked_folders.iter().map(|f| f.as_str()));
    for folder in candidates {
        if !folders.iter().any(|f| folder_names_equal(f, folder)) {
            folders.push(folder.to_string());
        }
    }
    if let Ok(names) = session.list(None, Some("*")) {
        for name in names.iter() {
            let folder = name.name().to_string();
            if !folder.is_empty() && !folders.iter().any(|f| folder_names_equal(f, &folder)) {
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
        // Unsafe Message-IDs skip SEARCH and go straight to header scan.
        let mut uids: Vec<u32> = match &query {
            Some(query) => session
                .uid_search(query)
                .map(|set| set.into_iter().collect())
                .unwrap_or_default(),
            None => Vec::new(),
        };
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
            let Ok(sha256) = verify_raw_hash(email.raw_sha256.as_deref(), &bytes) else {
                continue;
            };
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
    Ok(build_smtp_transport_with_token(settings)?.0)
}

/// Also returns the OAuth access token used (None in password mode)
/// so an auth-stage rejection can invalidate exactly that token.
fn build_smtp_transport_with_token(
    settings: &AccountSettings,
) -> Result<(SmtpTransport, Option<String>), String> {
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
    let mut used_token: Option<String> = None;
    if settings.is_microsoft_oauth() {
        // SMTP AUTH XOAUTH2 with the centrally resolved access token.
        // No silent unauthenticated fallback in OAuth mode: Outlook.com
        // would reject it anyway, and the user needs the relogin hint.
        let access_token = crate::oauth::ensure_access_token(settings)?;
        used_token = Some(access_token.clone());
        builder = builder
            .credentials(Credentials::new(username, access_token))
            .authentication(vec![Mechanism::Xoauth2]);
    } else if !username.is_empty() && !settings.password.is_empty() {
        builder = builder.credentials(Credentials::new(username, settings.password.clone()));
    }
    Ok((builder.build(), used_token))
}

/// True when an SMTP failure happened at the AUTH stage (535 /
/// authentication rejected): the message was definitely not sent, so
/// one retry after a forced token refresh is safe. Any later-stage
/// failure (RCPT/DATA/network) must never auto-retry.
fn smtp_auth_rejected(err: &lettre::transport::smtp::Error) -> bool {
    let text = err.to_string().to_ascii_lowercase();
    text.contains("535")
        || text.contains("authentication")
        || text.contains("auth failed")
        || text.contains("credentials")
}

/// Connect to the SMTP server and verify that authentication works.
pub fn test_smtp(settings: &AccountSettings) -> Result<String, String> {
    let (transport, used_token) = build_smtp_transport_with_token(settings)?;
    let first = transport.test_connection();
    let first = match first {
        Err(e) if settings.is_microsoft_oauth() && smtp_auth_rejected(&e) => {
            if let Some(token) = &used_token {
                crate::oauth::invalidate_access_token(token);
            }
            build_smtp_transport(settings)?.test_connection()
        }
        other => other,
    };
    match first {
        Ok(true) => Ok(if !settings.credential_ready() && !settings.is_microsoft_oauth() {
            format!(
                "SMTP 連線成功（未提供密碼，未認證）（{}:{}）",
                settings.smtp_host.trim(),
                settings.smtp_port
            )
        } else {
            format!(
                "SMTP 連線與認證成功（{}:{}）",
                settings.smtp_host.trim(),
                settings.smtp_port
            )
        }),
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
    let message = build_smtp_message(email, in_reply_to, attachments, calendar)?;
    deliver_smtp_message(settings, &message)
}

/// Build the outgoing RFC 822 message: multipart/alternative with a
/// readable plain-text part (Markdown syntax rendered away, links kept)
/// and a normal HTML part other mail clients render, plus inline CID
/// images / file attachments / calendar part as needed. Split out of
/// the SMTP send so tests can inspect the exact EML structure.
fn build_smtp_message(
    email: &Email,
    in_reply_to: Option<&str>,
    attachments: &[(Attachment, Vec<u8>)],
    calendar: Option<(&str, &str)>,
) -> Result<Message, String> {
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
    // Stamp the Date from the prepared email so the server
    // auto-saved Sent copy carries the same timestamp as the local
    // Sent copy (dedup of a rewritten Message-ID compares them).
    builder = builder.date(SystemTime::from(email.date));

    // Message-IDs come from untrusted mail (In-Reply-To); only emit
    // them when they are a single whitespace/control-free token.
    let safe_id = |raw: &str| -> Option<String> {
        let id = normalize_message_id(raw);
        if id.is_empty() || id.chars().any(|c| c.is_control() || c.is_whitespace()) {
            None
        } else {
            Some(id)
        }
    };
    if let Some(id) = email.message_id.as_deref().and_then(safe_id) {
        builder = builder.message_id(Some(format!("<{id}>")));
    }
    if let Some(parent) = in_reply_to.and_then(safe_id) {
        builder = builder.in_reply_to(format!("<{parent}>"));
    }
    // Never silently drop a recipient the address parser rejects:
    // sending to a subset while reporting success is data loss.
    for c in &email.to {
        builder = builder.to(contact_to_mailbox(c)?);
    }
    for c in &email.cc {
        builder = builder.cc(contact_to_mailbox(c)?);
    }
    for c in &email.bcc {
        builder = builder.bcc(contact_to_mailbox(c)?);
    }

    // The text/plain alternative must read as plain text in clients
    // that prefer it: render the Markdown away instead of shipping
    // **bold** / [link](url) / table pipes verbatim.
    let plain = if email.body_md.trim().is_empty() {
        email.snippet.clone()
    } else {
        let rendered = markdown_to_plain_text(email.body_md.trim());
        if rendered.trim().is_empty() {
            email.snippet.clone()
        } else {
            rendered
        }
    };

    // Inline images referenced from the Markdown body are sent as CID parts inside a
    // multipart/related block; everything else becomes a regular attachment.
    let mut html_md = email.body_md.trim().to_string();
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
    let inline_cids: Vec<String> = attachments
        .iter()
        .filter(|(att, _)| {
            att.mime.starts_with("image/")
                && (email.body_md.contains(&format!("/api/emails/{}/attachments/{}", email.id, att.id))
                    || email.body_md.contains(&format!("/api/uploads/{}", att.id)))
        })
        .map(|(att, _)| att.id.clone())
        .collect();
    let html_body = markdown_to_html_with_inline_cids(&html_md, &inline_cids);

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

    Ok(message)
}

fn deliver_smtp_message(settings: &AccountSettings, message: &Message) -> Result<(), String> {
    let (transport, used_token) = build_smtp_transport_with_token(settings)?;
    match transport.send(message) {
        Ok(_) => Ok(()),
        // Auth-stage rejection only: nothing was sent, so invalidate
        // the rejected token, force one refresh and retry exactly
        // once. Later-stage failures keep the ambiguous-delivery
        // handling in smtp_send_error_message and never auto-retry.
        Err(e) if settings.is_microsoft_oauth() && smtp_auth_rejected(&e) => {
            if let Some(token) = &used_token {
                crate::oauth::invalidate_access_token(token);
            }
            let retry = build_smtp_transport(settings)?;
            retry
                .send(message)
                .map(|_| ())
                .map_err(|e| smtp_send_error_message(&e))
        }
        Err(e) => Err(smtp_send_error_message(&e)),
    }
}

/// Classify an SMTP send failure for the user.
///
/// The dangerous case is a connection drop *after* the DATA terminator
/// but before the server's 250: the mail may already be queued, and a
/// blind resend duplicates it. lettre does not report the phase, but
/// its error kinds separate the cases that matter:
/// - transient/permanent = the server answered with a 4xx/5xx reply
///   (e.g. RCPT rejected): definitively not delivered, safe to retry.
/// - connection error = never got a session: not delivered.
/// - network/timeout/response-parse error mid-session: ambiguous —
///   the DATA may have been accepted. Say so plainly and tell the
///   user not to resend blindly (the draft is retained, and resending
///   from the same draft reuses the same Message-ID).
fn smtp_send_error_message(err: &lettre::transport::smtp::Error) -> String {
    if err.is_permanent() || err.is_transient() {
        return format!("SMTP 伺服器拒絕寄送（郵件未寄出）：{err}");
    }
    let display = err.to_string();
    let ambiguous = err.is_timeout()
        || err.is_response()
        || display.starts_with("network error");
    if ambiguous {
        format!(
            "SMTP 連線在寄送過程中中斷，郵件可能已寄出，請勿直接重寄；請先向收件人確認，或稍後檢查寄件備份後再決定是否重寄（草稿已保留，重寄將沿用相同 Message-ID）。原始錯誤：{err}"
        )
    } else {
        format!("SMTP 寄送失敗（郵件未寄出）：{err}")
    }
}

fn contact_to_mailbox(c: &Contact) -> Result<Mailbox, String> {
    let address: lettre::Address = c
        .email
        .trim()
        .parse()
        .map_err(|_| format!("收件人電子郵件格式無效：{}，已取消寄送", c.email.trim()))?;
    let name: String = c
        .name
        .trim()
        .chars()
        .map(|ch| if ch.is_control() { ' ' } else { ch })
        .collect();
    let name = if name.trim().is_empty() { None } else { Some(name) };
    Ok(Mailbox::new(name, address))
}

fn outgoing_markdown_options() -> Options {
    let mut options = Options::empty();
    options.insert(Options::ENABLE_TABLES);
    options.insert(Options::ENABLE_STRIKETHROUGH);
    options.insert(Options::ENABLE_TASKLISTS);
    options
}

/// A link/image target a recipient can actually use. Local vault/API
/// paths and script schemes must never leave the machine.
fn outgoing_url_usable(url: &str) -> bool {
    let lower = url.trim().to_ascii_lowercase();
    lower.starts_with("http://")
        || lower.starts_with("https://")
        || lower.starts_with("mailto:")
        || lower.starts_with("tel:")
        || lower.starts_with('#')
}

fn outgoing_image_usable(url: &str, inline_cids: &[String]) -> bool {
    let lower = url.trim().to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") || lower.starts_with("data:image/") {
        return true;
    }
    if let Some(cid) = url.trim().strip_prefix("cid:") {
        return inline_cids.iter().any(|id| id == cid);
    }
    false
}

/// Raw HTML inside outgoing Markdown (often quoted from the original
/// mail) is reduced to a small safe allowlist with no attributes, so
/// forwarding can never carry script/event handlers to the recipient.
fn sanitize_outgoing_raw_html(raw: &str) -> String {
    const ALLOWED: [&str; 6] = ["br", "sub", "sup", "u", "s", "small"];
    let mut out = String::new();
    let mut rest = raw;
    while let Some(start) = rest.find('<') {
        out.push_str(&rest[..start]);
        let Some(end) = rest[start..].find('>') else {
            out.push_str(&rest[start..]);
            return out;
        };
        let tag = &rest[start + 1..start + end];
        let closing = tag.trim_start().starts_with('/');
        let name: String = tag
            .trim_start()
            .trim_start_matches('/')
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric())
            .collect::<String>()
            .to_ascii_lowercase();
        if ALLOWED.contains(&name.as_str()) {
            if name == "br" {
                out.push_str("<br>");
            } else if closing {
                out.push_str(&format!("</{name}>"));
            } else {
                out.push_str(&format!("<{name}>"));
            }
        }
        rest = &rest[start + end + 1..];
    }
    out.push_str(rest);
    out
}

/// Render outgoing Markdown into a clean, mail-client friendly HTML body.
pub fn markdown_to_html(md: &str) -> String {
    markdown_to_html_with_inline_cids(md, &[])
}

fn markdown_to_html_with_inline_cids(md: &str, inline_cids: &[String]) -> String {
    let parser = Parser::new_ext(md, outgoing_markdown_options());
    // Suppress unusable links (keep their text) and turn unusable
    // images (local /api paths, cid parts we are not carrying) into
    // a readable [圖片：alt] placeholder instead of a broken <img>.
    let mut link_suppressed: Vec<bool> = Vec::new();
    let mut image_placeholder: Vec<bool> = Vec::new();
    let events = parser.filter_map(|event| match event {
        Event::Html(raw) => Some(Event::Html(sanitize_outgoing_raw_html(&raw).into())),
        Event::InlineHtml(raw) => Some(Event::InlineHtml(sanitize_outgoing_raw_html(&raw).into())),
        Event::Start(Tag::Link { dest_url, .. }) if !outgoing_url_usable(&dest_url) => {
            link_suppressed.push(true);
            None
        }
        Event::Start(Tag::Link { .. }) => {
            link_suppressed.push(false);
            Some(event)
        }
        Event::End(TagEnd::Link) => {
            if link_suppressed.pop().unwrap_or(false) {
                None
            } else {
                Some(event)
            }
        }
        Event::Start(Tag::Image { dest_url, .. }) if !outgoing_image_usable(&dest_url, inline_cids) => {
            image_placeholder.push(true);
            Some(Event::Text("[圖片：".into()))
        }
        Event::Start(Tag::Image { .. }) => {
            image_placeholder.push(false);
            Some(event)
        }
        Event::End(TagEnd::Image) => {
            if image_placeholder.pop().unwrap_or(false) {
                Some(Event::Text("]".into()))
            } else {
                Some(event)
            }
        }
        other => Some(other),
    });
    let mut body = String::new();
    html::push_html(&mut body, events);
    // Inline styles only: mail clients strip <style> blocks, and a
    // quoted table/blockquote without them renders as a bare grid.
    let body = body
        .replace("<p>", "<p style=\"margin:0 0 12px;\">")
        .replace(
            "<blockquote>",
            "<blockquote style=\"margin:0 0 12px;padding:2px 0 2px 14px;border-left:3px solid #c9d4cc;color:#43534a;\">",
        )
        .replace(
            "<table>",
            "<table style=\"border-collapse:collapse;margin:0 0 12px;\">",
        )
        .replace(
            "<th>",
            "<th style=\"border:1px solid #c9d4cc;padding:6px 10px;background:#eef3ef;text-align:left;\">",
        )
        .replace(
            "<td>",
            "<td style=\"border:1px solid #c9d4cc;padding:6px 10px;\">",
        )
        .replace("<th style=\"text-align: left\">", "<th style=\"border:1px solid #c9d4cc;padding:6px 10px;background:#eef3ef;text-align:left;\">")
        .replace("<th style=\"text-align: center\">", "<th style=\"border:1px solid #c9d4cc;padding:6px 10px;background:#eef3ef;text-align:center;\">")
        .replace("<th style=\"text-align: right\">", "<th style=\"border:1px solid #c9d4cc;padding:6px 10px;background:#eef3ef;text-align:right;\">")
        .replace("<td style=\"text-align: left\">", "<td style=\"border:1px solid #c9d4cc;padding:6px 10px;text-align:left;\">")
        .replace("<td style=\"text-align: center\">", "<td style=\"border:1px solid #c9d4cc;padding:6px 10px;text-align:center;\">")
        .replace("<td style=\"text-align: right\">", "<td style=\"border:1px solid #c9d4cc;padding:6px 10px;text-align:right;\">")
        .replace("<ul>", "<ul style=\"margin:0 0 12px;padding-left:22px;\">")
        .replace("<ol>", "<ol style=\"margin:0 0 12px;padding-left:22px;\">")
        .replace("<li>", "<li style=\"margin:0 0 4px;\">")
        .replace("<img ", "<img style=\"max-width:100%;height:auto;\" ")
        .replace("<a href=", "<a style=\"color:#1e5b48;\" href=")
        .replace(
            "<pre>",
            "<pre style=\"margin:0 0 12px;padding:10px 12px;background:#f2f4f2;border-radius:8px;overflow-x:auto;font-size:13px;\">",
        )
        .replace("<hr />", "<hr style=\"border:none;border-top:1px solid #c9d4cc;margin:16px 0;\">")
        .replace("<h1>", "<h1 style=\"font-size:20px;margin:0 0 12px;\">")
        .replace("<h2>", "<h2 style=\"font-size:17px;margin:0 0 10px;\">")
        .replace("<h3>", "<h3 style=\"font-size:15px;margin:0 0 8px;\">");
    format!(
        "<!doctype html><html><head><meta charset=\"utf-8\"></head><body style=\"font-family:-apple-system,BlinkMacSystemFont,'Segoe UI','Noto Sans TC',sans-serif;font-size:14px;line-height:1.65;color:#1f2a24;\">{body}</body></html>"
    )
}

/// Render outgoing Markdown as readable plain text for the text/plain
/// alternative: emphasis/link/image/table syntax is rendered away,
/// link URLs and list/table structure stay readable, quoted lines
/// keep the conventional "> " email prefix.
pub fn markdown_to_plain_text(md: &str) -> String {
    struct Plain {
        out: String,
        quote_depth: usize,
        line_start: bool,
    }
    impl Plain {
        fn prefix(&mut self) {
            if self.line_start {
                for _ in 0..self.quote_depth {
                    self.out.push_str("> ");
                }
                self.line_start = false;
            }
        }
        fn text(&mut self, value: &str) {
            for (i, part) in value.split('\n').enumerate() {
                if i > 0 {
                    self.newline();
                }
                if !part.is_empty() {
                    self.prefix();
                    self.out.push_str(part);
                }
            }
        }
        fn newline(&mut self) {
            while self.out.ends_with(' ') || self.out.ends_with('\t') {
                self.out.pop();
            }
            self.out.push('\n');
            self.line_start = true;
        }
        fn blank_line(&mut self) {
            if self.out.is_empty() {
                return;
            }
            if !self.out.ends_with('\n') {
                self.newline();
            }
            if !self.out.ends_with("\n\n") {
                // Quoted blank line keeps its "> " marker.
                if self.quote_depth > 0 {
                    self.prefix();
                    while self.out.ends_with(' ') {
                        self.out.pop();
                    }
                }
                self.out.push('\n');
                self.line_start = true;
            }
        }
    }

    let mut plain = Plain { out: String::new(), quote_depth: 0, line_start: true };
    let mut list_stack: Vec<Option<u64>> = Vec::new();
    let mut link_stack: Vec<(String, usize)> = Vec::new();
    let mut image_depth = 0usize;
    let mut cell_index = 0usize;
    let mut in_table_cell = false;

    for event in Parser::new_ext(md, outgoing_markdown_options()) {
        match event {
            Event::Start(tag) => match tag {
                Tag::Paragraph => {}
                Tag::Heading { .. } => plain.blank_line(),
                Tag::BlockQuote(_) => {
                    plain.blank_line();
                    plain.quote_depth += 1;
                }
                Tag::CodeBlock(_) => plain.blank_line(),
                Tag::List(start) => {
                    if list_stack.is_empty() {
                        plain.blank_line();
                    }
                    list_stack.push(start);
                }
                Tag::Item => {
                    if !plain.out.is_empty() && !plain.out.ends_with('\n') {
                        plain.newline();
                    }
                    let indent = "  ".repeat(list_stack.len().saturating_sub(1));
                    let marker = match list_stack.last_mut() {
                        Some(Some(next)) => {
                            let marker = format!("{next}. ");
                            *next += 1;
                            marker
                        }
                        _ => "- ".to_string(),
                    };
                    plain.text(&format!("{indent}{marker}"));
                }
                Tag::Table(_) => plain.blank_line(),
                Tag::TableHead | Tag::TableRow => {
                    cell_index = 0;
                    if !plain.out.is_empty() && !plain.out.ends_with('\n') {
                        plain.newline();
                    }
                }
                Tag::TableCell => {
                    if cell_index > 0 {
                        plain.out.push('\t');
                        plain.line_start = false;
                    }
                    cell_index += 1;
                    in_table_cell = true;
                }
                Tag::Link { dest_url, .. } => {
                    link_stack.push((dest_url.to_string(), plain.out.len()));
                }
                Tag::Image { .. } => {
                    image_depth += 1;
                    plain.text("[圖片：");
                }
                _ => {}
            },
            Event::End(end) => match end {
                TagEnd::Paragraph => {
                    if list_stack.is_empty() && !in_table_cell {
                        plain.blank_line();
                    } else if !plain.out.ends_with('\n') {
                        plain.newline();
                    }
                }
                TagEnd::Heading(_) => plain.blank_line(),
                TagEnd::BlockQuote(_) => {
                    plain.quote_depth = plain.quote_depth.saturating_sub(1);
                    plain.blank_line();
                }
                TagEnd::CodeBlock => plain.blank_line(),
                TagEnd::List(_) => {
                    list_stack.pop();
                    if list_stack.is_empty() {
                        plain.blank_line();
                    }
                }
                TagEnd::Item => {
                    if !plain.out.ends_with('\n') {
                        plain.newline();
                    }
                }
                TagEnd::Table => plain.blank_line(),
                TagEnd::TableHead | TagEnd::TableRow => {
                    if !plain.out.ends_with('\n') {
                        plain.newline();
                    }
                }
                TagEnd::TableCell => in_table_cell = false,
                TagEnd::Link => {
                    if let Some((dest, start)) = link_stack.pop() {
                        let label = plain.out[start..].trim().to_string();
                        if outgoing_url_usable(&dest)
                            && !dest.starts_with('#')
                            && label != dest
                            && !label.is_empty()
                        {
                            plain.text(&format!(" ({dest})"));
                        }
                    }
                }
                TagEnd::Image => {
                    image_depth = image_depth.saturating_sub(1);
                    // "[圖片：]" with no alt reads better as "[圖片]".
                    if plain.out.ends_with("[圖片：") {
                        plain.out.truncate(plain.out.len() - "：".len());
                    }
                    plain.text("]");
                }
                _ => {}
            },
            Event::Text(value) | Event::Code(value) => plain.text(&value),
            Event::InlineMath(value) | Event::DisplayMath(value) => plain.text(&value),
            Event::Html(raw) | Event::InlineHtml(raw) => {
                // Keep visible text, drop the tags themselves.
                let mut text = String::new();
                let mut rest = raw.as_ref();
                while let Some(start) = rest.find('<') {
                    text.push_str(&rest[..start]);
                    let Some(end) = rest[start..].find('>') else { break };
                    let tag = rest[start + 1..start + end].trim().to_ascii_lowercase();
                    if tag.starts_with("br") || tag.starts_with("/p") || tag.starts_with("/div") {
                        text.push('\n');
                    }
                    rest = &rest[start + end + 1..];
                }
                if !rest.contains('<') {
                    text.push_str(rest);
                }
                let text = text
                    .replace("&amp;", "&")
                    .replace("&lt;", "<")
                    .replace("&gt;", ">")
                    .replace("&quot;", "\"")
                    .replace("&#39;", "'");
                if !text.trim().is_empty() || text.contains('\n') {
                    plain.text(&text);
                }
            }
            Event::SoftBreak | Event::HardBreak => plain.newline(),
            Event::Rule => {
                plain.blank_line();
                plain.text("────────");
                plain.blank_line();
            }
            Event::TaskListMarker(checked) => {
                plain.text(if checked { "[x] " } else { "[ ] " });
            }
            Event::FootnoteReference(name) => plain.text(&format!("[{name}]")),
        }
    }
    let _ = image_depth;
    // Collapse 3+ blank lines (quoted or not) and trim the tail.
    let mut lines: Vec<&str> = plain.out.lines().collect();
    while lines.last().is_some_and(|line| line.trim().trim_matches('>').trim().is_empty()) {
        lines.pop();
    }
    let mut result = String::new();
    let mut blank_run = 0usize;
    for line in lines {
        let blank = line.trim().trim_matches('>').trim().is_empty();
        blank_run = if blank { blank_run + 1 } else { 0 };
        if blank_run > 1 {
            continue;
        }
        result.push_str(line.trim_end());
        result.push('\n');
    }
    result.trim_end().to_string()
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
    fn html_stub_keeps_plain_alternative_and_longest_html_wins() {
        let raw = b"From: a@example.com\r\nSubject: alt\r\nMIME-Version: 1.0\r\nContent-Type: multipart/alternative; boundary=\"b\"\r\n\r\n--b\r\nContent-Type: text/plain; charset=utf-8\r\n\r\nPlain full body text here with important details that must not be lost in conversion.\r\n--b\r\nContent-Type: text/html; charset=utf-8\r\n\r\n<html><body><img src=\"https://e.example/banner.png\" alt=\"banner\"></body></html>\r\n--b--\r\n";
        let msg = parse_fetched_message(raw, "INBOX", "inbox", false, false, vec![], None, None, None).unwrap();
        assert!(msg.body_md.contains("banner.png"), "{}", msg.body_md);
        assert!(msg.body_md.contains("Plain full body"), "{}", msg.body_md);

        let raw = b"From: a@example.com\r\nSubject: two\r\nMIME-Version: 1.0\r\nContent-Type: multipart/alternative; boundary=\"b\"\r\n\r\n--b\r\nContent-Type: text/html; charset=utf-8\r\n\r\n<p>SHORT</p>\r\n--b\r\nContent-Type: text/html; charset=utf-8\r\n\r\n<p>LONGER SECOND HTML BODY WITH MORE TEXT HERE</p>\r\n--b--\r\n";
        let msg = parse_fetched_message(raw, "INBOX", "inbox", false, false, vec![], None, None, None).unwrap();
        assert!(msg.body_md.contains("LONGER SECOND"), "{}", msg.body_md);
    }

    #[test]
    fn meta_charset_rescues_no_charset_big5_html() {
        // Content-Type without charset, <meta charset=big5> in body.
        let raw = b"From: a@example.com\r\nSubject: meta\r\nMIME-Version: 1.0\r\nContent-Type: text/html\r\nContent-Transfer-Encoding: quoted-printable\r\n\r\n<html><head><meta charset=big5></head><body><p>=A4=A4=A4=E5=B4=FA=B8=D5=A4=BA=AEe</p></body></html>\r\n";
        let msg = parse_fetched_message(raw, "INBOX", "inbox", false, false, vec![], None, None, None).unwrap();
        assert!(msg.body_md.contains("中文測試內容"), "{}", msg.body_md);
        assert!(msg.body_html.as_deref().unwrap_or("").contains("中文測試內容"));
        // Header charsets keep working (Big5 / GBK / ISO-2022-JP / UTF-7).
        for (charset, body, want) in [
            ("big5", "PHA+pKSk5bT6uNWkuq5lPC9wPg==", "中文測試內容"),
            ("gbk", "PHA+1tDOxLLiytTE2sjdPC9wPg==", "中文测试内容"),
            ("iso-2022-jp", "PHA+GyRCRnxLXDhsJUYlOSVIGyhCPC9wPg==", "日本語テスト"),
        ] {
            let raw = format!("From: a@example.com\r\nSubject: cs\r\nMIME-Version: 1.0\r\nContent-Type: text/html; charset={charset}\r\nContent-Transfer-Encoding: base64\r\n\r\n{body}\r\n");
            let msg = parse_fetched_message(raw.as_bytes(), "INBOX", "inbox", false, false, vec![], None, None, None).unwrap();
            assert!(msg.body_md.contains(want), "{charset}: {}", msg.body_md);
        }
        let raw = b"From: a@example.com\r\nSubject: utf7\r\nMIME-Version: 1.0\r\nContent-Type: text/html; charset=utf-7\r\n\r\n<p>+Ti1lh24simY-</p>\r\n";
        let msg = parse_fetched_message(raw, "INBOX", "inbox", false, false, vec![], None, None, None).unwrap();
        assert!(msg.body_md.contains("中文測試"), "{}", msg.body_md);
    }

#[test]
    fn parses_headers_body_and_attachments() {
        let msg = parse_fetched_message(SAMPLE, "INBOX", "inbox", false, true, vec![], None, Some(42), Some(7)).unwrap();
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
        let msg = parse_fetched_message(raw, "INBOX", "inbox", true, false, vec![], None, None, None).unwrap();
        assert_eq!(msg.message_id, None);
        assert!(msg.dedupe_key.starts_with("raw-"));
        assert_eq!(msg.body_md, "Just text body");
        assert!(msg.read);
        assert_eq!(msg.from.email, "bob@example.com");
        // Same content gives the same dedupe key.
        let again = parse_fetched_message(raw, "INBOX", "inbox", true, false, vec![], None, None, None).unwrap();
        assert_eq!(again.dedupe_key, msg.dedupe_key);
    }

    #[test]
    fn markdown_to_html_renders_markup() {
        let out = markdown_to_html("# 標題\n\n**粗體** 與 [連結](https://example.com)\n\n- 項目一\n- 項目二");
        assert!(out.contains(">標題</h1>"));
        assert!(out.contains("<strong>粗體</strong>"));
        assert!(out.contains("href=\"https://example.com\""));
        assert!(out.contains(">項目一</li>"));
    }
    #[test]
    fn markdown_to_html_styles_tables_quotes_and_drops_local_or_unsafe_refs() {
        let out = markdown_to_html(
            "回覆內容 **粗體**\n\n| 項目 | 金額 |\n| --- | ---: |\n| 午餐 | 120 |\n\n> 原文引用\n\n![截圖](/api/emails/m1/attachments/a1)\n\n[本機連結](/api/emails/m1) 與 [危險](javascript:alert(1)) 與 [正常](https://example.com)\n\n<script>alert(1)</script>尾巴",
        );
        assert!(out.contains("<table style="), "{out}");
        assert!(out.contains("<th style=") && out.contains("text-align:right"), "{out}");
        assert!(out.contains("<blockquote style="), "{out}");
        assert!(out.contains("[圖片：截圖]"), "{out}");
        assert!(!out.contains("/api/"), "{out}");
        assert!(!out.contains("javascript:"), "{out}");
        assert!(!out.contains("<script"), "{out}");
        assert!(out.contains("href=\"https://example.com\""), "{out}");
        assert!(out.contains("本機連結") && out.contains("危險"), "{out}");
    }

    #[test]
    fn markdown_to_plain_text_is_readable_without_markdown_syntax() {
        let plain = markdown_to_plain_text(
            "# 標題\n\n你好 **粗體**，請看 [文件](https://example.com/doc)。\n\n- 項目一\n- [x] 已完成\n\n| 項目 | 金額 |\n| --- | ---: |\n| 午餐 | 120 |\n\n---\n\n在 2026-12-30，寄件人寫道：\n\n> 原文 **引用**\n> 第二行\n\n![截圖](/api/emails/m1/attachments/a1)",
        );
        assert!(plain.contains("標題"), "{plain}");
        assert!(plain.contains("你好 粗體，請看 文件 (https://example.com/doc)。"), "{plain}");
        assert!(plain.contains("- 項目一"), "{plain}");
        assert!(plain.contains("[x] 已完成"), "{plain}");
        assert!(plain.contains("項目\t金額"), "{plain}");
        assert!(plain.contains("午餐\t120"), "{plain}");
        assert!(plain.contains("> 原文 引用"), "{plain}");
        assert!(plain.contains("[圖片：截圖]"), "{plain}");
        for syntax in ["**", "](", "| ---", "# 標題", "/api/"] {
            assert!(!plain.contains(syntax), "plain still exposes {syntax}: {plain}");
        }
    }

    #[test]
    fn outgoing_message_is_multipart_alternative_html_and_plain() {
        let email = Email {
            id: "m-out".into(), thread_id: "t-out".into(), folder: "sent".into(),
            from: Contact::new("Ken", "ken@example.com"), from_all: vec![], reply_to: vec![],
            to: vec![Contact::new("對方", "peer@example.com")], cc: vec![], bcc: vec![],
            subject: "Re: 測試".into(), snippet: String::new(), date: Utc::now(),
            date_suspect: false, read: true, starred: false, important: false,
            labels: vec![],
            attachments: vec![Attachment {
                id: "img1".into(), name: "圖.png".into(), mime: "image/png".into(), size: 4,
                kind: "image".into(), office: false, content_id: None,
            }],
            category: "primary".into(), cover: None,
            message_id: Some("out@example.com".into()),
            imap_uid: None, uid_validity: None, imap_folder: None, imap_locations: vec![],
            account_key: None, remote_deleted: false, raw_sha256: None, raw_size: None,
            calendar: None, auth: None,
            body_md: "回覆 **粗體** 與 [連結](https://example.com)\n\n| 項目 | 金額 |\n| --- | --- |\n| 午餐 | 120 |\n\n![圖](/api/uploads/img1)\n\n> 原文引用".into(),
            has_html: false, body_loaded: true,
        };
        let attachments = vec![(email.attachments[0].clone(), vec![0x89, b'P', b'N', b'G'])];
        let message = build_smtp_message(&email, Some("orig@example.com"), &attachments, None)
            .expect("build outgoing message");
        let eml = String::from_utf8_lossy(&message.formatted()).to_string();
        for header in [
            "multipart/related",
            "multipart/alternative",
            "text/plain",
            "text/html",
            "image/png",
            "cid:img1",
            "In-Reply-To: <orig@example.com>",
        ] {
            assert!(eml.contains(header), "EML missing {header}:\n{eml}");
        }
        // Decode through our own parser: the HTML part must carry real
        // markup (table/strong/cid image), not Markdown source.
        let parsed = parse_fetched_message(
            &message.formatted(), "Sent", "sent", true, false, vec![], None, None, None,
        )
        .expect("parse outgoing EML");
        let html = parsed.body_html.expect("HTML part present");
        assert!(html.contains("<strong>粗體</strong>"), "{html}");
        assert!(html.contains("<table"), "{html}");
        assert!(html.contains("cid:img1"), "{html}");
        assert!(!html.contains("**"), "{html}");
    }



    #[test]
    fn eml_filename_sanitizes_subject() {
        assert_eq!(eml_filename("2027 投資報告初稿 — 請確認"), "2027 投資報告初稿 — 請確認.eml");
        assert_eq!(eml_filename("a/b\\c:d*e?f\"g<h>i|j"), "a b c d e f g h i j.eml");
        assert_eq!(eml_filename("   "), "原始郵件.eml");
        assert_eq!(eml_filename("..."), "原始郵件.eml");
        // Byte cap, not char cap: 65 CJK chars (195 bytes) + ".eml".
        let long = "標".repeat(120);
        let filename = eml_filename(&long);
        assert!(filename.len() <= 200, "{}", filename.len());
        assert_eq!(filename.len(), 199);
        let long_ascii = "a".repeat(300);
        assert_eq!(eml_filename(&long_ascii).len(), 200);
    }

    #[test]
    fn message_id_search_query_escapes() {
        assert_eq!(
            message_id_search_query("<msg-123@example.com>").as_deref(),
            Some("HEADER Message-ID \"<msg-123@example.com>\"")
        );
        assert_eq!(
            message_id_search_query("we\"ird\\id@example.com").as_deref(),
            Some("HEADER Message-ID \"<we\\\"ird\\\\id@example.com>\"")
        );
        // Control characters / whitespace: no SEARCH query at all
        // (callers fall back to header scanning).
        assert_eq!(message_id_search_query("a@b\r\nUID STORE 1 +FLAGS (\\Deleted)"), None);
        assert_eq!(message_id_search_query("a b@example.com"), None);
        assert_eq!(message_id_search_query("a\tb@example.com"), None);
        assert_eq!(message_id_search_query(""), None);
        assert_eq!(message_id_search_query("<>"), None);
    }

    #[test]
    fn store_flag_validation() {
        for ok in ["\\Seen", "\\Flagged", "\\Deleted", "$wma1-abc123-ff0000", "$label1", "keyword-1_2.3"] {
            assert!(valid_store_flag(ok), "{ok}");
        }
        for bad in [
            "",
            "\\",
            "\\*",
            "\\Seen)",
            "a b",
            "a)b",
            "a(b",
            "a\"b",
            "a\\b",
            "a]b",
            "a{b",
            "a%b",
            "a*b",
            "a\r\nb",
            "標籤",
            "\\Seen\\Flagged",
        ] {
            assert!(!valid_store_flag(bad), "{bad:?}");
        }
    }

    #[test]
    fn mailbox_quoting_escapes_and_rejects_control() {
        assert_eq!(quote_mailbox("Sent Items").unwrap(), "\"Sent Items\"");
        assert_eq!(quote_mailbox("INBOX").unwrap(), "\"INBOX\"");
        assert_eq!(quote_mailbox("a\"b\\c").unwrap(), "\"a\\\"b\\\\c\"");
        assert!(quote_mailbox("a\r\nUID EXPUNGE 1").is_err());
        assert!(quote_mailbox("").is_err());
    }

    #[test]
    fn uid_validity_check_requires_match() {
        assert!(check_uid_validity(Some(7), Some(7), "INBOX").is_ok());
        assert!(check_uid_validity(Some(7), Some(8), "INBOX").is_err());
        assert!(check_uid_validity(None, Some(7), "INBOX").is_err());
        assert!(check_uid_validity(Some(7), None, "INBOX").is_err());
        assert!(check_uid_validity(None, None, "INBOX").is_err());
    }

    #[test]
    fn keyword_support_only_may_create_counts() {
        assert_eq!(keyword_support_from_permanent_flags(true, false), Some(true));
        // Custom keywords present but no \*: not proof of creation support.
        assert_eq!(keyword_support_from_permanent_flags(false, false), Some(false));
        assert_eq!(keyword_support_from_permanent_flags(false, true), None);
        // Aggregation: one unsupported folder does not degrade all.
        assert_eq!(aggregate_keyword_support(&[Some(true), Some(false)]), Some(true));
        assert_eq!(aggregate_keyword_support(&[Some(false), Some(false)]), Some(false));
        assert_eq!(aggregate_keyword_support(&[None, Some(false)]), Some(false));
        assert_eq!(aggregate_keyword_support(&[None, None]), None);
        assert_eq!(aggregate_keyword_support(&[]), None);
    }

    #[test]
    fn incremental_range_handles_max_uid() {
        assert_eq!(incremental_fetch_range(41).as_deref(), Some("42:*"));
        assert_eq!(incremental_fetch_range(u32::MAX), None);
        assert_eq!(
            incremental_fetch_range(u32::MAX - 1).as_deref(),
            Some("4294967295:*")
        );
    }

    #[test]
    fn last_uid_advances_past_parse_failure_but_not_transient_failure() {
        // All succeed: advance to the highest.
        assert_eq!(advance_last_uid(10, &[11, 12, 15], &[], &[], false), 15);
        // Poison message at 12: cursor advances past it (the failure is
        // recorded in the sync report by the caller), so the folder is
        // not wedged re-fetching it forever.
        assert_eq!(advance_last_uid(10, &[11, 13, 15], &[12], &[], false), 15);
        // Poison message is the only / highest new UID: still advance.
        assert_eq!(advance_last_uid(10, &[13], &[11], &[], false), 13);
        assert_eq!(advance_last_uid(10, &[11], &[12], &[], false), 12);
        assert_eq!(advance_last_uid(0, &[], &[91], &[], false), 91);
        // Transient failure (no body) at 12: successes above it do not
        // count; the next sync retries from below it.
        assert_eq!(advance_last_uid(10, &[11, 13, 15], &[], &[12], false), 11);
        assert_eq!(advance_last_uid(10, &[13], &[], &[11], false), 10);
        // Parse failure below a transient failure still counts.
        assert_eq!(advance_last_uid(10, &[11], &[12], &[13], false), 12);
        // Unknown-UID failure blocks advancement entirely.
        assert_eq!(advance_last_uid(10, &[11, 12], &[13], &[], true), 10);
        // Nothing fetched: unchanged.
        assert_eq!(advance_last_uid(10, &[], &[], &[], false), 10);
    }

    #[test]
    fn reconcile_decision_matrix() {
        // No present snapshot (SEARCH failed): never reconcile.
        assert!(!reconcile_allowed(false, false, false));
        assert!(!reconcile_allowed(false, false, true));
        assert!(!reconcile_allowed(false, true, true));
        // Normal sync: reconcile.
        assert!(reconcile_allowed(true, false, false));
        // Validity change deferred until full coverage.
        assert!(!reconcile_allowed(true, true, false));
        assert!(reconcile_allowed(true, true, true));
    }

    #[test]
    fn zero_byte_attachment_is_kept() {
        let raw = b"From: a@example.com\r\nTo: b@example.com\r\nSubject: empty att\r\nMessage-ID: <empty-att@example.com>\r\nMIME-Version: 1.0\r\nContent-Type: multipart/mixed; boundary=\"b1\"\r\n\r\n--b1\r\nContent-Type: text/plain\r\n\r\nbody\r\n--b1\r\nContent-Type: text/plain; name=\"empty.txt\"\r\nContent-Disposition: attachment; filename=\"empty.txt\"\r\nContent-Transfer-Encoding: base64\r\n\r\n--b1--\r\n";
        let msg = parse_fetched_message(raw, "INBOX", "inbox", false, false, vec![], None, Some(1), Some(1)).unwrap();
        assert_eq!(msg.attachments.len(), 1, "{:?}", msg.attachments.iter().map(|a| &a.name).collect::<Vec<_>>());
        assert_eq!(msg.attachments[0].name, "empty.txt");
        assert!(msg.attachments[0].bytes.is_empty());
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
    fn auth_results_first_segment_method_is_not_swallowed() {
        // No authserv-id: the first segment itself is spf=pass.
        let raw = b"From: a@example.com\r\nAuthentication-Results: spf=pass smtp.mailfrom=example.com; dkim=pass header.d=example.com; dmarc=pass header.from=example.com\r\nSubject: x\r\n\r\nbody\r\n";
        let auth = parse_auth_results(raw).unwrap();
        assert_eq!(auth.spf.as_ref().unwrap().result, "pass");
        assert_eq!(auth.spf.as_ref().unwrap().domain.as_deref(), Some("example.com"));
        assert_eq!(auth.dkim.as_ref().unwrap().result, "pass");
        assert_eq!(auth.dmarc.as_ref().unwrap().result, "pass");

        // First segment dkim also survives; normal authserv-id still skipped.
        let raw = b"From: a@example.com\r\nAuthentication-Results: dkim=fail header.d=example.com; spf=neutral\r\nSubject: x\r\n\r\nbody\r\n";
        let auth = parse_auth_results(raw).unwrap();
        assert_eq!(auth.dkim.as_ref().unwrap().result, "fail");
        assert_eq!(auth.spf.as_ref().unwrap().result, "neutral");

        // Stored-raw backfill fills only the missing method.
        let mut stored = AuthResults {
            source: "server".to_string(),
            dkim: Some(AuthMethodResult {
                result: "fail".to_string(),
                domain: Some("keep.example".to_string()),
            }),
            spf: None,
            dmarc: None,
            raw: "spf=pass smtp.mailfrom=example.com; dkim=pass header.d=example.com".to_string(),
            dkim_signed: false,
            dkim_domain: None,
        };
        assert!(backfill_auth_from_raw(&mut stored));
        assert_eq!(stored.spf.as_ref().unwrap().result, "pass");
        assert_eq!(stored.dkim.as_ref().unwrap().result, "fail");
        assert!(!backfill_auth_from_raw(&mut stored));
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
        let msg = parse_fetched_message(raw.as_bytes(), "INBOX", "inbox", false, false, vec![], None, Some(5), Some(9)).unwrap();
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
    #[test]
    fn decodes_modified_utf7_folder_names() {
        // &XAhoSA- = 專案 (UTF-16BE base64, ',' for '/'), &- = literal &
        assert_eq!(decode_modified_utf7("INBOX"), "INBOX");
        assert_eq!(decode_modified_utf7("&XAhoSA-"), "專案");
        assert_eq!(decode_modified_utf7("A &- B"), "A & B");
        assert_eq!(decode_modified_utf7("專案/曜星"), "專案/曜星");
    }

    #[test]
    fn encodes_modified_utf7_folder_names() {
        assert_eq!(encode_modified_utf7("INBOX"), "INBOX");
        assert_eq!(encode_modified_utf7("專案"), "&XAhoSA-");
        assert_eq!(encode_modified_utf7("A & B"), "A &- B");
        for name in ["專案/曜星/2027", "客戶/鼎峰/報價", "Archive/2024 封存", "emoji 📁 資料夾"] {
            assert_eq!(decode_modified_utf7(&encode_modified_utf7(name)), name);
        }
    }

    #[test]
    fn folder_path_prefix_rewrite_and_validation() {
        assert!(path_is_in_subtree("專案/曜星/2027", "專案/曜星", "/"));
        assert!(!path_is_in_subtree("專案2/曜星", "專案", "/"));
        assert_eq!(
            rewrite_path_prefix("專案/曜星/2027", "專案/曜星", "客戶/曜星", "/").as_deref(),
            Some("客戶/曜星/2027")
        );
        assert_eq!(rewrite_path_prefix("客戶/報價", "專案", "新專案", "/"), None);
        assert!(validate_folder_segment("  ", "/").is_err());
        assert!(validate_folder_segment("a/b", "/").is_err());
        assert_eq!(validate_folder_segment(" 2024.01 ", "/").unwrap(), "2024.01");
        assert!(validate_folder_segment("INBOX", "/").is_err());
        assert!(validate_folder_segment("壞\"名字", "/").is_err());
        assert!(validate_folder_segment("壞\\名字", "/").is_err());
    }

    #[test]
    fn plan_move_dual_location_deletes_source_only() {
        // Gmail-style dual locations: bulk trash/archive/junk (and the
        // archive->All Mail fallback) must not MOVE a second copy into
        // a target that already holds one.
        let loc = |folder: &str, uid: u32| ImapLocation {
            folder: folder.into(),
            uid: Some(uid),
            uid_validity: Some(7),
        };
        let email_with = |locations: Vec<ImapLocation>| Email {
            id: "m-x".into(), thread_id: "t-x".into(), folder: "inbox".into(),
            from: Contact::new("A", "a@example.com"), from_all: vec![], reply_to: vec![], to: vec![], cc: vec![], bcc: vec![],
            subject: "x".into(), snippet: String::new(), date: Utc::now(),
            date_suspect: false, read: true, starred: false, important: false,
            labels: vec![], attachments: vec![], category: "primary".into(),
            cover: None, message_id: Some("x@example.com".into()),
            imap_uid: Some(10), uid_validity: Some(7),
            imap_folder: Some("INBOX".into()), imap_locations: locations,
            account_key: None, remote_deleted: false, raw_sha256: None,
            raw_size: None, calendar: None, auth: None, body_md: "hi".into(), has_html: false,
            body_loaded: true,
        };
        for target in ["[Gmail]/Trash", "Archive", "Junk Mail", "[Gmail]/All Mail"] {
            let email = email_with(vec![loc("INBOX", 10), loc(target, 3), loc("專案", 5)]);
            match plan_move(&email, &loc("INBOX", 10), target) {
                MovePlan::DeleteSourceOnly(existing) => {
                    assert_eq!(existing.folder, target);
                    assert_eq!(existing.uid, Some(3));
                }
                other => panic!("{target}: expected DeleteSourceOnly, got {other:?}"),
            }
        }
        // No target copy yet: real move. Source already target: no-op.
        let email = email_with(vec![loc("INBOX", 10), loc("專案", 5)]);
        assert_eq!(plan_move(&email, &loc("INBOX", 10), "Archive"), MovePlan::Move);
        assert!(matches!(
            plan_move(&email, &loc("INBOX", 10), "inbox"),
            MovePlan::AlreadyThere(_)
        ));
    }

    #[test]
    fn choose_source_location_follows_acted_from_view() {
        // Self-sent mail: primary "sent", locations Sent + INBOX.
        // Deleting from the inbox must pick the INBOX copy (the old
        // primary-only choice moved Sent -> Deleted and left the
        // INBOX copy visible); deleting from Sent picks Sent.
        let loc = |folder: &str, uid: u32| ImapLocation {
            folder: folder.into(),
            uid: Some(uid),
            uid_validity: Some(7),
        };
        let email = Email {
            id: "m-self".into(), thread_id: "t-self".into(), folder: "sent".into(),
            from: Contact::new("Me", "me@example.com"), from_all: vec![], reply_to: vec![],
            to: vec![Contact::new("Me", "me@example.com")], cc: vec![], bcc: vec![],
            subject: "self".into(), snippet: String::new(), date: Utc::now(),
            date_suspect: false, read: true, starred: false, important: false,
            labels: vec![], attachments: vec![], category: "primary".into(),
            cover: None, message_id: Some("self@example.com".into()),
            imap_uid: Some(20), uid_validity: Some(7),
            imap_folder: Some("Sent".into()),
            imap_locations: vec![loc("Sent", 20), loc("INBOX", 30)],
            account_key: None, remote_deleted: false, raw_sha256: None,
            raw_size: None, calendar: None, auth: None, body_md: "hi".into(),
            has_html: false, body_loaded: true,
        };
        // No defs cached: conventional-name guessing still resolves.
        let from_inbox = choose_source_location(&email, &[], Some("inbox")).unwrap();
        assert_eq!((from_inbox.folder.as_str(), from_inbox.uid), ("INBOX", Some(30)));
        let from_sent = choose_source_location(&email, &[], Some("sent")).unwrap();
        assert_eq!((from_sent.folder.as_str(), from_sent.uid), ("Sent", Some(20)));
        // No source view / view the mail does not live in: primary.
        for source in [None, Some("archive"), Some("starred")] {
            let chosen = choose_source_location(&email, &[], source).unwrap();
            assert_eq!(chosen.folder, "Sent", "source {source:?} falls back to primary");
        }
        // Outlook-style names via discovered defs (Deleted = trash).
        let def = |name: &str, local_id: &str| ServerFolderDef {
            name: name.into(),
            display_name: name.into(),
            delimiter: Some("/".into()),
            special_use: None,
            special_use_from_attributes: false,
            local_id: local_id.into(),
            selectable: true,
        };
        let defs = vec![def("INBOX", "inbox"), def("Sent", "sent"), def("Deleted", "trash")];
        let mut deleted = email.clone();
        deleted.folder = "sent".into();
        deleted.imap_locations = vec![loc("Sent", 20), loc("Deleted", 40)];
        let from_trash = choose_source_location(&deleted, &defs, Some("trash")).unwrap();
        assert_eq!((from_trash.folder.as_str(), from_trash.uid), ("Deleted", Some(40)));
    }

    #[test]
    fn special_use_attribute_beats_name_guess() {
        let info = |name: &str, role: &str, from_attr: bool| ImapFolderInfo {
            name: name.into(),
            display_name: name.into(),
            delimiter: Some("/".into()),
            special_use: Some(role.into()),
            special_use_from_attributes: from_attr,
            local_id: local_folder_id(name, Some(role)),
            selectable: true,
            messages: None,
            unseen: None,
            selected: false,
        };
        // Guessed [Gmail]/Trash listed first must not win over the real
        // \Trash attribute on Deleted Items.
        let mut folders = vec![
            info("[Gmail]/Trash", "trash", false),
            info("Deleted Items", "trash", true),
            info("Junk", "junk", false),
            info("Junk Mail", "junk", false),
        ];
        resolve_special_use_conflicts(&mut folders);
        assert_eq!(folders[0].special_use, None, "guessed loser demoted");
        assert_eq!(folders[0].local_id, "imap:[Gmail]/Trash");
        assert_eq!(folders[1].special_use.as_deref(), Some("trash"));
        assert_eq!(folders[1].local_id, "trash");
        // Both guessed: exact conventional name wins.
        assert_eq!(folders[2].special_use.as_deref(), Some("junk"));
        assert_eq!(folders[3].special_use, None);
    }

    #[test]
    fn guesses_special_use_from_conventional_names() {
        assert_eq!(guess_special_use("Sent Items", Some("/")), Some("sent"));
        assert_eq!(guess_special_use("[Gmail]/Sent Mail", Some("/")), Some("sent"));
        assert_eq!(guess_special_use("Deleted Items", Some("/")), Some("trash"));
        assert_eq!(guess_special_use("Junk Mail", Some("/")), Some("junk"));
        assert_eq!(guess_special_use("Junk Email", Some("/")), Some("junk"));
        assert_eq!(guess_special_use("已刪除的郵件", Some("/")), Some("trash"));
        assert_eq!(guess_special_use("刪除的郵件", Some("/")), Some("trash"));
        assert_eq!(guess_special_use("專案/曜星", Some("/")), None);
        assert_eq!(guess_special_use("INBOX.Archive", Some(".")), Some("archive"));
    }

    #[test]
    fn sync_state_v1_migrates_to_per_folder() {
        let v1 = br#"{"account":"ming@example.com","folder":"INBOX","uidValidity":42,"lastUid":11,"updatedAt":"2026-12-24T00:00:00Z"}"#;
        let state = parse_sync_state(v1).unwrap();
        assert_eq!(state.account, "ming@example.com");
        assert_eq!(incremental_from(&state, "INBOX", Some(42)), Some(11));
        assert_eq!(incremental_from(&state, "inbox", Some(42)), Some(11));
        assert_eq!(incremental_from(&state, "INBOX", Some(43)), None);
        assert_eq!(incremental_from(&state, "Sent Items", Some(42)), None);
        let v2 = serde_json::to_vec(&state).unwrap();
        let round = parse_sync_state(&v2).unwrap();
        assert_eq!(incremental_from(&round, "INBOX", Some(42)), Some(11));
    }

    #[test]
    fn backfill_plan_after_sync_limit_raise() {
        let present: Vec<u32> = (1..=500).collect();
        // Covered window was latest 100 (oldest 401); limit raised to 300.
        let batch = plan_backfill(&present, 300, 401);
        assert_eq!(batch.len(), 200);
        assert_eq!(batch.first(), Some(&201));
        assert_eq!(batch.last(), Some(&400));
        // Raise beyond batch cap: newest 200 of the gap first.
        let batch = plan_backfill(&present, 500, 401);
        assert_eq!(batch.len(), BACKFILL_BATCH);
        assert_eq!(batch.first(), Some(&201));
        // Limit lowered or unchanged: no backfill, nothing deleted.
        assert!(plan_backfill(&present, 50, 401).is_empty());
        assert!(plan_backfill(&present, 100, 401).is_empty());
        // Whole folder already covered.
        assert!(plan_backfill(&present, 1000, 1).is_empty());
        // Sparse UIDs: boundary is by count, not UID arithmetic.
        let sparse = vec![10, 20, 30, 40, 50];
        assert_eq!(plan_backfill(&sparse, 4, 40), vec![20, 30]);
    }

    #[test]
    fn probe_backfill_blocking_failure_must_not_freeze_new_mail_cursor() {
        // Backfill UID 202 (below base 500) returns no body; new UID 600
        // succeeded. The new-mail cursor must still advance to 600; the
        // backfill retry is governed by oldest_uid, not last_uid.
        assert_eq!(advance_last_uid(500, &[600, 204], &[], &[202], false), 600);
        // A blocking failure above base still caps advancement.
        assert_eq!(advance_last_uid(500, &[600, 602], &[], &[601], false), 600);
        // NetEase ID command shape.
        let cmd = imap_id_command("user@163.com");
        assert!(cmd.starts_with("ID (\"name\" \"WebMailA\""), "{cmd}");
        assert!(cmd.contains("\"support-email\" \"user@163.com\""), "{cmd}");
        assert!(!imap_id_command("bad\"\r\nID x").contains("support-email"));
    }

    #[test]
    fn backfill_oldest_advances_only_over_contiguous_coverage() {
        let batch = vec![201, 202, 203, 204];
        let covered: std::collections::HashSet<u32> = [204, 203, 201].into_iter().collect();
        // 202 failed transiently: oldest stops at 203 so 202 retries.
        assert_eq!(advance_oldest_uid(401, &batch, &covered), 203);
        let all: std::collections::HashSet<u32> = batch.iter().copied().collect();
        assert_eq!(advance_oldest_uid(401, &batch, &all), 201);
        assert_eq!(advance_oldest_uid(401, &batch, &Default::default()), 401);
    }

    #[test]
    fn advance_past_move_requires_gap_free_uid_and_updates_duplicate_keys() {
        let mut state = SyncState {
            account: "ming@example.com".into(),
            folders: [
                (
                    "專案/曜星".to_string(),
                    FolderSyncState { uid_validity: Some(7), last_uid: 2, reconcile_deferred: false, oldest_uid: None },
                ),
                (
                    "&XAhoSA-/&ZtxmHw-".to_string(),
                    FolderSyncState { uid_validity: Some(7), last_uid: 3, reconcile_deferred: false, oldest_uid: None },
                ),
            ]
            .into_iter()
            .collect(),
            updated_at: String::new(),
        };
        let loc = ImapLocation {
            folder: "&XAhoSA-/&ZtxmHw-".into(),
            uid: Some(4),
            uid_validity: Some(7),
        };
        assert!(advance_sync_state_past_move(&mut state, &loc, 3));
        assert!(state.folders.values().all(|f| f.last_uid == 4));
        // Gap (unseen UID 5 could exist): refuse.
        let loc2 = ImapLocation { uid: Some(6), ..loc.clone() };
        assert!(!advance_sync_state_past_move(&mut state, &loc2, 4));
        assert!(state.folders.values().all(|f| f.last_uid == 4));
    }

    #[test]
    fn probe_smtp_invalid_recipient_not_silently_dropped() {
        let mut settings = AccountSettings::default();
        settings.smtp_host = "127.0.0.1".into();
        settings.smtp_port = 1;
        settings.smtp_security = "none".into();
        settings.email = "ming@example.com".into();
        let email = Email {
            id: "m-x".into(), thread_id: "t-x".into(), folder: "sent".into(),
            from: Contact::new("Ming", "ming@example.com"),
            from_all: vec![],
            reply_to: vec![],
            to: vec![
                Contact::new("", "ok@example.com"),
                Contact::new("", "a..b@example.com"),
            ],
            cc: vec![], bcc: vec![], subject: "x".into(), snippet: String::new(),
            date: Utc::now(), date_suspect: false, read: true, starred: false, important: false,
            labels: vec![], attachments: vec![], category: "primary".into(),
            cover: None, message_id: Some("x@example.com".into()),
            imap_uid: None, uid_validity: None, imap_folder: None,
            imap_locations: vec![], account_key: None, remote_deleted: false,
            raw_sha256: None, raw_size: None, calendar: None, auth: None,
            body_md: "hi".into(),
            has_html: false,
            body_loaded: true,
        };
        let err = send_via_smtp(&settings, &email, None, &[]).unwrap_err();
        assert!(err.contains("a..b@example.com"), "{err}");
    }

    #[test]
    fn probe_advance_past_move_max_uid_no_overflow() {
        let mut state = SyncState {
            account: "a".into(),
            folders: std::collections::HashMap::new(),
            updated_at: String::new(),
        };
        let loc = ImapLocation {
            folder: "INBOX".into(), uid: Some(u32::MAX), uid_validity: Some(1),
        };
        assert!(!advance_sync_state_past_move(&mut state, &loc, u32::MAX));
    }


    #[test]
    fn parse_caps_subject_recipients_attachments_and_sanitizes_names() {
        let mut raw = String::new();
        raw.push_str("From: Alice <alice@example.com>\r\n");
        let tos: Vec<String> = (0..500).map(|i| format!("user{i}@example.com")).collect();
        raw.push_str(&format!("To: {}\r\n", tos.join(", ")));
        raw.push_str(&format!("Subject: {}\r\n", "題".repeat(5000)));
        raw.push_str("MIME-Version: 1.0\r\n");
        raw.push_str("Content-Type: multipart/mixed; boundary=BB\r\n\r\n");
        raw.push_str("--BB\r\nContent-Type: text/plain\r\n\r\nhello\r\n");
        raw.push_str("--BB\r\nContent-Type: application/octet-stream\r\n");
        raw.push_str("Content-Disposition: attachment; filename=\"../../evil\\name.txt\"\r\n\r\nDATA\r\n");
        for i in 0..150 {
            raw.push_str(&format!(
                "--BB\r\nContent-Type: text/plain\r\nContent-Disposition: attachment; filename=\"f{i}.txt\"\r\n\r\nx\r\n"
            ));
        }
        raw.push_str("--BB--\r\n");
        let msg = parse_fetched_message(
            raw.as_bytes(), "INBOX", "inbox", false, false, vec![], None, Some(1), Some(1),
        )
        .unwrap();
        assert_eq!(msg.subject.chars().count(), MAX_SUBJECT_CHARS);
        assert!(msg.to.len() <= MAX_RECIPIENTS_PER_FIELD, "{}", msg.to.len());
        assert_eq!(msg.attachments.len(), MAX_ATTACHMENTS_PER_MESSAGE);
        assert!(!msg.warnings.is_empty());
        let first = &msg.attachments[0].name;
        assert!(!first.contains('/') && !first.contains('\\') && !first.contains(".."), "{first}");
    }

    #[test]
    fn sync_account_key_includes_server_identity() {
        let mut a = AccountSettings::default();
        a.email = "ming@example.com".into();
        a.username = "ming@example.com".into();
        a.imap_host = "imap.example.com".into();
        let base = sync_account_key(&a);
        let mut b = a.clone();
        b.imap_port = 1143;
        assert_ne!(base, sync_account_key(&b));
        let mut c = a.clone();
        c.imap_host = "other.example.com".into();
        assert_ne!(base, sync_account_key(&c));
        let mut d = a.clone();
        d.username = "other@example.com".into();
        assert_ne!(base, sync_account_key(&d));
    }


    fn r4_parse(raw: &[u8], internal: Option<DateTime<Utc>>) -> IncomingMessage {
        parse_fetched_message(raw, "INBOX", "inbox", false, false, vec![], internal, Some(1), Some(1))
            .expect("parse")
    }

    #[test]
    fn future_sender_date_falls_back_to_internaldate_and_is_flagged() {
        let internal = Utc.with_ymd_and_hms(2026, 12, 20, 0, 0, 0).unwrap();
        let raw = b"From: a@example.com\r\nTo: b@example.com\r\nSubject: future\r\nDate: Sat, 15 Jun 2030 10:00:00 +0800\r\nMessage-ID: <future@x>\r\n\r\nbody";
        let msg = r4_parse(raw, Some(internal));
        assert_eq!(msg.date, internal, "2030 sender date must not pin the mail");
        assert!(msg.date_suspect);

        // Within clock-skew tolerance of INTERNALDATE: kept as-is.
        let raw = b"From: a@example.com\r\nTo: b@example.com\r\nSubject: skew\r\nDate: Sun, 20 Dec 2026 20:00:00 +0800\r\nMessage-ID: <skew@x>\r\n\r\nbody";
        let msg = r4_parse(raw, Some(internal));
        assert!(!msg.date_suspect);
        assert_eq!(msg.date.timestamp(), internal.timestamp() + 12 * 3600);
    }

    #[test]
    fn absurd_sender_years_are_flagged_not_leniently_mapped() {
        let internal = Utc.with_ymd_and_hms(2026, 12, 20, 0, 0, 0).unwrap();
        for date in [
            "Mon, 01 Jan 0001 00:00:00 +0000",
            "Fri, 31 Dec 9999 23:59:59 +0000",
            "Fri, 01 Jan 1960 00:00:00 +0000",
        ] {
            let raw = format!(
                "From: a@example.com\r\nTo: b@example.com\r\nSubject: d\r\nDate: {date}\r\nMessage-ID: <d@x>\r\n\r\nbody"
            );
            let msg = r4_parse(raw.as_bytes(), Some(internal));
            assert!(msg.date_suspect, "{date} must be flagged");
            assert_eq!(msg.date, internal, "{date}");
        }
        // Obsolete two-digit year is legitimate old mail, and the
        // +0800 zone must not be mistaken for the year.
        let raw = b"From: a@example.com\r\nTo: b@example.com\r\nSubject: old\r\nDate: Fri, 15 Jan 99 10:00:00 +0800\r\nMessage-ID: <old@x>\r\n\r\nbody";
        let msg = r4_parse(raw, Some(internal));
        assert!(!msg.date_suspect);
        assert_eq!(msg.date.format("%Y").to_string(), "1999");
    }

    #[test]
    fn dedupe_key_is_case_normalised_message_id_preserved() {
        let raw = b"From: a@example.com\r\nTo: b@example.com\r\nSubject: case\r\nDate: Fri, 25 Dec 2026 10:00:00 +0800\r\nMessage-ID: <CaseID@X>\r\n\r\nbody";
        let msg = r4_parse(raw, None);
        assert_eq!(msg.dedupe_key, "caseid@x");
        assert_eq!(msg.message_id.as_deref(), Some("CaseID@X"));
    }

    #[test]
    fn imap_silent_login_times_out_instead_of_hanging() {
        use std::io::{Read as _, Write as _};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { break };
                std::thread::spawn(move || {
                    let _ = stream.write_all(b"* OK silent\r\n");
                    let mut buf = [0u8; 4096];
                    // Swallow LOGIN, never reply (half-open server).
                    while matches!(stream.read(&mut buf), Ok(n) if n > 0) {}
                });
            }
        });
        let mut settings = AccountSettings::default();
        settings.email = "ming@example.com".into();
        settings.username = "ming@example.com".into();
        settings.password = "probe".into();
        settings.imap_host = "127.0.0.1".into();
        settings.imap_port = port;
        settings.imap_security = "none".into();
        let started = std::time::Instant::now();
        let err = connect_imap_with_timeout(&settings, Duration::from_millis(300))
            .err()
            .expect("silent LOGIN must fail, not hang");
        assert!(started.elapsed() < Duration::from_secs(5), "took {:?}", started.elapsed());
        assert!(err.contains("登入失敗"), "{err}");
    }

    #[test]
    fn timeout_stream_clearing_timeout_rearms_default() {
        use imap::extensions::idle::SetReadTimeout as _;
        use std::io::Read as _;
        // A connected socket nobody writes to: reads block until the
        // armed timeout fires. The imap IDLE handle clears the timeout
        // to None after wait_while; the wrapper must translate that
        // back to the default instead of blocking forever on DONE.
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let _server = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            std::thread::sleep(Duration::from_secs(10));
            drop(stream);
        });
        let tcp = std::net::TcpStream::connect(addr).unwrap();
        let mut stream = TimeoutStream {
            inner: Box::new(tcp) as imap::Connection,
            default_timeout: Duration::from_millis(300),
        };
        stream.set_read_timeout(None).unwrap();
        let started = std::time::Instant::now();
        let mut buf = [0u8; 16];
        let result = stream.read(&mut buf);
        assert!(result.is_err(), "read must time out, got {result:?}");
        assert!(started.elapsed() >= Duration::from_millis(250));
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    fn r4_fake_smtp(mode: &'static str) -> (u16, std::thread::JoinHandle<Vec<String>>) {
        use std::io::{BufRead as _, BufReader, Write as _};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let handle = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            stream.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut writer = stream;
            let mut log = Vec::new();
            writer.write_all(b"220 fake ESMTP\r\n").unwrap();
            let mut rcpt = 0;
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap_or(0) == 0 {
                    break;
                }
                log.push(line.trim().to_string());
                let upper = line.to_ascii_uppercase();
                if upper.starts_with("EHLO") || upper.starts_with("HELO") {
                    writer.write_all(b"250-fake\r\n250 OK\r\n").unwrap();
                } else if upper.starts_with("RCPT TO") {
                    rcpt += 1;
                    if mode == "rcpt-reject-2nd" && rcpt == 2 {
                        writer.write_all(b"550 no such user\r\n").unwrap();
                    } else {
                        writer.write_all(b"250 OK\r\n").unwrap();
                    }
                } else if upper.starts_with("DATA") {
                    writer.write_all(b"354 go\r\n").unwrap();
                    loop {
                        let mut l = String::new();
                        if reader.read_line(&mut l).unwrap_or(0) == 0 {
                            break;
                        }
                        if l == ".\r\n" || l == ".\n" {
                            break;
                        }
                    }
                    log.push("<DATA-COMPLETE>".into());
                    if mode == "drop-after-data" {
                        let _ = writer.shutdown(std::net::Shutdown::Both);
                        return log;
                    }
                    writer.write_all(b"250 queued\r\n").unwrap();
                } else if upper.starts_with("QUIT") {
                    writer.write_all(b"221 bye\r\n").unwrap();
                    break;
                } else {
                    writer.write_all(b"250 OK\r\n").unwrap();
                }
            }
            log
        });
        (port, handle)
    }

    fn r4_smtp_email() -> Email {
        let mut email: Email = serde_json::from_value(serde_json::json!({})).unwrap();
        email.id = "m-r4".into();
        email.from = Contact::new("Ming", "ming@example.com");
        email.to = vec![Contact::new("", "rcpt@example.com")];
        email.subject = "probe".into();
        email.body_md = "hello".into();
        email.body_loaded = true;
        email.message_id = Some("r4-1@example.com".into());
        email
    }

    fn r4_smtp_settings(port: u16) -> AccountSettings {
        let mut s = AccountSettings::default();
        s.email = "ming@example.com".into();
        s.username = "ming@example.com".into();
        s.password = String::new();
        s.smtp_host = "127.0.0.1".into();
        s.smtp_port = port;
        s.smtp_security = "none".into();
        s
    }

    #[test]
    fn smtp_drop_after_data_is_reported_as_possibly_sent() {
        let (port, handle) = r4_fake_smtp("drop-after-data");
        let err = send_via_smtp(&r4_smtp_settings(port), &r4_smtp_email(), None, &[])
            .err()
            .expect("drop after DATA must error");
        let log = handle.join().unwrap();
        assert!(log.iter().any(|l| l == "<DATA-COMPLETE>"), "{log:?}");
        assert!(err.contains("可能已寄出"), "{err}");
        assert!(err.contains("請勿直接重寄"), "{err}");
    }

    #[test]
    fn smtp_rcpt_rejection_is_not_ambiguous() {
        let (port, handle) = r4_fake_smtp("rcpt-reject-2nd");
        let mut email = r4_smtp_email();
        email.to.push(Contact::new("", "bad@example.com"));
        let err = send_via_smtp(&r4_smtp_settings(port), &email, None, &[])
            .err()
            .expect("RCPT rejection must error");
        let _ = handle.join().unwrap();
        assert!(err.contains("未寄出"), "{err}");
        assert!(!err.contains("可能已寄出"), "RCPT 550 must not be reported ambiguous: {err}");
    }

    #[test]
    fn corrupt_sync_state_resets_cursors() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path(), None, false).unwrap();
        std::fs::write(dir.path().join("sync-state.json"), b"torn{").unwrap();
        let state = load_sync_state(&store, "acct-a");
        assert_eq!(state.account, "acct-a");
        assert!(state.folders.is_empty());
        // Valid state for another account also resets (never reuse
        // another account's UID cursors).
        std::fs::write(
            dir.path().join("sync-state.json"),
            br#"{"account":"acct-b","folders":{"INBOX":{"uidValidity":1,"lastUid":42}},"updatedAt":""}"#,
        )
        .unwrap();
        let state = load_sync_state(&store, "acct-a");
        assert!(state.folders.is_empty());
        let state = load_sync_state(&store, "acct-b");
        assert_eq!(state.folders["INBOX"].last_uid, 42);
    }

    fn oauth_mail_settings() -> AccountSettings {
        let mut s = AccountSettings::default();
        s.email = "user@hotmail.com".into();
        s.username = "user@hotmail.com".into();
        s.auth_mode = "microsoftOAuth2".into();
        s.microsoft_client_id = "client-123".into();
        s.microsoft_refresh_token = "refresh-1".into();
        s.microsoft_access_token = "access-xyz".into();
        s.microsoft_access_token_expires_at = chrono::Utc::now().timestamp() + 3600;
        s
    }

    #[test]
    fn imap_xoauth2_authenticate_payload() {
        use std::io::{BufRead as _, BufReader, Write as _};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let handle = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            stream.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut writer = stream;
            writer.write_all(b"* OK fake IMAP ready\r\n").unwrap();
            let mut seen_payload = String::new();
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap_or(0) == 0 {
                    break;
                }
                let trimmed = line.trim().to_string();
                let mut parts = trimmed.splitn(2, ' ');
                let tag = parts.next().unwrap_or("a").to_string();
                let rest = parts.next().unwrap_or("").to_ascii_uppercase();
                if rest.starts_with("AUTHENTICATE XOAUTH2") {
                    writer.write_all(b"+ \r\n").unwrap();
                    let mut payload = String::new();
                    reader.read_line(&mut payload).unwrap();
                    seen_payload = payload.trim().to_string();
                    writer
                        .write_all(format!("{tag} OK authenticated\r\n").as_bytes())
                        .unwrap();
                } else if rest.starts_with("SELECT") || rest.starts_with("EXAMINE") {
                    writer
                        .write_all(
                            format!(
                                "* 3 EXISTS\r\n* 0 RECENT\r\n* OK [UIDVALIDITY 1] ok\r\n{tag} OK [READ-WRITE] selected\r\n"
                            )
                            .as_bytes(),
                        )
                        .unwrap();
                } else if rest.starts_with("LOGOUT") {
                    writer
                        .write_all(format!("* BYE bye\r\n{tag} OK logout\r\n").as_bytes())
                        .unwrap();
                    break;
                } else if rest.starts_with("CAPABILITY") {
                    writer
                        .write_all(
                            format!("* CAPABILITY IMAP4rev1 AUTH=XOAUTH2\r\n{tag} OK done\r\n")
                                .as_bytes(),
                        )
                        .unwrap();
                } else {
                    writer.write_all(format!("{tag} OK done\r\n").as_bytes()).unwrap();
                }
            }
            seen_payload
        });
        let mut settings = oauth_mail_settings();
        settings.imap_host = "127.0.0.1".into();
        settings.imap_port = port;
        settings.imap_security = "none".into();
        let message = test_imap(&settings).expect("XOAUTH2 IMAP login");
        assert!(message.contains("共 3 封"), "{message}");
        let payload_b64 = handle.join().unwrap();
        // base64 of user=user@hotmail.com\x01auth=Bearer access-xyz\x01\x01
        let decoded = crate::oauth::xoauth2_payload("user@hotmail.com", "access-xyz");
        assert_eq!(
            payload_b64,
            // encode via the same alphabet the crate uses on the wire
            {
                const A: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
                let mut out = String::new();
                for chunk in decoded.chunks(3) {
                    let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
                    let n = ((b[0] as u32) << 16) | ((b[1] as u32) << 8) | b[2] as u32;
                    out.push(A[(n >> 18) as usize & 63] as char);
                    out.push(A[(n >> 12) as usize & 63] as char);
                    out.push(if chunk.len() > 1 { A[(n >> 6) as usize & 63] as char } else { '=' });
                    out.push(if chunk.len() > 2 { A[n as usize & 63] as char } else { '=' });
                }
                out
            }
        );
    }

    #[test]
    fn smtp_xoauth2_auth_mechanism() {
        use std::io::{BufRead as _, BufReader, Write as _};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let handle = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            stream.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut writer = stream;
            writer.write_all(b"220 fake ESMTP\r\n").unwrap();
            let mut log = Vec::new();
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap_or(0) == 0 {
                    break;
                }
                let trimmed = line.trim().to_string();
                log.push(trimmed.clone());
                let upper = trimmed.to_ascii_uppercase();
                if upper.starts_with("EHLO") || upper.starts_with("HELO") {
                    writer
                        .write_all(b"250-fake\r\n250 AUTH XOAUTH2 PLAIN LOGIN\r\n")
                        .unwrap();
                } else if upper.starts_with("AUTH XOAUTH2") {
                    writer.write_all(b"235 authenticated\r\n").unwrap();
                } else if upper.starts_with("QUIT") {
                    writer.write_all(b"221 bye\r\n").unwrap();
                    break;
                } else {
                    writer.write_all(b"250 OK\r\n").unwrap();
                }
            }
            log
        });
        let mut settings = oauth_mail_settings();
        settings.smtp_host = "127.0.0.1".into();
        settings.smtp_port = port;
        settings.smtp_security = "none".into();
        let message = test_smtp(&settings).expect("XOAUTH2 SMTP auth");
        assert!(message.contains("認證成功"), "{message}");
        let log = handle.join().unwrap();
        let auth_line = log
            .iter()
            .find(|l| l.to_ascii_uppercase().starts_with("AUTH XOAUTH2"))
            .expect("AUTH XOAUTH2 sent");
        assert!(
            auth_line.len() > "AUTH XOAUTH2 ".len(),
            "initial response present: {auth_line}"
        );
    }

    #[test]
    fn flag_verify_already_satisfied_needs_no_store() {
        // Pre-STORE check: \Seen already on the server (the Outlook
        // no-change-STORE case that used to retry forever).
        let current = vec!["\\Seen".to_string()];
        let add = vec!["\\Seen".to_string()];
        assert_eq!(
            decide_flag_verify(Some(&current), &add, &[]),
            FlagVerify::Satisfied
        );
        // Remove already satisfied, and keyword matching is
        // case-insensitive.
        assert_eq!(
            decide_flag_verify(Some(&[]), &[], &add),
            FlagVerify::Satisfied
        );
        let keyword = vec!["$WMA1-Work".to_string()];
        assert_eq!(
            decide_flag_verify(Some(&keyword), &["$wma1-work".to_string()], &[]),
            FlagVerify::Satisfied
        );
        assert_eq!(
            flag_names(&[Flag::Seen, Flag::Flagged]),
            vec!["\\Seen".to_string(), "\\Flagged".to_string()]
        );
    }

    #[test]
    fn flag_verify_missing_store_response_decided_by_refetch() {
        // STORE returned no FETCH for the UID; the re-fetch decides:
        // satisfied = done, absent = cleared, otherwise retry.
        let add = vec!["\\Seen".to_string()];
        let refetched = vec!["\\Seen".to_string(), "\\Flagged".to_string()];
        assert_eq!(
            decide_flag_verify(Some(&refetched), &add, &[]),
            FlagVerify::Satisfied
        );
        assert_eq!(decide_flag_verify(None, &add, &[]), FlagVerify::Gone);
        assert_eq!(
            decide_flag_verify(Some(&[]), &add, &[]),
            FlagVerify::Unsatisfied
        );
        // Remove that did not stick stays queued.
        assert_eq!(
            decide_flag_verify(Some(&refetched), &[], &add),
            FlagVerify::Unsatisfied
        );
    }
}
