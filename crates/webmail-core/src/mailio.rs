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
    /// Server folder name the message was fetched from.
    pub folder: String,
    /// Local view id that server folder maps to (inbox/sent/.../imap:<name>).
    pub local_folder: String,
    pub from: Contact,
    pub to: Vec<Contact>,
    pub cc: Vec<Contact>,
    pub subject: String,
    pub date: DateTime<Utc>,
    pub read: bool,
    pub starred: bool,
    /// Custom IMAP keywords on the server copy (label sync: $WMA1-*,
    /// Thunderbird $labelN, foreign keywords kept for reference).
    pub keywords: Vec<String>,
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
        "sent" | "sent items" | "sent mail" | "sent messages" | "已寄出" | "寄件備份" => Some("sent"),
        "drafts" | "draft" | "草稿" => Some("drafts"),
        "trash" | "deleted" | "deleted items" | "deleted messages" | "垃圾桶" | "已刪除" => {
            Some("trash")
        }
        "junk" | "junk mail" | "spam" | "垃圾郵件" => Some("junk"),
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
        let special_use = special_use_from_attributes(&attributes)
            .or_else(|| guess_special_use(&server_name, delimiter.as_deref()).map(str::to_string));
        let local_id = local_folder_id(&server_name, special_use.as_deref());
        let (messages, unseen) = if selectable {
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
            local_id,
            selectable,
            messages,
            unseen,
            selected,
        });
    }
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

fn load_sync_state(store: &Store, account: &str) -> SyncState {
    let loaded = std::fs::read(sync_state_path(store))
        .ok()
        .and_then(|raw| parse_sync_state(&raw));
    match loaded {
        Some(state) if state.account == account => state,
        _ => SyncState {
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
        .and_then(|bytes| std::fs::write(sync_state_path(store), bytes).map_err(|e| e.to_string()));
    if let Err(e) = result {
        eprintln!("[webmaila] 無法寫入 sync-state.json：{e}");
    }
}

/// Decide the incremental starting point for one folder: only when the saved
/// UIDVALIDITY still matches and we have a non-zero last UID. Anything else
/// means a full "latest sync_limit" fetch for that folder.
fn incremental_from(
    state: &SyncState,
    folder: &str,
    uid_validity: Option<u32>,
) -> Option<u32> {
    let saved = state
        .folders
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case(folder))
        .map(|(_, s)| s)?;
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
    let account = settings.email.trim().to_ascii_lowercase();
    let limit = settings.sync_limit.clamp(1, 1000);
    let targets: Vec<String> = match only {
        Some(folders) => folders.to_vec(),
        None => settings.sync_folders(),
    };
    let mut session = connect_imap(settings)?;

    // Refresh folder defs (special-use mapping for local views + moves).
    // Discovery failure is non-fatal: fall back to stored defs / guessing.
    let defs: Vec<ServerFolderDef> = match list_folders_on_session(&mut session, settings) {
        Ok(folders) => {
            let defs: Vec<ServerFolderDef> = folders.iter().map(|f| f.def()).collect();
            let _ = store.save_server_folders(defs.clone());
            defs
        }
        Err(_) => store.server_folders(),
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
    let flush = push_flag_ops_on_session(store, &mut session);
    let flush_failed = !flush.errors.is_empty();

    let mut reports: Vec<FolderSyncReport> = Vec::new();
    let mut synced_folders: Vec<(String, Option<u32>)> = Vec::new();
    let mut support_probe: Option<bool> = None;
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
        // PERMANENTFLAGS probe: any folder without \* means the server
        // cannot create keywords (e.g. Gmail); any with \* means it can.
        match (support_probe, outcome.keyword_support) {
            (_, Some(false)) => support_probe = Some(false),
            (None, Some(true)) => support_probe = Some(true),
            _ => {}
        }
        if outcome.report.errors.is_empty() || outcome.uid_validity.is_some() {
            synced_folders.push((folder.clone(), outcome.uid_validity));
        }
        reports.push(outcome.report);
        // Persist after each folder so one failure keeps the others' state.
        state.updated_at = Utc::now().to_rfc3339();
        save_sync_state(store, &state);
    }
    if let Some(supported) = support_probe {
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
         -> Vec<ServerFlagEntry> {
            let mut entries = Vec::new();
            for (idx, (folder, uid_validity)) in synced_folders.iter().enumerate() {
                match fetch_folder_flags(store, session, folder, *uid_validity) {
                    Ok(mut folder_entries) => entries.append(&mut folder_entries),
                    Err(message) => {
                        if let Some(report) = reports.get_mut(idx) {
                            report.errors.push(message);
                        }
                    }
                }
            }
            entries
        };
        let mut entries = fetch_entries(&mut session, &mut reports);

        // One-time migration: push pre-existing local read/star/label
        // state up (union only) before server flags become authoritative,
        // so labels applied before keyword sync existed are not wiped.
        if !store.flags_migrated() {
            let include_labels = label_sync_supported != Some(false);
            match store.queue_flag_migration(&entries, include_labels) {
                Ok(_) => {
                    let migration_flush = push_flag_ops_on_session(store, &mut session);
                    if migration_flush.errors.is_empty() {
                        let covered: Vec<String> =
                            synced_folders.iter().map(|(f, _)| f.clone()).collect();
                        let _ = store.mark_flags_migrated(&covered, &settings.sync_folders());
                        // Server state changed under us; re-read flags.
                        entries = fetch_entries(&mut session, &mut reports);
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

        let authoritative = store.label_sync_supported() != Some(false);
        match store.apply_server_flags(&entries, authoritative) {
            Ok(applied) => {
                if let Some(report) = reports.first_mut() {
                    report.flags_changed = applied.changed;
                }
                // Converge minority color variants of the same label name.
                for op in &applied.normalize_ops {
                    for loc in &op.locations {
                        if let Some(uid) = loc.uid {
                            if session.select(&loc.folder).is_ok() {
                                let _ = session
                                    .uid_store(uid.to_string(), format!("+FLAGS ({})", op.add));
                                let _ = session
                                    .uid_store(uid.to_string(), format!("-FLAGS ({})", op.remove));
                            }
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
    let mut report = SyncReport::aggregate(reports);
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
    session
        .select(folder)
        .map_err(|e| format!("無法開啟 IMAP 資料夾「{folder}」讀取旗標：{e}"))?;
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
    let keyword_support = if mailbox
        .permanent_flags
        .iter()
        .any(|f| matches!(f, Flag::MayCreate | Flag::Custom(_)))
    {
        Some(true)
    } else if mailbox.permanent_flags.is_empty() {
        None
    } else {
        Some(false)
    };
    let exists = mailbox.exists;
    let uid_validity = mailbox.uid_validity;
    report.total_in_mailbox = exists;
    let incremental_from = incremental_from(state, folder, uid_validity);
    report.incremental = incremental_from.is_some();
    report.last_uid = incremental_from.unwrap_or(0);

    // Current UID set for reconciliation (server-side moves/deletes).
    let present_uids: std::collections::HashSet<u32> = if exists > 0 {
        session
            .uid_search("ALL")
            .map(|set| set.into_iter().collect())
            .unwrap_or_default()
    } else {
        std::collections::HashSet::new()
    };

    let mut max_parsed_uid = incremental_from.unwrap_or(0);
    if exists > 0 {
        let query = "(UID FLAGS INTERNALDATE BODY.PEEK[])";
        let fetches = match incremental_from {
            Some(last_uid) => session.uid_fetch(format!("{}:*", last_uid.saturating_add(1)), query),
            None => {
                let start = exists.saturating_sub(limit.saturating_sub(1)).max(1);
                session.fetch(format!("{start}:*"), query)
            }
        };
        match fetches {
            Ok(fetches) => {
                let mut incoming: Vec<IncomingMessage> = Vec::new();
                for fetch in fetches.iter() {
                    let uid = fetch.uid;
                    if let (Some(last_uid), Some(uid)) = (incremental_from, uid) {
                        if uid <= last_uid {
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
                    let keywords: Vec<String> = fetch
                        .flags()
                        .iter()
                        .filter_map(|f| match f {
                            Flag::Custom(name) => Some(name.to_string()),
                            _ => None,
                        })
                        .collect();
                    let internal_date = fetch.internal_date().map(|d| d.with_timezone(&Utc));
                    match parse_fetched_message(
                        raw,
                        folder,
                        local_folder,
                        seen,
                        flagged,
                        keywords,
                        internal_date,
                        uid,
                        uid_validity,
                    ) {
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

    // Reflect server-side moves/deletes made by other clients.
    match store.reconcile_folder(folder, &present_uids, uid_validity) {
        Ok(changed) => report.reconciled = changed,
        Err(e) => report.errors.push(format!("資料夾狀態校正失敗（{folder}）：{e}")),
    }

    report.last_uid = max_parsed_uid;
    state.folders.insert(
        folder.to_string(),
        FolderSyncState {
            uid_validity,
            last_uid: max_parsed_uid,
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
}

/// Flush queued local flag changes to the IMAP server on a fresh
/// connection. Local state already reflects the change (local-first);
/// failures leave the ops queued and are reported, never faked.
pub fn push_flag_ops(store: &Store, settings: &AccountSettings) -> Result<FlagPushReport, String> {
    if store.pending_flag_op_count() == 0 {
        return Ok(FlagPushReport::default());
    }
    let mut session = connect_imap(settings)?;
    let report = push_flag_ops_on_session(store, &mut session);
    let _ = session.logout();
    Ok(report)
}

/// Batched write-back: ops are grouped by (folder, add-set, remove-set)
/// and applied with UID STORE over UID sets (chunked), so renaming a
/// label mounted on thousands of messages is a handful of commands per
/// folder. Non-silent STORE responses are verified: if a keyword does
/// not stick (or the server rejects it with NO/BAD), the server is
/// marked keyword-unsupported and label sync degrades to local-only
/// instead of erroring on every action.
fn push_flag_ops_on_session(
    store: &Store,
    session: &mut imap::Session<imap::Connection>,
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

    // (folder, add, remove) -> [(email_id, uid)]
    type GroupKey = (String, Vec<String>, Vec<String>);
    let mut groups: std::collections::HashMap<GroupKey, Vec<(String, u32)>> =
        std::collections::HashMap::new();
    let mut done: std::collections::HashMap<String, (Vec<String>, Vec<String>)> =
        std::collections::HashMap::new();
    let mut failed_emails: std::collections::HashSet<String> = std::collections::HashSet::new();

    for op in &ops {
        let Some(email) = emails.get(&op.email_id) else {
            // Message deleted locally; drop the op.
            done.insert(op.email_id.clone(), (op.add.clone(), op.remove.clone()));
            continue;
        };
        if email.imap_locations.is_empty() || email.remote_deleted {
            done.insert(op.email_id.clone(), (op.add.clone(), op.remove.clone()));
            continue;
        }
        for loc in &email.imap_locations {
            match loc.uid {
                Some(uid) => {
                    groups
                        .entry((loc.folder.clone(), op.add.clone(), op.remove.clone()))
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

    let flag_present = |flags: &[Flag], wanted: &str| -> bool {
        flags.iter().any(|f| match f {
            Flag::Seen => wanted == "\\Seen",
            Flag::Flagged => wanted == "\\Flagged",
            Flag::Custom(name) => name.eq_ignore_ascii_case(wanted),
            _ => false,
        })
    };
    let is_keyword = |flag: &str| !flag.starts_with('\\');

    let mut selected: Option<String> = None;
    let mut keyword_unsupported = false;
    for ((folder, add, remove), members) in groups {
        if selected.as_deref() != Some(folder.as_str()) {
            match session.select(&folder) {
                Ok(_) => selected = Some(folder.clone()),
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
        // Split system flags from keywords: keywords may be dropped on
        // unsupported servers while \\Seen/\\Flagged still sync.
        let add_system: Vec<&String> = add.iter().filter(|f| !is_keyword(f)).collect();
        let add_keywords: Vec<&String> = add.iter().filter(|f| is_keyword(f)).collect();
        let remove_system: Vec<&String> = remove.iter().filter(|f| !is_keyword(f)).collect();
        let remove_keywords: Vec<&String> = remove.iter().filter(|f| is_keyword(f)).collect();
        let mut member_failed: std::collections::HashSet<String> = std::collections::HashSet::new();

        let run_store = |session: &mut imap::Session<imap::Connection>,
                             members: &[(String, u32)],
                             sign: char,
                             flags: &[&String],
                             expect_present: bool,
                             member_failed: &mut std::collections::HashSet<String>,
                             keyword_unsupported: &mut bool,
                             report: &mut FlagPushReport| {
            if flags.is_empty() {
                return;
            }
            let flag_list = flags
                .iter()
                .map(|f| f.as_str())
                .collect::<Vec<_>>()
                .join(" ");
            for chunk in members.chunks(200) {
                let set = chunk
                    .iter()
                    .map(|(_, uid)| uid.to_string())
                    .collect::<Vec<_>>()
                    .join(",");
                match session.uid_store(&set, format!("{sign}FLAGS ({flag_list})")) {
                    Ok(fetches) => {
                        // Verify the change stuck (some servers silently
                        // ignore keywords they do not support).
                        let mut by_uid: std::collections::HashMap<u32, Vec<Flag>> =
                            std::collections::HashMap::new();
                        for fetch in fetches.iter() {
                            if let Some(uid) = fetch.uid {
                                by_uid.insert(uid, fetch.flags().to_vec());
                            }
                        }
                        for (email_id, uid) in chunk {
                            if let Some(flags_now) = by_uid.get(uid) {
                                for flag in flags {
                                    if flag_present(flags_now, flag) != expect_present {
                                        if is_keyword(flag) {
                                            *keyword_unsupported = true;
                                        } else {
                                            member_failed.insert(email_id.clone());
                                            report.errors.push(format!(
                                                "伺服器未接受旗標 {flag} 的變更（資料夾「{folder}」）"
                                            ));
                                        }
                                    }
                                }
                            }
                        }
                    }
                    Err(e) => {
                        let rejected = matches!(e, imap::Error::Bad(_) | imap::Error::No(_));
                        if rejected && flags.iter().any(|f| is_keyword(f)) {
                            *keyword_unsupported = true;
                        } else {
                            for (email_id, _) in chunk {
                                member_failed.insert(email_id.clone());
                            }
                            report.errors.push(format!(
                                "同步旗標到伺服器失敗（資料夾「{folder}」）：{e}"
                            ));
                        }
                    }
                }
            }
        };

        run_store(session, &members, '+', &add_system, true, &mut member_failed, &mut keyword_unsupported, &mut report);
        run_store(session, &members, '-', &remove_system, false, &mut member_failed, &mut keyword_unsupported, &mut report);
        if !keyword_unsupported {
            run_store(session, &members, '+', &add_keywords, true, &mut member_failed, &mut keyword_unsupported, &mut report);
            run_store(session, &members, '-', &remove_keywords, false, &mut member_failed, &mut keyword_unsupported, &mut report);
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

    if keyword_unsupported {
        // Degrade once, quietly: labels stay local-only from now on and
        // queued keyword ops are dropped by the store.
        let _ = store.set_label_sync_supported(Some(false));
    }
    // Only complete ops that succeeded in every folder they live in.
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
}

#[derive(Clone, Debug)]
pub struct ServerMoveOutcome {
    pub email_id: String,
    pub target: String,
    /// Source server folder the message was moved from.
    pub source_folder: String,
    /// New location after the move (None for delete, or when the new UID
    /// could not be determined yet).
    pub new_location: Option<ImapLocation>,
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
    if let Some(def) = defs
        .iter()
        .find(|d| d.special_use.as_deref() == Some(target))
    {
        return Ok(def.name.clone());
    }
    if target == "archive" {
        if let Some(def) = defs.iter().find(|d| d.special_use.as_deref() == Some("all")) {
            return Ok(def.name.clone());
        }
    }
    let conventional = conventional_folder_name(target);
    if let Some(def) = defs
        .iter()
        .find(|d| d.name.eq_ignore_ascii_case(conventional))
    {
        return Ok(def.name.clone());
    }
    session
        .create(conventional)
        .map_err(|e| format!("伺服器沒有對應的「{target}」資料夾，建立「{conventional}」也失敗：{e}"))?;
    Ok(conventional.to_string())
}

fn capabilities_include(session: &mut imap::Session<imap::Connection>, wanted: &str) -> bool {
    session
        .capabilities()
        .map(|caps| {
            caps.iter()
                .any(|cap| format!("{cap:?}").to_ascii_uppercase().contains(wanted))
        })
        .unwrap_or(false)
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
) -> Result<Option<ImapLocation>, String> {
    let uid = source
        .uid
        .ok_or_else(|| "本地沒有記錄這封郵件的 IMAP UID，無法在伺服器上移動".to_string())?;
    let mailbox = session
        .select(&source.folder)
        .map_err(|e| format!("無法開啟來源資料夾「{}」：{e}", source.folder))?;
    if let (Some(saved), Some(current)) = (source.uid_validity, mailbox.uid_validity) {
        if saved != current {
            return Err(format!(
                "來源資料夾「{}」的 UIDVALIDITY 已變更，請先同步再移動",
                source.folder
            ));
        }
    }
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
    // Re-select the source (examine switched the selected mailbox).
    session
        .select(&source.folder)
        .map_err(|e| format!("無法開啟來源資料夾「{}」：{e}", source.folder))?;
    if has_move {
        session
            .uid_mv(uid.to_string(), target_folder)
            .map_err(|e| format!("伺服器移動郵件失敗（UID MOVE）：{e}"))?;
    } else {
        session
            .uid_copy(uid.to_string(), target_folder)
            .map_err(|e| format!("伺服器複製郵件失敗（UID COPY）：{e}"))?;
        session
            .uid_store(uid.to_string(), "+FLAGS.SILENT (\\Deleted)")
            .map_err(|e| format!("標記刪除失敗：{e}"))?;
        if has_uidplus {
            session
                .uid_expunge(uid.to_string())
                .map_err(|e| format!("清除已刪除郵件失敗（UID EXPUNGE）：{e}"))?;
        } else {
            session
                .expunge()
                .map_err(|e| format!("清除已刪除郵件失敗（EXPUNGE）：{e}"))?;
        }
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
        let query = message_id_search_query(mid);
        let mut uids: Vec<u32> = session
            .uid_search(&query)
            .map(|set| set.into_iter().collect())
            .unwrap_or_default();
        if uids.is_empty() {
            if let Some(found) = scan_folder_for_message_id(session, mid) {
                uids.push(found);
            }
        }
        uids.into_iter().max()
    }));
    Ok(Some(ImapLocation {
        folder: target_folder.to_string(),
        uid: new_uid,
        uid_validity: target_validity,
    }))
}

fn delete_one_on_server(
    session: &mut imap::Session<imap::Connection>,
    source: &ImapLocation,
    has_uidplus: bool,
) -> Result<(), String> {
    let uid = source
        .uid
        .ok_or_else(|| "本地沒有記錄這封郵件的 IMAP UID，無法在伺服器上刪除".to_string())?;
    session
        .select(&source.folder)
        .map_err(|e| format!("無法開啟來源資料夾「{}」：{e}", source.folder))?;
    session
        .uid_store(uid.to_string(), "+FLAGS.SILENT (\\Deleted)")
        .map_err(|e| format!("標記刪除失敗：{e}"))?;
    if has_uidplus {
        session
            .uid_expunge(uid.to_string())
            .map_err(|e| format!("永久刪除失敗（UID EXPUNGE）：{e}"))?;
    } else {
        session
            .expunge()
            .map_err(|e| format!("永久刪除失敗（EXPUNGE）：{e}"))?;
    }
    Ok(())
}

/// Apply bulk move/delete actions on the IMAP server. Each item succeeds or
/// fails independently; the caller only mirrors successes locally.
pub fn apply_server_moves(
    settings: &AccountSettings,
    defs: &[ServerFolderDef],
    items: &[ServerMoveItem],
) -> Result<Vec<ServerMoveOutcome>, String> {
    let mut session = connect_imap(settings)?;
    // Refresh defs so special-use targets are current.
    let defs: Vec<ServerFolderDef> = match list_folders_on_session(&mut session, settings) {
        Ok(folders) => folders.iter().map(|f| f.def()).collect(),
        Err(_) => defs.to_vec(),
    };
    let has_move = capabilities_include(&mut session, "MOVE");
    let has_uidplus = capabilities_include(&mut session, "UIDPLUS");
    let mut outcomes = Vec::new();
    for item in items {
        let email = &item.email;
        // Source: prefer the location matching the current local view.
        let source = email
            .imap_locations
            .iter()
            .find(|loc| {
                defs.iter()
                    .find(|d| folder_names_equal(&d.name, &loc.folder))
                    .map(|d| d.local_id == email.folder)
                    .unwrap_or(false)
            })
            .or_else(|| email.imap_locations.first())
            .cloned();
        let Some(source) = source else {
            outcomes.push(ServerMoveOutcome {
                email_id: email.id.clone(),
                target: item.target.clone(),
                source_folder: String::new(),
                new_location: None,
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
            first_error.map_or(Ok(None), Err)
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
                Ok(target_folder) => {
                    if folder_names_equal(&target_folder, &source.folder) {
                        Ok(Some(source.clone()))
                    } else {
                        move_one_on_server(
                            &mut session,
                            email,
                            &source,
                            &target_folder,
                            has_move,
                            has_uidplus,
                        )
                    }
                }
                Err(e) => Err(e),
            }
        };
        match result {
            Ok(new_location) => outcomes.push(ServerMoveOutcome {
                email_id: email.id.clone(),
                target: item.target.clone(),
                source_folder: source.folder.clone(),
                new_location,
                error: None,
            }),
            Err(message) => outcomes.push(ServerMoveOutcome {
                email_id: email.id.clone(),
                target: item.target.clone(),
                source_folder: source.folder.clone(),
                new_location: None,
                error: Some(message),
            }),
        }
    }
    let _ = session.logout();
    Ok(outcomes)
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
    folders
        .iter()
        .find(|f| f.display_name.eq_ignore_ascii_case(display_path))
}

fn is_protected_folder(folder: &ImapFolderInfo) -> Option<String> {
    if folder.name.eq_ignore_ascii_case("INBOX") {
        return Some("收件匣（INBOX）是系統資料夾，不能改名、搬移或刪除".to_string());
    }
    if let Some(special) = &folder.special_use {
        let label = match special.as_str() {
            "sent" => "已寄出",
            "drafts" => "草稿",
            "trash" => "垃圾桶",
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
    let account = settings.email.trim().to_ascii_lowercase();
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
    let folders = list_folders_on_session(&mut session, settings)?;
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
    let folders = list_folders_on_session(&mut session, settings)?;
    let _ = session.logout();
    let defs: Vec<ServerFolderDef> = folders.iter().map(|f| f.def()).collect();
    store
        .save_server_folders(defs)
        .map_err(|e| e.to_string())?;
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
        message: format!("已建立資料夾「{display_path}」並加入同步"),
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
    let folders = list_folders_on_session(&mut session, settings)?;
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
    if new_display.eq_ignore_ascii_case(old_display) {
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
    let folders = list_folders_on_session(&mut session, settings)?;
    let _ = session.logout();
    // Local bookkeeping follows the new prefix.
    store
        .rename_sync_folder_prefix(old_display, &new_display, &delimiter)
        .map_err(|e| e.to_string())?;
    rewrite_sync_state(store, settings, old_display, Some(&new_display), &delimiter);
    store
        .rename_folder_paths(old_display, &new_display, &delimiter)
        .map_err(|e| e.to_string())?;
    let defs: Vec<ServerFolderDef> = folders.iter().map(|f| f.def()).collect();
    store
        .save_server_folders(defs)
        .map_err(|e| e.to_string())?;
    let local_id = find_folder(&folders, &new_display)
        .map(|f| f.local_id.clone())
        .unwrap_or_else(|| format!("imap:{new_display}"));
    Ok(FolderOpResult {
        path: new_display.clone(),
        local_id,
        added_to_sync: false,
        removed_emails: 0,
        message: format!("資料夾已改為「{new_display}」，子資料夾與郵件位置已跟著更新"),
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
    let folders = list_folders_on_session(&mut session, settings)?;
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
    let folders_after = list_folders_on_session(&mut session, settings)?;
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
        local_folder: local_folder.to_string(),
        from,
        to,
        cc,
        subject,
        date,
        read: seen,
        starred: flagged,
        keywords,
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
            .any(|(f, u, _)| f.eq_ignore_ascii_case(source_folder) && *u == uid)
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
                        let sha256 = verify_raw_hash(email.raw_sha256.as_deref(), &bytes)?;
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
    }

    #[test]
    fn guesses_special_use_from_conventional_names() {
        assert_eq!(guess_special_use("Sent Items", Some("/")), Some("sent"));
        assert_eq!(guess_special_use("[Gmail]/Sent Mail", Some("/")), Some("sent"));
        assert_eq!(guess_special_use("Deleted Items", Some("/")), Some("trash"));
        assert_eq!(guess_special_use("Junk Mail", Some("/")), Some("junk"));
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
}
