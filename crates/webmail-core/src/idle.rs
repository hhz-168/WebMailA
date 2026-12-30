//! IMAP IDLE watchers: one long-lived IDLE connection per synced folder
//! (capped), running the regular sync whenever the server reports a change,
//! so new mail lands in the Markdown vault within seconds.
//!
//! Design notes:
//! - A supervisor thread (started by the server layer, so web + Tauri both
//!   get push sync) watches settings; on any connection-relevant change it
//!   bumps an epoch and respawns the per-folder watcher threads, which exit
//!   on their next wake-up when their epoch is stale.
//! - At most [`MAX_IDLE_FOLDERS`] folders get an IDLE connection (INBOX
//!   first, then the checked order — Gmail allows ~15 simultaneous
//!   connections per account, other clients included, so 5 is a safe cap).
//!   Remaining checked folders are polled at the user-configured poll
//!   interval (settings, default 120s).
//! - Syncs share one mutex through [`SyncCoordinator`]: manual sync waits
//!   its turn, watcher-triggered syncs skip and retry on the next wake-up
//!   if a sync is already running.
//! - The IDLE wait uses a short read timeout (keepalive disabled) so
//!   threads wake periodically to notice epoch changes; re-issuing IDLE
//!   also satisfies the RFC 2177 refresh advice.
//! - Connection failures retry with exponential backoff (5s → 5min cap);
//!   backoff resets only after an IDLE wait actually succeeds.
//!   Servers without IDLE degrade to polling on the poll cadence.
//! - IDLE folders also get a periodic catch-up sync at the same
//!   configured poll interval: some servers (notably Outlook.com)
//!   do not reliably push EXISTS to IDLE sessions for non-INBOX
//!   folders — mail classified into Junk server-side may never
//!   notify — so IDLE alone can leave a folder stale until a manual
//!   sync. The fallback bounds that delay to one poll interval.
//! - The poll interval is deliberately NOT part of the watch key:
//!   changing it must not tear down IDLE connections. The poll loop,
//!   the no-IDLE degrade loop and the IDLE fallback check re-read it
//!   from settings as they wait, so a saved change applies at once
//!   (shortening wakes a waiting poll early; lengthening defers it).

use crate::mailio::{connect_imap, sync_folders, sync_mailbox, SyncReport};
use crate::model::{folder_names_equal, ServerFolderDef};
use crate::settings::AccountSettings;
use crate::store::Store;
use chrono::Utc;
use imap::extensions::idle::WaitOutcome;
use imap::types::UnsolicitedResponse;
use serde::Serialize;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, TryLockError};
use std::time::{Duration, Instant};

/// How long one IDLE wait blocks before waking to re-check epoch / pending.
const IDLE_WAKE_INTERVAL: Duration = Duration::from_secs(5);
const BACKOFF_START: Duration = Duration::from_secs(5);
const BACKOFF_MAX: Duration = Duration::from_secs(300);
/// Simultaneous IDLE connections cap (see module docs).
pub const MAX_IDLE_FOLDERS: usize = 5;

/// Whether an IDLE folder's fallback catch-up sync is due at the
/// currently configured poll interval.
fn idle_fallback_due(since_last_sync: Duration, poll_interval: Duration) -> bool {
    since_last_sync >= poll_interval
}

/// Effective wait before the next poll. A cadence wait follows the
/// *current* configured interval (so saving a new interval applies
/// mid-wait), never dropping below `floor` (a server rate-limit
/// retry hint). A non-cadence wait (sync-lock retry) is fixed.
fn effective_poll_delay(
    base: Duration,
    floor: Duration,
    cadence: bool,
    current_interval: Duration,
) -> Duration {
    if cadence {
        current_interval.max(floor)
    } else {
        base
    }
}

/// Sleep until the next poll is due, re-reading the configured
/// interval every second for cadence waits. Returns false when the
/// epoch changed (watchers respawned) and the caller must exit.
fn sleep_until_poll_due(
    coordinator: &SyncCoordinator,
    store: &Store,
    epoch: u64,
    base: Duration,
    floor: Duration,
    cadence: bool,
) -> bool {
    let mut slept = Duration::ZERO;
    loop {
        if coordinator.epoch() != epoch {
            return false;
        }
        let current = if cadence {
            store.settings().poll_interval()
        } else {
            Duration::ZERO
        };
        let effective = effective_poll_delay(base, floor, cadence, current);
        if slept >= effective {
            return true;
        }
        let step = (effective - slept).min(Duration::from_secs(1));
        std::thread::sleep(step);
        slept += step;
    }
}
/// Short retry when a poll could not get the sync lock (another sync
/// was running): retry soon instead of waiting a whole poll interval,
/// so the first poll after startup is not delayed by minutes.
const POLL_LOCK_RETRY: Duration = Duration::from_secs(5);

/// Lock, recovering from poisoning: a panic in one watcher/sync thread
/// must not wedge every later status read and sync forever. The
/// guarded state (status snapshot / unit lock) stays usable.
fn lock_unpoison<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// `try_lock` variant of [`lock_unpoison`]: `None` only when the lock
/// is genuinely held, not when it is poisoned.
fn try_lock_unpoison<T>(mutex: &Mutex<T>) -> Option<MutexGuard<'_, T>> {
    match mutex.try_lock() {
        Ok(guard) => Some(guard),
        Err(TryLockError::Poisoned(poisoned)) => Some(poisoned.into_inner()),
        Err(TryLockError::WouldBlock) => None,
    }
}

/// Only mailbox-content changes trigger a sync. Keepalive `OK`s,
/// `RECENT`, `FLAGS` notices etc. keep waiting instead of causing a
/// sync storm. (`Vanished` is the QRESYNC form of `EXPUNGE`.)
/// Stalwart (and other servers) push unsolicited `* LIST ...` lines to
/// IDLE connections when a folder is created/renamed/deleted anywhere.
/// The imap crate's IDLE parser cannot represent those, so `wait_while`
/// returns `Unexpected Response: MailboxData(List { ... })`. That is a
/// folder-list change notice, not a connection failure: reconnect
/// immediately without recording an error or growing the backoff.
/// Folder names are attacker/user-controlled and appear inside the error
/// message; strip the known prefix for this folder before classifying,
/// so a folder named like the notice cannot turn every failure into an
/// immediate-reconnect loop with no backoff.
fn idle_error_is_folder_list_notice_for(message: &str, folder: Option<&str>) -> bool {
    let body = match folder {
        Some(folder) => message
            .strip_prefix(&format!("IMAP IDLE 等待失敗（{folder}）："))
            .unwrap_or(message),
        None => message,
    };
    body.contains("MailboxData(List")
}

/// Servers rate-limit connection churn (Stalwart LIMIT response). Folder create/rename/delete makes
/// every IDLE watcher reconnect at once, so rapid folder operations can
/// trip the limit; honour the server's retry hint instead of hammering
/// it on the short error backoff.
fn rate_limit_retry_after(message: &str) -> Option<Duration> {
    let lower = message.to_ascii_lowercase();
    if !lower.contains("[limit]") && !lower.contains("rate limit") && !lower.contains("too many requests") {
        return None;
    }
    // Server phrasings vary: "retry in 17 seconds", "retry after 60",
    // "try again in 2 minutes", "wait 30s". The old parser only knew
    // the exact lowercase "retry in N" and silently dropped the hint
    // for every other shape, so watchers hammered a limiting server
    // on the short error backoff.
    for marker in ["retry in ", "retry after ", "try again in ", "wait "] {
        let Some(rest) = lower.split(marker).nth(1) else { continue };
        let rest = rest.trim_start();
        let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
        let Ok(value) = digits.parse::<u64>() else { continue };
        let unit = rest[digits.len()..].trim_start();
        let secs = if unit.starts_with("min") {
            value.saturating_mul(60)
        } else {
            value
        };
        // Cap the server hint: an absurd value must not park the
        // watcher for years (epoch changes still interrupt the sleep,
        // but a plain rate limit should recover on its own).
        return Some(Duration::from_secs(secs.min(600)));
    }
    None
}

/// Rate-limit hint carried inside a sync report's per-folder errors.
/// Sync itself returns Ok(report) with the LIMIT text in `errors`;
/// watchers that ignored it reconnected immediately and tripped the
/// limit again. Returns the joined error text + hint so callers can
/// route it into the same backoff as a connection failure.
fn report_rate_limit(report: &SyncReport) -> Option<(String, Duration)> {
    let mut messages: Vec<&str> = report.errors.iter().map(String::as_str).collect();
    for folder in &report.folders {
        messages.extend(folder.errors.iter().map(String::as_str));
    }
    let hint = messages.iter().filter_map(|m| rate_limit_retry_after(m)).max()?;
    Some((messages.join("；"), hint))
}

fn idle_response_triggers_sync(response: &UnsolicitedResponse) -> bool {
    matches!(
        response,
        UnsolicitedResponse::Exists(_)
            | UnsolicitedResponse::Expunge(_)
            | UnsolicitedResponse::Fetch { .. }
            | UnsolicitedResponse::Vanished { .. }
    )
}

/// Backoff resets only after an IDLE wait actually succeeded. Resetting
/// on connect/SELECT would make a server without IDLE (wait fails
/// immediately) reconnect every `BACKOFF_START` forever.
fn backoff_after_idle_wait(wait_succeeded: bool, current: Duration) -> Duration {
    if wait_succeeded {
        BACKOFF_START
    } else {
        current
    }
}

/// Resolve a checked folder to the server's canonical protocol name
/// (modified UTF-7 from LIST) for SELECT; the settings entry may be
/// user-typed UTF-8.
fn canonical_folder_name(defs: &[ServerFolderDef], folder: &str) -> String {
    defs.iter()
        .find(|def| folder_names_equal(&def.name, folder))
        .map(|def| def.name.clone())
        .unwrap_or_else(|| folder.to_string())
}

/// Per-folder watcher state inside [`SyncStatus`].
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FolderSyncStatus {
    pub folder: String,
    /// disabled | connecting | idle | syncing | backoff | polling | error
    pub state: String,
    /// idle | poll
    pub mode: String,
    pub last_sync_at: Option<String>,
    pub last_added: usize,
    pub last_error: Option<String>,
}

/// Snapshot of the watcher / sync state, returned by `GET /api/sync/status`.
/// Flat fields mirror the primary folder for older clients; `folders` is
/// the full per-folder breakdown.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncStatus {
    pub enabled: bool,
    pub state: String,
    pub folder: String,
    pub last_sync_at: Option<String>,
    pub last_added: usize,
    /// Messages changed by the last sync in any way (new, moved,
    /// read/star/label flag reconcile) — lets the UI refresh on
    /// flag-only changes from other clients, not just new mail.
    pub last_changed: usize,
    /// Monotonic cumulative counters since process start. last_added /
    /// last_changed describe only the most recent sync, so a poll-folder
    /// sync landing seconds after an IDLE sync overwrites them with 0
    /// before the UI's 10s status poll can see the new mail. Clients
    /// diff these totals against their baseline instead.
    pub total_added_inbox: u64,
    pub total_changed: u64,
    /// Keyword label-sync support (None = not probed yet).
    pub label_sync_supported: Option<bool>,
    /// Local flag changes still queued for server write-back.
    pub pending_flag_ops: usize,
    /// Currently configured poll interval (seconds): the cadence the
    /// poll loop and IDLE fallback are actually using. Filled from
    /// settings by the server layer; default until then.
    #[serde(rename = "pollIntervalSeconds")]
    pub poll_interval_secs: u32,
    pub last_error: Option<String>,
    pub folders: Vec<FolderSyncStatus>,
}

impl Default for SyncStatus {
    fn default() -> Self {
        Self {
            enabled: false,
            state: "disabled".to_string(),
            folder: String::new(),
            last_sync_at: None,
            last_added: 0,
            last_changed: 0,
            total_added_inbox: 0,
            total_changed: 0,
            label_sync_supported: None,
            pending_flag_ops: 0,
            poll_interval_secs: crate::settings::DEFAULT_POLL_INTERVAL_SECS,
            last_error: None,
            folders: Vec::new(),
        }
    }
}

/// Shared coordination point between watcher threads and manual sync.
pub struct SyncCoordinator {
    status: Mutex<SyncStatus>,
    sync_lock: Mutex<()>,
    /// Last manual sync result, for coalescing duplicate presses
    /// (double-click / two tabs) inside a short window instead of
    /// opening another burst of IMAP sessions.
    last_manual_sync: Mutex<Option<(std::time::Instant, SyncReport)>>,
    generation: AtomicU64,
    epoch: AtomicU64,
    started: AtomicBool,
}

impl Default for SyncCoordinator {
    fn default() -> Self {
        Self::new()
    }
}

impl SyncCoordinator {
    pub fn new() -> Self {
        Self {
            status: Mutex::new(SyncStatus::default()),
            sync_lock: Mutex::new(()),
            last_manual_sync: Mutex::new(None),
            generation: AtomicU64::new(0),
            epoch: AtomicU64::new(0),
            started: AtomicBool::new(false),
        }
    }

    pub fn status(&self) -> SyncStatus {
        lock_unpoison(&self.status).clone()
    }

    /// Bump the generation so watchers reconnect with fresh settings.
    pub fn notify_settings_changed(&self) {
        self.generation.fetch_add(1, Ordering::SeqCst);
    }

    fn generation(&self) -> u64 {
        self.generation.load(Ordering::SeqCst)
    }

    fn epoch(&self) -> u64 {
        self.epoch.load(Ordering::SeqCst)
    }

    fn set_overall(&self, enabled: bool, state: &str, folders: &[String]) {
        let mut status = lock_unpoison(&self.status);
        status.enabled = enabled;
        status.state = state.to_string();
        if let Some(first) = folders.first() {
            status.folder = first.clone();
        }
        // Prune per-folder entries that are no longer checked.
        status
            .folders
            .retain(|f| folders.iter().any(|name| folder_names_equal(name, &f.folder)));
        for (idx, folder) in folders.iter().enumerate() {
            if !status
                .folders
                .iter()
                .any(|f| folder_names_equal(&f.folder, folder))
            {
                status.folders.push(FolderSyncStatus {
                    folder: folder.clone(),
                    state: if enabled { "connecting".to_string() } else { "disabled".to_string() },
                    mode: if idx < MAX_IDLE_FOLDERS { "idle" } else { "poll" }.to_string(),
                    last_sync_at: None,
                    last_added: 0,
                    last_error: None,
                });
            }
        }
        // Keep the checked order.
        status.folders.sort_by_key(|f| {
            folders
                .iter()
                .position(|name| folder_names_equal(name, &f.folder))
                .unwrap_or(usize::MAX)
        });
        for (idx, entry) in status.folders.iter_mut().enumerate() {
            entry.mode = if idx < MAX_IDLE_FOLDERS { "idle" } else { "poll" }.to_string();
            if !enabled {
                entry.state = "disabled".to_string();
            }
        }
    }

    fn set_folder_state(&self, folder: &str, state: &str) {
        let mut status = lock_unpoison(&self.status);
        if let Some(entry) = status
            .folders
            .iter_mut()
            .find(|f| folder_names_equal(&f.folder, folder))
        {
            entry.state = state.to_string();
        }
        // Aggregate: syncing wins, then idle/connecting, then backoff.
        if status.enabled {
            status.state = if status.folders.iter().any(|f| f.state == "syncing") {
                "syncing".to_string()
            } else if status
                .folders
                .iter()
                .any(|f| matches!(f.state.as_str(), "idle" | "polling"))
            {
                "idle".to_string()
            } else if status.folders.iter().any(|f| f.state == "connecting") {
                "connecting".to_string()
            } else if status.folders.iter().any(|f| f.state == "backoff") {
                "backoff".to_string()
            } else {
                status.state.clone()
            };
        }
    }

    fn record_report(&self, report: &SyncReport) {
        let mut status = lock_unpoison(&self.status);
        status.last_sync_at = Some(Utc::now().to_rfc3339());
        status.last_added = report.added;
        status.last_changed = report.added
            + report.updated
            + report.flags_changed
            + report.folders.iter().map(|f| f.reconciled).sum::<usize>();
        status.total_changed += status.last_changed as u64;
        status.total_added_inbox += report
            .folders
            .iter()
            .filter(|f| f.local_folder == "inbox")
            .map(|f| f.added as u64)
            .sum::<u64>();
        if report.label_sync_supported.is_some() {
            status.label_sync_supported = report.label_sync_supported;
        }
        if report.errors.is_empty() {
            status.last_error = None;
        } else {
            status.last_error = Some(report.errors.join("；"));
        }
        for folder_report in &report.folders {
            if let Some(entry) = status
                .folders
                .iter_mut()
                .find(|f| folder_names_equal(&f.folder, &folder_report.folder))
            {
                entry.last_sync_at = Some(Utc::now().to_rfc3339());
                entry.last_added = folder_report.added;
                entry.last_error = if folder_report.errors.is_empty() {
                    None
                } else {
                    Some(folder_report.errors.join("；"))
                };
            }
        }
    }

    fn record_error(&self, folder: Option<&str>, message: &str) {
        let mut status = lock_unpoison(&self.status);
        status.last_error = Some(message.to_string());
        if let Some(folder) = folder {
            if let Some(entry) = status
                .folders
                .iter_mut()
                .find(|f| folder_names_equal(&f.folder, folder))
            {
                entry.last_error = Some(message.to_string());
            }
        }
    }

    /// Manual sync (all checked folders): waits for in-flight syncs.
    pub fn run_sync_blocking(
        &self,
        store: &Store,
        settings: &AccountSettings,
    ) -> Result<SyncReport, String> {
        let _guard = lock_unpoison(&self.sync_lock);
        self.run_sync_locked(store, settings, None)
    }

    /// Manual sync that re-reads the settings AFTER taking the sync
    /// lock: a settings snapshot captured before waiting for the lock
    /// may name the previous account if the user switched accounts in
    /// the meantime, and syncing that old account into the vault is
    /// exactly what must not happen. Validation errors are prefixed
    /// with `未設定：` so callers can map them to HTTP 400.
    pub fn run_sync_current_blocking(
        &self,
        store: &Store,
    ) -> Result<SyncReport, String> {
        let _guard = lock_unpoison(&self.sync_lock);
        // Coalesce duplicate manual syncs within 2s of the previous
        // one finishing (double-click, two tabs, impatient re-press):
        // return the just-computed report instead of another IMAP
        // session burst that can trip server rate limits. Only a
        // successful, error-free report is reused, and only inside
        // the window, so a deliberate later sync always runs.
        if let Some((finished, report)) = lock_unpoison(&self.last_manual_sync).as_ref() {
            if finished.elapsed() < Duration::from_secs(2) && report.errors.is_empty() {
                return Ok(report.clone());
            }
        }
        let settings = store.settings();
        if !settings.imap_configured() {
            return Err("未設定：尚未設定 IMAP 收信伺服器，請先到「帳號與 IMAP/SMTP 設定」填寫".to_string());
        }
        if !settings.credential_ready() {
            return Err(format!("未設定：{}", settings.credential_missing_message()));
        }
        let result = self.run_sync_locked(store, &settings, None);
        if let Ok(report) = &result {
            *lock_unpoison(&self.last_manual_sync) =
                Some((std::time::Instant::now(), report.clone()));
        }
        result
    }

    /// Sync specific folders, waiting for in-flight syncs (folder create /
    /// move-to-folder follow-up sync).
    pub fn run_sync_folders_blocking(
        &self,
        store: &Store,
        settings: &AccountSettings,
        folders: &[String],
    ) -> Result<SyncReport, String> {
        let _guard = lock_unpoison(&self.sync_lock);
        self.run_sync_locked(store, settings, Some(folders))
    }

    /// Like `run_sync_folders_blocking`, but the folder list belongs to
    /// `expected_account_key`: if the account changed while waiting for
    /// the lock, refuse instead of syncing the old account's folder
    /// names against the new account's server.
    pub fn run_sync_folders_if_current_blocking(
        &self,
        store: &Store,
        expected_account_key: &str,
        folders: &[String],
    ) -> Result<SyncReport, String> {
        let _guard = lock_unpoison(&self.sync_lock);
        let settings = store.settings();
        if settings.account_key() != expected_account_key {
            return Err(
                "帳號設定已變更（可能已切換帳號），本次同步未執行，請重新整理後再試".to_string(),
            );
        }
        self.run_sync_locked(store, &settings, Some(folders))
    }

    /// Run a server folder operation (CREATE/RENAME/DELETE/move) under the
    /// sync lock so a watcher sync cannot reconcile against a half-moved
    /// folder tree.
    pub fn run_exclusive_blocking<T, F: FnOnce() -> T>(&self, f: F) -> T {
        let _guard = lock_unpoison(&self.sync_lock);
        f()
    }

    /// Watcher-triggered sync of specific folders; `None` when another sync
    /// is already running (caller retries on the next wake-up).
    fn try_run_sync_folders(
        &self,
        store: &Store,
        settings: &AccountSettings,
        folders: &[String],
    ) -> Option<Result<SyncReport, String>> {
        let _guard = try_lock_unpoison(&self.sync_lock)?;
        Some(self.run_sync_locked(store, settings, Some(folders)))
    }

    fn run_sync_locked(
        &self,
        store: &Store,
        settings: &AccountSettings,
        only: Option<&[String]>,
    ) -> Result<SyncReport, String> {
        let targets: Vec<String> = match only {
            Some(folders) => folders.to_vec(),
            None => settings.sync_folders(),
        };
        for folder in &targets {
            self.set_folder_state(folder, "syncing");
        }
        let result = catch_sync_panic(|| match only {
            Some(folders) => sync_folders(store, settings, Some(folders)),
            None => sync_mailbox(store, settings),
        });
        match &result {
            Ok(report) => {
                self.record_report(report);
                for folder in &targets {
                    self.set_folder_state(folder, "idle");
                }
            }
            Err(message) => {
                self.record_error(targets.first().map(|s| s.as_str()), message);
                for folder in &targets {
                    self.set_folder_state(folder, "backoff");
                }
            }
        }
        result
    }

    /// Start the supervisor thread (idempotent; later calls are no-ops).
    pub fn start(self: &Arc<Self>, store: Arc<Store>) {
        if self.started.swap(true, Ordering::SeqCst) {
            return;
        }
        let coordinator = self.clone();
        if std::thread::Builder::new()
            .name("webmaila-imap-supervisor".to_string())
            .spawn(move || supervisor_loop(&coordinator, &store))
            .is_err()
        {
            // Allow a later start() to retry instead of wedging forever.
            self.started.store(false, Ordering::SeqCst);
            self.record_error(None, "無法啟動 IMAP 同步監督執行緒");
        }
    }
}

/// The subset of settings that decides where/how watchers connect.
/// The poll interval is excluded on purpose: loops re-read it live,
/// so changing it never respawns watchers or drops IDLE sessions.
#[derive(Clone, PartialEq, Eq)]
struct WatchKey {
    auto_sync: bool,
    host: String,
    port: u16,
    security: String,
    folders: Vec<String>,
    username: String,
    password: String,
    auth_mode: String,
    microsoft_client_id: String,
    credential_ready: bool,
    sync_limit: u32,
}

impl std::fmt::Debug for WatchKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WatchKey")
            .field("auto_sync", &self.auto_sync)
            .field("host", &self.host)
            .field("port", &self.port)
            .field("security", &self.security)
            .field("folders", &self.folders)
            .field("username", &self.username)
            .field("password", &"<redacted>")
            .field("auth_mode", &self.auth_mode)
            .field("credential_ready", &self.credential_ready)
            .field("sync_limit", &self.sync_limit)
            .finish()
    }
}

impl From<&AccountSettings> for WatchKey {
    fn from(s: &AccountSettings) -> Self {
        Self {
            auto_sync: s.auto_sync,
            host: s.imap_host.trim().to_string(),
            port: s.imap_port,
            security: s.imap_security.clone(),
            folders: s.sync_folders(),
            username: s.login_username(),
            password: s.password.clone(),
            auth_mode: s.auth_mode.clone(),
            microsoft_client_id: s.microsoft_client_id.clone(),
            credential_ready: s.credential_ready(),
            sync_limit: s.sync_limit,
        }
    }
}

/// Whether a settings save changes anything watchers connect with.
/// The settings API uses this to decide whether to bump the watcher
/// generation: poll-interval / display-name / remote-image saves must
/// not tear down IDLE connections (the loops re-read those live),
/// while host/credential/folder changes reconnect immediately.
pub fn watch_relevant_change(before: &AccountSettings, after: &AccountSettings) -> bool {
    WatchKey::from(before) != WatchKey::from(after)
}

/// True when the settings a watcher session started with are still the
/// stored settings. The supervisor debounces respawns for 2s after a
/// settings change; without this check a watcher waking in that window
/// would sync the OLD account (old host/password/folders) into the
/// vault after the user already switched accounts.
fn settings_still_current(session_settings: &AccountSettings, store: &Store) -> bool {
    WatchKey::from(session_settings) == WatchKey::from(&store.settings())
}

/// Run a sync/session step converting a panic into a plain error.
/// A panic in mail parsing (e.g. a slicing bug on attacker-controlled
/// HTML) must not kill the watcher thread or wedge the status at
/// "syncing" forever: callers record the error, mark backoff and the
/// normal retry machinery takes over. The panic payload is not
/// surfaced (it may embed mail content); the panic hook still logs it.
fn catch_sync_panic<T>(step: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    match catch_unwind(AssertUnwindSafe(step)) {
        Ok(result) => result,
        Err(_) => Err(
            "同步時發生內部錯誤（已攔截），將自動重試；若持續發生請重新啟動 WebMailA 並查看日誌"
                .to_string(),
        ),
    }
}

fn next_backoff(current: Duration) -> Duration {
    (current * 2).min(BACKOFF_MAX)
}

fn supervisor_loop(coordinator: &Arc<SyncCoordinator>, store: &Arc<Store>) {
    let mut current: Option<(WatchKey, u64)> = None;
    // Cache: only recompute the watch key (settings clone + folder
    // dedupe) when the generation or persisted settings actually change,
    // not every second.
    let mut seen_stamp: Option<(u64, u64)> = None;
    loop {
        let generation = coordinator.generation();
        let stamp = (generation, store.settings_version());
        if current.is_some() && seen_stamp == Some(stamp) {
            std::thread::sleep(Duration::from_secs(1));
            continue;
        }
        seen_stamp = Some(stamp);
        let settings = store.settings();
        let key = WatchKey::from(&settings);
        let changed = current
            .as_ref()
            .map(|(k, g)| k != &key || *g != generation)
            .unwrap_or(true);
        if changed {
            // Debounce: rapid folder operations bump the generation and
            // change the folder list several times in a row. Respawning
            // every watcher per operation opens a burst of IMAP sessions
            // that trips server rate limits, so wait until the watch key
            // is stable before respawning (initial start is immediate).
            if current.is_some() {
                std::thread::sleep(Duration::from_secs(2));
                let settings2 = store.settings();
                if WatchKey::from(&settings2) != key || coordinator.generation() != generation {
                    continue;
                }
            }
            current = Some((key.clone(), generation));
            let epoch = coordinator.epoch.fetch_add(1, Ordering::SeqCst) + 1;
            let enabled =
                settings.auto_sync && settings.imap_configured() && settings.credential_ready();
            coordinator.set_overall(enabled, if enabled { "connecting" } else { "disabled" }, &key.folders);
            if enabled {
                let (idle_folders, poll_folders) = split_watch_folders(&key.folders);
                for folder in idle_folders {
                    let coordinator = coordinator.clone();
                    let store = store.clone();
                    std::thread::Builder::new()
                        .name(format!("webmaila-idle-{folder}"))
                        .spawn(move || idle_folder_loop(&coordinator, &store, &folder, epoch))
                        .ok();
                }
                if !poll_folders.is_empty() {
                    let coordinator = coordinator.clone();
                    let store = store.clone();
                    std::thread::Builder::new()
                        .name("webmaila-imap-poll".to_string())
                        .spawn(move || poll_loop(&coordinator, &store, &poll_folders, epoch))
                        .ok();
                }
            }
        }
        std::thread::sleep(Duration::from_secs(1));
    }
}

/// First MAX_IDLE_FOLDERS get IDLE connections; the rest are polled.
fn split_watch_folders(folders: &[String]) -> (Vec<String>, Vec<String>) {
    let idle = folders.iter().take(MAX_IDLE_FOLDERS).cloned().collect();
    let poll = folders.iter().skip(MAX_IDLE_FOLDERS).cloned().collect();
    (idle, poll)
}

fn poll_loop(coordinator: &SyncCoordinator, store: &Store, folders: &[String], epoch: u64) {
    // Catch up once, then on the poll cadence. When another sync holds
    // the lock, retry after a short delay instead of a full interval.
    // Cadence waits re-read the configured interval while sleeping, so
    // saving a new interval applies without respawning this thread.
    let mut delay = Duration::ZERO;
    let mut delay_floor = Duration::ZERO;
    let mut delay_is_cadence = false;
    loop {
        if !sleep_until_poll_due(
            coordinator,
            store,
            epoch,
            delay,
            delay_floor,
            delay_is_cadence,
        ) {
            return;
        }
        let settings = store.settings();
        let checked = settings.sync_folders();
        if !settings.auto_sync
            || !settings.imap_configured()
            || folders.iter().any(|folder| {
                !checked
                    .iter()
                    .any(|checked| folder_names_equal(checked, folder))
            })
        {
            return;
        }
        for folder in folders {
            coordinator.set_folder_state(folder, "polling");
        }
        (delay, delay_floor, delay_is_cadence) =
            match coordinator.try_run_sync_folders(store, &settings, folders) {
                Some(Ok(report)) => {
                    for folder in folders {
                        coordinator.set_folder_state(folder, "polling");
                    }
                    // A LIMIT hint inside the report errors stretches the
                    // next poll past the server's retry window (the hint
                    // stays as a floor even if the interval is shortened
                    // mid-wait).
                    match report_rate_limit(&report) {
                        Some((_, hint)) => {
                            (hint.max(settings.poll_interval()), hint, true)
                        }
                        None => (settings.poll_interval(), Duration::ZERO, true),
                    }
                }
                Some(Err(message)) => {
                    coordinator.record_error(folders.first().map(|s| s.as_str()), &message);
                    for folder in folders {
                        coordinator.set_folder_state(folder, "backoff");
                    }
                    (settings.poll_interval(), Duration::ZERO, true)
                }
                None => (POLL_LOCK_RETRY, Duration::ZERO, false),
            };
    }
}

fn idle_folder_loop(coordinator: &SyncCoordinator, store: &Store, folder: &str, epoch: u64) {
    let mut backoff = BACKOFF_START;
    // Error-log throttle: a server that stays down for days must not
    // grow the launcher's err log without bound. Identical consecutive
    // errors are logged once, then summarized every 20 repeats.
    let mut last_logged_error: Option<String> = None;
    let mut suppressed_errors: u32 = 0;
    loop {
        if coordinator.epoch() != epoch {
            return;
        }
        let settings = store.settings();
        coordinator.set_folder_state(folder, "connecting");
        match catch_sync_panic(|| {
            run_idle_session(coordinator, store, &settings, folder, epoch, &mut backoff)
        }) {
            Ok(()) => return, // epoch changed
            Err(message) if idle_error_is_folder_list_notice_for(&message, Some(folder)) => {
                // Folder created/renamed/deleted somewhere: the wait was
                // interrupted by a LIST notice. Reconnect right away (the
                // new session catch-up syncs) instead of backing off and
                // flashing an error state after every folder operation.
                if coordinator.epoch() != epoch {
                    return;
                }
                backoff = BACKOFF_START;
                coordinator.set_folder_state(folder, "connecting");
                // Every watcher gets the LIST notice at once; stagger the
                // reconnects (per-folder deterministic jitter) so rapid
                // folder operations do not open 5 sessions in the same
                // instant and trip server rate limits.
                let jitter_ms = 500
                    + (folder.bytes().fold(0u64, |acc, b| acc.wrapping_add(b as u64)) % 5) * 500;
                let mut slept = Duration::ZERO;
                let delay = Duration::from_millis(jitter_ms);
                while slept < delay {
                    if coordinator.epoch() != epoch {
                        return;
                    }
                    std::thread::sleep(Duration::from_millis(100));
                    slept += Duration::from_millis(100);
                }
            }
            Err(message) => {
                if coordinator.epoch() != epoch {
                    return;
                }
                coordinator.record_error(Some(folder), &message);
                coordinator.set_folder_state(folder, "backoff");
                if last_logged_error.as_deref() == Some(message.as_str()) {
                    suppressed_errors += 1;
                    if suppressed_errors % 20 == 0 {
                        eprintln!(
                            "[webmaila] IMAP IDLE（{folder}）相同連線失敗已連續 {suppressed_errors} 次（仍在退避重連）：{message}"
                        );
                    }
                } else {
                    last_logged_error = Some(message.clone());
                    suppressed_errors = 0;
                    eprintln!(
                        "[webmaila] IMAP IDLE（{folder}）連線失敗，{} 秒後重連：{message}",
                        backoff.as_secs()
                    );
                }
                let wait = rate_limit_retry_after(&message)
                    .map(|retry| retry.max(backoff))
                    .unwrap_or(backoff);
                let mut slept = Duration::ZERO;
                while slept < wait {
                    if coordinator.epoch() != epoch {
                        return;
                    }
                    std::thread::sleep(Duration::from_millis(500));
                    slept += Duration::from_millis(500);
                }
                backoff = next_backoff(backoff);
            }
        }
    }
}

fn run_idle_session(
    coordinator: &SyncCoordinator,
    store: &Store,
    settings: &AccountSettings,
    folder: &str,
    epoch: u64,
    backoff: &mut Duration,
) -> Result<(), String> {
    if !settings_still_current(settings, store) {
        return Ok(());
    }
    // Catch up on mail that arrived while offline / disabled.
    let folders = vec![folder.to_string()];
    let mut pending_sync = false;
    match coordinator.try_run_sync_folders(store, settings, &folders) {
        Some(Ok(report)) => {
            if let Some((message, _)) = report_rate_limit(&report) {
                return Err(message);
            }
        }
        Some(Err(message)) => return Err(message),
        None => pending_sync = true,
    }
    if coordinator.epoch() != epoch || !settings_still_current(settings, store) {
        return Ok(());
    }

    let mut session = connect_imap(settings)?;
    // SELECT with the server's canonical (wire) name when known; the
    // checked entry may be user-typed UTF-8.
    let select_folder = canonical_folder_name(&store.server_folders(), folder);
    session
        .select(&select_folder)
        .map_err(|e| format!("無法開啟 IMAP 資料夾「{folder}」：{e}"))?;

    // Server without IDLE: degrade to polling on the poll cadence
    // instead of reconnecting on the (much shorter) error backoff.
    let idle_supported = session
        .capabilities()
        .map(|caps| {
            caps.iter()
                .any(|cap| format!("{cap:?}").to_ascii_uppercase().contains("IDLE"))
        })
        .unwrap_or(true);
    if !idle_supported {
        let _ = session.logout();
        coordinator.set_folder_state(folder, "polling");
        let (mut delay, mut delay_floor, mut delay_is_cadence) = if pending_sync {
            (POLL_LOCK_RETRY, Duration::ZERO, false)
        } else {
            (settings.poll_interval(), Duration::ZERO, true)
        };
        loop {
            if !sleep_until_poll_due(
                coordinator,
                store,
                epoch,
                delay,
                delay_floor,
                delay_is_cadence,
            ) {
                return Ok(());
            }
            let settings = store.settings();
            if !settings.auto_sync
                || !settings
                    .sync_folders()
                    .iter()
                    .any(|checked| folder_names_equal(checked, folder))
            {
                return Ok(());
            }
            (delay, delay_floor, delay_is_cadence) =
                match coordinator.try_run_sync_folders(store, &settings, &folders) {
                    Some(Ok(report)) => {
                        coordinator.set_folder_state(folder, "polling");
                        match report_rate_limit(&report) {
                            Some((_, hint)) => {
                                (hint.max(settings.poll_interval()), hint, true)
                            }
                            None => (settings.poll_interval(), Duration::ZERO, true),
                        }
                    }
                    Some(Err(message)) => return Err(message),
                    None => (POLL_LOCK_RETRY, Duration::ZERO, false),
                };
        }
    }

    coordinator.set_folder_state(folder, "idle");
    let mut last_sync_at = Instant::now();
    loop {
        if coordinator.epoch() != epoch {
            let _ = session.logout();
            return Ok(());
        }
        if pending_sync {
            if !settings_still_current(settings, store) {
                let _ = session.logout();
                return Ok(());
            }
            match coordinator.try_run_sync_folders(store, settings, &folders) {
                Some(Ok(report)) => {
                    if let Some((message, _)) = report_rate_limit(&report) {
                        let _ = session.logout();
                        return Err(message);
                    }
                    pending_sync = false;
                    last_sync_at = Instant::now();
                    coordinator.set_folder_state(folder, "idle");
                }
                Some(Err(message)) => {
                    let _ = session.logout();
                    return Err(message);
                }
                None => {}
            }
            if coordinator.epoch() != epoch {
                let _ = session.logout();
                return Ok(());
            }
        }

        let outcome = {
            let mut handle = session.idle();
            handle.timeout(IDLE_WAKE_INTERVAL);
            handle.keepalive(false);
            // Continue waiting (true) for anything that is not a
            // mailbox-content change; stop (false) to sync on
            // EXISTS/EXPUNGE/FETCH.
            let wait = catch_unwind(AssertUnwindSafe(|| {
                handle.wait_while(|response| !idle_response_triggers_sync(&response))
            }));
            match wait {
                Ok(Ok(outcome)) => outcome,
                Ok(Err(e)) => {
                    drop(handle);
                    return Err(format!("IMAP IDLE 等待失敗（{folder}）：{e}"));
                }
                Err(_) => {
                    drop(handle);
                    return Err("伺服器可能不支援 IMAP IDLE，將改以定期重連同步".to_string());
                }
            }
        };
        // The wait itself succeeded: only now may backoff reset, so a
        // server where IDLE fails immediately backs off instead of
        // reconnecting every few seconds.
        *backoff = backoff_after_idle_wait(true, *backoff);

        match outcome {
            WaitOutcome::MailboxChanged => {
                if !settings_still_current(settings, store) {
                    let _ = session.logout();
                    return Ok(());
                }
                match coordinator.try_run_sync_folders(store, settings, &folders) {
                    Some(Ok(report)) => {
                        if let Some((message, _)) = report_rate_limit(&report) {
                            let _ = session.logout();
                            return Err(message);
                        }
                        last_sync_at = Instant::now();
                        coordinator.set_folder_state(folder, "idle");
                    }
                    Some(Err(message)) => {
                        let _ = session.logout();
                        return Err(message);
                    }
                    None => pending_sync = true,
                }
            }
            WaitOutcome::TimedOut => {
                coordinator.set_folder_state(folder, "idle");
                // Fallback catch-up: servers that never push EXISTS
                // for this folder (Outlook Junk classification) would
                // otherwise leave it stale until a manual sync.
                if idle_fallback_due(last_sync_at.elapsed(), store.settings().poll_interval()) {
                    if !settings_still_current(settings, store) {
                        let _ = session.logout();
                        return Ok(());
                    }
                    match coordinator.try_run_sync_folders(store, settings, &folders) {
                        Some(Ok(report)) => {
                            if let Some((message, _)) = report_rate_limit(&report) {
                                let _ = session.logout();
                                return Err(message);
                            }
                            last_sync_at = Instant::now();
                            coordinator.set_folder_state(folder, "idle");
                        }
                        Some(Err(message)) => {
                            let _ = session.logout();
                            return Err(message);
                        }
                        // Another sync holds the lock; retry next wake
                        // via the pending path instead of waiting a
                        // whole fallback interval.
                        None => pending_sync = true,
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings() -> AccountSettings {
        let mut s = AccountSettings::default();
        s.email = "ming@example.com".to_string();
        s.username = "ming@example.com".to_string();
        s.password = "secret".to_string();
        s.imap_host = "imap.example.com".to_string();
        s
    }

    #[test]
    fn backoff_doubles_and_caps_at_five_minutes() {
        let mut backoff = BACKOFF_START;
        let mut seen = Vec::new();
        for _ in 0..8 {
            seen.push(backoff.as_secs());
            backoff = next_backoff(backoff);
        }
        assert_eq!(seen, vec![5, 10, 20, 40, 80, 160, 300, 300]);
    }

    #[test]
    fn idle_fallback_due_after_configured_poll_interval() {
        for secs in [30, 120, 600] {
            let interval = Duration::from_secs(secs);
            assert!(!idle_fallback_due(Duration::ZERO, interval));
            assert!(!idle_fallback_due(interval - Duration::from_secs(1), interval));
            assert!(idle_fallback_due(interval, interval));
            assert!(idle_fallback_due(interval * 2, interval));
        }
        // Shortening the setting makes a long-idle folder due at once;
        // lengthening defers it (the check re-reads settings each wake).
        let elapsed = Duration::from_secs(90);
        assert!(idle_fallback_due(elapsed, Duration::from_secs(30)));
        assert!(!idle_fallback_due(elapsed, Duration::from_secs(600)));
    }

    #[test]
    fn poll_delay_follows_current_interval_with_rate_limit_floor() {
        let base = Duration::from_secs(120);
        // Cadence wait tracks the newly saved interval both ways.
        assert_eq!(
            effective_poll_delay(base, Duration::ZERO, true, Duration::from_secs(30)),
            Duration::from_secs(30)
        );
        assert_eq!(
            effective_poll_delay(base, Duration::ZERO, true, Duration::from_secs(600)),
            Duration::from_secs(600)
        );
        // A rate-limit hint is a floor: shortening the interval must
        // not poll inside the server's retry window.
        assert_eq!(
            effective_poll_delay(
                Duration::from_secs(300),
                Duration::from_secs(300),
                true,
                Duration::from_secs(30)
            ),
            Duration::from_secs(300)
        );
        // Lock-retry waits are fixed regardless of the setting.
        assert_eq!(
            effective_poll_delay(
                POLL_LOCK_RETRY,
                Duration::ZERO,
                false,
                Duration::from_secs(600)
            ),
            POLL_LOCK_RETRY
        );
    }

    #[test]
    fn rate_limit_retry_hint_is_parsed() {
        assert_eq!(
            rate_limit_retry_after("No Response: [LIMIT] Too many requests, retry in 17 seconds"),
            Some(Duration::from_secs(17))
        );
        assert_eq!(rate_limit_retry_after("connection refused"), None);
        assert_eq!(rate_limit_retry_after("[LIMIT] slow down"), None);
        // Other server phrasings / cases / units.
        assert_eq!(
            rate_limit_retry_after("NO [LIMIT] Too many connections, retry after 60 seconds"),
            Some(Duration::from_secs(60))
        );
        assert_eq!(
            rate_limit_retry_after("[limit] RETRY IN 5 SECONDS"),
            Some(Duration::from_secs(5))
        );
        assert_eq!(
            rate_limit_retry_after("[LIMIT] try again in 2 minutes"),
            Some(Duration::from_secs(120))
        );
        assert_eq!(
            rate_limit_retry_after("Rate limit exceeded, wait 30s"),
            Some(Duration::from_secs(30))
        );
    }

    #[test]
    fn backoff_resets_only_after_successful_idle_wait() {
        let grown = Duration::from_secs(80);
        assert_eq!(backoff_after_idle_wait(true, grown), BACKOFF_START);
        assert_eq!(backoff_after_idle_wait(false, grown), grown);
    }

    #[test]
    fn idle_list_notice_is_benign() {
        assert!(idle_error_is_folder_list_notice_for(
            "IMAP IDLE 等待失敗（INBOX）：Unexpected Response: MailboxData(List { name: \"X\" })",
            Some("INBOX")
        ));
        assert!(!idle_error_is_folder_list_notice_for(
            "IMAP IDLE 等待失敗（INBOX）：Connection Lost",
            Some("INBOX")
        ));
        // A folder named like the notice must not spoof the classification.
        assert!(!idle_error_is_folder_list_notice_for(
            "IMAP IDLE 等待失敗（MailboxData(List）：Connection Lost",
            Some("MailboxData(List")
        ));
    }

    #[test]
    fn idle_callback_only_triggers_on_mailbox_changes() {
        assert!(idle_response_triggers_sync(&UnsolicitedResponse::Exists(3)));
        assert!(idle_response_triggers_sync(&UnsolicitedResponse::Expunge(2)));
        assert!(idle_response_triggers_sync(&UnsolicitedResponse::Fetch {
            id: 1,
            attributes: Vec::new(),
        }));
        assert!(!idle_response_triggers_sync(&UnsolicitedResponse::Recent(1)));
        assert!(!idle_response_triggers_sync(&UnsolicitedResponse::Flags(
            Vec::new()
        )));
    }

    #[test]
    fn poisoned_lock_recovers() {
        let mutex = Mutex::new(41u32);
        let _ = catch_unwind(AssertUnwindSafe(|| {
            let _guard = mutex.lock().unwrap();
            panic!("poison the lock");
        }));
        assert_eq!(*lock_unpoison(&mutex), 41);
        *lock_unpoison(&mutex) = 42;
        assert_eq!(*try_lock_unpoison(&mutex).unwrap(), 42);
        // Genuinely held lock still reports WouldBlock as None.
        let _held = lock_unpoison(&mutex);
        assert!(try_lock_unpoison(&mutex).is_none());
    }

    #[test]
    fn canonical_folder_name_resolves_wire_name() {
        let defs = vec![ServerFolderDef {
            name: "&XAhoSA-".to_string(),
            display_name: "專案".to_string(),
            delimiter: Some("/".to_string()),
            special_use: None,
            special_use_from_attributes: false,
            local_id: "imap:專案".to_string(),
            selectable: true,
        }];
        assert_eq!(canonical_folder_name(&defs, "專案"), "&XAhoSA-");
        assert_eq!(canonical_folder_name(&defs, "INBOX"), "INBOX");
        // Case-variant custom folder is a different folder.
        assert_eq!(canonical_folder_name(&defs, "foo"), "foo");
    }

    #[test]
    fn watch_key_changes_with_connection_settings() {
        let base = settings();
        let base_key = WatchKey::from(&base);
        assert_eq!(base_key, WatchKey::from(&base.clone()));

        let mut changed = base.clone();
        changed.auto_sync = false;
        assert_ne!(base_key, WatchKey::from(&changed));

        let mut changed = base.clone();
        changed.password = "other".to_string();
        assert_ne!(base_key, WatchKey::from(&changed));

        let mut changed = base.clone();
        changed.imap_folders = vec!["INBOX".to_string(), "Sent Items".to_string()];
        assert_ne!(base_key, WatchKey::from(&changed));

        // OAuth token rotation must not drop IDLE connections, but
        // losing the grant (disconnect/relogin) must.
        let mut oauth = base.clone();
        oauth.auth_mode = "microsoftOAuth2".to_string();
        oauth.microsoft_client_id = "client-1".to_string();
        oauth.microsoft_refresh_token = "refresh-1".to_string();
        let oauth_key = WatchKey::from(&oauth);
        let mut rotated = oauth.clone();
        rotated.microsoft_refresh_token = "refresh-2".to_string();
        rotated.microsoft_access_token = "access-2".to_string();
        assert_eq!(oauth_key, WatchKey::from(&rotated));
        let mut revoked = oauth.clone();
        revoked.microsoft_needs_relogin = true;
        assert_ne!(oauth_key, WatchKey::from(&revoked));

        // Display-name-only changes must not drop IDLE connections.
        let mut changed = base.clone();
        changed.name = "New Name".to_string();
        assert_eq!(base_key, WatchKey::from(&changed));
        assert!(!watch_relevant_change(&base, &changed));

        // Poll-interval changes apply live in the loops; they must
        // not respawn watchers either.
        let mut changed = base.clone();
        changed.poll_interval_secs = 30;
        assert_eq!(base_key, WatchKey::from(&changed));
        assert!(!watch_relevant_change(&base, &changed));
        let mut changed = base.clone();
        changed.imap_host = "imap.other.example".to_string();
        assert!(watch_relevant_change(&base, &changed));
    }

    #[test]
    fn auto_sync_defaults_on_for_legacy_settings_json() {
        let legacy = r#"{"name":"Ming","email":"ming@example.com","imapHost":"imap.example.com"}"#;
        let parsed: AccountSettings = serde_json::from_str(legacy).unwrap();
        assert!(parsed.auto_sync);
        // Legacy single-folder settings sync just that folder.
        assert_eq!(parsed.sync_folders(), vec!["INBOX".to_string()]);

        let update: crate::settings::SettingsUpdate =
            serde_json::from_str(r#"{"email":"ming@example.com"}"#).unwrap();
        assert_eq!(update.auto_sync, None);
    }

    #[test]
    fn idle_cap_splits_poll_folders() {
        let folders: Vec<String> = (0..8).map(|i| format!("Folder{i}")).collect();
        let (idle, poll) = split_watch_folders(&folders);
        assert_eq!(idle.len(), MAX_IDLE_FOLDERS);
        assert_eq!(poll.len(), 3);
        assert_eq!(poll[0], "Folder5");
    }

    #[test]
    fn coordinator_status_and_generation() {
        let coordinator = SyncCoordinator::new();
        let status = coordinator.status();
        assert!(!status.enabled);
        assert_eq!(status.state, "disabled");
        assert!(status.last_sync_at.is_none());

        let before = coordinator.generation();
        coordinator.notify_settings_changed();
        assert_eq!(coordinator.generation(), before + 1);

        coordinator.set_overall(
            true,
            "connecting",
            &["INBOX".to_string(), "Sent Items".to_string()],
        );
        coordinator.set_folder_state("INBOX", "idle");
        let status = coordinator.status();
        assert!(status.enabled);
        assert_eq!(status.folder, "INBOX");
        assert_eq!(status.folders.len(), 2);
        assert_eq!(status.folders[0].state, "idle");
        assert_eq!(status.folders[0].mode, "idle");
    }

    #[test]
    fn sync_panic_becomes_retryable_error_not_wedged_syncing() {
        // A panicking sync step surfaces as Err (recorded + backoff by
        // run_sync_locked / idle_folder_loop), never as a dead thread
        // or a status stuck at "syncing".
        let result: Result<(), String> = catch_sync_panic(|| panic!("boom"));
        let message = result.unwrap_err();
        assert!(message.contains("內部錯誤"), "{message}");
        // Normal results pass through untouched.
        assert_eq!(catch_sync_panic(|| Ok(42)), Ok(42));
        assert_eq!(
            catch_sync_panic(|| Err::<(), _>("nope".to_string())),
            Err("nope".to_string())
        );
        // The coordinator state machine leaves "syncing" on error.
        let coordinator = SyncCoordinator::new();
        coordinator.set_overall(true, "connecting", &["INBOX".to_string()]);
        coordinator.set_folder_state("INBOX", "syncing");
        coordinator.record_error(Some("INBOX"), &message);
        coordinator.set_folder_state("INBOX", "backoff");
        let status = coordinator.status();
        assert_eq!(status.folders[0].state, "backoff");
        assert_eq!(status.state, "backoff");
        assert!(status.last_error.is_some());
    }

    #[test]
    fn rate_limit_hint_is_capped() {
        assert_eq!(
            rate_limit_retry_after("[LIMIT] retry in 999999999 seconds"),
            Some(Duration::from_secs(600))
        );
    }

}
