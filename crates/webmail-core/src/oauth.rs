//! Microsoft (Hotmail / Outlook.com personal account) OAuth2 support.
//!
//! Personal Microsoft accounts no longer accept password / app-password
//! IMAP+SMTP authentication; OAuth2 (XOAUTH2 SASL) is mandatory. This
//! module owns the whole token lifecycle so every mail path (sync, IDLE,
//! move, flag write-back, .eml re-fetch, forward, RSVP, send) resolves
//! credentials the same way:
//!
//! * authorization-code + PKCE (S256) against the `consumers` tenant,
//! * access-token caching with a process-wide single-flight refresh lock
//!   (concurrent callers share one token-endpoint request),
//! * refresh-token rotation persisted atomically through a registered
//!   [`TokenPersister`] (the store) before the new access token is used,
//! * `invalid_grant` (revoked / expired consent) surfaced as an explicit
//!   "please sign in with Microsoft again" error and persisted as
//!   `microsoftNeedsRelogin` so the UI can show it.
//!
//! Token storage: tokens live in `data/settings.json` next to the mail
//! password. On Windows they are encrypted with DPAPI
//! (`CryptProtectData`, current-user scope) before writing, so a copied
//! settings file (or a manual backup of it) does not carry usable tokens
//! to another user/machine. On other platforms they are stored in plain
//! text like the password (settings.json is chmod 600 on Unix); treat any
//! copy/backup of settings.json as a secret. Tokens are never returned
//! by the API.

use crate::settings::AccountSettings;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock, RwLock, Weak};
use std::time::Duration;

/// Delegated scopes for personal Outlook.com IMAP + SMTP. `offline_access`
/// yields the refresh token; `openid email profile` yields an id_token
/// whose claims identify the signed-in account.
pub const MICROSOFT_SCOPES: &str = "https://outlook.office.com/IMAP.AccessAsUser.All \
    https://outlook.office.com/SMTP.Send offline_access openid email profile";

pub const DEFAULT_OAUTH_BASE: &str = "https://login.microsoftonline.com/consumers/oauth2/v2.0";

/// Env override for the authorize/token endpoint base. Intended for tests
/// (local mock token server); only https or loopback http is accepted so
/// a stray environment cannot silently redirect tokens to a third party.
pub const OAUTH_BASE_ENV: &str = "WEBMAILA_MS_OAUTH_BASE_URL";

pub const RELOGIN_MESSAGE: &str =
    "Microsoft 授權已過期或被撤銷，請到「帳號與郵件伺服器」設定重新使用 Microsoft 帳號登入";

/// Refresh this many seconds before the access token actually expires.
const EXPIRY_SKEW_SECS: i64 = 120;

#[derive(Clone, Debug)]
pub struct OAuthTokens {
    pub access_token: String,
    pub refresh_token: String,
    /// Unix seconds.
    pub expires_at: i64,
    /// Email claim from the id_token (authorization-code flow only).
    pub account_email: Option<String>,
}

#[derive(Clone, Debug)]
pub struct OAuthError {
    pub message: String,
    /// True for `invalid_grant`: consent revoked/expired, user must
    /// sign in again. Other failures (network, 5xx) are transient.
    pub invalid_grant: bool,
}

impl std::fmt::Display for OAuthError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.message)
    }
}

impl OAuthError {
    fn msg(message: impl Into<String>) -> Self {
        Self { message: message.into(), invalid_grant: false }
    }
}

/// Endpoint base URL (no trailing slash).
pub fn oauth_base_url() -> String {
    match std::env::var(OAUTH_BASE_ENV) {
        Ok(raw) => {
            let base = raw.trim().trim_end_matches('/').to_string();
            if base.starts_with("https://")
                || base.starts_with("http://127.0.0.1")
                || base.starts_with("http://localhost")
                || base.starts_with("http://[::1]")
            {
                base
            } else {
                eprintln!(
                    "[webmaila] 警告：{OAUTH_BASE_ENV} 不是 https 或 loopback 位址，已忽略並改用 Microsoft 官方端點"
                );
                DEFAULT_OAUTH_BASE.to_string()
            }
        }
        Err(_) => DEFAULT_OAUTH_BASE.to_string(),
    }
}

// ---------------------------------------------------------------------------
// PKCE / state / authorize URL
// ---------------------------------------------------------------------------

fn base64_url_encode(bytes: &[u8]) -> String {
    const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::with_capacity(bytes.len() * 4 / 3 + 4);
    for chunk in bytes.chunks(3) {
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        let n = ((b[0] as u32) << 16) | ((b[1] as u32) << 8) | b[2] as u32;
        out.push(ALPHABET[(n >> 18) as usize & 63] as char);
        out.push(ALPHABET[(n >> 12) as usize & 63] as char);
        if chunk.len() > 1 {
            out.push(ALPHABET[(n >> 6) as usize & 63] as char);
        }
        if chunk.len() > 2 {
            out.push(ALPHABET[n as usize & 63] as char);
        }
    }
    out
}

fn base64_decode(input: &str) -> Option<Vec<u8>> {
    fn value(c: u8) -> Option<u32> {
        match c {
            b'A'..=b'Z' => Some((c - b'A') as u32),
            b'a'..=b'z' => Some((c - b'a' + 26) as u32),
            b'0'..=b'9' => Some((c - b'0' + 52) as u32),
            b'+' | b'-' => Some(62),
            b'/' | b'_' => Some(63),
            _ => None,
        }
    }
    let bytes: Vec<u8> = input.bytes().filter(|b| *b != b'=' && !b.is_ascii_whitespace()).collect();
    let mut out = Vec::with_capacity(bytes.len() * 3 / 4);
    for chunk in bytes.chunks(4) {
        if chunk.len() < 2 {
            return None;
        }
        let mut n: u32 = 0;
        for (i, c) in chunk.iter().enumerate() {
            n |= value(*c)? << (18 - 6 * i);
        }
        out.push((n >> 16) as u8);
        if chunk.len() > 2 {
            out.push((n >> 8) as u8);
        }
        if chunk.len() > 3 {
            out.push(n as u8);
        }
    }
    Some(out)
}

fn random_token() -> String {
    // Two v4 UUIDs (122 random bits each from the OS RNG via uuid) hashed
    // together: a 43-char base64url string, valid as a PKCE verifier
    // (43-128 unreserved chars) and as an OAuth `state` value.
    let mut hasher = Sha256::new();
    hasher.update(uuid::Uuid::new_v4().as_bytes());
    hasher.update(uuid::Uuid::new_v4().as_bytes());
    base64_url_encode(&hasher.finalize())
}

pub struct PkcePair {
    pub verifier: String,
    pub challenge: String,
}

pub fn new_pkce_pair() -> PkcePair {
    let verifier = random_token();
    let challenge = base64_url_encode(&Sha256::digest(verifier.as_bytes()));
    PkcePair { verifier, challenge }
}

pub fn new_state() -> String {
    random_token()
}

pub fn authorize_url(
    base: &str,
    client_id: &str,
    redirect_uri: &str,
    state: &str,
    code_challenge: &str,
    login_hint: &str,
) -> String {
    use percent_encoding::{utf8_percent_encode, AsciiSet, NON_ALPHANUMERIC};
    // RFC 3986 unreserved characters stay literal (state/challenge are
    // base64url and may contain - and _).
    const QUERY_ENCODE: &AsciiSet = &NON_ALPHANUMERIC
        .remove(b'-')
        .remove(b'_')
        .remove(b'.')
        .remove(b'~');
    let enc = |v: &str| utf8_percent_encode(v, QUERY_ENCODE).to_string();
    let mut url = format!(
        "{base}/authorize?client_id={}&response_type=code&redirect_uri={}&response_mode=query\
         &scope={}&state={}&code_challenge={}&code_challenge_method=S256&prompt=select_account",
        enc(client_id),
        enc(redirect_uri),
        enc(MICROSOFT_SCOPES),
        enc(state),
        enc(code_challenge),
    );
    if !login_hint.trim().is_empty() {
        url.push_str(&format!("&login_hint={}", enc(login_hint.trim())));
    }
    url
}

// ---------------------------------------------------------------------------
// Token endpoint
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
struct TokenResponse {
    access_token: Option<String>,
    refresh_token: Option<String>,
    expires_in: Option<i64>,
    id_token: Option<String>,
    error: Option<String>,
    error_description: Option<String>,
}

fn http_client() -> &'static reqwest::blocking::Client {
    static CLIENT: OnceLock<reqwest::blocking::Client> = OnceLock::new();
    CLIENT.get_or_init(|| {
        reqwest::blocking::Client::builder()
            .timeout(Duration::from_secs(30))
            .build()
            .unwrap_or_else(|_| reqwest::blocking::Client::new())
    })
}

fn post_token(base: &str, form: &[(&str, &str)]) -> Result<TokenResponse, OAuthError> {
    let response = http_client()
        .post(format!("{base}/token"))
        .form(form)
        .send()
        .map_err(|e| OAuthError::msg(format!("無法連線到 Microsoft 登入服務：{e}")))?;
    let status = response.status();
    let body: TokenResponse = response
        .json()
        .map_err(|e| OAuthError::msg(format!("Microsoft 登入服務回應無法解析（HTTP {status}）：{e}")))?;
    if let Some(error) = &body.error {
        let invalid_grant = error == "invalid_grant";
        let detail = body
            .error_description
            .as_deref()
            .unwrap_or(error.as_str())
            .lines()
            .next()
            .unwrap_or(error.as_str())
            .to_string();
        return Err(OAuthError {
            message: if invalid_grant {
                format!("{RELOGIN_MESSAGE}（{detail}）")
            } else {
                format!("Microsoft 登入失敗（{error}）：{detail}")
            },
            invalid_grant,
        });
    }
    if !status.is_success() {
        return Err(OAuthError::msg(format!(
            "Microsoft 登入服務回應 HTTP {status}，請稍後再試"
        )));
    }
    Ok(body)
}

fn tokens_from_response(body: TokenResponse, fallback_refresh: &str) -> Result<OAuthTokens, OAuthError> {
    let access_token = body
        .access_token
        .filter(|t| !t.is_empty())
        .ok_or_else(|| OAuthError::msg("Microsoft 登入服務未回傳 access token"))?;
    // Microsoft rotates refresh tokens; when a response omits one the
    // previous token stays valid.
    let refresh_token = body
        .refresh_token
        .filter(|t| !t.is_empty())
        .unwrap_or_else(|| fallback_refresh.to_string());
    if refresh_token.is_empty() {
        return Err(OAuthError::msg(
            "Microsoft 登入服務未回傳 refresh token，請確認 App 註冊已加入 offline_access 權限",
        ));
    }
    let expires_at = chrono::Utc::now().timestamp() + body.expires_in.unwrap_or(3600).max(60);
    let account_email = body.id_token.as_deref().and_then(email_from_id_token);
    Ok(OAuthTokens { access_token, refresh_token, expires_at, account_email })
}

/// Extract the account email from an id_token. The token arrives directly
/// from Microsoft's token endpoint over TLS in response to our code
/// exchange, so decoding the claims without a separate signature check
/// is the standard confidential-channel practice (OIDC Core §3.1.3.7
/// allows skipping signature validation for direct TLS responses).
pub fn email_from_id_token(id_token: &str) -> Option<String> {
    let payload = id_token.split('.').nth(1)?;
    let bytes = base64_decode(payload)?;
    let claims: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
    for key in ["email", "preferred_username", "upn"] {
        if let Some(value) = claims.get(key).and_then(|v| v.as_str()) {
            let value = value.trim();
            if value.contains('@') {
                return Some(value.to_string());
            }
        }
    }
    None
}

/// Exchange an authorization code for tokens (PKCE public client, no
/// client secret).
pub fn exchange_code(
    base: &str,
    client_id: &str,
    code: &str,
    code_verifier: &str,
    redirect_uri: &str,
) -> Result<OAuthTokens, OAuthError> {
    let body = post_token(
        base,
        &[
            ("client_id", client_id),
            ("grant_type", "authorization_code"),
            ("code", code),
            ("redirect_uri", redirect_uri),
            ("code_verifier", code_verifier),
            ("scope", MICROSOFT_SCOPES),
        ],
    )?;
    tokens_from_response(body, "")
}

pub fn refresh_tokens(base: &str, client_id: &str, refresh_token: &str) -> Result<OAuthTokens, OAuthError> {
    let body = post_token(
        base,
        &[
            ("client_id", client_id),
            ("grant_type", "refresh_token"),
            ("refresh_token", refresh_token),
            ("scope", MICROSOFT_SCOPES),
        ],
    )?;
    tokens_from_response(body, refresh_token)
}

// ---------------------------------------------------------------------------
// Access-token cache + single-flight refresh + rotation persistence
// ---------------------------------------------------------------------------

/// Persistence hook for rotated tokens / relogin state. Implemented by
/// the store; registered once by the server at startup. Implementations
/// must only write when the stored account still matches
/// (`email` + `client_id`), so a stale refresh can never overwrite a
/// different account's tokens.
pub trait TokenPersister: Send + Sync {
    /// Persist rotated tokens. `Err` must surface to the caller (the
    /// rotated refresh token may already have invalidated the stored
    /// one); the token manager keeps the rotation pending and retries
    /// the write on the next token request instead of swallowing it.
    fn persist_oauth_tokens(
        &self,
        email: &str,
        client_id: &str,
        tokens: &OAuthTokens,
        needs_relogin: bool,
    ) -> Result<(), String>;
}

fn persister_slot() -> &'static RwLock<Option<Weak<dyn TokenPersister>>> {
    static SLOT: OnceLock<RwLock<Option<Weak<dyn TokenPersister>>>> = OnceLock::new();
    SLOT.get_or_init(|| RwLock::new(None))
}

/// Register the store that receives token-rotation write-backs. Held
/// weakly: a strong global reference would keep the store (and its
/// data-directory lock) alive after the owning instance shuts down.
pub fn register_token_persister(persister: Arc<dyn TokenPersister>) {
    *persister_slot().write().unwrap_or_else(|e| e.into_inner()) =
        Some(Arc::downgrade(&persister));
}

fn current_persister() -> Option<Arc<dyn TokenPersister>> {
    persister_slot()
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
        .and_then(|weak| weak.upgrade())
}

#[derive(Clone)]
struct CachedTokens {
    access_token: String,
    refresh_token: String,
    expires_at: i64,
    /// Rotation not yet written to settings.json (persist failed);
    /// retried before the cached access token is handed out again.
    persist_pending: bool,
}

/// Access tokens a mail server rejected (auth failure). A settings
/// snapshot may still carry the same token as "fresh"; without this
/// set, invalidate + retry would re-adopt the rejected token instead
/// of forcing a refresh. Bounded: oldest entries are dropped.
fn invalidated_tokens() -> &'static Mutex<Vec<String>> {
    static SET: OnceLock<Mutex<Vec<String>>> = OnceLock::new();
    SET.get_or_init(|| Mutex::new(Vec::new()))
}

fn is_invalidated(token: &str) -> bool {
    !token.is_empty()
        && invalidated_tokens()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .any(|t| t == token)
}

/// Mark an access token as rejected by IMAP/SMTP auth so the next
/// `ensure_access_token` forces a refresh instead of reusing it.
pub fn invalidate_access_token(access_token: &str) {
    if access_token.is_empty() {
        return;
    }
    let mut set = invalidated_tokens().lock().unwrap_or_else(|e| e.into_inner());
    if !set.iter().any(|t| t == access_token) {
        set.push(access_token.to_string());
        if set.len() > 16 {
            let excess = set.len() - 16;
            set.drain(..excess);
        }
    }
    // Expire matching cache entries (keeping their refresh tokens).
    let mut cache = token_cache().lock().unwrap_or_else(|e| e.into_inner());
    for cached in cache.values_mut() {
        if cached.access_token == access_token {
            cached.expires_at = 0;
        }
    }
}

fn token_cache() -> &'static Mutex<HashMap<(String, String), CachedTokens>> {
    static CACHE: OnceLock<Mutex<HashMap<(String, String), CachedTokens>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn cache_key(settings: &AccountSettings) -> (String, String) {
    (
        settings.microsoft_client_id.trim().to_string(),
        settings.email.trim().to_ascii_lowercase(),
    )
}

fn is_fresh(expires_at: i64) -> bool {
    expires_at > chrono::Utc::now().timestamp() + EXPIRY_SKEW_SECS
}

/// Refresh tokens explicitly forgotten (disconnect / account switch /
/// failed login probe). A settings snapshot taken before the forget
/// still carries the token; without this tombstone a stale
/// `ensure_access_token` would refresh it and re-cache the grant the
/// user just removed. Bounded like `invalidated_tokens`.
fn revoked_refresh_tokens() -> &'static Mutex<Vec<String>> {
    static SET: OnceLock<Mutex<Vec<String>>> = OnceLock::new();
    SET.get_or_init(|| Mutex::new(Vec::new()))
}

fn is_revoked_refresh(token: &str) -> bool {
    !token.is_empty()
        && revoked_refresh_tokens()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .any(|t| t == token)
}

/// Seed/refresh the cache after a successful interactive login so mail
/// paths do not immediately re-refresh.
pub fn remember_tokens(settings: &AccountSettings, tokens: &OAuthTokens) {
    // A fresh interactive login legitimises its refresh token again.
    revoked_refresh_tokens()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .retain(|t| t != &tokens.refresh_token);
    let mut cache = token_cache().lock().unwrap_or_else(|e| e.into_inner());
    cache.insert(
        cache_key(settings),
        CachedTokens {
            access_token: tokens.access_token.clone(),
            refresh_token: tokens.refresh_token.clone(),
            expires_at: tokens.expires_at,
            persist_pending: false,
        },
    );
}

/// Drop cached tokens (disconnect / account switch).
pub fn forget_tokens(settings: &AccountSettings) {
    if !settings.microsoft_refresh_token.is_empty() {
        let mut set = revoked_refresh_tokens().lock().unwrap_or_else(|e| e.into_inner());
        if !set.iter().any(|t| t == &settings.microsoft_refresh_token) {
            set.push(settings.microsoft_refresh_token.clone());
            if set.len() > 16 {
                let excess = set.len() - 16;
                set.drain(..excess);
            }
        }
    }
    let mut cache = token_cache().lock().unwrap_or_else(|e| e.into_inner());
    cache.remove(&cache_key(settings));
}

/// Resolve a usable Microsoft access token for `settings`, refreshing
/// (single-flight) and persisting rotation when needed. This is the one
/// entry point every IMAP/SMTP path uses in OAuth mode.
pub fn ensure_access_token(settings: &AccountSettings) -> Result<String, String> {
    ensure_access_token_with_base(settings, &oauth_base_url())
}

fn ensure_access_token_with_base(settings: &AccountSettings, base: &str) -> Result<String, String> {
    if settings.microsoft_client_id.trim().is_empty() {
        return Err(
            "尚未填寫 Microsoft 應用程式（client）ID，請到「帳號與郵件伺服器」設定填寫後使用 Microsoft 帳號登入"
                .to_string(),
        );
    }
    if settings.microsoft_needs_relogin {
        return Err(RELOGIN_MESSAGE.to_string());
    }
    // Stale snapshot of a disconnected/switched grant: never refresh
    // or hand out a cached token for it.
    if is_revoked_refresh(&settings.microsoft_refresh_token) {
        return Err(
            "尚未使用 Microsoft 帳號登入，請到「帳號與郵件伺服器」設定點「使用 Microsoft 帳號登入」"
                .to_string(),
        );
    }
    // The cache lock is held across the refresh HTTP call: concurrent
    // mail operations wait and then reuse the refreshed token instead of
    // stampeding the token endpoint (and racing refresh-token rotation).
    let mut cache = token_cache().lock().unwrap_or_else(|e| e.into_inner());
    let key = cache_key(settings);
    let cached = cache.get(&key).cloned();
    // A settings snapshot taken after an interactive re-login carries a
    // newer access token than the cache; adopt it.
    if is_fresh(settings.microsoft_access_token_expires_at)
        && !settings.microsoft_access_token.is_empty()
        && !is_invalidated(&settings.microsoft_access_token)
        && cached
            .as_ref()
            .map(|c| settings.microsoft_access_token_expires_at > c.expires_at)
            .unwrap_or(true)
    {
        cache.insert(
            key.clone(),
            CachedTokens {
                access_token: settings.microsoft_access_token.clone(),
                refresh_token: settings.microsoft_refresh_token.clone(),
                expires_at: settings.microsoft_access_token_expires_at,
                persist_pending: false,
            },
        );
        return Ok(settings.microsoft_access_token.clone());
    }
    if let Some(cached) = &cached {
        if is_fresh(cached.expires_at)
            && !cached.access_token.is_empty()
            && !is_invalidated(&cached.access_token)
        {
            if cached.persist_pending {
                // Retry the failed rotation write before handing the
                // token out again; still failing is a loud error, not
                // a silent risk of losing the rotated refresh token.
                let tokens = OAuthTokens {
                    access_token: cached.access_token.clone(),
                    refresh_token: cached.refresh_token.clone(),
                    expires_at: cached.expires_at,
                    account_email: None,
                };
                match current_persister() {
                    Some(persister) => {
                        persister.persist_oauth_tokens(
                            &settings.email,
                            settings.microsoft_client_id.trim(),
                            &tokens,
                            false,
                        )?;
                        if let Some(entry) = cache.get_mut(&key) {
                            entry.persist_pending = false;
                        }
                    }
                    None => {
                        if let Some(entry) = cache.get_mut(&key) {
                            entry.persist_pending = false;
                        }
                    }
                }
            }
            return Ok(cached.access_token.clone());
        }
    }
    // Prefer the cache's refresh token: it is the newest after rotation,
    // while a caller's settings snapshot may still hold the previous one.
    let refresh_token = cached
        .as_ref()
        .map(|c| c.refresh_token.clone())
        .filter(|t| !t.is_empty())
        .unwrap_or_else(|| settings.microsoft_refresh_token.clone());
    if refresh_token.is_empty() {
        return Err(
            "尚未使用 Microsoft 帳號登入，請到「帳號與郵件伺服器」設定點「使用 Microsoft 帳號登入」"
                .to_string(),
        );
    }
    match refresh_tokens(base, settings.microsoft_client_id.trim(), &refresh_token) {
        Ok(tokens) => {
            // Persist rotation before handing the token out; if the
            // process dies first, the stored (previous) refresh token
            // may already be invalidated by Microsoft. A failed write
            // is NOT swallowed: the rotation stays pending in cache
            // (retried on the next request) and this call errors so
            // the user sees the storage problem immediately.
            let mut persist_pending = false;
            let mut persist_error: Option<String> = None;
            if let Some(persister) = current_persister() {
                if let Err(err) = persister.persist_oauth_tokens(
                    &settings.email,
                    settings.microsoft_client_id.trim(),
                    &tokens,
                    false,
                ) {
                    persist_pending = true;
                    persist_error = Some(err);
                }
            }
            cache.insert(
                key,
                CachedTokens {
                    access_token: tokens.access_token.clone(),
                    refresh_token: tokens.refresh_token.clone(),
                    expires_at: tokens.expires_at,
                    persist_pending,
                },
            );
            if let Some(err) = persist_error {
                return Err(format!(
                    "Microsoft 授權已更新，但寫入本機設定失敗（{err}）；已保留在記憶體並會在下次收發信時重試寫入，請確認 data 目錄可寫入後再試"
                ));
            }
            Ok(tokens.access_token)
        }
        Err(err) => {
            if err.invalid_grant {
                cache.remove(&key);
                if let Some(persister) = current_persister() {
                    let cleared = OAuthTokens {
                        access_token: String::new(),
                        refresh_token: String::new(),
                        expires_at: 0,
                        account_email: None,
                    };
                    if let Err(err) = persister.persist_oauth_tokens(
                        &settings.email,
                        settings.microsoft_client_id.trim(),
                        &cleared,
                        true,
                    ) {
                        eprintln!(
                            "[webmaila] 警告：Microsoft 授權失效狀態寫入 settings.json 失敗：{err}"
                        );
                    }
                }
            }
            Err(err.message)
        }
    }
}

// ---------------------------------------------------------------------------
// XOAUTH2 SASL payload (IMAP AUTHENTICATE / SMTP AUTH)
// ---------------------------------------------------------------------------

/// `user=<email>\x01auth=Bearer <token>\x01\x01`
pub fn xoauth2_payload(user: &str, access_token: &str) -> Vec<u8> {
    format!("user={user}\x01auth=Bearer {access_token}\x01\x01").into_bytes()
}

pub struct Xoauth2Authenticator {
    payload: Vec<u8>,
}

impl Xoauth2Authenticator {
    pub fn new(user: &str, access_token: &str) -> Self {
        Self { payload: xoauth2_payload(user, access_token) }
    }
}

impl imap::Authenticator for Xoauth2Authenticator {
    type Response = Vec<u8>;
    fn process(&self, _challenge: &[u8]) -> Vec<u8> {
        self.payload.clone()
    }
}

// ---------------------------------------------------------------------------
// At-rest protection for tokens in settings.json
// ---------------------------------------------------------------------------

const DPAPI_PREFIX: &str = "dpapi:";

/// Encrypt a token for storage. Windows: DPAPI (current user). Other
/// platforms: returned unchanged (documented plain-text storage).
pub fn protect_secret(plain: &str) -> String {
    if plain.is_empty() || plain.starts_with(DPAPI_PREFIX) {
        return plain.to_string();
    }
    #[cfg(windows)]
    {
        if let Some(encrypted) = dpapi::protect(plain.as_bytes()) {
            return format!("{DPAPI_PREFIX}{}", base64_url_encode(&encrypted));
        }
        eprintln!("[webmaila] 警告：DPAPI 加密失敗，Microsoft token 將以明文存入 settings.json");
    }
    plain.to_string()
}

/// Decrypt a stored token. `Err` when a DPAPI blob cannot be decrypted
/// (different Windows user/machine, corrupt file): the caller clears the
/// tokens and asks the user to sign in again instead of failing to start.
pub fn unprotect_secret(stored: &str) -> Result<String, String> {
    let Some(encoded) = stored.strip_prefix(DPAPI_PREFIX) else {
        return Ok(stored.to_string());
    };
    #[cfg(windows)]
    {
        let bytes = base64_decode(encoded).ok_or("token 編碼損壞")?;
        let plain = dpapi::unprotect(&bytes).ok_or("DPAPI 解密失敗（可能換了 Windows 使用者或電腦）")?;
        String::from_utf8(plain).map_err(|_| "token 內容損壞".to_string())
    }
    #[cfg(not(windows))]
    {
        let _ = encoded;
        Err("此 token 以 Windows DPAPI 加密，無法在此平台解密".to_string())
    }
}

#[cfg(windows)]
mod dpapi {
    //! Minimal DPAPI FFI (crypt32) — avoids pulling the large `windows`
    //! crate for two calls.
    use std::ffi::c_void;
    use std::ptr;

    #[repr(C)]
    struct DataBlob {
        cb_data: u32,
        pb_data: *mut u8,
    }

    #[link(name = "crypt32")]
    extern "system" {
        fn CryptProtectData(
            p_data_in: *const DataBlob,
            sz_data_descr: *const u16,
            p_optional_entropy: *const DataBlob,
            pv_reserved: *mut c_void,
            p_prompt_struct: *mut c_void,
            dw_flags: u32,
            p_data_out: *mut DataBlob,
        ) -> i32;
        fn CryptUnprotectData(
            p_data_in: *const DataBlob,
            ppsz_data_descr: *mut *mut u16,
            p_optional_entropy: *const DataBlob,
            pv_reserved: *mut c_void,
            p_prompt_struct: *mut c_void,
            dw_flags: u32,
            p_data_out: *mut DataBlob,
        ) -> i32;
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn LocalFree(h_mem: *mut c_void) -> *mut c_void;
    }

    /// CRYPTPROTECT_UI_FORBIDDEN: never show UI from a background server.
    const UI_FORBIDDEN: u32 = 0x1;

    fn run(protect: bool, input: &[u8]) -> Option<Vec<u8>> {
        let in_blob = DataBlob {
            cb_data: input.len() as u32,
            pb_data: input.as_ptr() as *mut u8,
        };
        let mut out_blob = DataBlob { cb_data: 0, pb_data: ptr::null_mut() };
        let ok = unsafe {
            if protect {
                CryptProtectData(
                    &in_blob,
                    ptr::null(),
                    ptr::null(),
                    ptr::null_mut(),
                    ptr::null_mut(),
                    UI_FORBIDDEN,
                    &mut out_blob,
                )
            } else {
                CryptUnprotectData(
                    &in_blob,
                    ptr::null_mut(),
                    ptr::null(),
                    ptr::null_mut(),
                    ptr::null_mut(),
                    UI_FORBIDDEN,
                    &mut out_blob,
                )
            }
        };
        if ok == 0 || out_blob.pb_data.is_null() {
            return None;
        }
        let bytes = unsafe {
            std::slice::from_raw_parts(out_blob.pb_data, out_blob.cb_data as usize).to_vec()
        };
        unsafe { LocalFree(out_blob.pb_data as *mut c_void) };
        Some(bytes)
    }

    pub fn protect(input: &[u8]) -> Option<Vec<u8>> {
        run(true, input)
    }

    pub fn unprotect(input: &[u8]) -> Option<Vec<u8>> {
        run(false, input)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn xoauth2_payload_format() {
        assert_eq!(
            xoauth2_payload("user@hotmail.com", "TOKEN"),
            b"user=user@hotmail.com\x01auth=Bearer TOKEN\x01\x01".to_vec()
        );
        let auth = Xoauth2Authenticator::new("a@outlook.com", "T");
        use imap::Authenticator as _;
        assert_eq!(auth.process(b""), xoauth2_payload("a@outlook.com", "T"));
    }

    #[test]
    fn pkce_challenge_is_s256_of_verifier() {
        let pair = new_pkce_pair();
        assert_eq!(pair.verifier.len(), 43);
        assert_eq!(
            pair.challenge,
            base64_url_encode(&Sha256::digest(pair.verifier.as_bytes()))
        );
        assert_ne!(new_state(), new_state());
    }

    #[test]
    fn authorize_url_carries_pkce_state_and_scopes() {
        let url = authorize_url(
            DEFAULT_OAUTH_BASE,
            "client-123",
            "http://localhost:8091/api/oauth/microsoft/callback",
            "state-xyz",
            "challenge-abc",
            "user@hotmail.com",
        );
        assert!(url.starts_with("https://login.microsoftonline.com/consumers/oauth2/v2.0/authorize?"));
        assert!(url.contains("code_challenge_method=S256"));
        assert!(url.contains("state=state-xyz"));
        assert!(url.contains("IMAP.AccessAsUser.All"));
        assert!(url.contains("SMTP.Send"));
        assert!(url.contains("offline_access"));
    }

    #[test]
    fn id_token_email_claims() {
        let payload = base64_url_encode(
            br#"{"email":"User@Hotmail.com","preferred_username":"other@hotmail.com"}"#,
        );
        let jwt = format!("header.{payload}.signature");
        assert_eq!(email_from_id_token(&jwt).as_deref(), Some("User@Hotmail.com"));
        let payload = base64_url_encode(br#"{"preferred_username":"only@outlook.com"}"#);
        assert_eq!(
            email_from_id_token(&format!("h.{payload}.s")).as_deref(),
            Some("only@outlook.com")
        );
        assert_eq!(email_from_id_token("not-a-jwt"), None);
    }

    #[test]
    fn protect_unprotect_roundtrip() {
        let stored = protect_secret("refresh-token-value");
        #[cfg(windows)]
        {
            assert!(stored.starts_with("dpapi:"));
            assert!(!stored.contains("refresh-token-value"));
        }
        assert_eq!(unprotect_secret(&stored).unwrap(), "refresh-token-value");
        assert_eq!(unprotect_secret("").unwrap(), "");
        assert!(unprotect_secret("dpapi:!!!not-base64!!!").is_err());
    }

    /// Minimal mock Microsoft token endpoint on loopback. `handler`
    /// receives the form body and returns (status, JSON body).
    fn mock_token_server(
        handler: impl Fn(&str) -> (u16, String) + Send + Sync + 'static,
    ) -> (String, Arc<AtomicUsize>) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let hits = Arc::new(AtomicUsize::new(0));
        let hits_thread = hits.clone();
        let handler = Arc::new(handler);
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { continue };
                let handler = handler.clone();
                let hits = hits_thread.clone();
                std::thread::spawn(move || {
                    let mut buf = Vec::new();
                    let mut chunk = [0u8; 4096];
                    let mut content_length = 0usize;
                    let mut header_end = None;
                    loop {
                        let n = stream.read(&mut chunk).unwrap_or(0);
                        if n == 0 {
                            break;
                        }
                        buf.extend_from_slice(&chunk[..n]);
                        if header_end.is_none() {
                            if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                                header_end = Some(pos + 4);
                                let head = String::from_utf8_lossy(&buf[..pos]).to_lowercase();
                                for line in head.lines() {
                                    if let Some(v) = line.strip_prefix("content-length:") {
                                        content_length = v.trim().parse().unwrap_or(0);
                                    }
                                }
                            }
                        }
                        if let Some(end) = header_end {
                            if buf.len() >= end + content_length {
                                break;
                            }
                        }
                    }
                    let body = header_end
                        .map(|end| String::from_utf8_lossy(&buf[end..]).to_string())
                        .unwrap_or_default();
                    hits.fetch_add(1, Ordering::SeqCst);
                    let (status, json) = handler(&body);
                    let response = format!(
                        "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{json}",
                        json.len()
                    );
                    let _ = stream.write_all(response.as_bytes());
                });
            }
        });
        (format!("http://127.0.0.1:{port}"), hits)
    }

    fn oauth_settings(email: &str) -> AccountSettings {
        AccountSettings {
            email: email.to_string(),
            auth_mode: "microsoftOAuth2".to_string(),
            microsoft_client_id: "client-123".to_string(),
            microsoft_refresh_token: "refresh-1".to_string(),
            ..AccountSettings::default()
        }
    }

    #[test]
    fn exchange_code_and_refresh_rotation_via_mock() {
        let id_payload = base64_url_encode(br#"{"email":"user@hotmail.com"}"#);
        let (base, hits) = mock_token_server(move |body| {
            if body.contains("grant_type=authorization_code") {
                assert!(body.contains("code_verifier="));
                assert!(body.contains("code=the-code"));
                (
                    200,
                    format!(
                        r#"{{"access_token":"access-1","refresh_token":"refresh-1","expires_in":3600,"id_token":"h.{id_payload}.s"}}"#
                    ),
                )
            } else {
                assert!(body.contains("grant_type=refresh_token"));
                assert!(body.contains("refresh_token=refresh-1"));
                (
                    200,
                    r#"{"access_token":"access-2","refresh_token":"refresh-2","expires_in":3600}"#
                        .to_string(),
                )
            }
        });
        let tokens = exchange_code(
            &base,
            "client-123",
            "the-code",
            "verifier",
            "http://localhost:8091/api/oauth/microsoft/callback",
        )
        .unwrap();
        assert_eq!(tokens.access_token, "access-1");
        assert_eq!(tokens.account_email.as_deref(), Some("user@hotmail.com"));
        let rotated = refresh_tokens(&base, "client-123", &tokens.refresh_token).unwrap();
        assert_eq!(rotated.access_token, "access-2");
        assert_eq!(rotated.refresh_token, "refresh-2");
        assert_eq!(hits.load(Ordering::SeqCst), 2);
    }

    /// Persister registration is process-global; serialize the tests
    /// that register one so they cannot steal each other's calls.
    fn persister_test_lock() -> std::sync::MutexGuard<'static, ()> {
        static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
        LOCK.get_or_init(|| Mutex::new(())).lock().unwrap_or_else(|e| e.into_inner())
    }

    struct RecordingPersister {
        calls: Mutex<Vec<(String, String, bool)>>,
        fail_next: Mutex<bool>,
    }
    impl RecordingPersister {
        fn new() -> Self {
            Self { calls: Mutex::new(Vec::new()), fail_next: Mutex::new(false) }
        }
    }
    impl TokenPersister for RecordingPersister {
        fn persist_oauth_tokens(
            &self,
            email: &str,
            _client_id: &str,
            tokens: &OAuthTokens,
            needs_relogin: bool,
        ) -> Result<(), String> {
            let mut fail = self.fail_next.lock().unwrap();
            if *fail {
                *fail = false;
                return Err("disk full (probe)".to_string());
            }
            drop(fail);
            self.calls.lock().unwrap().push((
                email.to_string(),
                tokens.refresh_token.clone(),
                needs_relogin,
            ));
            Ok(())
        }
    }

    #[test]
    fn concurrent_refresh_is_single_flight_and_persists_rotation() {
        let _guard = persister_test_lock();
        let (base, hits) = mock_token_server(|_body| {
            std::thread::sleep(Duration::from_millis(200));
            (
                200,
                r#"{"access_token":"access-fresh","refresh_token":"refresh-rotated","expires_in":3600}"#
                    .to_string(),
            )
        });
        let persister = Arc::new(RecordingPersister::new());
        register_token_persister(persister.clone());
        let settings = Arc::new(oauth_settings("concurrent@hotmail.com"));
        let threads: Vec<_> = (0..8)
            .map(|_| {
                let settings = settings.clone();
                let base = base.clone();
                std::thread::spawn(move || ensure_access_token_with_base(&settings, &base))
            })
            .collect();
        for thread in threads {
            assert_eq!(thread.join().unwrap().unwrap(), "access-fresh");
        }
        assert_eq!(hits.load(Ordering::SeqCst), 1, "refresh must be single-flight");
        let calls = persister.calls.lock().unwrap();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].1, "refresh-rotated");
        assert!(!calls[0].2);
    }

    #[test]
    fn invalid_grant_marks_relogin() {
        let _guard = persister_test_lock();
        let (base, _hits) = mock_token_server(|_body| {
            (
                400,
                r#"{"error":"invalid_grant","error_description":"AADSTS700082: refresh token expired"}"#
                    .to_string(),
            )
        });
        let persister = Arc::new(RecordingPersister::new());
        register_token_persister(persister.clone());
        let settings = oauth_settings("revoked@hotmail.com");
        let err = ensure_access_token_with_base(&settings, &base).unwrap_err();
        assert!(err.contains("重新使用 Microsoft 帳號登入"), "{err}");
        let calls = persister.calls.lock().unwrap();
        assert_eq!(calls.len(), 1);
        assert!(calls[0].2, "needs_relogin persisted");
        assert_eq!(calls[0].1, "", "tokens cleared");
    }

    #[test]
    fn persist_failure_surfaces_and_retries_on_next_request() {
        let _guard = persister_test_lock();
        let (base, hits) = mock_token_server(|_body| {
            (
                200,
                r#"{"access_token":"access-persist","refresh_token":"refresh-persist","expires_in":3600}"#
                    .to_string(),
            )
        });
        let persister = Arc::new(RecordingPersister::new());
        *persister.fail_next.lock().unwrap() = true;
        register_token_persister(persister.clone());
        let settings = oauth_settings("persist-fail@hotmail.com");
        // First request: rotation happened but the write failed; the
        // error must surface instead of handing out the token quietly.
        let err = ensure_access_token_with_base(&settings, &base).unwrap_err();
        assert!(err.contains("寫入本機設定失敗"), "{err}");
        // Second request retries the pending write (no new refresh)
        // and then returns the cached token.
        let token = ensure_access_token_with_base(&settings, &base).unwrap();
        assert_eq!(token, "access-persist");
        assert_eq!(hits.load(Ordering::SeqCst), 1, "retry must not re-refresh");
        let calls = persister.calls.lock().unwrap();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].1, "refresh-persist");
    }

    #[test]
    fn probe_forgotten_refresh_token_cannot_resurrect_via_stale_snapshot() {
        let _guard = persister_test_lock();
        let (base, hits) = mock_token_server(|_body| {
            (200, r#"{"access_token":"access-zombie","refresh_token":"refresh-zombie","expires_in":3600}"#.to_string())
        });
        let persister = Arc::new(RecordingPersister::new());
        register_token_persister(persister);
        let mut settings = oauth_settings("disconnect@hotmail.com");
        settings.microsoft_refresh_token = "refresh-disconnected".to_string();
        // Disconnect forgets the grant; a stale settings snapshot taken
        // before disconnect must not refresh (and re-cache) it afterwards.
        forget_tokens(&settings);
        let err = ensure_access_token_with_base(&settings, &base).unwrap_err();
        assert!(!err.is_empty());
        assert_eq!(hits.load(Ordering::SeqCst), 0, "disconnected grant must not hit token endpoint");
    }

    #[test]
    fn invalidated_access_token_forces_refresh() {
        let _guard = persister_test_lock();
        let (base, hits) = mock_token_server(|_body| {
            (
                200,
                r#"{"access_token":"access-after-reject","refresh_token":"refresh-after","expires_in":3600}"#
                    .to_string(),
            )
        });
        let persister = Arc::new(RecordingPersister::new());
        register_token_persister(persister);
        let mut settings = oauth_settings("rejected@hotmail.com");
        // Snapshot carries a "fresh" token the server just rejected.
        settings.microsoft_access_token = "access-rejected".to_string();
        settings.microsoft_access_token_expires_at =
            chrono::Utc::now().timestamp() + 3600;
        invalidate_access_token("access-rejected");
        let token = ensure_access_token_with_base(&settings, &base).unwrap();
        assert_eq!(token, "access-after-reject");
        assert_eq!(hits.load(Ordering::SeqCst), 1, "must refresh, not reuse rejected token");
    }
}
