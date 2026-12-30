use crate::keywords::{decode_label_keyword, encode_label_keyword, thunderbird_keyword_for_name, thunderbird_label};
use crate::mailio::{backfill_auth_from_raw, guess_special_use, IncomingMessage};
use crate::markdown::{make_snippet, render_email_markdown};
use crate::model::*;
use crate::office::{self, EditorSession, OfficeError, OnlyOfficeConfig, RefClaims};
use crate::seed::build_seed;
use crate::settings::{AccountSettings, PublicSettings, SettingsUpdate, KNOWN_SETTINGS_KEYS};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering as AtomicOrdering};
use std::sync::{Arc, RwLock};
use thiserror::Error;
use uuid::Uuid;

/// Index format version. v1 stored every message body (`bodyMd`)
/// inline, so each single-mail mutation re-serialized / rewrote /
/// fsynced the whole corpus (20k mail: ~58MB index, ~0.94s persist).
/// v2 stores metadata + snippet only; the body lives solely in the
/// vault `.md` file and is loaded on demand. A v1 index is migrated
/// automatically at open (see `Store::migrate_index_v2`); a v2 index
/// opened by an old (v1) build is refused by that build's version
/// check with a clear message instead of being read as empty bodies.
const INDEX_VERSION: u32 = 2;
const INDEX_VERSION_V1: u32 = 1;

fn default_index_version() -> u32 {
    INDEX_VERSION
}

/// Bulk id list cap (bulk-query over a whole folder stays well under it).
const MAX_BULK_IDS: usize = 100_000;
/// Compose attachment caps (draft save / send).
const MAX_COMPOSE_ATTACHMENTS: usize = 100;
const MAX_COMPOSE_ATTACHMENT_TOTAL_BYTES: u64 = 50 * 1024 * 1024;
/// Recipients per field cap for compose.
const MAX_COMPOSE_RECIPIENTS: usize = 200;

/// Write `bytes` to `path` atomically: write a sibling temp file, fsync it,
/// then rename over the target (atomic on POSIX and Windows via
/// MoveFileEx-replace semantics in std). A crash mid-write therefore leaves
/// either the old file or the new file, never a torn one. The temp name is
/// unique per process/call so concurrent writers cannot interleave.
pub(crate) fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    write_atomic_sync(path, bytes, true)
}

/// `sync=false` skips the fsync: only for bulk heal rewrites of `.md`
/// files, whose content is fully derivable from the index (a crash
/// mid-heal just leaves some `.md` missing again, healed next start).
/// Fsyncing 20k healed files took ~170s; the index itself always
/// fsyncs via `write_atomic`.
pub(crate) fn write_atomic_sync(path: &Path, bytes: &[u8], sync: bool) -> std::io::Result<()> {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let parent = path.parent().filter(|p| !p.as_os_str().is_empty());
    if let Some(parent) = parent {
        fs::create_dir_all(parent)?;
    }
    let file_name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "file".to_string());
    let tmp_name = format!(
        ".{file_name}.tmp-{}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, AtomicOrdering::Relaxed)
    );
    let tmp_path = match parent {
        Some(parent) => parent.join(tmp_name),
        None => PathBuf::from(tmp_name),
    };
    let result = (|| -> std::io::Result<()> {
        let mut file = fs::File::create(&tmp_path)?;
        file.write_all(bytes)?;
        if sync {
            file.sync_all()?;
        }
        drop(file);
        fs::rename(&tmp_path, path)?;
        // Best-effort directory fsync so the rename itself is durable.
        #[cfg(unix)]
        if sync {
            if let Some(parent) = parent {
                if let Ok(dir) = fs::File::open(parent) {
                    let _ = dir.sync_all();
                }
            }
        }
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp_path);
    }
    result
}

/// `index.json` -> `index.json.bak` (append, not replace extension).
fn sibling_with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}

/// Ids that end up as path components (email / attachment / upload ids)
/// must be a single safe component: ASCII alphanumerics, `-`, `_`, and
/// interior `.` (never leading, never `..`). Anything else — path
/// separators, drive/UNC syntax, control chars, non-ASCII — is rejected
/// before the id can influence a filesystem path. Ids this app mints
/// (`m-…`, `att-…`, `up-…`, seed ids) all satisfy this.
pub(crate) fn is_safe_path_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && !id.starts_with('.')
        && !id.ends_with('.')
        && !id.contains("..")
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

/// Strip CR/LF and other control characters from a value destined for a
/// mail header (subject, display name), collapsing them to single spaces.
pub(crate) fn strip_header_controls(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut prev_space = false;
    for ch in value.chars() {
        // Bidi overrides/isolates and zero-width format chars are
        // display-spoofing tools in From/Reply-To names (U+202E can
        // visually reorder an address); treat them like controls.
        if ch.is_control()
            || matches!(ch, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{2064}' | '\u{2066}'..='\u{2069}' | '\u{feff}')
        {
            if !prev_space && !out.is_empty() {
                out.push(' ');
                prev_space = true;
            }
        } else {
            out.push(ch);
            prev_space = ch == ' ';
        }
    }
    out.trim().to_string()
}

#[derive(Debug, Error)]
pub enum StoreError {
    #[error("找不到郵件")]
    EmailNotFound,
    #[error("找不到附件")]
    AttachmentNotFound,
    #[error("找不到討論串")]
    ThreadNotFound,
    #[error("輸入無效：{0}")]
    Invalid(String),
    /// State conflict (HTTP 409 semantics): e.g. a draft that was already
    /// claimed/consumed by another send.
    #[error("狀態衝突：{0}")]
    Conflict(String),
    #[error("OnlyOffice：{0}")]
    Office(#[from] OfficeError),
    #[error("檔案錯誤：{0}")]
    Io(#[from] std::io::Error),
    #[error("資料錯誤：{0}")]
    Serde(#[from] serde_json::Error),
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ThreadQuery {
    pub folder: Option<String>,
    pub label: Option<String>,
    pub q: Option<String>,
    pub view: Option<String>,
    pub sort: Option<String>,
    /// Optional inbox category filter (`primary`, `updates`, `social`).
    pub category: Option<String>,
    /// Page size for the paged list API (clamped to 1..=500, default 100).
    pub limit: Option<usize>,
    /// Opaque cursor from a previous page's `next_cursor`.
    pub cursor: Option<String>,
    /// Random-access offset (used when jumping deep into a huge list).
    pub offset: Option<usize>,
    /// Display mode: absent/`thread` groups messages into
    /// conversations (the historical behaviour); `single` lists every
    /// matching message as its own row (row id = email id,
    /// `message_count` = 1). Unknown values are rejected by the paged
    /// list, bulk-query and the HTTP layer instead of silently
    /// widening or regrouping the result.
    pub mode: Option<String>,
}

impl ThreadQuery {
    /// True when rows are individual messages, not conversations.
    pub fn single_mode(&self) -> bool {
        self.mode.as_deref() == Some("single")
    }

    /// Reject a typo'd display mode rather than guessing.
    pub fn validate_mode(&self) -> Result<(), StoreError> {
        match self.mode.as_deref() {
            None | Some("thread") | Some("single") => Ok(()),
            Some(other) => Err(StoreError::Invalid(format!(
                "不支援的顯示方式：{other}（可用 thread 或 single）"
            ))),
        }
    }
}

/// Bulk action applied server-side to every message matching a list query,
/// so e.g. "mark all read" covers the whole filtered set, not just the
/// pages the virtualized list has loaded.
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BulkQueryRequest {
    pub query: ThreadQuery,
    pub action: String,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BulkRequest {
    pub ids: Vec<String>,
    pub action: String,
    #[serde(default)]
    pub label: Option<String>,
    /// Local view id the user is acting FROM (e.g. "inbox" while
    /// browsing the inbox), when the action came from a plain folder
    /// view. One message can live in several server folders at once
    /// (mail sent to oneself is in Sent AND INBOX): a move/delete
    /// must only move the copy in the view being acted from, never
    /// the primary-folder copy the user is not looking at. `None`
    /// (search/label/starred views, API callers) falls back to the
    /// message's primary folder.
    #[serde(default)]
    pub source_folder: Option<String>,
}

#[derive(Clone, Deserialize)]
struct PersistedState {
    #[serde(default = "default_index_version")]
    version: u32,
    #[serde(default = "Utc::now")]
    seeded_at: DateTime<Utc>,
    /// `parse_index` rejects a payload missing this field (a damaged
    /// index must fall back to the backup, not load as an empty
    /// mailbox); the serde default only covers internal construction.
    #[serde(default)]
    emails: Vec<Email>,
    /// User label definitions. `None` = legacy index from before custom
    /// labels (migrate from presets + ids found on mail); `Some(vec![])`
    /// means the user deleted every label and must not be re-seeded.
    #[serde(default)]
    labels: Option<Vec<LabelDef>>,
    /// Server folders seen via IMAP LIST (for sidebar custom folders and
    /// special-use move targets). Refreshed on discovery and every sync.
    #[serde(default)]
    server_folders: Vec<ServerFolderDef>,
    /// Flag/keyword changes made locally that still have to be written
    /// back to the IMAP server (local-first; flushed on the next sync or
    /// immediately after the action when the server is reachable).
    #[serde(default)]
    pending_flag_ops: Vec<PendingFlagOp>,
    /// Whether the IMAP server accepts custom keywords for label sync:
    /// `None` = not probed yet, `Some(false)` = PERMANENTFLAGS has no
    /// `\\*` (e.g. Gmail) or a keyword STORE was rejected, so labels
    /// stay local-only. Read/star (\\Seen/\\Flagged) sync regardless.
    #[serde(default)]
    label_sync_supported: Option<bool>,
    /// One-time migration: pre-keyword-sync local read/star/label state
    /// has been pushed to the server, so server flags may now be treated
    /// as authoritative without wiping labels applied before this feature.
    #[serde(default)]
    flags_migrated: bool,
    /// Folders whose local flag state has been migration-pushed; the
    /// global `flags_migrated` flips only once every checked folder is
    /// covered, so a single-folder IDLE sync cannot mark migration done
    /// while other folders still hold unpushed local labels.
    #[serde(default)]
    flags_migrated_folders: Vec<String>,
    /// Unknown top-level fields found in index.json (e.g. written by a
    /// newer version). Preserved verbatim on persist instead of being
    /// silently dropped. `skip` + manual splice in `persist` avoids
    /// serde `flatten`, which would buffer the whole 20k-mail index.
    #[serde(skip)]
    extra: serde_json::Map<String, serde_json::Value>,
}

/// Serialize one email into the index: every field except the body.
/// `Email`'s own Serialize (used by the API) always includes
/// `bodyMd`; the index must never carry it (v2), even if a caller
/// forgot to strip an in-memory body before persisting. Keep this
/// field list in sync with `Email` — the round-trip test
/// `index_v2_excludes_body_and_round_trips_metadata` fails if a
/// field is dropped here.
struct IndexEmail<'a>(&'a Email);

impl Serialize for IndexEmail<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeMap as _;
        let e = self.0;
        let mut map = serializer.serialize_map(None)?;
        map.serialize_entry("id", &e.id)?;
        map.serialize_entry("threadId", &e.thread_id)?;
        map.serialize_entry("folder", &e.folder)?;
        map.serialize_entry("from", &e.from)?;
        map.serialize_entry("to", &e.to)?;
        map.serialize_entry("cc", &e.cc)?;
        map.serialize_entry("bcc", &e.bcc)?;
        map.serialize_entry("subject", &e.subject)?;
        map.serialize_entry("snippet", &e.snippet)?;
        map.serialize_entry("date", &e.date)?;
        if e.date_suspect {
            map.serialize_entry("dateSuspect", &true)?;
        }
        map.serialize_entry("read", &e.read)?;
        map.serialize_entry("starred", &e.starred)?;
        map.serialize_entry("important", &e.important)?;
        map.serialize_entry("labels", &e.labels)?;
        map.serialize_entry("attachments", &e.attachments)?;
        map.serialize_entry("category", &e.category)?;
        map.serialize_entry("cover", &e.cover)?;
        map.serialize_entry("messageId", &e.message_id)?;
        if e.imap_uid.is_some() {
            map.serialize_entry("imapUid", &e.imap_uid)?;
        }
        if e.uid_validity.is_some() {
            map.serialize_entry("uidValidity", &e.uid_validity)?;
        }
        if e.imap_folder.is_some() {
            map.serialize_entry("imapFolder", &e.imap_folder)?;
        }
        if !e.imap_locations.is_empty() {
            map.serialize_entry("imapLocations", &e.imap_locations)?;
        }
        if e.account_key.is_some() {
            map.serialize_entry("accountKey", &e.account_key)?;
        }
        if e.remote_deleted {
            map.serialize_entry("remoteDeleted", &true)?;
        }
        if e.raw_sha256.is_some() {
            map.serialize_entry("rawSha256", &e.raw_sha256)?;
        }
        if e.raw_size.is_some() {
            map.serialize_entry("rawSize", &e.raw_size)?;
        }
        if e.calendar.is_some() {
            map.serialize_entry("calendar", &e.calendar)?;
        }
        if e.auth.is_some() {
            map.serialize_entry("auth", &e.auth)?;
        }
        map.end()
    }
}

impl Serialize for PersistedState {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct as _;
        let mut st = serializer.serialize_struct("PersistedState", 9)?;
        st.serialize_field("version", &self.version)?;
        st.serialize_field("seeded_at", &self.seeded_at)?;
        let emails: Vec<IndexEmail<'_>> = self.emails.iter().map(IndexEmail).collect();
        st.serialize_field("emails", &emails)?;
        st.serialize_field("labels", &self.labels)?;
        st.serialize_field("server_folders", &self.server_folders)?;
        st.serialize_field("pending_flag_ops", &self.pending_flag_ops)?;
        st.serialize_field("label_sync_supported", &self.label_sync_supported)?;
        st.serialize_field("flags_migrated", &self.flags_migrated)?;
        st.serialize_field("flags_migrated_folders", &self.flags_migrated_folders)?;
        st.end()
    }
}

const KNOWN_INDEX_KEYS: &[&str] = &[
    "version", "seeded_at", "emails", "labels", "server_folders",
    "pending_flag_ops", "label_sync_supported", "flags_migrated",
    "flags_migrated_folders",
];

/// Append preserved unknown fields to a serialized JSON object just
/// before its closing brace. No-op (zero cost) when there are none.
fn splice_extra_fields(mut bytes: Vec<u8>, extra: &serde_json::Map<String, serde_json::Value>) -> Vec<u8> {
    if extra.is_empty() || bytes.last() != Some(&b'}') {
        return bytes;
    }
    bytes.pop();
    for (key, value) in extra {
        bytes.push(b',');
        bytes.extend_from_slice(serde_json::to_string(key).unwrap_or_else(|_| "\"\"".into()).as_bytes());
        bytes.push(b':');
        bytes.extend_from_slice(serde_json::to_string(value).unwrap_or_else(|_| "null".into()).as_bytes());
    }
    bytes.push(b'}');
    bytes
}

/// Fingerprint of the index file as last written/loaded by this
/// process, so `persist` does not re-read and re-parse the whole
/// old index on every mutation just to decide backup rotation.
/// A stat match (length + mtime) trusts the recorded count; a
/// stat mismatch falls back to a full parse (external edit /
/// corruption), whose count is authoritative for the empty-shell
/// / collapse guards. (This used to also SHA-256 the whole index
/// on every persist to skip that parse after a mere touch; at
/// 20k mail the hash cost more than the rest of persist combined
/// in debug builds, and the parse fallback is equally correct.)
#[derive(Clone)]
struct IndexFingerprint {
    len: u64,
    mtime_nanos: u128,
    email_count: usize,
}

fn file_mtime_nanos(path: &Path) -> Option<u128> {
    fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_nanos())
}

fn index_fingerprint(path: &Path, bytes: &[u8], email_count: usize) -> Option<IndexFingerprint> {
    Some(IndexFingerprint {
        len: bytes.len() as u64,
        mtime_nanos: file_mtime_nanos(path)?,
        email_count,
    })
}

/// Copy `src` over `dst` atomically (temp file + rename), for index
/// backup rotation without reading the file into memory.
fn copy_file_atomic(src: &Path, dst: &Path) -> std::io::Result<()> {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let parent = dst.parent().filter(|p| !p.as_os_str().is_empty());
    let file_name = dst
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "file".to_string());
    let tmp_name = format!(
        ".{file_name}.tmp-{}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, AtomicOrdering::Relaxed)
    );
    let tmp_path = match parent {
        Some(parent) => parent.join(tmp_name),
        None => PathBuf::from(tmp_name),
    };
    let result = (|| -> std::io::Result<()> {
        fs::copy(src, &tmp_path)?;
        // Write handle: sync_all on a read-only handle fails on Windows.
        let file = fs::OpenOptions::new().write(true).open(&tmp_path)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&tmp_path, dst)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp_path);
    }
    result
}

/// Rotate `src` to `dst` (the index `.bak`) via hardlink + rename,
/// falling back to a byte copy when hardlinks are unavailable
/// (cross-device, filesystem without links). The next persist
/// replaces `src` by rename, so the linked `.bak` keeps the old
/// inode/content; copying a 20k-mail index on every mutation was
/// most of persist's ~950ms. Note: editing index.json in place
/// externally would also change the `.bak` (same inode) — the app
/// itself never writes in place.
fn link_file_atomic(src: &Path, dst: &Path) -> std::io::Result<()> {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let parent = dst.parent().filter(|p| !p.as_os_str().is_empty());
    let file_name = dst
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "file".to_string());
    let tmp_name = format!(
        ".{file_name}.link-{}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, AtomicOrdering::Relaxed)
    );
    let tmp_path = match parent {
        Some(parent) => parent.join(tmp_name),
        None => PathBuf::from(tmp_name),
    };
    let result = (|| -> std::io::Result<()> {
        match fs::hard_link(src, &tmp_path) {
            Ok(()) => fs::rename(&tmp_path, dst),
            Err(_) => copy_file_atomic(src, dst),
        }
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp_path);
    }
    result
}

/// Content probe for recognising the server auto-saved twin of a
/// locally finalized Sent message when the server rewrote the
/// Message-ID (see `Store::local_sent_copy_matches`).
struct SentCopyProbe<'a> {
    from_email: &'a str,
    to: &'a [Contact],
    cc: &'a [Contact],
    subject: &'a str,
    date: DateTime<Utc>,
    snippet: &'a str,
    /// (name, size, mime)
    attachments: Vec<(String, u64, String)>,
}

/// One queued flag write-back for a single message. Flags are wire names:
/// `\\Seen`, `\\Flagged`, or keywords (`$WMA1-...`, `$label1`).
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PendingFlagOp {
    pub email_id: String,
    #[serde(default)]
    pub add: Vec<String>,
    #[serde(default)]
    pub remove: Vec<String>,
}

/// Server-side flag state for one message, fetched during sync reconcile.
#[derive(Clone, Debug)]
pub struct ServerFlagEntry {
    pub email_id: String,
    pub seen: bool,
    pub flagged: bool,
    /// Custom keywords on the server copy (system flags excluded).
    pub keywords: Vec<String>,
}

/// A keyword normalization write the sync layer should perform: the same
/// label name exists on the server with a minority color variant.
#[derive(Clone, Debug)]
pub struct KeywordNormalizeOp {
    pub email_id: String,
    pub locations: Vec<ImapLocation>,
    pub add: String,
    pub remove: String,
}

#[derive(Clone, Debug, Default)]
pub struct FlagApplyReport {
    /// Messages whose read/star/labels changed locally.
    pub changed: usize,
    pub normalize_ops: Vec<KeywordNormalizeOp>,
}

/// Queue (merge) a flag change for later server write-back. Local-only
/// mail (demo/drafts/remote-deleted, no server location) never queues;
/// keyword ops are dropped when the server is known not to support them.
fn queue_flag_op(
    state: &mut PersistedState,
    email_id: &str,
    has_locations: bool,
    remote_deleted: bool,
    add: &[String],
    remove: &[String],
) {
    if !has_locations || remote_deleted {
        return;
    }
    let keywords_supported = state.label_sync_supported != Some(false);
    let keep = |flags: &[String]| -> Vec<String> {
        flags
            .iter()
            .filter(|f| f.starts_with('\\') || keywords_supported)
            .cloned()
            .collect()
    };
    let add = keep(add);
    let remove = keep(remove);
    if add.is_empty() && remove.is_empty() {
        return;
    }
    let op = match state.pending_flag_ops.iter_mut().find(|op| op.email_id == email_id) {
        Some(op) => op,
        None => {
            state.pending_flag_ops.push(PendingFlagOp {
                email_id: email_id.to_string(),
                add: Vec::new(),
                remove: Vec::new(),
            });
            state.pending_flag_ops.last_mut().unwrap()
        }
    };
    // Flags/keywords are case-insensitive on the wire; merging must be
    // too, or add($WMA1-..) + remove($wma1-..) would both be sent.
    for flag in add {
        op.remove.retain(|f| !f.eq_ignore_ascii_case(&flag));
        if !op.add.iter().any(|f| f.eq_ignore_ascii_case(&flag)) {
            op.add.push(flag);
        }
    }
    for flag in remove {
        op.add.retain(|f| !f.eq_ignore_ascii_case(&flag));
        if !op.remove.iter().any(|f| f.eq_ignore_ascii_case(&flag)) {
            op.remove.push(flag);
        }
    }
    if op.add.is_empty() && op.remove.is_empty() {
        state.pending_flag_ops.retain(|op| op.email_id != email_id);
    }
}


/// Insert or refresh one server location on an email (keyed by folder).
fn upsert_location(email: &mut Email, folder: &str, uid: Option<u32>, uid_validity: Option<u32>) {
    if let Some(loc) = email
        .imap_locations
        .iter_mut()
        .find(|loc| folder_names_equal(&loc.folder, folder))
    {
        // A new UIDVALIDITY with no UID must not keep the old UID: the
        // pair would point at a different message.
        if uid_validity.is_some() && loc.uid_validity != uid_validity && uid.is_none() {
            loc.uid = None;
        }
        if uid.is_some() {
            loc.uid = uid;
        }
        if uid_validity.is_some() {
            loc.uid_validity = uid_validity;
        }
    } else {
        email.imap_locations.push(ImapLocation {
            folder: folder.to_string(),
            uid,
            uid_validity,
        });
    }
}

/// Local view id for a server folder, using discovered defs when available
/// and falling back to INBOX/custom mapping.
fn local_id_for_server_folder(defs: &[ServerFolderDef], server_folder: &str) -> String {
    if let Some(def) = defs.iter().find(|d| folder_names_equal(&d.name, server_folder)) {
        return def.local_id.clone();
    }
    local_folder_id(server_folder, None)
}

/// Junk/trash view a server folder belongs to, when server-side
/// deletion there should be followed by deleting the local copy
/// (Ken's compromise: junk/trash follow the server, every other
/// folder keeps the local copy flagged `remote_deleted`).
///
/// Discovered defs are authoritative: a name-guessed folder that lost
/// the special-use conflict (demoted to a custom view) must not
/// follow-delete just because its leaf is called "Junk". The name
/// guess is only a fallback when the folder was never discovered.
fn follow_delete_view(defs: &[ServerFolderDef], server_folder: &str) -> Option<String> {
    if let Some(def) = defs.iter().find(|d| folder_names_equal(&d.name, server_folder)) {
        if matches!(def.local_id.as_str(), "junk" | "trash") {
            return Some(def.local_id.clone());
        }
        return match def.special_use.as_deref() {
            Some(role @ ("junk" | "trash")) => Some(role.to_string()),
            _ => None,
        };
    }
    match guess_special_use(server_folder, None) {
        Some(role @ ("junk" | "trash")) => Some(role.to_string()),
        _ => None,
    }
}

/// Local view ids of every recorded server location of a message.
fn location_views(email: &Email, defs: &[ServerFolderDef]) -> Vec<String> {
    let mut views: Vec<String> = Vec::new();
    for loc in &email.imap_locations {
        let view = local_id_for_server_folder(defs, &loc.folder);
        if !views.contains(&view) {
            views.push(view);
        }
    }
    views
}

/// The view a move/delete action operates on for one message: the
/// caller-supplied source view when this message actually lives
/// there, otherwise its primary folder (thread actions span
/// messages that are not all in the browsed view; those keep the
/// historical primary-folder behaviour).
fn effective_source_view(
    email: &Email,
    source_folder: Option<&str>,
    defs: &[ServerFolderDef],
) -> String {
    if let Some(source) = source_folder.map(str::trim).filter(|v| !v.is_empty()) {
        if email.folder == source || location_views(email, defs).iter().any(|v| v == source) {
            return source.to_string();
        }
    }
    email.folder.clone()
}

/// Primary local folder after one location was moved to `target`.
/// The primary must represent a view the message still lives in:
/// deleting the INBOX copy of self-sent mail (locations Sent +
/// Deleted afterwards) keeps primary "sent" instead of flipping to
/// "trash", which would hide the surviving Sent copy from
/// starred/label views and offer permanent delete for it. Only
/// when no non-trash/junk location survives — or the target view
/// has no recorded location yet to represent it (new UID unknown)
/// — does the primary become the target.
fn primary_after_move(
    email: &Email,
    target: &str,
    defs: &[ServerFolderDef],
    source_view: Option<&str>,
) -> String {
    let views = location_views(email, defs);
    // A primary folder with no recorded location is a local-only
    // copy view — the locally finalized Sent copy merged with the
    // INBOX server copy on servers that do not auto-save Sent
    // (locations [INBOX], primary "sent"). Moving the acted-from
    // copy must not erase that view; only acting FROM it does.
    let keep_local_primary = !matches!(email.folder.as_str(), "trash" | "junk" | "drafts")
        && email.folder != target
        && Some(email.folder.as_str()) != source_view
        && !views.iter().any(|v| v == &email.folder);
    if keep_local_primary {
        return email.folder.clone();
    }
    if !matches!(target, "trash" | "junk") {
        return target.to_string();
    }
    if !views.iter().any(|v| v == target) {
        return target.to_string();
    }
    let surviving: Vec<&String> = views
        .iter()
        .filter(|v| !matches!(v.as_str(), "trash" | "junk"))
        .collect();
    if surviving.is_empty() {
        target.to_string()
    } else if surviving.iter().any(|v| *v == &email.folder) {
        email.folder.clone()
    } else {
        surviving[0].clone()
    }
}

/// Keep the legacy imap_uid/imap_folder mirror pointing at the
/// primary folder's location (or the first surviving location),
/// never at a copy that was just moved away.
fn refresh_location_mirror(email: &mut Email, defs: &[ServerFolderDef]) {
    let mirror = email
        .imap_locations
        .iter()
        .find(|loc| local_id_for_server_folder(defs, &loc.folder) == email.folder)
        .or_else(|| email.imap_locations.first())
        .cloned();
    match mirror {
        Some(loc) => {
            email.imap_uid = loc.uid;
            email.uid_validity = loc.uid_validity;
            email.imap_folder = Some(loc.folder);
        }
        None => {
            email.imap_uid = None;
            email.uid_validity = None;
            email.imap_folder = None;
        }
    }
}

/// Server folder name for a standard local target view, from
/// discovered defs when available (Outlook's trash is "Deleted",
/// not "Trash"), else the conventional name. Used only to record
/// a placeholder location for local-only moves; the next sync
/// upserts the real UID for that folder.
fn server_folder_name_for_view(defs: &[ServerFolderDef], view: &str) -> String {
    if view == "inbox" {
        return "INBOX".to_string();
    }
    if let Some(def) = defs.iter().find(|d| d.local_id == view) {
        return def.name.clone();
    }
    match view {
        "archive" => "Archive",
        "trash" => "Trash",
        "junk" => "Junk",
        "sent" => "Sent",
        "drafts" => "Drafts",
        other => other.strip_prefix("imap:").unwrap_or(other),
    }
    .to_string()
}

fn preset_label_defs() -> Vec<LabelDef> {
    LABELS
        .iter()
        .map(|(id, name, color)| LabelDef {
            id: id.to_string(),
            name: name.to_string(),
            color: color.to_string(),
        })
        .collect()
}

/// Merge label definitions that share a name (case-insensitive):
/// mounts are remapped to the canonical definition (a real name/color
/// beats a rebuild placeholder whose name == id), duplicates are
/// dropped, and each mail ends up mounted once. Returns true when
/// anything changed. This is the repair for label splitting after an
/// index rebuild, where the placeholder definition and the
/// keyword-decoded definition coexisted under one name.
fn merge_same_name_labels(labels: &mut Vec<LabelDef>, emails: &mut [Email]) -> bool {
    let mut canonical: HashMap<String, String> = HashMap::new();
    let mut remap: HashMap<String, String> = HashMap::new();
    for def in labels.iter() {
        let key = def.name.to_ascii_lowercase();
        match canonical.get(&key) {
            None => {
                canonical.insert(key, def.id.clone());
            }
            Some(existing_id) => {
                // Prefer the non-placeholder definition as canonical.
                let existing_is_placeholder = labels
                    .iter()
                    .find(|d| &d.id == existing_id)
                    .map(|d| d.name == d.id)
                    .unwrap_or(false);
                if existing_is_placeholder && def.name != def.id {
                    remap.insert(existing_id.clone(), def.id.clone());
                    canonical.insert(key, def.id.clone());
                } else {
                    remap.insert(def.id.clone(), existing_id.clone());
                }
            }
        }
    }
    if remap.is_empty() {
        return false;
    }
    // Resolve chains (A->B, B->C) to the final canonical id.
    let resolve = |remap: &HashMap<String, String>, mut id: String| -> String {
        let mut guard = 0;
        while let Some(next) = remap.get(&id) {
            id = next.clone();
            guard += 1;
            if guard > remap.len() {
                break;
            }
        }
        id
    };
    let remap: HashMap<String, String> = remap
        .keys()
        .map(|id| (id.clone(), resolve(&remap, id.clone())))
        .collect();
    labels.retain(|d| !remap.contains_key(&d.id));
    for email in emails.iter_mut() {
        let mut seen: HashSet<String> = HashSet::new();
        email.labels = email
            .labels
            .iter()
            .map(|id| remap.get(id).cloned().unwrap_or_else(|| id.clone()))
            .filter(|id| seen.insert(id.clone()))
            .collect();
    }
    true
}

fn label_defs(state: &PersistedState) -> &[LabelDef] {
    state.labels.as_deref().unwrap_or(&[])
}

/// Validate + normalize a label name/color pair against existing defs.
fn validate_label(
    name: &str,
    color: &str,
    existing: &[LabelDef],
    exclude_id: Option<&str>,
) -> Result<(String, String), StoreError> {
    let name = name.trim().to_string();
    if name.is_empty() {
        return Err(StoreError::Invalid("標籤名稱不能是空的".into()));
    }
    if name.chars().count() > 40 {
        return Err(StoreError::Invalid("標籤名稱太長（最多 40 個字）".into()));
    }
    if name.chars().any(|c| c.is_control()) {
        return Err(StoreError::Invalid("標籤名稱不能包含控制字元".into()));
    }
    // The name travels as an IMAP keyword ($wma1-<base32>-<rrggbb>); some
    // servers cap keyword/atom length, so reject names whose encoded form
    // would exceed a conservative 255-byte ceiling up front instead of
    // failing (or silently not syncing) at STORE time. 40 CJK chars encode
    // to ~205 bytes and stay allowed; 40 emoji (~160 UTF-8 bytes) do not.
    let keyword_len = encode_label_keyword(&name, color).len();
    if keyword_len > 255 {
        return Err(StoreError::Invalid(format!(
            "標籤名稱編碼後太長（IMAP keyword {keyword_len} bytes，上限 255），請縮短名稱"
        )));
    }
    if existing
        .iter()
        .any(|l| Some(l.id.as_str()) != exclude_id && l.name.eq_ignore_ascii_case(&name))
    {
        return Err(StoreError::Invalid(format!("已經有同名標籤「{name}」")));
    }
    let color = color.trim().to_uppercase();
    let valid_color = color.len() == 7
        && color.starts_with('#')
        && color[1..].chars().all(|c| c.is_ascii_hexdigit());
    if !valid_color {
        return Err(StoreError::Invalid("標籤顏色必須是 #RRGGBB 格式".into()));
    }
    Ok((name, color))
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RebuildReport {
    pub rebuilt: usize,
    pub skipped: usize,
    /// Filename (not full path) of the pre-rebuild index backup.
    pub backup_file: Option<String>,
    pub orphan_md: usize,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportReport {
    pub added: usize,
    pub updated: usize,
    pub skipped: usize,
}

/// Outgoing message resolved from a compose request, ready to be delivered through SMTP
/// and then committed to the Sent folder.
pub struct PreparedSend {
    pub email: Email,
    pub draft_id: Option<String>,
    pub in_reply_to: Option<String>,
}

pub struct Store {
    /// Exclusive data-directory lock (held for the Store's lifetime).
    /// A second process/instance (web server + Tauri on the same data
    /// dir) fails to open instead of silently losing each other's
    /// updates. Released by the OS on drop/process exit, so no stale
    /// lockfile cleanup is ever needed.
    _data_lock: fs::File,
    /// Draft ids claimed by an in-flight prepare_send. Claiming is atomic
    /// (check+insert under this mutex): a second prepare/finalize for the
    /// same draft conflicts instead of double-sending. Released by
    /// discard_prepared_send (SMTP failure) or finalize_send success.
    claimed_drafts: std::sync::Mutex<HashSet<String>>,
    /// Bumped whenever settings are persisted; lets the IDLE supervisor
    /// skip recomputing the watch key every second.
    settings_version: AtomicU64,
    data_dir: PathBuf,
    vault_dir: PathBuf,
    index_path: PathBuf,
    settings_path: PathBuf,
    state: RwLock<PersistedState>,
    settings: RwLock<AccountSettings>,
    /// Serializes settings read-modify-write (update vs sync-folder
    /// add/rename/remove) so concurrent writers cannot lose each
    /// other's changes or leave memory/disk disagreeing.
    settings_lock: std::sync::Mutex<()>,
    /// Bumped on every persisted mutation; invalidates the list cache.
    version: AtomicU64,
    /// Last list query's summaries, so paging through tens of thousands of
    /// threads does not regroup/resort the whole mailbox per page.
    list_cache: RwLock<Option<CachedList>>,
    /// Last index file this process wrote/loaded (see IndexFingerprint).
    index_fingerprint: std::sync::Mutex<Option<IndexFingerprint>>,
    /// Startup data-aging scan (orphan/missing files, backup load).
    vault_health: RwLock<VaultHealth>,
    /// settings.json absent at open while mail data existed.
    settings_missing_at_open: bool,
    onlyoffice: Option<OnlyOfficeConfig>,
    demo: bool,
    /// Latest OnlyOffice editor session per attachment
    /// (`email_id\u{1f}attachment_id` -> (doc_key, closed)). A callback
    /// from an older session (different doc_key), or any callback
    /// after the final save (status 2) for the same key, is a
    /// late/duplicate delivery and must not overwrite newer edits.
    /// In-memory only: after a restart the signed doc_key binding in
    /// the callback reference still applies.
    office_sessions: std::sync::Mutex<HashMap<String, (String, bool)>>,
    /// Bodies read from vault `.md` files for search, keyed by email
    /// id. Since index v2 the body lives only in the `.md`; a cold
    /// body search scans the candidate `.md` files (parallel) and
    /// caches what it read so repeat searches with different terms
    /// do not rescan the vault. Bounded: when the cap is exceeded
    /// the whole cache is dropped (simple, no LRU bookkeeping) and
    /// the next search rescans. Every `write_md` invalidates its
    /// entry, so a cached body can never outlive a body change made
    /// through this process. (External `.md` edits while running
    /// were already invisible before v2, when the index was
    /// authoritative; restart to pick them up.)
    body_cache: RwLock<BodyCache>,
}

/// In-memory body cache for search (see `Store::body_cache`).
#[derive(Default)]
struct BodyCache {
    bodies: HashMap<String, Arc<str>>,
    bytes: usize,
}

/// Cap for the search body cache. 20k typical bodies are ~40MB of
/// text; 64MiB keeps repeat searches fast without letting a huge
/// mailbox pin unbounded memory.
const BODY_CACHE_CAP_BYTES: usize = 64 * 1024 * 1024;

impl BodyCache {
    fn get(&self, id: &str) -> Option<Arc<str>> {
        self.bodies.get(id).cloned()
    }
    fn insert(&mut self, id: &str, body: Arc<str>) {
        if let Some(old) = self.bodies.insert(id.to_string(), body.clone()) {
            self.bytes = self.bytes.saturating_sub(old.len());
        }
        self.bytes += body.len();
        if self.bytes > BODY_CACHE_CAP_BYTES {
            self.bodies.clear();
            self.bytes = 0;
        }
    }
    fn invalidate(&mut self, id: &str) {
        if let Some(old) = self.bodies.remove(id) {
            self.bytes = self.bytes.saturating_sub(old.len());
        }
    }
    fn clear(&mut self) {
        self.bodies.clear();
        self.bytes = 0;
    }
}

/// Placeholder body written when a vault `.md` is missing at heal
/// time. Since index v2 the body exists only in the `.md`, so it
/// cannot be reconstructed; the placeholder makes the loss visible
/// in the reader instead of presenting an empty mail as if intact.
const MISSING_BODY_PLACEHOLDER: &str = "（此郵件的 Markdown 檔缺失，內文已遺失，無法由 index 補回。主旨與摘要仍保留；若為同步郵件，可下載 .eml 找回原文。）";

/// Drop an in-memory body before an email enters / stays in the
/// catalog state: the vault `.md` is the only body store (v2).
fn strip_body(email: &mut Email) {
    email.body_md = String::new();
    email.body_loaded = false;
}

/// Extract the body from vault `.md` text (everything after the
/// front-matter fence), mirroring `parse_vault_markdown`'s trim so
/// a body round-trips byte-identically through write/read.
fn extract_md_body(text: &str) -> Option<String> {
    extract_md_body_str(text).map(str::to_string)
}

/// Slice form of `extract_md_body` (no copy; search scans 20k
/// files and only copies bodies it caches).
fn extract_md_body_str(text: &str) -> Option<&str> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let rest = text.strip_prefix("---\n").or_else(|| text.strip_prefix("---\r\n"))?;
    let mut offset = 0usize;
    for line in rest.split_inclusive('\n') {
        let trimmed = line.trim_end_matches(['\r', '\n']);
        if trimmed == "---" {
            return Some(
                rest[offset + line.len()..]
                    .trim_start_matches(['\r', '\n'])
                    .trim_end(),
            );
        }
        offset += line.len();
    }
    None
}

impl crate::oauth::TokenPersister for Store {
    /// Atomic rotation write-back from the token manager. Only applies
    /// when the stored account still matches (email + client ID + OAuth
    /// mode); a refresh that raced an account switch/disconnect is
    /// dropped instead of resurrecting the old account's tokens.
    fn persist_oauth_tokens(
        &self,
        email: &str,
        client_id: &str,
        tokens: &crate::oauth::OAuthTokens,
        needs_relogin: bool,
    ) -> Result<(), String> {
        let _settings_guard = self.settings_lock.lock().unwrap_or_else(|e| e.into_inner());
        let mut next = self.settings();
        if !next.is_microsoft_oauth()
            || !next.email.trim().eq_ignore_ascii_case(email.trim())
            || next.microsoft_client_id.trim() != client_id.trim()
        {
            // Account switched underneath the refresh: dropping is
            // correct and not an error.
            return Ok(());
        }
        // Disconnect guard: after 解除授權 the stored refresh token is
        // empty. An in-flight refresh that started before disconnect
        // must not resurrect the grant the user just removed. (The
        // interactive-login path writes via save_microsoft_login, not
        // here, so a legitimately empty store never needs this write.)
        if !needs_relogin
            && next.microsoft_refresh_token.is_empty()
            && !tokens.refresh_token.is_empty()
        {
            return Ok(());
        }
        let presence_changed = next.microsoft_refresh_token.is_empty()
            != tokens.refresh_token.is_empty()
            || next.microsoft_needs_relogin != needs_relogin;
        next.microsoft_access_token = tokens.access_token.clone();
        next.microsoft_refresh_token = tokens.refresh_token.clone();
        next.microsoft_access_token_expires_at = tokens.expires_at;
        if let Some(account) = &tokens.account_email {
            next.microsoft_account_email = account.clone();
        }
        if needs_relogin {
            next.clear_microsoft_tokens();
        }
        next.microsoft_needs_relogin = needs_relogin;
        // Pure rotation does not bump versions (no watcher respawn);
        // losing/gaining the grant does, so IDLE stops/starts.
        self.persist_settings_inner(&next, presence_changed)
            .map_err(|err| err.to_string())
    }
}

/// Total size of a directory tree (settings 資料 page). Best-effort:
/// unreadable entries are skipped, never an error.
fn dir_size_bytes(root: &Path) -> u64 {
    let mut total: u64 = 0;
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = fs::read_dir(&dir) else { continue };
        for entry in entries.flatten() {
            let Ok(meta) = entry.metadata() else { continue };
            if meta.is_dir() {
                stack.push(entry.path());
            } else {
                total = total.saturating_add(meta.len());
            }
        }
    }
    total
}

/// Load `settings.json`. A missing file means first run (defaults). A file
/// that exists but does not parse is NEVER silently replaced by defaults
/// (that would wipe the stored password/hosts on the next save): it is
/// renamed aside to `settings.json.corrupt` (timestamped if that exists)
/// and opening fails with a clear error so the user can repair/restore it.
fn load_settings_file(path: &Path) -> Result<AccountSettings, StoreError> {
    let raw = match fs::read(path) {
        Ok(raw) => raw,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return Ok(AccountSettings::default());
        }
        Err(err) => return Err(StoreError::Io(err)),
    };
    // A syntactically valid but empty/partial settings file (`{}` from
    // a torn write or a bad restore) must not silently become default
    // settings: the next save would then overwrite the real account
    // (host, username, password) with demo defaults. The app always
    // writes every field, so missing critical keys mean damage.
    let parsed = serde_json::from_slice::<serde_json::Value>(&raw).and_then(|value| {
        let missing: Vec<&str> = ["email", "imapHost", "smtpHost"]
            .into_iter()
            .filter(|key| value.get(key).is_none())
            .collect();
        if !value.is_object() || !missing.is_empty() {
            return Err(serde::de::Error::custom(format!(
                "缺少關鍵欄位 {}",
                missing.join(", ")
            )));
        }
        // Preserve unknown fields (newer version) across saves.
        let extra: serde_json::Map<String, serde_json::Value> = value
            .as_object()
            .map(|obj| {
                obj.iter()
                    .filter(|(key, _)| !KNOWN_SETTINGS_KEYS.contains(&key.as_str()))
                    .map(|(key, v)| (key.clone(), v.clone()))
                    .collect()
            })
            .unwrap_or_default();
        serde_json::from_value::<AccountSettings>(value).map(|mut settings| {
            settings.extra = extra;
            // Microsoft tokens are DPAPI-encrypted at rest on Windows.
            // A blob that cannot be decrypted (settings.json copied from
            // another Windows user/machine, or a manual backup restored
            // elsewhere) must not brick startup: clear the tokens and
            // ask for a fresh Microsoft sign-in.
            let mut undecryptable = false;
            for field in [
                &mut settings.microsoft_refresh_token,
                &mut settings.microsoft_access_token,
            ] {
                if !field.is_empty() {
                    match crate::oauth::unprotect_secret(field) {
                        Ok(plain) => *field = plain,
                        Err(err) => {
                            eprintln!(
                                "[webmaila] 警告：Microsoft token 無法解密（{err}），已清除並需要重新登入 Microsoft"
                            );
                            undecryptable = true;
                            break;
                        }
                    }
                }
            }
            if undecryptable {
                settings.clear_microsoft_tokens();
                settings.microsoft_needs_relogin = true;
            }
            // Password is DPAPI-protected at rest on Windows (plain
            // legacy values pass through unprotect unchanged). An
            // undecryptable blob (copied from another user/machine)
            // clears the password instead of bricking startup; the
            // user re-enters it in settings.
            if !settings.password.is_empty() {
                match crate::oauth::unprotect_secret(&settings.password) {
                    Ok(plain) => settings.password = plain,
                    Err(err) => {
                        eprintln!(
                            "[webmaila] 警告：信箱密碼無法解密（{err}），已清除，請到設定重新輸入密碼"
                        );
                        settings.password.clear();
                    }
                }
            }
            settings
        })
    });
    match parsed {
        Ok(settings) => Ok(settings.normalized()),
        Err(parse_err) => {
            let mut aside = sibling_with_suffix(path, ".corrupt");
            if aside.exists() {
                aside = sibling_with_suffix(
                    path,
                    &format!(".corrupt-{}", Utc::now().timestamp()),
                );
            }
            match fs::rename(path, &aside) {
                Ok(()) => Err(StoreError::Invalid(format!(
                    "settings.json 無法解析（{parse_err}），已保留損壞檔為 {}，未覆寫任何設定；請修復或刪除該檔後重新啟動",
                    aside.display()
                ))),
                Err(rename_err) => Err(StoreError::Invalid(format!(
                    "settings.json 無法解析（{parse_err}），且無法改名保留（{rename_err}）；未覆寫原檔，請手動處理後重新啟動"
                ))),
            }
        }
    }
}

/// Parse and validate an index payload. Syntactically valid JSON is
/// not enough: `{}` or a payload missing `emails` used to load as a
/// silent empty mailbox (serde defaults), after which the next
/// persist rotated that empty state over the good `.bak`. The
/// `emails` array must be present; duplicate email ids are dropped
/// (first wins) with a loud log instead of corrupting lookups.
fn parse_index(raw: &[u8]) -> Result<PersistedState, String> {
    let value: serde_json::Value =
        serde_json::from_slice(raw).map_err(|err| err.to_string())?;
    let Some(obj) = value.as_object() else {
        return Err("不是 JSON 物件".to_string());
    };
    match obj.get("emails") {
        Some(serde_json::Value::Array(_)) => {}
        Some(_) => return Err("emails 欄位不是陣列".to_string()),
        None => return Err("缺少 emails 欄位".to_string()),
    }
    let extra: serde_json::Map<String, serde_json::Value> = obj
        .iter()
        .filter(|(key, _)| !KNOWN_INDEX_KEYS.contains(&key.as_str()))
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect();
    let mut state: PersistedState =
        serde_json::from_value(value).map_err(|err| err.to_string())?;
    state.extra = extra;
    let before = state.emails.len();
    let mut seen: HashSet<String> = HashSet::new();
    state.emails.retain(|email| seen.insert(email.id.clone()));
    // A v1 index carries authoritative bodies inline; a v2 index
    // normally has no bodyMd at all, but if one is present (hand
    // edit / mixed-version accident) keep it marked loaded so the
    // open-time migration reconciles it into the vault `.md`
    // instead of silently dropping it on the next persist.
    if state.version == INDEX_VERSION_V1 {
        for email in &mut state.emails {
            email.body_loaded = true;
        }
    } else {
        for email in &mut state.emails {
            email.body_loaded = !email.body_md.is_empty();
        }
    }
    let dropped = before - state.emails.len();
    if dropped > 0 {
        eprintln!(
            "[webmaila] index 中有 {dropped} 筆重複的 email id，已保留第一筆並忽略其餘（郵件檔案未刪除）"
        );
    }
    Ok(state)
}

/// Count Markdown mail files in the vault (`vault/mail/<folder>/*.md`).
fn vault_md_count(mail_dir: &Path) -> usize {
    let Ok(folders) = fs::read_dir(mail_dir) else {
        return 0;
    };
    folders
        .flatten()
        .filter_map(|folder| fs::read_dir(folder.path()).ok())
        .flat_map(|entries| entries.flatten())
        .filter(|entry| {
            entry
                .path()
                .extension()
                .map(|ext| ext.eq_ignore_ascii_case("md"))
                .unwrap_or(false)
        })
        .count()
}


/// Parse one vault `.md` file back into an Email for index rebuild.
/// Front matter values are JSON-quoted strings (see
/// `render_email_markdown`), contacts are `Name <email>` strings and
/// attachments a small YAML block. Missing/invalid fields degrade to
/// conservative defaults; a file without front matter, or without a
/// usable id (front matter or filename), is skipped by the caller.
fn parse_vault_markdown(path: &Path, text: &str) -> Option<Email> {
    let text = text.strip_prefix("\u{feff}").unwrap_or(text);
    let rest = text.strip_prefix("---\n").or_else(|| text.strip_prefix("---\r\n"))?;
    // Closing fence on its own line.
    let mut front = "";
    let mut body = "";
    let mut offset = 0usize;
    for line in rest.split_inclusive('\n') {
        let trimmed = line.trim_end_matches(['\r', '\n']);
        if trimmed == "---" {
            front = &rest[..offset];
            body = &rest[offset + line.len()..];
            break;
        }
        offset += line.len();
    }
    if front.is_empty() && body.is_empty() {
        return None;
    }
    let body_md = body.trim_start_matches(['\r', '\n']).trim_end().to_string();

    let mut fields: HashMap<String, String> = HashMap::new();
    let mut attachments: Vec<Attachment> = Vec::new();
    let mut in_attachments = false;
    let mut current: Option<Attachment> = None;
    for line in front.lines() {
        if let Some(stripped) = line.strip_prefix("  - ") {
            in_attachments = true;
            if let Some(att) = current.take() {
                attachments.push(att);
            }
            current = Some(Attachment {
                id: String::new(),
                name: String::new(),
                mime: String::new(),
                size: 0,
                kind: String::new(),
                office: false,
                content_id: None,
            });
            if let Some((key, value)) = stripped.split_once(": ") {
                apply_attachment_field(current.as_mut().unwrap(), key, value);
            }
            continue;
        }
        if in_attachments && line.starts_with("    ") {
            if let Some((key, value)) = line.trim().split_once(": ") {
                if let Some(att) = current.as_mut() {
                    apply_attachment_field(att, key, value);
                }
            }
            continue;
        }
        in_attachments = false;
        if let Some(att) = current.take() {
            attachments.push(att);
        }
        if let Some((key, value)) = line.split_once(": ") {
            fields.insert(key.trim().to_string(), value.trim().to_string());
        } else if let Some(key) = line.strip_suffix(':') {
            fields.insert(key.trim().to_string(), String::new());
        }
    }
    if let Some(att) = current.take() {
        attachments.push(att);
    }
    attachments.retain(|att| !att.id.is_empty() && is_safe_path_id(&att.id));

    let json_string = |key: &str| -> Option<String> {
        let raw = fields.get(key)?;
        serde_json::from_str::<String>(raw).ok().or_else(|| {
            let trimmed = raw.trim().trim_matches('"');
            if trimmed.is_empty() || trimmed == "null" {
                None
            } else {
                Some(trimmed.to_string())
            }
        })
    };
    let json_contacts = |key: &str| -> Vec<Contact> {
        let Some(raw) = fields.get(key) else { return Vec::new() };
        serde_json::from_str::<Vec<String>>(raw)
            .unwrap_or_default()
            .iter()
            .map(|s| parse_formatted_contact(s))
            .collect()
    };
    let bool_field = |key: &str| fields.get(key).map(|v| v == "true").unwrap_or(false);

    let id = json_string("id")
        .filter(|id| is_safe_path_id(id))
        .or_else(|| {
            path.file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .filter(|id| is_safe_path_id(id))
        })?;
    let thread_id = json_string("thread_id")
        .filter(|t| !t.is_empty())
        .unwrap_or_else(|| format!("t-{id}"));
    let folder = json_string("folder")
        .filter(|f| {
            matches!(f.as_str(), "inbox" | "sent" | "drafts" | "archive" | "junk" | "trash")
                || (is_custom_folder_id(f) && !f.chars().any(|c| c.is_control()))
        })
        .unwrap_or_else(|| "inbox".to_string());
    let date = json_string("date")
        .and_then(|raw| DateTime::parse_from_rfc3339(&raw).ok())
        .map(|dt| dt.with_timezone(&Utc))
        .unwrap_or_else(Utc::now);
    let labels: Vec<String> = fields
        .get("labels")
        .and_then(|raw| serde_json::from_str::<Vec<String>>(raw).ok())
        .unwrap_or_default();
    let snippet = json_string("snippet")
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| {
            if body_md.trim().is_empty() {
                "（無內文）".to_string()
            } else {
                make_snippet(body_md.trim())
            }
        });
    Some(Email {
        id,
        thread_id,
        folder,
        from: json_string("from")
            .map(|s| parse_formatted_contact(&s))
            .unwrap_or_else(|| Contact::new("未知寄件人", "unknown@localhost")),
        from_all: json_contacts("from_all"),
        reply_to: json_contacts("reply_to"),
        to: json_contacts("to"),
        cc: json_contacts("cc"),
        bcc: json_contacts("bcc"),
        subject: json_string("subject").unwrap_or_default(),
        snippet,
        date,
        date_suspect: bool_field("date_suspect"),
        read: bool_field("read"),
        starred: bool_field("starred"),
        important: bool_field("important"),
        labels,
        attachments,
        category: json_string("category").unwrap_or_else(|| "primary".to_string()),
        cover: json_string("cover"),
        message_id: json_string("message_id"),
        imap_uid: fields.get("imap_uid").and_then(|v| v.parse().ok()),
        uid_validity: fields.get("uid_validity").and_then(|v| v.parse().ok()),
        imap_folder: json_string("imap_folder"),
        imap_locations: fields
            .get("imap_locations")
            .and_then(|raw| serde_json::from_str(raw).ok())
            .unwrap_or_default(),
        account_key: json_string("account_key"),
        remote_deleted: bool_field("remote_deleted"),
        raw_sha256: json_string("raw_sha256"),
        raw_size: fields.get("raw_size").and_then(|v| v.parse().ok()),
        calendar: fields
            .get("calendar")
            .and_then(|raw| serde_json::from_str(raw).ok()),
        auth: fields.get("auth").and_then(|raw| serde_json::from_str(raw).ok()),
        body_md,
        has_html: false,
            body_loaded: true,
    })
}

fn apply_attachment_field(att: &mut Attachment, key: &str, value: &str) {
    let string_value = serde_json::from_str::<String>(value)
        .unwrap_or_else(|_| value.trim().trim_matches('"').to_string());
    match key {
        "id" => att.id = string_value,
        "name" => att.name = string_value,
        "mime" => att.mime = string_value,
        "size" => att.size = value.trim().parse().unwrap_or(0),
        "kind" => att.kind = string_value,
        "office" => att.office = value.trim() == "true",
        "content_id" => att.content_id = Some(string_value).filter(|v| !v.is_empty()),
        _ => {}
    }
}

/// Inverse of `Contact::formatted`: `Name <email>` or a bare address.
fn parse_formatted_contact(raw: &str) -> Contact {
    let raw = raw.trim();
    if let Some(open) = raw.rfind('<') {
        if raw.ends_with('>') {
            let name = raw[..open].trim().trim_matches('"').to_string();
            let email = raw[open + 1..raw.len() - 1].trim().to_string();
            return Contact::new(name, email);
        }
    }
    if raw.contains('@') {
        Contact::new("", raw.to_string())
    } else {
        Contact::new(raw.to_string(), "")
    }
}

/// Load `index.json`, falling back to `index.json.bak` (the previous good
/// persist) when the primary is missing, unparseable, structurally
/// invalid, or implausibly empty (no emails while the vault still
/// holds Markdown mail). Failing both is a loud error — never a
/// silent empty mailbox.
/// Returns (state, loaded_from_backup, primary fingerprint). The
/// fingerprint is only set when the primary itself loaded, so the
/// next persist knows the on-disk primary is the file we read; after
/// a backup load the corrupt primary must be re-examined (and never
/// rotated over the good backup).
fn load_index_file(
    path: &Path,
    vault_mail_dir: &Path,
) -> Result<(PersistedState, bool, Option<IndexFingerprint>), StoreError> {
    let bak = sibling_with_suffix(path, ".bak");
    let md_count = vault_md_count(vault_mail_dir);
    let primary_err = match fs::read(path) {
        Ok(raw) => match parse_index(&raw) {
            Ok(state) if !matches!(state.version, INDEX_VERSION_V1 | INDEX_VERSION) => {
                return Err(StoreError::Invalid(format!(
                    "index.json 版本 {} 不受支援（本程式支援版本 {INDEX_VERSION_V1}–{INDEX_VERSION}）；未改用舊備份以免回滾資料，請使用較新版程式開啟",
                    state.version
                )))
            }
            Ok(state) if state.emails.is_empty() && md_count > 0 => {
                format!(
                    "index.json 沒有任何郵件，但 Markdown 郵件庫仍有 {md_count} 個郵件檔（index 可能已損壞或被截斷）"
                )
            }
            Ok(state) => {
                let fingerprint = index_fingerprint(path, &raw, state.emails.len());
                return Ok((state, false, fingerprint));
            }
            Err(err) => format!("index.json 無法解析：{err}"),
        },
        Err(err) => format!("index.json 無法讀取：{err}"),
    };
    match fs::read(&bak) {
        Ok(raw) => match parse_index(&raw) {
            Ok(state) if matches!(state.version, INDEX_VERSION_V1 | INDEX_VERSION) => {
                if state.emails.is_empty() && md_count > 0 {
                    return Err(StoreError::Invalid(format!(
                        "{primary_err}；備份 index.json.bak 也沒有任何郵件。郵件庫未被清空，請修復或還原 index.json 後重新啟動"
                    )));
                }
                eprintln!("[webmaila] {primary_err}；已改用備份 {} 載入", bak.display());
                Ok((state, true, None))
            }
            Ok(state) => Err(StoreError::Invalid(format!(
                "{primary_err}；備份 index.json.bak 版本 {} 不受支援。郵件庫未被清空，請修復或還原 index.json 後重新啟動",
                state.version
            ))),
            Err(bak_err) => Err(StoreError::Invalid(format!(
                "{primary_err}；備份 index.json.bak 也無法解析：{bak_err}。郵件庫未被清空，請修復或還原 index.json 後重新啟動"
            ))),
        },
        Err(_) => Err(StoreError::Invalid(format!(
            "{primary_err}，且沒有可用的 index.json.bak 備份。郵件庫未被清空，請修復或還原 index.json 後重新啟動"
        ))),
    }
}

impl Store {
    /// Open (or create + seed) the Markdown mail vault inside `data_dir`.
    pub fn open(data_dir: impl AsRef<Path>, onlyoffice: Option<OnlyOfficeConfig>, demo: bool) -> Result<Self, StoreError> {
        let data_dir = data_dir.as_ref().to_path_buf();
        fs::create_dir_all(&data_dir)?;
        // Exclusive lock before touching anything: two instances on one
        // data dir used to interleave index writes and silently lose
        // updates. `try_lock` is std (flock / LockFileEx) and the OS
        // releases it when the holder drops or dies.
        let lock_path = data_dir.join(".webmaila.lock");
        let mut lock_file = fs::OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(false)
            .open(&lock_path)?;
        match lock_file.try_lock() {
            Ok(()) => {}
            Err(fs::TryLockError::WouldBlock) => {
                return Err(StoreError::Invalid(format!(
                    "data 目錄 {} 已被另一個 WebMailA 實例使用（web 服務與桌面版不能共用同一 data 目錄）；請先關閉另一個實例，或改用不同的 data 目錄",
                    data_dir.display()
                )));
            }
            Err(fs::TryLockError::Error(err)) => return Err(StoreError::Io(err)),
        }
        {
            use std::io::Seek as _;
            let _ = lock_file.set_len(0);
            let _ = lock_file.seek(std::io::SeekFrom::Start(0));
            let _ = writeln!(lock_file, "{}", std::process::id());
        }
        let vault_dir = data_dir.join("vault");
        for folder in ["inbox", "sent", "drafts", "archive", "junk", "trash"] {
            fs::create_dir_all(vault_dir.join("mail").join(folder))?;
        }
        fs::create_dir_all(vault_dir.join("attachments"))?;
        let index_path = data_dir.join("index.json");
        let settings_path = data_dir.join("settings.json");
        let settings_missing_at_open = !settings_path.exists()
            && (index_path.exists()
                || sibling_with_suffix(&index_path, ".bak").exists()
                || vault_md_count(&vault_dir.join("mail")) > 0);
        if settings_missing_at_open {
            eprintln!("[webmaila] 警告：找不到 settings.json，但郵件庫已存在；以預設帳號設定啟動（不會同步），請重新填寫帳號設定或還原 settings.json");
        }
        let loaded_settings = load_settings_file(&settings_path)?;

        let store = Self {
            _data_lock: lock_file,
            claimed_drafts: std::sync::Mutex::new(HashSet::new()),
            settings_version: AtomicU64::new(0),
            data_dir,
            vault_dir,
            index_path,
            settings_path,
            state: RwLock::new(PersistedState { version: INDEX_VERSION, seeded_at: Utc::now(), emails: vec![], labels: None, server_folders: Vec::new(), pending_flag_ops: Vec::new(), label_sync_supported: None, flags_migrated: false, flags_migrated_folders: Vec::new(), extra: serde_json::Map::new() }),
            settings: RwLock::new(loaded_settings),
            settings_lock: std::sync::Mutex::new(()),
            version: AtomicU64::new(0),
            list_cache: RwLock::new(None),
            index_fingerprint: std::sync::Mutex::new(None),
            vault_health: RwLock::new(VaultHealth::default()),
            settings_missing_at_open,
            onlyoffice,
            demo,
            office_sessions: std::sync::Mutex::new(HashMap::new()),
            body_cache: RwLock::new(BodyCache::default()),
        };

        // Disaster recovery opt-in: rebuild the index from vault .md
        // front matter when the index (and backup) cannot be loaded.
        // Explicit env flag only; normal startup still refuses loudly.
        let rebuild_requested = std::env::var("WEBMAIL_REBUILD_INDEX")
            .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
            .unwrap_or(false);
        let vault_mail_dir = store.vault_dir.join("mail");
        if store.index_path.exists() || sibling_with_suffix(&store.index_path, ".bak").exists() {
            match load_index_file(&store.index_path, &vault_mail_dir) {
                Ok((persisted, from_backup, fingerprint)) => {
                    *store.index_fingerprint.lock().unwrap() = fingerprint;
                    *store.state.write().unwrap() = persisted;
                    // v1 -> v2 (bodies out of the index) must run
                    // before any other migration persists: those
                    // persists already write the v2 format, and
                    // bodies must be secured in the vault `.md`
                    // files before the index stops carrying them.
                    store.migrate_index_v2()?;
                    store.migrate_labels()?;
                    store.migrate_locations()?;
                    store.migrate_account_key()?;
                    store.migrate_auth_raw()?;
                    let healed = store.heal_markdown_files()?;
                    store.refresh_vault_health(healed, from_backup);
                }
                Err(err) if rebuild_requested && vault_md_count(&vault_mail_dir) > 0 => {
                    eprintln!("[webmaila] index 無法載入（{err}）；WEBMAIL_REBUILD_INDEX 已設定，改由 vault .md 重建 index");
                    let report = store.rebuild_index_from_vault(true)?;
                    eprintln!(
                        "[webmaila] index 重建完成：{} 封（略過 {} 個無法解析的 .md）",
                        report.rebuilt, report.skipped
                    );
                }
                Err(err) => return Err(err),
            }
        } else if store.settings_path.exists()
            || store.data_dir.join("sync-state.json").exists()
            || vault_md_count(&vault_mail_dir) > 0
        {
            if rebuild_requested && vault_md_count(&vault_mail_dir) > 0 {
                eprintln!("[webmaila] 找不到 index.json；WEBMAIL_REBUILD_INDEX 已設定，改由 vault .md 重建 index");
                let report = store.rebuild_index_from_vault(true)?;
                eprintln!(
                    "[webmaila] index 重建完成：{} 封（略過 {} 個無法解析的 .md）",
                    report.rebuilt, report.skipped
                );
            } else {
                // Settings/sync state/vault exist but the index is
                // gone: this was a real account, seeding demo mail
                // would bury it.
                return Err(StoreError::Invalid(
                    "找不到 index.json，但 settings.json、sync-state.json 或 Markdown 郵件庫已存在；為避免示範資料覆寫真實郵件，已停止啟動。請還原 index.json（或其 .bak），或以 WEBMAIL_REBUILD_INDEX=1 由 vault 重建 index，或確認要重置後手動清空 data 目錄".to_string(),
                ));
            }
        } else {
            store.seed_initial()?;
            store.refresh_vault_health(0, false);
        }
        store.heal_rewritten_sent_duplicates()?;
        // Staged compose uploads that were never sent/drafted would
        // otherwise accumulate forever. Only files older than 7 days
        // AND unreferenced by any mail (attachment id or inline
        // /api/uploads/<id> body reference, drafts included) go.
        let cleaned = store.cleanup_stale_uploads(std::time::Duration::from_secs(7 * 24 * 3600));
        if cleaned > 0 {
            eprintln!("[webmaila] 已清理 {cleaned} 個超過 7 天且未被任何郵件/草稿引用的暫存上傳檔");
        }
        Ok(store)
    }

    fn seed_initial(&self) -> Result<(), StoreError> {
        let now = Utc::now();
        let output = build_seed(now);
        for file in &output.files {
            let abs = self.vault_dir.join(&file.rel_path);
            if let Some(parent) = abs.parent() {
                fs::create_dir_all(parent)?;
            }
            write_atomic(&abs, &file.bytes)?;
        }
        for email in &output.emails {
            self.write_md(email)?;
        }
        let mut seeded_emails = output.emails;
        for email in &mut seeded_emails {
            strip_body(email);
        }
        let persisted = PersistedState { version: INDEX_VERSION, seeded_at: now, emails: seeded_emails, labels: Some(preset_label_defs()), server_folders: Vec::new(), pending_flag_ops: Vec::new(), label_sync_supported: None, flags_migrated: false, flags_migrated_folders: Vec::new(), extra: serde_json::Map::new() };
        self.persist(&persisted)?;
        *self.state.write().unwrap() = persisted;
        Ok(())
    }

    /// Legacy indexes have no label definitions: seed the presets and adopt
    /// any unknown label ids already present on mail (name = id) so nothing
    /// the user applied before custom labels existed is lost.
    fn migrate_labels(&self) -> Result<(), StoreError> {
        let mut state = self.state.write().unwrap();
        if state.labels.is_some() {
            return Ok(());
        }
        let mut defs = preset_label_defs();
        for email in &state.emails {
            for id in &email.labels {
                if !defs.iter().any(|d| &d.id == id) {
                    defs.push(LabelDef {
                        id: id.clone(),
                        name: id.clone(),
                        color: "#1E5B48".to_string(),
                    });
                }
            }
        }
        state.labels = Some(defs);
        self.persist_locked(&state)
    }

    /// Mail synced before multi-folder support recorded only
    /// imap_uid/imap_folder; backfill the locations list so moves and
    /// flag/label write-back cover those messages too.
    fn migrate_locations(&self) -> Result<(), StoreError> {
        let mut state = self.state.write().unwrap();
        let mut changed = false;
        for email in state.emails.iter_mut() {
            if email.imap_locations.is_empty() {
                if let (Some(uid), Some(folder)) = (email.imap_uid, email.imap_folder.clone()) {
                    email.imap_locations.push(ImapLocation {
                        folder,
                        uid: Some(uid),
                        uid_validity: email.uid_validity,
                    });
                    changed = true;
                }
            }
        }
        if changed {
            self.persist_locked(&state)?;
        }
        Ok(())
    }

    /// One-time backfill: mail synced before `account_key` existed gets
    /// stamped with the currently configured account (only when settings
    /// are configured and the message looks synced), so a later account
    /// switch can tell whose mail this is. Persisted once; later opens
    /// find nothing to do.
    fn migrate_account_key(&self) -> Result<(), StoreError> {
        let settings = self.settings.read().unwrap().clone();
        if !settings.imap_configured() {
            return Ok(());
        }
        let key = settings.account_key();
        let mut state = self.state.write().unwrap();
        let snapshot = state.clone();
        let mut changed: Vec<Email> = Vec::new();
        for email in state.emails.iter_mut() {
            if email.account_key.is_none()
                && (!email.imap_locations.is_empty() || email.message_id.is_some())
            {
                email.account_key = Some(key.clone());
                changed.push(email.clone());
            }
        }
        if changed.is_empty() {
            return Ok(());
        }
        let result = (|| -> Result<(), StoreError> {
            for email in &changed {
                self.write_md(email)?;
            }
            self.persist_locked(&state)
        })();
        if result.is_err() {
            *state = snapshot;
        }
        result
    }

    /// Backfill authentication methods that the old parser swallowed
    /// when Authentication-Results started directly with a method
    /// (no authserv-id). Only the already-stored raw header text is
    /// re-parsed; no server mail is touched, and existing verdicts
    /// are never overwritten. Writes happen only when a method is
    /// actually filled (metadata-only `.md` rewrite preserves body).
    fn migrate_auth_raw(&self) -> Result<(), StoreError> {
        let mut state = self.state.write().unwrap();
        let snapshot = state.clone();
        let mut changed: Vec<Email> = Vec::new();
        for email in state.emails.iter_mut() {
            if let Some(auth) = email.auth.as_mut() {
                if backfill_auth_from_raw(auth) {
                    changed.push(email.clone());
                }
            }
        }
        if changed.is_empty() {
            return Ok(());
        }
        let result = (|| -> Result<(), StoreError> {
            for email in &changed {
                self.write_md(email)?;
            }
            self.persist_locked(&state)
        })();
        if result.is_err() {
            *state = snapshot;
        } else {
            eprintln!(
                "[webmaila] 已由既有 Authentication-Results 原文回填 {} 封郵件的驗證結果",
                changed.len()
            );
        }
        result
    }

    /// Heal duplicates created before the rewritten-Message-ID
    /// dedup existed: a locally finalized Sent copy plus its
    /// server auto-saved twin (different Message-ID, locations in
    /// Sent and possibly INBOX) sitting side by side in Sent, with
    /// the INBOX location hidden behind the twin's Sent primary
    /// folder. Merge the twin into the local copy (keeping the
    /// original Markdown body, Bcc and thread; adopting the server
    /// Message-ID, locations and raw hash), then remove the twin's
    /// local record/files. Server mail is never touched.
    /// Best-effort: a failure logs and leaves both copies as-is
    /// rather than blocking startup.
    fn heal_rewritten_sent_duplicates(&self) -> Result<(), StoreError> {
        let account_email = self.settings.read().unwrap().email.clone();
        if account_email.trim().is_empty() {
            return Ok(());
        }
        let mut state = self.state.write().unwrap();
        // Pair each local-only Sent copy with its closest synced
        // twin; each twin is claimed once.
        let mut used_server: HashSet<String> = HashSet::new();
        let mut pairs: Vec<(String, String)> = Vec::new();
        for local in state.emails.iter().filter(|e| {
            e.folder == "sent" && e.imap_locations.is_empty() && e.raw_sha256.is_none()
        }) {
            let best = state
                .emails
                .iter()
                .filter(|server| {
                    server.id != local.id
                        && !server.imap_locations.is_empty()
                        && !server.remote_deleted
                        && !used_server.contains(&server.id)
                })
                .filter(|server| {
                    let probe = Self::sent_copy_probe(
                        &server.from.email,
                        &server.to,
                        &server.cc,
                        &server.subject,
                        server.date,
                        &server.snippet,
                        server
                            .attachments
                            .iter()
                            .map(|a| (a.name.clone(), a.size, a.mime.clone()))
                            .collect(),
                    );
                    Self::local_sent_copy_matches(local, &probe, &account_email, true)
                })
                .min_by_key(|server| (server.date - local.date).num_seconds().abs());
            if let Some(server) = best {
                used_server.insert(server.id.clone());
                pairs.push((local.id.clone(), server.id.clone()));
            }
        }
        if pairs.is_empty() {
            return Ok(());
        }
        let snapshot = state.clone();
        let mut removed: Vec<Email> = Vec::new();
        let result = (|| -> Result<(), StoreError> {
            for (local_id, server_id) in &pairs {
                let Some(server) = state.emails.iter().find(|e| &e.id == server_id).cloned()
                else {
                    continue;
                };
                let Some(local_snapshot) =
                    state.emails.iter().find(|e| &e.id == local_id).cloned()
                else {
                    continue;
                };
                // Copy files the local copy lacks (extra .eml/.ics
                // part, HTML sidecar) before removing the twin.
                let mut extra_atts: Vec<Attachment> = Vec::new();
                for att in &server.attachments {
                    let present = local_snapshot
                        .attachments
                        .iter()
                        .any(|a| a.name == att.name && a.size == att.size);
                    if present {
                        continue;
                    }
                    let src = self.attachment_path(&server, att);
                    let dst = self.attachment_path(&local_snapshot, att);
                    if let Some(parent) = dst.parent() {
                        fs::create_dir_all(parent)?;
                    }
                    fs::copy(&src, &dst)?;
                    extra_atts.push(att.clone());
                }
                let server_html = self.html_path(&server.id);
                let local_html = self.html_path(&local_snapshot.id);
                if server_html.exists() && !local_html.exists() {
                    if let Some(parent) = local_html.parent() {
                        fs::create_dir_all(parent)?;
                    }
                    fs::copy(&server_html, &local_html)?;
                }
                let local_thread = local_snapshot.thread_id.clone();
                let server_thread = server.thread_id.clone();
                let mut thread_changed: Vec<Email> = Vec::new();
                for email in state.emails.iter_mut() {
                    if email.id == *local_id {
                        if server.message_id.is_some() {
                            email.message_id = server.message_id.clone();
                        }
                        email.imap_locations = server.imap_locations.clone();
                        email.imap_uid = server.imap_uid;
                        email.uid_validity = server.uid_validity;
                        email.imap_folder = server.imap_folder.clone();
                        email.raw_sha256 = server.raw_sha256.clone();
                        email.raw_size = server.raw_size;
                        if email.account_key.is_none() {
                            email.account_key = server.account_key.clone();
                        }
                        email.read = email.read && server.read;
                        email.starred = email.starred || server.starred;
                        email.important = email.important || server.important;
                        for label in &server.labels {
                            if !email.labels.contains(label) {
                                email.labels.push(label.clone());
                            }
                        }
                        if email.bcc.is_empty() {
                            email.bcc = server.bcc.clone();
                        }
                        if email.reply_to.is_empty() {
                            email.reply_to = server.reply_to.clone();
                        }
                        if email.from_all.len() < server.from_all.len() {
                            email.from_all = server.from_all.clone();
                        }
                        if email.calendar.is_none() {
                            email.calendar = server.calendar.clone();
                        }
                        if email.auth.is_none() {
                            email.auth = server.auth.clone();
                        }
                        email.has_html = email.has_html || server.has_html || local_html.exists();
                        email.attachments.extend(extra_atts.iter().cloned());
                    } else if email.id != *server_id && email.thread_id == server_thread {
                        // Replies that threaded onto the twin join
                        // the surviving copy's conversation.
                        email.thread_id = local_thread.clone();
                        thread_changed.push(email.clone());
                    }
                }
                for op in state.pending_flag_ops.iter_mut() {
                    if &op.email_id == server_id {
                        op.email_id = local_id.clone();
                    }
                }
                state.emails.retain(|e| &e.id != server_id);
                removed.push(server);
                if let Some(local) = state.emails.iter().find(|e| &e.id == local_id).cloned() {
                    self.write_md(&local)?;
                }
                for email in &thread_changed {
                    self.write_md(email)?;
                }
            }
            self.persist_locked(&state)
        })();
        match result {
            Ok(()) => {
                let count = removed.len();
                drop(state);
                for email in &removed {
                    self.remove_email_files(email);
                }
                eprintln!(
                    "[webmaila] 已合併 {count} 封伺服器改寫 Message-ID 造成的已寄出重複副本（伺服器郵件未動）"
                );
                Ok(())
            }
            Err(err) => {
                *state = snapshot;
                eprintln!("[webmaila] 合併已寄出重複副本失敗，保留原狀：{err}");
                Ok(())
            }
        }
    }

    fn label_info(state: &PersistedState, def: &LabelDef) -> LabelInfo {
        let mut all_threads: HashSet<&str> = HashSet::new();
        let mut unread_threads: HashSet<&str> = HashSet::new();
        let mut email_total = 0u64;
        let mut email_unread = 0u64;
        for email in state
            .emails
            .iter()
            .filter(|e| e.folder != "trash" && e.folder != "junk" && e.labels.iter().any(|l| l == &def.id))
        {
            all_threads.insert(email.thread_id.as_str());
            email_total += 1;
            if !email.read {
                unread_threads.insert(email.thread_id.as_str());
                email_unread += 1;
            }
        }
        LabelInfo {
            id: def.id.clone(),
            name: def.name.clone(),
            color: def.color.clone(),
            total: all_threads.len() as u64,
            unread: unread_threads.len() as u64,
            email_total,
            email_unread,
            sync_error: None,
        }
    }

    pub fn create_label(&self, req: LabelRequest) -> Result<LabelInfo, StoreError> {
        let mut state = self.state.write().unwrap();
        let snapshot = state.clone();
        let result = (|| -> Result<_, StoreError> {
        let existing = label_defs(&state).to_vec();
        let (name, color) = validate_label(&req.name, &req.color, &existing, None)?;
        let def = LabelDef { id: new_id("lbl"), name, color };
        state.labels.get_or_insert_with(Vec::new).push(def.clone());
        let info = Self::label_info(&state, &def);
        self.persist_locked(&state)?;
        Ok(info)
        })();
        if result.is_err() {
            // Persist/write failed: memory must not diverge from disk,
            // or a later unrelated persist would resurrect this change.
            *state = snapshot;
        }
        result
    }

    /// Rename / recolor. Emails reference the stable id, so no mail file is
    /// rewritten; only the definition changes. On the server the keyword
    /// encodes name+color, so every mounted message gets a queued
    /// old-keyword -> new-keyword rewrite (batched by UID set at flush).
    pub fn update_label(&self, id: &str, req: LabelRequest) -> Result<LabelInfo, StoreError> {
        let mut state = self.state.write().unwrap();
        let snapshot = state.clone();
        let result = (|| -> Result<_, StoreError> {
        let existing = label_defs(&state).to_vec();
        let old = existing
            .iter()
            .find(|l| l.id == id)
            .cloned()
            .ok_or_else(|| StoreError::Invalid("找不到這個標籤".into()))?;
        let (name, color) = validate_label(&req.name, &req.color, &existing, Some(id))?;
        if old.name != name || old.color != color {
            let old_kw = encode_label_keyword(&old.name, &old.color);
            let new_kw = encode_label_keyword(&name, &color);
            let mut remove = vec![old_kw];
            // Renaming a Thunderbird-imported label must also drop the
            // $labelN keyword, or sync would resurrect the old name.
            if let Some(tb) = thunderbird_keyword_for_name(&old.name) {
                if !old.name.eq_ignore_ascii_case(&name) {
                    remove.push(tb.to_string());
                }
            }
            let mounted: Vec<Email> = state
                .emails
                .iter()
                .filter(|e| e.labels.iter().any(|l| l == id))
                .cloned()
                .collect();
            for email in &mounted {
                queue_flag_op(&mut state, &email.id, !email.imap_locations.is_empty(), email.remote_deleted, std::slice::from_ref(&new_kw), &remove);
            }
        }
        let defs = state.labels.get_or_insert_with(Vec::new);
        let def = defs.iter_mut().find(|l| l.id == id).unwrap();
        def.name = name;
        def.color = color;
        let def = def.clone();
        let info = Self::label_info(&state, &def);
        self.persist_locked(&state)?;
        Ok(info)
        })();
        if result.is_err() {
            // Persist/write failed: memory must not diverge from disk,
            // or a later unrelated persist would resurrect this change.
            *state = snapshot;
        }
        result
    }

    /// Delete a label definition and strip it from every message. Mail is
    /// never deleted; affected counts let the UI explain the impact.
    pub fn delete_label(&self, id: &str) -> Result<LabelDeleteResult, StoreError> {
        let mut state = self.state.write().unwrap();
        let snapshot = state.clone();
        let result = (|| -> Result<_, StoreError> {
        let deleted_def = label_defs(&state).iter().find(|l| l.id == id).cloned();
        let defs = state.labels.get_or_insert_with(Vec::new);
        let before = defs.len();
        defs.retain(|l| l.id != id);
        if defs.len() == before {
            return Err(StoreError::Invalid("找不到這個標籤".into()));
        }
        let mut affected_emails = 0usize;
        let mut affected_threads: HashSet<String> = HashSet::new();
        let mut touched: Vec<Email> = Vec::new();
        for email in state.emails.iter_mut() {
            let n = email.labels.len();
            email.labels.retain(|l| l != id);
            if email.labels.len() != n {
                affected_emails += 1;
                affected_threads.insert(email.thread_id.clone());
                touched.push(email.clone());
            }
        }
        for email in &touched {
            self.write_md(email)?;
        }
        // Remove the keyword from the server copies too, or the next sync
        // would rebuild the label from the surviving keywords.
        if let Some(def) = &deleted_def {
            let mut remove = vec![encode_label_keyword(&def.name, &def.color)];
            if let Some(tb) = thunderbird_keyword_for_name(&def.name) {
                remove.push(tb.to_string());
            }
            for email in &touched {
                queue_flag_op(&mut state, &email.id, !email.imap_locations.is_empty(), email.remote_deleted, &[], &remove);
            }
        }
        self.persist_locked(&state)?;
        Ok(LabelDeleteResult {
            id: id.to_string(),
            affected_emails,
            affected_threads: affected_threads.len(),
            sync_error: None,
        })
        })();
        if result.is_err() {
            // Persist/write failed: memory must not diverge from disk,
            // or a later unrelated persist would resurrect this change.
            *state = snapshot;
        }
        result
    }

    /// One-time index v1 -> v2 migration: bodies move out of
    /// `index.json` into the vault `.md` files (where they already
    /// are for every normally-written mail), then the index is
    /// rewritten without them.
    ///
    /// Safety order, so any failure leaves the v1 index untouched
    /// and the migration simply retries on next open:
    /// 1. Back up the current index (and `.bak`) to
    ///    `index.json.pre-v2-<ts>` before changing anything.
    /// 2. For every mail whose body came from the index, make sure
    ///    its `.md` exists and carries exactly that body (the v1
    ///    index is authoritative; a missing/stale `.md` is
    ///    rewritten from it). These rewrites need no fsync: until
    ///    step 3 succeeds the v1 index still holds every body.
    /// 3. Strip bodies in memory and persist the v2 index
    ///    (atomic write + fsync; `.bak` rotation keeps the v1
    ///    index as the previous generation).
    /// Rollback after a successful migration: restore
    /// `index.json.pre-v2-<ts>` (v1, bodies inline) and use an old
    /// build, or keep the new build — it re-migrates. An old build
    /// pointed at a v2 index refuses to open it (version check)
    /// rather than reading empty bodies.
    fn migrate_index_v2(&self) -> Result<(), StoreError> {
        let needs_migration = {
            let state = self.state.read().unwrap();
            state.version == INDEX_VERSION_V1
                || state.emails.iter().any(|e| e.body_loaded)
        };
        if !needs_migration {
            return Ok(());
        }
        // 1. Pre-migration backup of index + .bak (whichever exist).
        let stamp = Utc::now().timestamp();
        for (src, suffix) in [
            (self.index_path.clone(), format!(".pre-v2-{stamp}")),
            (
                sibling_with_suffix(&self.index_path, ".bak"),
                format!(".pre-v2-{stamp}.bak"),
            ),
        ] {
            if src.exists() {
                let dst = sibling_with_suffix(&self.index_path, &suffix);
                copy_file_atomic(&src, &dst).map_err(|err| {
                    StoreError::Invalid(format!(
                        "index v2 遷移前備份失敗（{} -> {}：{err}），已取消遷移，資料未變更",
                        src.display(),
                        dst.display()
                    ))
                })?;
                eprintln!("[webmaila] index v2 遷移前備份：{}", dst.display());
            }
        }
        // 2. Secure every index-carried body in its vault `.md`.
        let loaded: Vec<Email> = {
            let state = self.state.read().unwrap();
            state
                .emails
                .iter()
                .filter(|e| e.body_loaded)
                .cloned()
                .collect()
        };
        let total = loaded.len();
        let mut rewritten = 0usize;
        if total > 0 {
            let workers = std::thread::available_parallelism()
                .map(|n| n.get())
                .unwrap_or(4)
                .clamp(1, 8)
                .min(total);
            let chunk = total.div_ceil(workers);
            let results: Vec<Result<usize, StoreError>> = std::thread::scope(|scope| {
                let handles: Vec<_> = loaded
                    .chunks(chunk)
                    .map(|batch| {
                        scope.spawn(move || {
                            let mut count = 0usize;
                            for email in batch {
                                let path = self.md_path(email);
                                let current = fs::read_to_string(&path)
                                    .ok()
                                    .and_then(|text| extract_md_body(&text));
                                if current.as_deref() != Some(email.body_md.trim()) {
                                    self.write_md_heal(email)?;
                                    count += 1;
                                }
                            }
                            Ok::<usize, StoreError>(count)
                        })
                    })
                    .collect();
                handles
                    .into_iter()
                    .map(|h| {
                        h.join().unwrap_or_else(|_| {
                            Err(StoreError::Invalid(
                                "index v2 遷移的工作執行緒異常結束，已取消遷移（v1 index 未變更）".into(),
                            ))
                        })
                    })
                    .collect()
            });
            for result in results {
                rewritten += result?;
            }
        }
        // 3. Strip bodies, fill any missing snippet from the body
        //    while it is still here, persist as v2.
        let mut state = self.state.write().unwrap();
        for email in &mut state.emails {
            if email.snippet.trim().is_empty() && email.body_loaded && !email.body_md.trim().is_empty() {
                email.snippet = make_snippet(email.body_md.trim());
            }
            strip_body(email);
        }
        state.version = INDEX_VERSION;
        self.persist_locked(&state)?;
        self.body_cache.write().unwrap().clear();
        eprintln!(
            "[webmaila] index 已遷移至 v{INDEX_VERSION}：{total} 封內文改存 vault .md（補寫 {rewritten} 個 .md），index 不再含 bodyMd"
        );
        Ok(())
    }

    /// Make sure every catalogued email still has its `.md` file on
    /// disk. Returns how many were missing, so the startup scan can
    /// surface it instead of healing silently. Since index v2 the
    /// body lives only in the `.md`: a missing file's body is lost,
    /// so the rewritten file carries a visible placeholder (subject
    /// / snippet / metadata from the index are preserved) and vault
    /// health warns loudly. A mail whose body is still loaded in
    /// memory (migration/rebuild paths) heals with its real body.
    fn heal_markdown_files(&self) -> Result<usize, StoreError> {
        let state = self.state.read().unwrap();
        let mut missing = Vec::new();
        for email in &state.emails {
            if !self.md_path(email).exists() {
                let mut placeholder = email.clone();
                if !placeholder.body_loaded {
                    placeholder.body_md = MISSING_BODY_PLACEHOLDER.to_string();
                    placeholder.body_loaded = true;
                }
                missing.push(placeholder);
            }
        }
        drop(state);
        let healed = missing.len();
        if healed == 0 {
            return Ok(0);
        }
        // Parallel, fsync-free rewrites: durability per file is
        // unnecessary (a crash re-heals next start), and 20k
        // sequential fsyncs took ~170s of startup. Workers are
        // capped; first error wins.
        let workers = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(4)
            .clamp(1, 8)
            .min(healed);
        let chunk = healed.div_ceil(workers);
        let results: Vec<Result<(), StoreError>> = std::thread::scope(|scope| {
            let handles: Vec<_> = missing
                .chunks(chunk)
                .map(|batch| {
                    scope.spawn(move || {
                        for email in batch {
                            self.write_md_heal(email)?;
                        }
                        Ok::<(), StoreError>(())
                    })
                })
                .collect();
            handles
                .into_iter()
                .map(|h| h.join().unwrap_or_else(|_| Err(StoreError::Invalid("補回 .md 的工作執行緒異常結束".into()))))
                .collect()
        });
        for result in results {
            result?;
        }
        Ok(healed)
    }

    pub fn vault_health(&self) -> VaultHealth {
        let mut health = self.vault_health.read().unwrap().clone();
        // Once the user re-enters account settings the startup
        // warning has served its purpose; do not nag until restart.
        if health.settings_missing && self.settings.read().unwrap().imap_configured() {
            health.settings_missing = false;
            health.refresh_warnings();
        }
        health
    }

    /// Startup data-aging scan: orphan `.md` files (on disk, not in
    /// the index), attachments listed but missing. Two-level directory
    /// walks into sets, then set lookups — no per-file stat storm.
    fn refresh_vault_health(&self, missing_md_healed: usize, index_from_backup: bool) {
        let (expected_md, expected_attachments) = {
            let state = self.state.read().unwrap();
            let mut md = HashSet::with_capacity(state.emails.len());
            let mut attachments = Vec::new();
            for email in &state.emails {
                md.insert(Self::md_rel_path(email));
                for att in &email.attachments {
                    let path = self.attachment_path(email, att);
                    if let Ok(rel) = path.strip_prefix(&self.vault_dir) {
                        attachments.push(rel.to_string_lossy().replace('\\', "/"));
                    }
                }
            }
            (md, attachments)
        };
        let mut actual_md: HashSet<String> = HashSet::new();
        let mail_dir = self.vault_dir.join("mail");
        if let Ok(folders) = fs::read_dir(&mail_dir) {
            for folder in folders.flatten() {
                let Ok(entries) = fs::read_dir(folder.path()) else { continue };
                for entry in entries.flatten() {
                    let path = entry.path();
                    if path.extension().map(|e| e.eq_ignore_ascii_case("md")).unwrap_or(false) {
                        if let Ok(rel) = path.strip_prefix(&self.vault_dir) {
                            actual_md.insert(rel.to_string_lossy().replace('\\', "/"));
                        }
                    }
                }
            }
        }
        let orphan_md = actual_md.difference(&expected_md).count();
        let mut actual_attachments: HashSet<String> = HashSet::new();
        let attachments_dir = self.vault_dir.join("attachments");
        if let Ok(dirs) = fs::read_dir(&attachments_dir) {
            for dir in dirs.flatten() {
                let Ok(entries) = fs::read_dir(dir.path()) else { continue };
                for entry in entries.flatten() {
                    if let Ok(rel) = entry.path().strip_prefix(&self.vault_dir) {
                        actual_attachments.insert(rel.to_string_lossy().replace('\\', "/"));
                    }
                }
            }
        }
        let missing_attachments = expected_attachments
            .iter()
            .filter(|rel| !actual_attachments.contains(*rel))
            .count();
        let mut health = VaultHealth {
            orphan_md,
            missing_md_healed,
            missing_attachments,
            index_from_backup,
            settings_missing: self.settings_missing_at_open,
            warnings: Vec::new(),
        };
        health.refresh_warnings();
        for warning in &health.warnings {
            eprintln!("[webmaila] 郵件庫警告：{warning}");
        }
        *self.vault_health.write().unwrap() = health;
    }

    /// Rebuild the index from vault `.md` front matter. The `.md`
    /// files are app-generated output (not meant for external
    /// editing), but they carry nearly every index field, so this is
    /// the recovery path when index.json + .bak are both unusable.
    /// Conservative rules: unparseable files are skipped and counted,
    /// missing fields get safe defaults, duplicate ids keep the
    /// first, label definitions/server folders/pending ops from the
    /// current in-memory state are preserved (unknown label ids get a
    /// name=id definition), and the current index file is backed up
    /// to `index.json.pre-rebuild-<ts>` before anything is replaced.
    /// Refuses to replace a non-empty mailbox with zero rebuilt mail.
    pub fn rebuild_index_from_vault(&self, force: bool) -> Result<RebuildReport, StoreError> {
        // Scan + parse outside the state lock.
        let mail_dir = self.vault_dir.join("mail");
        let mut paths: Vec<PathBuf> = Vec::new();
        if let Ok(folders) = fs::read_dir(&mail_dir) {
            for folder in folders.flatten() {
                let Ok(entries) = fs::read_dir(folder.path()) else { continue };
                for entry in entries.flatten() {
                    let path = entry.path();
                    if path.extension().map(|e| e.eq_ignore_ascii_case("md")).unwrap_or(false) {
                        paths.push(path);
                    }
                }
            }
        }
        paths.sort();
        let mut emails: Vec<Email> = Vec::new();
        let mut seen_ids: HashSet<String> = HashSet::new();
        let mut skipped = 0usize;
        for path in &paths {
            let Ok(text) = fs::read_to_string(path) else {
                skipped += 1;
                continue;
            };
            match parse_vault_markdown(path, &text) {
                Some(email) if seen_ids.insert(email.id.clone()) => emails.push(email),
                _ => skipped += 1,
            }
        }
        emails.sort_by(|a, b| a.date.cmp(&b.date).then_with(|| a.id.cmp(&b.id)));

        let mut state = self.state.write().unwrap();
        if emails.is_empty() && !state.emails.is_empty() {
            return Err(StoreError::Invalid(
                "vault 中沒有可解析的 .md 郵件，已取消重建（現有 index 未變更）".into(),
            ));
        }
        if !force && state.emails.len() > 20 && emails.len() * 2 < state.emails.len() {
            return Err(StoreError::Invalid(format!(
                "重建結果只有 {} 封，遠少於現有 {} 封，已取消（確認要重建請帶 confirm）",
                emails.len(),
                state.emails.len()
            )));
        }
        // Back up the current index file before replacing it. If it
        // cannot even be read, rename it aside instead of destroying.
        let mut backup_file: Option<String> = None;
        if self.index_path.exists() {
            let stamp = Utc::now().timestamp();
            let backup_path = sibling_with_suffix(&self.index_path, &format!(".pre-rebuild-{stamp}"));
            match fs::read(&self.index_path) {
                Ok(raw) => write_atomic(&backup_path, &raw)?,
                Err(_) => fs::rename(&self.index_path, &backup_path)?,
            }
            backup_file = backup_path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned());
        }
        let mut labels = state.labels.clone().unwrap_or_else(preset_label_defs);
        for email in &emails {
            for id in &email.labels {
                if !labels.iter().any(|d| &d.id == id) {
                    labels.push(LabelDef {
                        id: id.clone(),
                        name: id.clone(),
                        color: "#1E5B48".to_string(),
                    });
                }
            }
        }
        // A preserved real definition and a rebuild placeholder can
        // share a name; merge before persisting so the sidebar never
        // shows the split pair.
        let mut emails = emails;
        merge_same_name_labels(&mut labels, &mut emails);
        // Bodies stay in the vault `.md` files they were parsed
        // from; the rebuilt index (v2) must not carry them.
        for email in &mut emails {
            if email.snippet.trim().is_empty() && !email.body_md.trim().is_empty() {
                email.snippet = make_snippet(email.body_md.trim());
            }
            strip_body(email);
        }
        let next = PersistedState {
            version: INDEX_VERSION,
            seeded_at: state.seeded_at,
            emails,
            labels: Some(labels),
            server_folders: state.server_folders.clone(),
            pending_flag_ops: state.pending_flag_ops.clone(),
            label_sync_supported: state.label_sync_supported,
            flags_migrated: state.flags_migrated,
            flags_migrated_folders: state.flags_migrated_folders.clone(),
            extra: state.extra.clone(),
        };
        let rebuilt = next.emails.len();
        self.persist(&next)?;
        *state = next;
        self.body_cache.write().unwrap().clear();
        drop(state);
        // Rebuilt state must go through the same migrations as a
        // normally loaded index (label defs, location backfill,
        // account stamping); skipping them left rebuilt mail without
        // locations/account keys until some later repair.
        self.migrate_labels()?;
        self.migrate_locations()?;
        self.migrate_account_key()?;
        self.migrate_auth_raw()?;
        let healed = self.heal_markdown_files()?;
        self.refresh_vault_health(healed, false);
        Ok(RebuildReport {
            rebuilt,
            skipped,
            backup_file,
            orphan_md: self.vault_health().orphan_md,
        })
    }

    /// Oldest IMAP UID held locally for a server folder (legacy
    /// sync-state without oldest_uid derives its window edge here).
    pub fn oldest_local_uid(
        &self,
        folder: &str,
        uid_validity: Option<u32>,
        account_key: &str,
    ) -> Option<u32> {
        let state = self.state.read().unwrap();
        state
            .emails
            .iter()
            // Locations from a previous account (same folder name) or a
            // previous UIDVALIDITY must not define this account's
            // covered window: a stray old UID would suppress backfill
            // forever. Legacy mail without account/validity stamps is
            // still counted.
            .filter(|e| {
                e.account_key
                    .as_deref()
                    .map(|k| k == account_key)
                    .unwrap_or(true)
            })
            .flat_map(|e| e.imap_locations.iter())
            .filter(|loc| crate::model::folder_names_equal(&loc.folder, folder))
            .filter(|loc| match (loc.uid_validity, uid_validity) {
                (Some(saved), Some(current)) => saved == current,
                _ => true,
            })
            .filter_map(|loc| loc.uid)
            .min()
    }

    pub fn data_dir(&self) -> &Path {
        &self.data_dir
    }

    pub fn vault_dir(&self) -> &Path {
        &self.vault_dir
    }

    pub fn onlyoffice(&self) -> Option<OnlyOfficeConfig> {
        self.onlyoffice.clone()
    }

    pub fn onlyoffice_enabled(&self) -> bool {
        self.onlyoffice.is_some()
    }

    // ------------------------------------------------------------------
    // Account settings (IMAP / SMTP)
    // ------------------------------------------------------------------
    pub fn settings(&self) -> AccountSettings {
        self.settings.read().unwrap().clone()
    }

    /// Monotonic counter bumped on every persisted settings change.
    pub fn settings_version(&self) -> u64 {
        self.settings_version.load(AtomicOrdering::Relaxed)
    }

    pub fn public_settings(&self) -> PublicSettings {
        let mut public = PublicSettings::from(&*self.settings.read().unwrap());
        public.vault_path = self.vault_dir.display().to_string();
        public.storage_bytes = dir_size_bytes(&self.data_dir);
        public
    }

    fn public_from(&self, settings: &AccountSettings) -> PublicSettings {
        let mut public = PublicSettings::from(settings);
        public.vault_path = self.vault_dir.display().to_string();
        public.storage_bytes = dir_size_bytes(&self.data_dir);
        public
    }

    pub fn account_contact(&self) -> Contact {
        let s = self.settings.read().unwrap();
        Contact::new(strip_header_controls(&s.display_name()), s.email.clone())
    }

    /// Own address lowercased, read once for hot loops (bootstrap /
    /// summarize) instead of taking the settings lock per contact.
    fn own_email_lower(&self) -> String {
        self.settings.read().unwrap().email.trim().to_lowercase()
    }

    /// Merge a settings form submission with the stored secret and validate the result.
    pub fn merge_settings_update(&self, update: &SettingsUpdate) -> Result<AccountSettings, StoreError> {
        let current = self.settings.read().unwrap();
        let next = current.apply_update(update).map_err(StoreError::Invalid)?;
        next.validate().map_err(StoreError::Invalid)?;
        Ok(next)
    }

    pub fn update_settings(&self, update: &SettingsUpdate) -> Result<PublicSettings, StoreError> {
        let _settings_guard = self.settings_lock.lock().unwrap_or_else(|e| e.into_inner());
        let next = self.merge_settings_update(update)?;
        {
            let current = self.settings.read().unwrap();
            let account_changed = !current.imap_host.eq_ignore_ascii_case(&next.imap_host)
                || current.imap_port != next.imap_port
                || current.imap_security != next.imap_security
                || current.login_username() != next.login_username();
            drop(current);
            if account_changed {
                // Queued flag ops belong to the old account's messages;
                // never replay them against a different server.
                let mut state = self.state.write().unwrap();
                state.pending_flag_ops.clear();
                state.label_sync_supported = None;
                state.flags_migrated = false;
                state.flags_migrated_folders.clear();
                self.persist_locked(&state)?;
            }
        }
        self.persist_settings(&next)?;
        Ok(self.public_from(&next))
    }

    fn persist_settings(&self, next: &AccountSettings) -> Result<(), StoreError> {
        self.persist_settings_inner(next, true)
    }

    /// `bump_version=false` for pure OAuth token rotation: the account
    /// did not change, so the IDLE supervisor must not respawn watchers
    /// and the UI must not refetch on every hourly refresh.
    fn persist_settings_inner(
        &self,
        next: &AccountSettings,
        bump_version: bool,
    ) -> Result<(), StoreError> {
        // Encrypt Microsoft tokens at rest (DPAPI on Windows); the
        // in-memory settings keep the plain values. Any copy or manual
        // backup of settings.json therefore carries only the encrypted
        // blob on Windows (useless to another user/machine); on other
        // platforms tokens are plain text like the password, so treat
        // settings.json copies as secrets.
        let mut at_rest = next.clone();
        // Mail password gets the same at-rest protection as OAuth
        // tokens (DPAPI on Windows; plain on other platforms where
        // settings.json is chmod 600 — the UI says so explicitly).
        at_rest.password = crate::oauth::protect_secret(&at_rest.password);
        at_rest.microsoft_refresh_token =
            crate::oauth::protect_secret(&at_rest.microsoft_refresh_token);
        at_rest.microsoft_access_token =
            crate::oauth::protect_secret(&at_rest.microsoft_access_token);
        let bytes = splice_extra_fields(serde_json::to_vec_pretty(&at_rest)?, &next.extra);
        write_atomic(&self.settings_path, &bytes)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&self.settings_path, fs::Permissions::from_mode(0o600));
        }
        *self.settings.write().unwrap() = next.clone();
        if bump_version {
            self.version.fetch_add(1, AtomicOrdering::Relaxed);
            self.settings_version.fetch_add(1, AtomicOrdering::Relaxed);
        }
        Ok(())
    }

    /// Persist a completed Microsoft sign-in (candidate settings already
    /// carry the verified account, hosts and tokens). Refuses when the
    /// stored account changed underneath the browser flow.
    pub fn save_microsoft_login(
        &self,
        candidate: &AccountSettings,
    ) -> Result<PublicSettings, StoreError> {
        let _settings_guard = self.settings_lock.lock().unwrap_or_else(|e| e.into_inner());
        let current = self.settings();
        if !current.email.trim().eq_ignore_ascii_case(candidate.email.trim())
            || current.microsoft_client_id.trim() != candidate.microsoft_client_id.trim()
        {
            return Err(StoreError::Conflict(
                "帳號設定在 Microsoft 登入期間已變更，未儲存授權，請重新登入".to_string(),
            ));
        }
        let mut next = candidate.clone();
        next.extra = current.extra.clone();
        next = next.normalized();
        next.validate().map_err(StoreError::Invalid)?;
        self.persist_settings(&next)?;
        Ok(self.public_from(&next))
    }

    /// Clear stored Microsoft tokens (disconnect). Local only: Microsoft
    /// offers no token-revocation endpoint for personal accounts, so the
    /// UI tells the user to also revoke consent on the Microsoft
    /// account page.
    pub fn clear_microsoft_tokens(&self) -> Result<PublicSettings, StoreError> {
        let _settings_guard = self.settings_lock.lock().unwrap_or_else(|e| e.into_inner());
        let mut next = self.settings();
        next.clear_microsoft_tokens();
        next.microsoft_needs_relogin = false;
        self.persist_settings(&next)?;
        Ok(self.public_from(&next))
    }

    /// Add a server folder (wire name) to the sync checklist. Returns true
    /// when it was newly added. Legacy empty checklist is materialized
    /// first so adding one folder does not silently drop the others.
    pub fn add_sync_folder(&self, wire_name: &str) -> Result<bool, StoreError> {
        let _settings_guard = self.settings_lock.lock().unwrap_or_else(|e| e.into_inner());
        let mut next = self.settings();
        let current = next.sync_folders();
        if current.iter().any(|f| folder_names_equal(f, wire_name)) {
            if next.imap_folders.is_empty() {
                next.imap_folders = current;
                self.persist_settings(&next.normalized())?;
            }
            return Ok(false);
        }
        next.imap_folders = current;
        next.imap_folders.push(wire_name.to_string());
        self.persist_settings(&next.normalized())?;
        Ok(true)
    }

    /// Rewrite sync-checklist entries under a renamed folder prefix
    /// (display paths; entries may be wire or display form).
    pub fn rename_sync_folder_prefix(
        &self,
        old_display: &str,
        new_display: &str,
        delimiter: &str,
    ) -> Result<(), StoreError> {
        let _settings_guard = self.settings_lock.lock().unwrap_or_else(|e| e.into_inner());
        let mut next = self.settings();
        let mut changed = false;
        let entries: Vec<String> = next
            .sync_folders()
            .iter()
            .map(|entry| {
                let display = decode_modified_utf7(entry);
                match rewrite_path_prefix(&display, old_display, new_display, delimiter) {
                    Some(rewritten) => {
                        changed = true;
                        encode_modified_utf7(&rewritten)
                    }
                    None => entry.clone(),
                }
            })
            .collect();
        if changed || next.imap_folders.is_empty() {
            next.imap_folders = entries;
            self.persist_settings(&next.normalized())?;
        }
        Ok(())
    }

    /// Drop sync-checklist entries inside a deleted folder subtree.
    pub fn remove_sync_folder_subtree(
        &self,
        display_path: &str,
        delimiter: &str,
    ) -> Result<(), StoreError> {
        let _settings_guard = self.settings_lock.lock().unwrap_or_else(|e| e.into_inner());
        let mut next = self.settings();
        let entries: Vec<String> = next
            .sync_folders()
            .into_iter()
            .filter(|entry| {
                !path_is_in_subtree(&decode_modified_utf7(entry), display_path, delimiter)
            })
            .collect();
        next.imap_folders = entries;
        self.persist_settings(&next.normalized())
    }

    // ------------------------------------------------------------------
    // Markdown vault helpers
    // ------------------------------------------------------------------
    fn md_rel_path(email: &Email) -> String {
        // Custom server folder ids (`imap:<name>`) may contain characters
        // that are illegal or hierarchical in paths; store those under a
        // hashed directory. The front matter keeps the real folder id.
        // Only the six standard views map to a literal directory; custom
        // (`imap:…`) and any unexpected folder value from a damaged index
        // are hashed, so a folder string can never traverse out of the vault.
        let dir = if matches!(
            email.folder.as_str(),
            "inbox" | "sent" | "drafts" | "archive" | "junk" | "trash"
        ) {
            email.folder.clone()
        } else if is_custom_folder_id(&email.folder) {
            format!("imap-{}", short_hash(&email.folder))
        } else {
            format!("folder-{}", short_hash(&email.folder))
        };
        let file_id = if is_safe_path_id(&email.id) {
            email.id.clone()
        } else {
            format!("id-{}", short_hash(&email.id))
        };
        format!("mail/{}/{}.md", dir, file_id)
    }

    fn md_path(&self, email: &Email) -> PathBuf {
        self.vault_dir.join(Self::md_rel_path(email))
    }

    /// Load the body from the vault `.md` into `email` if it is not
    /// already loaded. Errors when the `.md` is missing/unreadable:
    /// since index v2 that file is the only body copy, and callers
    /// that would rewrite it must not silently replace the body
    /// with an empty one.
    fn load_body(&self, email: &mut Email) -> Result<(), StoreError> {
        if email.body_loaded {
            return Ok(());
        }
        if let Some(cached) = self.body_cache.read().unwrap().get(&email.id) {
            email.body_md = cached.to_string();
            email.body_loaded = true;
            return Ok(());
        }
        let path = self.md_path(email);
        let text = fs::read_to_string(&path).map_err(|err| {
            StoreError::Invalid(format!(
                "郵件 {} 的 Markdown 檔無法讀取（{}：{err}）；內文只存在該檔，已取消操作以免覆寫遺失",
                email.id,
                path.display()
            ))
        })?;
        email.body_md = extract_md_body(&text).ok_or_else(|| {
            StoreError::Invalid(format!(
                "郵件 {} 的 Markdown 檔格式損壞（找不到 front matter 結尾）：{}",
                email.id,
                path.display()
            ))
        })?;
        email.body_loaded = true;
        Ok(())
    }

    /// Read-path body load: a missing `.md` degrades to the visible
    /// placeholder instead of failing the whole thread read (the
    /// loss is already surfaced by vault health at startup).
    fn load_body_for_read(&self, email: &mut Email) {
        if let Err(err) = self.load_body(email) {
            eprintln!("[webmaila] 讀取郵件內文失敗：{err}");
            email.body_md = MISSING_BODY_PLACEHOLDER.to_string();
            email.body_loaded = true;
        }
    }

    fn write_md(&self, email: &Email) -> Result<(), StoreError> {
        let path = self.md_path(email);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        if email.body_loaded {
            write_atomic(&path, render_email_markdown(email).as_bytes())?;
        } else {
            // Metadata-only rewrite: the body is not in memory, so
            // preserve the one already in the `.md`. Refuse when
            // there is no readable `.md` to preserve from — writing
            // an empty body would mask (and cement) the loss.
            let mut with_body = email.clone();
            self.load_body(&mut with_body)?;
            write_atomic(&path, render_email_markdown(&with_body).as_bytes())?;
        }
        self.body_cache.write().unwrap().invalidate(&email.id);
        Ok(())
    }

    /// Heal-path variant: no fsync (see `write_atomic_sync`). The
    /// caller supplies the body to write (real body during v1
    /// migration, placeholder when the `.md` was missing).
    fn write_md_heal(&self, email: &Email) -> Result<(), StoreError> {
        let path = self.md_path(email);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        write_atomic_sync(&path, render_email_markdown(email).as_bytes(), false)?;
        self.body_cache.write().unwrap().invalidate(&email.id);
        Ok(())
    }


    /// Original-HTML sidecar: `vault/html/<id>.html`, beside the
    /// `.md` body (index v2 keeps bodies out of the index; the HTML
    /// likewise never enters the index or the `.md`). Chosen over
    /// eml-refetch-only so the HTML view works offline / after the
    /// server copy is gone, at the cost of one extra file per HTML
    /// mail. Old mail without a sidecar backfills on first HTML
    /// view via eml refetch (see server `email_html`).
    fn html_path(&self, email_id: &str) -> PathBuf {
        let file_id = if is_safe_path_id(email_id) {
            email_id.to_string()
        } else {
            format!("id-{}", short_hash(email_id))
        };
        self.vault_dir.join("html").join(format!("{file_id}.html"))
    }

    fn write_html_sidecar(&self, email_id: &str, html: &str) -> Result<(), StoreError> {
        let path = self.html_path(email_id);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        // Skip the rewrite when unchanged (merge re-imports).
        if fs::read_to_string(&path).map(|cur| cur == html).unwrap_or(false) {
            return Ok(());
        }
        write_atomic(&path, html.as_bytes())?;
        Ok(())
    }

    pub fn email_html(&self, email_id: &str) -> Option<String> {
        fs::read_to_string(self.html_path(email_id)).ok().filter(|h| !h.trim().is_empty())
    }

    pub fn has_html_sidecar(&self, email_id: &str) -> bool {
        self.html_path(email_id).exists()
    }

    /// Backfill from a re-fetched original (old mail imported
    /// before HTML sidecars / CID rewriting existed): store the
    /// HTML, fill attachment Content-IDs, and re-convert the
    /// Markdown body so tables/images appear. Returns the new
    /// body. Synced mail bodies are not user-editable, so
    /// re-conversion cannot clobber edits; drafts never reach here.
    pub fn backfill_html(&self, email_id: &str, msg: &IncomingMessage) -> Result<String, StoreError> {
        if let Some(html) = &msg.body_html {
            self.write_html_sidecar(email_id, html)?;
        }
        let mut state = self.state.write().unwrap();
        let email = state
            .emails
            .iter_mut()
            .find(|e| e.id == email_id)
            .ok_or(StoreError::EmailNotFound)?;
        for incoming in &msg.attachments {
            if incoming.content_id.is_none() {
                continue;
            }
            if let Some(att) = email
                .attachments
                .iter_mut()
                .find(|a| a.name == incoming.name && a.size == incoming.bytes.len() as u64)
            {
                att.content_id = incoming.content_id.clone();
            }
        }
        let cid_map: Vec<(String, String)> = email
            .attachments
            .iter()
            .filter_map(|a| a.content_id.clone().map(|cid| (cid, a.id.clone())))
            .collect();
        let body = rewrite_cid_refs(msg.body_md.trim(), email_id, &cid_map);
        email.body_md = body.clone();
        email.body_loaded = true;
        email.has_html = msg.body_html.is_some();
        email.snippet = if body.is_empty() { "（無內文）".to_string() } else { make_snippet(&body) };
        let snapshot = email.clone();
        self.write_md(&snapshot)?;
        strip_body(email);
        self.persist_locked(&state)?;
        Ok(body)
    }

    fn attachment_path(&self, email: &Email, attachment: &Attachment) -> PathBuf {
        self.attachment_path_by_name(&email.id, &attachment.id, &attachment.name)
    }

    fn attachment_path_by_name(&self, email_id: &str, attachment_id: &str, name: &str) -> PathBuf {
        let ext = attachment_file_ext(name);
        // Ids become path components; anything outside the safe-id charset
        // (e.g. `../../settings`) is hashed so it can never escape the
        // attachments directory. Legit ids are unaffected.
        let safe = |id: &str| {
            if is_safe_path_id(id) {
                id.to_string()
            } else {
                format!("id-{}", short_hash(id))
            }
        };
        self.vault_dir
            .join("attachments")
            .join(safe(email_id))
            .join(format!("{}.{}", safe(attachment_id), ext))
    }

    fn persist(&self, state: &PersistedState) -> Result<(), StoreError> {
        // Compact JSON: the index is machine-read (the .md vault is
        // the human-readable copy); pretty-printing roughly doubled
        // its size and every persist's write cost. Old pretty indexes
        // still load (JSON is JSON), and .bak rotation copies bytes.
        let bytes = splice_extra_fields(serde_json::to_vec(state)?, &state.extra);
        // Keep the previous index as index.json.bak before replacing
        // it, so a torn/corrupt primary can fall back one generation
        // (see load_index_file). Only rotate a primary that still
        // validates, and never rotate a state whose mail count has
        // implausibly collapsed over a fuller backup. Determining
        // "validates + previous count" used to re-read and re-parse
        // the whole old index on every mutation; the fingerprint of
        // the file this process last wrote/loaded answers it from
        // stat (length + mtime), with a parse fallback when the
        // file changed underneath us.
        let existing_count: Option<usize> = match fs::metadata(&self.index_path) {
            Ok(meta) => {
                let fingerprint = self.index_fingerprint.lock().unwrap().clone();
                let stat_match = fingerprint.as_ref().is_some_and(|fp| {
                    fp.len == meta.len()
                        && file_mtime_nanos(&self.index_path) == Some(fp.mtime_nanos)
                });
                if stat_match {
                    fingerprint.map(|fp| fp.email_count)
                } else {
                    match fs::read(&self.index_path) {
                        Ok(raw) => parse_index(&raw).ok().map(|existing| existing.emails.len()),
                        Err(_) => None,
                    }
                }
            }
            Err(_) => None,
        };
        if let Some(existing_count) = existing_count {
            let bak_path = sibling_with_suffix(&self.index_path, ".bak");
            let bak_count = if existing_count == 0 {
                fs::read(&bak_path)
                    .ok()
                    .and_then(|raw| parse_index(&raw).ok())
                    .map(|bak| bak.emails.len())
            } else {
                None
            };
            let collapsed = existing_count > 20 && state.emails.len() * 2 < existing_count;
            let empty_over_full =
                existing_count == 0 && bak_count.map(|n| n > 0).unwrap_or(false);
            if collapsed || empty_over_full {
                eprintln!(
                    "[webmaila] 郵件數由 {} 驟降為 {}，保留原 index.json.bak 不覆寫（若為誤刪可由備份還原）",
                    existing_count,
                    state.emails.len()
                );
            } else if let Err(err) = link_file_atomic(&self.index_path, &bak_path) {
                eprintln!("[webmaila] index 備份輪替失敗（主檔仍會寫入）：{err}");
            }
        }
        write_atomic(&self.index_path, &bytes)?;
        *self.index_fingerprint.lock().unwrap() =
            index_fingerprint(&self.index_path, &bytes, state.emails.len());
        self.version.fetch_add(1, AtomicOrdering::Relaxed);
        Ok(())
    }

    fn persist_locked(&self, state: &PersistedState) -> Result<(), StoreError> {
        self.persist(state)
    }

    fn remove_email_files(&self, email: &Email) {
        self.body_cache.write().unwrap().invalidate(&email.id);
        let md = self.md_path(email);
        let _ = fs::remove_file(md);
        let _ = fs::remove_file(self.html_path(&email.id));
        let dir = self
            .vault_dir
            .join("attachments")
            .join(if is_safe_path_id(&email.id) { email.id.clone() } else { format!("id-{}", short_hash(&email.id)) });
        if dir.exists() {
            let _ = fs::remove_dir_all(dir);
        }
    }

    fn move_email(&self, email: &mut Email, new_folder: &str) -> Result<(), StoreError> {
        // Load the body from the OLD location first: after the
        // folder change the `.md` path points at the new folder,
        // where there is nothing to preserve the body from yet.
        self.load_body(email)?;
        let old_path = self.md_path(email);
        email.folder = new_folder.to_string();
        // Write the new .md first; only then remove the old one, so a
        // failed write cannot leave the message with no .md at all.
        self.write_md(email)?;
        let new_path = self.md_path(email);
        if old_path != new_path && old_path.exists() {
            let _ = fs::remove_file(old_path);
        }
        // The body now lives in the new `.md`; do not keep it pinned
        // in the catalog state.
        strip_body(email);
        Ok(())
    }

    /// Set the primary folder (refreshing the location mirror to
    /// match) and rewrite the `.md` there, removing the old file.
    fn set_primary_and_write(
        &self,
        email: &mut Email,
        primary: &str,
        defs: &[ServerFolderDef],
    ) -> Result<(), StoreError> {
        // Load the body from the OLD path before the folder changes.
        self.load_body(email)?;
        let old_path = self.md_path(email);
        email.folder = primary.to_string();
        refresh_location_mirror(email, defs);
        self.write_md(email)?;
        let new_path = self.md_path(email);
        if old_path != new_path && old_path.exists() {
            let _ = fs::remove_file(old_path);
        }
        strip_body(email);
        Ok(())
    }

    /// Move ONE copy of a message to `target`: the copy in the view
    /// the user is acting from (`source_folder`), leaving copies in
    /// other server folders untouched. Self-sent mail deleted from
    /// the inbox loses only its INBOX location and gains a Deleted
    /// one; the Sent copy stays in Sent. Local-only mail (no server
    /// locations) just changes its primary folder. Idempotent when
    /// the source copy already lives in the target.
    fn move_email_from_view(
        &self,
        email: &mut Email,
        target: &str,
        source_folder: Option<&str>,
        defs: &[ServerFolderDef],
    ) -> Result<(), StoreError> {
        if email.imap_locations.is_empty() {
            if email.folder != target {
                self.move_email(email, target)?;
            }
            return Ok(());
        }
        let source_view = effective_source_view(email, source_folder, defs);
        if source_view == target
            && location_views(email, defs).iter().any(|v| v == target)
        {
            return Ok(());
        }
        // Drop only the source view's location (the first match;
        // duplicate locations mapping to one view are reconciled by
        // sync, and the server path likewise moves one copy).
        if let Some(pos) = email
            .imap_locations
            .iter()
            .position(|loc| local_id_for_server_folder(defs, &loc.folder) == source_view)
        {
            email.imap_locations.remove(pos);
        }
        if !location_views(email, defs).iter().any(|v| v == target) {
            let folder = server_folder_name_for_view(defs, target);
            upsert_location(email, &folder, None, None);
        }
        email.remote_deleted = false;
        let primary = primary_after_move(email, target, defs, Some(&source_view));
        self.set_primary_and_write(email, &primary, defs)
    }

    // ------------------------------------------------------------------
    // Bootstrap & catalog
    // ------------------------------------------------------------------
    pub fn bootstrap(&self) -> Bootstrap {
        let state = self.state.read().unwrap();
        let emails = &state.emails;
        let own_lower = self.own_email_lower();

        // Single pass over the mailbox for every count bootstrap
        // needs. This used to rescan all mail per folder and per
        // label (O((folders + labels) x mail): 199 folders + 120
        // labels over 20k mail was ~6.4M predicate checks per call),
        // plus a settings-lock read per contact candidate.
        #[derive(Default)]
        struct ThreadCounts<'a> {
            all: HashSet<&'a str>,
            unread: HashSet<&'a str>,
            // Message counts for single-message display mode, where
            // folder/label badges must agree with the per-message list.
            email_total: u64,
            email_unread: u64,
        }
        impl<'a> ThreadCounts<'a> {
            fn add(&mut self, email: &'a Email) {
                self.all.insert(email.thread_id.as_str());
                self.email_total += 1;
                if !email.read {
                    self.unread.insert(email.thread_id.as_str());
                    self.email_unread += 1;
                }
            }
            /// (unread, total, email_unread, email_total)
            fn tuple(&self) -> (u64, u64, u64, u64) {
                (
                    self.unread.len() as u64,
                    self.all.len() as u64,
                    self.email_unread,
                    self.email_total,
                )
            }
        }
        let mut folder_counts: HashMap<String, ThreadCounts> = HashMap::new();
        let mut starred_counts = ThreadCounts::default();
        let mut label_counts: HashMap<&str, ThreadCounts> = HashMap::new();
        let mut contact_counts: HashMap<String, (usize, Contact)> = HashMap::new();
        for email in emails {
            for view in email_view_folders(email, &state.server_folders) {
                folder_counts.entry(view).or_default().add(email);
            }
            // Visible outside trash/junk when ANY copy lives outside
            // them: self-sent mail whose INBOX copy was deleted still
            // lives in Sent and keeps its star/labels there.
            let visible = email_view_folders(email, &state.server_folders)
                .iter()
                .any(|v| v != "trash" && v != "junk");
            if visible {
                if email.starred {
                    starred_counts.add(email);
                }
                for label in &email.labels {
                    label_counts.entry(label.as_str()).or_default().add(email);
                }
                for contact in std::iter::once(&email.from)
                    .chain(email.to.iter())
                    .chain(email.cc.iter())
                {
                    if contact.email.is_empty()
                        || (!own_lower.is_empty()
                            && contact.email.eq_ignore_ascii_case(&own_lower))
                    {
                        continue;
                    }
                    let key = contact.email.to_lowercase();
                    let entry = contact_counts
                        .entry(key)
                        .or_insert_with(|| (0, contact.clone()));
                    entry.0 += 1;
                }
            }
        }
        let counts_for = |id: &str| -> (u64, u64, u64, u64) {
            folder_counts.get(id).map(|c| c.tuple()).unwrap_or((0, 0, 0, 0))
        };
        let folder_info = |id: &str, counts: (u64, u64, u64, u64)| -> FolderInfo {
            FolderInfo {
                id: id.to_string(),
                unread: counts.0,
                total: counts.1,
                email_unread: counts.2,
                email_total: counts.3,
                name: None,
                imap_name: None,
                special_use: None,
                custom: false,
                delimiter: None,
                selectable: true,
                synced: false,
            }
        };

        let mut folders = Vec::new();
        for id in ["inbox", "sent", "drafts", "archive", "junk", "trash"] {
            folders.push(folder_info(id, counts_for(id)));
            if id == "inbox" {
                folders.push(folder_info("starred", starred_counts.tuple()));
            }
        }
        // Sync selection as normalized keys (modified-UTF-7 decoded,
        // INBOX head case-insensitive): O(1) lookup per folder def
        // instead of a linear folder_names_equal scan per def.
        let sync_selected: HashSet<String> = self
            .settings
            .read()
            .unwrap()
            .sync_folders()
            .iter()
            .map(|f| crate::settings::folder_dedupe_key(f))
            .collect();
        let is_selected = |name: &str| {
            sync_selected.contains(&crate::settings::folder_dedupe_key(name))
        };
        // Attach server identity to the standard views so the UI can offer
        // "move to…", "new subfolder" and drop targets for them too.
        {
            let mut standard_defs: HashMap<&str, &ServerFolderDef> = HashMap::new();
            for def in &state.server_folders {
                if !is_custom_folder_id(&def.local_id) {
                    standard_defs.entry(def.local_id.as_str()).or_insert(def);
                }
            }
            for info in folders.iter_mut() {
                if let Some(def) = standard_defs.get(info.id.as_str()) {
                    info.imap_name = Some(def.display_name.clone());
                    info.special_use = def.special_use.clone();
                    info.delimiter = def.delimiter.clone();
                    info.selectable = def.selectable;
                    info.synced = is_selected(&def.name);
                }
            }
        }
        // Custom server folders that are selected for sync (or still hold
        // local mail), in discovery order. Ancestors of visible paths
        // are exposed too so the sidebar tree can show the hierarchy
        // even when a parent itself is not synced; sorted visible
        // paths + binary search replace the O(folders x visible) scan.
        let mut visible_paths: Vec<String> = state
            .server_folders
            .iter()
            .filter(|def| is_custom_folder_id(&def.local_id))
            .filter(|def| {
                is_selected(&def.name) || folder_counts.contains_key(def.local_id.as_str())
            })
            .map(|def| def.display_name.clone())
            .collect();
        visible_paths.sort();
        let has_visible_descendant = |prefix: &str| -> bool {
            let idx = visible_paths.partition_point(|p| p.as_str() < prefix);
            visible_paths
                .get(idx)
                .map(|p| p.starts_with(prefix))
                .unwrap_or(false)
        };
        for def in &state.server_folders {
            if !is_custom_folder_id(&def.local_id) {
                continue;
            }
            let selected = is_selected(&def.name);
            let mut info = folder_info(&def.local_id, counts_for(&def.local_id));
            let is_ancestor = match &def.delimiter {
                Some(delim) if !delim.is_empty() => {
                    has_visible_descendant(&format!("{}{}", def.display_name, delim))
                }
                _ => false,
            };
            if !selected && info.total == 0 && !is_ancestor {
                continue;
            }
            let leaf = match &def.delimiter {
                Some(delim) if !delim.is_empty() => def
                    .display_name
                    .rsplit(delim.as_str())
                    .next()
                    .unwrap_or(&def.display_name)
                    .to_string(),
                _ => def.display_name.clone(),
            };
            info.name = Some(leaf);
            info.imap_name = Some(def.display_name.clone());
            info.special_use = def.special_use.clone();
            info.custom = true;
            info.delimiter = def.delimiter.clone();
            // A parent that is not synced has no local view to open even
            // if the server would allow SELECT: tree node only.
            info.selectable = def.selectable && (selected || info.total > 0);
            info.synced = selected;
            folders.push(info);
        }

        let labels: Vec<LabelInfo> = label_defs(&state)
            .iter()
            .map(|def| {
                let (unread, total, email_unread, email_total) = label_counts
                    .get(def.id.as_str())
                    .map(|c| c.tuple())
                    .unwrap_or((0, 0, 0, 0));
                LabelInfo {
                    id: def.id.clone(),
                    name: def.name.clone(),
                    color: def.color.clone(),
                    total,
                    unread,
                    email_total,
                    email_unread,
                    sync_error: None,
                }
            })
            .collect();

        // Contacts ranked by frequency, capped at the top 200: the
        // compose/palette suggestion lists filter this client-side,
        // and shipping every correspondent of a 20k mailbox in every
        // bootstrap only slowed the sidebar refresh. Lowercase sort
        // keys are precomputed once, not per comparison.
        let mut contacts: Vec<(usize, String, Contact)> = contact_counts
            .into_values()
            .map(|(count, contact)| (count, contact.name.to_lowercase(), contact))
            .collect();
        contacts.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
        contacts.truncate(200);
        let contacts: Vec<Contact> = contacts.into_iter().map(|(_, _, c)| c).collect();

        Bootstrap {
            account: self.account_contact(),
            folders,
            labels,
            contacts,
            app: AppInfo {
                version: env!("CARGO_PKG_VERSION").to_string(),
                vault_dir: self.vault_dir.to_string_lossy().to_string(),
                onlyoffice_enabled: self.onlyoffice.is_some(),
                onlyoffice_public_url: self.onlyoffice.as_ref().map(|c| c.public_url.clone()),
                imap_configured: self.settings.read().unwrap().imap_configured(),
                smtp_configured: self.settings.read().unwrap().smtp_configured(),
                demo: self.demo,
            },
            vault_health: self.vault_health(),
        }
    }

    // ------------------------------------------------------------------
    // Thread listing & search
    // ------------------------------------------------------------------
    /// Body side of free-text search (index v2: bodies live only
    /// in vault `.md` files). Returns the positions in `emails`
    /// whose body contains every search term that missed the
    /// in-memory metadata.
    ///
    /// Cost shape: metadata/operator prefilters run first, so a
    /// search scoped by folder/tag/subject only touches those
    /// mails' bodies. A cold unscoped body search reads the
    /// candidate `.md` files in parallel and caches the bodies
    /// (bounded, see `body_cache`), so repeat searches — the
    /// common case while typing/refining — stay in memory. The
    /// list cache additionally memoizes whole query results per
    /// index version. Correctness does not depend on the cache:
    /// a cache miss reads the `.md`, a missing `.md` simply
    /// cannot match on body (its loss is already in vault health).
    #[allow(clippy::too_many_arguments)]
    fn body_search_hits(
        &self,
        emails: &[Email],
        defs: &[LabelDef],
        server_defs: &[ServerFolderDef],
        folder: &str,
        label_filter: Option<&str>,
        category_filter: Option<&str>,
        view: &str,
        search: &ParsedSearch,
    ) -> (HashSet<usize>, HashMap<usize, Arc<str>>) {
        let mut hits = HashSet::new();
        let mut bodies: HashMap<usize, Arc<str>> = HashMap::new();
        if search.terms.is_empty() || search.unknown_operator {
            return (hits, bodies);
        }
        // Candidates: pass the prefilter and have at least one term
        // that only the body can satisfy.
        struct Candidate {
            pos: usize,
            id: String,
            remaining: Vec<String>,
            body: Option<Arc<str>>,
            md_path: PathBuf,
        }
        let mut candidates: Vec<Candidate> = Vec::new();
        {
            let cache = self.body_cache.read().unwrap();
            for (pos, email) in emails.iter().enumerate() {
                if !email_prefilter_matches(email, defs, server_defs, folder, label_filter, category_filter, view, search) {
                    continue;
                }
                let remaining: Vec<String> = search
                    .terms
                    .iter()
                    .filter(|t| !search.term_matches_metadata(email, defs, t))
                    .cloned()
                    .collect();
                if remaining.is_empty() {
                    continue;
                }
                let body = if email.body_loaded {
                    Some(Arc::from(email.body_md.as_str()))
                } else {
                    cache.get(&email.id)
                };
                candidates.push(Candidate {
                    pos,
                    id: email.id.clone(),
                    remaining,
                    body,
                    md_path: self.md_path(email),
                });
            }
        }
        if candidates.is_empty() {
            return (hits, bodies);
        }
        // Read the bodies that are neither loaded nor cached.
        let to_read: Vec<usize> = candidates
            .iter()
            .enumerate()
            .filter(|(_, c)| c.body.is_none())
            .map(|(i, _)| i)
            .collect();
        if !to_read.is_empty() {
            let read_one = |idx: usize| -> (usize, Option<Arc<str>>) {
                let body = fs::read_to_string(&candidates[idx].md_path)
                    .ok()
                    .and_then(|text| extract_md_body_str(&text).map(Arc::<str>::from));
                (idx, body)
            };
            let fetched: Vec<(usize, Option<Arc<str>>)> = if to_read.len() > 64 {
                let workers = std::thread::available_parallelism()
                    .map(|n| n.get())
                    .unwrap_or(4)
                    .clamp(1, 8)
                    .min(to_read.len());
                let chunk = to_read.len().div_ceil(workers);
                std::thread::scope(|scope| {
                    let handles: Vec<_> = to_read
                        .chunks(chunk)
                        .map(|batch| {
                            scope.spawn(move || {
                                batch.iter().map(|&idx| read_one(idx)).collect::<Vec<_>>()
                            })
                        })
                        .collect();
                    handles
                        .into_iter()
                        .flat_map(|h| h.join().unwrap_or_default())
                        .collect()
                })
            } else {
                to_read.iter().map(|&idx| read_one(idx)).collect()
            };
            let mut missing = 0usize;
            {
                let mut cache = self.body_cache.write().unwrap();
                for (idx, body) in fetched {
                    match body {
                        Some(body) => {
                            cache.insert(&candidates[idx].id, body.clone());
                            candidates[idx].body = Some(body);
                        }
                        None => missing += 1,
                    }
                }
            }
            if missing > 0 {
                eprintln!(
                    "[webmaila] 搜尋內文時有 {missing} 封郵件的 .md 無法讀取，該些郵件無法以內文命中（見郵件庫警告）"
                );
            }
        }
        for candidate in candidates {
            if let Some(body) = &candidate.body {
                // Hand the loaded bodies back so search hit counting
                // does not re-read the same .md files.
                bodies.insert(candidate.pos, body.clone());
                if candidate.remaining.iter().all(|t| body_contains(body, t)) {
                    hits.insert(candidate.pos);
                }
            }
        }
        (hits, bodies)
    }

    /// Per-group search hit counts (subject / sender / body) across
    /// the messages matching the query. Bodies already loaded by
    /// `body_search_hits` are reused; matching messages whose terms
    /// all hit metadata (so their body was never read) are loaded
    /// here — through the bounded body cache, so repeat searches
    /// stay in memory. Only runs when the query has highlightable
    /// terms; a missing .md counts as zero body hits (its loss is
    /// already surfaced in vault health).
    fn search_match_counts(
        &self,
        emails: &[Email],
        groups: &HashMap<&str, Vec<(usize, &Email)>>,
        search: &ParsedSearch,
        loaded_bodies: &HashMap<usize, Arc<str>>,
    ) -> HashMap<String, SearchMatchCounts> {
        let mut out: HashMap<String, SearchMatchCounts> = HashMap::new();
        if !search.has_highlight_terms() {
            return out;
        }
        // Resolve bodies for matching messages when body terms exist.
        let mut bodies: HashMap<usize, Arc<str>> = HashMap::new();
        if !search.terms.is_empty() {
            let mut missing: Vec<(usize, String, PathBuf)> = Vec::new();
            {
                let cache = self.body_cache.read().unwrap();
                for matching in groups.values() {
                    for (pos, email) in matching {
                        if bodies.contains_key(pos) {
                            continue;
                        }
                        if let Some(body) = loaded_bodies.get(pos) {
                            bodies.insert(*pos, body.clone());
                        } else if email.body_loaded {
                            bodies.insert(*pos, Arc::from(email.body_md.as_str()));
                        } else if let Some(body) = cache.get(&email.id) {
                            bodies.insert(*pos, body);
                        } else {
                            missing.push((*pos, email.id.clone(), self.md_path(email)));
                        }
                    }
                }
            }
            if !missing.is_empty() {
                let read_one = |item: &(usize, String, PathBuf)| -> (usize, String, Option<Arc<str>>) {
                    let body = fs::read_to_string(&item.2)
                        .ok()
                        .and_then(|text| extract_md_body_str(&text).map(Arc::<str>::from));
                    (item.0, item.1.clone(), body)
                };
                let fetched: Vec<(usize, String, Option<Arc<str>>)> = if missing.len() > 64 {
                    let workers = std::thread::available_parallelism()
                        .map(|n| n.get())
                        .unwrap_or(4)
                        .clamp(1, 8)
                        .min(missing.len());
                    let chunk = missing.len().div_ceil(workers);
                    std::thread::scope(|scope| {
                        let handles: Vec<_> = missing
                            .chunks(chunk)
                            .map(|batch| {
                                scope.spawn(move || batch.iter().map(read_one).collect::<Vec<_>>())
                            })
                            .collect();
                        handles
                            .into_iter()
                            .flat_map(|h| h.join().unwrap_or_default())
                            .collect()
                    })
                } else {
                    missing.iter().map(read_one).collect()
                };
                let mut cache = self.body_cache.write().unwrap();
                for (pos, id, body) in fetched {
                    if let Some(body) = body {
                        cache.insert(&id, body.clone());
                        bodies.insert(pos, body);
                    }
                }
            }
        }
        let _ = emails;
        for (group_id, matching) in groups {
            let mut counts = SearchMatchCounts::default();
            for (pos, email) in matching {
                counts.subject += search.count_subject_hits(email);
                counts.sender += search.count_sender_hits(email);
                if let Some(body) = bodies.get(pos) {
                    counts.body += count_term_hits(
                        &normalize_search_text(&strip_md_markup(body)),
                        &search.terms,
                    );
                }
            }
            counts.total = counts.subject + counts.sender + counts.body;
            out.insert(group_id.to_string(), counts);
        }
        out
    }

    /// Group matching messages by thread (or, in single-message mode,
    /// one group per message) and sort the groups. Only lightweight
    /// sort keys are computed here; full summaries are built per page slice.
    fn sorted_groups<'a>(&self, emails: &'a [Email], defs: &[LabelDef], server_defs: &[ServerFolderDef], query: &ThreadQuery) -> Vec<ThreadGroup<'a>> {
        let single = query.single_mode();
        let folder = query.folder.as_deref().unwrap_or("inbox");
        let label_filter = query.label.as_deref().filter(|s| !s.is_empty());
        let category_filter = query
            .category
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty() && *s != "all");
        let view = query.view.as_deref().unwrap_or("all");
        let search = ParsedSearch::parse(query.q.as_deref().unwrap_or(""));

        let mut all_by_thread: HashMap<&str, Vec<&Email>> = HashMap::with_capacity(emails.len());
        for email in emails {
            all_by_thread.entry(email.thread_id.as_str()).or_default().push(email);
        }

        let (body_hits, loaded_bodies) =
            self.body_search_hits(emails, defs, server_defs, folder, label_filter, category_filter, view, &search);
        // Group key: the thread id in conversation mode, the message's
        // own id in single mode — every other rule (folder/label/view/
        // search matching, sort keys, cursor) is shared, so the two
        // modes can never disagree about which mail matches.
        let mut groups: HashMap<&str, Vec<(usize, &Email)>> = HashMap::with_capacity(emails.len());
        for (pos, email) in emails.iter().enumerate() {
            if !email_matches_query(email, defs, server_defs, folder, label_filter, category_filter, view, &search, body_hits.contains(&pos)) {
                continue;
            }
            let group_id = if single { email.id.as_str() } else { email.thread_id.as_str() };
            groups.entry(group_id).or_default().push((pos, email));
        }
        let match_counts = self.search_match_counts(emails, &groups, &search, &loaded_bodies);

        let mut out: Vec<ThreadGroup> = groups
            .into_iter()
            .filter_map(|(thread_id, matching_pairs)| {
                let matching: Vec<&Email> =
                    matching_pairs.iter().map(|(_, email)| *email).collect();
                // Whole-conversation messages feed attachment chips and
                // the message count; a single row only ever describes
                // itself, even when its conversation has more mail
                // (in this or another folder).
                let all_msgs: &[&Email] = if single {
                    &matching
                } else {
                    all_by_thread.get(thread_id)?
                };
                let display = matching.iter().max_by(|a, b| a.date.cmp(&b.date).then_with(|| a.id.cmp(&b.id)))?;
                let sender_key = if display.from.name.trim().is_empty() {
                    display.from.email.to_lowercase()
                } else {
                    display.from.name.to_lowercase()
                };
                // Attachment chips/count and cover come from the whole
                // thread; compute them here so groups stay cheap to build.
                let mut seen_att = HashSet::new();
                let mut attachments: Vec<Attachment> = Vec::new();
                let mut attachment_count = 0usize;
                for att in all_msgs.iter().flat_map(|e| e.attachments.iter()) {
                    if seen_att.insert(att.id.as_str()) {
                        attachment_count += 1;
                        if attachments.len() < 3 {
                            attachments.push(att.clone());
                        }
                    }
                }
                let unread = matching.iter().any(|e| !e.read);
                let all_count = all_msgs.len();
                Some(ThreadGroup {
                    thread_id,
                    single,
                    unread,
                    latest_date: display.date,
                    key: GroupKey {
                        date_nanos: display.date.timestamp_nanos_opt().unwrap_or(0),
                        id: thread_id.to_string(),
                        sender: sender_key,
                        unread,
                    },
                    display,
                    cover: display.cover.clone().or_else(|| matching.iter().rev().find_map(|e| e.cover.clone())),
                    has_attachments: attachment_count > 0,
                    attachments,
                    attachment_count,
                    matching,
                    all_count,
                    search_match_counts: match_counts.get(thread_id).copied(),
                })
            })
            .collect();

        let sort = query.sort.as_deref().unwrap_or("newest");
        out.sort_by(|a, b| cmp_group_keys(sort, a.key(), b.key()));
        out
    }

    fn summarize(
        &self,
        group: &ThreadGroup,
        defs: &[LabelDef],
        server_defs: &[ServerFolderDef],
        view_folder: Option<&str>,
        own_lower: &str,
    ) -> ThreadSummary {
        let matching = &group.matching;
        let display = group.display;
        let unread_count = matching.iter().filter(|e| !e.read).count();
        let starred = matching.iter().any(|e| e.starred);
        let important = matching.iter().any(|e| e.important);
        let has_attachments = group.has_attachments;
        let attachments = group.attachments.clone();
        let attachment_count = group.attachment_count;
        let mut label_set: HashSet<&str> = HashSet::new();
        for e in matching {
            for l in &e.labels {
                label_set.insert(l.as_str());
            }
        }
        // Definition order first (the order the user sees in the sidebar),
        // then any orphan ids still present on mail.
        let mut labels: Vec<String> = defs
            .iter()
            .filter(|d| label_set.contains(d.id.as_str()))
            .map(|d| d.id.clone())
            .collect();
        for l in &label_set {
            if !labels.iter().any(|x| x == l) {
                labels.push(l.to_string());
            }
        }
        let mut seen_people = HashSet::new();
        let mut participants = Vec::new();
        for e in matching {
            for c in std::iter::once(&e.from).chain(e.to.iter()) {
                if c.email.is_empty()
                    || (!own_lower.is_empty() && c.email.eq_ignore_ascii_case(own_lower))
                {
                    continue;
                }
                if seen_people.insert(c.email.to_lowercase()) {
                    participants.push(c.clone());
                }
                if participants.len() >= 4 {
                    break;
                }
            }
        }
        if participants.is_empty() {
            participants.push(display.from.clone());
        }
        let subject = if group.single {
            // A single row shows the message's own subject, Re:/Fwd:
            // prefixes included — stripping them would make rows of
            // one conversation indistinguishable.
            let own = display.subject.trim();
            if own.is_empty() { "（無主旨）".to_string() } else { own.to_string() }
        } else {
            let base = display.base_subject();
            if base.is_empty() { "（無主旨）".to_string() } else { base }
        };
        let mut email_ids: Vec<String> = matching.iter().map(|e| e.id.clone()).collect();
        email_ids.sort();
        email_ids.dedup();
        // Folder as seen from the browsed view: self-sent mail
        // listed in the inbox reports "inbox" (not its Sent
        // primary), so toolbar capabilities, quick actions and undo
        // origins all describe the copy the user is looking at.
        // Cross-folder views (all/starred/search/label) keep the
        // primary folder.
        let effective_folder = |email: &Email| -> String {
            match view_folder {
                Some(view)
                    if !matches!(view, "all" | "starred")
                        && folder_matches(email, server_defs, view) =>
                {
                    view.to_string()
                }
                _ => email.folder.clone(),
            }
        };
        let folder_by_id: std::collections::HashMap<&str, String> = matching
            .iter()
            .map(|e| (e.id.as_str(), effective_folder(e)))
            .collect();
        let email_folders: Vec<String> = email_ids
            .iter()
            .map(|id| {
                folder_by_id
                    .get(id.as_str())
                    .cloned()
                    .unwrap_or_else(|| "inbox".to_string())
            })
            .collect();
        let latest_folder = effective_folder(display);
        ThreadSummary {
            id: group.thread_id.to_string(),
            thread_id: display.thread_id.clone(),
            subject,
            latest_date: group.latest_date,
            latest_email_id: display.id.clone(),
            latest_folder,
            from: display.from.clone(),
            to: display.to.clone(),
            participants,
            snippet: display.snippet.clone(),
            message_count: group.all_count,
            unread_count,
            starred,
            important,
            has_attachments,
            labels,
            attachments,
            attachment_count,
            cover: group.cover.clone(),
            category: display.category.clone(),
            email_ids,
            email_folders,
            draft: effective_folder(display) == "drafts",
            unread: group.unread,
            search_match_counts: group.search_match_counts,
        }
    }

    /// Legacy unpaged listing (all summaries). Kept for API compatibility;
    /// the web UI uses `list_threads_page`.
    pub fn list_threads(&self, query: &ThreadQuery) -> Vec<ThreadSummary> {
        let own_lower = self.own_email_lower();
        let state = self.state.read().unwrap();
        self.sorted_groups(&state.emails, label_defs(&state), &state.server_folders, query)
            .iter()
            .map(|g| {
                self.summarize(
                    g,
                    label_defs(&state),
                    &state.server_folders,
                    query.folder.as_deref(),
                    &own_lower,
                )
            })
            .collect()
    }

    /// Paged listing for the virtualized UI: filters/search run
    /// server-side over the in-memory index; thread groups are cached
    /// per (query, version) and only the requested page slice is
    /// summarized. Cursor positions are sort-key based, so new mail
    /// inserted at the top (IDLE) does not shift later pages into
    /// duplicates or gaps. `offset` supports jumping deep into a
    /// huge list in one request.
    pub fn list_threads_page(&self, query: &ThreadQuery) -> Result<ThreadPage, StoreError> {
        query.validate_mode()?;
        let limit = query.limit.unwrap_or(100).clamp(1, 500);
        let sort = query.sort.as_deref().unwrap_or("newest").to_string();
        let mode = if query.single_mode() { "single" } else { "thread" }.to_string();
        let cursor = match &query.cursor {
            Some(raw) if !raw.is_empty() => {
                let cursor = decode_cursor(raw)?;
                if cursor.sort != sort {
                    return Err(StoreError::Invalid(
                        "cursor 與目前排序方式不符，請重新載入清單".into(),
                    ));
                }
                // Row ids differ between modes (thread id vs email id);
                // a cursor from the other mode would skip/duplicate
                // rows instead of paging the current list.
                if cursor.mode != mode {
                    return Err(StoreError::Invalid(
                        "cursor 與目前顯示方式不符，請重新載入清單".into(),
                    ));
                }
                Some(cursor)
            }
            _ => None,
        };
        // JSON tuple key: a delimiter-joined key collides when a field
        // itself contains the delimiter (sort="newest|x" vs
        // sort="newest"+category="x").
        let key = serde_json::to_string(&(
            query.folder.as_deref().unwrap_or("inbox"),
            query.label.as_deref().unwrap_or(""),
            query.q.as_deref().unwrap_or(""),
            query.view.as_deref().unwrap_or("all"),
            query.sort.as_deref().unwrap_or("newest"),
            query.category.as_deref().unwrap_or(""),
            mode.as_str(),
        ))
        .unwrap_or_default();
        let own_lower = self.own_email_lower();
        // Hold the state read lock while using cached positions: a
        // mutation (which needs the write lock and bumps the version
        // on persist) cannot shift positions underneath us.
        let state = self.state.read().unwrap();
        let version = self.version.load(AtomicOrdering::Relaxed);
        let groups: Arc<Vec<CachedGroup>> = {
            let cached = self.list_cache.read().unwrap();
            match cached.as_ref() {
                Some(cached) if cached.key == key && cached.version == version => {
                    cached.groups.clone()
                }
                _ => {
                    drop(cached);
                    let positions: HashMap<&str, usize> = state
                        .emails
                        .iter()
                        .enumerate()
                        .map(|(pos, email)| (email.id.as_str(), pos))
                        .collect();
                    let groups: Vec<CachedGroup> = self
                        .sorted_groups(&state.emails, label_defs(&state), &state.server_folders, query)
                        .into_iter()
                        .map(|group| CachedGroup {
                            key: group.key.clone(),
                            thread_id: group.thread_id.to_string(),
                            matching_positions: group
                                .matching
                                .iter()
                                .filter_map(|email| positions.get(email.id.as_str()).copied())
                                .collect(),
                            display_position: positions
                                .get(group.display.id.as_str())
                                .copied()
                                .unwrap_or(0),
                            attachments: group.attachments,
                            attachment_count: group.attachment_count,
                            has_attachments: group.has_attachments,
                            cover: group.cover,
                            all_count: group.all_count,
                            latest_date: group.latest_date,
                            unread: group.unread,
                            search_match_counts: group.search_match_counts,
                        })
                        .collect();
                    let groups = Arc::new(groups);
                    *self.list_cache.write().unwrap() = Some(CachedList {
                        key,
                        version,
                        groups: groups.clone(),
                    });
                    groups
                }
            }
        };
        let total = groups.len();
        let mut iter = groups.iter().filter(|g| match &cursor {
            Some(c) => cmp_group_keys(&sort, &g.key, &c.key) == std::cmp::Ordering::Greater,
            None => true,
        });
        let offset = query.offset.unwrap_or(0);
        let page_groups: Vec<&CachedGroup> = iter.by_ref().skip(offset).take(limit).collect();
        let has_more = iter.next().is_some();
        let next_cursor = if has_more {
            page_groups.last().map(|g| encode_cursor(&sort, &mode, &g.key))
        } else {
            None
        };
        // Summarize only the page slice.
        let defs = label_defs(&state);
        let page: Vec<ThreadSummary> = page_groups
            .iter()
            .map(|cached| {
                let matching: Vec<&Email> = cached
                    .matching_positions
                    .iter()
                    .filter_map(|pos| state.emails.get(*pos))
                    .collect();
                let display = state
                    .emails
                    .get(cached.display_position)
                    .or_else(|| matching.first().copied())
                    .unwrap_or(&state.emails[0]);
                let group = ThreadGroup {
                    thread_id: &cached.thread_id,
                    // The cache key includes the mode, so cached groups
                    // always belong to this query's display mode.
                    single: query.single_mode(),
                    matching,
                    attachments: cached.attachments.clone(),
                    attachment_count: cached.attachment_count,
                    has_attachments: cached.has_attachments,
                    cover: cached.cover.clone(),
                    all_count: cached.all_count,
                    display,
                    latest_date: cached.latest_date,
                    unread: cached.unread,
                    key: cached.key.clone(),
                    search_match_counts: cached.search_match_counts,
                };
                self.summarize(&group, defs, &state.server_folders, query.folder.as_deref(), &own_lower)
            })
            .collect();
        Ok(ThreadPage { threads: page, total, next_cursor, has_more })
    }

    /// Apply a bulk action to every message matching the list query.
    /// Restricted to read/star toggles; destructive actions stay explicit-id.
    pub fn bulk_query(&self, req: BulkQueryRequest) -> Result<BulkResult, StoreError> {
        if !matches!(req.action.as_str(), "markRead" | "markUnread" | "star" | "unstar") {
            return Err(StoreError::Invalid("bulk-query 只支援已讀/星號切換".into()));
        }
        // A typo'd view/operator must not silently widen the matched set
        // to the whole folder for a bulk mutation.
        if let Some(view) = req.query.view.as_deref() {
            if !matches!(view, "all" | "unread" | "starred" | "attachments") {
                return Err(StoreError::Invalid(format!("不支援的檢視：{view}")));
            }
        }
        // Display mode does not change which messages match, but a
        // typo'd mode must not pass silently on a mutation either.
        req.query.validate_mode()?;
        if ParsedSearch::parse(req.query.q.as_deref().unwrap_or("")).unknown_operator {
            return Err(StoreError::Invalid(
                "搜尋條件含有不支援或空值的運算子，已取消批次操作".into(),
            ));
        }
        let query = &req.query;
        let folder = query.folder.as_deref().unwrap_or("inbox");
        let label_filter = query.label.as_deref().filter(|s| !s.is_empty());
        let category_filter = query.category.as_deref().map(str::trim).filter(|s| !s.is_empty() && *s != "all");
        let view = query.view.as_deref().unwrap_or("all");
        let search = ParsedSearch::parse(query.q.as_deref().unwrap_or(""));
        // Mail synced from a previous account must not be mutated
        // local-only (its flag write-back would target the wrong
        // server); exclude it and say so instead of silently changing
        // only the local copy.
        let current_key = self.settings().account_key();
        let (ids, foreign_count): (Vec<String>, usize) = {
            let state = self.state.read().unwrap();
            let (body_hits, _) =
                self.body_search_hits(&state.emails, label_defs(&state), &state.server_folders, folder, label_filter, category_filter, view, &search);
            let mut ids = Vec::new();
            let mut foreign = 0usize;
            for (pos, email) in state.emails.iter().enumerate().filter(|(pos, e)| {
                email_matches_query(e, label_defs(&state), &state.server_folders, folder, label_filter, category_filter, view, &search, body_hits.contains(pos))
            }) {
                let _ = pos;
                if email.belongs_to_other_account(&current_key) {
                    foreign += 1;
                } else {
                    ids.push(email.id.clone());
                }
            }
            (ids, foreign)
        };
        let mut result = self.bulk(BulkRequest { ids, action: req.action, label: None, source_folder: query.folder.clone() })?;
        if foreign_count > 0 {
            result.errors.push(format!(
                "有 {foreign_count} 封郵件未變更：此信屬於其他帳號（切換帳號前的郵件），未變更；切回原帳號後再操作"
            ));
        }
        Ok(result)
    }

    pub fn get_thread(&self, thread_id: &str) -> Result<ThreadDetail, StoreError> {
        let mut messages: Vec<Email> = {
            let state = self.state.read().unwrap();
            state.emails.iter().filter(|e| e.thread_id == thread_id).cloned().collect()
        };
        if messages.is_empty() {
            return Err(StoreError::ThreadNotFound);
        }
        // Bodies live in the vault `.md` files (index v2); load
        // them for the reader. A missing `.md` degrades to the
        // visible placeholder, not a failed thread read.
        for message in &mut messages {
            self.load_body_for_read(message);
            message.has_html = self.has_html_sidecar(&message.id);
        }
        messages.sort_by(|a, b| a.date.cmp(&b.date).then_with(|| a.id.cmp(&b.id)));
        let subject = messages
            .last()
            .map(|e| e.base_subject())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "（無主旨）".to_string());
        Ok(ThreadDetail {
            id: thread_id.to_string(),
            subject,
            messages,
        })
    }

    /// Single-message detail for `mode=single`: exactly the one
    /// message, never its conversation siblings. The subject is the
    /// message's own (Re:/Fwd: kept), matching its list row.
    pub fn get_email_detail(&self, email_id: &str) -> Result<ThreadDetail, StoreError> {
        let mut message = {
            let state = self.state.read().unwrap();
            state
                .emails
                .iter()
                .find(|e| e.id == email_id)
                .cloned()
                .ok_or(StoreError::EmailNotFound)?
        };
        self.load_body_for_read(&mut message);
        message.has_html = self.has_html_sidecar(&message.id);
        let subject = {
            let own = message.subject.trim();
            if own.is_empty() { "（無主旨）".to_string() } else { own.to_string() }
        };
        Ok(ThreadDetail {
            id: email_id.to_string(),
            subject,
            messages: vec![message],
        })
    }

    pub fn email_markdown(&self, email_id: &str) -> Result<String, StoreError> {
        let mut email = {
            let state = self.state.read().unwrap();
            state
                .emails
                .iter()
                .find(|e| e.id == email_id)
                .cloned()
                .ok_or(StoreError::EmailNotFound)?
        };
        self.load_body_for_read(&mut email);
        Ok(render_email_markdown(&email))
    }

    /// One email with its body loaded from the vault `.md`
    /// (index v2 keeps bodies out of the catalog state).
    pub fn email_by_id(&self, email_id: &str) -> Result<Email, StoreError> {
        let mut email = {
            let state = self.state.read().unwrap();
            state
                .emails
                .iter()
                .find(|e| e.id == email_id)
                .cloned()
                .ok_or(StoreError::EmailNotFound)?
        };
        self.load_body_for_read(&mut email);
        email.has_html = self.has_html_sidecar(&email.id);
        Ok(email)
    }

    /// Record where an original message lives on the IMAP server (and its raw
    /// SHA-256 baseline) after a successful .eml re-fetch located it, so the
    /// next download can go straight to that UID. Goes through the normal
    /// vault write path (Markdown front matter + index).
    pub fn backfill_raw_metadata(
        &self,
        email_id: &str,
        imap_uid: Option<u32>,
        uid_validity: Option<u32>,
        imap_folder: &str,
        raw_sha256: &str,
        raw_size: u64,
    ) -> Result<(), StoreError> {
        let mut state = self.state.write().unwrap();
        let email = state
            .emails
            .iter_mut()
            .find(|e| e.id == email_id)
            .ok_or(StoreError::EmailNotFound)?;
        email.imap_uid = imap_uid;
        email.uid_validity = uid_validity;
        email.imap_folder = Some(imap_folder.to_string());
        upsert_location(email, imap_folder, imap_uid, uid_validity);
        email.remote_deleted = false;
        email.raw_sha256 = Some(raw_sha256.to_string());
        email.raw_size = Some(raw_size);
        let email = email.clone();
        self.write_md(&email)?;
        self.persist_locked(&state)?;
        Ok(())
    }

    /// Backfill calendar/auth parsed from a re-fetched original .eml into a
    /// legacy record that was imported before those fields existed. Only
    /// fills missing values; existing data is never overwritten.
    pub fn backfill_auth_calendar(
        &self,
        email_id: &str,
        calendar: Option<CalendarInvite>,
        auth: Option<AuthResults>,
    ) -> Result<(), StoreError> {
        if calendar.is_none() && auth.is_none() {
            return Ok(());
        }
        let mut state = self.state.write().unwrap();
        let email = state
            .emails
            .iter_mut()
            .find(|e| e.id == email_id)
            .ok_or(StoreError::EmailNotFound)?;
        let mut touched = false;
        if email.calendar.is_none() && calendar.is_some() {
            email.calendar = calendar;
            touched = true;
        }
        if email.auth.is_none() && auth.is_some() {
            email.auth = auth;
            touched = true;
        }
        if touched {
            let email = email.clone();
            self.write_md(&email)?;
            self.persist_locked(&state)?;
        }
        Ok(())
    }

    /// Record the local RSVP state on an invite after the reply was sent.
    pub fn mark_rsvp(&self, email_id: &str, response: &str) -> Result<Email, StoreError> {
        let partstat = match response {
            "accepted" => "ACCEPTED",
            "tentative" => "TENTATIVE",
            "declined" => "DECLINED",
            _ => return Err(StoreError::Invalid(format!("不支援的回覆：{response}"))),
        };
        let own = self.settings.read().unwrap().email.clone();
        let mut state = self.state.write().unwrap();
        let email = state
            .emails
            .iter_mut()
            .find(|e| e.id == email_id)
            .ok_or(StoreError::EmailNotFound)?;
        let invite = email
            .calendar
            .as_mut()
            .ok_or_else(|| StoreError::Invalid("這封郵件沒有行事曆邀請".to_string()))?;
        invite.rsvp = Some(response.to_string());
        for attendee in invite.attendees.iter_mut() {
            if attendee.email.eq_ignore_ascii_case(&own) {
                attendee.partstat = partstat.to_string();
            }
        }
        let mut email = email.clone();
        self.write_md(&email)?;
        self.persist_locked(&state)?;
        drop(state);
        self.load_body_for_read(&mut email);
        Ok(email)
    }

    /// Prepare an RSVP reply message (METHOD:REPLY is attached at SMTP time
    /// by the caller). Validates that this is a REQUEST invite from someone
    /// else; the reply goes to the organizer, in the same thread.
    pub fn prepare_rsvp(
        &self,
        source: &Email,
        response: &str,
        note: &str,
    ) -> Result<PreparedSend, StoreError> {
        let (verb, partstat) = match response {
            "accepted" => ("接受", "ACCEPTED"),
            "tentative" => ("暫定", "TENTATIVE"),
            "declined" => ("拒絕", "DECLINED"),
            _ => return Err(StoreError::Invalid(format!("不支援的回覆：{response}"))),
        };
        let invite = source
            .calendar
            .as_ref()
            .ok_or_else(|| StoreError::Invalid("這封郵件沒有行事曆邀請".to_string()))?;
        if !invite.method.eq_ignore_ascii_case("REQUEST") {
            return Err(StoreError::Invalid(
                "只有邀請（REQUEST）可以回覆接受/暫定/拒絕".to_string(),
            ));
        }
        if invite.status.eq_ignore_ascii_case("CANCELLED") {
            return Err(StoreError::Invalid("這場活動已取消，不需要回覆".to_string()));
        }
        if invite.superseded {
            return Err(StoreError::Invalid(
                "這封邀請已被較新的版本取代，請回覆最新一封邀請".to_string(),
            ));
        }
        if invite.uid.trim().is_empty() {
            return Err(StoreError::Invalid(
                "這封邀請缺少 UID，無法回覆".to_string(),
            ));
        }
        let Some(organizer) = invite.organizer.clone() else {
            return Err(StoreError::Invalid(
                "這封邀請缺少組織者（ORGANIZER），無法回覆".to_string(),
            ));
        };
        if !crate::settings::is_valid_email_address(organizer.email.trim()) {
            return Err(StoreError::Invalid(format!(
                "邀請組織者的電子郵件地址無效：{}",
                strip_header_controls(&organizer.email)
            )));
        }
        let own = self.settings.read().unwrap().email.clone();
        if organizer.email.eq_ignore_ascii_case(&own) {
            return Err(StoreError::Invalid(
                "你是這場活動的組織者，不需要回覆自己的邀請".to_string(),
            ));
        }
        let title = if invite.summary.trim().is_empty() {
            source.subject.clone()
        } else {
            invite.summary.clone()
        };
        let subject = strip_header_controls(&format!("{verb}：{title}"));
        let mut body = format!("我{verb}了行事曆邀請「{title}」。");
        if !invite.dtstart.is_empty() {
            body.push_str(&format!("\n時間：{}", invite.dtstart.replace('T', " ")));
            if let Some(tz) = &invite.timezone {
                body.push_str(&format!("（{tz}）"));
            }
        }
        if !invite.location.trim().is_empty() {
            body.push_str(&format!("\n地點：{}", invite.location.trim()));
        }
        let note = note.trim();
        if !note.is_empty() {
            body.push_str(&format!("\n\n{note}"));
        }
        let mut reply_invite = invite.clone();
        reply_invite.method = "REPLY".to_string();
        reply_invite.rsvp = Some(response.to_string());
        for attendee in reply_invite.attendees.iter_mut() {
            if attendee.email.eq_ignore_ascii_case(&own) {
                attendee.partstat = partstat.to_string();
            }
        }
        let account_email = own;
        let email = Email {
            id: new_id("m"),
            thread_id: source.thread_id.clone(),
            folder: "sent".to_string(),
            from: self.account_contact(),
            from_all: vec![],
            reply_to: vec![],
            to: vec![Contact::new(strip_header_controls(&organizer.name), organizer.email.trim().to_string())],
            cc: vec![],
            bcc: vec![],
            subject,
            snippet: make_snippet(&body),
            date: Utc::now(),
            date_suspect: false,
            read: true,
            starred: false,
            important: false,
            labels: vec![],
            attachments: vec![],
            category: "primary".to_string(),
            cover: None,
            message_id: Some(new_message_id(&account_email)),
            imap_uid: None,
            uid_validity: None,
            imap_folder: None,
            imap_locations: vec![],
            account_key: None,
            remote_deleted: false,
            raw_sha256: None,
            raw_size: None,
            calendar: Some(reply_invite),
            auth: None,
            body_md: body,
            has_html: false,
            body_loaded: true,
        };
        Ok(PreparedSend {
            email,
            draft_id: None,
            in_reply_to: source.message_id.clone(),
        })
    }

    // ------------------------------------------------------------------
    // Mutations
    // ------------------------------------------------------------------
    pub fn bulk(&self, req: BulkRequest) -> Result<BulkResult, StoreError> {
        // Validate the action (and label, for label actions) BEFORE touching
        // any message: previously an unknown action errored only when the
        // loop reached a matching id (after earlier ids were already
        // mutated in memory / on disk), and an unknown label silently
        // updated nothing.
        const BULK_ACTIONS: &[&str] = &[
            "markRead", "markUnread", "star", "unstar", "important", "unimportant",
            "addLabel", "removeLabel", "archive", "trash", "junk", "inbox", "restore",
            "delete",
        ];
        if !BULK_ACTIONS.contains(&req.action.as_str()) {
            return Err(StoreError::Invalid(format!("不支援的操作：{}", req.action)));
        }
        if req.ids.len() > MAX_BULK_IDS {
            return Err(StoreError::Invalid(format!(
                "批次操作一次最多 {MAX_BULK_IDS} 封"
            )));
        }
        // Drafts claimed by an in-flight send are frozen: bulk
        // delete/move/flag on them would race finalize_send.
        {
            let claimed = self.claimed_drafts.lock().unwrap_or_else(|e| e.into_inner());
            if req.ids.iter().any(|id| claimed.contains(id)) {
                return Err(StoreError::Conflict(
                    "選取的郵件包含正在寄送的草稿，請等寄送完成後再操作".to_string(),
                ));
            }
        }
        let ids: HashSet<&str> = req.ids.iter().map(|s| s.as_str()).collect();
        let mut state = self.state.write().unwrap();
        // Re-check claims under the write lock (prepare_send may have
        // claimed a draft after the pre-check above; deleting it here
        // would make finalize fail after SMTP delivery).
        {
            let claimed = self.claimed_drafts.lock().unwrap_or_else(|e| e.into_inner());
            if req.ids.iter().any(|id| claimed.contains(id)) {
                return Err(StoreError::Conflict(
                    "選取的郵件包含正在寄送的草稿，請等寄送完成後再操作".to_string(),
                ));
            }
        }
        let snapshot = state.clone();
        let result = (|| -> Result<_, StoreError> {
        let mut updated = 0usize;
        let mut deleted: Vec<String> = Vec::new();
        let mut to_delete: HashSet<String> = HashSet::new();
        let label_def = req
            .label
            .as_deref()
            .and_then(|label| label_defs(&state).iter().find(|d| d.id == label).cloned());
        if matches!(req.action.as_str(), "addLabel" | "removeLabel") {
            match req.label.as_deref() {
                None | Some("") => {
                    return Err(StoreError::Invalid("缺少標籤 id".into()));
                }
                Some(label) if label_def.is_none() => {
                    return Err(StoreError::Invalid(format!("找不到標籤：{label}")));
                }
                _ => {}
            }
        }
        let label_known = label_def.is_some();
        let server_defs = state.server_folders.clone();
        let source_folder = req.source_folder.as_deref();
        // Ids that do not exist are reported (errors, `not_found:` prefix)
        // instead of silently vanishing from the result.
        let known_ids: HashSet<&str> = state.emails.iter().map(|e| e.id.as_str()).collect();
        let mut errors: Vec<String> = Vec::new();
        let mut seen_missing: HashSet<&str> = HashSet::new();
        for id in &req.ids {
            if !known_ids.contains(id.as_str()) && seen_missing.insert(id.as_str()) {
                errors.push(format!("not_found: {id}"));
            }
        }
        // Flag write-backs queued after the loop (state is borrowed here).
        let mut flag_ops: Vec<(String, bool, bool, Vec<String>, Vec<String>)> = Vec::new();
        let mut queue = |email: &Email, add: Vec<String>, remove: Vec<String>| {
            flag_ops.push((
                email.id.clone(),
                !email.imap_locations.is_empty(),
                email.remote_deleted,
                add,
                remove,
            ));
        };

        for email in state.emails.iter_mut() {
            if !ids.contains(email.id.as_str()) {
                continue;
            }
            match req.action.as_str() {
                "markRead" => {
                    if !email.read {
                        email.read = true;
                        queue(email, vec!["\\Seen".to_string()], vec![]);
                        self.write_md(email)?;
                        updated += 1;
                    }
                }
                "markUnread" => {
                    if email.read {
                        email.read = false;
                        queue(email, vec![], vec!["\\Seen".to_string()]);
                        self.write_md(email)?;
                        updated += 1;
                    }
                }
                "star" => {
                    if !email.starred {
                        email.starred = true;
                        queue(email, vec!["\\Flagged".to_string()], vec![]);
                        self.write_md(email)?;
                        updated += 1;
                    }
                }
                "unstar" => {
                    if email.starred {
                        email.starred = false;
                        queue(email, vec![], vec!["\\Flagged".to_string()]);
                        self.write_md(email)?;
                        updated += 1;
                    }
                }
                "important" => {
                    if !email.important {
                        email.important = true;
                        self.write_md(email)?;
                        updated += 1;
                    }
                }
                "unimportant" => {
                    if email.important {
                        email.important = false;
                        self.write_md(email)?;
                        updated += 1;
                    }
                }
                "addLabel" => {
                    if let Some(label) = req.label.as_deref() {
                        if label_known && !email.labels.iter().any(|l| l == label) {
                            email.labels.push(label.to_string());
                            if let Some(def) = &label_def {
                                queue(
                                    email,
                                    vec![encode_label_keyword(&def.name, &def.color)],
                                    vec![],
                                );
                            }
                            self.write_md(email)?;
                            updated += 1;
                        }
                    }
                }
                "removeLabel" => {
                    if let Some(label) = req.label.as_deref() {
                        let before = email.labels.len();
                        email.labels.retain(|l| l != label);
                        if email.labels.len() != before {
                            if let Some(def) = &label_def {
                                let mut remove =
                                    vec![encode_label_keyword(&def.name, &def.color)];
                                if let Some(tb) = thunderbird_keyword_for_name(&def.name) {
                                    remove.push(tb.to_string());
                                }
                                queue(email, vec![], remove);
                            }
                            self.write_md(email)?;
                            updated += 1;
                        }
                    }
                }
                "archive" => {
                    self.move_email_from_view(email, "archive", source_folder, &server_defs)?;
                    // Already-in-target is idempotent success, matching
                    // the server-move path; undo accounting relies on it.
                    updated += 1;
                }
                "trash" => {
                    self.move_email_from_view(email, "trash", source_folder, &server_defs)?;
                    // Already-in-target is idempotent success, matching
                    // the server-move path; undo accounting relies on it.
                    updated += 1;
                }
                "junk" => {
                    self.move_email_from_view(email, "junk", source_folder, &server_defs)?;
                    // Already-in-target is idempotent success, matching
                    // the server-move path; undo accounting relies on it.
                    updated += 1;
                }
                "inbox" | "restore" => {
                    self.move_email_from_view(email, "inbox", source_folder, &server_defs)?;
                    updated += 1;
                }
                "delete" => {
                    // Permanent only from the trash/junk/drafts view
                    // being acted from (or the primary folder when no
                    // source view was given): self-sent mail deleted
                    // from the inbox moves only its INBOX copy to
                    // Deleted, and the same mail permanently deleted
                    // from the Deleted view removes every location.
                    let source_view =
                        effective_source_view(email, source_folder, &server_defs);
                    if matches!(source_view.as_str(), "drafts" | "trash" | "junk") {
                        // Files are removed only after the index persist
                        // below succeeds; deleting files first would lose
                        // mail if the persist then failed.
                        to_delete.insert(email.id.clone());
                        deleted.push(email.id.clone());
                        updated += 1;
                    } else {
                        self.move_email_from_view(email, "trash", source_folder, &server_defs)?;
                        updated += 1;
                    }
                }
                _ => return Err(StoreError::Invalid(format!("不支援的操作：{}", req.action))),
            }
        }
        let deleted_snapshots: Vec<Email> = if to_delete.is_empty() {
            Vec::new()
        } else {
            state
                .emails
                .iter()
                .filter(|e| to_delete.contains(&e.id))
                .cloned()
                .collect()
        };
        if !to_delete.is_empty() {
            state.emails.retain(|e| !to_delete.contains(&e.id));
            state
                .pending_flag_ops
                .retain(|op| !to_delete.contains(&op.email_id));
        }
        for (email_id, has_locations, remote_deleted, add, remove) in &flag_ops {
            queue_flag_op(&mut state, email_id, *has_locations, *remote_deleted, add, remove);
        }
        if updated > 0 || !deleted.is_empty() || !flag_ops.is_empty() {
            self.persist_locked(&state)?;
        }
        // Index is durable; now the files may go. (A crash between persist
        // and here leaves orphan files, which heal/cleanup tolerates —
        // the reverse order could lose mail outright.)
        for email in &deleted_snapshots {
            self.remove_email_files(email);
        }
        // `updated` counts every message the action changed, permanently
        // deleted ones included (`deleted` lists their ids separately).
        Ok(BulkResult { updated, deleted, errors, ..Default::default() })
        })();
        if result.is_err() {
            // Persist/write failed: memory must not diverge from disk,
            // or a later unrelated persist would resurrect this change.
            *state = snapshot;
        }
        result
    }

    // ------------------------------------------------------------------
    // Staged uploads (compose attachments / pasted inline images)
    // ------------------------------------------------------------------
    fn uploads_dir(&self) -> PathBuf {
        self.data_dir.join("uploads")
    }

    fn valid_upload_id(id: &str) -> bool {
        !id.is_empty() && id.len() <= 96 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    }

    fn upload_meta_dir(&self) -> PathBuf {
        // Keep upload metadata in a subfolder so a staged `.json` attachment saved as
        // `uploads/{id}.json` can never collide with its own metadata record.
        self.uploads_dir().join("meta")
    }

    fn upload_record_path(&self, id: &str) -> PathBuf {
        self.upload_meta_dir().join(format!("{id}.json"))
    }

    /// Persist an uploaded compose attachment / inline image into `data/uploads`.
    pub fn store_upload(
        &self,
        name: Option<&str>,
        mime: Option<&str>,
        bytes: Vec<u8>,
    ) -> Result<UploadInfo, StoreError> {
        if bytes.is_empty() {
            return Err(StoreError::Invalid("上傳的檔案是空的".to_string()));
        }
        const MAX_UPLOAD: usize = 40 * 1024 * 1024;
        if bytes.len() > MAX_UPLOAD {
            return Err(StoreError::Invalid("檔案超過 40MB 上限".to_string()));
        }
        let raw_name = name.unwrap_or("");
        let extension = attachment_file_ext(raw_name);
        let safe_name = upload_file_name(name, if extension == "bin" { "" } else { &extension });
        let mime = sanitize_upload_mime(&safe_name, mime);
        let (kind, office) = attachment_kind(&mime, &safe_name);
        let id = format!("up-{}", &Uuid::new_v4().simple().to_string()[..16]);
        let dir = self.uploads_dir();
        fs::create_dir_all(&dir)?;
        fs::create_dir_all(self.upload_meta_dir())?;
        let path = dir.join(format!("{}.{}", id, attachment_file_ext(&safe_name)));
        write_atomic(&path, &bytes)?;
        let info = UploadInfo {
            id,
            name: safe_name,
            mime,
            size: bytes.len() as u64,
            kind,
            office,
        };
        write_atomic(&self.upload_record_path(&info.id), &serde_json::to_vec_pretty(&info)?)?;
        Ok(info)
    }

    /// Stage a copy of an existing mail attachment as a compose
    /// upload (general forward carries attachments as removable
    /// staged copies; the original mail is never mutated). Zero-byte
    /// attachments stage too (store_upload rejects empty uploads).
    pub fn stage_attachment(
        &self,
        email_id: &str,
        attachment_id: &str,
    ) -> Result<UploadInfo, StoreError> {
        let (_email, attachment, path) = self.attachment(email_id, attachment_id)?;
        let bytes = fs::read(&path)?;
        const MAX_UPLOAD: usize = 40 * 1024 * 1024;
        if bytes.len() > MAX_UPLOAD {
            return Err(StoreError::Invalid(format!(
                "附件「{}」超過 40MB 上限，無法轉寄",
                attachment.name
            )));
        }
        let id = format!("up-{}", &Uuid::new_v4().simple().to_string()[..16]);
        let dir = self.uploads_dir();
        fs::create_dir_all(&dir)?;
        fs::create_dir_all(self.upload_meta_dir())?;
        let target = dir.join(format!("{}.{}", id, attachment_file_ext(&attachment.name)));
        write_atomic(&target, &bytes)?;
        let info = UploadInfo {
            id,
            name: attachment.name.clone(),
            mime: attachment.mime.clone(),
            size: bytes.len() as u64,
            kind: attachment.kind.clone(),
            office: attachment.office,
        };
        write_atomic(&self.upload_record_path(&info.id), &serde_json::to_vec_pretty(&info)?)?;
        Ok(info)
    }

    /// Resolve a staged upload's metadata and file path.
    pub fn upload(&self, id: &str) -> Result<(UploadInfo, PathBuf), StoreError> {
        if !Self::valid_upload_id(id) {
            return Err(StoreError::AttachmentNotFound);
        }
        let primary = self.upload_record_path(id);
        // Older installs stored records directly in `uploads/{id}.json`; keep reading them.
        let record = if primary.exists() { primary } else { self.uploads_dir().join(format!("{id}.json")) };
        let raw = fs::read(record).map_err(|_| StoreError::AttachmentNotFound)?;
        let info: UploadInfo = serde_json::from_slice(&raw)?;
        // The record is on-disk data; never let its id traverse paths.
        if !Self::valid_upload_id(&info.id) || info.id != id {
            return Err(StoreError::AttachmentNotFound);
        }
        let path = self.uploads_dir().join(format!("{}.{}", info.id, attachment_file_ext(&info.name)));
        if !path.exists() {
            return Err(StoreError::AttachmentNotFound);
        }
        Ok((info, path))
    }

    /// Delete staged uploads older than `max_age` that no mail or
    /// draft references (by attachment id or inline body URL).
    /// Returns how many uploads were removed. Referenced files are
    /// never touched, however old.
    fn cleanup_stale_uploads(&self, max_age: std::time::Duration) -> usize {
        // Candidates first: bodies live in vault `.md` files (v2),
        // so scanning every body at startup just to find references
        // would read the whole vault. Only when a stale upload
        // actually exists do we pay for the reference scan.
        let meta_dir = self.upload_meta_dir();
        let Ok(entries) = fs::read_dir(&meta_dir) else { return 0 };
        let mut candidates: Vec<(String, PathBuf)> = Vec::new();
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().map(|e| e != "json").unwrap_or(true) {
                continue;
            }
            let Some(id) = path.file_stem().map(|s| s.to_string_lossy().into_owned()) else {
                continue;
            };
            if !Self::valid_upload_id(&id) {
                continue;
            }
            let old_enough = entry
                .metadata()
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| t.elapsed().ok())
                .map(|age| age >= max_age)
                .unwrap_or(false);
            if old_enough {
                candidates.push((id, path));
            }
        }
        if candidates.is_empty() {
            return 0;
        }
        let referenced: HashSet<String> = {
            let (mut ids, md_paths): (HashSet<String>, Vec<PathBuf>) = {
                let state = self.state.read().unwrap();
                let mut ids = HashSet::new();
                let mut paths = Vec::with_capacity(state.emails.len());
                for email in &state.emails {
                    for att in &email.attachments {
                        ids.insert(att.id.clone());
                    }
                    paths.push(self.md_path(email));
                }
                (ids, paths)
            };
            // Inline `/api/uploads/<id>` references live in bodies,
            // i.e. in the `.md` files. Unreadable files keep their
            // uploads referenced-by-default? No: a missing `.md`
            // cannot reference anything the user can still open,
            // and attachment-id references above already protect
            // committed attachments.
            for path in md_paths {
                if let Ok(text) = fs::read_to_string(&path) {
                    for id in extract_attachment_refs(&text) {
                        ids.insert(id);
                    }
                }
            }
            ids
        };
        let mut removed = 0usize;
        for (id, path) in candidates {
            if referenced.contains(&id) {
                continue;
            }
            match self.upload(&id) {
                Ok((_info, file_path)) => {
                    if fs::remove_file(&file_path).is_ok() {
                        let _ = fs::remove_file(&path);
                        removed += 1;
                    }
                }
                // Orphan metadata whose data file is already gone
                // (crash between the two writes, manual cleanup):
                // the record can never resolve again, so drop it
                // instead of leaking it past every TTL sweep.
                Err(StoreError::AttachmentNotFound) => {
                    if fs::remove_file(&path).is_ok() {
                        removed += 1;
                    }
                }
                Err(_) => {}
            }
        }
        removed
    }

    /// Resolve compose attachments from staged uploads and/or an existing draft, copy their
    /// bytes into the target email's attachment folder and rewrite inline image URLs in the
    /// Markdown body to point at `/api/emails/{email_id}/attachments/{id}`.
    fn resolve_compose_attachments(
        &self,
        target_email_id: &str,
        existing: Option<&Email>,
        requested_ids: &[String],
        body: &str,
    ) -> Result<(Vec<Attachment>, String), StoreError> {
        let mut ids: Vec<String> = Vec::new();
        for id in requested_ids {
            let id = id.trim();
            if !id.is_empty() && !ids.iter().any(|x| x == id) {
                ids.push(id.to_string());
            }
        }
        for id in extract_attachment_refs(body) {
            if !ids.iter().any(|x| x == &id) {
                ids.push(id);
            }
        }

        if ids.len() > MAX_COMPOSE_ATTACHMENTS {
            return Err(StoreError::Invalid(format!(
                "附件最多 {MAX_COMPOSE_ATTACHMENTS} 個"
            )));
        }
        let mut attachments = Vec::new();
        let mut attachment_total: u64 = 0;
        let mut rewritten = body.to_string();
        for id in &ids {
            let existing_att = existing.and_then(|e| e.attachments.iter().find(|a| &a.id == id).cloned());
            let (attachment, source_path) = if let Some(att) = existing_att {
                let old_email = existing.expect("existing attachment requires existing email");
                let source = self.attachment_path(old_email, &att);
                (att, source)
            } else {
                match self.upload(id) {
                    Ok((info, source)) => (
                        Attachment {
                            id: info.id,
                            name: info.name,
                            mime: info.mime,
                            size: info.size,
                            kind: info.kind,
                            office: info.office,
                            content_id: None,
                        },
                        source,
                    ),
                    Err(StoreError::AttachmentNotFound) => {
                        // Only fail loudly for ids explicitly listed by the user; stale
                        // inline references in quoted bodies are simply left untouched.
                        if requested_ids.iter().any(|r| r.trim() == id.as_str()) {
                            return Err(StoreError::Invalid(format!("找不到附件或上傳已過期：{id}")));
                        }
                        continue;
                    }
                    Err(err) => return Err(err),
                }
            };
            attachment_total = attachment_total.saturating_add(attachment.size);
            if attachment_total > MAX_COMPOSE_ATTACHMENT_TOTAL_BYTES {
                return Err(StoreError::Invalid(format!(
                    "附件總量超過 {}MB 上限",
                    MAX_COMPOSE_ATTACHMENT_TOTAL_BYTES / (1024 * 1024)
                )));
            }
            let target = self.attachment_path_by_name(target_email_id, &attachment.id, &attachment.name);
            if source_path != target {
                if !source_path.exists() {
                    return Err(StoreError::Invalid(format!("附件檔案不存在：{}", attachment.name)));
                }
                if let Some(parent) = target.parent() {
                    fs::create_dir_all(parent)?;
                }
                fs::copy(&source_path, &target)?;
            }
            rewritten = rewritten.replace(
                &format!("/api/uploads/{}", attachment.id),
                &format!("/api/emails/{target_email_id}/attachments/{}", attachment.id),
            );
            attachments.push(attachment);
        }
        if let Some(old) = existing {
            if old.id != target_email_id {
                rewritten = rewritten.replace(
                    &format!("/api/emails/{}/attachments/", old.id),
                    &format!("/api/emails/{target_email_id}/attachments/"),
                );
            }
        }
        Ok((attachments, rewritten))
    }

    /// Read the attachment bytes of an outgoing email (used when delivering over SMTP).
    pub fn outgoing_attachments(&self, email: &Email) -> Result<Vec<(Attachment, Vec<u8>)>, StoreError> {
        let mut out = Vec::with_capacity(email.attachments.len());
        for att in &email.attachments {
            let path = self.attachment_path(email, att);
            match fs::read(&path) {
                Ok(bytes) => out.push((att.clone(), bytes)),
                Err(err) => {
                    // Never silently send fewer attachments than the user
                    // attached; fail the send so they can re-attach.
                    return Err(StoreError::Invalid(format!(
                        "附件「{}」的檔案遺失或無法讀取（{err}），已取消寄送，請重新附加後再試",
                        att.name
                    )));
                }
            }
        }
        Ok(out)
    }

    fn draft_claimed(&self, id: &str) -> bool {
        self.claimed_drafts
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .contains(id)
    }

    pub fn save_draft(&self, req: DraftRequest) -> Result<Email, StoreError> {
        // A draft claimed by an in-flight send must not be edited
        // underneath it (the send would finalize the old content and
        // then delete the edited draft). Unknown ids must not silently
        // create a new draft either: the caller's draft was already
        // sent/deleted, and resurrecting it duplicates mail.
        if let Some(id) = req.id.as_deref().filter(|id| !id.is_empty()) {
            if self.draft_claimed(id) {
                return Err(StoreError::Conflict(
                    "草稿正在寄送中，無法同時儲存編輯；請等寄送完成後再試".to_string(),
                ));
            }
            let exists = self
                .state
                .read()
                .unwrap()
                .emails
                .iter()
                .any(|e| e.id == id && e.folder == "drafts");
            if !exists {
                return Err(StoreError::Conflict(
                    "草稿已不存在（可能已寄出或被刪除），未建立新草稿".to_string(),
                ));
            }
        }
        let mut state = self.state.write().unwrap();
        // Re-check the claim under the write lock: prepare_send may have
        // claimed the draft after the pre-check above.
        if let Some(id) = req.id.as_deref().filter(|id| !id.is_empty()) {
            if self.draft_claimed(id) {
                return Err(StoreError::Conflict(
                    "草稿正在寄送中，無法同時儲存編輯；請等寄送完成後再試".to_string(),
                ));
            }
        }
        let snapshot = state.clone();
        let result = (|| -> Result<_, StoreError> {
        let existing_idx = req
            .id
            .as_deref()
            .and_then(|id| state.emails.iter().position(|e| e.id == id && e.folder == "drafts"));
        let existing = existing_idx.map(|idx| state.emails[idx].clone());

        let (id, thread_id, labels, date_created) = if let Some(e) = &existing {
            (e.id.clone(), e.thread_id.clone(), e.labels.clone(), e.date)
        } else {
            let id = new_id("m");
            let thread = req
                .reply_to_thread_id
                .clone()
                .filter(|t| !t.is_empty())
                .unwrap_or_else(|| new_id("t"));
            (id, thread, Vec::new(), Utc::now())
        };
        let _ = date_created;

        let to = parse_recipients_lenient(&req.to, &state.emails);
        let cc = parse_recipients_lenient(&req.cc, &state.emails);
        let bcc = parse_recipients_lenient(&req.bcc, &state.emails);
        let requested_ids = req
            .attachment_ids
            .clone()
            .unwrap_or_else(|| existing.as_ref().map(|e| e.attachments.iter().map(|a| a.id.clone()).collect()).unwrap_or_default());
        let (attachments, body) = self.resolve_compose_attachments(&id, existing.as_ref(), &requested_ids, req.body_md.trim())?;
        let body = body.trim().to_string();
        let snippet = if body.is_empty() { "尚未填寫內容".to_string() } else { make_snippet(&body) };
        let email = Email {
            id: id.clone(),
            thread_id,
            folder: "drafts".to_string(),
            from: self.account_contact(),
            from_all: vec![],
            reply_to: vec![],
            to,
            cc,
            bcc,
            subject: strip_header_controls(&req.subject),
            snippet,
            date: Utc::now(),
            date_suspect: false,
            read: true,
            starred: false,
            important: false,
            labels,
            attachments: attachments.clone(),
            category: "primary".to_string(),
            cover: None,
            // A draft keeps one Message-ID for its whole life: if an
            // SMTP send ends ambiguously (connection dropped after
            // DATA), resending the same draft reuses the ID so the
            // receiving side can recognise the duplicate.
            message_id: existing
                .as_ref()
                .and_then(|e| e.message_id.clone())
                .or_else(|| Some(new_message_id(&self.settings.read().unwrap().email))),
            imap_uid: None,
            uid_validity: None,
            imap_folder: None,
            imap_locations: vec![],
            account_key: None,
            remote_deleted: false,
            raw_sha256: None,
            raw_size: None,
            calendar: None,
            auth: None,
            body_md: body,
            has_html: false,
            body_loaded: true,
        };

        if let Some(idx) = existing_idx {
            let old = &state.emails[idx];
            let old_path = self.md_path(old);
            let _ = fs::remove_file(old_path);
            // Drop files for attachments that were removed while editing the draft.
            for old_att in &old.attachments {
                if !attachments.iter().any(|a| a.id == old_att.id) {
                    let path = self.attachment_path(old, old_att);
                    let _ = fs::remove_file(path);
                }
            }
            let mut catalog = email.clone();
            strip_body(&mut catalog);
            state.emails[idx] = catalog;
        } else {
            let mut catalog = email.clone();
            strip_body(&mut catalog);
            state.emails.push(catalog);
        }
        self.write_md(&email)?;
        self.persist_locked(&state)?;
        Ok(email)
        })();
        if result.is_err() {
            // Persist/write failed: memory must not diverge from disk,
            // or a later unrelated persist would resurrect this change.
            *state = snapshot;
        }
        result
    }

    pub fn send(&self, req: SendRequest) -> Result<Email, StoreError> {
        let prepared = self.prepare_send(req)?;
        self.finalize_send(prepared)
    }

    /// Resolve a compose request into a complete outgoing email without touching the vault.
    /// The API handler delivers it through SMTP first, then commits it to the Sent folder.
    pub fn prepare_send(&self, req: SendRequest) -> Result<PreparedSend, StoreError> {
        // Atomically claim the draft: a concurrent/second send of the same
        // draft conflicts (409) instead of double-sending. The draft stays
        // in the vault while claimed, so an SMTP failure followed by
        // discard_prepared_send restores it untouched.
        let claimed = match req.draft_id.as_deref().filter(|id| !id.is_empty()) {
            Some(draft_id) => {
                // Claim first, then verify existence: checking first would
                // race a finalize that consumes + releases the draft
                // between the check and the claim.
                {
                    let mut claimed =
                        self.claimed_drafts.lock().unwrap_or_else(|e| e.into_inner());
                    if !claimed.insert(draft_id.to_string()) {
                        return Err(StoreError::Conflict(
                            "這封草稿正在寄送中，不能重複寄送".to_string(),
                        ));
                    }
                }
                let exists = self
                    .state
                    .read()
                    .unwrap()
                    .emails
                    .iter()
                    .any(|e| e.id == draft_id && e.folder == "drafts");
                if !exists {
                    self.claimed_drafts
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .remove(draft_id);
                    return Err(StoreError::Conflict(
                        "這封草稿已被寄出或刪除，不能重複寄送".to_string(),
                    ));
                }
                Some(draft_id.to_string())
            }
            None => None,
        };
        match self.prepare_send_inner(req) {
            Ok(prepared) => Ok(prepared),
            Err(err) => {
                if let Some(draft_id) = claimed {
                    self.claimed_drafts
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .remove(&draft_id);
                }
                Err(err)
            }
        }
    }

    fn prepare_send_inner(&self, req: SendRequest) -> Result<PreparedSend, StoreError> {
        let state = self.state.read().unwrap();

        let draft_idx = req
            .draft_id
            .as_deref()
            .and_then(|id| state.emails.iter().position(|e| e.id == id && e.folder == "drafts"));
        let draft = draft_idx.map(|i| state.emails[i].clone());
        // The draft vanished between prepare_send's claim/exists check
        // and here (concurrent bulk delete): sending draft-less would
        // leak the claim and lose the draft-consumption semantics.
        if req.draft_id.as_deref().map(|id| !id.is_empty()).unwrap_or(false) && draft.is_none() {
            return Err(StoreError::Conflict(
                "這封草稿已被寄出或刪除，不能重複寄送".to_string(),
            ));
        }
        let target = req
            .reply_to_email_id
            .as_deref()
            .filter(|id| !id.is_empty())
            .and_then(|id| state.emails.iter().find(|e| e.id == id).cloned());
        if req.reply_to_email_id.as_deref().map(|id| !id.is_empty()).unwrap_or(false)
            && target.is_none()
        {
            return Err(StoreError::Conflict(
                "要回覆的郵件已不存在，未寄出；請重新整理後再試".to_string(),
            ));
        }
        if let (Some(thread), Some(t)) = (
            req.reply_to_thread_id.as_deref().filter(|t| !t.is_empty()),
            &target,
        ) {
            if thread != t.thread_id {
                return Err(StoreError::Conflict(
                    "回覆的對話串與郵件不一致，未寄出；請重新整理後再試".to_string(),
                ));
            }
        }

        // Recipients: an absent field falls back to draft/target; an
        // explicitly empty list is honoured as empty (never resurrect
        // cc/bcc the user cleared in the compose form).
        let mut to_raw = req.to.clone().unwrap_or_default();
        if req.to.is_none() {
            if let Some(d) = &draft {
                to_raw = d.to.iter().map(|c| c.formatted()).collect();
            }
            if to_raw.iter().all(|s| s.trim().is_empty()) {
                if let Some(t) = &target {
                    // Reply-To wins over From (same rule as the UI's
                    // replyTargets); falling back to From here sent
                    // API replies to the wrong mailbox.
                    to_raw = if t.reply_to.is_empty() {
                        vec![t.from.formatted()]
                    } else {
                        t.reply_to.iter().map(|c| c.formatted()).collect()
                    };
                }
            }
        }
        let to = parse_recipients_strict(&to_raw, &state.emails, "收件人")?;
        if to.is_empty() {
            return Err(StoreError::Invalid("請至少填寫一位有效的收件人".to_string()));
        }
        let cc_raw = match &req.cc {
            Some(list) => list.clone(),
            None => draft.as_ref().map(|d| d.cc.iter().map(|c| c.formatted()).collect()).unwrap_or_default(),
        };
        let bcc_raw = match &req.bcc {
            Some(list) => list.clone(),
            None => draft.as_ref().map(|d| d.bcc.iter().map(|c| c.formatted()).collect()).unwrap_or_default(),
        };
        let cc = parse_recipients_strict(&cc_raw, &state.emails, "副本收件人")?;
        let bcc = parse_recipients_strict(&bcc_raw, &state.emails, "密件副本收件人")?;

        let is_reply = req.reply_to_thread_id.is_some() || req.reply_to_email_id.is_some();
        let thread_id = req
            .reply_to_thread_id
            .clone()
            .filter(|t| !t.is_empty())
            .or_else(|| target.as_ref().map(|t| t.thread_id.clone()))
            .or_else(|| draft.as_ref().map(|d| d.thread_id.clone()))
            .unwrap_or_else(|| new_id("t"));

        // Subject: absent field falls back to draft/target; an explicit
        // empty subject stays empty (-> （無主旨） below).
        let mut subject = req.subject.as_deref().unwrap_or("").trim().to_string();
        if req.subject.is_none() && subject.is_empty() {
            if let Some(d) = &draft {
                subject = d.subject.clone();
            }
            if subject.is_empty() {
                if let Some(t) = &target {
                    subject = t.subject.clone();
                }
            }
        }
        subject = strip_header_controls(&subject);
        if subject.is_empty() {
            subject = "（無主旨）".to_string();
        }
        if is_reply {
            let lower = subject.to_lowercase();
            if !(lower.starts_with("re:") || lower.starts_with("re：") || lower.starts_with("回覆:") || lower.starts_with("回覆：")) {
                subject = format!("Re: {}", normalize_subject(&subject));
            }
        }

        let raw_body = match &req.body_md {
            Some(body) => body.trim().to_string(),
            None => match draft.clone() {
                // The draft body lives in its vault `.md` (v2);
                // a missing file must fail the send loudly rather
                // than sending an empty/snippet-only mail.
                Some(mut d) => {
                    self.load_body(&mut d)?;
                    d.body_md.trim().to_string()
                }
                None => String::new(),
            },
        };
        if raw_body.is_empty() {
            return Err(StoreError::Invalid("請輸入郵件內容".to_string()));
        }

        let labels = draft.as_ref().map(|d| d.labels.clone()).unwrap_or_default();
        let id = new_id("m");
        let requested_ids = req
            .attachment_ids
            .clone()
            .unwrap_or_else(|| draft.as_ref().map(|d| d.attachments.iter().map(|a| a.id.clone()).collect()).unwrap_or_default());
        let (attachments, body) = self.resolve_compose_attachments(&id, draft.as_ref(), &requested_ids, &raw_body)?;
        let body = body.trim().to_string();
        if body.is_empty() {
            return Err(StoreError::Invalid("請輸入郵件內容".to_string()));
        }
        let account_email = self.settings.read().unwrap().email.clone();
        let account = self.account_contact();
        let email = Email {
            id,
            thread_id,
            folder: "sent".to_string(),
            from: account,
            from_all: vec![],
            reply_to: vec![],
            to,
            cc,
            bcc,
            subject,
            snippet: make_snippet(&body),
            date: Utc::now(),
            date_suspect: false,
            read: true,
            starred: false,
            important: false,
            labels,
            attachments,
            category: "primary".to_string(),
            cover: None,
            message_id: Some(
                draft
                    .as_ref()
                    .and_then(|d| d.message_id.clone())
                    .unwrap_or_else(|| new_message_id(&account_email)),
            ),
            imap_uid: None,
            uid_validity: None,
            imap_folder: None,
            imap_locations: vec![],
            account_key: None,
            remote_deleted: false,
            raw_sha256: None,
            raw_size: None,
            calendar: None,
            auth: None,
            body_md: body,
            has_html: false,
            body_loaded: true,
        };
        let in_reply_to = target.as_ref().and_then(|t| t.message_id.clone());
        let draft_id = draft_idx.map(|i| state.emails[i].id.clone());
        Ok(PreparedSend { email, draft_id, in_reply_to })
    }

    /// Prepare a "forward original" message: the original .eml travels as a
    /// message/rfc822 attachment (added by the caller at SMTP time only, so no
    /// .eml copy is retained in the vault), with a short summary in the body.
    pub fn prepare_forward_original(
        &self,
        source: &Email,
        to_raw: &[String],
        cc_raw: &[String],
        note: &str,
    ) -> Result<PreparedSend, StoreError> {
        let state = self.state.read().unwrap();
        let to = parse_recipients_strict(to_raw, &state.emails, "收件人")?;
        if to.is_empty() {
            return Err(StoreError::Invalid("請至少填寫一位有效的收件人".to_string()));
        }
        let cc = parse_recipients_strict(cc_raw, &state.emails, "副本收件人")?;
        let base = normalize_subject(&source.subject);
        let subject = strip_header_controls(&if source.subject.trim().to_lowercase().starts_with("fwd:") {
            source.subject.trim().to_string()
        } else {
            format!("Fwd: {base}")
        });
        let mut body = String::new();
        let note = note.trim();
        if !note.is_empty() {
            body.push_str(note);
            body.push_str("\n\n");
        }
        body.push_str("---------- 轉寄的原始郵件 ----------\n");
        body.push_str(&format!("寄件人：{}\n", source.from.formatted()));
        body.push_str(&format!("日期：{}\n", source.date.format("%Y-%m-%d %H:%M UTC")));
        body.push_str(&format!("主旨：{}\n", source.subject));
        if !source.to.is_empty() {
            let recipients = source.to.iter().map(|c| c.formatted()).collect::<Vec<_>>().join("、");
            body.push_str(&format!("收件人：{recipients}\n"));
        }
        if !source.bcc.is_empty() {
            body.push_str("\n注意：原始郵件含有密件副本（Bcc）資訊，.eml 附件會完整保留原始標頭，轉寄前請確認收件人可以看見。\n");
        }
        body.push_str("\n原始郵件以 .eml 附件附上，可用郵件軟體開啟查看完整內容與附件。");
        let account_email = self.settings.read().unwrap().email.clone();
        let email = Email {
            id: new_id("m"),
            thread_id: new_id("t"),
            folder: "sent".to_string(),
            from: self.account_contact(),
            from_all: vec![],
            reply_to: vec![],
            to,
            cc,
            bcc: vec![],
            subject,
            snippet: make_snippet(&body),
            date: Utc::now(),
            date_suspect: false,
            read: true,
            starred: false,
            important: false,
            labels: vec![],
            attachments: vec![],
            category: "primary".to_string(),
            cover: None,
            message_id: Some(new_message_id(&account_email)),
            imap_uid: None,
            uid_validity: None,
            imap_folder: None,
            imap_locations: vec![],
            account_key: None,
            remote_deleted: false,
            raw_sha256: None,
            raw_size: None,
            calendar: None,
            auth: None,
            body_md: body,
            has_html: false,
            body_loaded: true,
        };
        Ok(PreparedSend { email, draft_id: None, in_reply_to: None })
    }

    /// Persist a prepared outgoing message into the Sent folder and remove its draft.
    pub fn finalize_send(&self, prepared: PreparedSend) -> Result<Email, StoreError> {
        // A draft-backed send must hold the claim from prepare_send and the
        // draft must still exist; otherwise it was already consumed.
        if let Some(draft_id) = &prepared.draft_id {
            let claimed = self
                .claimed_drafts
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .contains(draft_id);
            let exists = self
                .state
                .read()
                .unwrap()
                .emails
                .iter()
                .any(|e| e.id == *draft_id && e.folder == "drafts");
            if !claimed || !exists {
                return Err(StoreError::Conflict(
                    "這封草稿已被寄出或刪除，不能重複寄送".to_string(),
                ));
            }
        }
        let mut state = self.state.write().unwrap();
        let snapshot = state.clone();
        let draft_id = prepared.draft_id.clone();
        let result = (|| -> Result<Email, StoreError> {
            let mut removed_draft: Option<Email> = None;
            if let Some(draft_id) = &prepared.draft_id {
                // Re-check under the state lock: a replayed finalize that
                // raced the original must not push a second sent copy.
                if !state
                    .emails
                    .iter()
                    .any(|e| e.id == *draft_id && e.folder == "drafts")
                {
                    return Err(StoreError::Conflict(
                        "這封草稿已被寄出或刪除，不能重複寄送".to_string(),
                    ));
                }
                if let Some(idx) = state
                    .emails
                    .iter()
                    .position(|e| e.id == *draft_id && e.folder == "drafts")
                {
                    removed_draft = Some(state.emails.remove(idx));
                }
            }
            let email = prepared.email.clone();
            let mut catalog = email.clone();
            strip_body(&mut catalog);
            state.emails.push(catalog);
            self.write_md(&email)?;
            self.persist_locked(&state)?;
            // Draft files go only after the sent copy is durable in the index.
            if let Some(old) = &removed_draft {
                self.remove_email_files(old);
            }
            Ok(email)
        })();
        if result.is_err() {
            // Roll back memory; the claim is kept so the caller can retry
            // finalize or discard (which releases the draft for re-send).
            *state = snapshot;
        } else if let Some(draft_id) = draft_id {
            self.claimed_drafts
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .remove(&draft_id);
        }
        result
    }

    /// Roll back staged attachment copies when an outbound SMTP delivery fails before
    /// the sent message is committed to the catalog.
    pub fn discard_prepared_send(&self, prepared: &PreparedSend) {
        // SMTP failed before commit: release the draft claim. The draft
        // itself was never removed, so it is simply sendable again.
        if let Some(draft_id) = &prepared.draft_id {
            self.claimed_drafts
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .remove(draft_id);
        }
        let dir = self.vault_dir.join("attachments").join(if is_safe_path_id(&prepared.email.id) {
            prepared.email.id.clone()
        } else {
            format!("id-{}", short_hash(&prepared.email.id))
        });
        if dir.exists() {
            let _ = fs::remove_dir_all(dir);
        }
    }


    // ------------------------------------------------------------------
    // Server folders / multi-folder sync support
    // ------------------------------------------------------------------
    pub fn server_folders(&self) -> Vec<ServerFolderDef> {
        self.state.read().unwrap().server_folders.clone()
    }

    /// Persist the latest LIST discovery (sidebar + move targets).
    pub fn save_server_folders(&self, defs: Vec<ServerFolderDef>) -> Result<(), StoreError> {
        let mut state = self.state.write().unwrap();
        if state.server_folders != defs {
            state.server_folders = defs;
            self.persist_locked(&state)?;
        }
        Ok(())
    }

    /// After a successful server RENAME: rewrite every local reference to
    /// the old path prefix — message locations (wire names), local view
    /// ids (`imap:<display>`), folder defs and flag-migration coverage —
    /// so nothing re-syncs as new mail and labels stay mounted.
    pub fn rename_folder_paths(
        &self,
        old_display: &str,
        new_display: &str,
        delimiter: &str,
    ) -> Result<usize, StoreError> {
        let mut state = self.state.write().unwrap();
        let mut changed = 0usize;
        for def in state.server_folders.iter_mut() {
            if let Some(rewritten) =
                rewrite_path_prefix(&def.display_name, old_display, new_display, delimiter)
            {
                def.display_name = rewritten.clone();
                def.name = encode_modified_utf7(&rewritten);
                if is_custom_folder_id(&def.local_id) {
                    def.local_id = format!("imap:{rewritten}");
                }
                changed += 1;
            }
        }
        for folder in state.flags_migrated_folders.iter_mut() {
            let display = decode_modified_utf7(folder);
            if let Some(rewritten) =
                rewrite_path_prefix(&display, old_display, new_display, delimiter)
            {
                *folder = encode_modified_utf7(&rewritten);
                // Count it: if this was the only rewrite, the change must
                // still be persisted below.
                changed += 1;
            }
        }
        let old_local_prefix = format!("imap:{old_display}");
        for email in state.emails.iter_mut() {
            let mut touched = false;
            for loc in email.imap_locations.iter_mut() {
                let display = decode_modified_utf7(&loc.folder);
                if let Some(rewritten) =
                    rewrite_path_prefix(&display, old_display, new_display, delimiter)
                {
                    loc.folder = encode_modified_utf7(&rewritten);
                    touched = true;
                }
            }
            if let Some(folder) = email.imap_folder.clone() {
                let display = decode_modified_utf7(&folder);
                if let Some(rewritten) =
                    rewrite_path_prefix(&display, old_display, new_display, delimiter)
                {
                    email.imap_folder = Some(encode_modified_utf7(&rewritten));
                    touched = true;
                }
            }
            let new_local = if email.folder == old_local_prefix
                || path_is_in_subtree(
                    email.folder.strip_prefix("imap:").unwrap_or(""),
                    old_display,
                    delimiter,
                ) && is_custom_folder_id(&email.folder)
            {
                let display = email.folder.strip_prefix("imap:").unwrap_or("");
                rewrite_path_prefix(display, old_display, new_display, delimiter)
                    .map(|p| format!("imap:{p}"))
            } else {
                None
            };
            match new_local {
                Some(local) if local != email.folder => {
                    self.move_email(email, &local)?;
                    changed += 1;
                }
                _ if touched => {
                    self.write_md(email)?;
                    changed += 1;
                }
                _ => {}
            }
        }
        if changed > 0 {
            self.persist_locked(&state)?;
        }
        Ok(changed)
    }

    /// After a successful server folder DELETE (user confirmed, mail in
    /// the folder is gone on the server): drop locations inside the
    /// subtree. A message that only lived there is removed locally too —
    /// keeping it would leave an orphan in a view that no longer exists,
    /// and the confirm dialog says so. A message that also lives in
    /// another folder keeps that copy and its view follows it.
    /// Returns how many local copies were removed.
    pub fn delete_folder_local(
        &self,
        display_path: &str,
        delimiter: &str,
    ) -> Result<usize, StoreError> {
        let mut state = self.state.write().unwrap();
        let defs = state.server_folders.clone();
        state.server_folders.retain(|def| {
            !path_is_in_subtree(&def.display_name, display_path, delimiter)
        });
        state.flags_migrated_folders.retain(|folder| {
            !path_is_in_subtree(&decode_modified_utf7(folder), display_path, delimiter)
        });
        let mut removed_ids: Vec<String> = Vec::new();
        for email in state.emails.iter_mut() {
            let had_location = email.imap_locations.iter().any(|loc| {
                path_is_in_subtree(&decode_modified_utf7(&loc.folder), display_path, delimiter)
            });
            let in_view = is_custom_folder_id(&email.folder)
                && path_is_in_subtree(
                    email.folder.strip_prefix("imap:").unwrap_or(""),
                    display_path,
                    delimiter,
                );
            if !had_location && !in_view {
                continue;
            }
            email.imap_locations.retain(|loc| {
                !path_is_in_subtree(&decode_modified_utf7(&loc.folder), display_path, delimiter)
            });
            // Keep the legacy single-location fields pointing at a surviving
            // location (or cleared), never at the deleted folder.
            if let Some(legacy) = email.imap_folder.clone() {
                if path_is_in_subtree(&decode_modified_utf7(&legacy), display_path, delimiter) {
                    match email.imap_locations.first() {
                        Some(loc) => {
                            email.imap_folder = Some(loc.folder.clone());
                            email.imap_uid = loc.uid;
                            email.uid_validity = loc.uid_validity;
                        }
                        None => {
                            email.imap_folder = None;
                            email.imap_uid = None;
                            email.uid_validity = None;
                        }
                    }
                }
            }
            if email.imap_locations.is_empty() {
                removed_ids.push(email.id.clone());
            } else if in_view {
                let next_local =
                    local_id_for_server_folder(&defs, &email.imap_locations[0].folder.clone());
                email.remote_deleted = false;
                self.move_email(email, &next_local)?;
            } else {
                self.write_md(email)?;
            }
        }
        let removed = removed_ids.len();
        let removed_snapshots: Vec<Email> = state
            .emails
            .iter()
            .filter(|e| removed_ids.contains(&e.id))
            .cloned()
            .collect();
        if removed > 0 {
            state.emails.retain(|e| !removed_ids.contains(&e.id));
            state
                .pending_flag_ops
                .retain(|op| !removed_ids.contains(&op.email_id));
        }
        // Persist first, delete files after (see bulk delete).
        self.persist_locked(&state)?;
        for email in &removed_snapshots {
            self.remove_email_files(email);
        }
        Ok(removed)
    }

    /// Catalog copies WITHOUT bodies loaded (metadata only; use
    /// `email_by_id` / `get_thread` when the body is needed).
    pub fn emails_by_ids(&self, ids: &[String]) -> Vec<Email> {
        let state = self.state.read().unwrap();
        let mut seen: HashSet<&str> = HashSet::new();
        ids.iter()
            .filter(|id| seen.insert(id.as_str()))
            .filter_map(|id| state.emails.iter().find(|e| &e.id == id).cloned())
            .collect()
    }

    /// After a successful server-side move: point the local copy at the new
    /// folder/location. `new_location` is None when the new UID could not be
    /// determined yet; the next sync of the target folder reconciles it and
    /// .eml re-fetch falls back to Message-ID search meanwhile.
    pub fn apply_remote_move(
        &self,
        email_id: &str,
        target_local_folder: &str,
        source_server_folder: &str,
        new_location: Option<ImapLocation>,
        source_view: Option<&str>,
    ) -> Result<(), StoreError> {
        let mut state = self.state.write().unwrap();
        let defs = state.server_folders.clone();
        let email = state
            .emails
            .iter_mut()
            .find(|e| e.id == email_id)
            .ok_or(StoreError::EmailNotFound)?;
        email
            .imap_locations
            .retain(|loc| !folder_names_equal(&loc.folder, source_server_folder));
        if let Some(loc) = new_location {
            upsert_location(email, &loc.folder.clone(), loc.uid, loc.uid_validity);
        }
        email.remote_deleted = false;
        // Only the source copy moved: copies in other folders stay,
        // and the primary folder follows the surviving copy when
        // the target is trash/junk (see primary_after_move).
        let primary = primary_after_move(email, target_local_folder, &defs, source_view);
        self.set_primary_and_write(email, &primary, &defs)?;
        self.persist_locked(&state)?;
        Ok(())
    }

    /// Remove local copies after a successful server permanent delete.
    pub fn remove_emails(&self, ids: &[String]) -> Result<Vec<String>, StoreError> {
        let mut state = self.state.write().unwrap();
        let snapshots: Vec<Email> = state
            .emails
            .iter()
            .filter(|e| ids.contains(&e.id))
            .cloned()
            .collect();
        let removed: Vec<String> = snapshots.iter().map(|e| e.id.clone()).collect();
        if !removed.is_empty() {
            state.emails.retain(|e| !removed.contains(&e.id));
            // Queued flag write-backs for gone mail must not replay.
            state
                .pending_flag_ops
                .retain(|op| !removed.contains(&op.email_id));
            // Persist first, delete files after (see bulk delete).
            self.persist_locked(&state)?;
            for email in &snapshots {
                self.remove_email_files(email);
            }
        }
        Ok(removed)
    }

    /// Reconcile one synced folder against the UIDs currently on the server:
    /// locations whose UID vanished (moved away / expunged by another
    /// client) are dropped; only that location is removed, so a message
    /// still living in another synced folder keeps its local copy and the
    /// view follows it there.
    ///
    /// A message left with no locations at all follows the folder it
    /// vanished from: junk/trash deletions are followed locally (the
    /// local copy and its files are removed — junk/trash is where mail
    /// goes to be deleted), while every other folder keeps the local
    /// copy flagged `remote_deleted` (it may be the only copy).
    /// Already-flagged junk/trash mail with no locations left (flagged
    /// before follow-delete existed) is likewise removed when its
    /// folder next reconciles. Returns how many records changed.
    pub fn reconcile_folder(
        &self,
        server_folder: &str,
        present_uids: &HashSet<u32>,
        uid_validity: Option<u32>,
    ) -> Result<usize, StoreError> {
        let mut state = self.state.write().unwrap();
        let defs = state.server_folders.clone();
        let follow_view = follow_delete_view(&defs, server_folder);
        let mut changed = 0usize;
        let mut removed: Vec<Email> = Vec::new();
        for email in state.emails.iter_mut() {
            let had_location = email
                .imap_locations
                .iter()
                .any(|loc| folder_names_equal(&loc.folder, server_folder));
            if !had_location {
                // Flagged before follow-delete existed: no locations
                // remain to drop, but a junk/trash copy the server no
                // longer has should still disappear on reconcile.
                if let Some(view) = &follow_view {
                    if email.remote_deleted
                        && email.imap_locations.is_empty()
                        && &email.folder == view
                    {
                        removed.push(email.clone());
                        changed += 1;
                    }
                }
                continue;
            }
            let before = email.imap_locations.len();
            email.imap_locations.retain(|loc| {
                if !folder_names_equal(&loc.folder, server_folder) {
                    return true;
                }
                match (loc.uid, loc.uid_validity, uid_validity) {
                    // UIDVALIDITY changed: old UIDs are meaningless.
                    (Some(_), Some(old), Some(new)) if old != new => false,
                    (Some(uid), _, _) => present_uids.contains(&uid),
                    // No UID recorded: cannot prove disappearance; keep.
                    (None, _, _) => true,
                }
            });
            let locations_changed = email.imap_locations.len() != before;
            // The imap_uid/imap_folder mirror must follow the surviving
            // locations (preferring the current view's copy). It used
            // to stay pointing at the vanished copy, and a mirror-only
            // fix was not counted, so the report claimed reconciled=0
            // while records were stale.
            let mirror = email
                .imap_locations
                .iter()
                .find(|loc| local_id_for_server_folder(&defs, &loc.folder) == email.folder)
                .or_else(|| email.imap_locations.first())
                .cloned();
            let mirror_changed = match &mirror {
                Some(loc) => {
                    email.imap_uid != loc.uid
                        || email.uid_validity != loc.uid_validity
                        || email.imap_folder.as_deref() != Some(loc.folder.as_str())
                }
                None => email.imap_uid.is_some() || email.imap_folder.is_some(),
            };
            if !locations_changed && !mirror_changed {
                continue;
            }
            changed += 1;
            match &mirror {
                Some(loc) => {
                    email.imap_uid = loc.uid;
                    email.uid_validity = loc.uid_validity;
                    email.imap_folder = Some(loc.folder.clone());
                }
                None => {
                    email.imap_uid = None;
                    email.uid_validity = None;
                    email.imap_folder = None;
                }
            }
            if email.imap_locations.is_empty() {
                if follow_view.is_some() {
                    // Last location was junk/trash and it vanished
                    // server-side: follow the deletion locally.
                    removed.push(email.clone());
                    continue;
                }
                // Gone from the server (or moved to an unsynced folder).
                // Conservative: keep the local copy, flag it.
                email.remote_deleted = true;
            } else {
                email.remote_deleted = false;
                let folder_has_location = email.imap_locations.iter().any(|loc| {
                    local_id_for_server_folder(&defs, &loc.folder) == email.folder
                });
                if !folder_has_location {
                    let next_local =
                        local_id_for_server_folder(&defs, &email.imap_locations[0].folder.clone());
                    self.move_email(email, &next_local)?;
                    continue;
                }
            }
            self.write_md(email)?;
        }
        if !removed.is_empty() {
            let removed_ids: Vec<String> = removed.iter().map(|e| e.id.clone()).collect();
            state.emails.retain(|e| !removed_ids.contains(&e.id));
            // Queued flag write-backs for gone mail must not replay.
            state
                .pending_flag_ops
                .retain(|op| !removed_ids.contains(&op.email_id));
        }
        if changed > 0 {
            // Persist first, delete files after (see remove_emails):
            // a crash in between leaves orphan files, never an index
            // pointing at a body that is already gone.
            self.persist_locked(&state)?;
            for email in &removed {
                self.remove_email_files(email);
            }
        }
        Ok(changed)
    }


    // ------------------------------------------------------------------
    // Flag / label keyword sync (\\Seen, \\Flagged, $WMA1-* keywords)
    // ------------------------------------------------------------------
    pub fn label_sync_supported(&self) -> Option<bool> {
        self.state.read().unwrap().label_sync_supported
    }

    /// Record the keyword-support probe result. When the server cannot
    /// store custom keywords, queued keyword ops are dropped (labels stay
    /// local-only) instead of erroring on every action.
    pub fn set_label_sync_supported(&self, supported: Option<bool>) -> Result<(), StoreError> {
        let mut state = self.state.write().unwrap();
        if state.label_sync_supported == supported {
            return Ok(());
        }
        state.label_sync_supported = supported;
        if supported == Some(false) {
            for op in state.pending_flag_ops.iter_mut() {
                op.add.retain(|f| f.starts_with('\\'));
                op.remove.retain(|f| f.starts_with('\\'));
            }
            state
                .pending_flag_ops
                .retain(|op| !op.add.is_empty() || !op.remove.is_empty());
        }
        self.persist_locked(&state)
    }

    pub fn pending_flag_ops(&self) -> Vec<PendingFlagOp> {
        self.state.read().unwrap().pending_flag_ops.clone()
    }

    pub fn pending_flag_op_count(&self) -> usize {
        self.state.read().unwrap().pending_flag_ops.len()
    }

    /// Remove successfully written-back flags from the queue. Flags queued
    /// again in the meantime (same email, newer action) are kept.
    pub fn complete_flag_ops(
        &self,
        done: &[(String, Vec<String>, Vec<String>)],
    ) -> Result<(), StoreError> {
        if done.is_empty() {
            return Ok(());
        }
        let mut state = self.state.write().unwrap();
        for (email_id, add, remove) in done {
            if let Some(op) = state.pending_flag_ops.iter_mut().find(|op| &op.email_id == email_id) {
                op.add.retain(|f| !add.iter().any(|done| done.eq_ignore_ascii_case(f)));
                op.remove.retain(|f| !remove.iter().any(|done| done.eq_ignore_ascii_case(f)));
            }
        }
        state
            .pending_flag_ops
            .retain(|op| !op.add.is_empty() || !op.remove.is_empty());
        self.persist_locked(&state)
    }

    pub fn flags_migrated(&self) -> bool {
        self.state.read().unwrap().flags_migrated
    }

    /// Record migration coverage for the folders synced in this run;
    /// flips the global flag once every checked folder is covered.
    pub fn mark_flags_migrated(
        &self,
        covered_folders: &[String],
        checked_folders: &[String],
    ) -> Result<(), StoreError> {
        let mut state = self.state.write().unwrap();
        for folder in covered_folders {
            if !state
                .flags_migrated_folders
                .iter()
                .any(|f| folder_names_equal(f, folder))
            {
                state.flags_migrated_folders.push(folder.clone());
            }
        }
        if checked_folders.iter().all(|checked| {
            state
                .flags_migrated_folders
                .iter()
                .any(|f| folder_names_equal(f, checked))
        }) {
            state.flags_migrated = true;
        }
        self.persist_locked(&state)
    }

    /// UID -> email id for messages known to live in one server folder,
    /// so flag reconcile only fetches FLAGS for mail we actually hold.
    pub fn known_uid_map(&self, server_folder: &str, uid_validity: Option<u32>) -> HashMap<u32, String> {
        let state = self.state.read().unwrap();
        let mut map: HashMap<u32, String> = HashMap::new();
        let mut ambiguous: HashSet<u32> = HashSet::new();
        for email in &state.emails {
            for loc in &email.imap_locations {
                if !folder_names_equal(&loc.folder, server_folder) {
                    continue;
                }
                if let (Some(saved), Some(current)) = (loc.uid_validity, uid_validity) {
                    if saved != current {
                        continue;
                    }
                }
                if let Some(uid) = loc.uid {
                    match map.get(&uid) {
                        Some(existing) if existing != &email.id => {
                            ambiguous.insert(uid);
                        }
                        _ => {
                            map.insert(uid, email.id.clone());
                        }
                    }
                }
            }
        }
        // A UID claimed by two records cannot be attributed safely;
        // applying its flags to either could corrupt the other.
        for uid in ambiguous {
            map.remove(&uid);
        }
        map
    }

    /// One-time migration diff: local read/star/label state that the
    /// server does not have yet, queued as add-only ops (union semantics:
    /// migration never removes server state another client may have set
    /// more recently). Returns how many messages got queued ops.
    pub fn queue_flag_migration(
        &self,
        entries: &[ServerFlagEntry],
        include_labels: bool,
    ) -> Result<usize, StoreError> {
        let mut state = self.state.write().unwrap();
        let defs = label_defs(&state).to_vec();
        let mut by_id: HashMap<&str, &ServerFlagEntry> = HashMap::new();
        for entry in entries {
            by_id.entry(entry.email_id.as_str()).or_insert(entry);
        }
        let mut queued = 0usize;
        let emails: Vec<Email> = state
            .emails
            .iter()
            .filter(|e| by_id.contains_key(e.id.as_str()))
            .cloned()
            .collect();
        for email in &emails {
            if email.imap_locations.is_empty() || email.remote_deleted {
                continue;
            }
            let Some(entry) = by_id.get(email.id.as_str()) else {
                continue;
            };
            let mut add: Vec<String> = Vec::new();
            if email.read && !entry.seen {
                add.push("\\Seen".to_string());
            }
            if email.starred && !entry.flagged {
                add.push("\\Flagged".to_string());
            }
            if include_labels {
                for label_id in &email.labels {
                    if let Some(def) = defs.iter().find(|d| &d.id == label_id) {
                        let kw = encode_label_keyword(&def.name, &def.color);
                        let already = entry.keywords.iter().any(|k| {
                            k == &kw
                                || decode_label_keyword(k)
                                    .map(|(name, _)| name.eq_ignore_ascii_case(&def.name))
                                    .unwrap_or(false)
                                || thunderbird_label(k)
                                    .map(|(name, _)| name.eq_ignore_ascii_case(&def.name))
                                    .unwrap_or(false)
                        });
                        if !already {
                            add.push(kw);
                        }
                    }
                }
            }
            if !add.is_empty() {
                queued += 1;
                queue_flag_op(
                    &mut state,
                    &email.id,
                    true,
                    false,
                    &add,
                    &[],
                );
            }
        }
        if queued > 0 {
            self.persist_locked(&state)?;
        }
        Ok(queued)
    }

    /// Apply server flag state fetched during sync. Server is
    /// authoritative for read/star, and for labels when
    /// `labels_authoritative` (keyword-capable server; pending local ops
    /// are flushed before this runs, so local changes are already on the
    /// server). Label definitions are rebuilt from keywords: unknown
    /// names are created, and when the same name exists with several
    /// colors (two computers recolored it), the color carried by the
    /// most messages wins (ties: smallest hex) and minority keyword
    /// variants are returned as normalization writes so all copies
    /// converge. Copies of one message in several folders are unioned.
    pub fn apply_server_flags(
        &self,
        entries: &[ServerFlagEntry],
        labels_authoritative: bool,
    ) -> Result<FlagApplyReport, StoreError> {
        // Merge duplicate entries (same message in several folders).
        let mut merged: HashMap<String, ServerFlagEntry> = HashMap::new();
        for entry in entries {
            let slot = merged
                .entry(entry.email_id.clone())
                .or_insert_with(|| ServerFlagEntry {
                    email_id: entry.email_id.clone(),
                    seen: false,
                    flagged: false,
                    keywords: Vec::new(),
                });
            slot.seen |= entry.seen;
            slot.flagged |= entry.flagged;
            for kw in &entry.keywords {
                if !slot.keywords.contains(kw) {
                    slot.keywords.push(kw.clone());
                }
            }
        }

        // Canonical color per label name from our keywords.
        let mut color_votes: HashMap<String, HashMap<String, usize>> = HashMap::new();
        for entry in merged.values() {
            for kw in &entry.keywords {
                if let Some((name, color)) = decode_label_keyword(kw) {
                    *color_votes
                        .entry(name.to_ascii_lowercase())
                        .or_default()
                        .entry(color)
                        .or_insert(0) += 1;
                }
            }
        }
        let canonical_color = |name: &str| -> Option<String> {
            color_votes.get(&name.to_ascii_lowercase()).and_then(|votes| {
                votes
                    .iter()
                    .max_by(|a, b| a.1.cmp(b.1).then_with(|| b.0.cmp(a.0)))
                    .map(|(color, _)| color.clone())
            })
        };

        let mut state = self.state.write().unwrap();
        let mut report = FlagApplyReport::default();
        let mut defs_changed = false;
        // Repair split labels first (same name, two ids), remapping
        // mounts, so the keyword pass below sees one definition.
        {
            let mut labels = state.labels.clone().unwrap_or_default();
            if merge_same_name_labels(&mut labels, &mut state.emails) {
                state.labels = Some(labels);
                defs_changed = true;
            }
        }

        // Ensure a definition for every label name the server carries
        // on a message we actually hold (stale entries for deleted mail
        // must not resurrect orphan label definitions).
        let live_ids: HashSet<String> = state
            .emails
            .iter()
            .filter(|e| !e.imap_locations.is_empty() && !e.remote_deleted)
            .map(|e| e.id.clone())
            .collect();
        // Rebuild placeholder candidates per label name (see adoption
        // below), computed before the mutable defs borrow.
        let placeholder_by_name: HashMap<String, String> = {
            let placeholder_ids: HashSet<&str> = label_defs(&state)
                .iter()
                .filter(|d| d.name == d.id)
                .map(|d| d.id.as_str())
                .collect();
            let mut counts: HashMap<(String, String), usize> = HashMap::new();
            for entry in merged.values() {
                let Some(email) = state.emails.iter().find(|e| e.id == entry.email_id) else {
                    continue;
                };
                for kw in &entry.keywords {
                    if let Some((name, _)) = decode_label_keyword(kw) {
                        for label_id in &email.labels {
                            if placeholder_ids.contains(label_id.as_str()) {
                                *counts
                                    .entry((name.to_ascii_lowercase(), label_id.clone()))
                                    .or_insert(0) += 1;
                            }
                        }
                    }
                }
            }
            let mut best: HashMap<String, (String, usize)> = HashMap::new();
            for ((name, id), n) in counts {
                let slot = best.entry(name).or_insert_with(|| (id.clone(), 0));
                if n > slot.1 {
                    *slot = (id, n);
                }
            }
            best.into_iter().map(|(name, (id, _))| (name, id)).collect()
        };
        let mut name_to_id: HashMap<String, String> = HashMap::new();
        for entry in merged.values().filter(|e| live_ids.contains(e.email_id.as_str())) {
            for kw in &entry.keywords {
                let decoded = decode_label_keyword(kw)
                    .map(|(name, color)| (name, Some(color)))
                    .or_else(|| {
                        thunderbird_label(kw).map(|(name, color)| (name.to_string(), Some(color.to_string())))
                    });
                let Some((name, kw_color)) = decoded else { continue };
                let key = name.to_ascii_lowercase();
                if name_to_id.contains_key(&key) {
                    continue;
                }
                let defs = state.labels.get_or_insert_with(Vec::new);
                if let Some(def) = defs.iter_mut().find(|d| d.name.eq_ignore_ascii_case(&name)) {
                    // Server keyword color wins over the local definition.
                    if let Some(color) = canonical_color(&name) {
                        if def.color != color {
                            def.color = color;
                            defs_changed = true;
                        }
                    }
                    name_to_id.insert(key, def.id.clone());
                } else if let Some(placeholder_id) =
                    placeholder_by_name.get(&key).cloned()
                {
                    let color = canonical_color(&name)
                        .or(kw_color)
                        .unwrap_or_else(|| "#1E5B48".to_string());
                    if let Some(def) = defs.iter_mut().find(|d| d.id == placeholder_id) {
                        def.name = name.clone();
                        def.color = color;
                    }
                    name_to_id.insert(key, placeholder_id);
                    defs_changed = true;
                } else {
                    let color = canonical_color(&name)
                        .or(kw_color)
                        .unwrap_or_else(|| "#1E5B48".to_string());
                    let def = LabelDef {
                        id: new_id("lbl"),
                        name: name.clone(),
                        color,
                    };
                    name_to_id.insert(key, def.id.clone());
                    defs.push(def);
                    defs_changed = true;
                }
            }
        }

        for email in state.emails.iter_mut() {
            let Some(entry) = merged.get(&email.id) else { continue };
            if email.imap_locations.is_empty() || email.remote_deleted {
                continue;
            }
            let mut touched = false;
            if email.read != entry.seen {
                email.read = entry.seen;
                touched = true;
            }
            if email.starred != entry.flagged {
                email.starred = entry.flagged;
                touched = true;
            }
            // Label ids carried by the server keywords.
            let mut server_label_ids: Vec<String> = Vec::new();
            for kw in &entry.keywords {
                let name = decode_label_keyword(kw)
                    .map(|(name, _)| name)
                    .or_else(|| thunderbird_label(kw).map(|(name, _)| name.to_string()));
                if let Some(name) = name {
                    if let Some(id) = name_to_id.get(&name.to_ascii_lowercase()) {
                        if !server_label_ids.contains(id) {
                            server_label_ids.push(id.clone());
                        }
                    }
                }
                // Minority color variant: normalize on the server.
                if labels_authoritative {
                    if let Some((name, color)) = decode_label_keyword(kw) {
                        if let Some(canonical) = canonical_color(&name) {
                            if canonical != color {
                                report.normalize_ops.push(KeywordNormalizeOp {
                                    email_id: email.id.clone(),
                                    locations: email.imap_locations.clone(),
                                    add: encode_label_keyword(&name, &canonical),
                                    remove: kw.clone(),
                                });
                            }
                        }
                    }
                }
            }
            let new_labels = if labels_authoritative {
                server_label_ids
            } else {
                let mut union = email.labels.clone();
                for id in server_label_ids {
                    if !union.contains(&id) {
                        union.push(id);
                    }
                }
                union
            };
            let mut sorted_old = email.labels.clone();
            let mut sorted_new = new_labels.clone();
            sorted_old.sort();
            sorted_new.sort();
            if sorted_old != sorted_new {
                email.labels = new_labels;
                touched = true;
            }
            if touched {
                self.write_md(email)?;
                report.changed += 1;
            }
        }
        if report.changed > 0 || defs_changed {
            self.persist_locked(&state)?;
        }
        Ok(report)
    }

    // ------------------------------------------------------------------
    // IMAP import
    // ------------------------------------------------------------------
    /// Content fingerprint equality for same-Message-ID copies whose
    /// raw bytes differ only because a server rewrote headers between
    /// folders (Received/X- labels). Sender, subject, date, body and
    /// attachment bytes must all match; anything less is a different
    /// message that happens to reuse the Message-ID.
    fn same_content_fingerprint(&self, existing: &Email, msg: &IncomingMessage) -> bool {
        if !existing.from.email.eq_ignore_ascii_case(&msg.from.email)
            || existing.subject != msg.subject
            || (existing.date.timestamp() != msg.date.timestamp()
                && !existing.date_suspect
                && !msg.date_suspect)
            || existing.attachments.len() != msg.attachments.len()
        {
            return false;
        }
        // Body lives in the vault `.md` (v2). If it cannot be read,
        // do not claim sameness: keeping both copies is the safe
        // side of a same-Message-ID collision.
        let mut existing = existing.clone();
        if self.load_body(&mut existing).is_err()
            || normalize_body_for_fingerprint(&existing.body_md)
                != normalize_body_for_fingerprint(&msg.body_md)
        {
            return false;
        }
        let existing = &existing;
        existing.attachments.iter().zip(msg.attachments.iter()).all(|(stored, incoming)| {
            if stored.name != incoming.name || stored.size != incoming.bytes.len() as u64 {
                return false;
            }
            let path = self.attachment_path(existing, stored);
            match fs::read(&path) {
                Ok(bytes) => {
                    hex::encode(Sha256::digest(&bytes)) == hex::encode(Sha256::digest(&incoming.bytes))
                }
                Err(_) => false,
            }
        })
    }


    /// Probe describing a server copy that may be the auto-saved twin
    /// of a locally finalized Sent message.
    fn sent_copy_probe<'a>(
        from_email: &'a str,
        to: &'a [Contact],
        cc: &'a [Contact],
        subject: &'a str,
        date: DateTime<Utc>,
        snippet: &'a str,
        attachments: Vec<(String, u64, String)>,
    ) -> SentCopyProbe<'a> {
        SentCopyProbe { from_email, to, cc, subject, date, snippet, attachments }
    }

    /// Some SMTP servers (Outlook.com / Microsoft 365) rewrite the
    /// Message-ID on submission and auto-save the message to Sent, so
    /// the synced Sent/INBOX copies never match the locally finalized
    /// Sent copy by Message-ID and dedup kept both. Recognise that
    /// twin by content instead: same sender (the account itself),
    /// recipients, subject, snippet, attachment names+sizes, and a
    /// Date within 15 minutes of the local send time (the server
    /// Date is stamped seconds after prepare; the window only
    /// absorbs auth/clock slack). Anything less exact stays a
    /// separate message.
    fn local_sent_copy_matches(
        local: &Email,
        probe: &SentCopyProbe,
        account_email: &str,
        require_local_only: bool,
    ) -> bool {
        if local.folder != "sent" || local.remote_deleted {
            return false;
        }
        if require_local_only
            && (!local.imap_locations.is_empty() || local.raw_sha256.is_some())
        {
            return false;
        }
        let account = account_email.trim();
        if account.is_empty()
            || !probe.from_email.eq_ignore_ascii_case(account)
            || !local.from.email.eq_ignore_ascii_case(probe.from_email)
        {
            return false;
        }
        let subject_matches = local.subject == probe.subject
            || (local.subject == "（無主旨）" && probe.subject.trim().is_empty());
        if !subject_matches || local.snippet != probe.snippet {
            return false;
        }
        if (local.date - probe.date).num_seconds().abs() > 15 * 60 {
            return false;
        }
        let email_set = |contacts: &[Contact]| -> HashSet<String> {
            contacts
                .iter()
                .map(|c| c.email.trim().to_ascii_lowercase())
                .filter(|e| !e.is_empty())
                .collect()
        };
        if email_set(&local.to) != email_set(probe.to)
            || email_set(&local.cc) != email_set(probe.cc)
        {
            return false;
        }
        let mut local_atts: Vec<(String, u64)> = local
            .attachments
            .iter()
            .map(|a| (a.name.clone(), a.size))
            .collect();
        local_atts.sort();
        let mut probe_atts: Vec<(String, u64)> = probe
            .attachments
            .iter()
            .map(|(name, size, _)| (name.clone(), *size))
            .collect();
        probe_atts.sort();
        if local_atts == probe_atts {
            return true;
        }
        // Forward-original adds the .eml and RSVP adds the .ics at
        // SMTP time only; the local Sent copy never listed them.
        // Allow exactly one such extra server-side part.
        if probe_atts.len() == local_atts.len() + 1 {
            if let Some(extra) = probe.attachments.iter().find(|(name, size, mime)| {
                (mime.eq_ignore_ascii_case("message/rfc822")
                    || mime.to_ascii_lowercase().starts_with("text/calendar")
                    || name.to_ascii_lowercase().ends_with(".eml")
                    || name.to_ascii_lowercase().ends_with(".ics"))
                    && !local_atts.contains(&(name.clone(), *size))
            }) {
                let mut trimmed = probe_atts.clone();
                if let Some(pos) = trimmed.iter().position(|a| a == &(extra.0.clone(), extra.1)) {
                    trimmed.remove(pos);
                    return trimmed == local_atts;
                }
            }
        }
        false
    }

    /// Closest-date local-only Sent copy matching `probe`, if any.
    /// Two identical sends inside the window each claim one local
    /// copy (the first merge records locations, so it no longer
    /// qualifies), keeping the count right.
    fn find_local_sent_copy(
        emails: &[Email],
        probe: &SentCopyProbe,
        account_email: &str,
    ) -> Option<usize> {
        emails
            .iter()
            .enumerate()
            .filter(|(_, e)| Self::local_sent_copy_matches(e, probe, account_email, true))
            .min_by_key(|(_, e)| (e.date - probe.date).num_seconds().abs())
            .map(|(pos, _)| pos)
    }

    /// Merge messages fetched from IMAP into the Markdown vault. Messages are deduplicated
    /// by Message-ID (or content hash) and grouped into threads by References / subject.
    pub fn import_incoming(&self, messages: Vec<IncomingMessage>) -> Result<ImportReport, StoreError> {
        let mut report = ImportReport::default();
        if messages.is_empty() {
            return Ok(report);
        }
        let account_email = self.settings.read().unwrap().email.clone();
        let mut state = self.state.write().unwrap();
        let defs = state.server_folders.clone();
        let mut changed = false;

        for msg in messages {
            // Identity: Message-ID (case-insensitive) or content hash.
            // The same Message-ID with *different* content is a
            // different message (a forged copy reusing a real MID must
            // not silently swallow — or be swallowed by — the real
            // one): both are kept, the later one under a
            // content-derived id. Existing ids never change: a legacy
            // mail imported under a mixed-case MID keeps its id, found
            // via the MID match rather than the recomputed hash.
            let dedupe_key = msg.dedupe_key.to_ascii_lowercase();
            let base_id = format!("m-{}", short_hash(&dedupe_key));
            let split_id = format!("m-{}", short_hash(&format!("{dedupe_key}#{}", msg.raw_sha256)));
            let candidates: Vec<usize> = state
                .emails
                .iter()
                .enumerate()
                .filter(|(_, e)| {
                    e.id == base_id
                        || e.id == split_id
                        || match (&e.message_id, &msg.message_id) {
                            (Some(existing_mid), Some(mid)) => {
                                existing_mid.eq_ignore_ascii_case(mid)
                            }
                            _ => false,
                        }
                })
                .map(|(pos, _)| pos)
                .collect();
            let probe_snippet = if msg.body_md.trim().is_empty() {
                "（無內文）".to_string()
            } else {
                make_snippet(msg.body_md.trim())
            };
            let probe = Self::sent_copy_probe(
                &msg.from.email,
                &msg.to,
                &msg.cc,
                &msg.subject,
                msg.date,
                &probe_snippet,
                msg.attachments
                    .iter()
                    .map(|a| (a.name.clone(), a.bytes.len() as u64, a.mime.clone()))
                    .collect(),
            );
            // Our own Sent copy (local-only first) whose server twin
            // this is: merge even though the Sent/INBOX raw bytes,
            // converted body and exact Date differ from the local
            // Markdown original — the strict fingerprint below
            // would split the INBOX copy into a duplicate.
            let twin_pos = [true, false].iter().find_map(|&local_only| {
                candidates.iter().copied().find(|&pos| {
                    Self::local_sent_copy_matches(
                        &state.emails[pos],
                        &probe,
                        &account_email,
                        local_only,
                    )
                })
            });
            let merge_pos = twin_pos.or_else(|| {
                candidates.iter().copied().find(|&pos| {
                    let existing = &state.emails[pos];
                    existing.id == split_id
                        || msg.message_id.is_none()
                        || match &existing.raw_sha256 {
                            // Same raw bytes: same message in another folder.
                            Some(hash) => {
                                hash.eq_ignore_ascii_case(&msg.raw_sha256)
                                    || self.same_content_fingerprint(existing, &msg)
                            }
                            // Legacy mail without a raw hash: merge
                            // conservatively instead of splitting a real
                            // message in two on suspicion.
                            None => true,
                        }
                })
            });
            // Server rewrote the Message-ID (Outlook submission):
            // no MID candidate exists, but this may be the
            // auto-saved twin of our own locally finalized Sent
            // copy. Merge into that copy instead of duplicating it
            // in Sent (and hiding the INBOX location behind the
            // Sent primary folder).
            let merge_pos = merge_pos.or_else(|| {
                if msg.local_only || !candidates.is_empty() {
                    return None;
                }
                Self::find_local_sent_copy(&state.emails, &probe, &account_email)
            });
            let merge_is_sent_twin = merge_pos.is_some_and(|pos| {
                Self::local_sent_copy_matches(&state.emails[pos], &probe, &account_email, false)
            });
            let id = match merge_pos {
                Some(pos) => state.emails[pos].id.clone(),
                None if candidates.is_empty() => base_id,
                None => split_id,
            };
            if msg.local_only && merge_pos.is_some() {
                // Already have this message (synced or previously
                // imported): a local .eml copy must not add a fake
                // server location or flip read/star state.
                report.skipped += 1;
                continue;
            }
            if let Some(existing) = merge_pos.map(|pos| &mut state.emails[pos]) {
                let mut touched = false;
                // Multi-folder: record this server location alongside any
                // others (same message in several folders = one local copy).
                // Read/starred are NOT overwritten: they are import-time
                // state, and another folder's copy must not flip them.
                let was_local_only_sent = existing.folder == "sent"
                    && existing.imap_locations.is_empty()
                    && existing.raw_sha256.is_none();
                let before_locations = existing.imap_locations.clone();
                upsert_location(existing, &msg.folder, msg.imap_uid, msg.uid_validity);
                if was_local_only_sent {
                    // Adopt the server Message-ID (the server may
                    // have rewritten ours on submission) so the
                    // other folder's copy dedupes by MID from now
                    // on, and replies thread onto this copy.
                    if let Some(mid) = &msg.message_id {
                        if existing.message_id.as_deref() != Some(mid.as_str()) {
                            existing.message_id = Some(mid.clone());
                            touched = true;
                        }
                    }
                    // Self-sent mail arriving in INBOX unread must
                    // surface as unread there; the Sent copy being
                    // read must not mask it. (One local copy cannot
                    // be read in Sent and unread in INBOX; unread
                    // wins so the inbox copy is noticed.)
                }
                if merge_is_sent_twin
                    && msg.local_folder == "inbox"
                    && !msg.read
                    && existing.read
                {
                    existing.read = false;
                    touched = true;
                }
                if existing.imap_locations != before_locations {
                    touched = true;
                }
                if existing.remote_deleted {
                    existing.remote_deleted = false;
                    touched = true;
                }
                if existing.imap_uid.is_none() && msg.imap_uid.is_some() {
                    existing.imap_uid = msg.imap_uid;
                    existing.uid_validity = msg.uid_validity;
                    existing.imap_folder = Some(msg.folder.clone());
                    existing.raw_sha256 = Some(msg.raw_sha256.clone());
                    existing.raw_size = Some(msg.raw_size);
                    touched = true;
                }
                if existing.raw_sha256.is_none() {
                    // Backfill so future same-MID copies can be told
                    // apart by content (see identity check above).
                    existing.raw_sha256 = Some(msg.raw_sha256.clone());
                    existing.raw_size = Some(msg.raw_size);
                    touched = true;
                }
                // Local view follows the message when its previous folder
                // no longer holds a server location (moved on the server),
                // but a deliberate local placement (archive/trash/...) whose
                // location still exists is kept.
                let folder_has_location = existing
                    .imap_locations
                    .iter()
                    .any(|loc| local_id_for_server_folder(&defs, &loc.folder) == existing.folder);
                if !folder_has_location
                    && existing.folder != msg.local_folder
                    && !matches!(existing.folder.as_str(), "trash" | "junk" | "drafts" | "sent")
                {
                    let snapshot_folder = existing.folder.clone();
                    let _ = snapshot_folder;
                    self.move_email(existing, &msg.local_folder)?;
                    touched = true;
                }
                if existing.account_key.is_none() && msg.account_key.is_some() {
                    existing.account_key = msg.account_key.clone();
                    touched = true;
                }
                if existing.reply_to.is_empty() && !msg.reply_to.is_empty() {
                    existing.reply_to = msg.reply_to.clone();
                    touched = true;
                }
                if existing.from_all.len() < msg.from_all.len() {
                    existing.from_all = msg.from_all.clone();
                    touched = true;
                }
                if existing.calendar.is_none() && msg.calendar.is_some() {
                    existing.calendar = msg.calendar.clone();
                    touched = true;
                }
                if existing.auth.is_none() && msg.auth.is_some() {
                    existing.auth = msg.auth.clone();
                    touched = true;
                }
                // Sent-copy merge: the locally finalized Sent mail may
                // lack attachments the server copy has (e.g. sent from
                // another client, or finalize raced the upload). Backfill
                // any incoming attachment not already present (name+size)
                // instead of keeping a permanently incomplete copy.
                for (idx, incoming_att) in msg.attachments.iter().enumerate() {
                    let present = existing.attachments.iter().any(|a| {
                        a.name == incoming_att.name
                            && a.size == incoming_att.bytes.len() as u64
                    });
                    if present {
                        continue;
                    }
                    let att_id = format!(
                        "att-{}",
                        short_hash(&format!("{}:{}:{}", existing.id, idx, incoming_att.name))
                    );
                    if existing.attachments.iter().any(|a| a.id == att_id) {
                        continue;
                    }
                    let (kind, office) = attachment_kind(&incoming_att.mime, &incoming_att.name);
                    let attachment = Attachment {
                        id: att_id,
                        name: incoming_att.name.clone(),
                        mime: incoming_att.mime.clone(),
                        size: incoming_att.bytes.len() as u64,
                        kind,
                        office,
                        content_id: incoming_att.content_id.clone(),
                    };
                    let path = self.attachment_path(existing, &attachment);
                    if let Some(parent) = path.parent() {
                        fs::create_dir_all(parent)?;
                    }
                    write_atomic(&path, &incoming_att.bytes)?;
                    existing.attachments.push(attachment);
                    touched = true;
                }
                // Re-import of a known message (another folder, or
                // a re-sync after a converter upgrade): refresh the
                // HTML sidecar and re-convert the body so old mail
                // gains tables/images without a duplicate copy.
                if let Some(html) = &msg.body_html {
                    self.write_html_sidecar(&existing.id.clone(), html)?;
                    for incoming in &msg.attachments {
                        if incoming.content_id.is_none() {
                            continue;
                        }
                        if let Some(att) = existing
                            .attachments
                            .iter_mut()
                            .find(|a| a.name == incoming.name && a.size == incoming.bytes.len() as u64)
                        {
                            if att.content_id != incoming.content_id {
                                att.content_id = incoming.content_id.clone();
                                touched = true;
                            }
                        }
                    }
                    let cid_map: Vec<(String, String)> = existing
                        .attachments
                        .iter()
                        .filter_map(|a| a.content_id.clone().map(|cid| (cid, a.id.clone())))
                        .collect();
                    let new_body = rewrite_cid_refs(msg.body_md.trim(), &existing.id.clone(), &cid_map);
                    let mut with_body = existing.clone();
                    // A locally finalized Sent copy keeps its
                    // original Markdown; the server twin's
                    // HTML-converted body is lossier. The HTML
                    // sidecar above still records the original.
                    if !merge_is_sent_twin
                        && self.load_body(&mut with_body).is_ok()
                        && with_body.body_md.trim() != new_body
                    {
                        existing.body_md = new_body.clone();
                        existing.body_loaded = true;
                        existing.snippet = if new_body.is_empty() {
                            "（無內文）".to_string()
                        } else {
                            make_snippet(&new_body)
                        };
                        touched = true;
                    }
                }
                if touched {
                    self.write_md(existing)?;
                    changed = true;
                    report.updated += 1;
                } else {
                    report.skipped += 1;
                }
                continue;
            }

            // Rebuild label mounts (and definitions) from server keywords,
            // so a fresh vault on a new computer gets its labels back.
            let mut imported_labels: Vec<String> = Vec::new();
            for kw in &msg.keywords {
                let decoded = decode_label_keyword(kw)
                    .or_else(|| thunderbird_label(kw).map(|(name, color)| (name.to_string(), color.to_string())));
                if let Some((name, color)) = decoded {
                    let defs = state.labels.get_or_insert_with(Vec::new);
                    let id = match defs.iter().find(|d| d.name.eq_ignore_ascii_case(&name)) {
                        Some(def) => def.id.clone(),
                        None => {
                            let def = LabelDef { id: new_id("lbl"), name, color };
                            let id = def.id.clone();
                            defs.push(def);
                            id
                        }
                    };
                    if !imported_labels.contains(&id) {
                        imported_labels.push(id);
                    }
                }
            }
            let thread_id =
                resolve_import_thread_id(&state.emails, &msg, &id, &account_email);
            let body = msg.body_md.trim().to_string();
            let snippet = if body.is_empty() { "（無內文）".to_string() } else { make_snippet(&body) };
            let from = if msg.from.email.trim().is_empty() {
                Contact::new("未知寄件人", "unknown@localhost")
            } else {
                msg.from.clone()
            };
            let mut email = Email {
                id: id.clone(),
                thread_id,
                folder: msg.local_folder.clone(),
                from,
                from_all: msg.from_all.clone(),
                reply_to: msg.reply_to.clone(),
                to: msg.to.clone(),
                cc: msg.cc.clone(),
                bcc: vec![],
                subject: msg.subject.clone(),
                snippet,
                date: msg.date,
                date_suspect: msg.date_suspect,
                read: msg.read,
                starred: msg.starred,
                important: false,
                labels: imported_labels,
                attachments: vec![],
                category: "primary".to_string(),
                cover: None,
                message_id: msg.message_id.clone(),
                imap_uid: msg.imap_uid,
                uid_validity: msg.uid_validity,
                imap_folder: if msg.local_only { None } else { Some(msg.folder.clone()) },
                imap_locations: if msg.local_only {
                    Vec::new()
                } else {
                    vec![ImapLocation { folder: msg.folder.clone(), uid: msg.imap_uid, uid_validity: msg.uid_validity }]
                },
                account_key: if msg.local_only {
                    None
                } else {
                        msg.account_key.clone().or_else(|| {
                            let settings = self.settings.read().unwrap();
                            if settings.imap_configured() {
                                Some(settings.account_key())
                            } else {
                                None
                            }
                        })
                    },
                remote_deleted: false,
                raw_sha256: Some(msg.raw_sha256.clone()),
                raw_size: Some(msg.raw_size),
                calendar: msg.calendar.clone(),
                auth: msg.auth.clone(),
                body_md: body,
            has_html: false,
            body_loaded: true,
            };

            // Calendar invite updates: same UID with a higher SEQUENCE (or a
            // CANCEL) supersedes older cards; an older update arriving late
            // is itself marked superseded. Cards stay in the thread either way.
            if let Some(invite) = &email.calendar {
                if !invite.uid.is_empty() {
                    let uid = invite.uid.clone();
                    let seq = invite.sequence;
                    let is_cancel = invite.method.eq_ignore_ascii_case("CANCEL");
                    let mut incoming_superseded = false;
                    for other in state.emails.iter_mut() {
                        let Some(other_inv) = other.calendar.as_mut() else { continue };
                        if other_inv.uid != uid {
                            continue;
                        }
                        if seq > other_inv.sequence || (is_cancel && seq >= other_inv.sequence) {
                            if !other_inv.superseded {
                                other_inv.superseded = true;
                                let snapshot = other.clone();
                                self.write_md(&snapshot)?;
                            }
                        } else if other_inv.sequence > seq
                            || (other_inv.method.eq_ignore_ascii_case("CANCEL")
                                && other_inv.sequence >= seq
                                && !is_cancel)
                        {
                            incoming_superseded = true;
                        }
                    }
                    if incoming_superseded {
                        if let Some(inv) = email.calendar.as_mut() {
                            inv.superseded = true;
                        }
                    }
                }
            }

            for (idx, incoming_att) in msg.attachments.iter().enumerate() {
                let att_id = format!("att-{}", short_hash(&format!("{}:{}:{}", email.id, idx, incoming_att.name)));
                let (kind, office) = attachment_kind(&incoming_att.mime, &incoming_att.name);
                let attachment = Attachment {
                    id: att_id,
                    name: incoming_att.name.clone(),
                    mime: incoming_att.mime.clone(),
                    size: incoming_att.bytes.len() as u64,
                    kind,
                    office,
                    content_id: incoming_att.content_id.clone(),
                };
                let path = self.attachment_path(&email, &attachment);
                if let Some(parent) = path.parent() {
                    fs::create_dir_all(parent)?;
                }
                write_atomic(&path, &incoming_att.bytes)?;
                email.attachments.push(attachment);
            }

            // Inline CID images: point the Markdown at the local
            // attachment URL so the reader can actually load them.
            let cid_map: Vec<(String, String)> = email
                .attachments
                .iter()
                .filter_map(|a| a.content_id.clone().map(|cid| (cid, a.id.clone())))
                .collect();
            if !cid_map.is_empty() {
                email.body_md = rewrite_cid_refs(&email.body_md, &email.id.clone(), &cid_map);
            }
            if let Some(html) = &msg.body_html {
                self.write_html_sidecar(&email.id.clone(), html)?;
                email.has_html = true;
            }
            self.write_md(&email)?;
            strip_body(&mut email);
            state.emails.push(email);
            report.added += 1;
            changed = true;
        }

        if changed {
            self.persist_locked(&state)?;
        }
        Ok(report)
    }

    // ------------------------------------------------------------------
    // Attachments & OnlyOffice
    // ------------------------------------------------------------------
    pub fn attachment(&self, email_id: &str, attachment_id: &str) -> Result<(Email, Attachment, PathBuf), StoreError> {
        if !is_safe_path_id(email_id) || !is_safe_path_id(attachment_id) {
            return Err(StoreError::AttachmentNotFound);
        }
        let state = self.state.read().unwrap();
        let email = state.emails.iter().find(|e| e.id == email_id).ok_or(StoreError::EmailNotFound)?;
        let attachment = email
            .attachments
            .iter()
            .find(|a| a.id == attachment_id)
            .ok_or(StoreError::AttachmentNotFound)?;
        let path = self.attachment_path(email, attachment);
        if !path.exists() {
            return Err(StoreError::AttachmentNotFound);
        }
        Ok((email.clone(), attachment.clone(), path))
    }

    pub fn create_editor_session(&self, email_id: &str, attachment_id: &str, mode: Option<&str>) -> Result<EditorSession, StoreError> {
        let cfg = self.onlyoffice.as_ref().ok_or(OfficeError::Disabled)?;
        let (email, attachment, path) = self.attachment(email_id, attachment_id)?;
        let meta = fs::metadata(&path)?;
        let mtime = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let stamp = format!("{}-{}", meta.len(), mtime);
        let settings = self.settings.read().unwrap().clone();
        let session = office::build_editor_session(
            cfg,
            &email.id,
            &attachment,
            &stamp,
            mode,
            &settings.display_name(),
            &settings.email,
        )?;
        self.register_office_session(&email.id, &attachment.id, &session);
        Ok(session)
    }

    /// Build an OnlyOffice session for a staged compose upload (not yet committed to a draft
    /// or sent mail). The synthetic `upload:{id}` email key keeps signed references separate
    /// from real mail attachments.
    pub fn create_upload_editor_session(&self, upload_id: &str, mode: Option<&str>) -> Result<EditorSession, StoreError> {
        let cfg = self.onlyoffice.as_ref().ok_or(OfficeError::Disabled)?;
        let (info, path) = self.upload(upload_id)?;
        let meta = fs::metadata(&path)?;
        let mtime = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let stamp = format!("{}-{}", meta.len(), mtime);
        let attachment = upload_as_attachment(&info);
        let settings = self.settings.read().unwrap().clone();
        let key = format!("{}{}", UPLOAD_EMAIL_PREFIX, info.id);
        let session = office::build_editor_session(
            cfg,
            &key,
            &attachment,
            &stamp,
            mode,
            &settings.display_name(),
            &settings.email,
        )?;
        self.register_office_session(&key, &attachment.id, &session);
        Ok(session)
    }

    /// Resolve the signed download reference Document Server uses to fetch a file.
    pub fn office_download(&self, token: &str) -> Result<(Attachment, Vec<u8>), StoreError> {
        let cfg = self.onlyoffice.as_ref().ok_or(OfficeError::Disabled)?;
        let claims = cfg.verify_ref(token, "download")?;
        if let Some(upload_id) = claims.email_id.strip_prefix(UPLOAD_EMAIL_PREFIX) {
            let (info, path) = self.upload(upload_id)?;
            let bytes = fs::read(path)?;
            return Ok((upload_as_attachment(&info), bytes));
        }
        let (_, attachment, path) = self.attachment(&claims.email_id, &claims.attachment_id)?;
        let bytes = fs::read(path)?;
        Ok((attachment, bytes))
    }

    pub fn verify_callback_ref(&self, token: &str) -> Result<RefClaims, StoreError> {
        let cfg = self.onlyoffice.as_ref().ok_or(OfficeError::Disabled)?;
        Ok(cfg.verify_ref(token, "callback")?)
    }

    pub fn verify_callback_token(&self, token: &str) -> Result<serde_json::Value, StoreError> {
        let cfg = self.onlyoffice.as_ref().ok_or(OfficeError::Disabled)?;
        Ok(cfg.verify_callback_token(token)?)
    }

    /// Remember the newest editable session for an attachment so a
    /// callback from an older session can be recognised as stale.
    /// View sessions never supersede an edit session.
    fn register_office_session(&self, email_id: &str, attachment_id: &str, session: &EditorSession) {
        if !session.can_edit {
            return;
        }
        let mut sessions = self.office_sessions.lock().unwrap_or_else(|e| e.into_inner());
        // Bound the registry; entries are one per edited attachment.
        if sessions.len() > 4096 {
            sessions.clear();
        }
        sessions.insert(
            format!("{email_id}\u{1f}{attachment_id}"),
            (session.doc_key.clone(), false),
        );
    }

    /// Persist edited bytes returned by OnlyOffice and refresh size +
    /// Markdown front matter. Returns `false` when the callback was
    /// recognised as late/duplicate (older session's doc_key, or any
    /// callback after the final status-2 save for that key) and was
    /// idempotently ignored instead of overwriting newer edits.
    /// `status` is the Document Server callback status (2 = final
    /// save on close, 6 = force-save while editing).
    pub fn store_office_result(
        &self,
        claims: &RefClaims,
        bytes: &[u8],
        status: u64,
    ) -> Result<bool, StoreError> {
        let session_key = format!("{}\u{1f}{}", claims.email_id, claims.attachment_id);
        // Hold the registry lock across check + write + close-marking
        // so concurrent callbacks for one attachment cannot interleave
        // into an out-of-order overwrite.
        let mut sessions = self.office_sessions.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((latest_key, closed)) = sessions.get(&session_key) {
            // A reference without a doc_key predates the binding; it
            // is honoured only while no newer session is registered
            // (the in-flight-at-upgrade case), never after one is.
            let current = matches!(&claims.doc_key, Some(doc_key) if doc_key == latest_key)
                && !*closed;
            if !current {
                eprintln!(
                    "[onlyoffice] 忽略遲到/重複的 callback（附件 {}，status {status}）：已有較新的編輯工作階段或文件已完成儲存",
                    claims.attachment_id
                );
                return Ok(false);
            }
        }
        if let Some(upload_id) = claims.email_id.strip_prefix(UPLOAD_EMAIL_PREFIX) {
            let (mut info, path) = self.upload(upload_id)?;
            write_atomic(&path, bytes)?;
            info.size = bytes.len() as u64;
            fs::create_dir_all(self.upload_meta_dir())?;
            write_atomic(&self.upload_record_path(&info.id), &serde_json::to_vec_pretty(&info)?)?;
        } else {
            let mut state = self.state.write().unwrap();
            let email = state
                .emails
                .iter_mut()
                .find(|e| e.id == claims.email_id)
                .ok_or(StoreError::EmailNotFound)?;
            let att = email
                .attachments
                .iter()
                .find(|a| a.id == claims.attachment_id)
                .cloned()
                .ok_or(StoreError::AttachmentNotFound)?;
            let path = self.attachment_path(email, &att);
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent)?;
            }
            write_atomic(&path, bytes)?;
            if let Some(a) = email.attachments.iter_mut().find(|a| a.id == claims.attachment_id) {
                a.size = bytes.len() as u64;
            }
            self.write_md(email)?;
            self.persist_locked(&state)?;
        }
        if status == 2 {
            // Final save: the document is closed. Any later callback
            // for this key is a duplicate/late delivery.
            if let Some(doc_key) = &claims.doc_key {
                sessions.insert(session_key, (doc_key.clone(), true));
            }
        }
        Ok(true)
    }

    pub fn demo_mode(&self) -> bool {
        self.demo
    }
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------
const UPLOAD_EMAIL_PREFIX: &str = "upload:";

fn upload_as_attachment(info: &UploadInfo) -> Attachment {
    Attachment {
        id: info.id.clone(),
        name: info.name.clone(),
        mime: info.mime.clone(),
        size: info.size,
        kind: info.kind.clone(),
        office: info.office,
        content_id: None,
    }
}

fn new_id(prefix: &str) -> String {
    let raw = Uuid::new_v4().simple().to_string();
    format!("{}-{}", prefix, &raw[..16])
}


/// Rewrite `![alt](cid:…)` references to the local attachment URL
/// `/api/emails/{email}/attachments/{att}`. Unmatched CIDs stay
/// as-is (the reader shows a visible placeholder for them).
pub(crate) fn rewrite_cid_refs(body: &str, email_id: &str, cid_map: &[(String, String)]) -> String {
    if cid_map.is_empty() || !body.to_ascii_lowercase().contains("](cid:") {
        return body.to_string();
    }
    let mut out = String::with_capacity(body.len());
    let lower = body.to_ascii_lowercase();
    let mut i = 0usize;
    while i < body.len() {
        if lower[i..].starts_with("](cid:") {
            if let Some(close) = body[i + 6..].find(')') {
                let cid_raw = body[i + 6..i + 6 + close].trim();
                // The converter percent-encodes spaces/parens in
                // Markdown URLs; Content-IDs may contain them raw.
                let cid = percent_encoding::percent_decode_str(cid_raw)
                    .decode_utf8_lossy()
                    .trim()
                    .trim_start_matches('<')
                    .trim_end_matches('>')
                    .trim()
                    .to_string();
                if let Some((_, att_id)) = cid_map
                    .iter()
                    .find(|(c, _)| c.trim().trim_start_matches('<').trim_end_matches('>').eq_ignore_ascii_case(&cid))
                {
                    out.push_str(&format!("](/api/emails/{email_id}/attachments/{att_id})"));
                    i += 6 + close + 1;
                    continue;
                }
            }
        }
        let ch_len = body[i..].chars().next().map(|c| c.len_utf8()).unwrap_or(1);
        out.push_str(&body[i..i + ch_len]);
        i += ch_len;
    }
    out
}

/// Fingerprint comparison must not treat the same message as
/// different merely because one copy's inline images were already
/// rewritten from `cid:` to local attachment URLs (or the
/// converter version changed the image URL form).
fn normalize_body_for_fingerprint(body: &str) -> String {
    let mut out = String::with_capacity(body.len());
    let mut rest = body.trim();
    while let Some(pos) = rest.find("](") {
        out.push_str(&rest[..pos + 2]);
        match rest[pos + 2..].find(')') {
            Some(close) => {
                out.push(')');
                rest = &rest[pos + 2 + close + 1..];
            }
            None => {
                rest = &rest[pos + 2..];
                break;
            }
        }
    }
    out.push_str(rest);
    out
}

fn short_hash(input: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(input.as_bytes());
    hex::encode(&hasher.finalize()[..8])
}

fn new_message_id(account_email: &str) -> String {
    let domain = account_email.rsplit_once('@').map(|(_, d)| d.trim()).filter(|d| !d.is_empty()).unwrap_or("webmaila.local");
    format!("{}@{}", Uuid::new_v4().simple(), domain)
}

/// Subjects too generic to ever justify subject-only threading: every
/// stranger's "通知" / "Hello" would otherwise land in one thread, and
/// a forged `Re: Q4 預算核准` could inject itself into a real one.
fn is_generic_subject(base: &str) -> bool {
    let base = base.trim();
    if base.chars().count() < 2 {
        return true;
    }
    if !base.chars().any(|c| c.is_alphanumeric()) {
        return true;
    }
    matches!(
        base,
        "hello" | "hi" | "hey" | "test" | "testing" | "update" | "announcement"
            | "no subject" | "(no subject)" | "re" | "fwd" | "fw"
            | "通知" | "系統通知" | "自動通知" | "會議" | "會議通知" | "提醒" | "重要"
            | "公告" | "無主旨" | "（無主旨）" | "回覆" | "轉寄" | "請查收" | "附件"
    )
}

/// Participant overlap that means something: a shared address that is
/// a *sender* on at least one side. The account owner is a recipient
/// of both a real mail and a stranger's same-subject forgery, so a
/// recipient-only overlap must not merge them.
fn participants_overlap(existing: &Email, msg: &IncomingMessage, account_email: &str) -> bool {
    let norm = |email: &str| email.trim().to_ascii_lowercase();
    let account = norm(account_email);
    // The account owner appears on both sides of almost everything
    // (recipient of the forgery, sender of an earlier sent copy);
    // that overlap proves nothing and is excluded entirely.
    let keep = |e: &String| !e.is_empty() && *e != account;
    let existing_senders: HashSet<String> =
        [norm(&existing.from.email)].into_iter().filter(keep).collect();
    let existing_all: HashSet<String> = std::iter::once(norm(&existing.from.email))
        .chain(existing.to.iter().chain(existing.cc.iter()).map(|c| norm(&c.email)))
        .filter(keep)
        .collect();
    let msg_senders: HashSet<String> =
        [norm(&msg.from.email)].into_iter().filter(keep).collect();
    let msg_all: HashSet<String> = std::iter::once(norm(&msg.from.email))
        .chain(msg.to.iter().chain(msg.cc.iter()).map(|c| norm(&c.email)))
        .filter(keep)
        .collect();
    existing_senders.intersection(&msg_all).next().is_some()
        || msg_senders.intersection(&existing_all).next().is_some()
}

/// Subject-only threading window: a same-subject mail from a known
/// participant more than a year after the thread's nearest message is
/// a new conversation (monthly reports, yearly notices), not a reply
/// that lost its References.
const SUBJECT_THREAD_WINDOW_SECS: i64 = 365 * 24 * 60 * 60;

/// `unique_seed` is the new email's own id: the fallback thread id is
/// derived from it so a same-Message-ID/different-content copy (which
/// gets a different email id) cannot fall into the original's thread
/// through the fallback either.
fn resolve_import_thread_id(
    existing: &[Email],
    msg: &IncomingMessage,
    unique_seed: &str,
    account_email: &str,
) -> String {
    let parent_ids: Vec<&str> = msg
        .in_reply_to
        .iter()
        .chain(msg.references.iter())
        .map(String::as_str)
        .collect();
    if !parent_ids.is_empty() {
        if let Some(parent) = existing.iter().find(|e| {
            e.message_id
                .as_deref()
                .map(|mid| parent_ids.iter().any(|pid| mid.eq_ignore_ascii_case(pid)))
                .unwrap_or(false)
        }) {
            return parent.thread_id.clone();
        }
    }
    // Subject-only fallback (no usable References): merge only into a
    // thread with a non-generic subject, a real participant overlap,
    // and a message within the time window. Otherwise the mail starts
    // its own thread — keyed by its own identity, never by subject,
    // so two strangers with the same subject cannot share a thread id.
    let base = normalize_subject(&msg.subject).to_lowercase();
    if !is_generic_subject(&base) {
        let mut best: Option<(&Email, i64)> = None;
        for candidate in existing.iter().filter(|e| e.base_subject().to_lowercase() == base) {
            if !participants_overlap(candidate, msg, account_email) {
                continue;
            }
            let distance = (candidate.date.timestamp() - msg.date.timestamp()).abs();
            if distance > SUBJECT_THREAD_WINDOW_SECS {
                continue;
            }
            if best.map(|(_, d)| distance < d).unwrap_or(true) {
                best = Some((candidate, distance));
            }
        }
        if let Some((same, _)) = best {
            return same.thread_id.clone();
        }
    }
    format!("t-{}", short_hash(&format!("thread:{unique_seed}")))
}

fn attachment_file_ext(name: &str) -> String {
    name.rsplit_once('.')
        .map(|(_, e)| {
            e.chars()
                .filter(|c| c.is_ascii_alphanumeric())
                .take(16)
                .collect::<String>()
                .to_ascii_lowercase()
        })
        .filter(|e| !e.is_empty())
        .unwrap_or_else(|| "bin".to_string())
}

/// Windows reserved device names (with or without extension) cannot be
/// created as files on Windows; prefix them so uploads/downloads work there.
fn windows_reserved_stem(stem: &str) -> bool {
    let upper = stem.trim().to_ascii_uppercase();
    matches!(upper.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (upper.len() == 4
            && (upper.starts_with("COM") || upper.starts_with("LPT"))
            && upper.as_bytes()[3].is_ascii_digit()
            && upper.as_bytes()[3] != b'0')
}

pub(crate) fn upload_file_name(name: Option<&str>, fallback_ext: &str) -> String {
    let raw = name.unwrap_or("").trim();
    let base = raw.rsplit(['/', '\\']).next().unwrap_or(raw);
    let cleaned: String = base
        .chars()
        .filter(|c| {
            !c.is_control()
                && !matches!(c, '<' | '>' | ':' | '"' | '|' | '?' | '*' | '/' | '\\')
                // Bidi controls / zero-width marks: `report<U+202E>fdp.exe`
                // displays as `reportexe.pdf`. Strip them so the shown
                // name can never disguise the real extension.
                && !matches!(
                    c,
                    '\u{061c}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}'
                        | '\u{2066}'..='\u{2069}' | '\u{feff}'
                )
        })
        .collect();
    let cleaned = cleaned.trim().trim_matches('.').to_string();
    // Cap total length (keeping the extension) so very long names cannot
    // exceed filesystem component limits.
    let cleaned = if cleaned.chars().count() > 180 {
        match cleaned.rsplit_once('.') {
            Some((stem, ext)) if ext.chars().count() <= 16 => {
                let keep = 180usize.saturating_sub(ext.chars().count() + 1);
                format!("{}.{}", stem.chars().take(keep).collect::<String>(), ext)
            }
            _ => cleaned.chars().take(180).collect::<String>(),
        }
    } else {
        cleaned
    };
    let cleaned = {
        let stem = cleaned.split('.').next().unwrap_or("");
        if windows_reserved_stem(stem) {
            format!("_{cleaned}")
        } else {
            cleaned
        }
    };
    if cleaned.is_empty() {
        format!("attachment.{}", if fallback_ext.is_empty() { "bin" } else { fallback_ext })
    } else if cleaned.contains('.') {
        cleaned
    } else if !fallback_ext.is_empty() {
        format!("{cleaned}.{fallback_ext}")
    } else {
        cleaned
    }
}

/// Extensions treated as plain-text-ish (shown read-only in the built-in text viewer).
/// Keep in sync with `web/src/lib/attachmentPreview.ts`.
const TEXT_EXTS: &[&str] = &[
    "txt", "log", "text", "nfo", "srt", "vtt", "ini", "conf", "cfg", "config", "properties", "env", "toml", "yaml", "yml",
    "json", "jsonl", "ndjson", "xml", "html", "htm", "css", "scss", "sass", "less", "js", "mjs", "cjs", "jsx", "ts", "tsx",
    "py", "rb", "sh", "bash", "zsh", "fish", "bat", "cmd", "ps1", "sql", "go", "rs", "java", "c", "h", "cpp", "cxx", "hpp",
    "hh", "cs", "php", "kt", "kotlin", "swift", "lua", "r", "dart", "vue", "svelte", "diff", "patch", "tex", "graphql",
    "gql", "csv", "tsv", "md", "markdown", "mdown", "mkd",
];

fn infer_mime(name: &str) -> &'static str {
    let ext = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
    match ext.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "svg" => "image/svg+xml",
        "bmp" => "image/bmp",
        "heic" => "image/heic",
        "pdf" => "application/pdf",
        "txt" | "log" | "text" | "nfo" | "srt" | "vtt" | "ini" | "conf" | "cfg" | "config" | "properties" | "env" | "toml" => "text/plain",
        "md" | "markdown" | "mdown" | "mkd" => "text/markdown",
        "csv" => "text/csv",
        "tsv" => "text/tab-separated-values",
        "json" | "jsonl" | "ndjson" => "application/json",
        "yaml" | "yml" => "application/yaml",
        "xml" => "application/xml",
        "html" | "htm" => "text/html",
        "css" | "scss" | "sass" | "less" => "text/css",
        "js" | "mjs" | "cjs" | "jsx" => "text/javascript",
        "ts" | "tsx" => "text/plain",
        "zip" => "application/zip",
        "doc" => "application/msword",
        "docx" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "xls" => "application/vnd.ms-excel",
        "xlsx" => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        "ppt" => "application/vnd.ms-powerpoint",
        "pptx" => "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        "odt" => "application/vnd.oasis.opendocument.text",
        "ods" => "application/vnd.oasis.opendocument.spreadsheet",
        "odp" => "application/vnd.oasis.opendocument.presentation",
        "rtf" => "application/rtf",
        _ if TEXT_EXTS.contains(&ext.as_str()) => "text/plain",
        _ => "application/octet-stream",
    }
}

fn sanitize_upload_mime(name: &str, provided: Option<&str>) -> String {
    let raw = provided.unwrap_or("").split(';').next().unwrap_or("").trim().to_ascii_lowercase();
    if raw.is_empty() || raw == "application/octet-stream" {
        infer_mime(name).to_string()
    } else {
        raw
    }
}

/// Pull upload ids and attachment ids referenced inside a Markdown body, e.g.
/// `![alt](/api/uploads/up-xxx)` or `![](/api/emails/m-1/attachments/up-xxx)`.
fn extract_attachment_refs(body: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut push_unique = |id: &str| {
        let id = id.trim_matches(|c: char| !(c.is_ascii_alphanumeric() || c == '-' || c == '_'));
        if !id.is_empty() && !out.iter().any(|x: &String| x == id) {
            out.push(id.to_string());
        }
    };
    let bytes = body.as_bytes();
    for needle in ["/api/uploads/", "/attachments/"] {
        let mut cursor = 0usize;
        while let Some(rel) = body[cursor..].find(needle) {
            let start = cursor + rel + needle.len();
            let mut end = start;
            while end < bytes.len() {
                let c = bytes[end] as char;
                if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                    end += 1;
                } else {
                    break;
                }
            }
            if end > start {
                push_unique(&body[start..end]);
            }
            cursor = end.max(start + 1);
        }
    }
    out
}

/// Extensions that execute code when opened. Their kind is always
/// `other`, whatever MIME type the sender claims: `invoice.pdf.exe`
/// with `application/pdf` must not render as a PDF (icon, preview
/// affordance and download name would all lie about what it is).
const EXECUTABLE_EXTS: &[&str] = &[
    "exe", "dll", "msi", "com", "scr", "bat", "cmd", "vbs", "vbe", "jse", "wsf", "wsh", "ps1",
    "psm1", "jar", "apk", "dmg", "pkg", "deb", "rpm", "appimage", "run", "hta", "cpl", "inf",
    "reg", "lnk", "scf", "gadget", "msc", "msp", "mst", "pif", "application", "xbap", "xaml",
];

fn attachment_kind(mime: &str, name: &str) -> (String, bool) {
    let ext = name.rsplit_once('.').map(|(_, e)| e.trim().to_ascii_lowercase()).unwrap_or_default();
    if EXECUTABLE_EXTS.contains(&ext.as_str()) {
        return ("other".to_string(), false);
    }
    // Single source of truth with the editor: macro/template formats and
    // MIME-only attachments must show the OnlyOffice button too.
    let office_ext = office::file_extension(name);
    let office_type = office::doc_type_for(&office_ext)
        .or_else(|| office::extension_for_mime(mime).and_then(office::doc_type_for));
    let office = office_type.is_some();
    let kind = match ext.as_str() {
        _ if office_type == Some("word") && ext != "txt" => "doc",
        _ if office_type == Some("cell") && ext != "csv" => "sheet",
        _ if office_type == Some("slide") => "slide",
        "pdf" => "pdf",
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "svg" | "bmp" | "ico" | "avif" => "image",
        "csv" | "tsv" => "csv",
        "zip" | "rar" | "7z" | "gz" | "tar" => "archive",
        _ if TEXT_EXTS.contains(&ext.as_str()) => "text",
        _ => {
            if mime.starts_with("image/") {
                "image"
            } else if mime == "application/pdf" {
                "pdf"
            } else if mime.starts_with("text/") {
                "text"
            } else {
                "other"
            }
        }
    };
    (kind.to_string(), office)
}

struct CachedList {
    key: String,
    version: u64,
    groups: Arc<Vec<CachedGroup>>,
}

/// Owned form of a ThreadGroup for the list cache: positions into
/// `state.emails` (valid only for the cache's version, which is
/// checked under the state read lock before summarizing) plus the
/// precomputed sort/attachment data. Caching groups instead of
/// summaries means a search matching 10k threads only summarizes
/// the requested page slice, not all 10k up front.
struct CachedGroup {
    key: GroupKey,
    thread_id: String,
    matching_positions: Vec<usize>,
    display_position: usize,
    attachments: Vec<Attachment>,
    attachment_count: usize,
    has_attachments: bool,
    cover: Option<String>,
    all_count: usize,
    latest_date: DateTime<Utc>,
    unread: bool,
    search_match_counts: Option<SearchMatchCounts>,
}


/// One thread's matching messages plus precomputed sort keys.
struct ThreadGroup<'a> {
    /// Row id: thread id, or the email id in single-message mode.
    thread_id: &'a str,
    /// Single-message mode: the row describes exactly one message.
    single: bool,
    matching: Vec<&'a Email>,
    attachments: Vec<Attachment>,
    attachment_count: usize,
    has_attachments: bool,
    cover: Option<String>,
    all_count: usize,
    display: &'a Email,
    latest_date: DateTime<Utc>,
    unread: bool,
    key: GroupKey,
    search_match_counts: Option<SearchMatchCounts>,
}

impl ThreadGroup<'_> {
    fn key(&self) -> &GroupKey {
        &self.key
    }
}

/// Stable sort key for a thread group; also the cursor payload.
#[derive(Clone, Debug, Serialize, Deserialize)]
struct GroupKey {
    date_nanos: i64,
    id: String,
    sender: String,
    unread: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct CursorPayload {
    sort: String,
    /// Display mode the cursor was issued in; cursors minted before
    /// single-message mode existed decode as conversation mode.
    #[serde(default = "default_cursor_mode")]
    mode: String,
    key: GroupKey,
}

fn default_cursor_mode() -> String {
    "thread".to_string()
}

fn cmp_group_keys(sort: &str, a: &GroupKey, b: &GroupKey) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    let ord = match sort {
        "oldest" => a.date_nanos.cmp(&b.date_nanos),
        "sender" => a.sender.cmp(&b.sender).then_with(|| b.date_nanos.cmp(&a.date_nanos)),
        "unread" => b.unread.cmp(&a.unread).then_with(|| b.date_nanos.cmp(&a.date_nanos)),
        _ => b.date_nanos.cmp(&a.date_nanos),
    };
    if ord == Ordering::Equal {
        a.id.cmp(&b.id)
    } else {
        ord
    }
}

fn encode_cursor(sort: &str, mode: &str, key: &GroupKey) -> String {
    let payload = CursorPayload { sort: sort.to_string(), mode: mode.to_string(), key: key.clone() };
    hex::encode(serde_json::to_vec(&payload).unwrap_or_default())
}

fn decode_cursor(raw: &str) -> Result<CursorPayload, StoreError> {
    if raw.len() > 8192 {
        return Err(StoreError::Invalid("cursor 無效".into()));
    }
    let bytes = hex::decode(raw).map_err(|_| StoreError::Invalid("cursor 無效".into()))?;
    serde_json::from_slice(&bytes).map_err(|_| StoreError::Invalid("cursor 無效".into()))
}

/// Folder/label/category/view + search-operator prefilter.
/// Everything here is in-memory metadata; free-text terms that
/// miss the metadata fall through to the body check.
fn email_prefilter_matches(
    email: &Email,
    defs: &[LabelDef],
    server_defs: &[ServerFolderDef],
    folder: &str,
    label_filter: Option<&str>,
    category_filter: Option<&str>,
    view: &str,
    search: &ParsedSearch,
) -> bool {
    if !folder_matches(email, server_defs, folder) {
        return false;
    }
    if let Some(label) = label_filter {
        if !email.labels.iter().any(|l| l == label) {
            return false;
        }
    }
    if let Some(category) = category_filter {
        if email.category != category {
            return false;
        }
    }
    match view {
        "unread" if email.read => return false,
        "starred" if !email.starred => return false,
        "attachments" if email.attachments.is_empty() => return false,
        _ => {}
    }
    search.matches_operators(email, defs)
}

/// Full query match. `body_hit` is the precomputed result of
/// `Store::body_search_hits` for this email: every free term that
/// missed the metadata was found in the vault `.md` body.
fn email_matches_query(
    email: &Email,
    defs: &[LabelDef],
    server_defs: &[ServerFolderDef],
    folder: &str,
    label_filter: Option<&str>,
    category_filter: Option<&str>,
    view: &str,
    search: &ParsedSearch,
    body_hit: bool,
) -> bool {
    if !email_prefilter_matches(email, defs, server_defs, folder, label_filter, category_filter, view, search) {
        return false;
    }
    search.terms.is_empty()
        || body_hit
        || search
            .terms
            .iter()
            .all(|t| search.term_matches_metadata(email, defs, t))
}

fn folder_matches(email: &Email, server_defs: &[ServerFolderDef], folder: &str) -> bool {
    match folder {
        // A copy outside trash/junk keeps the message visible here
        // even when another copy was deleted (Sent + Deleted).
        "starred" => {
            email.starred
                && email_view_folders(email, server_defs)
                    .iter()
                    .any(|v| v != "trash" && v != "junk")
        }
        "all" => email_view_folders(email, server_defs)
            .iter()
            .any(|v| v != "trash" && v != "junk"),
        // One local copy can live in several server folders at once
        // (mail sent to oneself is in Sent AND INBOX): it belongs to
        // every view its locations map to, not only its primary
        // local folder.
        _ => {
            email.folder == folder
                || email
                    .imap_locations
                    .iter()
                    .any(|loc| local_id_for_server_folder(server_defs, &loc.folder) == folder)
        }
    }
}

/// Local view ids one message belongs to: its primary folder plus
/// every distinct server location (self-sent mail is in Sent and
/// INBOX at once). Used for sidebar counts so badges agree with
/// the folder lists.
fn email_view_folders(email: &Email, server_defs: &[ServerFolderDef]) -> Vec<String> {
    let mut views = vec![email.folder.clone()];
    for loc in &email.imap_locations {
        let view = local_id_for_server_folder(server_defs, &loc.folder);
        if !views.contains(&view) {
            views.push(view);
        }
    }
    views
}

struct ParsedSearch {
    terms: Vec<String>,
    from: Vec<String>,
    to: Vec<String>,
    subject: Vec<String>,
    label: Vec<String>,
    category: Vec<String>,
    unread: bool,
    read: bool,
    starred: bool,
    important: bool,
    attachment: bool,
    unknown_operator: bool,
}

/// Search normalization: full-width ASCII (Ａ-Ｚ ａ-ｚ ０-９ ： etc.)
/// folds to half-width, ideographic space to space, and case folds
/// with full Unicode lowercasing (É→é, İ handled by char::to_lowercase)
/// instead of ASCII-only. Applied to both query tokens and haystacks.
fn normalize_search_text(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        let ch = match ch {
            '\u{3000}' => ' ',
            '\u{ff01}'..='\u{ff5e}' => char::from_u32(ch as u32 - 0xfee0).unwrap_or(ch),
            other => other,
        };
        out.extend(ch.to_lowercase());
    }
    out
}

/// Strip Markdown markup so body search matches the words the reader
/// sees: `[text](url)` → text, `![alt](url)` → alt, emphasis/code
/// markers, heading/quote/table punctuation removed.
fn strip_md_markup(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let chars: Vec<char> = raw.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let ch = chars[i];
        // Image/link: keep the label, drop ](url).
        if ch == '[' || (ch == '!' && chars.get(i + 1) == Some(&'[')) {
            let label_start = if ch == '!' { i + 2 } else { i + 1 };
            if let Some(close) = chars[label_start..].iter().position(|c| *c == ']') {
                let label_end = label_start + close;
                if chars.get(label_end + 1) == Some(&'(') {
                    if let Some(paren) = chars[label_end + 2..].iter().position(|c| *c == ')') {
                        out.extend(&chars[label_start..label_end]);
                        i = label_end + 2 + paren + 1;
                        continue;
                    }
                }
            }
        }
        match ch {
            // Intra-word underscores are identifier text (foo_bar), not
            // emphasis; stripping them made such terms unsearchable and
            // let the phrase "foo bar" false-hit foo_bar.
            '_' if i > 0
                && chars[i - 1].is_alphanumeric()
                && chars.get(i + 1).map(|c| c.is_alphanumeric()).unwrap_or(false) =>
            {
                out.push('_')
            }
            '*' | '_' | '`' | '~' | '#' | '>' | '|' => out.push(' '),
            '<' => {
                // HTML tag in the .md: drop through '>'.
                if let Some(close) = chars[i..].iter().position(|c| *c == '>') {
                    if close <= 200 {
                        out.push(' ');
                        i += close + 1;
                        continue;
                    }
                }
                out.push(ch);
            }
            other => out.push(other),
        }
        i += 1;
    }
    out
}

/// Normalized substring check. `needle` is already normalized by the
/// search parser; the haystack is normalized here (metadata fields
/// are short; body search pre-strips markup via `body_contains`).
fn contains_ci(haystack: &str, needle_lower: &str) -> bool {
    if needle_lower.is_empty() {
        return true;
    }
    if haystack.contains(needle_lower) {
        return true;
    }
    normalize_search_text(haystack).contains(needle_lower)
}

/// Body term check against markup-stripped, normalized text, so
/// searching `重要` finds `**重要**` and `點我` finds `[點我](url)`.
fn body_contains(body: &str, needle_normalized: &str) -> bool {
    if needle_normalized.is_empty() {
        return true;
    }
    normalize_search_text(&strip_md_markup(body)).contains(needle_normalized)
}

/// Split a query into tokens honoring quoted phrases: `"foo bar"`,
/// `“foo bar”`, `「foo bar」` and full-width `＂foo bar＂` stay one
/// term (quotes stripped). The bool marks tokens that contained a
/// quoted section: quoted text is a plain phrase, never an operator
/// (`"from:maya"` searches the literal text), matching the frontend
/// detector in web/src/lib/searchQuery.ts.
fn search_tokens(raw: &str) -> Vec<(String, bool)> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut quoted = false;
    let mut quote: Option<char> = None;
    for ch in raw.chars() {
        match quote {
            Some(close) => {
                if ch == close {
                    quote = None;
                } else {
                    current.push(ch);
                }
            }
            None => match ch {
                '"' => { quote = Some('"'); quoted = true; }
                '\u{ff02}' => { quote = Some('\u{ff02}'); quoted = true; }
                '“' => { quote = Some('”'); quoted = true; }
                '「' => { quote = Some('」'); quoted = true; }
                c if c.is_whitespace() || c == '\u{3000}' => {
                    if !current.is_empty() {
                        tokens.push((std::mem::take(&mut current), quoted));
                        quoted = false;
                    }
                }
                c => current.push(c),
            },
        }
    }
    if !current.is_empty() {
        tokens.push((current, quoted));
    }
    tokens
}

impl ParsedSearch {
    fn parse(raw: &str) -> Self {
        let mut parsed = ParsedSearch {
            terms: Vec::new(),
            from: Vec::new(),
            to: Vec::new(),
            subject: Vec::new(),
            label: Vec::new(),
            category: Vec::new(),
            unread: false,
            read: false,
            starred: false,
            important: false,
            attachment: false,
            unknown_operator: false,
        };
        for (token, quoted) in search_tokens(raw) {
            let lower = normalize_search_text(&token);
            if quoted {
                if !lower.is_empty() {
                    parsed.terms.push(lower);
                }
                continue;
            }
            if lower == "is:unread" || lower == "is:未讀" {
                parsed.unread = true;
            } else if lower == "is:read" || lower == "is:已讀" {
                parsed.read = true;
            } else if lower == "is:starred" || lower == "is:星號" {
                parsed.starred = true;
            } else if lower == "is:important" || lower == "is:重要" {
                parsed.important = true;
            } else if lower == "has:attachment" || lower == "has:附件" {
                parsed.attachment = true;
            } else if let Some(v) = lower.strip_prefix("from:") {
                // Empty value / repeated operator: empty must never widen
                // the set (bulk safety), repeats are ANDed.
                if v.is_empty() {
                    parsed.unknown_operator = true;
                } else {
                    parsed.from.push(v.to_string());
                }
            } else if let Some(v) = lower.strip_prefix("to:") {
                if v.is_empty() {
                    parsed.unknown_operator = true;
                } else {
                    parsed.to.push(v.to_string());
                }
            } else if let Some(v) = lower.strip_prefix("subject:") {
                if v.is_empty() {
                    parsed.unknown_operator = true;
                } else {
                    parsed.subject.push(v.to_string());
                }
            } else if let Some(v) = lower
                .strip_prefix("label:")
                .or_else(|| lower.strip_prefix("tag:"))
                .or_else(|| lower.strip_prefix("標籤:"))
            {
                if v.is_empty() {
                    parsed.unknown_operator = true;
                } else {
                    parsed.label.push(v.to_string());
                }
            } else if let Some(v) = lower.strip_prefix("category:") {
                if v.is_empty() {
                    parsed.unknown_operator = true;
                } else {
                    let mapped = match v {
                        "主要" => "primary",
                        "通知" => "updates",
                        "社交" => "social",
                        other => other,
                    };
                    parsed.category.push(mapped.to_string());
                }
            } else if is_operator_token(&lower) {
                // Unknown/empty is:/has:/foo: operator: recorded so bulk
                // mutations refuse, and listing matches nothing instead of
                // silently widening to the whole folder.
                parsed.unknown_operator = true;
            } else if !lower.is_empty() {
                parsed.terms.push(lower);
            }
        }
        parsed
    }

    /// Operator filters only (is:/from:/to:/subject:/label:/
    /// category:), without the free-text terms. Free terms may
    /// need the body, which lives in the vault `.md` (v2) and is
    /// checked separately by `Store::body_search_hits`.
    fn matches_operators(&self, email: &Email, defs: &[LabelDef]) -> bool {
        if self.unknown_operator {
            return false;
        }
        if self.unread && email.read {
            return false;
        }
        if self.read && !email.read {
            return false;
        }
        if self.starred && !email.starred {
            return false;
        }
        if self.important && !email.important {
            return false;
        }
        if self.attachment && email.attachments.is_empty() {
            return false;
        }
        for from in &self.from {
            if !contains_ci(&email.from.name, from) && !contains_ci(&email.from.email, from) {
                return false;
            }
        }
        for to in &self.to {
            let hit = email
                .to
                .iter()
                .chain(email.cc.iter())
                .any(|c| contains_ci(&c.name, to) || contains_ci(&c.email, to));
            if !hit {
                return false;
            }
        }
        for subject in &self.subject {
            if !contains_ci(&email.subject, subject) {
                return false;
            }
        }
        for category in &self.category {
            if email.category.to_lowercase() != *category {
                return false;
            }
        }
        for label in &self.label {
            // Exact match (case-insensitive) by id or display name, so
            // tag:專案 does not also match 專案甲/專案乙.
            let hit = email.labels.iter().any(|l| {
                l.eq_ignore_ascii_case(label)
                    || defs
                        .iter()
                        .find(|d| &d.id == l)
                        .map(|d| normalize_search_text(&d.name) == *label)
                        .unwrap_or(false)
            });
            if !hit {
                return false;
            }
        }
        true
    }

    /// Free-term hit against in-memory metadata (subject, snippet,
    /// people, attachment names, label names) — everything except
    /// the body.
    fn term_matches_metadata(&self, email: &Email, defs: &[LabelDef], term: &str) -> bool {
        contains_ci(&email.subject, term)
            || contains_ci(&email.snippet, term)
            || contains_ci(&email.from.name, term)
            || contains_ci(&email.from.email, term)
            || email
                .to
                .iter()
                .chain(email.cc.iter())
                .any(|c| contains_ci(&c.name, term) || contains_ci(&c.email, term))
            || email.attachments.iter().any(|a| contains_ci(&a.name, term))
            || email.labels.iter().any(|l| {
                contains_ci(l, term)
                    || defs
                        .iter()
                        .find(|d| &d.id == l)
                        .map(|d| contains_ci(&d.name, term))
                        .unwrap_or(false)
            })
    }

    /// True when some part of the query is literal text worth
    /// highlighting/counting. Filter-only queries (tag:/is:/has:/
    /// category:/to:) produce no hit counts.
    fn has_highlight_terms(&self) -> bool {
        !self.unknown_operator
            && (!self.terms.is_empty() || !self.subject.is_empty() || !self.from.is_empty())
    }

    /// Subject hits: free terms plus subject: values.
    fn count_subject_hits(&self, email: &Email) -> usize {
        let mut terms = self.terms.clone();
        terms.extend(self.subject.iter().cloned());
        count_term_hits(&normalize_search_text(&email.subject), &terms)
    }

    /// Sender hits: free terms plus from: values. Name and address
    /// are the same identity, so per term only the larger of the two
    /// counts (from:maya on "Maya <maya@…>" is one hit, not two).
    fn count_sender_hits(&self, email: &Email) -> usize {
        let mut terms = self.terms.clone();
        terms.extend(self.from.iter().cloned());
        terms.sort();
        terms.dedup();
        let name = normalize_search_text(&email.from.name);
        let addr = normalize_search_text(&email.from.email);
        terms
            .iter()
            .map(|t| {
                count_term_hits(&name, std::slice::from_ref(t))
                    .max(count_term_hits(&addr, std::slice::from_ref(t)))
            })
            .sum()
    }
}

/// Non-overlapping occurrence count of any term in already-normalized
/// text. Longest term wins at each position (a quoted phrase beats
/// its own words), mirroring the frontend highlighter so the list
/// count and the reader marks agree.
fn count_term_hits(normalized: &str, terms: &[String]) -> usize {
    let mut uniq: Vec<&str> = terms.iter().map(|t| t.as_str()).filter(|t| !t.is_empty()).collect();
    uniq.sort_by(|a, b| b.len().cmp(&a.len()));
    uniq.dedup();
    if uniq.is_empty() || normalized.is_empty() {
        return 0;
    }
    let mut count = 0usize;
    let mut pos = 0usize;
    while pos < normalized.len() {
        if let Some(term) = uniq.iter().find(|t| normalized[pos..].starts_with(**t)) {
            count += 1;
            pos += term.len();
        } else {
            pos += normalized[pos..].chars().next().map(|c| c.len_utf8()).unwrap_or(1);
        }
    }
    count
}

/// `word:value` with an ASCII operator word (from:/is:/before:/in:…).
/// Plain terms containing a colon (times, URLs) are not operators.
fn is_operator_token(lower: &str) -> bool {
    match lower.split_once(':') {
        Some((prefix, _)) => {
            !lower.contains("://")
                && !prefix.is_empty()
                && prefix
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c == '-' || c == '_')
                && prefix.chars().next().map(|c| c.is_ascii_lowercase()).unwrap_or(false)
        }
        None => false,
    }
}

/// Split `Name <email>` / `email` / bare text into (name, email).
fn split_recipient(raw: &str) -> (String, String) {
    let s = raw.trim();
    if let Some(lt) = s.rfind('<') {
        if let Some(gt_rel) = s[lt..].find('>') {
            let name = s[..lt].trim().trim_matches('"').trim().to_string();
            let email = s[lt + 1..lt + gt_rel].trim().to_string();
            return (name, email);
        }
    }
    if s.contains('@') && !s.chars().any(|c| c.is_whitespace()) {
        (String::new(), s.to_string())
    } else {
        (s.to_string(), String::new())
    }
}

/// email (lowercase) -> display name, built once per recipient parse.
/// The old per-recipient linear scan over the whole mailbox was
/// O(recipients x emails).
fn name_lookup(emails: &[Email]) -> HashMap<String, String> {
    let mut map: HashMap<String, String> = HashMap::new();
    for e in emails {
        for c in std::iter::once(&e.from).chain(e.to.iter()).chain(e.cc.iter()) {
            if !c.email.is_empty() && !c.name.trim().is_empty() {
                map.entry(c.email.to_lowercase())
                    .or_insert_with(|| c.name.clone());
            }
        }
    }
    map
}

fn contact_from_raw(raw: &str, names: &HashMap<String, String>, strict: bool) -> Option<Contact> {
    // Reject trailing junk after `Name <a@b>` (e.g. an injected second
    // header/address) instead of silently ignoring it.
    if strict {
        if let Some(gt) = raw.rfind('>') {
            if !raw[gt + 1..].trim().is_empty() {
                return None;
            }
        }
        // "Name <a@b> <c@d>" would silently send to the second address.
        if raw.matches('<').count() > 1 || raw.matches('>').count() > 1 {
            return None;
        }
    }
    let (name, email) = split_recipient(raw);
    let name = strip_header_controls(&name);
    if email.is_empty() {
        return if strict { None } else { Some(Contact::new(name, "")) };
    }
    if !crate::settings::is_valid_email_address(&email) {
        return if strict {
            None
        } else {
            Some(Contact::new(
                strip_header_controls(&format!("{name} {email}")),
                "",
            ))
        };
    }
    let final_name = if name.is_empty() {
        strip_header_controls(names.get(&email.to_lowercase()).map(|s| s.as_str()).unwrap_or_default())
    } else {
        name
    };
    Some(Contact::new(final_name, email))
}

/// Strict recipient parsing for sending: EVERY non-empty entry must be a
/// valid single address (`Name <a@b>` or `a@b`); one bad entry fails the
/// whole send and names the offending value, instead of silently dropping
/// that recipient. Blank entries are ignored (empty form rows).
fn parse_recipients_strict(
    list: &[String],
    emails: &[Email],
    field_label: &str,
) -> Result<Vec<Contact>, StoreError> {
    if list.iter().filter(|r| !r.trim().is_empty()).count() > MAX_COMPOSE_RECIPIENTS {
        return Err(StoreError::Invalid(format!(
            "{field_label}最多 {MAX_COMPOSE_RECIPIENTS} 人"
        )));
    }
    let names = name_lookup(emails);
    let mut out: Vec<Contact> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    for raw in list {
        if raw.trim().is_empty() {
            continue;
        }
        match contact_from_raw(raw, &names, true) {
            Some(c) => {
                if seen.insert(c.email.to_ascii_lowercase()) {
                    out.push(c);
                }
            }
            None => {
                let shown: String = strip_header_controls(raw).chars().take(80).collect();
                return Err(StoreError::Invalid(format!(
                    "{field_label}地址無效：「{shown}」，請修正後再寄送（未寄出）"
                )));
            }
        }
    }
    Ok(out)
}

fn parse_recipients_lenient(list: &[String], emails: &[Email]) -> Vec<Contact> {
    let names = name_lookup(emails);
    let mut out: Vec<Contact> = Vec::new();
    let mut seen: HashSet<(String, String)> = HashSet::new();
    for raw in list.iter().take(MAX_COMPOSE_RECIPIENTS) {
        if raw.trim().is_empty() {
            continue;
        }
        if let Some(c) = contact_from_raw(raw, &names, false) {
            if seen.insert((c.email.to_ascii_lowercase(), c.name.clone())) {
                out.push(c);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_store() -> (tempfile::TempDir, Store) {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path(), None, true).unwrap();
        (dir, store)
    }

    #[test]
    fn seeds_markdown_vault_and_expected_volume() {
        let (dir, store) = test_store();
        let boot = store.bootstrap();
        let inbox = boot.folders.iter().find(|f| f.id == "inbox").unwrap();
        assert!(inbox.total >= 45, "inbox should contain enough threads for virtual scrolling, got {}", inbox.total);
        let state = store.state.read().unwrap();
        assert!(state.emails.len() >= 80, "expected rich seed, got {}", state.emails.len());
        // Every email has a real .md file with front matter and body.
        let mut md_count = 0;
        for email in &state.emails {
            let path = store.md_path(email);
            assert!(path.exists(), "missing markdown file for {}", email.id);
            let content = fs::read_to_string(&path).unwrap();
            assert!(content.starts_with("---\n"));
            assert!(content.contains(&format!("id: \"{}\"", email.id)));
            assert!(!email.body_loaded, "seed bodies live in .md only (v2)");
            assert!(extract_md_body(&content).is_some(), "md body parseable for {}", email.id);
            md_count += 1;
        }
        assert_eq!(md_count, state.emails.len());
        // Attachments are copied to the vault.
        let with_att = state.emails.iter().find(|e| !e.attachments.is_empty()).unwrap();
        let att = &with_att.attachments[0];
        let path = store.attachment_path(with_att, att);
        assert!(path.exists());
        assert!(fs::metadata(path).unwrap().len() > 0);
        // Reopen reads the persisted catalog without reseeding.
        let seeded_at = state.seeded_at;
        drop(state);
        drop(store);
        let reopened = Store::open(dir.path(), None, true).unwrap();
        assert_eq!(reopened.bootstrap().folders.iter().find(|f| f.id == "inbox").unwrap().total, inbox.total);
        assert_eq!(reopened.state.read().unwrap().seeded_at, seeded_at);
    }

    #[test]
    fn thread_listing_is_sorted_grouped_and_searchable() {
        let (_dir, store) = test_store();
        let inbox = store.list_threads(&ThreadQuery { folder: Some("inbox".into()), ..Default::default() });
        assert!(inbox.len() >= 40);
        assert!(inbox.windows(2).all(|w| w[0].latest_date >= w[1].latest_date));
        assert_eq!(inbox[0].id, "t-q4-review");
        assert!(inbox[0].unread && inbox[0].starred && inbox[0].has_attachments);
        assert!(inbox[0].email_ids.len() >= 2);

        let unread = store.list_threads(&ThreadQuery { folder: Some("inbox".into()), view: Some("unread".into()), ..Default::default() });
        assert!(!unread.is_empty());
        assert!(unread.iter().all(|t| t.unread_count > 0));

        let attach = store.list_threads(&ThreadQuery { folder: Some("inbox".into()), view: Some("attachments".into()), ..Default::default() });
        assert!(attach.iter().all(|t| t.has_attachments));

        let labelled = store.list_threads(&ThreadQuery { folder: Some("inbox".into()), label: Some("travel".into()), ..Default::default() });
        assert!(labelled.iter().any(|t| t.id == "t-kyoto"));
        assert!(labelled.iter().all(|t| t.labels.iter().any(|l| l == "travel")));

        let search = store.list_threads(&ThreadQuery { folder: Some("all".into()), q: Some("from:maya 設計系統".into()), ..Default::default() });
        assert!(search.iter().all(|t| t.from.email.contains("northstar.studio") || t.participants.iter().any(|p| p.email.contains("northstar.studio"))));
        assert!(search.iter().any(|t| t.id == "t-q4-review"));

        let q_unread = store.list_threads(&ThreadQuery { folder: Some("inbox".into()), q: Some("is:unread has:attachment".into()), ..Default::default() });
        assert!(q_unread.iter().all(|t| t.unread_count > 0 && t.has_attachments));

        // Reply across folders stays in one thread; Sent view lists the same thread via the sent message.
        let sent = store.list_threads(&ThreadQuery { folder: Some("sent".into()), ..Default::default() });
        assert!(sent.iter().any(|t| t.id == "t-deploy"));
        let thread = store.get_thread("t-deploy").unwrap();
        assert!(thread.messages.len() >= 3);
        assert!(thread.messages.windows(2).all(|w| w[0].date <= w[1].date));
        // Inbox display uses the latest INBOX message, not the user's sent reply.
        let inbox_deploy = inbox.iter().find(|t| t.id == "t-deploy").unwrap();
        assert!(inbox_deploy.from.email.contains("lucas"));
        let sent_deploy = sent.iter().find(|t| t.id == "t-deploy").unwrap();
        assert!(sent_deploy.from.is_me());
    }


    #[test]
    fn single_mode_lists_every_message_as_its_own_row() {
        let (_dir, store) = test_store();
        let single_q = |extra: ThreadQuery| ThreadQuery {
            folder: Some("inbox".into()),
            mode: Some("single".into()),
            ..extra
        };
        let threads = store.list_threads(&ThreadQuery { folder: Some("inbox".into()), ..Default::default() });
        let singles = store.list_threads(&single_q(ThreadQuery::default()));
        // More rows than conversations, exactly the inbox message count.
        let boot = store.bootstrap();
        let inbox_info = boot.folders.iter().find(|f| f.id == "inbox").unwrap();
        assert_eq!(inbox_info.total as usize, threads.len());
        assert_eq!(inbox_info.email_total as usize, singles.len());
        assert!(singles.len() > threads.len(), "seed inbox has multi-message threads");
        assert!(inbox_info.email_unread >= inbox_info.unread);
        // Every row is one message describing only itself.
        let mut ids = HashSet::new();
        for row in &singles {
            assert_eq!(row.message_count, 1);
            assert_eq!(row.email_ids, vec![row.id.clone()]);
            assert_eq!(row.latest_email_id, row.id);
            assert!(!row.thread_id.is_empty());
            assert_eq!(row.unread, row.unread_count == 1);
            assert!(ids.insert(row.id.clone()), "duplicate single row {}", row.id);
        }
        assert!(singles.windows(2).all(|w| w[0].latest_date >= w[1].latest_date));
        // A multi-message conversation splits into one row per message,
        // each keeping its own subject (Re: not stripped).
        let q4_thread = threads.iter().find(|t| t.id == "t-q4-review").unwrap();
        assert!(q4_thread.email_ids.len() >= 2);
        let q4_rows: Vec<&ThreadSummary> = singles.iter().filter(|t| t.thread_id == "t-q4-review").collect();
        assert_eq!(q4_rows.len(), q4_thread.email_ids.len());
        // Views filter per message, not per conversation.
        let unread = store.list_threads(&single_q(ThreadQuery { view: Some("unread".into()), ..Default::default() }));
        assert!(!unread.is_empty() && unread.iter().all(|t| t.unread && t.unread_count == 1));
        assert_eq!(unread.len() as u64, inbox_info.email_unread);
        let starred = store.list_threads(&single_q(ThreadQuery { view: Some("starred".into()), ..Default::default() }));
        assert!(starred.iter().all(|t| t.starred));
        let attach = store.list_threads(&single_q(ThreadQuery { view: Some("attachments".into()), ..Default::default() }));
        assert!(!attach.is_empty() && attach.iter().all(|t| t.has_attachments && t.attachment_count >= 1));
        // Search matches individual messages.
        let search = store.list_threads(&ThreadQuery {
            folder: Some("all".into()),
            q: Some("from:maya 設計系統".into()),
            mode: Some("single".into()),
            ..Default::default()
        });
        assert!(!search.is_empty() && search.iter().all(|t| t.message_count == 1));
        // Cursor walk covers every message once, in list order.
        let mut seen: Vec<String> = Vec::new();
        let mut cursor: Option<String> = None;
        loop {
            let page = store.list_threads_page(&single_q(ThreadQuery {
                limit: Some(7),
                cursor: cursor.clone(),
                ..Default::default()
            })).unwrap();
            assert_eq!(page.total, singles.len());
            seen.extend(page.threads.iter().map(|t| t.id.clone()));
            if !page.has_more { break; }
            cursor = page.next_cursor;
        }
        assert_eq!(seen, singles.iter().map(|t| t.id.clone()).collect::<Vec<_>>());
        // A cursor minted in one mode is refused in the other.
        let thread_page = store.list_threads_page(&ThreadQuery {
            folder: Some("inbox".into()), limit: Some(5), ..Default::default()
        }).unwrap();
        assert!(store.list_threads_page(&single_q(ThreadQuery {
            limit: Some(5), cursor: thread_page.next_cursor.clone(), ..Default::default()
        })).is_err());
        let single_page = store.list_threads_page(&single_q(ThreadQuery {
            limit: Some(5), ..Default::default()
        })).unwrap();
        assert!(store.list_threads_page(&ThreadQuery {
            folder: Some("inbox".into()), limit: Some(5),
            cursor: single_page.next_cursor.clone(), ..Default::default()
        }).is_err());
        // Unknown mode is rejected, never guessed.
        assert!(store.list_threads_page(&ThreadQuery {
            folder: Some("inbox".into()), mode: Some("singel".into()), ..Default::default()
        }).is_err());
        assert!(store.bulk_query(BulkQueryRequest {
            query: ThreadQuery { folder: Some("inbox".into()), mode: Some("singel".into()), ..Default::default() },
            action: "markRead".into(),
        }).is_err());
        // Single detail is exactly that message, not its conversation.
        let row = q4_rows[0];
        let detail = store.get_email_detail(&row.id).unwrap();
        assert_eq!(detail.id, row.id);
        assert_eq!(detail.messages.len(), 1);
        assert_eq!(detail.messages[0].id, row.id);
        assert_eq!(detail.subject, row.subject);
        assert!(store.get_email_detail("t-q4-review").is_err(), "thread id is not an email id");
        // Label message counts cover at least the conversation counts.
        for label in &boot.labels {
            assert!(label.email_total >= label.total, "label {}", label.id);
            assert!(label.email_unread >= label.unread, "label {}", label.id);
        }
    }

    #[test]
    fn paged_listing_cursor_offset_and_total() {
        let (_dir, store) = test_store();
        let all = store.list_threads(&ThreadQuery { folder: Some("inbox".into()), ..Default::default() });
        assert!(all.len() > 20);

        // Cursor walk covers every thread exactly once, in the same order.
        let mut seen: Vec<String> = Vec::new();
        let mut cursor: Option<String> = None;
        loop {
            let page = store.list_threads_page(&ThreadQuery {
                folder: Some("inbox".into()),
                limit: Some(7),
                cursor: cursor.clone(),
                ..Default::default()
            }).unwrap();
            assert_eq!(page.total, all.len());
            assert!(page.threads.len() <= 7);
            seen.extend(page.threads.iter().map(|t| t.id.clone()));
            if !page.has_more {
                assert!(page.next_cursor.is_none());
                break;
            }
            cursor = page.next_cursor;
            assert!(cursor.is_some());
        }
        assert_eq!(seen, all.iter().map(|t| t.id.clone()).collect::<Vec<_>>());

        // Offset deep-jump lands on the same slice.
        let deep = store.list_threads_page(&ThreadQuery {
            folder: Some("inbox".into()),
            limit: Some(5),
            offset: Some(20),
            ..Default::default()
        }).unwrap();
        assert_eq!(
            deep.threads.iter().map(|t| t.id.clone()).collect::<Vec<_>>(),
            all[20..25].iter().map(|t| t.id.clone()).collect::<Vec<_>>()
        );

        // Every sort order pages without duplicates.
        for sort in ["newest", "oldest", "sender", "unread"] {
            let mut ids: Vec<String> = Vec::new();
            let mut cursor: Option<String> = None;
            loop {
                let page = store.list_threads_page(&ThreadQuery {
                    folder: Some("inbox".into()),
                    sort: Some(sort.into()),
                    limit: Some(9),
                    cursor: cursor.clone(),
                    ..Default::default()
                }).unwrap();
                ids.extend(page.threads.iter().map(|t| t.id.clone()));
                if !page.has_more { break; }
                cursor = page.next_cursor;
            }
            let mut dedup = ids.clone();
            dedup.sort();
            dedup.dedup();
            assert_eq!(ids.len(), dedup.len(), "sort {sort} duplicated rows across pages");
            assert_eq!(ids.len(), all.len(), "sort {sort} lost rows across pages");
        }

        // Invalid cursor is an error, not a silent restart.
        assert!(store.list_threads_page(&ThreadQuery {
            folder: Some("inbox".into()),
            limit: Some(5),
            cursor: Some("not-a-cursor".into()),
            ..Default::default()
        }).is_err());

        // Search + view filters apply before paging; total reflects the filter.
        let filtered = store.list_threads_page(&ThreadQuery {
            folder: Some("inbox".into()),
            view: Some("unread".into()),
            limit: Some(3),
            ..Default::default()
        }).unwrap();
        assert!(filtered.total >= filtered.threads.len());
        assert!(filtered.threads.iter().all(|t| t.unread));
    }

    #[test]
    fn bulk_query_marks_whole_filtered_set_read() {
        let (_dir, store) = test_store();
        let before = store.list_threads(&ThreadQuery {
            folder: Some("inbox".into()),
            view: Some("unread".into()),
            ..Default::default()
        });
        assert!(!before.is_empty());
        let result = store.bulk_query(BulkQueryRequest {
            query: ThreadQuery { folder: Some("inbox".into()), ..Default::default() },
            action: "markRead".into(),
        }).unwrap();
        assert!(result.updated > 0);
        let after = store.list_threads(&ThreadQuery {
            folder: Some("inbox".into()),
            view: Some("unread".into()),
            ..Default::default()
        });
        assert!(after.is_empty(), "all inbox mail should be read after bulk-query markRead");
        // Destructive actions are refused.
        assert!(store.bulk_query(BulkQueryRequest {
            query: ThreadQuery { folder: Some("inbox".into()), ..Default::default() },
            action: "delete".into(),
        }).is_err());
    }

    #[test]
    fn category_filter_folder_scoped_ids_and_search_operators() {
        let (_dir, store) = test_store();

        // Category tabs filter the catalog end-to-end.
        let primary = store.list_threads(&ThreadQuery {
            folder: Some("inbox".into()),
            category: Some("primary".into()),
            ..Default::default()
        });
        let updates = store.list_threads(&ThreadQuery {
            folder: Some("inbox".into()),
            category: Some("updates".into()),
            ..Default::default()
        });
        let social = store.list_threads(&ThreadQuery {
            folder: Some("inbox".into()),
            category: Some("social".into()),
            ..Default::default()
        });
        assert!(!primary.is_empty() && !updates.is_empty(), "seed should populate primary and updates");
        assert!(primary.iter().all(|t| t.category == "primary"));
        assert!(updates.iter().all(|t| t.category == "updates"));
        assert!(social.iter().all(|t| t.category == "social"));
        let combined = primary.len() + updates.len() + social.len();
        let inbox = store.list_threads(&ThreadQuery { folder: Some("inbox".into()), ..Default::default() });
        assert_eq!(combined, inbox.len(), "every inbox thread belongs to exactly one category");

        // Bulk ids only cover messages matched by the current folder view.
        let sent = store.list_threads(&ThreadQuery { folder: Some("sent".into()), ..Default::default() });
        let deploy = store.get_thread("t-deploy").unwrap();
        let inbox_deploy = inbox.iter().find(|t| t.id == "t-deploy").unwrap();
        let sent_deploy = sent.iter().find(|t| t.id == "t-deploy").unwrap();
        assert!(!inbox_deploy.email_ids.is_empty());
        assert!(!sent_deploy.email_ids.is_empty());
        assert!(inbox_deploy.email_ids.iter().all(|id| deploy
            .messages
            .iter()
            .any(|m| &m.id == id && m.folder == "inbox")));
        assert!(sent_deploy.email_ids.iter().all(|id| deploy
            .messages
            .iter()
            .any(|m| &m.id == id && m.folder == "sent")));
        assert!(inbox_deploy.email_ids.iter().all(|id| !sent_deploy.email_ids.contains(id)));

        // Deleting a reply draft from Drafts removes only the draft, never the conversation.
        let draft = store
            .save_draft(DraftRequest {
                id: None,
                to: vec!["Maya Chen <maya@northstar.studio>".into()],
                cc: vec![],
                bcc: vec![],
                subject: "Re: Q4 設計衝刺回顧與下一步".into(),
                body_md: "先存草稿".into(),
                reply_to_thread_id: Some("t-q4-review".into()),
                attachment_ids: None,
            })
            .unwrap();
        let drafts = store.list_threads(&ThreadQuery { folder: Some("drafts".into()), ..Default::default() });
        let draft_thread = drafts.iter().find(|t| t.id == "t-q4-review").unwrap();
        assert_eq!(draft_thread.email_ids, vec![draft.id.clone()]);
        let before = store.get_thread("t-q4-review").unwrap().messages.len();
        store
            .bulk(BulkRequest { ids: draft_thread.email_ids.clone(), action: "delete".into(), label: None, ..Default::default() })
            .unwrap();
        let after = store.get_thread("t-q4-review").unwrap().messages.len();
        assert_eq!(after, before - 1);
        assert!(after >= 2);
        assert!(store.get_thread("t-q4-review").unwrap().messages.iter().all(|m| m.id != draft.id));

        // Search operators.
        let by_subject = store.list_threads(&ThreadQuery {
            folder: Some("all".into()),
            q: Some("subject:設計 is:read".into()),
            ..Default::default()
        });
        assert!(by_subject.iter().all(|t| t.subject.contains("設計")));
        assert!(by_subject.iter().all(|t| !t.unread));
        let by_to = store.list_threads(&ThreadQuery {
            folder: Some("sent".into()),
            q: Some("to:northstar".into()),
            ..Default::default()
        });
        assert!(!by_to.is_empty());
        assert!(by_to.iter().all(|t| {
            store.get_thread(&t.id).unwrap().messages.iter().any(|m| {
                m.to
                    .iter()
                    .chain(m.cc.iter())
                    .any(|c| format!("{} {}", c.name, c.email).to_lowercase().contains("northstar"))
            })
        }));
        let by_category = store.list_threads(&ThreadQuery {
            folder: Some("inbox".into()),
            q: Some("category:updates".into()),
            ..Default::default()
        });
        assert!(!by_category.is_empty());
        assert!(by_category.iter().all(|t| t.category == "updates"));
    }

    #[test]
    fn bulk_actions_update_markdown_and_move_files() {
        let (dir, store) = test_store();
        let thread = store.get_thread("t-q4-review").unwrap();
        let ids: Vec<String> = thread.messages.iter().map(|e| e.id.clone()).collect();
        let unread_before = thread.messages.iter().filter(|e| !e.read).count();
        let res = store.bulk(BulkRequest { ids: ids.clone(), action: "markRead".into(), label: None, ..Default::default() }).unwrap();
        assert_eq!(res.updated, unread_before);
        assert!(store.get_thread("t-q4-review").unwrap().messages.iter().all(|e| e.read));
        let inbox = store.list_threads(&ThreadQuery { folder: Some("inbox".into()), ..Default::default() });
        assert!(inbox.iter().all(|t| t.unread_count == 0 || t.id != "t-q4-review"));

        // Star + label
        store.bulk(BulkRequest { ids: ids.clone(), action: "unstar".into(), label: None, ..Default::default() }).unwrap();
        assert!(!store.get_thread("t-q4-review").unwrap().messages.iter().any(|e| e.starred));
        store.bulk(BulkRequest { ids: ids.clone(), action: "star".into(), label: None, ..Default::default() }).unwrap();
        store.bulk(BulkRequest { ids: ids.clone(), action: "addLabel".into(), label: Some("travel".into()), ..Default::default() }).unwrap();
        let t = store.get_thread("t-q4-review").unwrap();
        assert!(t.messages.iter().all(|e| e.starred && e.labels.iter().any(|l| l == "travel")));

        // Archive moves the markdown file
        store.bulk(BulkRequest { ids: ids.clone(), action: "archive".into(), label: None, ..Default::default() }).unwrap();
        let archived = store.get_thread("t-q4-review").unwrap();
        assert!(archived.messages.iter().all(|e| e.folder == "archive"));
        for e in &archived.messages {
            assert!(dir.path().join("vault").join("mail/archive").join(format!("{}.md", e.id)).exists());
            assert!(!dir.path().join("vault").join("mail/inbox").join(format!("{}.md", e.id)).exists());
        }

        // Trash then permanent delete
        store.bulk(BulkRequest { ids: ids.clone(), action: "trash".into(), label: None, ..Default::default() }).unwrap();
        let trash = store.list_threads(&ThreadQuery { folder: Some("trash".into()), ..Default::default() });
        assert!(trash.iter().any(|t| t.id == "t-q4-review"));
        let del = store.bulk(BulkRequest { ids: ids.clone(), action: "delete".into(), label: None, ..Default::default() }).unwrap();
        assert_eq!(del.deleted.len(), ids.len());
        assert!(store.get_thread("t-q4-review").is_err());
        // Index was persisted.
        drop(store);
        let reopened = Store::open(dir.path(), None, true).unwrap();
        assert!(reopened.get_thread("t-q4-review").is_err());
    }

    #[test]
    fn send_creates_sent_markdown_and_joins_reply_thread() {
        let (dir, store) = test_store();
        let reply = store
            .send(SendRequest {
                to: None,
                cc: Some(vec![]),
                bcc: Some(vec![]),
                subject: None,
                body_md: Some("謝謝，我週四會開場。\n\nAlex".into()),
                reply_to_thread_id: Some("t-q4-review".into()),
                reply_to_email_id: Some("m-q4-2".into()),
                draft_id: None,
                attachment_ids: None,
            })
            .unwrap();
        assert_eq!(reply.thread_id, "t-q4-review");
        assert_eq!(reply.subject, "Re: Q4 設計衝刺回顧與下一步");
        assert!(reply.to.iter().any(|c| c.email == "maya@northstar.studio" && c.name == "Maya Chen"));
        assert_eq!(reply.folder, "sent");
        assert!(dir.path().join("vault/mail/sent").join(format!("{}.md", reply.id)).exists());
        let thread = store.get_thread("t-q4-review").unwrap();
        assert_eq!(thread.messages.last().unwrap().id, reply.id);

        let new_mail = store
            .send(SendRequest {
                to: Some(vec!["new.person@example.com".into(), "Maya Chen <maya@northstar.studio>".into()]),
                cc: Some(vec![]),
                bcc: Some(vec![]),
                subject: Some("Hello".into()),
                body_md: Some("Body".into()),
                reply_to_thread_id: None,
                reply_to_email_id: None,
                draft_id: None,
                attachment_ids: None,
            })
            .unwrap();
        assert_ne!(new_mail.thread_id, "t-q4-review");
        assert_eq!(new_mail.to.len(), 2);
        assert_eq!(new_mail.to[1].name, "Maya Chen");

        let invalid = store.send(SendRequest {
            to: Some(vec!["not-an-email".into()]),
            cc: Some(vec![]),
            bcc: Some(vec![]),
            subject: Some("x".into()),
            body_md: Some("y".into()),
            reply_to_thread_id: None,
            reply_to_email_id: None,
            draft_id: None,
            attachment_ids: None,
        });
        assert!(invalid.is_err());
    }

    #[test]
    fn drafts_can_be_saved_sent_and_discarded() {
        let (dir, store) = test_store();
        let draft = store
            .save_draft(DraftRequest {
                id: None,
                to: vec!["Jonas Weber <jonas@northlight.studio>".into()],
                cc: vec![],
                bcc: vec![],
                subject: "合約問題".into(),
                body_md: "Jonas，想請教幾個問題。".into(),
                reply_to_thread_id: None,
                attachment_ids: None,
            })
            .unwrap();
        assert_eq!(draft.folder, "drafts");
        assert!(store.list_threads(&ThreadQuery { folder: Some("drafts".into()), ..Default::default() }).iter().any(|t| t.id == draft.thread_id));
        // Update the same draft
        let updated = store
            .save_draft(DraftRequest {
                id: Some(draft.id.clone()),
                to: vec!["Jonas Weber <jonas@northlight.studio>".into()],
                cc: vec![],
                bcc: vec![],
                subject: "合約問題（更新）".into(),
                body_md: "補上第三個問題。".into(),
                reply_to_thread_id: None,
                attachment_ids: None,
            })
            .unwrap();
        assert_eq!(updated.id, draft.id);
        assert_eq!(updated.subject, "合約問題（更新）");
        // Send from draft removes the draft
        let sent = store
            .send(SendRequest {
                to: None,
                cc: None,
                bcc: None,
                subject: None,
                body_md: None,
                reply_to_thread_id: None,
                reply_to_email_id: None,
                draft_id: Some(updated.id.clone()),
                attachment_ids: None,
            })
            .unwrap();
        assert_eq!(sent.subject, "合約問題（更新）");
        assert!(store.get_thread(&updated.thread_id).unwrap().messages.iter().all(|m| m.id != updated.id));
        assert!(!dir.path().join("vault/mail/drafts").join(format!("{}.md", updated.id)).exists());
        // Discard another draft permanently
        let draft2 = store
            .save_draft(DraftRequest {
                id: None,
                to: vec![],
                cc: vec![],
                bcc: vec![],
                subject: "暫存".into(),
                body_md: "".into(),
                reply_to_thread_id: None,
                attachment_ids: None,
            })
            .unwrap();
        let res = store.bulk(BulkRequest { ids: vec![draft2.id.clone()], action: "delete".into(), label: None, ..Default::default() }).unwrap();
        assert_eq!(res.deleted, vec![draft2.id.clone()]);
        assert!(store.list_threads(&ThreadQuery { folder: Some("drafts".into()), ..Default::default() }).iter().all(|t| t.id != draft2.thread_id));
    }

    #[test]
    fn staged_json_upload_keeps_content_separate_from_metadata() {
        let (_dir, store) = test_store();
        let raw = br#"{"hello":"world","items":[1,2,3]}"#.to_vec();
        let info = store.store_upload(Some("config.json"), Some("application/json"), raw.clone()).unwrap();
        assert_eq!(info.name, "config.json");
        assert_eq!(info.mime, "application/json");
        assert_eq!(info.kind, "text");
        let (loaded, path) = store.upload(&info.id).unwrap();
        assert_eq!(loaded.id, info.id);
        assert_eq!(fs::read(path).unwrap(), raw, "uploaded bytes must not be overwritten by the metadata record");
    }

    #[test]
    fn compose_uploads_attachments_into_draft_and_sent_markdown() {
        let (dir, store) = test_store();
        let img_bytes = b"\x89PNG\r\n\x1a\nfakepng".to_vec();
        let pdf_bytes = b"%PDF-1.4 fake".to_vec();
        let img = store.store_upload(Some("shot.png"), Some("image/png"), img_bytes.clone()).unwrap();
        let pdf = store.store_upload(Some("report.pdf"), None, pdf_bytes.clone()).unwrap();
        assert_eq!(img.kind, "image");
        assert_eq!(pdf.mime, "application/pdf");

        let body = format!("看圖：\n\n![shot](/api/uploads/{})\n\n請見附件。", img.id);
        let draft = store
            .save_draft(DraftRequest {
                id: None,
                to: vec!["Maya Chen <maya@northstar.studio>".into()],
                cc: vec![],
                bcc: vec![],
                subject: "附圖測試".into(),
                body_md: body.clone(),
                reply_to_thread_id: None,
                attachment_ids: Some(vec![img.id.clone(), pdf.id.clone()]),
            })
            .unwrap();
        assert_eq!(draft.attachments.len(), 2);
        assert!(draft.body_md.contains(&format!("/api/emails/{}/attachments/{}", draft.id, img.id)));
        assert!(!draft.body_md.contains("/api/uploads/"));
        let (_, _, img_path) = store.attachment(&draft.id, &img.id).unwrap();
        assert_eq!(fs::read(img_path).unwrap(), img_bytes);
        let (_, _, pdf_path) = store.attachment(&draft.id, &pdf.id).unwrap();
        assert_eq!(fs::read(pdf_path).unwrap(), pdf_bytes);

        // Updating the draft can drop an attachment and removes its file.
        let updated = store
            .save_draft(DraftRequest {
                id: Some(draft.id.clone()),
                to: vec!["Maya Chen <maya@northstar.studio>".into()],
                cc: vec![],
                bcc: vec![],
                subject: "附圖測試".into(),
                body_md: draft.body_md.clone(),
                reply_to_thread_id: None,
                attachment_ids: Some(vec![img.id.clone()]),
            })
            .unwrap();
        assert_eq!(updated.attachments.len(), 1);
        assert!(!dir.path().join(format!("vault/attachments/{}/{}.pdf", draft.id, pdf.id)).exists());

        // Sending the draft copies the kept attachment to the sent email folder and
        // rewrites inline image URLs to the new email id.
        let sent = store
            .send(SendRequest {
                to: None,
                cc: None,
                bcc: None,
                subject: None,
                body_md: None,
                reply_to_thread_id: None,
                reply_to_email_id: None,
                draft_id: Some(updated.id.clone()),
                attachment_ids: Some(vec![img.id.clone()]),
            })
            .unwrap();
        assert_eq!(sent.folder, "sent");
        assert_eq!(sent.attachments.len(), 1);
        assert!(sent.body_md.contains(&format!("/api/emails/{}/attachments/{}", sent.id, img.id)));
        assert!(dir.path().join(format!("vault/attachments/{}/{}.png", sent.id, img.id)).exists());
        assert!(!dir.path().join(format!("vault/attachments/{}", updated.id)).exists());
    }

    // ------------------------------------------------------------------
    // OnlyOffice flow using a local fake Document Server
    // ------------------------------------------------------------------
    #[tokio::test]
    async fn onlyoffice_session_download_callback_roundtrip() {
        use crate::office::OnlyOfficeConfig;
        let dir = tempfile::tempdir().unwrap();
        let cfg = OnlyOfficeConfig {
            public_url: "http://localhost:8082".into(),
            backend_url: "http://webmail.test".into(),
            jwt_secret: "secret-for-tests".into(),
        };
        let store = Store::open(dir.path(), Some(cfg.clone()), true).unwrap();
        let session = store.create_editor_session("m-q4-2", "att-q4-2-1", None).unwrap();
        assert!(session.can_edit);
        assert_eq!(session.doc_type, "slide");
        let dl_url = session.config["document"]["url"].as_str().unwrap().to_string();
        let token = dl_url.split("token=").nth(1).unwrap();
        let (att, bytes) = store.office_download(token).unwrap();
        assert_eq!(att.name, "Q4_設計回顧.pptx");
        assert!(bytes.len() > 1000);
        assert!(store.office_download(&format!("{token}x")).is_err());

        let cb_url = session.config["editorConfig"]["callbackUrl"].as_str().unwrap().to_string();
        let cb_ref = cb_url.split("token=").nth(1).unwrap();
        let claims = store.verify_callback_ref(cb_ref).unwrap();
        assert_eq!(claims.email_id, "m-q4-2");

        // Simulate Document Server callback token and edited bytes
        let new_bytes = b"PK\x03\x04-edited-document-bytes".to_vec();
        let mut callback = serde_json::json!({"key": session.config["document"]["key"], "status": 2, "url": "http://onlyoffice.test/cache/edited.pptx"});
        let cb_token = jsonwebtoken::encode(
            &jsonwebtoken::Header::new(jsonwebtoken::Algorithm::HS256),
            &callback,
            &jsonwebtoken::EncodingKey::from_secret(cfg.jwt_secret.as_bytes()),
        )
        .unwrap();
        callback["token"] = serde_json::Value::String(cb_token.clone());
        let verified = store.verify_callback_token(&cb_token).unwrap();
        assert_eq!(verified["status"], 2);
        assert!(store.verify_callback_token("bogus").is_err());
        assert!(store.store_office_result(&claims, &new_bytes, 2).unwrap());
        let (_, _, path) = store.attachment("m-q4-2", "att-q4-2-1").unwrap();
        assert_eq!(fs::read(path).unwrap(), new_bytes);
        // Size updated in catalog + markdown, and the next session gets a fresh key.
        let thread = store.get_thread("t-q4-review").unwrap();
        let msg = thread.messages.iter().find(|m| m.id == "m-q4-2").unwrap();
        assert_eq!(msg.attachments[0].size, new_bytes.len() as u64);
        let md = fs::read_to_string(store.md_path(msg)).unwrap();
        assert!(md.contains(&format!("size: {}", new_bytes.len())));
        let session2 = store.create_editor_session("m-q4-2", "att-q4-2-1", None).unwrap();
        assert_ne!(session2.config["document"]["key"], session.config["document"]["key"]);

        // Disabled installations return a clear error.
        let disabled = Store::open(tempfile::tempdir().unwrap().path(), None, true).unwrap();
        assert!(matches!(disabled.create_editor_session("m-q4-2", "att-q4-2-1", None), Err(StoreError::Office(OfficeError::Disabled))));
    }

    #[test]
    fn onlyoffice_supports_staged_compose_uploads() {
        use crate::office::OnlyOfficeConfig;
        let dir = tempfile::tempdir().unwrap();
        let cfg = OnlyOfficeConfig {
            public_url: "http://localhost:8082".into(),
            backend_url: "http://webmail.test".into(),
            jwt_secret: "secret-for-tests".into(),
        };
        let store = Store::open(dir.path(), Some(cfg.clone()), true).unwrap();
        let uploaded = store.store_upload(Some("memo.docx"), None, b"PK\x03\x04-docx-bytes".to_vec()).unwrap();
        assert!(uploaded.office);
        let session = store.create_upload_editor_session(&uploaded.id, Some("view")).unwrap();
        assert!(!session.can_edit);
        assert_eq!(session.doc_type, "word");
        let key = session.config["document"]["key"].clone();

        // Download ref resolves back to the staged upload bytes.
        let dl_token = session.config["document"]["url"].as_str().unwrap().split("token=").nth(1).unwrap();
        let dl = store.office_download(dl_token);
        assert!(dl.is_ok(), "upload download failed: {:?}", dl.err());
        let (att, bytes) = dl.unwrap();
        assert_eq!(att.name, "memo.docx");
        assert_eq!(bytes, b"PK\x03\x04-docx-bytes");

        // Edit callback overwrites the staged upload and updates its metadata size.
        let cb_ref = session.config["editorConfig"]["callbackUrl"].as_str().unwrap().split("token=").nth(1).unwrap();
        let claims = store.verify_callback_ref(cb_ref).unwrap();
        assert_eq!(claims.email_id, format!("upload:{}", uploaded.id));
        let edited = b"PK\x03\x04-edited-docx".to_vec();
        assert!(store.store_office_result(&claims, &edited, 2).unwrap());
        let (info, path) = store.upload(&uploaded.id).unwrap();
        assert_eq!(info.size, edited.len() as u64);
        assert_eq!(fs::read(path).unwrap(), edited);

        // Mode participates in the document key so view/edit sessions don't share cache.
        let edit_session = store.create_upload_editor_session(&uploaded.id, Some("edit")).unwrap();
        assert!(edit_session.can_edit);
        assert_ne!(edit_session.config["document"]["key"], key);
    }

    #[test]
    fn custom_labels_crud_search_and_delete_strips_mail() {
        let (_dir, store) = test_store();
        // Presets are seeded as user-owned definitions.
        assert_eq!(store.bootstrap().labels.len(), LABELS.len());

        // Create + validation.
        let created = store
            .create_label(LabelRequest { name: "專案甲".into(), color: "#3e7cb1".into() })
            .unwrap();
        assert_eq!(created.color, "#3E7CB1");
        assert_eq!(created.total, 0);
        assert!(store.create_label(LabelRequest { name: "專案甲".into(), color: "#000000".into() }).is_err());
        assert!(store.create_label(LabelRequest { name: "  ".into(), color: "#000000".into() }).is_err());
        assert!(store.create_label(LabelRequest { name: "x".into(), color: "red".into() }).is_err());

        // Apply to a thread's messages, then find it by filter and by name search.
        let inbox = store.list_threads(&ThreadQuery { folder: Some("inbox".into()), ..Default::default() });
        let target = &inbox[0];
        store.bulk(BulkRequest {
            ids: target.email_ids.clone(),
            action: "addLabel".into(),
            label: Some(created.id.clone()),
            ..Default::default()
        }).unwrap();
        let by_filter = store.list_threads(&ThreadQuery {
            folder: Some("all".into()),
            label: Some(created.id.clone()),
            ..Default::default()
        });
        assert_eq!(by_filter.len(), 1);
        assert_eq!(by_filter[0].id, target.id);
        for q in ["tag:專案甲", "label:專案甲", "標籤:專案甲"] {
            let hits = store.list_threads(&ThreadQuery {
                folder: Some("all".into()),
                q: Some(q.into()),
                ..Default::default()
            });
            assert!(hits.iter().any(|t| t.id == target.id), "search {q} missed labelled thread");
        }
        assert_eq!(store.bootstrap().labels.iter().find(|l| l.id == created.id).unwrap().total, 1);

        // Rename/recolor does not touch mail; search follows the new name.
        let renamed = store
            .update_label(&created.id, LabelRequest { name: "專案乙".into(), color: "#F26B3A".into() })
            .unwrap();
        assert_eq!(renamed.name, "專案乙");
        let hits = store.list_threads(&ThreadQuery {
            folder: Some("all".into()),
            q: Some("tag:專案乙".into()),
            ..Default::default()
        });
        assert!(hits.iter().any(|t| t.id == target.id));

        // Delete strips the label but keeps the mail.
        let result = store.delete_label(&created.id).unwrap();
        assert_eq!(result.affected_threads, 1);
        assert!(result.affected_emails >= 1);
        assert!(store.get_thread(&target.id).is_ok());
        let after = store.list_threads(&ThreadQuery {
            folder: Some("all".into()),
            label: Some(created.id.clone()),
            ..Default::default()
        });
        assert!(after.is_empty());
        assert!(store.delete_label(&created.id).is_err());
    }
    fn incoming(folder: &str, local: &str, uid: u32) -> IncomingMessage {
        IncomingMessage {
            dedupe_key: "multi-1@example.com".to_string(),
            message_id: Some("multi-1@example.com".to_string()),
            references: vec![],
            in_reply_to: vec![],
            folder: folder.to_string(),
            local_folder: local.to_string(),
            from: Contact::new("Alice", "alice@example.com"),
            from_all: vec![],
            reply_to: vec![],
            to: vec![Contact::new("Ming", "ming@example.com")],
            cc: vec![],
            subject: "多資料夾測試".to_string(),
            date: Utc::now(),
            date_suspect: false,
            read: false,
            starred: false,
            keywords: vec![],
            body_md: "body".to_string(),
            body_html: None,
            attachments: vec![],
            imap_uid: Some(uid),
            uid_validity: Some(7),
            raw_sha256: "0".repeat(64),
            raw_size: 100,
            calendar: None,
            auth: None,
            account_key: None,
            warnings: vec![],
            local_only: false,
        }
    }

    #[test]
    fn import_rewrites_cid_and_stores_html_sidecar() {
        let (_dir, store) = test_store();
        let mut msg = incoming("INBOX", "inbox", 42);
        msg.body_md = "![標誌](cid:logo@bank)\n\n| 項目 | 內容 |\n| --- | --- |\n| 金額 | 100 |".to_string();
        msg.body_html = Some("<table><tr><td><img src=\"cid:logo@bank\"></td></tr></table>".to_string());
        msg.attachments = vec![crate::mailio::IncomingAttachment {
            name: "logo.png".to_string(),
            mime: "image/png".to_string(),
            bytes: vec![1, 2, 3],
            content_id: Some("logo@bank".to_string()),
        }];
        assert_eq!(store.import_incoming(vec![msg]).unwrap().added, 1);
        let state = store.state.read().unwrap();
        let email = state.emails.iter().find(|e| e.message_id.as_deref() == Some("multi-1@example.com")).unwrap().clone();
        drop(state);
        let att_id = email.attachments[0].id.clone();
        assert_eq!(email.attachments[0].content_id.as_deref(), Some("logo@bank"));
        let loaded = store.email_by_id(&email.id).unwrap();
        assert!(loaded.has_html);
        assert!(
            loaded.body_md.contains(&format!("/api/emails/{}/attachments/{att_id}", email.id)),
            "{}",
            loaded.body_md
        );
        assert!(!loaded.body_md.contains("cid:"));
        assert!(store.email_html(&email.id).unwrap().contains("cid:logo@bank"));
        // Old-mail backfill path re-converts + rewrites again.
        let mut again = incoming("INBOX", "inbox", 42);
        again.body_md = "![標誌](cid:logo@bank)".to_string();
        again.body_html = Some("<p>html</p>".to_string());
        again.attachments = vec![crate::mailio::IncomingAttachment {
            name: "logo.png".to_string(),
            mime: "image/png".to_string(),
            bytes: vec![1, 2, 3],
            content_id: Some("logo@bank".to_string()),
        }];
        let body = store.backfill_html(&email.id, &again).unwrap();
        assert!(body.contains("/api/emails/"), "{body}");
    }

    #[test]
    fn multi_folder_import_dedupes_and_reconciles() {
        let (_dir, store) = test_store();
        store
            .save_server_folders(vec![
                ServerFolderDef {
                    name: "INBOX".into(),
                    display_name: "INBOX".into(),
                    delimiter: Some("/".into()),
                    special_use: None,
                    special_use_from_attributes: false,
                    local_id: "inbox".into(),
                    selectable: true,
                },
                ServerFolderDef {
                    name: "專案/曜星".into(),
                    display_name: "專案/曜星".into(),
                    delimiter: Some("/".into()),
                    special_use: None,
                    special_use_from_attributes: false,
                    local_id: "imap:專案/曜星".into(),
                    selectable: true,
                },
            ])
            .unwrap();

        // Same message in INBOX and a custom folder: one local copy,
        // two recorded locations, visible in the custom folder view
        // after the INBOX copy disappears on the server.
        let r1 = store.import_incoming(vec![incoming("INBOX", "inbox", 10)]).unwrap();
        assert_eq!(r1.added, 1);
        let r2 = store
            .import_incoming(vec![incoming("專案/曜星", "imap:專案/曜星", 3)])
            .unwrap();
        assert_eq!(r2.added, 0, "same Message-ID must not duplicate");
        let id = format!("m-{}", short_hash("multi-1@example.com"));
        let email = store.email_by_id(&id).unwrap();
        assert_eq!(email.imap_locations.len(), 2);
        assert_eq!(email.folder, "inbox", "primary view kept while INBOX location exists");

        // Server-side: removed from INBOX only -> view follows to custom.
        let present: HashSet<u32> = HashSet::new();
        store.reconcile_folder("INBOX", &present, Some(7)).unwrap();
        let email = store.email_by_id(&id).unwrap();
        assert_eq!(email.imap_locations.len(), 1);
        assert_eq!(email.folder, "imap:專案/曜星");
        assert!(!email.remote_deleted);
        let custom = store.list_threads(&ThreadQuery {
            folder: Some("imap:專案/曜星".into()),
            ..Default::default()
        });
        assert!(custom.iter().any(|t| t.email_ids.contains(&id)));
        // Bootstrap exposes the custom folder.
        let boot = store.bootstrap();
        assert!(boot
            .folders
            .iter()
            .any(|f| f.custom && f.id == "imap:專案/曜星" && f.name.as_deref() == Some("曜星")));

        // Gone everywhere: kept locally, flagged remote_deleted.
        store.reconcile_folder("專案/曜星", &present, Some(7)).unwrap();
        let email = store.email_by_id(&id).unwrap();
        assert!(email.imap_locations.is_empty());
        assert!(email.remote_deleted);

        // Reappears: flag clears, location recorded again.
        store.import_incoming(vec![incoming("INBOX", "inbox", 11)]).unwrap();
        let email = store.email_by_id(&id).unwrap();
        assert!(!email.remote_deleted);
        assert_eq!(email.imap_locations.len(), 1);
        assert_eq!(email.folder, "inbox");
    }


    #[test]
    fn junk_and_trash_follow_server_delete_other_folders_keep_local_copy() {
        let (dir, store) = test_store();
        let def = |name: &str, local_id: &str, special: Option<&str>| ServerFolderDef {
            name: name.into(),
            display_name: name.into(),
            delimiter: Some("/".into()),
            special_use: special.map(str::to_string),
            special_use_from_attributes: special.is_some(),
            local_id: local_id.into(),
            selectable: true,
        };
        store
            .save_server_folders(vec![
                def("INBOX", "inbox", None),
                def("Junk Email", "junk", Some("junk")),
                def("Deleted Items", "trash", Some("trash")),
                // Name-guessed loser demoted to a custom view: leaf is
                // "Junk" but it is NOT the junk folder.
                def("專案/Junk", "imap:專案/Junk", None),
            ])
            .unwrap();
        let msg = |key: &str, folder: &str, local: &str, uid: u32| {
            let mut m = incoming(folder, local, uid);
            m.dedupe_key = key.into();
            m.message_id = Some(key.into());
            m
        };
        let empty: HashSet<u32> = HashSet::new();

        // Junk only: server-side delete removes the local copy + file.
        store.import_incoming(vec![msg("junk-1@example.com", "Junk Email", "junk", 10)]).unwrap();
        let junk_id = format!("m-{}", short_hash("junk-1@example.com"));
        let junk_md = dir.path().join("vault/mail/junk").join(format!("{junk_id}.md"));
        assert!(junk_md.exists(), "junk .md written before reconcile");
        assert_eq!(store.reconcile_folder("Junk Email", &empty, Some(7)).unwrap(), 1);
        assert!(store.email_by_id(&junk_id).is_err(), "junk local copy must follow server delete");
        assert!(!junk_md.exists(), "junk .md removed with the local copy");

        // Deleted + INBOX locations: dropping Deleted keeps the copy
        // (only that location goes); then INBOX vanishing keeps it
        // flagged remote_deleted instead of deleting.
        store.import_incoming(vec![msg("multi-del@example.com", "INBOX", "inbox", 20)]).unwrap();
        store.import_incoming(vec![msg("multi-del@example.com", "Deleted Items", "trash", 21)]).unwrap();
        let multi_id = format!("m-{}", short_hash("multi-del@example.com"));
        assert_eq!(store.email_by_id(&multi_id).unwrap().imap_locations.len(), 2);
        store.reconcile_folder("Deleted Items", &empty, Some(7)).unwrap();
        let email = store.email_by_id(&multi_id).unwrap();
        assert_eq!(email.imap_locations.len(), 1, "only the Deleted location is removed");
        assert_eq!(email.imap_locations[0].folder, "INBOX");
        assert!(!email.remote_deleted);
        store.reconcile_folder("INBOX", &empty, Some(7)).unwrap();
        let email = store.email_by_id(&multi_id).unwrap();
        assert!(email.imap_locations.is_empty());
        assert!(email.remote_deleted, "INBOX disappearance keeps local copy with warning flag");

        // Trash only: follows the server delete like junk.
        store.import_incoming(vec![msg("trash-1@example.com", "Deleted Items", "trash", 30)]).unwrap();
        let trash_id = format!("m-{}", short_hash("trash-1@example.com"));
        store.reconcile_folder("Deleted Items", &empty, Some(7)).unwrap();
        assert!(store.email_by_id(&trash_id).is_err(), "trash local copy must follow server delete");

        // Already flagged junk with no locations (flagged before
        // follow-delete existed): next junk reconcile removes it.
        store.import_incoming(vec![msg("junk-old@example.com", "Junk Email", "junk", 40)]).unwrap();
        let old_id = format!("m-{}", short_hash("junk-old@example.com"));
        {
            let mut state = store.state.write().unwrap();
            let email = state.emails.iter_mut().find(|e| e.id == old_id).unwrap();
            email.imap_locations.clear();
            email.imap_uid = None;
            email.imap_folder = None;
            email.remote_deleted = true;
        }
        assert_eq!(store.reconcile_folder("Junk Email", &empty, Some(7)).unwrap(), 1);
        assert!(store.email_by_id(&old_id).is_err(), "stale flagged junk copy removed on reconcile");

        // Demoted custom "專案/Junk" is not the junk folder: kept + flagged.
        store.import_incoming(vec![msg("custom-junk@example.com", "專案/Junk", "imap:專案/Junk", 50)]).unwrap();
        let custom_id = format!("m-{}", short_hash("custom-junk@example.com"));
        store.reconcile_folder("專案/Junk", &empty, Some(7)).unwrap();
        let email = store.email_by_id(&custom_id).unwrap();
        assert!(email.remote_deleted, "custom folder keeps local copy");
    }

    #[test]
    fn self_sent_rewritten_message_id_merges_and_shows_in_inbox() {
        // Outlook submission rewrites the Message-ID and auto-saves
        // to Sent: the synced Sent + INBOX copies must merge into
        // the locally finalized Sent copy (one copy, two locations,
        // visible in both views), not duplicate in Sent while the
        // INBOX location stays hidden.
        let (_dir, store) = test_store();
        let sent = store
            .send(SendRequest {
                to: Some(vec!["alex.lin@webmaila.app".into()]),
                cc: Some(vec![]),
                bcc: Some(vec![]),
                subject: Some("自寄改寫測試".into()),
                body_md: Some("第一行內容\n\n第二行內容".into()),
                reply_to_thread_id: None,
                reply_to_email_id: None,
                draft_id: None,
                attachment_ids: None,
            })
            .unwrap();
        let boot_before = store.bootstrap();
        let count_of = |boot: &Bootstrap, id: &str| {
            boot.folders.iter().find(|f| f.id == id).unwrap().email_total
        };
        let twin = |folder: &str, local: &str, uid: u32, read: bool, hash: &str| {
            let mut msg = incoming(folder, local, uid);
            msg.dedupe_key = "rewritten@prod.outlook.com".into();
            msg.message_id = Some("rewritten@prod.outlook.com".into());
            msg.from = Contact::new("Alex Lin", "alex.lin@webmaila.app");
            msg.to = vec![Contact::new("Alex Lin", "alex.lin@webmaila.app")];
            msg.subject = "自寄改寫測試".into();
            msg.date = sent.date + chrono::Duration::seconds(2);
            msg.body_md = "第一行內容\n\n第二行內容".into();
            msg.read = read;
            msg.raw_sha256 = hash.repeat(64);
            msg
        };
        let r = store
            .import_incoming(vec![twin("Sent", "sent", 99, true, "a")])
            .unwrap();
        assert_eq!(r.added, 0, "server Sent twin must not duplicate the local Sent copy");
        let merged = store.email_by_id(&sent.id).unwrap();
        assert_eq!(merged.imap_locations.len(), 1);
        assert_eq!(merged.imap_locations[0].folder, "Sent");
        assert_eq!(
            merged.message_id.as_deref(),
            Some("rewritten@prod.outlook.com"),
            "server Message-ID adopted for later dedup/threading"
        );
        assert_eq!(merged.folder, "sent");
        assert!(merged.body_md.contains("第一行內容"), "local Markdown body kept");

        let r = store
            .import_incoming(vec![twin("INBOX", "inbox", 100, false, "b")])
            .unwrap();
        assert_eq!(r.added, 0, "INBOX copy is the same message");
        let merged = store.email_by_id(&sent.id).unwrap();
        assert_eq!(merged.imap_locations.len(), 2);
        assert!(!merged.read, "unread INBOX copy surfaces as unread");

        for folder in ["inbox", "sent"] {
            let threads = store.list_threads(&ThreadQuery {
                folder: Some(folder.into()),
                q: Some("自寄改寫測試".into()),
                ..Default::default()
            });
            assert!(
                threads.iter().any(|t| t.email_ids.contains(&sent.id)),
                "self-sent mail must show in {folder}"
            );
        }
        let boot_after = store.bootstrap();
        assert_eq!(
            count_of(&boot_after, "inbox"),
            count_of(&boot_before, "inbox") + 1,
            "inbox badge counts the INBOX location"
        );
        assert_eq!(
            count_of(&boot_after, "sent"),
            count_of(&boot_before, "sent"),
            "sent badge does not double-count the merged copy"
        );

        // Reverse sync order (INBOX twin first, Sent second) also
        // lands on the one local copy.
        let sent2 = store
            .send(SendRequest {
                to: Some(vec!["alex.lin@webmaila.app".into()]),
                cc: Some(vec![]),
                bcc: Some(vec![]),
                subject: Some("自寄反序測試".into()),
                body_md: Some("反序內容".into()),
                reply_to_thread_id: None,
                reply_to_email_id: None,
                draft_id: None,
                attachment_ids: None,
            })
            .unwrap();
        let twin2 = |folder: &str, local: &str, uid: u32, read: bool, hash: &str| {
            let mut msg = incoming(folder, local, uid);
            msg.dedupe_key = "rewritten2@prod.outlook.com".into();
            msg.message_id = Some("rewritten2@prod.outlook.com".into());
            msg.from = Contact::new("Alex Lin", "alex.lin@webmaila.app");
            msg.to = vec![Contact::new("Alex Lin", "alex.lin@webmaila.app")];
            msg.subject = "自寄反序測試".into();
            msg.date = sent2.date + chrono::Duration::seconds(3);
            msg.body_md = "反序內容".into();
            msg.read = read;
            msg.raw_sha256 = hash.repeat(64);
            msg
        };
        assert_eq!(
            store.import_incoming(vec![twin2("INBOX", "inbox", 110, false, "e")]).unwrap().added,
            0
        );
        assert_eq!(
            store.import_incoming(vec![twin2("Sent", "sent", 111, true, "f")]).unwrap().added,
            0
        );
        let merged2 = store.email_by_id(&sent2.id).unwrap();
        assert_eq!(merged2.imap_locations.len(), 2);
        assert!(!merged2.read, "Sent read copy must not mask unread INBOX");
    }


    /// Server folder defs like Outlook: Deleted is the trash view.
    fn outlook_defs(store: &Store) {
        let def = |name: &str, local_id: &str, special: Option<&str>| ServerFolderDef {
            name: name.into(),
            display_name: name.into(),
            delimiter: Some("/".into()),
            special_use: special.map(str::to_string),
            special_use_from_attributes: special.is_some(),
            local_id: local_id.into(),
            selectable: true,
        };
        store
            .save_server_folders(vec![
                def("INBOX", "inbox", None),
                def("Sent", "sent", Some("sent")),
                def("Deleted", "trash", Some("trash")),
                def("Archive", "archive", Some("archive")),
                def("Junk", "junk", Some("junk")),
            ])
            .unwrap();
    }

    /// One self-sent message: Sent + INBOX locations, primary "sent".
    fn self_sent_synced(store: &Store, key: &str, subject: &str) -> String {
        for (folder, local, uid) in [("Sent", "sent", 20), ("INBOX", "inbox", 30)] {
            let mut msg = incoming(folder, local, uid);
            msg.dedupe_key = key.to_string();
            msg.message_id = Some(key.to_string());
            msg.subject = subject.to_string();
            store.import_incoming(vec![msg]).unwrap();
        }
        let id = format!("m-{}", short_hash(key));
        let email = store.email_by_id(&id).unwrap();
        assert_eq!(email.folder, "sent", "primary is the Sent copy");
        assert_eq!(email.imap_locations.len(), 2);
        id
    }

    fn location_folders(store: &Store, id: &str) -> Vec<String> {
        let mut folders: Vec<String> = store
            .email_by_id(id)
            .unwrap()
            .imap_locations
            .iter()
            .map(|loc| loc.folder.clone())
            .collect();
        folders.sort();
        folders
    }

    fn in_view(store: &Store, folder: &str, id: &str) -> bool {
        store
            .list_threads(&ThreadQuery {
                folder: Some(folder.into()),
                ..Default::default()
            })
            .iter()
            .any(|t| t.email_ids.iter().any(|e| e == id))
    }

    fn bulk_from(store: &Store, id: &str, action: &str, source: &str) {
        let result = store
            .bulk(BulkRequest {
                ids: vec![id.to_string()],
                action: action.into(),
                label: None,
                source_folder: Some(source.into()),
            })
            .unwrap();
        assert_eq!(result.updated, 1, "{action} from {source}");
        assert!(result.errors.is_empty(), "{action} from {source}: {:?}", result.errors);
    }

    #[test]
    fn delete_self_sent_from_inbox_moves_only_inbox_copy() {
        // Ken's bug: deleting self-sent mail from the inbox moved the
        // Sent copy to Deleted and left the INBOX copy behind, so it
        // showed in both the inbox and Deleted. Only the acted-from
        // copy may move.
        let (_dir, store) = test_store();
        outlook_defs(&store);
        let id = self_sent_synced(&store, "self-del-inbox@example.com", "自寄刪收件匣");

        // Summary folders follow the browsed view, not the primary.
        for (view, expected) in [("inbox", "inbox"), ("sent", "sent")] {
            let threads = store.list_threads(&ThreadQuery {
                folder: Some(view.into()),
                q: Some("自寄刪收件匣".into()),
                ..Default::default()
            });
            let summary = threads.iter().find(|t| t.email_ids.contains(&id)).unwrap();
            assert_eq!(summary.latest_folder, expected, "latestFolder in {view}");
            assert_eq!(summary.email_folders, vec![expected.to_string()]);
        }
        let count = |folder: &str| {
            store
                .bootstrap()
                .folders
                .iter()
                .find(|f| f.id == folder)
                .unwrap()
                .email_total
        };
        let (inbox_before, sent_before, trash_before) =
            (count("inbox"), count("sent"), count("trash"));

        bulk_from(&store, &id, "delete", "inbox");
        assert_eq!(location_folders(&store, &id), vec!["Deleted", "Sent"]);
        assert_eq!(store.email_by_id(&id).unwrap().folder, "sent", "primary stays Sent");
        assert!(!in_view(&store, "inbox", &id), "gone from inbox");
        assert!(in_view(&store, "sent", &id), "still in Sent");
        assert!(in_view(&store, "trash", &id), "now in Deleted");
        assert_eq!(count("inbox"), inbox_before - 1);
        assert_eq!(count("sent"), sent_before);
        assert_eq!(count("trash"), trash_before + 1);

        // Sync afterwards must not resurrect the INBOX copy: the
        // server INBOX no longer holds it (reconcile), and importing
        // the Deleted copy dedupes onto the same record.
        store.reconcile_folder("INBOX", &HashSet::new(), Some(7)).unwrap();
        let mut deleted_copy = incoming("Deleted", "trash", 55);
        deleted_copy.dedupe_key = "self-del-inbox@example.com".into();
        deleted_copy.message_id = Some("self-del-inbox@example.com".into());
        deleted_copy.subject = "自寄刪收件匣".into();
        assert_eq!(store.import_incoming(vec![deleted_copy]).unwrap().added, 0);
        assert_eq!(location_folders(&store, &id), vec!["Deleted", "Sent"]);
        assert!(!in_view(&store, "inbox", &id));

        // Permanent delete from the Deleted view removes every
        // location, including the surviving Sent copy.
        bulk_from(&store, &id, "delete", "trash");
        assert!(store.email_by_id(&id).is_err(), "permanent delete removes the record");
        for view in ["inbox", "sent", "trash"] {
            assert!(!in_view(&store, view, &id), "gone from {view}");
        }
    }

    #[test]
    fn move_self_sent_only_moves_acted_from_copy() {
        let (_dir, store) = test_store();
        outlook_defs(&store);

        // Delete from Sent: only the Sent copy goes to Deleted.
        let id = self_sent_synced(&store, "self-del-sent@example.com", "自寄刪已寄出");
        bulk_from(&store, &id, "delete", "sent");
        assert_eq!(location_folders(&store, &id), vec!["Deleted", "INBOX"]);
        assert_eq!(store.email_by_id(&id).unwrap().folder, "inbox");
        assert!(!in_view(&store, "sent", &id));
        assert!(in_view(&store, "inbox", &id));
        assert!(in_view(&store, "trash", &id));
        // Undo (move Deleted back to Sent) restores both copies.
        store
            .apply_remote_move(
                &id,
                "sent",
                "Deleted",
                Some(ImapLocation { folder: "Sent".into(), uid: Some(61), uid_validity: Some(7) }),
                Some("trash"),
            )
            .unwrap();
        assert_eq!(location_folders(&store, &id), vec!["INBOX", "Sent"]);
        assert!(in_view(&store, "sent", &id) && in_view(&store, "inbox", &id));

        // Archive from the inbox: only the INBOX copy is archived.
        let id = self_sent_synced(&store, "self-archive@example.com", "自寄封存");
        bulk_from(&store, &id, "archive", "inbox");
        assert_eq!(location_folders(&store, &id), vec!["Archive", "Sent"]);
        assert!(!in_view(&store, "inbox", &id));
        assert!(in_view(&store, "sent", &id) && in_view(&store, "archive", &id));

        // Junk from the inbox: only the INBOX copy is junked, and
        // the surviving Sent copy keeps the primary folder.
        let id = self_sent_synced(&store, "self-junk@example.com", "自寄垃圾");
        bulk_from(&store, &id, "junk", "inbox");
        assert_eq!(location_folders(&store, &id), vec!["Junk", "Sent"]);
        assert_eq!(store.email_by_id(&id).unwrap().folder, "sent");
        assert!(!in_view(&store, "inbox", &id));
        assert!(in_view(&store, "sent", &id) && in_view(&store, "junk", &id));

        // Server-move mirror (apply_remote_move) with the INBOX copy
        // as source: primary/mirror stay on the Sent copy.
        let id = self_sent_synced(&store, "self-remote@example.com", "自寄遠端刪");
        store
            .apply_remote_move(
                &id,
                "trash",
                "INBOX",
                Some(ImapLocation { folder: "Deleted".into(), uid: Some(71), uid_validity: Some(7) }),
                Some("inbox"),
            )
            .unwrap();
        let email = store.email_by_id(&id).unwrap();
        assert_eq!(location_folders(&store, &id), vec!["Deleted", "Sent"]);
        assert_eq!(email.folder, "sent");
        assert_eq!(email.imap_folder.as_deref(), Some("Sent"), "mirror follows primary");
        assert!(!in_view(&store, "inbox", &id));
        assert!(in_view(&store, "sent", &id) && in_view(&store, "trash", &id));

        // Already-broken state (primary trash, INBOX + Deleted
        // locations): deleting from the inbox again finishes the
        // job instead of counting as already-in-trash.
        let mut first = incoming("Deleted", "trash", 80);
        first.dedupe_key = "self-broken@example.com".into();
        first.message_id = Some("self-broken@example.com".into());
        first.subject = "自寄已壞狀態".into();
        store.import_incoming(vec![first]).unwrap();
        let mut second = incoming("INBOX", "inbox", 81);
        second.dedupe_key = "self-broken@example.com".into();
        second.message_id = Some("self-broken@example.com".into());
        second.subject = "自寄已壞狀態".into();
        store.import_incoming(vec![second]).unwrap();
        let id = format!("m-{}", short_hash("self-broken@example.com"));
        assert_eq!(store.email_by_id(&id).unwrap().folder, "trash");
        bulk_from(&store, &id, "delete", "inbox");
        assert_eq!(location_folders(&store, &id), vec!["Deleted"]);
        assert!(!in_view(&store, "inbox", &id));
        assert!(in_view(&store, "trash", &id));

        // Server does not auto-save Sent (e.g. Stalwart): the local
        // Sent copy merged with the INBOX server copy, so locations
        // are [INBOX] and primary "sent" is a local-only view.
        // Deleting from the inbox keeps the Sent view; deleting
        // from Sent afterwards removes it.
        let mut msg = incoming("INBOX", "inbox", 90);
        msg.dedupe_key = "self-local-sent@example.com".into();
        msg.message_id = Some("self-local-sent@example.com".into());
        msg.subject = "自寄本機已寄出".into();
        store.import_incoming(vec![msg]).unwrap();
        let id = format!("m-{}", short_hash("self-local-sent@example.com"));
        {
            let mut state = store.state.write().unwrap();
            let email = state.emails.iter_mut().find(|e| e.id == id).unwrap();
            store.move_email(email, "sent").unwrap();
        }
        assert_eq!(location_folders(&store, &id), vec!["INBOX"]);
        assert!(in_view(&store, "inbox", &id) && in_view(&store, "sent", &id));
        bulk_from(&store, &id, "delete", "inbox");
        assert_eq!(location_folders(&store, &id), vec!["Deleted"]);
        assert_eq!(store.email_by_id(&id).unwrap().folder, "sent");
        assert!(!in_view(&store, "inbox", &id));
        assert!(in_view(&store, "sent", &id) && in_view(&store, "trash", &id));
        bulk_from(&store, &id, "delete", "sent");
        assert_eq!(store.email_by_id(&id).unwrap().folder, "trash");
        assert!(!in_view(&store, "sent", &id));
        assert!(in_view(&store, "trash", &id));
    }

    #[test]
    fn self_sent_twin_from_other_sender_or_far_date_does_not_merge() {
        let (_dir, store) = test_store();
        let sent = store
            .send(SendRequest {
                to: Some(vec!["alex.lin@webmaila.app".into()]),
                cc: Some(vec![]),
                bcc: Some(vec![]),
                subject: Some("防誤併測試".into()),
                body_md: Some("內容一樣".into()),
                reply_to_thread_id: None,
                reply_to_email_id: None,
                draft_id: None,
                attachment_ids: None,
            })
            .unwrap();
        // Same subject/body/recipient but a different sender: a
        // lookalike incoming mail must stay its own message.
        let mut lookalike = incoming("INBOX", "inbox", 201);
        lookalike.dedupe_key = "lookalike@example.com".into();
        lookalike.message_id = Some("lookalike@example.com".into());
        lookalike.to = vec![Contact::new("Alex Lin", "alex.lin@webmaila.app")];
        lookalike.subject = "防誤併測試".into();
        lookalike.date = sent.date;
        lookalike.body_md = "內容一樣".into();
        assert_eq!(store.import_incoming(vec![lookalike]).unwrap().added, 1);
        // From self but a day later: a repeat send, not the twin.
        let mut repeat = incoming("Sent", "sent", 202);
        repeat.dedupe_key = "repeat@prod.outlook.com".into();
        repeat.message_id = Some("repeat@prod.outlook.com".into());
        repeat.from = Contact::new("Alex Lin", "alex.lin@webmaila.app");
        repeat.to = vec![Contact::new("Alex Lin", "alex.lin@webmaila.app")];
        repeat.subject = "防誤併測試".into();
        repeat.date = sent.date + chrono::Duration::days(1);
        repeat.body_md = "內容一樣".into();
        assert_eq!(store.import_incoming(vec![repeat]).unwrap().added, 1);
        assert!(store.email_by_id(&sent.id).unwrap().imap_locations.is_empty());
    }

    #[test]
    fn heal_merges_preexisting_rewritten_sent_duplicate_on_open() {
        // Duplicate pair created by the old build (local Sent copy +
        // synced twin with Sent+INBOX locations) merges on open.
        let (dir, store) = test_store();
        let sent = store
            .send(SendRequest {
                to: Some(vec!["alex.lin@webmaila.app".into()]),
                cc: Some(vec![]),
                bcc: Some(vec![]),
                subject: Some("舊重複自寄".into()),
                body_md: Some("舊內容第一行".into()),
                reply_to_thread_id: None,
                reply_to_email_id: None,
                draft_id: None,
                attachment_ids: None,
            })
            .unwrap();
        // Import the twin while the account email differs so the
        // import-time merge cannot fire (simulating the old build).
        let update: SettingsUpdate = serde_json::from_str(
            r#"{"email":"other@example.com","username":"other@example.com","imapHost":"imap.example.com"}"#,
        )
        .unwrap();
        store.update_settings(&update).unwrap();
        let twin = |folder: &str, local: &str, uid: u32, hash: &str| {
            let mut msg = incoming(folder, local, uid);
            msg.dedupe_key = "oldtwin@prod.outlook.com".into();
            msg.message_id = Some("oldtwin@prod.outlook.com".into());
            msg.from = Contact::new("Alex Lin", "alex.lin@webmaila.app");
            msg.to = vec![Contact::new("Alex Lin", "alex.lin@webmaila.app")];
            msg.subject = "舊重複自寄".into();
            msg.date = sent.date + chrono::Duration::seconds(1);
            msg.body_md = "舊內容第一行".into();
            msg.read = true;
            msg.raw_sha256 = hash.repeat(64);
            msg
        };
        assert_eq!(
            store.import_incoming(vec![twin("Sent", "sent", 301, "c")]).unwrap().added,
            1
        );
        assert_eq!(
            store.import_incoming(vec![twin("INBOX", "inbox", 302, "d")]).unwrap().added,
            0
        );
        let update: SettingsUpdate = serde_json::from_str(
            r#"{"email":"alex.lin@webmaila.app","username":"alex.lin@webmaila.app","imapHost":"imap.example.com"}"#,
        )
        .unwrap();
        store.update_settings(&update).unwrap();
        drop(store);

        let store = Store::open(dir.path(), None, true).unwrap();
        let copies: Vec<Email> = store
            .state
            .read()
            .unwrap()
            .emails
            .iter()
            .filter(|e| e.subject == "舊重複自寄")
            .cloned()
            .collect();
        assert_eq!(copies.len(), 1, "duplicate pair merged on open");
        assert_eq!(copies[0].id, sent.id, "local Sent copy survives");
        assert_eq!(copies[0].imap_locations.len(), 2);
        assert_eq!(copies[0].message_id.as_deref(), Some("oldtwin@prod.outlook.com"));
        let inbox = store.list_threads(&ThreadQuery {
            folder: Some("inbox".into()),
            q: Some("舊重複自寄".into()),
            ..Default::default()
        });
        assert!(inbox.iter().any(|t| t.email_ids.contains(&sent.id)));
    }

    #[test]
    fn server_flags_rebuild_labels_and_converge_color_conflicts() {
        let (_dir, store) = test_store();
        // Two synced messages; server carries a Chinese label keyword on
        // both but with different colors (two computers recolored it),
        // plus a Thunderbird keyword and a foreign keyword.
        let mut a = incoming("INBOX", "inbox", 10);
        a.keywords = vec![
            encode_label_keyword("客戶報價", "#FF0000"),
            "$label4".to_string(),
            "$NotPhishing".to_string(),
        ];
        let mut b = incoming("INBOX", "inbox", 11);
        b.dedupe_key = "multi-2@example.com".to_string();
        b.message_id = Some("multi-2@example.com".to_string());
        b.keywords = vec![encode_label_keyword("客戶報價", "#0000FF")];
        store.import_incoming(vec![a, b]).unwrap();
        let id_a = format!("m-{}", short_hash("multi-1@example.com"));
        let id_b = format!("m-{}", short_hash("multi-2@example.com"));

        // Import alone rebuilt the label definition + mounts.
        let boot = store.bootstrap();
        let label = boot.labels.iter().find(|l| l.name == "客戶報價").expect("label rebuilt");
        assert!(store.email_by_id(&id_a).unwrap().labels.contains(&label.id));
        assert!(boot.labels.iter().any(|l| l.name == "待辦"), "thunderbird label imported");

        // Flag reconcile: read/star from server; color conflict 1 vs 1
        // resolves to the smaller hex and asks to normalize the minority.
        let entries = vec![
            ServerFlagEntry {
                email_id: id_a.clone(),
                seen: true,
                flagged: true,
                keywords: vec![
                    encode_label_keyword("客戶報價", "#FF0000"),
                    "$label4".to_string(),
                    "$NotPhishing".to_string(),
                ],
            },
            ServerFlagEntry {
                email_id: id_b.clone(),
                seen: false,
                flagged: false,
                keywords: vec![encode_label_keyword("客戶報價", "#0000FF")],
            },
        ];
        let applied = store.apply_server_flags(&entries, true).unwrap();
        let email_a = store.email_by_id(&id_a).unwrap();
        assert!(email_a.read && email_a.starred);
        let boot = store.bootstrap();
        let label = boot.labels.iter().find(|l| l.name == "客戶報價").unwrap();
        assert_eq!(label.color, "#0000FF", "tie -> smallest hex wins");
        assert_eq!(applied.normalize_ops.len(), 1);
        assert_eq!(applied.normalize_ops[0].email_id, id_a);
        assert_eq!(applied.normalize_ops[0].add, encode_label_keyword("客戶報價", "#0000FF"));

        // Server removes the keyword -> mount disappears locally.
        let entries = vec![ServerFlagEntry {
            email_id: id_b.clone(),
            seen: true,
            flagged: false,
            keywords: vec![],
        }];
        store.apply_server_flags(&entries, true).unwrap();
        assert!(store.email_by_id(&id_b).unwrap().labels.is_empty());
        assert!(store.email_by_id(&id_b).unwrap().read);

        // Unsupported server: labels are union-only, never wiped.
        let entries = vec![ServerFlagEntry {
            email_id: id_a.clone(),
            seen: false,
            flagged: false,
            keywords: vec![],
        }];
        store.apply_server_flags(&entries, false).unwrap();
        assert!(!store.email_by_id(&id_a).unwrap().labels.is_empty());
    }

    #[test]
    fn local_flag_actions_queue_writeback_and_migration_unions() {
        let (_dir, store) = test_store();
        store.import_incoming(vec![incoming("INBOX", "inbox", 10)]).unwrap();
        let id = format!("m-{}", short_hash("multi-1@example.com"));

        // Local actions on synced mail queue server write-backs.
        let label = store
            .create_label(LabelRequest { name: "追蹤".into(), color: "#123456".into() })
            .unwrap();
        store
            .bulk(BulkRequest { ids: vec![id.clone()], action: "addLabel".into(), label: Some(label.id.clone()), ..Default::default() })
            .unwrap();
        store
            .bulk(BulkRequest { ids: vec![id.clone()], action: "markRead".into(), label: None, ..Default::default() })
            .unwrap();
        store
            .bulk(BulkRequest { ids: vec![id.clone()], action: "star".into(), label: None, ..Default::default() })
            .unwrap();
        let ops = store.pending_flag_ops();
        assert_eq!(ops.len(), 1);
        assert!(ops[0].add.contains(&encode_label_keyword("追蹤", "#123456")));
        assert!(ops[0].add.contains(&"\\Seen".to_string()));
        assert!(ops[0].add.contains(&"\\Flagged".to_string()));

        // Rename queues old->new keyword rewrite; unstar cancels star.
        store
            .update_label(&label.id, LabelRequest { name: "追蹤中".into(), color: "#654321".into() })
            .unwrap();
        store
            .bulk(BulkRequest { ids: vec![id.clone()], action: "unstar".into(), label: None, ..Default::default() })
            .unwrap();
        let ops = store.pending_flag_ops();
        assert!(ops[0].add.contains(&encode_label_keyword("追蹤中", "#654321")));
        assert!(ops[0].remove.contains(&encode_label_keyword("追蹤", "#123456")));
        assert!(!ops[0].add.contains(&"\\Flagged".to_string()));
        assert!(ops[0].remove.contains(&"\\Flagged".to_string()));

        // Completing ops clears them; unsupported server drops keywords.
        store
            .complete_flag_ops(&[(id.clone(), ops[0].add.clone(), ops[0].remove.clone())])
            .unwrap();
        assert_eq!(store.pending_flag_op_count(), 0);
        store
            .bulk(BulkRequest { ids: vec![id.clone()], action: "removeLabel".into(), label: Some(label.id.clone()), ..Default::default() })
            .unwrap();
        assert_eq!(store.pending_flag_op_count(), 1);
        store.set_label_sync_supported(Some(false)).unwrap();
        assert_eq!(store.pending_flag_op_count(), 0, "keyword ops dropped when unsupported");

        // Migration: local read/label missing on server queues add-only.
        store.set_label_sync_supported(Some(true)).unwrap();
        store
            .bulk(BulkRequest { ids: vec![id.clone()], action: "addLabel".into(), label: Some(label.id.clone()), ..Default::default() })
            .unwrap();
        let _ = store.complete_flag_ops(&[(
            id.clone(),
            store.pending_flag_ops()[0].add.clone(),
            vec![],
        )]);
        let entries = vec![ServerFlagEntry {
            email_id: id.clone(),
            seen: false,
            flagged: false,
            keywords: vec![],
        }];
        let queued = store.queue_flag_migration(&entries, true).unwrap();
        assert_eq!(queued, 1);
        let ops = store.pending_flag_ops();
        assert!(ops[0].add.contains(&"\\Seen".to_string()));
        assert!(ops[0].add.contains(&encode_label_keyword("追蹤中", "#654321")));
        assert!(ops[0].remove.is_empty(), "migration never removes server state");
    }
    #[test]
    fn folder_rename_and_delete_rewrite_local_references() {
        let (_dir, store) = test_store();
        store
            .save_server_folders(vec![
                ServerFolderDef {
                    name: encode_modified_utf7("專案/曜星"),
                    display_name: "專案/曜星".into(),
                    delimiter: Some("/".into()),
                    special_use: None,
                    special_use_from_attributes: false,
                    local_id: "imap:專案/曜星".into(),
                    selectable: true,
                },
                ServerFolderDef {
                    name: "INBOX".into(),
                    display_name: "INBOX".into(),
                    delimiter: Some("/".into()),
                    special_use: None,
                    special_use_from_attributes: false,
                    local_id: "inbox".into(),
                    selectable: true,
                },
            ])
            .unwrap();
        // One message only in the custom folder, one also in INBOX.
        store
            .import_incoming(vec![incoming(&encode_modified_utf7("專案/曜星"), "imap:專案/曜星", 3)])
            .unwrap();
        let mut both = incoming("INBOX", "inbox", 10);
        both.dedupe_key = "multi-2@example.com".into();
        both.message_id = Some("multi-2@example.com".into());
        store.import_incoming(vec![both]).unwrap();
        let mut both_custom = incoming(&encode_modified_utf7("專案/曜星"), "imap:專案/曜星", 4);
        both_custom.dedupe_key = "multi-2@example.com".into();
        both_custom.message_id = Some("multi-2@example.com".into());
        store.import_incoming(vec![both_custom]).unwrap();
        let only_id = format!("m-{}", short_hash("multi-1@example.com"));
        let both_id = format!("m-{}", short_hash("multi-2@example.com"));

        // Rename 專案/曜星 -> 客戶/曜星: view id + locations follow.
        store.rename_folder_paths("專案/曜星", "客戶/曜星", "/").unwrap();
        let only = store.email_by_id(&only_id).unwrap();
        assert_eq!(only.folder, "imap:客戶/曜星");
        assert_eq!(
            decode_modified_utf7(&only.imap_locations[0].folder),
            "客戶/曜星"
        );
        assert!(store
            .server_folders()
            .iter()
            .any(|d| d.local_id == "imap:客戶/曜星"));

        // Delete the folder: only-copy removed, INBOX copy survives.
        let removed = store.delete_folder_local("客戶/曜星", "/").unwrap();
        assert_eq!(removed, 1);
        assert!(store.email_by_id(&only_id).is_err());
        let both = store.email_by_id(&both_id).unwrap();
        assert_eq!(both.imap_locations.len(), 1);
        assert_eq!(both.folder, "inbox");
        assert!(!store
            .server_folders()
            .iter()
            .any(|d| d.display_name.starts_with("客戶")));
    }

    #[test]
    fn write_atomic_replaces_and_leaves_no_temp() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sub/index.json");
        write_atomic(&path, b"{\"v\":1}").unwrap();
        write_atomic(&path, b"{\"v\":2}").unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "{\"v\":2}");
        let names: Vec<String> = fs::read_dir(path.parent().unwrap())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, vec!["index.json".to_string()]);
    }

    #[test]
    fn corrupt_settings_is_preserved_not_overwritten() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("settings.json"), b"{not json").unwrap();
        let err = match Store::open(dir.path(), None, true) {
            Ok(_) => panic!("corrupt settings must fail to open"),
            Err(err) => err.to_string(),
        };
        assert!(err.contains(".corrupt"), "{err}");
        assert!(!dir.path().join("settings.json").exists());
        assert_eq!(
            fs::read(dir.path().join("settings.json.corrupt")).unwrap(),
            b"{not json"
        );
    }

    #[test]
    fn corrupt_index_falls_back_to_bak_and_both_corrupt_is_loud() {
        let (dir, store) = test_store();
        let total = store.state.read().unwrap().emails.len();
        drop(store);
        // A persist after seeding creates index.json.bak (previous good).
        let store = Store::open(dir.path(), None, true).unwrap();
        store
            .bulk(BulkRequest { ids: vec![], action: "markRead".into(), label: None, ..Default::default() })
            .unwrap();
        // Force a persist so .bak exists regardless of the no-op bulk above.
        {
            let state = store.state.read().unwrap();
            store.persist(&state).unwrap();
        }
        drop(store);
        assert!(dir.path().join("index.json.bak").exists());
        fs::write(dir.path().join("index.json"), b"torn{").unwrap();
        let store = Store::open(dir.path(), None, true).unwrap();
        assert_eq!(store.state.read().unwrap().emails.len(), total);
        drop(store);
        fs::write(dir.path().join("index.json.bak"), b"torn{").unwrap();
        match Store::open(dir.path(), None, true) {
            Ok(_) => panic!("both index files corrupt must fail loudly"),
            Err(err) => assert!(err.to_string().contains("index.json"), "{err}"),
        }
    }

    #[test]
    fn bulk_validates_action_and_label_before_mutating() {
        let (_dir, store) = test_store();
        let id = store.state.read().unwrap().emails[0].id.clone();
        let before_read = store.email_by_id(&id).unwrap().read;
        // Unknown action errors even when no id matches.
        assert!(store
            .bulk(BulkRequest { ids: vec!["nope".into()], action: "explode".into(), label: None, ..Default::default() })
            .is_err());
        // Unknown label errors instead of silently updating nothing.
        assert!(store
            .bulk(BulkRequest {
                ids: vec![id.clone()],
                action: "addLabel".into(),
                label: Some("lbl-missing".into()),
                ..Default::default()
            })
            .is_err());
        assert!(store
            .bulk(BulkRequest { ids: vec![id.clone()], action: "addLabel".into(), label: None, ..Default::default() })
            .is_err());
        assert_eq!(store.email_by_id(&id).unwrap().read, before_read);
    }

    #[test]
    fn bulk_reports_not_found_and_counts_deleted_in_updated() {
        let (_dir, store) = test_store();
        // Put one message in trash, then permanently delete it.
        let id = store
            .state
            .read()
            .unwrap()
            .emails
            .iter()
            .find(|e| e.folder == "inbox")
            .unwrap()
            .id
            .clone();
        store
            .bulk(BulkRequest { ids: vec![id.clone()], action: "trash".into(), label: None, ..Default::default() })
            .unwrap();
        let result = store
            .bulk(BulkRequest {
                ids: vec![id.clone(), "m-missing".into()],
                action: "delete".into(),
                label: None,
                ..Default::default()
            })
            .unwrap();
        assert_eq!(result.deleted, vec![id.clone()]);
        assert_eq!(result.updated, 1, "deleted counts toward updated");
        assert_eq!(result.errors, vec!["not_found: m-missing".to_string()]);
        assert!(store.email_by_id(&id).is_err());
    }

    #[test]
    fn label_rejects_control_chars_and_oversized_keyword() {
        let (_dir, store) = test_store();
        assert!(store
            .create_label(LabelRequest { name: "壞\n標籤".into(), color: "#112233".into() })
            .is_err());
        // 40 emoji = 160 UTF-8 bytes -> keyword > 255 bytes.
        assert!(store
            .create_label(LabelRequest { name: "🚀".repeat(40), color: "#112233".into() })
            .is_err());
        // 40 CJK chars stay within the ceiling.
        assert!(store
            .create_label(LabelRequest { name: "專案".repeat(20), color: "#112233".into() })
            .is_ok());
    }

    #[test]
    fn strict_recipients_reject_any_invalid_and_name_it() {
        let emails: Vec<Email> = Vec::new();
        let ok = parse_recipients_strict(
            &["Ming <ming@example.com>".into(), "hua@example.com".into(), "".into()],
            &emails,
            "收件人",
        )
        .unwrap();
        assert_eq!(ok.len(), 2);
        for bad in [
            "not-an-address",
            "a@@example.com",
            "@example.com",
            "ming@",
            "ming wang@example.com",
            "Ming <ming@example.com>\r\nBcc: evil@example.com",
        ] {
            let err = parse_recipients_strict(
                &["ming@example.com".into(), bad.into()],
                &emails,
                "收件人",
            )
            .unwrap_err()
            .to_string();
            assert!(err.contains("收件人地址無效"), "{bad} -> {err}");
        }
        // Display-name controls are stripped, not carried into headers.
        let cleaned = parse_recipients_strict(
            &["Ming\r\nX-Injected: 1 <ming@example.com>".into()],
            &emails,
            "收件人",
        )
        .unwrap();
        assert!(!cleaned[0].name.contains('\r') && !cleaned[0].name.contains('\n'));
        assert_eq!(strip_header_controls("主旨\r\nBcc: x"), "主旨 Bcc: x");
    }

    #[test]
    fn outgoing_missing_attachment_fails_instead_of_silent_drop() {
        let (_dir, store) = test_store();
        let mut email = store.state.read().unwrap().emails[0].clone();
        email.attachments = vec![Attachment {
            id: "att-missing".into(),
            name: "gone.pdf".into(),
            mime: "application/pdf".into(),
            size: 3,
            kind: "pdf".into(),
            office: false,
            content_id: None,
        }];
        let err = store.outgoing_attachments(&email).unwrap_err().to_string();
        assert!(err.contains("gone.pdf"), "{err}");
    }

    #[test]
    fn upload_name_reserved_and_ext_truncation() {
        assert_eq!(upload_file_name(Some("CON.txt"), "txt"), "_CON.txt");
        assert_eq!(upload_file_name(Some("aux"), ""), "_aux");
        assert_eq!(upload_file_name(Some("COM1.pdf"), "pdf"), "_COM1.pdf");
        assert_eq!(upload_file_name(Some("normal.txt"), "txt"), "normal.txt");
        assert_eq!(attachment_file_ext("x.abcdefghijklmnopqrstuv"), "abcdefghijklmnop");
        assert_eq!(attachment_file_ext("../../etc/passwd"), "etcpasswd"); // inert: alnum-only, capped
        assert!(is_safe_path_id("m-abc_123"));
        assert!(!is_safe_path_id("../../settings"));
        assert!(!is_safe_path_id("a/b"));
        assert!(!is_safe_path_id(".."));
        assert!(!is_safe_path_id(""));
    }

    #[test]
    fn remove_emails_clears_pending_flag_ops() {
        let (_dir, store) = test_store();
        store
            .import_incoming(vec![incoming("INBOX", "inbox", 42)])
            .unwrap();
        let id = format!("m-{}", short_hash("multi-1@example.com"));
        store
            .bulk(BulkRequest { ids: vec![id.clone()], action: "markRead".into(), label: None, ..Default::default() })
            .unwrap();
        assert_eq!(store.pending_flag_op_count(), 1);
        let removed = store.remove_emails(&[id]).unwrap();
        assert_eq!(removed.len(), 1);
        assert_eq!(store.pending_flag_op_count(), 0);
    }

    #[test]
    fn rename_counts_flags_migrated_rewrite_and_delete_fixes_legacy_fields() {
        let (dir, store) = test_store();
        // Seed flags_migrated_folders directly, then rename with no defs/mail
        // referencing the folder: the rewrite alone must persist.
        {
            let mut state = store.state.write().unwrap();
            state.flags_migrated_folders = vec![encode_modified_utf7("專案/曜星")];
            store.persist_locked(&state).unwrap();
        }
        let changed = store.rename_folder_paths("專案/曜星", "客戶/曜星", "/").unwrap();
        assert_eq!(changed, 1);
        drop(store);
        let store = Store::open(dir.path(), None, true).unwrap();
        assert_eq!(
            store.state.read().unwrap().flags_migrated_folders,
            vec![encode_modified_utf7("客戶/曜星")]
        );

        // Legacy imap_folder pointing into a deleted subtree follows the
        // surviving location.
        store
            .import_incoming(vec![incoming("INBOX", "inbox", 10)])
            .unwrap();
        let mut custom = incoming(&encode_modified_utf7("專案/曜星"), "imap:專案/曜星", 4);
        custom.dedupe_key = "multi-1@example.com".into();
        store.import_incoming(vec![custom]).unwrap();
        let id = format!("m-{}", short_hash("multi-1@example.com"));
        {
            let mut state = store.state.write().unwrap();
            let email = state.emails.iter_mut().find(|e| e.id == id).unwrap();
            email.imap_folder = Some(encode_modified_utf7("專案/曜星"));
            email.imap_uid = Some(4);
            store.persist_locked(&state).unwrap();
        }
        store.delete_folder_local("專案/曜星", "/").unwrap();
        let email = store.email_by_id(&id).unwrap();
        assert_eq!(email.imap_locations.len(), 1);
        assert_eq!(email.imap_folder.as_deref(), Some("INBOX"));
        assert_eq!(email.imap_uid, Some(10));
    }


    #[test]
    fn probe_list_cache_key_collision() {
        let (_dir, store) = test_store();
        let a = store.list_threads_page(&ThreadQuery {
            folder: Some("inbox".into()), sort: Some("newest|x".into()),
            limit: Some(500), ..Default::default()
        }).unwrap();
        assert!(!a.threads.is_empty());
        let b = store.list_threads_page(&ThreadQuery {
            folder: Some("inbox".into()), sort: Some("newest".into()),
            category: Some("x".into()),
            limit: Some(500), ..Default::default()
        }).unwrap();
        assert!(b.threads.is_empty(), "cache collision returned {} threads", b.threads.len());
    }

    #[test]
    fn probe_bulk_query_unknown_operator_and_view_rejected() {
        let (_dir, store) = test_store();
        for query in [
            ThreadQuery { folder: Some("inbox".into()), q: Some("is:unred".into()), ..Default::default() },
            ThreadQuery { folder: Some("inbox".into()), view: Some("unred".into()), ..Default::default() },
        ] {
            assert!(store.bulk_query(BulkQueryRequest { query, action: "markRead".into() }).is_err());
        }
    }

    #[test]
    fn probe_explicit_attachment_id_with_spaces_not_silently_dropped() {
        let (_dir, store) = test_store();
        let result = store.save_draft(DraftRequest {
            id: None, to: vec![], cc: vec![], bcc: vec![],
            subject: "x".into(), body_md: "y".into(), reply_to_thread_id: None,
            attachment_ids: Some(vec![" up-missing ".into()]),
        });
        assert!(result.is_err());
    }

    #[test]
    fn probe_emails_by_ids_dedupes() {
        let (_dir, store) = test_store();
        let id = store.state.read().unwrap().emails[0].id.clone();
        assert_eq!(store.emails_by_ids(&[id.clone(), id]).len(), 1);
    }

    #[test]
    fn probe_import_does_not_resurrect_trashed_mail() {
        let (_dir, store) = test_store();
        store.import_incoming(vec![incoming("INBOX", "inbox", 10)]).unwrap();
        let id = format!("m-{}", short_hash("multi-1@example.com"));
        store.bulk(BulkRequest { ids: vec![id.clone()], action: "trash".into(), label: None, ..Default::default() }).unwrap();
        assert_eq!(store.email_by_id(&id).unwrap().folder, "trash");
        // Same message seen again in another synced folder (full refetch).
        store.import_incoming(vec![incoming("Archive", "archive", 5)]).unwrap();
        assert_eq!(store.email_by_id(&id).unwrap().folder, "trash");
    }

    #[test]
    fn probe_apply_flags_utf7_literal_label_not_merged() {
        let (_dir, store) = test_store();
        store.import_incoming(vec![incoming("INBOX", "inbox", 10)]).unwrap();
        let id = format!("m-{}", short_hash("multi-1@example.com"));
        // Existing preset label 工作; server keyword encodes the literal
        // name "&XAhoSA-" which modified-UTF7-decodes to 專案, not 工作.
        // Use a label def named 專案 first.
        let def = store.create_label(LabelRequest { name: "專案".into(), color: "#FF0000".into() }).unwrap();
        let kw = encode_label_keyword("&XAhoSA-", "#00FF00");
        store.apply_server_flags(&[ServerFlagEntry {
            email_id: id.clone(), seen: false, flagged: false, keywords: vec![kw],
        }], true).unwrap();
        let email = store.email_by_id(&id).unwrap();
        assert!(!email.labels.contains(&def.id), "literal utf7-looking label merged into 專案");
    }

    #[test]
    fn probe_known_uid_map_omits_ambiguous_uid() {
        let (_dir, store) = test_store();
        store.import_incoming(vec![incoming("INBOX", "inbox", 10)]).unwrap();
        let mut other = incoming("INBOX", "inbox", 10);
        other.dedupe_key = "other@example.com".into();
        other.message_id = Some("other@example.com".into());
        store.import_incoming(vec![other]).unwrap();
        assert!(!store.known_uid_map("INBOX", Some(7)).contains_key(&10));
    }

    #[test]
    fn probe_apply_flags_unknown_email_creates_no_label_def() {
        let (_dir, store) = test_store();
        let before = label_defs(&store.state.read().unwrap()).len();
        store.apply_server_flags(&[ServerFlagEntry {
            email_id: "m-missing".into(), seen: true, flagged: false,
            keywords: vec![encode_label_keyword("幽靈標籤", "#FF0000")],
        }], true).unwrap();
        assert_eq!(label_defs(&store.state.read().unwrap()).len(), before);
    }

    #[test]
    fn probe_bulk_noop_not_counted_as_updated() {
        let (_dir, store) = test_store();
        let id = store.state.read().unwrap().emails.iter()
            .find(|e| e.read).unwrap().id.clone();
        let result = store.bulk(BulkRequest {
            ids: vec![id], action: "markRead".into(), label: None,
            ..Default::default()
        }).unwrap();
        assert_eq!(result.updated, 0);
    }

    #[test]
    fn probe_complete_flag_ops_case_insensitive() {
        let (_dir, store) = test_store();
        store.import_incoming(vec![incoming("INBOX", "inbox", 10)]).unwrap();
        let id = format!("m-{}", short_hash("multi-1@example.com"));
        {
            let mut state = store.state.write().unwrap();
            state.pending_flag_ops.push(PendingFlagOp {
                email_id: id.clone(),
                add: vec!["$wma1-abc-ff0000".into()],
                remove: vec![],
            });
        }
        store.complete_flag_ops(&[(id, vec!["$WMA1-ABC-FF0000".into()], vec![])]).unwrap();
        assert_eq!(store.pending_flag_op_count(), 0);
    }

    #[test]
    fn probe_upsert_location_validity_change_clears_stale_uid() {
        let (_dir, store) = test_store();
        store.import_incoming(vec![incoming("INBOX", "inbox", 10)]).unwrap();
        let id = format!("m-{}", short_hash("multi-1@example.com"));
        let mut email = store.email_by_id(&id).unwrap();
        upsert_location(&mut email, "INBOX", None, Some(99));
        assert_eq!(email.imap_locations[0].uid, None);
        assert_eq!(email.imap_locations[0].uid_validity, Some(99));
    }

    #[test]
    fn probe_send_explicit_empty_bcc_not_resurrected_from_draft() {
        let (_dir, store) = test_store();
        let draft = store.save_draft(DraftRequest {
            id: None,
            to: vec!["a@example.com".into()],
            cc: vec!["cc@example.com".into()],
            bcc: vec!["bcc@example.com".into()],
            subject: "主旨".into(), body_md: "內容".into(),
            reply_to_thread_id: None, attachment_ids: Some(vec![]),
        }).unwrap();
        let prepared = store.prepare_send(SendRequest {
            to: Some(vec!["a@example.com".into()]),
            cc: Some(vec![]), bcc: Some(vec![]),
            subject: Some("主旨".into()), body_md: Some("內容".into()),
            reply_to_thread_id: None, reply_to_email_id: None,
            draft_id: Some(draft.id), attachment_ids: Some(vec![]),
        }).unwrap();
        assert!(prepared.email.cc.is_empty(), "cc resurrected: {:?}", prepared.email.cc);
        assert!(prepared.email.bcc.is_empty(), "bcc resurrected: {:?}", prepared.email.bcc);
    }


    #[test]
    fn missing_index_with_existing_vault_refuses_to_seed() {
        let (dir, store) = test_store();
        drop(store);
        let _ = fs::remove_file(dir.path().join("index.json"));
        let _ = fs::remove_file(dir.path().join("index.json.bak"));
        assert!(Store::open(dir.path(), None, true).is_err());
    }

    #[test]
    fn future_index_version_is_loud() {
        let (dir, store) = test_store();
        drop(store);
        let path = dir.path().join("index.json");
        let mut value: serde_json::Value =
            serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        value["version"] = serde_json::json!(999);
        fs::write(&path, serde_json::to_vec(&value).unwrap()).unwrap();
        let _ = fs::remove_file(dir.path().join("index.json.bak"));
        assert!(Store::open(dir.path(), None, true).is_err());
    }

    #[test]
    fn concurrent_settings_writers_do_not_lose_updates() {
        let (_dir, store) = test_store();
        let store = std::sync::Arc::new(store);
        let a = {
            let store = store.clone();
            std::thread::spawn(move || {
                for i in 0..20 {
                    let update: SettingsUpdate = serde_json::from_str(
                        &format!(r#"{{"name":"Name{i}"}}"#),
                    )
                    .unwrap();
                    store.update_settings(&update).unwrap();
                }
            })
        };
        let b = {
            let store = store.clone();
            std::thread::spawn(move || {
                for i in 0..20 {
                    store.add_sync_folder(&format!("Folder{i}")).unwrap();
                }
            })
        };
        a.join().unwrap();
        b.join().unwrap();
        let settings = store.settings();
        assert!(settings.name.starts_with("Name"), "{}", settings.name);
        for i in 0..20 {
            assert!(
                settings.sync_folders().iter().any(|f| f == &format!("Folder{i}")),
                "Folder{i} lost: {:?}",
                settings.sync_folders()
            );
        }
    }

    #[test]
    fn second_instance_on_same_data_dir_is_refused() {
        let (dir, store) = test_store();
        match Store::open(dir.path(), None, true) {
            Ok(_) => panic!("second instance must be refused"),
            Err(err) => assert!(err.to_string().contains("另一個"), "{err}"),
        }
        drop(store);
        // After drop the lock is released and reopening works.
        let reopened = Store::open(dir.path(), None, true).unwrap();
        assert!(!reopened.bootstrap().folders.is_empty());
    }

    #[test]
    fn settings_or_sync_state_without_index_refuses_to_seed() {
        for file in ["settings.json", "sync-state.json"] {
            let dir = tempfile::tempdir().unwrap();
            fs::write(dir.path().join(file), b"{}").unwrap();
            assert!(Store::open(dir.path(), None, true).is_err(), "{file}");
            assert!(!dir.path().join("index.json").exists(), "{file} seeded demo");
        }
    }

    #[test]
    fn search_normalization_fullwidth_case_phrase_and_md_markup() {
        // Full-width query + full-width colon operator.
        let parsed = ParsedSearch::parse("ｆｒｏｍ：ＭＡＹＡ Ｈｅｌｌｏ");
        assert_eq!(parsed.from, vec!["maya".to_string()]);
        assert_eq!(parsed.terms, vec!["hello".to_string()]);
        assert!(!parsed.unknown_operator);
        // Non-ASCII case folding.
        assert!(contains_ci("Café Über", &normalize_search_text("CAFÉ ÜBER")));
        assert!(contains_ci("Ｈｅｌｌｏ　Ｗｏｒｌｄ", "hello world"));
        // Quoted phrases stay one term (ASCII + full-width quotes).
        let parsed = ParsedSearch::parse("\"quarterly report\" 「年度 預算」");
        assert_eq!(parsed.terms, vec!["quarterly report".to_string(), "年度 預算".to_string()]);
        // Markdown markup does not block body hits.
        assert!(body_contains("這是 **重要** 通知 [點我](https://x.example) `code`", "重要"));
        assert!(body_contains("這是 **重要** 通知 [點我](https://x.example)", "點我"));
        assert!(!body_contains("[點我](https://x.example)", "x.example"));
    }

    #[test]
    fn search_match_counts_split_by_field() {
        // Longest-term-wins, non-overlapping, like the frontend.
        assert_eq!(count_term_hits("quarterly report quarterly", &["quarterly".into(), "quarterly report".into()]), 2);
        assert_eq!(count_term_hits("aaaa", &["aa".into()]), 2);
        assert_eq!(count_term_hits("預算預算表", &["預算".into()]), 2);

        let (_dir, store) = test_store();
        // Free term: counts present, total is the field sum, and a
        // body-only hit still counts body occurrences.
        let hits = store.list_threads(&ThreadQuery {
            folder: Some("all".into()),
            q: Some("設計系統".into()),
            ..Default::default()
        });
        assert!(!hits.is_empty());
        for hit in &hits {
            let counts = hit.search_match_counts.expect("free-term search carries counts");
            assert_eq!(counts.total, counts.subject + counts.sender + counts.body);
            assert!(counts.total > 0, "row {} matched but counted zero", hit.id);
        }
        // Operator-only highlight terms count their own field only.
        let hits = store.list_threads(&ThreadQuery {
            folder: Some("all".into()),
            q: Some("from:maya".into()),
            ..Default::default()
        });
        assert!(!hits.is_empty());
        for hit in &hits {
            let counts = hit.search_match_counts.expect("from: carries counts");
            assert!(counts.sender > 0);
            assert_eq!(counts.subject, 0);
            assert_eq!(counts.body, 0);
        }
        // Filter-only and empty queries carry no counts.
        for q in [Some("is:unread".to_string()), Some("tag:travel".to_string()), None] {
            let hits = store.list_threads(&ThreadQuery {
                folder: Some("all".into()),
                q,
                ..Default::default()
            });
            assert!(hits.iter().all(|h| h.search_match_counts.is_none()));
        }
        // Paged listing (cached groups) carries the same counts.
        let page = store
            .list_threads_page(&ThreadQuery {
                folder: Some("all".into()),
                q: Some("設計系統".into()),
                limit: Some(5),
                ..Default::default()
            })
            .unwrap();
        assert!(page.threads.iter().all(|h| h.search_match_counts.is_some()));
        let page2 = store
            .list_threads_page(&ThreadQuery {
                folder: Some("all".into()),
                q: Some("設計系統".into()),
                limit: Some(5),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(
            page.threads.iter().map(|h| h.search_match_counts.unwrap().total).collect::<Vec<_>>(),
            page2.threads.iter().map(|h| h.search_match_counts.unwrap().total).collect::<Vec<_>>()
        );
    }

    #[test]
    fn search_operators_empty_unknown_repeated_and_exact_tag() {
        let (_dir, store) = test_store();
        // Unknown fields in the query object are rejected at deserialize.
        assert!(serde_json::from_str::<ThreadQuery>(r#"{"folder":"inbox","bogus":1}"#).is_err());
        for q in ["from:", "tag:", "subject:", "is:", "is:bogus", "foo:bar", "in:inbox"] {
            assert!(
                store
                    .bulk_query(BulkQueryRequest {
                        query: ThreadQuery {
                            folder: Some("inbox".into()),
                            q: Some(q.into()),
                            ..Default::default()
                        },
                        action: "markRead".into(),
                    })
                    .is_err(),
                "bulk-query must refuse {q}"
            );
            // Listing must not widen either.
            let hits = store.list_threads(&ThreadQuery {
                folder: Some("all".into()),
                q: Some(q.into()),
                ..Default::default()
            });
            assert!(hits.is_empty(), "list widened for {q}");
        }
        // Repeated operators are ANDed.
        let hits = store.list_threads(&ThreadQuery {
            folder: Some("all".into()),
            q: Some("from:maya from:northstar".into()),
            ..Default::default()
        });
        assert!(hits.iter().any(|t| t.id == "t-q4-review"));
        let hits = store.list_threads(&ThreadQuery {
            folder: Some("all".into()),
            q: Some("from:maya from:lucas".into()),
            ..Default::default()
        });
        assert!(hits.is_empty());
        // tag: is exact, not substring.
        let label = store
            .create_label(LabelRequest { name: "專案甲".into(), color: "#1E5B48".into() })
            .unwrap();
        let inbox = store.list_threads(&ThreadQuery {
            folder: Some("inbox".into()),
            ..Default::default()
        });
        store
            .bulk(BulkRequest {
                ids: inbox[0].email_ids.clone(),
                action: "addLabel".into(),
                label: Some(label.id.clone()),
                ..Default::default()
            })
            .unwrap();
        for (q, expect_hit) in [("tag:專案", false), ("tag:專案甲", true), ("TAG:專案甲", true)] {
            let hits = store.list_threads(&ThreadQuery {
                folder: Some("all".into()),
                q: Some(q.into()),
                ..Default::default()
            });
            assert_eq!(hits.iter().any(|t| t.id == inbox[0].id), expect_hit, "{q}");
        }
    }

    #[test]
    fn draft_claim_prevents_double_send_and_discard_restores() {
        let (_dir, store) = test_store();
        let draft = store
            .save_draft(DraftRequest {
                id: None,
                to: vec!["a@example.com".into()],
                cc: vec![],
                bcc: vec![],
                subject: "主旨".into(),
                body_md: "內容".into(),
                reply_to_thread_id: None,
                attachment_ids: Some(vec![]),
            })
            .unwrap();
        let req = |draft_id: &str| SendRequest {
            to: Some(vec!["a@example.com".into()]),
            cc: Some(vec![]),
            bcc: Some(vec![]),
            subject: Some("主旨".into()),
            body_md: Some("內容".into()),
            reply_to_thread_id: None,
            reply_to_email_id: None,
            draft_id: Some(draft_id.to_string()),
            attachment_ids: Some(vec![]),
        };
        let prepared = store.prepare_send(req(&draft.id)).unwrap();
        // Concurrent second prepare conflicts.
        assert!(matches!(
            store.prepare_send(req(&draft.id)),
            Err(StoreError::Conflict(_))
        ));
        // SMTP failure path: discard releases the claim, draft intact.
        store.discard_prepared_send(&prepared);
        assert_eq!(store.email_by_id(&draft.id).unwrap().folder, "drafts");
        let prepared = store.prepare_send(req(&draft.id)).unwrap();
        let sent = store.finalize_send(prepared).unwrap();
        assert!(store.email_by_id(&draft.id).is_err());
        // Re-sending the consumed draft conflicts at prepare and finalize.
        assert!(matches!(
            store.prepare_send(req(&draft.id)),
            Err(StoreError::Conflict(_))
        ));
        let replay = PreparedSend {
            email: sent.clone(),
            draft_id: Some(draft.id.clone()),
            in_reply_to: None,
        };
        assert!(matches!(
            store.finalize_send(replay),
            Err(StoreError::Conflict(_))
        ));
    }

    #[test]
    fn persist_failure_rolls_back_memory() {
        let (dir, store) = test_store();
        let draft = store
            .save_draft(DraftRequest {
                id: None,
                to: vec!["a@example.com".into()],
                cc: vec![],
                bcc: vec![],
                subject: "草稿".into(),
                body_md: "內容".into(),
                reply_to_thread_id: None,
                attachment_ids: Some(vec![]),
            })
            .unwrap();
        let unread_id = store
            .state
            .read()
            .unwrap()
            .emails
            .iter()
            .find(|e| !e.read)
            .unwrap()
            .id
            .clone();
        // Break persist: index.json becomes a directory, rename fails.
        fs::remove_file(dir.path().join("index.json")).unwrap();
        fs::create_dir(dir.path().join("index.json")).unwrap();

        assert!(store
            .create_label(LabelRequest { name: "不該出現".into(), color: "#1E5B48".into() })
            .is_err());
        assert!(!store.bootstrap().labels.iter().any(|l| l.name == "不該出現"));

        assert!(store
            .bulk(BulkRequest {
                ids: vec![unread_id.clone()],
                action: "markRead".into(),
                label: None,
                ..Default::default()
            })
            .is_err());
        assert!(!store.email_by_id(&unread_id).unwrap().read);

        // Draft delete rolls back too.
        assert!(store
            .bulk(BulkRequest {
                ids: vec![draft.id.clone()],
                action: "delete".into(),
                label: None,
                ..Default::default()
            })
            .is_err());
        assert_eq!(store.email_by_id(&draft.id).unwrap().folder, "drafts");

        let failed_draft = store.save_draft(DraftRequest {
            id: None,
            to: vec!["b@example.com".into()],
            cc: vec![],
            bcc: vec![],
            subject: "不該出現的草稿".into(),
            body_md: "內容".into(),
            reply_to_thread_id: None,
            attachment_ids: Some(vec![]),
        });
        assert!(failed_draft.is_err());
        assert!(!store
            .list_threads(&ThreadQuery {
                folder: Some("drafts".into()),
                q: Some("subject:不該出現的草稿".into()),
                ..Default::default()
            })
            .iter()
            .any(|t| t.subject.contains("不該出現")));

        // finalize_send rolls back: no sent copy, draft survives.
        let prepared = store
            .prepare_send(SendRequest {
                to: Some(vec!["a@example.com".into()]),
                cc: Some(vec![]),
                bcc: Some(vec![]),
                subject: Some("草稿".into()),
                body_md: Some("內容".into()),
                reply_to_thread_id: None,
                reply_to_email_id: None,
                draft_id: Some(draft.id.clone()),
                attachment_ids: Some(vec![]),
            })
            .unwrap();
        let sent_id = prepared.email.id.clone();
        assert!(store.finalize_send(prepared).is_err());
        assert!(store.email_by_id(&sent_id).is_err());
        assert_eq!(store.email_by_id(&draft.id).unwrap().folder, "drafts");

        // Restore writability: an unrelated successful persist must not
        // resurrect any of the failed mutations.
        fs::remove_dir(dir.path().join("index.json")).unwrap();
        store
            .create_label(LabelRequest { name: "正常標籤".into(), color: "#1E5B48".into() })
            .unwrap();
        let labels = store.bootstrap().labels;
        assert!(labels.iter().any(|l| l.name == "正常標籤"));
        assert!(!labels.iter().any(|l| l.name == "不該出現"));
        assert!(!store.email_by_id(&unread_id).unwrap().read);
        assert!(store.email_by_id(&sent_id).is_err());
    }

    #[test]
    fn account_key_stamped_on_import_and_backfilled_on_open() {
        let (dir, store) = test_store();
        store.import_incoming(vec![incoming("INBOX", "inbox", 10)]).unwrap();
        let id = format!("m-{}", short_hash("multi-1@example.com"));
        assert!(store.email_by_id(&id).unwrap().account_key.is_none());
        let update: SettingsUpdate = serde_json::from_str(
            r#"{"email":"ming@example.com","username":"ming@example.com","imapHost":"imap.example.com"}"#,
        )
        .unwrap();
        store.update_settings(&update).unwrap();
        let expected = store.settings().account_key();
        drop(store);
        let store = Store::open(dir.path(), None, true).unwrap();
        assert_eq!(
            store.email_by_id(&id).unwrap().account_key.as_deref(),
            Some(expected.as_str())
        );
        // Front matter carries it too.
        assert!(store.email_markdown(&id).unwrap().contains("account_key:"));
        // New imports are stamped immediately.
        let mut msg = incoming("INBOX", "inbox", 11);
        msg.dedupe_key = "other@example.com".into();
        msg.message_id = Some("other@example.com".into());
        store.import_incoming(vec![msg]).unwrap();
        let other = format!("m-{}", short_hash("other@example.com"));
        assert_eq!(
            store.email_by_id(&other).unwrap().account_key.as_deref(),
            Some(expected.as_str())
        );
    }

    #[test]
    fn bulk_query_excludes_previous_account_mail() {
        let (_dir, store) = test_store();
        // Current account configured; one imported message belongs to a
        // previous account.
        let update: SettingsUpdate = serde_json::from_str(
            r#"{"email":"ming@example.com","username":"ming@example.com","imapHost":"imap.example.com"}"#,
        )
        .unwrap();
        store.update_settings(&update).unwrap();
        let mut msg = incoming("INBOX", "inbox", 21);
        msg.dedupe_key = "foreign@example.com".into();
        msg.message_id = Some("foreign@example.com".into());
        msg.account_key = Some("old@example.com|old@example.com|imap.old.example|993|tls".into());
        store.import_incoming(vec![msg]).unwrap();
        let foreign_id = format!("m-{}", short_hash("foreign@example.com"));
        assert!(!store.email_by_id(&foreign_id).unwrap().read);

        let result = store
            .bulk_query(BulkQueryRequest {
                query: ThreadQuery { folder: Some("inbox".into()), ..Default::default() },
                action: "markRead".into(),
            })
            .unwrap();
        // Foreign mail is reported and left untouched; demo mail in the
        // same query is still marked read.
        assert!(
            result.errors.iter().any(|e| e.contains("其他帳號")),
            "{:?}",
            result.errors
        );
        assert!(!store.email_by_id(&foreign_id).unwrap().read);
        assert!(result.updated > 0);
    }

    #[test]
    fn rsvp_requires_uid_and_organizer_and_caps_hold() {
        let (_dir, store) = test_store();
        let mut source = store.state.read().unwrap().emails[0].clone();
        source.calendar = Some(CalendarInvite {
            uid: String::new(),
            method: "REQUEST".into(),
            sequence: 0,
            summary: "會議".into(),
            dtstart: "2026-12-25T10:00:00".into(),
            dtend: None,
            dtstart_raw: None,
            dtend_raw: None,
            timezone: None,
            dtend_timezone: None,
            all_day: false,
            location: String::new(),
            organizer: None,
            attendees: vec![],
            description: String::new(),
            status: String::new(),
            rrule: None,
            rsvp: None,
            superseded: false,
        });
        assert!(store.prepare_rsvp(&source, "accepted", "").is_err());
        source.calendar.as_mut().unwrap().uid = "evt-1".into();
        assert!(store.prepare_rsvp(&source, "accepted", "").is_err());
        // Bulk ids / recipients / compose attachments caps.
        assert!(store
            .bulk(BulkRequest {
                ids: vec!["x".into(); MAX_BULK_IDS + 1],
                action: "markRead".into(),
                label: None,
                ..Default::default()
            })
            .is_err());
        let many: Vec<String> = (0..=MAX_COMPOSE_RECIPIENTS)
            .map(|i| format!("user{i}@example.com"))
            .collect();
        assert!(parse_recipients_strict(&many, &[], "收件人").is_err());
        assert!(store
            .save_draft(DraftRequest {
                id: None,
                to: vec![],
                cc: vec![],
                bcc: vec![],
                subject: "x".into(),
                body_md: "y".into(),
                reply_to_thread_id: None,
                attachment_ids: Some(vec!["up-x".into(); MAX_COMPOSE_ATTACHMENTS + 1]),
            })
            .is_err());
    }


    // ------------------------------------------------------------------
    // Round-4 batch 1 regressions
    // ------------------------------------------------------------------

    fn r4_incoming(mid: &str, from: &str, subject: &str, body: &str, raw_hash: &str) -> IncomingMessage {
        let mut msg = incoming("INBOX", "inbox", 1);
        msg.dedupe_key = mid.to_ascii_lowercase();
        msg.message_id = Some(mid.to_string());
        msg.from = Contact::new("", from);
        msg.subject = subject.to_string();
        msg.body_md = body.to_string();
        msg.raw_sha256 = raw_hash.repeat(64 / raw_hash.len().max(1));
        msg
    }

    #[test]
    fn same_message_id_different_content_both_kept() {
        let (_dir, store) = test_store();
        let real = r4_incoming("dup@x", "bank@example.com", "REAL statement", "real body", "a");
        let mut fake = r4_incoming("dup@x", "evil@example.com", "FAKE invoice", "fake body", "b");
        fake.folder = "Archive".into();
        fake.local_folder = "archive".into();
        fake.imap_uid = Some(99);
        assert_eq!(store.import_incoming(vec![real]).unwrap().added, 1);
        let report = store.import_incoming(vec![fake]).unwrap();
        assert_eq!(report.added, 1, "forged same-MID copy must not be swallowed");
        let state = store.state.read().unwrap();
        let dups: Vec<&Email> = state
            .emails
            .iter()
            .filter(|e| e.message_id.as_deref() == Some("dup@x"))
            .collect();
        assert_eq!(dups.len(), 2);
        assert_ne!(dups[0].id, dups[1].id, "split copy needs a unique id");
        let dup_ids: Vec<String> = dups.iter().map(|e| e.id.clone()).collect();
        drop(state);
        // Bodies live in the vault .md (v2), loaded on read.
        let bodies: Vec<String> = dup_ids.iter()
            .map(|id| store.email_by_id(id).unwrap().body_md)
            .collect();
        assert!(bodies.iter().any(|b| b.contains("real body")));
        assert!(bodies.iter().any(|b| b.contains("fake body")));
        // Re-importing either copy merges into itself, never a third.
        let real2 = r4_incoming("dup@x", "bank@example.com", "REAL statement", "real body", "a");
        let fake2 = r4_incoming("dup@x", "evil@example.com", "FAKE invoice", "fake body", "b");
        assert_eq!(store.import_incoming(vec![real2]).unwrap().added, 0);
        assert_eq!(store.import_incoming(vec![fake2]).unwrap().added, 0);
    }

    #[test]
    fn same_message_id_case_variant_merges_legacy_id_stable() {
        let (_dir, store) = test_store();
        // Legacy mail imported before case normalisation: id derived
        // from the mixed-case MID. It must keep that id and absorb
        // case-variant re-imports instead of duplicating.
        let legacy_id = format!("m-{}", short_hash("CaseID@x"));
        {
            let mut state = store.state.write().unwrap();
            let mut email = state.emails[0].clone();
            email.id = legacy_id.clone();
            email.thread_id = "t-legacy".into();
            email.message_id = Some("CaseID@x".into());
            email.subject = "case one".into();
            email.body_md = "one".into();
            email.body_loaded = true;
            email.from = Contact::new("", "sender@example.com");
            email.raw_sha256 = Some("c".repeat(64));
            email.attachments = vec![];
            email.imap_locations = vec![];
            state.emails.push(email);
        }
        let mut again = r4_incoming("caseid@x", "sender@example.com", "case one", "one", "c");
        again.date = store.state.read().unwrap().emails.last().unwrap().date;
        let report = store.import_incoming(vec![again]).unwrap();
        assert_eq!(report.added, 0, "case variant of same content must merge");
        let state = store.state.read().unwrap();
        assert_eq!(
            state.emails.iter().filter(|e| e.id == legacy_id).count(),
            1,
            "legacy id must not change"
        );
    }

    #[test]
    fn legacy_mail_without_raw_hash_merges_conservatively() {
        let (_dir, store) = test_store();
        let mut first = r4_incoming("old@x", "a@example.com", "old subject", "old body", "d");
        store.import_incoming(vec![first.clone()]).unwrap();
        // Simulate a pre-raw-hash import.
        {
            let mut state = store.state.write().unwrap();
            let email = state
                .emails
                .iter_mut()
                .find(|e| e.message_id.as_deref() == Some("old@x"))
                .unwrap();
            email.raw_sha256 = None;
        }
        first.subject = "changed subject".into();
        first.body_md = "changed body".into();
        first.raw_sha256 = "e".repeat(64);
        let report = store.import_incoming(vec![first]).unwrap();
        assert_eq!(report.added, 0, "no raw hash on legacy mail: do not split on suspicion");
        let state = store.state.read().unwrap();
        let email = state
            .emails
            .iter()
            .find(|e| e.message_id.as_deref() == Some("old@x"))
            .unwrap();
        assert_eq!(email.raw_sha256.as_deref(), Some("e".repeat(64).as_str()), "hash backfilled");
    }

    #[test]
    fn subject_threading_requires_participant_overlap_and_window() {
        let (_dir, store) = test_store();
        let base_date = Utc::now();
        let mut orig = r4_incoming("orig@bank.example", "bank@example.com", "Q4 預算核准", "approved", "a");
        orig.date = base_date;
        orig.to = vec![Contact::new("Ming", "ming@example.com")];
        store.import_incoming(vec![orig]).unwrap();
        let orig_thread = store
            .state
            .read()
            .unwrap()
            .emails
            .iter()
            .find(|e| e.message_id.as_deref() == Some("orig@bank.example"))
            .unwrap()
            .thread_id
            .clone();

        // Stranger with the same subject (the account owner is a
        // recipient of both — that overlap must not count).
        let mut hijack = r4_incoming("hijack@evil.example", "evil@example.com", "Re: Q4 預算核准", "wire money", "b");
        hijack.date = base_date + chrono::Duration::days(1);
        hijack.to = vec![Contact::new("Ming", "ming@example.com")];
        store.import_incoming(vec![hijack]).unwrap();
        // Same participant replying by subject only: merges.
        let mut reply = r4_incoming("reply@bank.example", "bank@example.com", "Re: Q4 預算核准", "thanks", "c");
        reply.date = base_date + chrono::Duration::days(2);
        reply.to = vec![Contact::new("Ming", "ming@example.com")];
        store.import_incoming(vec![reply]).unwrap();
        // Same participant but years later: a new conversation.
        let mut late = r4_incoming("late@bank.example", "bank@example.com", "Re: Q4 預算核准", "next year", "d");
        late.date = base_date + chrono::Duration::days(800);
        late.to = vec![Contact::new("Ming", "ming@example.com")];
        store.import_incoming(vec![late]).unwrap();

        let state = store.state.read().unwrap();
        let thread_of = |mid: &str| {
            state
                .emails
                .iter()
                .find(|e| e.message_id.as_deref() == Some(mid))
                .unwrap()
                .thread_id
                .clone()
        };
        assert_ne!(thread_of("hijack@evil.example"), orig_thread, "stranger must not join the thread");
        assert_eq!(thread_of("reply@bank.example"), orig_thread, "participant Re: still merges");
        assert_ne!(thread_of("late@bank.example"), orig_thread, "outside the time window: new thread");
    }

    #[test]
    fn generic_subjects_never_merge_by_subject() {
        let (_dir, store) = test_store();
        let mut a = r4_incoming("g1@x", "alice@example.com", "通知", "one", "a");
        a.to = vec![Contact::new("Ming", "ming@example.com")];
        let mut b = r4_incoming("g2@x", "alice@example.com", "Re: 通知", "two", "b");
        b.to = vec![Contact::new("Ming", "ming@example.com")];
        store.import_incoming(vec![a, b]).unwrap();
        let state = store.state.read().unwrap();
        let threads: Vec<&str> = ["g1@x", "g2@x"]
            .iter()
            .map(|mid| {
                state
                    .emails
                    .iter()
                    .find(|e| e.message_id.as_deref() == Some(mid))
                    .unwrap()
                    .thread_id
                    .as_str()
            })
            .collect();
        assert_ne!(threads[0], threads[1], "generic subject + same sender still must not merge");
    }

    #[test]
    fn empty_or_partial_index_falls_back_to_bak_never_silent_empty() {
        let (dir, store) = test_store();
        let seeded = store.state.read().unwrap().emails.len();
        assert!(seeded > 0);
        // A persist creates the .bak generation.
        store
            .save_draft(DraftRequest {
                id: None,
                to: vec![],
                cc: vec![],
                bcc: vec![],
                subject: "bak 測試".into(),
                body_md: "x".into(),
                reply_to_thread_id: None,
                attachment_ids: None,
            })
            .unwrap();
        drop(store);
        assert!(dir.path().join("index.json.bak").exists());

        for damaged in ["{}", "{\"version\":1}", "{\"version\":1,\"emails\":{}}"] {
            fs::write(dir.path().join("index.json"), damaged).unwrap();
            let reopened = Store::open(dir.path(), None, true).unwrap();
            assert!(
                reopened.state.read().unwrap().emails.len() >= seeded,
                "damaged index {damaged} must fall back to bak, not an empty mailbox"
            );
            drop(reopened);
        }

        // Empty emails + vault .md present + empty bak: loud refusal.
        fs::write(dir.path().join("index.json"), "{\"version\":1,\"emails\":[]}").unwrap();
        fs::write(dir.path().join("index.json.bak"), "{\"version\":1,\"emails\":[]}").unwrap();
        assert!(
            Store::open(dir.path(), None, true).is_err(),
            "empty index over a non-empty vault must refuse to start"
        );
    }

    #[test]
    fn duplicate_email_ids_in_index_are_deduped() {
        let (dir, store) = test_store();
        let count = store.state.read().unwrap().emails.len();
        drop(store);
        let index_path = dir.path().join("index.json");
        let mut index: serde_json::Value =
            serde_json::from_slice(&fs::read(&index_path).unwrap()).unwrap();
        let first = index["emails"][0].clone();
        index["emails"].as_array_mut().unwrap().push(first);
        fs::write(&index_path, serde_json::to_vec(&index).unwrap()).unwrap();
        let reopened = Store::open(dir.path(), None, true).unwrap();
        assert_eq!(reopened.state.read().unwrap().emails.len(), count);
    }

    #[test]
    fn empty_settings_object_is_rejected_not_defaulted() {
        let (dir, store) = test_store();
        drop(store);
        fs::write(dir.path().join("settings.json"), "{}").unwrap();
        let err = Store::open(dir.path(), None, true).err().expect("must refuse");
        assert!(err.to_string().contains("settings.json"), "{err}");
        // The damaged file is preserved aside, not overwritten.
        assert!(dir.path().join("settings.json.corrupt").exists());
    }

    #[test]
    fn persist_collapse_does_not_overwrite_bak() {
        let (dir, store) = test_store();
        store
            .save_draft(DraftRequest {
                id: None,
                to: vec![],
                cc: vec![],
                bcc: vec![],
                subject: "bak 保護".into(),
                body_md: "x".into(),
                reply_to_thread_id: None,
                attachment_ids: None,
            })
            .unwrap();
        let bak_before = fs::read(dir.path().join("index.json.bak")).unwrap();
        let bak_count = parse_index(&bak_before).unwrap().emails.len();
        assert!(bak_count > 20);
        // Simulate a catastrophic in-memory collapse then persist.
        {
            let mut state = store.state.write().unwrap();
            state.emails.truncate(1);
            store.persist_locked(&state).unwrap();
        }
        let bak_after = fs::read(dir.path().join("index.json.bak")).unwrap();
        assert_eq!(
            parse_index(&bak_after).unwrap().emails.len(),
            bak_count,
            "collapsed state must not rotate over the good backup"
        );
    }

    #[test]
    fn office_stale_and_duplicate_callbacks_are_ignored() {
        use crate::office::OnlyOfficeConfig;
        let dir = tempfile::tempdir().unwrap();
        let cfg = OnlyOfficeConfig {
            public_url: "http://localhost:8082".into(),
            backend_url: "http://webmail.test".into(),
            jwt_secret: "r4-office-secret".into(),
        };
        let store = Store::open(dir.path(), Some(cfg), true).unwrap();
        let claims_of = |session: &EditorSession| {
            let cb = session.config["editorConfig"]["callbackUrl"].as_str().unwrap();
            store.verify_callback_ref(cb.split("token=").nth(1).unwrap()).unwrap()
        };
        let content = |store: &Store| {
            let (_, _, path) = store.attachment("m-q4-2", "att-q4-2-1").unwrap();
            fs::read(path).unwrap()
        };

        let session1 = store.create_editor_session("m-q4-2", "att-q4-2-1", None).unwrap();
        let claims1 = claims_of(&session1);
        assert_eq!(claims1.doc_key.as_deref(), Some(session1.doc_key.as_str()));
        // Force-save while editing, then final save: both apply.
        assert!(store.store_office_result(&claims1, b"EDIT-v1", 6).unwrap());
        assert!(store.store_office_result(&claims1, b"EDIT-v2-final", 2).unwrap());
        // Late duplicate of the older force-save: ignored.
        assert!(!store.store_office_result(&claims1, b"STALE-v1", 6).unwrap());
        assert_eq!(content(&store), b"EDIT-v2-final");

        // A newer session supersedes: replaying session1 is ignored
        // even with a final-save status.
        let session2 = store.create_editor_session("m-q4-2", "att-q4-2-1", None).unwrap();
        assert_ne!(session2.doc_key, session1.doc_key);
        assert!(!store.store_office_result(&claims1, b"STALE-replay", 2).unwrap());
        assert_eq!(content(&store), b"EDIT-v2-final");
        // The current session still saves normally.
        let claims2 = claims_of(&session2);
        assert!(store.store_office_result(&claims2, b"EDIT-v3", 2).unwrap());
        assert_eq!(content(&store), b"EDIT-v3");
    }

    #[test]
    fn executable_attachment_kind_never_falls_back_to_mime() {
        assert_eq!(attachment_kind("application/pdf", "invoice.pdf.exe").0, "other");
        assert_eq!(attachment_kind("application/zip", "archive.zip.exe").0, "other");
        assert_eq!(attachment_kind("text/plain", "run.bat").0, "other");
        assert_eq!(attachment_kind("application/pdf", "invoice.exe.pdf").0, "pdf");
        assert_eq!(attachment_kind("text/html", "photo.png").0, "image");
        assert_eq!(attachment_kind("image/png", "page.html").0, "text");
        assert!(!attachment_kind("application/pdf", "invoice.pdf.exe").1);
        // Macro formats / trailing-space names / MIME-only: editor can open
        // them, so the office flag (button) must agree.
        assert!(attachment_kind("application/vnd.ms-excel.sheet.macroEnabled.12", "book.xlsm").1);
        assert!(attachment_kind("application/octet-stream", "report.xlsx ").1);
        assert!(attachment_kind("application/vnd.openxmlformats-officedocument.wordprocessingml.document", "noext").1);
        assert_eq!(attachment_kind("application/octet-stream", "deck.pptm").0, "slide");
    }

    #[test]
    fn upload_file_name_strips_bidi_controls() {
        let name = upload_file_name(Some("report\u{202e}fdp.exe"), "bin");
        assert!(!name.contains('\u{202e}'), "{name:?}");
        assert!(name.ends_with(".exe"), "real extension stays visible: {name}");
        let name = upload_file_name(Some("\u{2066}invoice\u{2069}.pdf"), "bin");
        assert_eq!(name, "invoice.pdf");
    }

    #[test]
    fn draft_message_id_is_stable_across_saves_and_send() {
        let (_dir, store) = test_store();
        let draft = store
            .save_draft(DraftRequest {
                id: None,
                to: vec!["maya@example.com".into()],
                cc: vec![],
                bcc: vec![],
                subject: "穩定 MID".into(),
                body_md: "內容".into(),
                reply_to_thread_id: None,
                attachment_ids: None,
            })
            .unwrap();
        let mid = draft.message_id.clone().expect("draft has a Message-ID");
        let updated = store
            .save_draft(DraftRequest {
                id: Some(draft.id.clone()),
                to: vec!["maya@example.com".into()],
                cc: vec![],
                bcc: vec![],
                subject: "穩定 MID（改）".into(),
                body_md: "內容二".into(),
                reply_to_thread_id: None,
                attachment_ids: None,
            })
            .unwrap();
        assert_eq!(updated.message_id.as_deref(), Some(mid.as_str()));
        // Ambiguous SMTP failure -> discard -> resend: same Message-ID.
        let prepared = store
            .prepare_send(SendRequest {
                to: None,
                cc: None,
                bcc: None,
                subject: None,
                body_md: None,
                reply_to_thread_id: None,
                reply_to_email_id: None,
                draft_id: Some(draft.id.clone()),
                attachment_ids: None,
            })
            .unwrap();
        assert_eq!(prepared.email.message_id.as_deref(), Some(mid.as_str()));
        store.discard_prepared_send(&prepared);
        let prepared2 = store
            .prepare_send(SendRequest {
                to: None,
                cc: None,
                bcc: None,
                subject: None,
                body_md: None,
                reply_to_thread_id: None,
                reply_to_email_id: None,
                draft_id: Some(draft.id.clone()),
                attachment_ids: None,
            })
            .unwrap();
        assert_eq!(prepared2.email.message_id.as_deref(), Some(mid.as_str()));
    }

    #[test]
    fn compact_index_and_unknown_fields_preserved() {
        let (dir, store) = test_store();
        let raw = fs::read(dir.path().join("index.json")).unwrap();
        assert!(
            !raw.windows(3).any(|w| w == b"\n  "),
            "index.json must be compact, not pretty-printed"
        );
        drop(store);
        // Simulate a newer version's unknown fields in index + settings.
        let mut index: serde_json::Value =
            serde_json::from_slice(&fs::read(dir.path().join("index.json")).unwrap()).unwrap();
        index["futureField"] = serde_json::json!({"nested": [1, 2, 3]});
        fs::write(dir.path().join("index.json"), serde_json::to_vec(&index).unwrap()).unwrap();
        fs::write(
            dir.path().join("settings.json"),
            br#"{"email":"ming@example.com","imapHost":"imap.example.com","smtpHost":"smtp.example.com","futureSetting":"keep-me"}"#,
        )
        .unwrap();
        let store = Store::open(dir.path(), None, true).unwrap();
        // Trigger an index persist and a settings persist.
        store
            .save_draft(DraftRequest {
                id: None,
                to: vec![],
                cc: vec![],
                bcc: vec![],
                subject: "extra 保留測試".into(),
                body_md: "x".into(),
                reply_to_thread_id: None,
                attachment_ids: None,
            })
            .unwrap();
        let update: SettingsUpdate = serde_json::from_str("{}").unwrap();
        store.update_settings(&update).unwrap();
        let index_after: serde_json::Value =
            serde_json::from_slice(&fs::read(dir.path().join("index.json")).unwrap()).unwrap();
        assert_eq!(index_after["futureField"], serde_json::json!({"nested": [1, 2, 3]}));
        let settings_after: serde_json::Value =
            serde_json::from_slice(&fs::read(dir.path().join("settings.json")).unwrap()).unwrap();
        assert_eq!(settings_after["futureSetting"], "keep-me");
        assert_eq!(settings_after["imapHost"], "imap.example.com");
    }

    #[test]
    fn vault_health_reports_orphan_healed_missing_and_backup() {
        let (dir, store) = test_store();
        // Orphan .md with no index entry.
        fs::write(
            dir.path().join("vault/mail/inbox/orphan-x.md"),
            "---\nid: \"orphan-x\"\n---\n\norphan\n",
        )
        .unwrap();
        // Delete one catalogued .md (heal must rewrite + report) and
        // one attachment file (must be counted missing).
        let (md_path, att_path) = {
            let state = store.state.read().unwrap();
            let with_att = state
                .emails
                .iter()
                .find(|e| !e.attachments.is_empty())
                .expect("seed has attachments")
                .clone();
            (
                store.md_path(&with_att),
                store.attachment_path(&with_att, &with_att.attachments[0]),
            )
        };
        fs::remove_file(&md_path).unwrap();
        fs::remove_file(&att_path).unwrap();
        drop(store);
        let store = Store::open(dir.path(), None, true).unwrap();
        let health = store.vault_health();
        assert!(health.orphan_md >= 1, "orphan counted: {health:?}");
        assert!(health.missing_md_healed >= 1, "healed counted: {health:?}");
        assert!(health.missing_attachments >= 1, "missing attachment counted: {health:?}");
        assert!(!health.index_from_backup);
        assert!(health.warnings.len() >= 3, "warnings surfaced: {:?}", health.warnings);
        assert!(md_path.exists(), "heal rewrote the .md");
        // Bootstrap carries the same warnings for the UI strip.
        assert!(!store.bootstrap().vault_health.warnings.is_empty());
        // One more persist so index.json.bak exists.
        store
            .save_draft(DraftRequest {
                id: None,
                to: vec![],
                cc: vec![],
                bcc: vec![],
                subject: "bak 建立".into(),
                body_md: "x".into(),
                reply_to_thread_id: None,
                attachment_ids: None,
            })
            .unwrap();
        assert!(dir.path().join("index.json.bak").exists());
        drop(store);
        // Corrupt primary -> backup load must be flagged, not silent.
        fs::write(dir.path().join("index.json"), b"torn{").unwrap();
        let store = Store::open(dir.path(), None, true).unwrap();
        let health = store.vault_health();
        assert!(health.index_from_backup, "backup load flagged: {health:?}");
        assert!(health.warnings.iter().any(|w| w.contains("備份")));
    }

    #[test]
    fn rebuild_index_from_vault_restores_orphan_and_backs_up() {
        let (dir, store) = test_store();
        let before = store.state.read().unwrap().emails.len();
        // A valid orphan .md (copy of a real one, new id/subject) and
        // an unparseable one.
        let (src_path, src_id) = {
            let state = store.state.read().unwrap();
            let email = state.emails.iter().find(|e| e.folder == "inbox").unwrap().clone();
            (store.md_path(&email), email.id.clone())
        };
        let text = fs::read_to_string(&src_path).unwrap();
        let orphan = text
            .replace(&format!("\"{src_id}\""), "\"m-rebuilt-orphan\"")
            .replace("subject:", "subject: \"重建找回的信\" # was:");
        // The replace above would corrupt the subject line format;
        // rebuild it cleanly instead: swap the whole subject value.
        let orphan = orphan
            .lines()
            .map(|line| {
                if line.starts_with("subject:") {
                    "subject: \"重建找回的信\"".to_string()
                } else {
                    line.to_string()
                }
            })
            .collect::<Vec<_>>()
            .join("\n");
        fs::write(dir.path().join("vault/mail/inbox/m-rebuilt-orphan.md"), orphan).unwrap();
        fs::write(dir.path().join("vault/mail/inbox/garbage.md"), "not front matter").unwrap();
        let report = store.rebuild_index_from_vault(true).unwrap();
        assert_eq!(report.rebuilt, before + 1, "orphan recovered: {report:?}");
        assert!(report.skipped >= 1, "garbage skipped: {report:?}");
        let backup = report.backup_file.expect("pre-rebuild backup");
        assert!(dir.path().join(&backup).exists(), "backup file exists");
        let found = store.list_threads(&ThreadQuery {
            folder: Some("inbox".into()),
            q: Some("重建找回的信".into()),
            ..Default::default()
        });
        assert_eq!(found.len(), 1);
        // Refuses to wipe a mailbox when nothing parses (force=false
        // collapse guard is covered by the count check in code).
        assert!(store.rebuild_index_from_vault(false).is_ok());
    }

    #[test]
    fn eml_import_is_local_only_and_dedupes() {
        let (_dir, store) = test_store();
        let raw = b"From: Alice <alice@example.com>\r\nTo: ming@example.com\r\nSubject: EML import test\r\nMessage-ID: <eml-1@example.com>\r\nDate: Thu, 25 Dec 2026 10:00:00 +0800\r\nContent-Type: text/plain; charset=utf-8\r\n\r\nhello eml body\r\n";
        let msg = crate::mailio::parse_eml_bytes(raw).expect("parse eml");
        assert!(msg.local_only);
        let report = store.import_incoming(vec![msg]).unwrap();
        assert_eq!(report.added, 1);
        {
            let state = store.state.read().unwrap();
            let email = state
                .emails
                .iter()
                .find(|e| e.message_id.as_deref() == Some("eml-1@example.com"))
                .expect("imported");
            assert_eq!(email.folder, "inbox");
            assert!(email.imap_locations.is_empty(), "no fake server location");
            assert!(email.imap_folder.is_none());
            assert!(email.account_key.is_none(), "no account stamp");
            assert!(!email.body_loaded, "catalog state must not pin bodies (v2)");
            assert!(store.email_by_id(&email.id).unwrap().body_md.contains("hello eml body"));
        }
        // Same file again: skipped, not duplicated.
        let msg = crate::mailio::parse_eml_bytes(raw).unwrap();
        let report = store.import_incoming(vec![msg]).unwrap();
        assert_eq!(report.added, 0);
        assert_eq!(report.skipped, 1);
        // Same Message-ID, different content: both kept.
        let raw2 = b"From: Eve <eve@example.com>\r\nTo: ming@example.com\r\nSubject: EML import test\r\nMessage-ID: <eml-1@example.com>\r\nDate: Thu, 25 Dec 2026 11:00:00 +0800\r\nContent-Type: text/plain; charset=utf-8\r\n\r\ndifferent body\r\n";
        let msg = crate::mailio::parse_eml_bytes(raw2).unwrap();
        let report = store.import_incoming(vec![msg]).unwrap();
        assert_eq!(report.added, 1, "same-MID different content kept");
        // Garbage is rejected by the parser, not imported as junk.
        assert!(crate::mailio::parse_eml_bytes(b"\x00\x01\x02").is_none());
        assert!(crate::mailio::parse_eml_bytes(b"").is_none());
        assert!(crate::mailio::parse_eml_bytes(b"just some text\nnot a mail\n").is_none());
    }

    #[test]
    fn bootstrap_contacts_capped_and_label_counts_single_pass() {
        let (_dir, store) = test_store();
        {
            let mut state = store.state.write().unwrap();
            let template = state.emails[0].clone();
            let label_id = label_defs(&state)[0].id.clone();
            for i in 0..300 {
                let mut email = template.clone();
                email.id = format!("m-cap-{i}");
                email.thread_id = format!("t-cap-{i}");
                email.folder = "inbox".into();
                email.from = Contact::new(format!("Cap {i}"), format!("cap{i}@example.com"));
                email.to = vec![];
                email.cc = vec![];
                email.read = i % 2 == 0;
                email.labels = if i < 5 { vec![label_id.clone()] } else { vec![] };
                state.emails.push(email);
            }
        }
        let boot = store.bootstrap();
        assert!(boot.contacts.len() <= 200, "contacts capped: {}", boot.contacts.len());
        let label = &boot.labels[0];
        assert!(label.total >= 5, "label threads counted: {}", label.total);
        let inbox = boot.folders.iter().find(|f| f.id == "inbox").unwrap();
        assert!(inbox.total >= 300, "inbox threads counted: {}", inbox.total);
    }

    #[test]
    fn list_threads_page_cursor_walks_without_overlap() {
        let (_dir, store) = test_store();
        let page1 = store
            .list_threads_page(&ThreadQuery {
                folder: Some("all".into()),
                limit: Some(10),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(page1.threads.len(), 10);
        assert!(page1.total > 20);
        assert!(page1.has_more);
        let page2 = store
            .list_threads_page(&ThreadQuery {
                folder: Some("all".into()),
                limit: Some(10),
                cursor: page1.next_cursor.clone(),
                ..Default::default()
            })
            .unwrap();
        let ids1: HashSet<&str> = page1.threads.iter().map(|t| t.id.as_str()).collect();
        assert!(page2.threads.iter().all(|t| !ids1.contains(t.id.as_str())));
        // Search page: total reflects matches, slice is bounded.
        let search = store
            .list_threads_page(&ThreadQuery {
                folder: Some("all".into()),
                q: Some("the".into()),
                limit: Some(5),
                ..Default::default()
            })
            .unwrap();
        assert!(search.threads.len() <= 5);
        assert!(search.total >= search.threads.len());
    }

    #[test]
    fn bak_rotation_hardlinks_and_survives_next_persist() {
        let (dir, store) = test_store();
        let state = store.state.read().unwrap().clone();
        store.persist(&state).unwrap();
        let bak = dir.path().join("index.json.bak");
        assert!(bak.exists());
        let bak_before = fs::read(&bak).unwrap();
        // Mutate + persist: .bak must keep the previous content even
        // though it was a hardlink to the old index inode.
        let mut next = state.clone();
        next.emails.truncate(1);
        // Avoid the collapse guard keeping the old bak: use a state
        // with a similar count but different content.
        let mut next = state.clone();
        next.emails[0].subject = "changed subject for bak test".into();
        store.persist(&next).unwrap();
        assert_eq!(fs::read(&bak).unwrap(), bak_before);
        assert!(fs::read_to_string(dir.path().join("index.json"))
            .unwrap()
            .contains("changed subject for bak test"));
        let _ = next.emails.len();
    }

    #[test]
    fn label_merge_and_placeholder_adoption_after_rebuild() {
        let (_dir, store) = test_store();
        store.import_incoming(vec![incoming("INBOX", "inbox", 10)]).unwrap();
        let id = format!("m-{}", short_hash("multi-1@example.com"));
        // Simulate rebuild: placeholder def (name == id) mounted, plus
        // a same-name duplicate pair.
        {
            let mut state = store.state.write().unwrap();
            state.labels = Some(vec![
                LabelDef { id: "lbl-placeholder".into(), name: "lbl-placeholder".into(), color: "#1E5B48".into() },
                LabelDef { id: "lbl-dup-a".into(), name: "重複".into(), color: "#111111".into() },
                LabelDef { id: "lbl-dup-b".into(), name: "重複".into(), color: "#222222".into() },
            ]);
            let email = state.emails.iter_mut().find(|e| e.id == id).unwrap();
            email.labels = vec!["lbl-placeholder".into(), "lbl-dup-a".into(), "lbl-dup-b".into()];
        }
        let entries = vec![ServerFlagEntry {
            email_id: id.clone(),
            seen: true,
            flagged: false,
            keywords: vec![encode_label_keyword("客戶報價", "#FF0000")],
        }];
        store.apply_server_flags(&entries, false).unwrap();
        let boot = store.bootstrap();
        let adopted = boot.labels.iter().find(|l| l.name == "客戶報價").expect("adopted label");
        assert_eq!(adopted.id, "lbl-placeholder", "placeholder adopted, not duplicated");
        assert_eq!(adopted.color, "#FF0000");
        assert_eq!(boot.labels.iter().filter(|l| l.name == "重複").count(), 1, "same-name merged");
        let email = store.email_by_id(&id).unwrap();
        assert_eq!(email.labels.iter().filter(|l| *l == "lbl-placeholder").count(), 1);
        assert_eq!(email.labels.len(), 2, "mounted once per label: {:?}", email.labels);
    }

    #[test]
    fn reconcile_fixes_stale_mirror_and_counts_it() {
        let (_dir, store) = test_store();
        store.import_incoming(vec![incoming("INBOX", "inbox", 10)]).unwrap();
        let id = format!("m-{}", short_hash("multi-1@example.com"));
        // Stale mirror pointing at a vanished copy; locations correct.
        {
            let mut state = store.state.write().unwrap();
            let email = state.emails.iter_mut().find(|e| e.id == id).unwrap();
            email.imap_uid = Some(999);
            email.imap_folder = Some("[Gmail]/Trash".into());
        }
        let present: HashSet<u32> = [10].into_iter().collect();
        let changed = store.reconcile_folder("INBOX", &present, Some(7)).unwrap();
        assert_eq!(changed, 1, "mirror-only fix must be counted");
        let email = store.email_by_id(&id).unwrap();
        assert_eq!(email.imap_uid, Some(10));
        assert_eq!(email.imap_folder.as_deref(), Some("INBOX"));
        // Second reconcile: nothing stale, honest zero.
        assert_eq!(store.reconcile_folder("INBOX", &present, Some(7)).unwrap(), 0);
    }

    #[test]
    fn probe_slice_b_regressions() {
        let (_dir, store) = test_store();
        // (a) Quoted operator text is a phrase, not an operator.
        let parsed = ParsedSearch::parse("\"from:maya\"");
        assert!(parsed.from.is_empty(), "quoted from: must not become operator");
        assert_eq!(parsed.terms, vec!["from:maya".to_string()]);
        // Full-width quotes delimit a phrase too.
        let parsed = ParsedSearch::parse("\u{ff02}quarterly report\u{ff02}");
        assert_eq!(parsed.terms, vec!["quarterly report".to_string()]);
        // Underscore identifiers survive markdown stripping.
        assert!(body_contains("see foo_bar_baz here", "foo_bar_baz"));
        // (b) prepare_send_inner with a vanished draft id must conflict,
        // not silently send draft-less and leak the claim.
        let req = SendRequest {
            draft_id: Some("m-vanished".into()),
            to: Some(vec!["a@example.com".into()]),
            cc: None, bcc: None,
            subject: Some("x".into()), body_md: Some("y".into()),
            reply_to_thread_id: None, reply_to_email_id: None,
            attachment_ids: Some(vec![]),
        };
        assert!(store.prepare_send_inner(req).is_err(), "vanished draft must error");
        // (c) Unknown reply target must error, not silently send unthreaded.
        let req = SendRequest {
            draft_id: None,
            to: Some(vec!["a@example.com".into()]),
            cc: None, bcc: None,
            subject: Some("x".into()), body_md: Some("y".into()),
            reply_to_thread_id: None, reply_to_email_id: Some("m-nope".into()),
            attachment_ids: Some(vec![]),
        };
        assert!(store.prepare_send_inner(req).is_err(), "unknown reply target must error");
        // (d) Bulk move already-in-target counts as idempotent success
        // (consistent with the server-move path / undo accounting).
        let inbox_id = store.state.read().unwrap().emails.iter()
            .find(|e| e.folder == "inbox").unwrap().id.clone();
        let result = store.bulk(BulkRequest {
            ids: vec![inbox_id], action: "inbox".into(), label: None,
            ..Default::default()
        }).unwrap();
        assert_eq!(result.updated, 1, "already-in-target must count for undo");
        // (e) Orphan staged-upload metadata (data file gone) is cleaned.
        let up = store.store_upload(Some("gone.txt"), Some("text/plain"), b"gone".to_vec()).unwrap();
        let (_info, path) = store.upload(&up.id).unwrap();
        fs::remove_file(&path).unwrap();
        let removed = store.cleanup_stale_uploads(std::time::Duration::ZERO);
        assert!(removed >= 1, "orphan meta removed, got {removed}");
        assert!(!store.upload_record_path(&up.id).exists(), "orphan meta file gone");
        // (f) Bidi/zero-width format chars in display names are stripped
        // (Reply-To/From spoofing via U+202E etc.).
        assert!(!strip_header_controls("a\u{202e}b\u{200b}c").contains('\u{202e}'));
        // (g) Legacy oldest-uid derivation ignores other-account /
        // other-validity locations in the same folder name.
        {
            let mut state = store.state.write().unwrap();
            for e in state.emails.iter_mut() { e.imap_locations.clear(); }
            state.emails[0].account_key = Some("other".into());
            state.emails[0].imap_locations = vec![ImapLocation { folder: "INBOX".into(), uid: Some(5), uid_validity: Some(99) }];
            state.emails[1].account_key = Some("cur".into());
            state.emails[1].imap_locations = vec![ImapLocation { folder: "INBOX".into(), uid: Some(50), uid_validity: Some(7) }];
        }
        assert_eq!(store.oldest_local_uid("INBOX", Some(7), "cur"), Some(50));
    }

    #[test]
    fn stale_upload_cleanup_keeps_referenced() {
        let (_dir, store) = test_store();
        let orphan = store.store_upload(Some("orphan.txt"), Some("text/plain"), b"orphan".to_vec()).unwrap();
        let kept = store.store_upload(Some("kept.txt"), Some("text/plain"), b"kept".to_vec()).unwrap();
        // Reference `kept` from a draft body.
        store
            .save_draft(DraftRequest {
                id: None,
                to: vec![],
                cc: vec![],
                bcc: vec![],
                subject: "draft".into(),
                body_md: format!("![x](/api/uploads/{})", kept.id),
                reply_to_thread_id: None,
                attachment_ids: Some(vec![kept.id.clone()]),
            })
            .unwrap();
        let removed = store.cleanup_stale_uploads(std::time::Duration::ZERO);
        assert_eq!(removed, 1);
        assert!(store.upload(&orphan.id).is_err());
        assert!(store.upload(&kept.id).is_ok(), "referenced upload kept");
    }

    #[test]
    fn settings_missing_with_existing_vault_warns() {
        let (dir, store) = test_store();
        drop(store);
        fs::remove_file(dir.path().join("settings.json")).ok();
        // Seed path may not write settings.json; create the condition
        // explicitly: index exists, settings absent.
        assert!(dir.path().join("index.json").exists());
        let reopened = Store::open(dir.path(), None, true).unwrap();
        let health = reopened.vault_health();
        assert!(health.settings_missing);
        assert!(health.warnings.iter().any(|w| w.contains("settings.json")));
    }

    // ------------------------------------------------------------------
    // Index v2: bodies out of index.json, in vault .md only
    // ------------------------------------------------------------------

    #[test]
    fn index_v2_excludes_body_and_round_trips_metadata() {
        let (_dir, store) = test_store();
        let mut email = store.state.read().unwrap().emails[0].clone();
        email.body_md = "SECRET-BODY-TEXT".into();
        email.body_loaded = true;
        email.date_suspect = true;
        email.imap_uid = Some(42);
        email.uid_validity = Some(7);
        email.imap_folder = Some("INBOX".into());
        email.imap_locations = vec![ImapLocation { folder: "INBOX".into(), uid: Some(42), uid_validity: Some(7) }];
        email.account_key = Some("acct".into());
        email.remote_deleted = true;
        email.raw_sha256 = Some("ab".repeat(32));
        email.raw_size = Some(1234);
        let state = PersistedState {
            version: INDEX_VERSION,
            seeded_at: Utc::now(),
            emails: vec![email.clone()],
            labels: Some(vec![]),
            server_folders: vec![],
            pending_flag_ops: vec![],
            label_sync_supported: None,
            flags_migrated: false,
            flags_migrated_folders: vec![],
            extra: serde_json::Map::new(),
        };
        let bytes = serde_json::to_vec(&state).unwrap();
        let text = String::from_utf8(bytes.clone()).unwrap();
        assert!(!text.contains("bodyMd"), "index must not carry bodyMd: {text}");
        assert!(!text.contains("SECRET-BODY-TEXT"));
        let parsed = parse_index(&bytes).unwrap();
        let back = &parsed.emails[0];
        assert_eq!(back.id, email.id);
        assert_eq!(back.subject, email.subject);
        assert_eq!(back.snippet, email.snippet);
        assert!(back.date_suspect && back.remote_deleted);
        assert_eq!(back.imap_uid, Some(42));
        assert_eq!(back.uid_validity, Some(7));
        assert_eq!(back.imap_folder.as_deref(), Some("INBOX"));
        assert_eq!(back.imap_locations.len(), 1);
        assert_eq!(back.account_key.as_deref(), Some("acct"));
        assert_eq!(back.raw_size, Some(1234));
        assert_eq!(back.labels, email.labels);
        assert_eq!(back.attachments.len(), email.attachments.len());
        assert!(!back.body_loaded && back.body_md.is_empty());
    }

    #[test]
    fn v1_index_migrates_bodies_to_md_with_backup() {
        let (dir, store) = test_store();
        let draft = store.save_draft(DraftRequest {
            id: None,
            to: vec!["a@example.com".into()],
            cc: vec![], bcc: vec![],
            subject: "遷移測試".into(),
            // Unique term sits beyond the snippet, so it must not
            // appear anywhere in the migrated index.
            body_md: format!("遷移內文{} uniquemigterm 保留", "填".repeat(200)),
            reply_to_thread_id: None, attachment_ids: Some(vec![]),
        }).unwrap();
        let count_before = store.state.read().unwrap().emails.len();
        let draft_md = store.md_path(&draft);
        drop(store);
        // Rewrite the index as v1: bodies inline, version 1. Delete
        // the draft .md and stale another mail's .md body: migration
        // must restore both from the v1 index.
        let index_path = dir.path().join("index.json");
        let mut value: serde_json::Value =
            serde_json::from_slice(&fs::read(&index_path).unwrap()).unwrap();
        value["version"] = serde_json::json!(1);
        for email in value["emails"].as_array_mut().unwrap() {
            if email["id"] == draft.id {
                email["bodyMd"] = serde_json::json!(format!("遷移內文{} uniquemigterm 保留", "填".repeat(200)));
            } else if email.get("bodyMd").is_none() {
                email["bodyMd"] = serde_json::json!("v1 內文");
            }
        }
        fs::write(&index_path, serde_json::to_vec(&value).unwrap()).unwrap();
        let _ = fs::remove_file(dir.path().join("index.json.bak"));
        fs::remove_file(&draft_md).unwrap();

        let store = Store::open(dir.path(), None, true).unwrap();
        assert_eq!(store.state.read().unwrap().emails.len(), count_before);
        assert_eq!(store.state.read().unwrap().version, INDEX_VERSION);
        let index_text = fs::read_to_string(&index_path).unwrap();
        assert!(!index_text.contains("bodyMd"), "migrated index has no bodyMd");
        assert!(!index_text.contains("uniquemigterm"));
        // Pre-migration backup exists and still holds the v1 body.
        let backups: Vec<_> = fs::read_dir(dir.path()).unwrap().flatten()
            .filter(|e| e.file_name().to_string_lossy().contains(".pre-v2-"))
            .collect();
        assert!(!backups.is_empty(), "pre-v2 backup written");
        assert!(backups.iter().any(|b| fs::read_to_string(b.path()).unwrap().contains("uniquemigterm")));
        // Body restored into .md and readable/searchable.
        assert!(draft_md.exists());
        assert!(store.email_by_id(&draft.id).unwrap().body_md.contains("uniquemigterm"));
        let found = store.list_threads(&ThreadQuery {
            folder: Some("drafts".into()),
            q: Some("uniquemigterm".into()),
            ..Default::default()
        });
        assert_eq!(found.len(), 1, "body search after migration");
        // Reopen: v2 loads directly, no second migration backup.
        drop(store);
        let store = Store::open(dir.path(), None, true).unwrap();
        assert!(store.email_by_id(&draft.id).unwrap().body_md.contains("uniquemigterm"));
    }

    #[test]
    fn body_search_cache_invalidates_on_edit_and_metadata_ops_preserve_body() {
        let (_dir, store) = test_store();
        let draft = store.save_draft(DraftRequest {
            id: None,
            to: vec!["a@example.com".into()],
            cc: vec![], bcc: vec![],
            subject: "快取測試".into(),
            body_md: "alphauniqueterm 內文".into(),
            reply_to_thread_id: None, attachment_ids: Some(vec![]),
        }).unwrap();
        let search = |q: &str| store.list_threads(&ThreadQuery {
            folder: Some("all".into()),
            q: Some(q.into()),
            ..Default::default()
        }).len();
        assert_eq!(search("alphauniqueterm"), 1);
        assert_eq!(search("alphauniqueterm"), 1, "warm cache same result");
        // Edit the draft body: cache must not serve the old body.
        store.save_draft(DraftRequest {
            id: Some(draft.id.clone()),
            to: vec!["a@example.com".into()],
            cc: vec![], bcc: vec![],
            subject: "快取測試".into(),
            body_md: "betauniqueterm 新內文".into(),
            reply_to_thread_id: None, attachment_ids: Some(vec![]),
        }).unwrap();
        assert_eq!(search("alphauniqueterm"), 0, "stale cached body served");
        assert_eq!(search("betauniqueterm"), 1);
        // Multi-term: one metadata term + one body term.
        assert_eq!(search("快取測試 betauniqueterm"), 1);
        assert_eq!(search("快取測試 alphauniqueterm"), 0);
        // Metadata ops + move preserve the body in the .md.
        store.bulk(BulkRequest { ids: vec![draft.id.clone()], action: "star".into(), label: None, ..Default::default() }).unwrap();
        assert!(store.email_by_id(&draft.id).unwrap().body_md.contains("betauniqueterm"));
        store.bulk(BulkRequest { ids: vec![draft.id.clone()], action: "archive".into(), label: None, ..Default::default() }).unwrap();
        let moved = store.email_by_id(&draft.id).unwrap();
        assert_eq!(moved.folder, "archive");
        assert!(moved.body_md.contains("betauniqueterm"), "move lost body: {:?}", moved.body_md);
        assert_eq!(search("betauniqueterm"), 1);
    }

    #[test]
    fn missing_md_heals_visible_placeholder_and_warns() {
        let (dir, store) = test_store();
        let target = {
            let state = store.state.read().unwrap();
            state.emails.iter().find(|e| e.folder == "inbox").unwrap().clone()
        };
        let md_path = store.md_path(&target);
        drop(store);
        fs::remove_file(&md_path).unwrap();
        let store = Store::open(dir.path(), None, true).unwrap();
        let health = store.vault_health();
        assert!(health.missing_md_healed >= 1);
        assert!(
            health.warnings.iter().any(|w| w.contains("內文只存在") && w.contains("遺失")),
            "loss must be explicit: {:?}", health.warnings
        );
        assert!(md_path.exists(), "placeholder .md written");
        let email = store.email_by_id(&target.id).unwrap();
        assert!(email.body_md.contains("內文已遺失"), "placeholder visible: {:?}", email.body_md);
        assert_eq!(email.subject, target.subject);
        assert_eq!(email.snippet, target.snippet, "snippet preserved in index");
    }

    #[test]
    fn draft_send_without_body_field_loads_body_from_md() {
        let (dir, store) = test_store();
        let draft = store.save_draft(DraftRequest {
            id: None,
            to: vec!["a@example.com".into()],
            cc: vec![], bcc: vec![],
            subject: "草稿寄送".into(),
            body_md: "草稿內文 draftbodyterm".into(),
            reply_to_thread_id: None, attachment_ids: Some(vec![]),
        }).unwrap();
        drop(store);
        // Reopen so the body is definitely not in memory.
        let store = Store::open(dir.path(), None, true).unwrap();
        assert!(!store.state.read().unwrap().emails.iter()
            .find(|e| e.id == draft.id).unwrap().body_loaded);
        let prepared = store.prepare_send(SendRequest {
            to: None, cc: None, bcc: None,
            subject: None, body_md: None,
            reply_to_thread_id: None, reply_to_email_id: None,
            draft_id: Some(draft.id.clone()), attachment_ids: None,
        }).unwrap();
        assert!(prepared.email.body_md.contains("draftbodyterm"));
        store.discard_prepared_send(&prepared);
        // Thread read also loads the body.
        let thread = store.get_thread(&draft.thread_id).unwrap();
        assert!(thread.messages[0].body_md.contains("draftbodyterm"));
    }

    /// Manual benchmark (not part of the suite): 20k-mail persist /
    /// bootstrap / heal timings. Run with `-- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn bench_persist_bootstrap_heal_20k() {
        let (_dir, store) = test_store();
        {
            let mut state = store.state.write().unwrap();
            let template = state.emails[0].clone();
            state.emails.clear();
            for i in 0..20_000 {
                let mut email = template.clone();
                email.id = format!("m-bench-{i}");
                email.thread_id = format!("t-bench-{i}");
                email.folder = "inbox".into();
                email.subject = format!("Bench {i}");
                email.body_md = "x".repeat(2048);
                email.body_loaded = true;
                email.attachments = vec![];
                state.emails.push(email);
            }
        }
        // Mirror the real catalog state: bodies stripped (v2),
        // .md files written by heal below carry them.
        {
            let mut state = store.state.write().unwrap();
            for email in &mut state.emails {
                strip_body(email);
            }
        }
        let state = store.state.read().unwrap().clone();
        let t = std::time::Instant::now();
        store.persist(&state).unwrap();
        eprintln!("BENCH persist_first_ms={}", t.elapsed().as_millis());
        let t = std::time::Instant::now();
        store.persist(&state).unwrap();
        eprintln!("BENCH persist_ms={}", t.elapsed().as_millis());
        let t = std::time::Instant::now();
        let _ = store.bootstrap();
        eprintln!("BENCH bootstrap_ms={}", t.elapsed().as_millis());
        // Heal: no .md files exist for bench mail yet.
        let t = std::time::Instant::now();
        let healed = store.heal_markdown_files().unwrap();
        eprintln!("BENCH heal_ms={} healed={healed}", t.elapsed().as_millis());
        let index_len = fs::metadata(&store.index_path).unwrap().len();
        eprintln!("BENCH index_bytes={index_len}");
        // Cold body search scans candidate .md files; warm search
        // hits the body cache. "xxxx" is body-only (not in
        // subject/snippet), so every mail is a candidate.
        let query = ThreadQuery {
            folder: Some("inbox".into()),
            q: Some("xxxx".into()),
            limit: Some(5),
            ..Default::default()
        };
        let t = std::time::Instant::now();
        let page = store.list_threads_page(&query).unwrap();
        eprintln!("BENCH search_body_cold_ms={} total={}", t.elapsed().as_millis(), page.total);
        store.body_cache.write().unwrap().clear();
        let t = std::time::Instant::now();
        let page = store.list_threads_page(&ThreadQuery { q: Some("xxxxx".into()), ..query.clone() }).unwrap();
        eprintln!("BENCH search_body_cold2_ms={} total={}", t.elapsed().as_millis(), page.total);
        let t = std::time::Instant::now();
        let page = store.list_threads_page(&ThreadQuery { q: Some("xxxxxx".into()), ..query }).unwrap();
        eprintln!("BENCH search_body_warm_ms={} total={}", t.elapsed().as_millis(), page.total);
    }
}
