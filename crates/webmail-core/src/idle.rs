//! IMAP IDLE watcher: keeps a long-lived IMAP connection in IDLE state and runs the
//! regular mailbox sync whenever the server reports a change, so new mail lands in the
//! Markdown vault within seconds instead of waiting for a manual sync.
//!
//! Design notes:
//! - One background thread per process, started by the server layer (`build_router`),
//!   so both the standalone web server and the Tauri desktop backend get push sync.
//! - The IDLE wait uses a short read timeout (keepalive disabled) so the thread wakes
//!   up periodically and can notice settings changes (account / host / folder /
//!   password / autoSync toggle) without needing to interrupt a blocked socket read.
//!   Each wake-up that times out simply re-issues IDLE, which also satisfies the
//!   RFC 2177 advice to refresh IDLE at least every 29 minutes.
//! - Syncs triggered here and manual `POST /api/sync` share one mutex through
//!   [`SyncCoordinator`]: manual sync waits its turn, IDLE-triggered sync skips and
//!   retries on the next wake-up if a sync is already running.
//! - Connection / login failures retry with exponential backoff (5s doubling to a
//!   5-minute cap). If a server does not support IDLE, the wait fails (or the imap
//!   crate panics on the tagged NO response, which we catch) and the reconnect loop
//!   degrades to periodic polling via the initial sync on each reconnect.

use crate::mailio::{connect_imap, sync_mailbox, SyncReport};
use crate::settings::AccountSettings;
use crate::store::Store;
use chrono::Utc;
use imap::extensions::idle::{stop_on_any, WaitOutcome};
use serde::Serialize;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// How long one IDLE wait blocks before waking to re-check settings / pending syncs.
const IDLE_WAKE_INTERVAL: Duration = Duration::from_secs(5);
/// Poll cadence while disabled or unconfigured.
const DISABLED_POLL_INTERVAL: Duration = Duration::from_secs(2);
const BACKOFF_START: Duration = Duration::from_secs(5);
const BACKOFF_MAX: Duration = Duration::from_secs(300);

/// Snapshot of the watcher / sync state, returned by `GET /api/sync/status`.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncStatus {
    /// autoSync is on and IMAP is configured.
    pub enabled: bool,
    /// disabled | connecting | idle | syncing | backoff | error
    pub state: String,
    pub folder: String,
    pub last_sync_at: Option<String>,
    pub last_added: usize,
    pub last_error: Option<String>,
}

impl Default for SyncStatus {
    fn default() -> Self {
        Self {
            enabled: false,
            state: "disabled".to_string(),
            folder: String::new(),
            last_sync_at: None,
            last_added: 0,
            last_error: None,
        }
    }
}

/// Shared coordination point between the IDLE watcher thread and manual sync requests.
pub struct SyncCoordinator {
    status: Mutex<SyncStatus>,
    sync_lock: Mutex<()>,
    generation: AtomicU64,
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
            generation: AtomicU64::new(0),
            started: AtomicBool::new(false),
        }
    }

    pub fn status(&self) -> SyncStatus {
        self.status.lock().unwrap().clone()
    }

    /// Bump the generation so the watcher drops its current IDLE connection and
    /// reconnects with fresh settings. Called after settings are saved.
    pub fn notify_settings_changed(&self) {
        self.generation.fetch_add(1, Ordering::SeqCst);
    }

    fn generation(&self) -> u64 {
        self.generation.load(Ordering::SeqCst)
    }

    fn set_state(&self, enabled: bool, state: &str, folder: &str) {
        let mut status = self.status.lock().unwrap();
        status.enabled = enabled;
        status.state = state.to_string();
        if !folder.is_empty() {
            status.folder = folder.to_string();
        }
    }

    fn record_sync_ok(&self, report: &SyncReport) {
        let mut status = self.status.lock().unwrap();
        status.last_sync_at = Some(Utc::now().to_rfc3339());
        status.last_added = report.added;
        status.folder = report.folder.clone();
        status.last_error = None;
    }

    fn record_sync_err(&self, message: &str) {
        let mut status = self.status.lock().unwrap();
        status.last_error = Some(message.to_string());
    }

    /// Manual sync: waits for any in-flight sync to finish, then runs.
    pub fn run_sync_blocking(&self, store: &Store, settings: &AccountSettings) -> Result<SyncReport, String> {
        let _guard = self.sync_lock.lock().unwrap();
        self.run_sync_locked(store, settings)
    }

    /// IDLE-triggered sync: returns `None` when another sync is already running;
    /// the caller keeps a pending flag and retries on the next wake-up.
    fn try_run_sync(&self, store: &Store, settings: &AccountSettings) -> Option<Result<SyncReport, String>> {
        let _guard = self.sync_lock.try_lock().ok()?;
        Some(self.run_sync_locked(store, settings))
    }

    fn run_sync_locked(&self, store: &Store, settings: &AccountSettings) -> Result<SyncReport, String> {
        let folder = folder_of(settings);
        let was_enabled = self.status.lock().unwrap().enabled;
        self.set_state(was_enabled, "syncing", &folder);
        let result = sync_mailbox(store, settings);
        match &result {
            Ok(report) => self.record_sync_ok(report),
            Err(message) => self.record_sync_err(message),
        }
        // Restore a resting state; the watcher corrects it on its next cycle anyway.
        self.set_state(was_enabled, if was_enabled { "idle" } else { "disabled" }, &folder);
        result
    }

    /// Start the watcher thread (idempotent; later calls are no-ops).
    pub fn start(self: &Arc<Self>, store: Arc<Store>) {
        if self.started.swap(true, Ordering::SeqCst) {
            return;
        }
        let coordinator = self.clone();
        std::thread::Builder::new()
            .name("webmaila-imap-idle".to_string())
            .spawn(move || watcher_loop(&coordinator, &store))
            .ok();
    }
}

fn folder_of(settings: &AccountSettings) -> String {
    let folder = settings.imap_folder.trim();
    if folder.is_empty() {
        "INBOX".to_string()
    } else {
        folder.to_string()
    }
}

/// The subset of settings that decides where/how the watcher connects. Any change
/// means the current IDLE session must be dropped and rebuilt.
#[derive(Clone, PartialEq, Eq, Debug)]
struct WatchKey {
    auto_sync: bool,
    host: String,
    port: u16,
    security: String,
    folder: String,
    username: String,
    password: String,
    sync_limit: u32,
}

impl From<&AccountSettings> for WatchKey {
    fn from(s: &AccountSettings) -> Self {
        Self {
            auto_sync: s.auto_sync,
            host: s.imap_host.trim().to_string(),
            port: s.imap_port,
            security: s.imap_security.clone(),
            folder: folder_of(s),
            username: s.login_username(),
            password: s.password.clone(),
            sync_limit: s.sync_limit,
        }
    }
}

fn next_backoff(current: Duration) -> Duration {
    (current * 2).min(BACKOFF_MAX)
}

enum SessionEnd {
    /// Settings changed while connected; reconnect immediately with the new ones.
    SettingsChanged,
}

fn watcher_loop(coordinator: &SyncCoordinator, store: &Store) {
    let mut backoff = BACKOFF_START;
    loop {
        let settings = store.settings();
        let key = WatchKey::from(&settings);
        let generation = coordinator.generation();

        if !settings.auto_sync || !settings.imap_configured() || settings.password.is_empty() {
            coordinator.set_state(false, "disabled", &key.folder);
            sleep_unless_changed(store, coordinator, &key, generation, DISABLED_POLL_INTERVAL);
            continue;
        }

        coordinator.set_state(true, "connecting", &key.folder);
        match run_session(coordinator, store, &settings, &key, generation, &mut backoff) {
            Ok(SessionEnd::SettingsChanged) => {
                backoff = BACKOFF_START;
            }
            Err(message) => {
                coordinator.record_sync_err(&message);
                coordinator.set_state(true, "backoff", &key.folder);
                eprintln!("[webmaila] IMAP IDLE 連線失敗，{} 秒後重連：{message}", backoff.as_secs());
                sleep_unless_changed(store, coordinator, &key, generation, backoff);
                backoff = next_backoff(backoff);
            }
        }
    }
}

/// Sleep up to `total`, waking early when settings (or the generation) change.
fn sleep_unless_changed(
    store: &Store,
    coordinator: &SyncCoordinator,
    key: &WatchKey,
    generation: u64,
    total: Duration,
) {
    let step = Duration::from_millis(500);
    let mut slept = Duration::ZERO;
    while slept < total {
        if coordinator.generation() != generation {
            return;
        }
        if WatchKey::from(&store.settings()) != *key {
            return;
        }
        let nap = step.min(total - slept);
        std::thread::sleep(nap);
        slept += nap;
    }
}

fn settings_changed(store: &Store, coordinator: &SyncCoordinator, key: &WatchKey, generation: u64) -> bool {
    coordinator.generation() != generation || WatchKey::from(&store.settings()) != *key
}

fn run_session(
    coordinator: &SyncCoordinator,
    store: &Store,
    settings: &AccountSettings,
    key: &WatchKey,
    generation: u64,
    backoff: &mut Duration,
) -> Result<SessionEnd, String> {
    // Catch up on mail that arrived while we were offline / disabled.
    let mut pending_sync = false;
    match coordinator.try_run_sync(store, settings) {
        Some(Ok(_)) => {}
        Some(Err(message)) => return Err(message),
        None => pending_sync = true,
    }
    if settings_changed(store, coordinator, key, generation) {
        return Ok(SessionEnd::SettingsChanged);
    }

    let mut session = connect_imap(settings)?;
    session
        .select(&key.folder)
        .map_err(|e| format!("無法開啟 IMAP 資料夾「{}」：{e}", key.folder))?;
    // Connected and watching: reset the reconnect backoff.
    *backoff = BACKOFF_START;
    coordinator.set_state(true, "idle", &key.folder);
    {
        let mut status = coordinator.status.lock().unwrap();
        status.last_error = None;
    }

    loop {
        if settings_changed(store, coordinator, key, generation) {
            let _ = session.logout();
            return Ok(SessionEnd::SettingsChanged);
        }

        if pending_sync {
            match coordinator.try_run_sync(store, settings) {
                Some(Ok(_)) => {
                    pending_sync = false;
                    coordinator.set_state(true, "idle", &key.folder);
                }
                Some(Err(message)) => {
                    let _ = session.logout();
                    return Err(message);
                }
                None => {}
            }
            if settings_changed(store, coordinator, key, generation) {
                let _ = session.logout();
                return Ok(SessionEnd::SettingsChanged);
            }
        }

        // One IDLE wait. The handle's Drop sends DONE, so scope it tightly: after a
        // mailbox change we sync on a separate connection, then re-enter IDLE here.
        let outcome = {
            let mut handle = session.idle();
            handle.timeout(IDLE_WAKE_INTERVAL);
            handle.keepalive(false);
            // The imap crate panics (unreachable!) if the server rejects IDLE with a
            // tagged NO/BAD instead of a continuation; treat that as a plain error so
            // the watcher backs off and retries instead of dying.
            match catch_unwind(AssertUnwindSafe(|| handle.wait_while(stop_on_any))) {
                Ok(Ok(outcome)) => outcome,
                Ok(Err(e)) => {
                    drop(handle);
                    return Err(format!("IMAP IDLE 等待失敗：{e}"));
                }
                Err(_) => {
                    drop(handle);
                    return Err("伺服器可能不支援 IMAP IDLE，將改以定期重連同步".to_string());
                }
            }
        };

        match outcome {
            WaitOutcome::MailboxChanged => match coordinator.try_run_sync(store, settings) {
                Some(Ok(_)) => coordinator.set_state(true, "idle", &key.folder),
                Some(Err(message)) => {
                    let _ = session.logout();
                    return Err(message);
                }
                None => pending_sync = true,
            },
            WaitOutcome::TimedOut => {
                // Periodic wake-up: loop re-checks settings / pending sync, then
                // re-issues IDLE (also the RFC 2177 keepalive refresh).
                coordinator.set_state(true, "idle", &key.folder);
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
        changed.imap_folder = "Archive".to_string();
        assert_ne!(base_key, WatchKey::from(&changed));

        // Display-name-only changes must not drop the IDLE connection.
        let mut changed = base.clone();
        changed.name = "New Name".to_string();
        assert_eq!(base_key, WatchKey::from(&changed));
    }

    #[test]
    fn auto_sync_defaults_on_for_legacy_settings_json() {
        // settings.json written before autoSync existed must load with it enabled.
        let legacy = r#"{"name":"Ming","email":"ming@example.com","imapHost":"imap.example.com"}"#;
        let parsed: AccountSettings = serde_json::from_str(legacy).unwrap();
        assert!(parsed.auto_sync);

        let update: crate::settings::SettingsUpdate =
            serde_json::from_str(r#"{"email":"ming@example.com"}"#).unwrap();
        assert!(update.auto_sync);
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

        coordinator.set_state(true, "idle", "INBOX");
        let status = coordinator.status();
        assert!(status.enabled);
        assert_eq!(status.state, "idle");
        assert_eq!(status.folder, "INBOX");
    }
}
