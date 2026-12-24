use crate::mailio::IncomingMessage;
use crate::markdown::{make_snippet, render_email_markdown};
use crate::model::*;
use crate::office::{self, EditorSession, OfficeError, OnlyOfficeConfig, RefClaims};
use crate::seed::build_seed;
use crate::settings::{AccountSettings, PublicSettings, SettingsUpdate};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::RwLock;
use thiserror::Error;
use uuid::Uuid;

const INDEX_VERSION: u32 = 1;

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
    #[error("OnlyOffice：{0}")]
    Office(#[from] OfficeError),
    #[error("檔案錯誤：{0}")]
    Io(#[from] std::io::Error),
    #[error("資料錯誤：{0}")]
    Serde(#[from] serde_json::Error),
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadQuery {
    pub folder: Option<String>,
    pub label: Option<String>,
    pub q: Option<String>,
    pub view: Option<String>,
    pub sort: Option<String>,
    /// Optional inbox category filter (`primary`, `updates`, `social`).
    pub category: Option<String>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BulkRequest {
    pub ids: Vec<String>,
    pub action: String,
    #[serde(default)]
    pub label: Option<String>,
}

#[derive(Serialize, Deserialize)]
struct PersistedState {
    version: u32,
    seeded_at: DateTime<Utc>,
    emails: Vec<Email>,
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
    data_dir: PathBuf,
    vault_dir: PathBuf,
    index_path: PathBuf,
    settings_path: PathBuf,
    state: RwLock<PersistedState>,
    settings: RwLock<AccountSettings>,
    onlyoffice: Option<OnlyOfficeConfig>,
    demo: bool,
}

impl Store {
    /// Open (or create + seed) the Markdown mail vault inside `data_dir`.
    pub fn open(data_dir: impl AsRef<Path>, onlyoffice: Option<OnlyOfficeConfig>, demo: bool) -> Result<Self, StoreError> {
        let data_dir = data_dir.as_ref().to_path_buf();
        let vault_dir = data_dir.join("vault");
        for folder in ["inbox", "sent", "drafts", "archive", "junk", "trash"] {
            fs::create_dir_all(vault_dir.join("mail").join(folder))?;
        }
        fs::create_dir_all(vault_dir.join("attachments"))?;
        let index_path = data_dir.join("index.json");
        let settings_path = data_dir.join("settings.json");
        let loaded_settings = fs::read(&settings_path)
            .ok()
            .and_then(|raw| serde_json::from_slice::<AccountSettings>(&raw).ok())
            .map(|s| s.normalized())
            .unwrap_or_default();

        let store = Self {
            data_dir,
            vault_dir,
            index_path,
            settings_path,
            state: RwLock::new(PersistedState { version: INDEX_VERSION, seeded_at: Utc::now(), emails: vec![] }),
            settings: RwLock::new(loaded_settings),
            onlyoffice,
            demo,
        };

        if store.index_path.exists() {
            let raw = fs::read(&store.index_path)?;
            let persisted: PersistedState = serde_json::from_slice(&raw)?;
            *store.state.write().unwrap() = persisted;
            store.heal_markdown_files()?;
        } else {
            store.seed_initial()?;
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
            fs::write(&abs, &file.bytes)?;
        }
        for email in &output.emails {
            self.write_md(email)?;
        }
        let persisted = PersistedState { version: INDEX_VERSION, seeded_at: now, emails: output.emails };
        self.persist(&persisted)?;
        *self.state.write().unwrap() = persisted;
        Ok(())
    }

    /// Make sure every catalogued email still has its `.md` file on disk.
    fn heal_markdown_files(&self) -> Result<(), StoreError> {
        let state = self.state.read().unwrap();
        let mut missing = Vec::new();
        for email in &state.emails {
            if !self.md_path(email).exists() {
                missing.push(email.clone());
            }
        }
        drop(state);
        for email in missing {
            self.write_md(&email)?;
        }
        Ok(())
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

    pub fn public_settings(&self) -> PublicSettings {
        PublicSettings::from(&*self.settings.read().unwrap())
    }

    pub fn account_contact(&self) -> Contact {
        let s = self.settings.read().unwrap();
        Contact::new(s.display_name(), s.email.clone())
    }

    fn is_own_email(&self, email: &str) -> bool {
        let own = self.settings.read().unwrap().email.clone();
        !own.is_empty() && email.eq_ignore_ascii_case(&own)
    }

    /// Merge a settings form submission with the stored secret and validate the result.
    pub fn merge_settings_update(&self, update: &SettingsUpdate) -> Result<AccountSettings, StoreError> {
        let current = self.settings.read().unwrap();
        let next = current.apply_update(update);
        next.validate().map_err(StoreError::Invalid)?;
        Ok(next)
    }

    pub fn update_settings(&self, update: &SettingsUpdate) -> Result<PublicSettings, StoreError> {
        let next = self.merge_settings_update(update)?;
        let bytes = serde_json::to_vec_pretty(&next)?;
        fs::write(&self.settings_path, bytes)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&self.settings_path, fs::Permissions::from_mode(0o600));
        }
        *self.settings.write().unwrap() = next.clone();
        Ok(PublicSettings::from(&next))
    }

    // ------------------------------------------------------------------
    // Markdown vault helpers
    // ------------------------------------------------------------------
    fn md_rel_path(email: &Email) -> String {
        format!("mail/{}/{}.md", email.folder, email.id)
    }

    fn md_path(&self, email: &Email) -> PathBuf {
        self.vault_dir.join(Self::md_rel_path(email))
    }

    fn write_md(&self, email: &Email) -> Result<(), StoreError> {
        let path = self.md_path(email);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(path, render_email_markdown(email))?;
        Ok(())
    }

    fn attachment_path(&self, email: &Email, attachment: &Attachment) -> PathBuf {
        self.attachment_path_by_name(&email.id, &attachment.id, &attachment.name)
    }

    fn attachment_path_by_name(&self, email_id: &str, attachment_id: &str, name: &str) -> PathBuf {
        let ext = attachment_file_ext(name);
        self.vault_dir
            .join("attachments")
            .join(email_id)
            .join(format!("{}.{}", attachment_id, ext))
    }

    fn persist(&self, state: &PersistedState) -> Result<(), StoreError> {
        let bytes = serde_json::to_vec_pretty(state)?;
        fs::write(&self.index_path, bytes)?;
        Ok(())
    }

    fn persist_locked(&self, state: &PersistedState) -> Result<(), StoreError> {
        self.persist(state)
    }

    fn remove_email_files(&self, email: &Email) {
        let md = self.md_path(email);
        let _ = fs::remove_file(md);
        let dir = self.vault_dir.join("attachments").join(&email.id);
        if dir.exists() {
            let _ = fs::remove_dir_all(dir);
        }
    }

    fn move_email(&self, email: &mut Email, new_folder: &str) -> Result<(), StoreError> {
        let old_path = self.md_path(email);
        let changed = email.folder != new_folder;
        email.folder = new_folder.to_string();
        if changed && old_path.exists() {
            let _ = fs::remove_file(old_path);
        }
        self.write_md(email)
    }

    // ------------------------------------------------------------------
    // Bootstrap & catalog
    // ------------------------------------------------------------------
    pub fn bootstrap(&self) -> Bootstrap {
        let state = self.state.read().unwrap();
        let emails = &state.emails;

        // Count conversations (threads), matching what the list views actually show.
        let folder_info = |id: &str, pred: &dyn Fn(&Email) -> bool| -> FolderInfo {
            let mut all_threads: HashSet<&str> = HashSet::new();
            let mut unread_threads: HashSet<&str> = HashSet::new();
            for email in emails.iter().filter(|e| pred(e)) {
                all_threads.insert(email.thread_id.as_str());
                if !email.read {
                    unread_threads.insert(email.thread_id.as_str());
                }
            }
            FolderInfo {
                id: id.to_string(),
                unread: unread_threads.len() as u64,
                total: all_threads.len() as u64,
            }
        };

        let visible = |e: &Email| e.folder != "trash" && e.folder != "junk";
        let mut folders = Vec::new();
        folders.push(folder_info("inbox", &|e| e.folder == "inbox"));
        folders.push(folder_info("starred", &|e| e.starred && visible(e)));
        folders.push(folder_info("sent", &|e| e.folder == "sent"));
        folders.push(folder_info("drafts", &|e| e.folder == "drafts"));
        folders.push(folder_info("archive", &|e| e.folder == "archive"));
        folders.push(folder_info("junk", &|e| e.folder == "junk"));
        folders.push(folder_info("trash", &|e| e.folder == "trash"));

        let labels: Vec<LabelInfo> = LABELS
            .iter()
            .map(|(id, name, color)| {
                let mut all_threads: HashSet<&str> = HashSet::new();
                let mut unread_threads: HashSet<&str> = HashSet::new();
                for email in emails.iter().filter(|e| visible(e) && e.labels.iter().any(|l| l == id)) {
                    all_threads.insert(email.thread_id.as_str());
                    if !email.read {
                        unread_threads.insert(email.thread_id.as_str());
                    }
                }
                LabelInfo {
                    id: id.to_string(),
                    name: name.to_string(),
                    color: color.to_string(),
                    total: all_threads.len() as u64,
                    unread: unread_threads.len() as u64,
                }
            })
            .collect();

        // Contacts ranked by how often they appear in visible mail.
        let mut counts: HashMap<String, (usize, Contact)> = HashMap::new();
        for email in emails.iter().filter(|e| visible(e)) {
            let mut contacts = vec![email.from.clone()];
            contacts.extend(email.to.iter().cloned());
            contacts.extend(email.cc.iter().cloned());
            for c in contacts {
                if c.email.is_empty() || self.is_own_email(&c.email) {
                    continue;
                }
                let key = c.email.to_lowercase();
                let entry = counts.entry(key).or_insert((0, c));
                entry.0 += 1;
            }
        }
        let mut contacts: Vec<(usize, Contact)> = counts.into_values().collect();
        contacts.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.name.to_lowercase().cmp(&b.1.name.to_lowercase())));
        let contacts: Vec<Contact> = contacts.into_iter().map(|(_, c)| c).collect();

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
        }
    }

    // ------------------------------------------------------------------
    // Thread listing & search
    // ------------------------------------------------------------------
    pub fn list_threads(&self, query: &ThreadQuery) -> Vec<ThreadSummary> {
        let state = self.state.read().unwrap();
        let emails = &state.emails;
        let folder = query.folder.as_deref().unwrap_or("inbox");
        let label_filter = query.label.as_deref().filter(|s| !s.is_empty());
        let category_filter = query
            .category
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty() && *s != "all");
        let view = query.view.as_deref().unwrap_or("all");
        let search = ParsedSearch::parse(query.q.as_deref().unwrap_or(""));

        let mut all_by_thread: HashMap<&str, Vec<&Email>> = HashMap::new();
        for email in emails {
            all_by_thread.entry(email.thread_id.as_str()).or_default().push(email);
        }

        let mut groups: HashMap<&str, Vec<&Email>> = HashMap::new();
        for email in emails {
            if !folder_matches(email, folder) {
                continue;
            }
            if let Some(label) = label_filter {
                if !email.labels.iter().any(|l| l == label) {
                    continue;
                }
            }
            if let Some(category) = category_filter {
                if email.category != category {
                    continue;
                }
            }
            match view {
                "unread" if email.read => continue,
                "starred" if !email.starred => continue,
                "attachments" if email.attachments.is_empty() => continue,
                _ => {}
            }
            if !search.matches(email) {
                continue;
            }
            groups.entry(email.thread_id.as_str()).or_default().push(email);
        }

        let mut threads: Vec<ThreadSummary> = groups
            .into_iter()
            .filter_map(|(thread_id, matching)| {
                let all_msgs = all_by_thread.get(thread_id)?;
                let display = matching.iter().max_by(|a, b| a.date.cmp(&b.date))?;
                let latest_date = display.date;
                let message_count = all_msgs.len();
                let unread_count = matching.iter().filter(|e| !e.read).count();
                // Flags describe the messages visible in this view so bulk actions stay consistent.
                let starred = matching.iter().any(|e| e.starred);
                let important = matching.iter().any(|e| e.important);
                let has_attachments = all_msgs.iter().any(|e| !e.attachments.is_empty());
                let attachments: Vec<Attachment> = {
                    let mut seen = HashSet::new();
                    let mut out = Vec::new();
                    for att in all_msgs.iter().flat_map(|e| e.attachments.iter()) {
                        if seen.insert(att.id.clone()) {
                            out.push(att.clone());
                        }
                    }
                    out
                };

                // Unique labels, ordered by the catalog.
                let mut label_set: HashSet<&str> = HashSet::new();
                for e in &matching {
                    for l in &e.labels {
                        label_set.insert(l.as_str());
                    }
                }
                let mut labels: Vec<String> = LABELS
                    .iter()
                    .filter(|(id, _, _)| label_set.contains(id))
                    .map(|(id, _, _)| id.to_string())
                    .collect();
                for l in &label_set {
                    if !labels.iter().any(|x| x == l) {
                        labels.push(l.to_string());
                    }
                }

                // Participants: unique senders + recipients, excluding the account owner.
                let mut seen_people = HashSet::new();
                let mut participants = Vec::new();
                for e in &matching {
                    for c in std::iter::once(&e.from).chain(e.to.iter()) {
                        if c.email.is_empty() || self.is_own_email(&c.email) {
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

                let subject = {
                    let base = display.base_subject();
                    if base.is_empty() {
                        "（無主旨）".to_string()
                    } else {
                        base
                    }
                };

                // Bulk actions only touch the messages matched by the current folder/filter,
                // so deleting a draft or trashing a message from Sent never drags other
                // folders' messages along with it.
                let mut email_ids: Vec<String> = matching.iter().map(|e| e.id.clone()).collect();
                email_ids.sort();
                email_ids.dedup();

                Some(ThreadSummary {
                    id: thread_id.to_string(),
                    subject,
                    latest_date,
                    latest_email_id: display.id.clone(),
                    latest_folder: display.folder.clone(),
                    from: display.from.clone(),
                    to: display.to.clone(),
                    participants,
                    snippet: display.snippet.clone(),
                    message_count,
                    unread_count,
                    starred,
                    important,
                    has_attachments,
                    labels,
                    attachments,
                    cover: display.cover.clone().or_else(|| matching.iter().rev().find_map(|e| e.cover.clone())),
                    category: display.category.clone(),
                    email_ids,
                    draft: display.folder == "drafts",
                    unread: matching.iter().any(|e| !e.read),
                })
            })
            .collect();

        match query.sort.as_deref().unwrap_or("newest") {
            "oldest" => threads.sort_by(|a, b| a.latest_date.cmp(&b.latest_date)),
            "sender" => threads.sort_by(|a, b| {
                let name_a = if a.from.name.trim().is_empty() { &a.from.email } else { &a.from.name };
                let name_b = if b.from.name.trim().is_empty() { &b.from.email } else { &b.from.name };
                name_a
                    .to_lowercase()
                    .cmp(&name_b.to_lowercase())
                    .then_with(|| b.latest_date.cmp(&a.latest_date))
            }),
            "unread" => threads.sort_by(|a, b| b.unread.cmp(&a.unread).then_with(|| b.latest_date.cmp(&a.latest_date))),
            _ => threads.sort_by(|a, b| b.latest_date.cmp(&a.latest_date)),
        }
        threads
    }

    pub fn get_thread(&self, thread_id: &str) -> Result<ThreadDetail, StoreError> {
        let state = self.state.read().unwrap();
        let mut messages: Vec<Email> = state.emails.iter().filter(|e| e.thread_id == thread_id).cloned().collect();
        if messages.is_empty() {
            return Err(StoreError::ThreadNotFound);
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

    pub fn email_markdown(&self, email_id: &str) -> Result<String, StoreError> {
        let state = self.state.read().unwrap();
        let email = state.emails.iter().find(|e| e.id == email_id).ok_or(StoreError::EmailNotFound)?;
        Ok(render_email_markdown(email))
    }

    pub fn email_by_id(&self, email_id: &str) -> Result<Email, StoreError> {
        let state = self.state.read().unwrap();
        state
            .emails
            .iter()
            .find(|e| e.id == email_id)
            .cloned()
            .ok_or(StoreError::EmailNotFound)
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
        let email = email.clone();
        self.write_md(&email)?;
        self.persist_locked(&state)?;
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
        let organizer = invite
            .organizer
            .clone()
            .unwrap_or_else(|| source.from.clone());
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
        let subject = format!("{verb}：{title}");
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
            to: vec![organizer],
            cc: vec![],
            bcc: vec![],
            subject,
            snippet: make_snippet(&body),
            date: Utc::now(),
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
            raw_sha256: None,
            raw_size: None,
            calendar: Some(reply_invite),
            auth: None,
            body_md: body,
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
        let ids: HashSet<&str> = req.ids.iter().map(|s| s.as_str()).collect();
        let mut state = self.state.write().unwrap();
        let mut updated = 0usize;
        let mut deleted: Vec<String> = Vec::new();
        let mut to_delete: HashSet<String> = HashSet::new();

        for email in state.emails.iter_mut() {
            if !ids.contains(email.id.as_str()) {
                continue;
            }
            match req.action.as_str() {
                "markRead" => {
                    email.read = true;
                    self.write_md(email)?;
                    updated += 1;
                }
                "markUnread" => {
                    email.read = false;
                    self.write_md(email)?;
                    updated += 1;
                }
                "star" => {
                    email.starred = true;
                    self.write_md(email)?;
                    updated += 1;
                }
                "unstar" => {
                    email.starred = false;
                    self.write_md(email)?;
                    updated += 1;
                }
                "important" => {
                    email.important = true;
                    self.write_md(email)?;
                    updated += 1;
                }
                "unimportant" => {
                    email.important = false;
                    self.write_md(email)?;
                    updated += 1;
                }
                "addLabel" => {
                    if let Some(label) = req.label.as_deref() {
                        if LABELS.iter().any(|(id, _, _)| *id == label) && !email.labels.iter().any(|l| l == label) {
                            email.labels.push(label.to_string());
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
                            self.write_md(email)?;
                            updated += 1;
                        }
                    }
                }
                "archive" => {
                    self.move_email(email, "archive")?;
                    updated += 1;
                }
                "trash" => {
                    if email.folder != "trash" {
                        self.move_email(email, "trash")?;
                        updated += 1;
                    }
                }
                "junk" => {
                    self.move_email(email, "junk")?;
                    updated += 1;
                }
                "inbox" | "restore" => {
                    self.move_email(email, "inbox")?;
                    updated += 1;
                }
                "delete" => {
                    if matches!(email.folder.as_str(), "drafts" | "trash" | "junk") {
                        self.remove_email_files(email);
                        to_delete.insert(email.id.clone());
                        deleted.push(email.id.clone());
                    } else {
                        self.move_email(email, "trash")?;
                        updated += 1;
                    }
                }
                _ => return Err(StoreError::Invalid(format!("不支援的操作：{}", req.action))),
            }
        }
        if !to_delete.is_empty() {
            state.emails.retain(|e| !to_delete.contains(&e.id));
        }
        if updated > 0 || !deleted.is_empty() {
            self.persist_locked(&state)?;
        }
        Ok(BulkResult { updated, deleted })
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
        fs::write(&path, &bytes)?;
        let info = UploadInfo {
            id,
            name: safe_name,
            mime,
            size: bytes.len() as u64,
            kind,
            office,
        };
        fs::write(self.upload_record_path(&info.id), serde_json::to_vec_pretty(&info)?)?;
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
        let path = self.uploads_dir().join(format!("{}.{}", info.id, attachment_file_ext(&info.name)));
        if !path.exists() {
            return Err(StoreError::AttachmentNotFound);
        }
        Ok((info, path))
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

        let mut attachments = Vec::new();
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
                        },
                        source,
                    ),
                    Err(StoreError::AttachmentNotFound) => {
                        // Only fail loudly for ids explicitly listed by the user; stale
                        // inline references in quoted bodies are simply left untouched.
                        if requested_ids.iter().any(|r| r == id) {
                            return Err(StoreError::Invalid(format!("找不到附件或上傳已過期：{id}")));
                        }
                        continue;
                    }
                    Err(err) => return Err(err),
                }
            };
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
                Err(_) => {
                    // Missing file on disk: still deliver the message without this part.
                    eprintln!("[webmaila] outgoing attachment missing: {}", path.display());
                }
            }
        }
        Ok(out)
    }

    pub fn save_draft(&self, req: DraftRequest) -> Result<Email, StoreError> {
        let mut state = self.state.write().unwrap();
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
            to,
            cc,
            bcc,
            subject: req.subject.trim().to_string(),
            snippet,
            date: Utc::now(),
            read: true,
            starred: false,
            important: false,
            labels,
            attachments: attachments.clone(),
            category: "primary".to_string(),
            cover: None,
            message_id: Some(new_message_id(&self.settings.read().unwrap().email)),
            imap_uid: None,
            uid_validity: None,
            imap_folder: None,
            raw_sha256: None,
            raw_size: None,
            calendar: None,
            auth: None,
            body_md: body,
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
            state.emails[idx] = email.clone();
        } else {
            state.emails.push(email.clone());
        }
        self.write_md(&email)?;
        self.persist_locked(&state)?;
        Ok(email)
    }

    pub fn send(&self, req: SendRequest) -> Result<Email, StoreError> {
        let prepared = self.prepare_send(req)?;
        self.finalize_send(prepared)
    }

    /// Resolve a compose request into a complete outgoing email without touching the vault.
    /// The API handler delivers it through SMTP first, then commits it to the Sent folder.
    pub fn prepare_send(&self, req: SendRequest) -> Result<PreparedSend, StoreError> {
        let state = self.state.read().unwrap();

        let draft_idx = req
            .draft_id
            .as_deref()
            .and_then(|id| state.emails.iter().position(|e| e.id == id && e.folder == "drafts"));
        let draft = draft_idx.map(|i| state.emails[i].clone());
        let target = req
            .reply_to_email_id
            .as_deref()
            .and_then(|id| state.emails.iter().find(|e| e.id == id).cloned());

        // Recipients: request values first, then draft values for fields left blank.
        let mut to_raw = req.to.clone();
        if to_raw.iter().all(|s| s.trim().is_empty()) {
            if let Some(d) = &draft {
                to_raw = d.to.iter().map(|c| c.formatted()).collect();
            }
        }
        if to_raw.iter().all(|s| s.trim().is_empty()) {
            if let Some(t) = &target {
                to_raw = vec![t.from.formatted()];
            }
        }
        let to = parse_recipients_strict(&to_raw, &state.emails);
        if to.is_empty() {
            return Err(StoreError::Invalid("請至少填寫一位有效的收件人".to_string()));
        }
        let mut cc_raw = req.cc.clone();
        if cc_raw.iter().all(|s| s.trim().is_empty()) {
            if let Some(d) = &draft {
                cc_raw = d.cc.iter().map(|c| c.formatted()).collect();
            }
        }
        let mut bcc_raw = req.bcc.clone();
        if bcc_raw.iter().all(|s| s.trim().is_empty()) {
            if let Some(d) = &draft {
                bcc_raw = d.bcc.iter().map(|c| c.formatted()).collect();
            }
        }
        let cc = parse_recipients_strict(&cc_raw, &state.emails);
        let bcc = parse_recipients_strict(&bcc_raw, &state.emails);

        let is_reply = req.reply_to_thread_id.is_some() || req.reply_to_email_id.is_some();
        let thread_id = req
            .reply_to_thread_id
            .clone()
            .filter(|t| !t.is_empty())
            .or_else(|| target.as_ref().map(|t| t.thread_id.clone()))
            .or_else(|| draft.as_ref().map(|d| d.thread_id.clone()))
            .unwrap_or_else(|| new_id("t"));

        // Subject: request value, then draft/target subject.
        let mut subject = req.subject.trim().to_string();
        if subject.is_empty() {
            if let Some(d) = &draft {
                subject = d.subject.clone();
            }
        }
        if subject.is_empty() {
            if let Some(t) = &target {
                subject = t.subject.clone();
            }
        }
        if subject.is_empty() {
            subject = "（無主旨）".to_string();
        }
        if is_reply {
            let lower = subject.to_lowercase();
            if !(lower.starts_with("re:") || lower.starts_with("re：") || lower.starts_with("回覆:") || lower.starts_with("回覆：")) {
                subject = format!("Re: {}", normalize_subject(&subject));
            }
        }

        let raw_body = if req.body_md.trim().is_empty() {
            draft.as_ref().map(|d| d.body_md.clone()).unwrap_or_default().trim().to_string()
        } else {
            req.body_md.trim().to_string()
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
            to,
            cc,
            bcc,
            subject,
            snippet: make_snippet(&body),
            date: Utc::now(),
            read: true,
            starred: false,
            important: false,
            labels,
            attachments,
            category: "primary".to_string(),
            cover: None,
            message_id: Some(new_message_id(&account_email)),
            imap_uid: None,
            uid_validity: None,
            imap_folder: None,
            raw_sha256: None,
            raw_size: None,
            calendar: None,
            auth: None,
            body_md: body,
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
        let to = parse_recipients_strict(to_raw, &state.emails);
        if to.is_empty() {
            return Err(StoreError::Invalid("請至少填寫一位有效的收件人".to_string()));
        }
        let cc = parse_recipients_strict(cc_raw, &state.emails);
        let base = normalize_subject(&source.subject);
        let subject = if source.subject.trim().to_lowercase().starts_with("fwd:") {
            source.subject.trim().to_string()
        } else {
            format!("Fwd: {base}")
        };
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
        body.push_str("\n原始郵件以 .eml 附件附上，可用郵件軟體開啟查看完整內容與附件。");
        let account_email = self.settings.read().unwrap().email.clone();
        let email = Email {
            id: new_id("m"),
            thread_id: new_id("t"),
            folder: "sent".to_string(),
            from: self.account_contact(),
            to,
            cc,
            bcc: vec![],
            subject,
            snippet: make_snippet(&body),
            date: Utc::now(),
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
            raw_sha256: None,
            raw_size: None,
            calendar: None,
            auth: None,
            body_md: body,
        };
        Ok(PreparedSend { email, draft_id: None, in_reply_to: None })
    }

    /// Persist a prepared outgoing message into the Sent folder and remove its draft.
    pub fn finalize_send(&self, prepared: PreparedSend) -> Result<Email, StoreError> {
        let mut state = self.state.write().unwrap();
        if let Some(draft_id) = &prepared.draft_id {
            if let Some(idx) = state.emails.iter().position(|e| e.id == *draft_id && e.folder == "drafts") {
                let old = state.emails.remove(idx);
                self.remove_email_files(&old);
            }
        }
        let email = prepared.email;
        state.emails.push(email.clone());
        self.write_md(&email)?;
        self.persist_locked(&state)?;
        Ok(email)
    }

    /// Roll back staged attachment copies when an outbound SMTP delivery fails before
    /// the sent message is committed to the catalog.
    pub fn discard_prepared_send(&self, prepared: &PreparedSend) {
        let dir = self.vault_dir.join("attachments").join(&prepared.email.id);
        if dir.exists() {
            let _ = fs::remove_dir_all(dir);
        }
    }

    // ------------------------------------------------------------------
    // IMAP import
    // ------------------------------------------------------------------
    /// Merge messages fetched from IMAP into the Markdown vault. Messages are deduplicated
    /// by Message-ID (or content hash) and grouped into threads by References / subject.
    pub fn import_incoming(&self, messages: Vec<IncomingMessage>) -> Result<ImportReport, StoreError> {
        let mut report = ImportReport::default();
        if messages.is_empty() {
            return Ok(report);
        }
        let mut state = self.state.write().unwrap();
        let mut changed = false;

        for msg in messages {
            let id = format!("m-{}", short_hash(&msg.dedupe_key));
            if let Some(existing) = state.emails.iter_mut().find(|e| e.id == id) {
                let mut touched = false;
                if existing.read != msg.read {
                    existing.read = msg.read;
                    touched = true;
                }
                if existing.starred != msg.starred {
                    existing.starred = msg.starred;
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
                if existing.calendar.is_none() && msg.calendar.is_some() {
                    existing.calendar = msg.calendar.clone();
                    touched = true;
                }
                if existing.auth.is_none() && msg.auth.is_some() {
                    existing.auth = msg.auth.clone();
                    touched = true;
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

            let thread_id = resolve_import_thread_id(&state.emails, &msg);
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
                folder: "inbox".to_string(),
                from,
                to: msg.to.clone(),
                cc: msg.cc.clone(),
                bcc: vec![],
                subject: msg.subject.clone(),
                snippet,
                date: msg.date,
                read: msg.read,
                starred: msg.starred,
                important: false,
                labels: vec![],
                attachments: vec![],
                category: "primary".to_string(),
                cover: None,
                message_id: msg.message_id.clone(),
                imap_uid: msg.imap_uid,
                uid_validity: msg.uid_validity,
                imap_folder: Some(msg.folder.clone()),
                raw_sha256: Some(msg.raw_sha256.clone()),
                raw_size: Some(msg.raw_size),
                calendar: msg.calendar.clone(),
                auth: msg.auth.clone(),
                body_md: body,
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
                };
                let path = self.attachment_path(&email, &attachment);
                if let Some(parent) = path.parent() {
                    fs::create_dir_all(parent)?;
                }
                fs::write(&path, &incoming_att.bytes)?;
                email.attachments.push(attachment);
            }

            self.write_md(&email)?;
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

    /// Persist edited bytes returned by OnlyOffice and refresh size + Markdown front matter.
    pub fn store_office_result(&self, claims: &RefClaims, bytes: &[u8]) -> Result<(), StoreError> {
        if let Some(upload_id) = claims.email_id.strip_prefix(UPLOAD_EMAIL_PREFIX) {
            let (mut info, path) = self.upload(upload_id)?;
            fs::write(&path, bytes)?;
            info.size = bytes.len() as u64;
            fs::create_dir_all(self.upload_meta_dir())?;
            fs::write(self.upload_record_path(&info.id), serde_json::to_vec_pretty(&info)?)?;
            return Ok(());
        }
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
        fs::write(&path, bytes)?;
        if let Some(a) = email.attachments.iter_mut().find(|a| a.id == claims.attachment_id) {
            a.size = bytes.len() as u64;
        }
        self.write_md(email)?;
        self.persist_locked(&state)?;
        Ok(())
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
    }
}

fn new_id(prefix: &str) -> String {
    let raw = Uuid::new_v4().simple().to_string();
    format!("{}-{}", prefix, &raw[..10])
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

fn resolve_import_thread_id(existing: &[Email], msg: &IncomingMessage) -> String {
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
    let base = normalize_subject(&msg.subject).to_lowercase();
    if !base.is_empty() {
        if let Some(same) = existing.iter().find(|e| e.base_subject().to_lowercase() == base) {
            return same.thread_id.clone();
        }
        return format!("t-{}", short_hash(&format!("subject:{base}")));
    }
    format!("t-{}", short_hash(&format!("thread:{}", msg.dedupe_key)))
}

fn attachment_file_ext(name: &str) -> String {
    name.rsplit_once('.')
        .map(|(_, e)| e.chars().filter(|c| c.is_ascii_alphanumeric()).collect::<String>().to_ascii_lowercase())
        .filter(|e| !e.is_empty())
        .unwrap_or_else(|| "bin".to_string())
}

fn upload_file_name(name: Option<&str>, fallback_ext: &str) -> String {
    let raw = name.unwrap_or("").trim();
    let base = raw.rsplit(['/', '\\']).next().unwrap_or(raw);
    let cleaned: String = base
        .chars()
        .filter(|c| !c.is_control() && !matches!(c, '<' | '>' | ':' | '"' | '|' | '?' | '*' | '/' | '\\'))
        .collect();
    let cleaned = cleaned.trim().trim_matches('.').to_string();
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

fn attachment_kind(mime: &str, name: &str) -> (String, bool) {
    let ext = name.rsplit_once('.').map(|(_, e)| e.trim().to_ascii_lowercase()).unwrap_or_default();
    let office = matches!(
        ext.as_str(),
        "docx" | "doc" | "odt" | "rtf" | "xlsx" | "xls" | "ods" | "pptx" | "ppt" | "odp" | "csv"
    );
    let kind = match ext.as_str() {
        "docx" | "doc" | "odt" | "rtf" => "doc",
        "xlsx" | "xls" | "ods" => "sheet",
        "pptx" | "ppt" | "odp" => "slide",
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

fn folder_matches(email: &Email, folder: &str) -> bool {
    match folder {
        "inbox" | "sent" | "drafts" | "archive" | "junk" | "trash" => email.folder == folder,
        "starred" => email.starred && email.folder != "trash" && email.folder != "junk",
        "all" => email.folder != "trash" && email.folder != "junk",
        _ => email.folder == folder,
    }
}

struct ParsedSearch {
    terms: Vec<String>,
    from: Option<String>,
    to: Option<String>,
    subject: Option<String>,
    label: Option<String>,
    category: Option<String>,
    unread: bool,
    read: bool,
    starred: bool,
    important: bool,
    attachment: bool,
}

impl ParsedSearch {
    fn parse(raw: &str) -> Self {
        let mut parsed = ParsedSearch {
            terms: Vec::new(),
            from: None,
            to: None,
            subject: None,
            label: None,
            category: None,
            unread: false,
            read: false,
            starred: false,
            important: false,
            attachment: false,
        };
        for token in raw.split_whitespace() {
            let lower = token.to_lowercase();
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
                if !v.is_empty() {
                    parsed.from = Some(v.to_string());
                }
            } else if let Some(v) = lower.strip_prefix("to:") {
                if !v.is_empty() {
                    parsed.to = Some(v.to_string());
                }
            } else if let Some(v) = lower.strip_prefix("subject:") {
                if !v.is_empty() {
                    parsed.subject = Some(v.to_string());
                }
            } else if let Some(v) = lower.strip_prefix("label:") {
                if !v.is_empty() {
                    parsed.label = Some(v.to_string());
                }
            } else if let Some(v) = lower.strip_prefix("category:") {
                if !v.is_empty() {
                    let mapped = match v {
                        "主要" => "primary",
                        "通知" => "updates",
                        "社交" => "social",
                        other => other,
                    };
                    parsed.category = Some(mapped.to_string());
                }
            } else if lower.starts_with("is:") || lower.starts_with("has:") {
                // Unknown operator: ignore instead of making the search impossible.
            } else if !lower.is_empty() {
                parsed.terms.push(lower);
            }
        }
        parsed
    }

    fn is_empty(&self) -> bool {
        self.terms.is_empty()
            && self.from.is_none()
            && self.to.is_none()
            && self.subject.is_none()
            && self.label.is_none()
            && self.category.is_none()
            && !self.unread
            && !self.read
            && !self.starred
            && !self.important
            && !self.attachment
    }

    fn matches(&self, email: &Email) -> bool {
        if self.is_empty() {
            return true;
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
        if let Some(from) = &self.from {
            let hay = format!("{} {}", email.from.name, email.from.email).to_lowercase();
            if !hay.contains(from) {
                return false;
            }
        }
        if let Some(to) = &self.to {
            let hay = email
                .to
                .iter()
                .chain(email.cc.iter())
                .map(|c| format!("{} {}", c.name, c.email))
                .collect::<Vec<_>>()
                .join(" ")
                .to_lowercase();
            if !hay.contains(to) {
                return false;
            }
        }
        if let Some(subject) = &self.subject {
            if !email.subject.to_lowercase().contains(subject) {
                return false;
            }
        }
        if let Some(category) = &self.category {
            if email.category.to_lowercase() != *category {
                return false;
            }
        }
        if let Some(label) = &self.label {
            if !email.labels.iter().any(|l| l.to_lowercase().contains(label)) {
                return false;
            }
        }
        if !self.terms.is_empty() {
            let mut hay = String::new();
            hay.push_str(&email.subject);
            hay.push(' ');
            hay.push_str(&email.body_md);
            hay.push(' ');
            hay.push_str(&email.from.name);
            hay.push(' ');
            hay.push_str(&email.from.email);
            for c in email.to.iter().chain(email.cc.iter()) {
                hay.push(' ');
                hay.push_str(&c.name);
                hay.push(' ');
                hay.push_str(&c.email);
            }
            for a in &email.attachments {
                hay.push(' ');
                hay.push_str(&a.name);
            }
            for l in &email.labels {
                hay.push(' ');
                hay.push_str(l);
            }
            let hay = hay.to_lowercase();
            if !self.terms.iter().all(|t| hay.contains(t)) {
                return false;
            }
        }
        true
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

fn lookup_name(email: &str, emails: &[Email]) -> Option<String> {
    let needle = email.to_lowercase();
    for e in emails {
        for c in std::iter::once(&e.from).chain(e.to.iter()).chain(e.cc.iter()) {
            if c.email.to_lowercase() == needle && !c.name.trim().is_empty() {
                return Some(c.name.clone());
            }
        }
    }
    None
}

fn contact_from_raw(raw: &str, emails: &[Email], strict: bool) -> Option<Contact> {
    let (name, email) = split_recipient(raw);
    if email.is_empty() {
        return if strict { None } else { Some(Contact::new(name, "")) };
    }
    let valid = email.contains('@') && !email.contains(char::is_whitespace);
    if !valid {
        return if strict { None } else { Some(Contact::new(format!("{} {}", name, email).trim(), "")) };
    }
    let final_name = if name.is_empty() {
        lookup_name(&email, emails).unwrap_or_default()
    } else {
        name
    };
    Some(Contact::new(final_name, email))
}

fn parse_recipients_strict(list: &[String], emails: &[Email]) -> Vec<Contact> {
    let mut out: Vec<Contact> = Vec::new();
    for raw in list {
        if raw.trim().is_empty() {
            continue;
        }
        if let Some(c) = contact_from_raw(raw, emails, true) {
            if !out.iter().any(|x| x.email.eq_ignore_ascii_case(&c.email)) {
                out.push(c);
            }
        }
    }
    out
}

fn parse_recipients_lenient(list: &[String], emails: &[Email]) -> Vec<Contact> {
    let mut out: Vec<Contact> = Vec::new();
    for raw in list {
        if raw.trim().is_empty() {
            continue;
        }
        if let Some(c) = contact_from_raw(raw, emails, false) {
            if !out.iter().any(|x| x.email.eq_ignore_ascii_case(&c.email) && x.name == c.name) {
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
            if !email.body_md.trim().is_empty() {
                assert!(content.contains(email.body_md.lines().next().unwrap_or("")));
            }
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
            .bulk(BulkRequest { ids: draft_thread.email_ids.clone(), action: "delete".into(), label: None })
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
        let res = store.bulk(BulkRequest { ids: ids.clone(), action: "markRead".into(), label: None }).unwrap();
        assert_eq!(res.updated, ids.len());
        assert!(store.get_thread("t-q4-review").unwrap().messages.iter().all(|e| e.read));
        let inbox = store.list_threads(&ThreadQuery { folder: Some("inbox".into()), ..Default::default() });
        assert!(inbox.iter().all(|t| t.unread_count == 0 || t.id != "t-q4-review"));

        // Star + label
        store.bulk(BulkRequest { ids: ids.clone(), action: "unstar".into(), label: None }).unwrap();
        assert!(!store.get_thread("t-q4-review").unwrap().messages.iter().any(|e| e.starred));
        store.bulk(BulkRequest { ids: ids.clone(), action: "star".into(), label: None }).unwrap();
        store.bulk(BulkRequest { ids: ids.clone(), action: "addLabel".into(), label: Some("travel".into()) }).unwrap();
        let t = store.get_thread("t-q4-review").unwrap();
        assert!(t.messages.iter().all(|e| e.starred && e.labels.iter().any(|l| l == "travel")));

        // Archive moves the markdown file
        store.bulk(BulkRequest { ids: ids.clone(), action: "archive".into(), label: None }).unwrap();
        let archived = store.get_thread("t-q4-review").unwrap();
        assert!(archived.messages.iter().all(|e| e.folder == "archive"));
        for e in &archived.messages {
            assert!(dir.path().join("vault").join("mail/archive").join(format!("{}.md", e.id)).exists());
            assert!(!dir.path().join("vault").join("mail/inbox").join(format!("{}.md", e.id)).exists());
        }

        // Trash then permanent delete
        store.bulk(BulkRequest { ids: ids.clone(), action: "trash".into(), label: None }).unwrap();
        let trash = store.list_threads(&ThreadQuery { folder: Some("trash".into()), ..Default::default() });
        assert!(trash.iter().any(|t| t.id == "t-q4-review"));
        let del = store.bulk(BulkRequest { ids: ids.clone(), action: "delete".into(), label: None }).unwrap();
        assert_eq!(del.deleted.len(), ids.len());
        assert!(store.get_thread("t-q4-review").is_err());
        // Index was persisted.
        let reopened = Store::open(dir.path(), None, true).unwrap();
        assert!(reopened.get_thread("t-q4-review").is_err());
    }

    #[test]
    fn send_creates_sent_markdown_and_joins_reply_thread() {
        let (dir, store) = test_store();
        let reply = store
            .send(SendRequest {
                to: vec![],
                cc: vec![],
                bcc: vec![],
                subject: String::new(),
                body_md: "謝謝，我週四會開場。\n\nAlex".into(),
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
                to: vec!["new.person@example.com".into(), "Maya Chen <maya@northstar.studio>".into()],
                cc: vec![],
                bcc: vec![],
                subject: "Hello".into(),
                body_md: "Body".into(),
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
            to: vec!["not-an-email".into()],
            cc: vec![],
            bcc: vec![],
            subject: "x".into(),
            body_md: "y".into(),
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
                to: vec![],
                cc: vec![],
                bcc: vec![],
                subject: String::new(),
                body_md: String::new(),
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
        let res = store.bulk(BulkRequest { ids: vec![draft2.id.clone()], action: "delete".into(), label: None }).unwrap();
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
                to: vec![],
                cc: vec![],
                bcc: vec![],
                subject: String::new(),
                body_md: String::new(),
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
        store.store_office_result(&claims, &new_bytes).unwrap();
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
        store.store_office_result(&claims, &edited).unwrap();
        let (info, path) = store.upload(&uploaded.id).unwrap();
        assert_eq!(info.size, edited.len() as u64);
        assert_eq!(fs::read(path).unwrap(), edited);

        // Mode participates in the document key so view/edit sessions don't share cache.
        let edit_session = store.create_upload_editor_session(&uploaded.id, Some("edit")).unwrap();
        assert!(edit_session.can_edit);
        assert_ne!(edit_session.config["document"]["key"], key);
    }
}
