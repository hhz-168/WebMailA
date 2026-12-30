use axum::body::Body;
use axum::extract::{DefaultBodyLimit, FromRequest, FromRequestParts, Multipart, Path, Query, Request, State};
use axum::http::request::Parts;
use axum::middleware::{self, Next};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use percent_encoding::{utf8_percent_encode, NON_ALPHANUMERIC};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tower::ServiceExt;
use tower_http::services::{ServeDir, ServeFile};
use webmail_core::idle::SyncCoordinator;
use webmail_core::mailio;
use webmail_core::media::render_media;
use webmail_core::mailio::{RawEml, RawEmlError};
use webmail_core::model::{
    Attachment, Email, FolderCreateRequest, FolderDeleteRequest, FolderOpResult,
    FolderRenameRequest, LabelInfo, LabelRequest, MoveToFolderRequest, ThreadDetail,
};
use webmail_core::office::{OfficeError, OnlyOfficeConfig};
use webmail_core::settings::{PublicSettings, SettingsUpdate};
use webmail_core::store::StoreError;
use webmail_core::{BulkQueryRequest, BulkRequest, DraftRequest, SendRequest, Store, ThreadQuery};

mod office_page;

#[derive(Clone)]
pub struct AppState {
    pub store: Arc<Store>,
    pub http: reqwest::Client,
    pub sync: Arc<SyncCoordinator>,
    /// Serializes RSVP replies so a double-click (or two tabs) cannot
    /// send two METHOD:REPLY mails for the same invite; the second
    /// request observes the recorded RSVP state and becomes a no-op.
    pub rsvp_lock: Arc<tokio::sync::Mutex<()>>,
    /// Per-attachment OnlyOffice callback locks: callbacks for one
    /// attachment are downloaded + stored in arrival order, so a slow
    /// stale download cannot finish after (and overwrite) a newer
    /// save. Keyed by `email_id/attachment_id`.
    pub office_locks: Arc<std::sync::Mutex<std::collections::HashMap<String, Arc<tokio::sync::Mutex<()>>>>>,
    /// In-flight Microsoft OAuth2 authorizations keyed by `state`.
    /// Entries are single-use (removed on callback, success or not)
    /// and expire after 10 minutes.
    pub oauth_pending: Arc<std::sync::Mutex<std::collections::HashMap<String, PendingMicrosoftAuth>>>,
}

/// One pending Microsoft authorization-code flow.
pub struct PendingMicrosoftAuth {
    code_verifier: String,
    redirect_uri: String,
    email: String,
    client_id: String,
    expires_at: std::time::Instant,
}

impl AppState {
    pub fn new(store: Arc<Store>) -> Self {
        // Token rotation / relogin state write-back goes through the store.
        webmail_core::oauth::register_token_persister(store.clone());
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(90))
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        Self {
            store,
            http,
            sync: Arc::new(SyncCoordinator::new()),
            rsvp_lock: Arc::new(tokio::sync::Mutex::new(())),
            office_locks: Arc::new(std::sync::Mutex::new(std::collections::HashMap::new())),
            oauth_pending: Arc::new(std::sync::Mutex::new(std::collections::HashMap::new())),
        }
    }
}

/// Build the full application router. When `static_dir` contains `index.html`, unknown
/// non-API paths fall back to the SPA entry point. Without it (embedded desktop backend),
/// the root returns a short JSON service notice.
pub fn build_router(store: Arc<Store>, static_dir: Option<PathBuf>) -> Router {
    let state = AppState::new(store);
    // IMAP IDLE push sync (no-op when autoSync is off / IMAP unconfigured).
    state.sync.start(state.store.clone());
    let api = api_router().fallback(api_not_found);
    let app: Router<AppState> = Router::new().nest("/api", api);

    let app = match static_dir {
        Some(dir) if dir.join("index.html").is_file() => app
            .fallback(move |req: Request| {
                let dir = dir.clone();
                async move { serve_static(dir, req).await }
            })
            .with_state(state),
        Some(dir) => {
            let message = format!(
                "WebMailA API 已啟動，但找不到前端靜態檔：{}。請先執行 pnpm --dir web build，或設定正確的 WEBMAIL_STATIC_DIR。",
                dir.display()
            );
            app.fallback(move || {
                let message = message.clone();
                async move { (StatusCode::SERVICE_UNAVAILABLE, Json(json!({ "error": message }))) }
            })
            .with_state(state)
        }
        None => app.fallback(root_notice).with_state(state),
    };
    // Outermost layers so they also cover the SPA fallback / static files.
    app.layer(middleware::from_fn(security_headers))
        .layer(middleware::from_fn(host_origin_guard))
}

/// Content-Security-Policy + nosniff on every response except the
/// OnlyOffice editor page (it loads the Document Server's scripts and
/// frames; its own page is generated by office_page). The SPA needs:
/// inline styles (Svelte), remote images only after user opt-in
/// (img-src http/https), the OnlyOffice iframe on a local port
/// (frame-src localhost), and blob/data for attachment previews.
async fn security_headers(req: Request, next: Next) -> Response {
    let is_office_editor = req.uri().path() == "/api/office/editor";
    let mut resp = next.run(req).await;
    let headers = resp.headers_mut();
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    if !is_office_editor && !headers.contains_key(header::CONTENT_SECURITY_POLICY) {
        headers.insert(
            header::CONTENT_SECURITY_POLICY,
            HeaderValue::from_static(
                "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline';                  img-src 'self' data: blob: http: https:; font-src 'self' data:;                  connect-src 'self' http://localhost:* http://127.0.0.1:* ws://localhost:* ws://127.0.0.1:*;                  frame-src 'self' http://localhost:* http://127.0.0.1:*;                  object-src 'none'; base-uri 'self'; form-action 'self'",
            ),
        );
    }
    resp
}

// ---------------------------------------------------------------------------
// Host / Origin guard (DNS-rebinding + cross-site request protection)
//
// This API has no authentication; it is safe only because it binds
// loopback. A malicious website could still POST to http://127.0.0.1:PORT
// (simple requests need no preflight) or use DNS rebinding to read
// responses. So: the Host header must name a loopback host (plus any
// WEBMAIL_ALLOWED_HOSTS entries, e.g. a reverse-proxy hostname), and a
// browser Origin, when present, must be same-origin with Host.
//
// Exceptions, both deliberate:
// * Tauri webview origins (tauri://localhost on macOS/Linux,
//   http(s)://tauri.localhost on Windows) are cross-origin to the embedded
//   127.0.0.1 backend by construction; they get a narrow CORS allowance
//   (exact origin echo, never `*`).
// * /api/office/download and /api/office/callback are called
//   server-to-server by the OnlyOffice Document Server (Host may be a
//   Docker service name) and are already gated by signed JWTs.
// A request with neither Host nor Origin (non-browser local client) is
// allowed; browsers always send Host, and rebinding sends the attacker's.
// ---------------------------------------------------------------------------

fn allowed_hosts() -> &'static Vec<String> {
    static HOSTS: std::sync::OnceLock<Vec<String>> = std::sync::OnceLock::new();
    HOSTS.get_or_init(|| {
        let mut hosts = vec![
            "localhost".to_string(),
            "127.0.0.1".to_string(),
            "::1".to_string(),
        ];
        if let Ok(extra) = std::env::var("WEBMAIL_ALLOWED_HOSTS") {
            for entry in extra.split(',') {
                let entry = entry.trim().trim_matches(['[', ']']).to_ascii_lowercase();
                // Tolerate host:port and trailing-dot spellings in config.
                let entry = entry.strip_suffix('.').unwrap_or(&entry).to_string();
                let entry = match entry.rsplit_once(':') {
                    Some((host, port))
                        if !host.contains(':')
                            && !port.is_empty()
                            && port.chars().all(|c| c.is_ascii_digit()) =>
                    {
                        host.to_string()
                    }
                    _ => entry,
                };
                if !entry.is_empty() && !hosts.contains(&entry) {
                    hosts.push(entry);
                }
            }
        }
        hosts
    })
}

/// Strict (hostname, port) parse for Host/Origin authorities.
/// Malformed authorities (extra colon segments, non-numeric or signed
/// ports, userinfo, empty labels) are rejected instead of being
/// leniently reinterpreted into a loopback match.
fn authority_host_port(authority: &str, default_port: u16) -> Option<(String, u16)> {
    let authority = authority.trim();
    if authority.is_empty() || authority.contains('@') {
        return None;
    }
    let parse_port = |raw: &str| -> Option<u16> {
        if raw.is_empty() || !raw.chars().all(|c| c.is_ascii_digit()) {
            return None;
        }
        raw.parse::<u16>().ok()
    };
    if let Some(rest) = authority.strip_prefix('[') {
        let end = rest.find(']')?;
        let host = &rest[..end];
        host.parse::<std::net::Ipv6Addr>().ok()?;
        let tail = &rest[end + 1..];
        let port = if tail.is_empty() {
            default_port
        } else {
            parse_port(tail.strip_prefix(':')?)?
        };
        return Some((host.to_ascii_lowercase(), port));
    }
    let (host, port) = match authority.split_once(':') {
        Some((host, raw_port)) => {
            if raw_port.contains(':') {
                return None;
            }
            (host, parse_port(raw_port)?)
        }
        None => (authority, default_port),
    };
    let host = host.strip_suffix('.').unwrap_or(host);
    if host.is_empty()
        || host.len() > 253
        || !host.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && label
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        })
    {
        return None;
    }
    Some((host.to_ascii_lowercase(), port))
}

fn is_tauri_origin(origin: &str) -> bool {
    matches!(
        origin.trim().trim_end_matches('/').to_ascii_lowercase().as_str(),
        "tauri://localhost" | "http://tauri.localhost" | "https://tauri.localhost"
    )
}

/// True when `origin` (scheme://authority) is same-origin with `host`.
fn origin_matches_host(origin: &str, host: &str) -> bool {
    let Some((scheme, authority)) = origin.trim().split_once("://") else {
        return false;
    };
    let default_port = if scheme.eq_ignore_ascii_case("https") {
        443
    } else if scheme.eq_ignore_ascii_case("http") {
        80
    } else {
        return false;
    };
    // An Origin is scheme://authority with at most a trailing slash.
    let authority = match authority.strip_suffix('/') {
        Some(stripped) => stripped,
        None => authority,
    };
    if authority.contains('/') {
        return false;
    }
    // Host has no scheme; assume the origin's scheme for its default port.
    match (
        authority_host_port(authority, default_port),
        authority_host_port(host, default_port),
    ) {
        (Some(origin_hp), Some(host_hp)) => origin_hp == host_hp,
        _ => false,
    }
}

async fn host_origin_guard(req: Request, next: Next) -> Response {
    let path = req.uri().path().to_string();
    if matches!(path.as_str(), "/api/office/download" | "/api/office/callback") {
        return next.run(req).await;
    }
    let host = req
        .headers()
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty());
    let origin = req
        .headers()
        .get(header::ORIGIN)
        .and_then(|v| v.to_str().ok())
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty());

    if let Some(host) = &host {
        let hostname = authority_host_port(host, 80).map(|(name, _)| name);
        if hostname
            .as_deref()
            .map(|name| !allowed_hosts().iter().any(|allowed| allowed == name))
            .unwrap_or(true)
        {
            return error_json(
                StatusCode::FORBIDDEN,
                "Host 不在允許清單（僅限 localhost；反向代理部署請設定 WEBMAIL_ALLOWED_HOSTS）",
            );
        }
    }
    if let Some(origin) = &origin {
        if is_tauri_origin(origin) {
            // CORS preflight from the Tauri webview.
            if req.method() == axum::http::Method::OPTIONS
                && req.headers().contains_key(header::ACCESS_CONTROL_REQUEST_METHOD)
            {
                let mut resp = StatusCode::NO_CONTENT.into_response();
                let headers = resp.headers_mut();
                if let Ok(value) = HeaderValue::from_str(origin) {
                    headers.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, value);
                }
                headers.insert(
                    header::ACCESS_CONTROL_ALLOW_METHODS,
                    HeaderValue::from_static("GET, POST, PUT, DELETE, OPTIONS"),
                );
                headers.insert(
                    header::ACCESS_CONTROL_ALLOW_HEADERS,
                    HeaderValue::from_static("content-type"),
                );
                headers.insert(
                    header::ACCESS_CONTROL_MAX_AGE,
                    HeaderValue::from_static("600"),
                );
                headers.insert(header::VARY, HeaderValue::from_static("Origin"));
                return resp;
            }
            let mut resp = next.run(req).await;
            if let Ok(value) = HeaderValue::from_str(origin) {
                resp.headers_mut()
                    .insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, value);
            }
            resp.headers_mut()
                .insert(header::VARY, HeaderValue::from_static("Origin"));
            return resp;
        }
        match &host {
            Some(host) if origin_matches_host(origin, host) => {}
            _ => {
                return error_json(
                    StatusCode::FORBIDDEN,
                    "Origin 與 Host 不同源，已拒絕（跨站請求保護）",
                );
            }
        }
    }
    next.run(req).await
}

/// Serve built frontend files with SPA fallback. HTML entry points are always revalidated so a
/// rebuilt UI is picked up immediately; Vite's content-hashed `/assets/*` can be cached forever.
async fn serve_static(dir: PathBuf, req: axum::extract::Request) -> Response {
    let path = req.uri().path().to_string();
    let svc = ServeDir::new(&dir).not_found_service(ServeFile::new(dir.join("index.html")));
    let mut resp = match svc.oneshot(req).await {
        Ok(resp) => resp,
        Err(err) => match err {},
    };
    let cache = if path.starts_with("/assets/") {
        "public, max-age=31536000, immutable"
    } else {
        "no-cache, no-store, must-revalidate"
    };
    resp.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static(cache));
    resp.map(Body::new)
}

async fn root_notice() -> Json<Value> {
    Json(json!({
        "service": "WebMailA API",
        "version": env!("CARGO_PKG_VERSION"),
        "hint": "API 位於 /api；桌面版的前端由 Tauri 提供，Web 版請設定 WEBMAIL_STATIC_DIR 指向建置後的 dist。"
    }))
}

async fn api_not_found() -> Response {
    error_json(StatusCode::NOT_FOUND, "找不到 API 路徑")
}

fn api_router() -> Router<AppState> {
    Router::new()
        .route("/health", get(health))
        .route("/bootstrap", get(bootstrap))
        .route("/labels", post(create_label))
        .route("/labels/{id}", put(update_label).delete(delete_label))
        .route("/threads", get(list_threads))
        .route("/threads/{id}", get(get_thread))
        .route("/emails/import-eml", post(import_eml).layer(DefaultBodyLimit::max(50 * 1024 * 1024)))
        .route("/vault/rebuild-index", post(rebuild_index))
        .route("/emails/bulk", post(bulk))
        .route("/emails/bulk-query", post(bulk_query))
        .route("/emails/send", post(send_mail))
        .route("/emails/draft", post(save_draft))
        .route("/uploads", post(upload_file).layer(DefaultBodyLimit::max(50 * 1024 * 1024)))
        .route("/uploads/{id}", get(upload_preview))
        .route("/settings", get(get_settings).put(update_settings))
        .route("/settings/test", post(test_settings))
        .route("/oauth/microsoft/start", post(microsoft_oauth_start))
        .route("/oauth/microsoft/callback", get(microsoft_oauth_callback))
        .route("/oauth/microsoft/disconnect", post(microsoft_oauth_disconnect))
        .route("/sync", post(sync_mailbox))
        .route("/sync/status", get(sync_status))
        .route("/imap/folders", get(imap_folders_saved).post(imap_folders_for_settings))
        .route("/imap/folders/create", post(create_imap_folder))
        .route("/imap/folders/rename", post(rename_imap_folder))
        .route("/imap/folders/delete", post(delete_imap_folder))
        .route("/emails/move-to-folder", post(move_to_folder))
        .route("/emails/{id}/markdown", get(email_markdown))
        .route("/emails/{id}/html", get(email_html))
        .route("/emails/{id}/eml", get(email_eml))
        .route("/emails/{id}/forward-original", post(forward_original))
        .route("/emails/{id}/rsvp", post(rsvp))
        .route("/emails/{email_id}/attachments/{attachment_id}", get(attachment))
        .route(
            "/emails/{email_id}/attachments/{attachment_id}/stage",
            post(stage_attachment),
        )
        .route("/media/{key}", get(media))
        .route("/office/editor", get(office_editor))
        .route("/office/download", get(office_download))
        .route("/office/callback", post(office_callback))
}

// ---------------------------------------------------------------------------
// API extractors with uniform Chinese JSON errors
//
// Axum's built-in Json/Query/Path rejections are English plain text
// (400 syntax / 422 data / 413 too large / 415 content type). The UI
// surfaces `error` from JSON, so every extractor rejection is mapped to
// the same `{ "error": "..." }` shape as handler errors, keeping the
// original status code. Unknown query parameters are still ignored by
// the query structs that do not deny them; structs with
// `deny_unknown_fields` (e.g. ThreadQuery, shared with bulk-query JSON)
// reject them as a Chinese 400 instead.
// ---------------------------------------------------------------------------

/// Convert an axum extractor rejection into Chinese JSON, preserving
/// its status code (400/413/415/422).
async fn rejection_response(rejection: impl IntoResponse) -> Response {
    let resp = rejection.into_response();
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), 8192)
        .await
        .unwrap_or_default();
    let detail = String::from_utf8_lossy(&bytes).trim().to_string();
    let message = match status {
        StatusCode::PAYLOAD_TOO_LARGE => {
            format!("請求內容過大，已拒絕（{detail}）")
        }
        StatusCode::UNSUPPORTED_MEDIA_TYPE => {
            format!("不支援的內容類型（{detail}），請使用 application/json")
        }
        StatusCode::UNPROCESSABLE_ENTITY => {
            format!("請求資料格式錯誤：{detail}")
        }
        _ => format!("請求參數錯誤：{detail}"),
    };
    error_json(status, message)
}

struct ApiJson<T>(T);

impl<T, S> FromRequest<S> for ApiJson<T>
where
    T: serde::de::DeserializeOwned + Send,
    S: Send + Sync,
{
    type Rejection = Response;

    async fn from_request(req: Request, state: &S) -> Result<Self, Response> {
        match Json::<T>::from_request(req, state).await {
            Ok(Json(value)) => Ok(ApiJson(value)),
            Err(rejection) => Err(rejection_response(rejection).await),
        }
    }
}

struct ApiQuery<T>(T);

impl<T, S> FromRequestParts<S> for ApiQuery<T>
where
    T: serde::de::DeserializeOwned + Send,
    S: Send + Sync,
{
    type Rejection = Response;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Response> {
        match Query::<T>::from_request_parts(parts, state).await {
            Ok(Query(value)) => Ok(ApiQuery(value)),
            Err(rejection) => Err(rejection_response(rejection).await),
        }
    }
}

struct ApiPath<T>(T);

impl<T, S> FromRequestParts<S> for ApiPath<T>
where
    T: serde::de::DeserializeOwned + Send,
    S: Send + Sync,
{
    type Rejection = Response;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Response> {
        match Path::<T>::from_request_parts(parts, state).await {
            Ok(Path(value)) => Ok(ApiPath(value)),
            Err(rejection) => Err(rejection_response(rejection).await),
        }
    }
}

/// Per-request id cap for bulk / move-to-folder. The core allows 100k
/// (bulk-query over a whole folder), but an explicit id list this large
/// is a client bug or abuse; reject it up front with a clear message
/// instead of doing the work.
const MAX_IDS_PER_REQUEST: usize = 10_000;

fn ids_limit_error(count: usize) -> Option<Response> {
    if count > MAX_IDS_PER_REQUEST {
        Some(error_json(
            StatusCode::BAD_REQUEST,
            format!(
                "一次最多操作 {MAX_IDS_PER_REQUEST} 封郵件，請分批操作（本次送出 {count} 封）"
            ),
        ))
    } else {
        None
    }
}

/// Error line for mail that belongs to a previous account. Such mail
/// must never be mutated local-only (the user would believe the server
/// copy changed too) nor written back to the current account's server.
fn foreign_account_error(email: &Email) -> String {
    format!(
        "「{}」未變更：此信屬於其他帳號（切換帳號前的郵件），未變更；切回原帳號後再操作",
        email.subject
    )
}

/// True when the stored settings still name the same account as the
/// snapshot an operation started with. Checked again after taking the
/// exclusive sync lock, so an account switch while waiting for the
/// lock cannot make the operation run against the old account.
fn settings_account_unchanged(
    store: &Store,
    snapshot: &webmail_core::settings::AccountSettings,
) -> bool {
    store.settings().account_key() == snapshot.account_key()
}

const ACCOUNT_CHANGED_MESSAGE: &str =
    "帳號設定已變更（可能已切換帳號），本次操作未執行，請重新整理後再試";

fn error_json(status: StatusCode, message: impl Into<String>) -> Response {
    (status, Json(json!({ "error": message.into() }))).into_response()
}

fn store_error_response(err: StoreError) -> Response {
    match err {
        StoreError::EmailNotFound | StoreError::ThreadNotFound | StoreError::AttachmentNotFound => {
            error_json(StatusCode::NOT_FOUND, err.to_string())
        }
        StoreError::Invalid(_) => error_json(StatusCode::BAD_REQUEST, err.to_string()),
        StoreError::Conflict(_) => error_json(StatusCode::CONFLICT, err.to_string()),
        StoreError::Office(office_err) => match office_err {
            OfficeError::Disabled => error_json(StatusCode::SERVICE_UNAVAILABLE, office_err.to_string()),
            OfficeError::Unsupported | OfficeError::InvalidToken => error_json(StatusCode::BAD_REQUEST, office_err.to_string()),
            OfficeError::Signing(_) => error_json(StatusCode::INTERNAL_SERVER_ERROR, office_err.to_string()),
        },
        other => error_json(StatusCode::INTERNAL_SERVER_ERROR, other.to_string()),
    }
}

// ---------------------------------------------------------------------------
// Core API
// ---------------------------------------------------------------------------
fn enriched_sync_status(state: &AppState) -> webmail_core::idle::SyncStatus {
    let mut status = state.sync.status();
    status.label_sync_supported = state.store.label_sync_supported();
    status.pending_flag_ops = state.store.pending_flag_op_count();
    status.poll_interval_secs = state
        .store
        .settings()
        .poll_interval()
        .as_secs()
        .try_into()
        .unwrap_or(webmail_core::settings::DEFAULT_POLL_INTERVAL_SECS);
    status
}

/// Liveness only. Sync detail lives at /api/sync/status and vault
/// health in /api/bootstrap; health must stay minimal (it is the one
/// endpoint monitors poll) and uncacheable.
async fn health(State(state): State<AppState>) -> Response {
    let mut resp = Json(json!({
        "ok": true,
        "version": env!("CARGO_PKG_VERSION"),
        "onlyoffice": state.store.onlyoffice_enabled(),
        "vaultConfigured": true,
    }))
    .into_response();
    resp.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    resp
}

/// Import one uploaded .eml file as a local-only inbox message.
/// Same poison-mail caps as IMAP import; duplicates (same
/// Message-ID + content) are skipped, same-ID different content is
/// kept as a second message.
async fn import_eml(State(state): State<AppState>, mut multipart: Multipart) -> Response {
    loop {
        match multipart.next_field().await {
            Ok(Some(field)) => {
                let file_name = field.file_name().map(|s| s.to_string());
                if file_name.is_none() && field.name() != Some("file") {
                    continue;
                }
                let bytes = match field.bytes().await {
                    Ok(bytes) => bytes,
                    Err(err) => {
                        return error_json(
                            err.status(),
                            format!("讀取上傳內容失敗（可能超過 50MB 上限）：{err}"),
                        )
                    }
                };
                if bytes.is_empty() {
                    return error_json(StatusCode::BAD_REQUEST, "上傳的 .eml 檔案是空的");
                }
                let Some(msg) = mailio::parse_eml_bytes(&bytes) else {
                    return error_json(
                        StatusCode::BAD_REQUEST,
                        "無法解析這個檔案，請確認它是有效的 .eml（RFC 822）郵件",
                    );
                };
                let warnings = msg.warnings.clone();
                return match state.store.import_incoming(vec![msg]) {
                    Ok(report) => (
                        StatusCode::CREATED,
                        Json(json!({
                            "added": report.added,
                            "updated": report.updated,
                            "skipped": report.skipped,
                            "warnings": warnings,
                        })),
                    )
                        .into_response(),
                    Err(err) => store_error_response(err),
                };
            }
            Ok(None) => break,
            Err(err) => {
                return error_json(err.status(), format!("上傳格式錯誤（可能超過大小上限）：{err}"))
            }
        }
    }
    error_json(StatusCode::BAD_REQUEST, "沒有收到上傳的 .eml 檔案")
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RebuildIndexRequest {
    #[serde(default)]
    confirm: bool,
}

/// Rebuild index.json from vault .md front matter (recovery path).
/// Requires explicit confirm; the current index is backed up first.
async fn rebuild_index(
    State(state): State<AppState>,
    ApiJson(req): ApiJson<RebuildIndexRequest>,
) -> Response {
    if !req.confirm {
        return error_json(
            StatusCode::BAD_REQUEST,
            "重建 index 需要 confirm: true（重建前會先備份目前的 index.json）",
        );
    }
    let store = state.store.clone();
    match tokio::task::spawn_blocking(move || store.rebuild_index_from_vault(true)).await {
        Ok(Ok(report)) => Json(report).into_response(),
        Ok(Err(err)) => store_error_response(err),
        Err(err) => error_json(StatusCode::INTERNAL_SERVER_ERROR, format!("重建工作失敗：{err}")),
    }
}

/// Run a synchronous store operation on the blocking pool. Bootstrap /
/// list / bulk over a 20k mailbox take hundreds of ms (persist fsync
/// included); running them on async workers stalls every other
/// request (health, sync status) behind them. Lock semantics are
/// unchanged — the store's own RwLock still serializes writers; this
/// only moves the wait off the async runtime.
async fn run_store_blocking<T, F>(state: &AppState, f: F) -> Result<T, StoreError>
where
    T: Send + 'static,
    F: FnOnce(&Store) -> Result<T, StoreError> + Send + 'static,
{
    let store = state.store.clone();
    match tokio::task::spawn_blocking(move || f(&store)).await {
        Ok(result) => result,
        Err(err) => Err(StoreError::Invalid(format!("背景工作失敗：{err}"))),
    }
}

async fn bootstrap(State(state): State<AppState>) -> Response {
    match run_store_blocking(&state, |store| Ok(store.bootstrap())).await {
        Ok(boot) => Json(boot).into_response(),
        Err(err) => store_error_response(err),
    }
}

/// With `limit`/`cursor`/`offset` present, returns a ThreadPage
/// ({threads,total,nextCursor,hasMore}) for the virtualized list;
/// without them, the legacy bare array of all summaries.
async fn create_label(State(state): State<AppState>, ApiJson(req): ApiJson<LabelRequest>) -> Response {
    match state.store.create_label(req) {
        Ok(info) => (StatusCode::CREATED, Json::<LabelInfo>(info)).into_response(),
        Err(err) => store_error_response(err),
    }
}

/// Flush queued flag write-backs after a local mutation. Returns an
/// error message for the UI when the server write failed (the ops stay
/// queued and retry on the next sync; local state is already updated).
async fn flush_flag_ops(state: &AppState) -> Option<String> {
    let settings = state.store.settings();
    if !settings.imap_configured() || !settings.credential_ready() {
        return None;
    }
    if state.store.pending_flag_op_count() == 0 {
        return None;
    }
    let store = state.store.clone();
    let coordinator = state.sync.clone();
    match tokio::task::spawn_blocking(move || {
        coordinator.run_exclusive_blocking(|| {
            // Re-read settings inside the lock: the snapshot above may
            // name the previous account if the user switched while this
            // flush waited. Queued ops belong to the current account
            // (the queue is cleared on account switch, and foreign-mail
            // ops are dropped by the push itself), so pushing with the
            // fresh settings is the safe choice; never push with the
            // stale snapshot.
            let fresh = store.settings();
            if !fresh.imap_configured() || !fresh.credential_ready() {
                return Ok(mailio::FlagPushReport::default());
            }
            let _ = &settings;
            mailio::push_flag_ops(&store, &fresh)
        })
    })
    .await
    {
        Ok(Ok(report)) => {
            if report.errors.is_empty() {
                None
            } else if report.errors[0].contains("已捨棄") {
                // Dropped on purpose (e.g. previous-account mail): it
                // will NOT be retried, so do not claim otherwise.
                Some(report.errors[0].clone())
            } else {
                Some(format!(
                    "本機已更新，但同步到伺服器失敗，將於下次同步重試：{}",
                    report.errors[0]
                ))
            }
        }
        Ok(Err(message)) => Some(format!(
            "本機已更新，但同步到伺服器失敗，將於下次同步重試：{message}"
        )),
        Err(err) => Some(format!("旗標同步工作失敗：{err}")),
    }
}

async fn update_label(
    State(state): State<AppState>,
    ApiPath(id): ApiPath<String>,
    ApiJson(req): ApiJson<LabelRequest>,
) -> Response {
    match state.store.update_label(&id, req) {
        Ok(mut info) => {
            info.sync_error = flush_flag_ops(&state).await;
            Json::<LabelInfo>(info).into_response()
        }
        Err(err) => store_error_response(err),
    }
}

async fn delete_label(State(state): State<AppState>, ApiPath(id): ApiPath<String>) -> Response {
    match state.store.delete_label(&id) {
        Ok(mut result) => {
            result.sync_error = flush_flag_ops(&state).await;
            Json(result).into_response()
        }
        Err(err) => store_error_response(err),
    }
}

async fn list_threads(State(state): State<AppState>, ApiQuery(query): ApiQuery<ThreadQuery>) -> Response {
    // `mode=single` lists every message as its own row; absent or
    // `mode=thread` keeps the historical conversation grouping.
    if let Err(err) = query.validate_mode() {
        return store_error_response(err);
    }
    if query.limit.is_some() || query.cursor.is_some() || query.offset.is_some() {
        match run_store_blocking(&state, move |store| store.list_threads_page(&query)).await {
            Ok(page) => Json(page).into_response(),
            Err(err) => store_error_response(err),
        }
    } else {
        match run_store_blocking(&state, move |store| Ok(store.list_threads(&query))).await {
            Ok(threads) => Json(threads).into_response(),
            Err(err) => store_error_response(err),
        }
    }
}

/// Whole-filter mark-read/star. Mail from a previous account matched
/// by the query is excluded by the core and reported in `errors`
/// (never mutated local-only).
async fn bulk_query(State(state): State<AppState>, ApiJson(req): ApiJson<BulkQueryRequest>) -> Response {
    match run_store_blocking(&state, move |store| store.bulk_query(req)).await {
        Ok(mut result) => {
            if let Some(message) = flush_flag_ops(&state).await {
                result.sync_errors.push(message);
            }
            Json(result).into_response()
        }
        Err(err) => store_error_response(err),
    }
}

/// `?mode=single` reads one message by email id (the single-mode row
/// id); absent/`thread` reads the whole conversation by thread id.
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct ThreadDetailQuery {
    mode: Option<String>,
}

async fn get_thread(
    State(state): State<AppState>,
    ApiPath(id): ApiPath<String>,
    ApiQuery(query): ApiQuery<ThreadDetailQuery>,
) -> Response {
    let single = match query.mode.as_deref() {
        None | Some("thread") => false,
        Some("single") => true,
        Some(other) => {
            return store_error_response(StoreError::Invalid(format!(
                "不支援的顯示方式：{other}（可用 thread 或 single）"
            )));
        }
    };
    let result = run_store_blocking(&state, move |store| {
        if single {
            store.get_email_detail(&id)
        } else {
            store.get_thread(&id)
        }
    })
    .await;
    match result {
        Ok(detail) => Json::<ThreadDetail>(detail).into_response(),
        Err(err) => store_error_response(err),
    }
}

/// Outcome of one server-side move batch, decided inside the exclusive
/// sync lock from freshly read state.
struct ServerMoveBatch {
    outcomes: Vec<mailio::ServerMoveOutcome>,
    /// Already in the target folder (e.g. a concurrent request moved it
    /// first): idempotent success, no server command was issued.
    already_in_target: Vec<String>,
    /// Per-message refusals decided on the fresh read inside the lock
    /// (previous-account mail, ids that vanished while waiting).
    errors: Vec<String>,
}

/// Does a recorded server location belong to local view `view`?
/// Uses discovered defs when available, else the conventional-name
/// guess (Archive -> archive), so idempotence checks work before the
/// first folder discovery too.
fn location_matches_view(
    loc_folder: &str,
    view: &str,
    defs: &[webmail_core::model::ServerFolderDef],
) -> bool {
    if let Some(def) = defs
        .iter()
        .find(|d| webmail_core::model::folder_names_equal(&d.name, loc_folder))
    {
        return def.local_id == view;
    }
    webmail_core::model::local_folder_id(
        loc_folder,
        mailio::guess_special_use(loc_folder, None),
    ) == view
}

/// The view a move/delete operates on for one message: the
/// caller-supplied source view when this message actually lives
/// there, otherwise its primary folder. Self-sent mail (Sent +
/// INBOX locations, primary "sent") deleted from the inbox must
/// move only its INBOX copy; deciding by primary alone moved the
/// Sent copy to Deleted and left the INBOX copy behind.
fn effective_source_view(
    email: &webmail_core::model::Email,
    source_folder: Option<&str>,
    defs: &[webmail_core::model::ServerFolderDef],
) -> String {
    if let Some(source) = source_folder.map(str::trim).filter(|v| !v.is_empty()) {
        if email.folder == source
            || email
                .imap_locations
                .iter()
                .any(|loc| location_matches_view(&loc.folder, source, defs))
        {
            return source.to_string();
        }
    }
    email.folder.clone()
}

/// Run server moves for `ids` under the exclusive sync lock.
///
/// Everything that could have changed while waiting for the lock is
/// re-read inside it: the settings (an account switch aborts the batch
/// instead of operating on the old account), the messages themselves
/// (foreign-account mail is refused; mail already in the target folder
/// is an idempotent success, which is what makes concurrent duplicate
/// moves safe), and the server folder definitions.
async fn execute_server_moves(
    state: &AppState,
    settings: webmail_core::settings::AccountSettings,
    ids: Vec<String>,
    target: String,
    target_folder: Option<String>,
    delete_semantics: bool,
    source_folder: Option<String>,
) -> Result<ServerMoveBatch, String> {
    let store = state.store.clone();
    let coordinator = state.sync.clone();
    let joined = tokio::task::spawn_blocking(move || {
        coordinator.run_exclusive_blocking(|| {
            if !settings_account_unchanged(&store, &settings) {
                return Err(ACCOUNT_CHANGED_MESSAGE.to_string());
            }
            let current_key = settings.account_key();
            let defs = store.server_folders();
            // Re-resolve the exact target folder by local id in case it
            // was renamed while this batch waited for the lock.
            let target_folder = target_folder.as_ref().map(|fallback| {
                defs.iter()
                    .find(|d| d.local_id == target)
                    .map(|d| d.name.clone())
                    .unwrap_or_else(|| fallback.clone())
            });
            let mut batch = ServerMoveBatch {
                outcomes: Vec::new(),
                already_in_target: Vec::new(),
                errors: Vec::new(),
            };
            let mut items: Vec<mailio::ServerMoveItem> = Vec::new();
            let fresh_emails = store.emails_by_ids(&ids);
            let fresh_ids: std::collections::HashSet<&str> =
                fresh_emails.iter().map(|e| e.id.as_str()).collect();
            for id in &ids {
                if !fresh_ids.contains(id.as_str()) {
                    batch.errors.push(format!("not_found: {id}"));
                }
            }
            for email in fresh_emails {
                if email.belongs_to_other_account(&current_key) {
                    batch.errors.push(foreign_account_error(&email));
                    continue;
                }
                let source_view =
                    effective_source_view(&email, source_folder.as_deref(), &defs);
                // Delete outside trash/junk/drafts means "move to trash"
                // (same semantics as the local bulk action), judged by
                // the view being acted from: permanent delete from the
                // Deleted view removes every location even when the
                // primary folder is still "sent".
                let item_target = if delete_semantics
                    && target == "delete"
                    && !matches!(source_view.as_str(), "trash" | "junk" | "drafts")
                {
                    "trash".to_string()
                } else {
                    target.clone()
                };
                // Idempotent only when the local view is ALREADY the
                // target and a server copy really lives there. Mail
                // viewed from INBOX that also has a copy in the target
                // (Gmail INBOX + All Mail) is NOT done: the move must
                // still remove the INBOX (source-view) copy on the
                // server, which apply_server_moves does without
                // creating a duplicate in the target. Counting it as
                // moved here was a fake success.
                let already = item_target != "delete"
                    && source_view == item_target
                    && email
                        .imap_locations
                        .iter()
                        .any(|loc| location_matches_view(&loc.folder, &item_target, &defs));
                if already {
                    batch.already_in_target.push(email.id.clone());
                    continue;
                }
                items.push(mailio::ServerMoveItem {
                    email,
                    target: item_target,
                    target_folder: target_folder.clone(),
                    source_folder: Some(source_view),
                });
            }
            if !items.is_empty() {
                batch.outcomes = mailio::apply_server_moves(&settings, &defs, &items)?;
            }
            Ok(batch)
        })
    })
    .await;
    match joined {
        Ok(result) => result,
        Err(err) => Err(format!("伺服器搬移工作失敗：{err}")),
    }
}

/// Mirror successful server moves/deletes into the local vault.
fn apply_move_outcomes(
    state: &AppState,
    settings: &webmail_core::settings::AccountSettings,
    batch: ServerMoveBatch,
    result: &mut webmail_core::model::BulkResult,
) {
    result.sync_errors.extend(batch.errors);
    result.updated += batch.already_in_target.len();
    result.server_moved += batch.already_in_target.len();
    for outcome in batch.outcomes {
        if let Some(message) = outcome.error {
            result.sync_errors.push(message);
            continue;
        }
        result.server_moved += 1;
        if outcome.target == "delete" {
            match state.store.remove_emails(&[outcome.email_id.clone()]) {
                Ok(removed) => {
                    result.updated += removed.len();
                    result.deleted.extend(removed);
                }
                Err(err) => result.errors.push(err.to_string()),
            }
        } else {
            let note = outcome.new_location.clone();
            let max_before = outcome.target_max_uid_before;
            match state.store.apply_remote_move(
                &outcome.email_id,
                &outcome.target,
                &outcome.source_folder,
                outcome.new_location,
                Some(&outcome.source_view),
            ) {
                Ok(()) => {
                    result.updated += 1;
                    if let Some(loc) = &note {
                        mailio::note_moved_location(&state.store, settings, loc, max_before);
                    }
                }
                Err(err) => result.errors.push(err.to_string()),
            }
        }
    }
}

/// Bulk actions. Move/delete actions on synced mail are applied on the
/// IMAP server FIRST (UID MOVE / permanent delete); only successes are
/// mirrored locally, failures are reported per message and leave the
/// local copy untouched. Local/demo mail keeps the local-only behavior.
/// Mail from a previous account is never mutated at all (including
/// permanent delete, which would destroy the only local copy while the
/// user believes the server copy is gone too); it is reported in
/// `errors` and not counted in `updated`.
async fn bulk(State(state): State<AppState>, ApiJson(req): ApiJson<BulkRequest>) -> Response {
    if let Some(resp) = ids_limit_error(req.ids.len()) {
        return resp;
    }
    let move_target = match req.action.as_str() {
        "archive" => Some("archive"),
        "trash" => Some("trash"),
        "junk" => Some("junk"),
        "inbox" | "restore" => Some("inbox"),
        "delete" => Some("delete"),
        _ => None,
    };
    let settings = state.store.settings();
    let current_key = settings.account_key();
    let emails = state.store.emails_by_ids(&req.ids);
    let mut foreign_ids: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut foreign_errors: Vec<String> = Vec::new();
    for email in &emails {
        if email.belongs_to_other_account(&current_key) {
            foreign_ids.insert(email.id.clone());
            foreign_errors.push(foreign_account_error(email));
        }
    }
    let allowed_ids: Vec<String> = req
        .ids
        .iter()
        .filter(|id| !foreign_ids.contains(*id))
        .cloned()
        .collect();
    let server_sync = move_target.is_some()
        && settings.imap_configured()
        && settings.credential_ready();
    if !server_sync {
        let bulk_req = BulkRequest {
            ids: allowed_ids,
            action: req.action.clone(),
            label: req.label.clone(),
            source_folder: req.source_folder.clone(),
        };
        return match run_store_blocking(&state, move |store| store.bulk(bulk_req)).await {
            Ok(mut result) => {
                result.errors.extend(foreign_errors);
                // Read/star/label changes write back to the server
                // (\Seen/\Flagged/keywords); failures stay queued.
                if let Some(message) = flush_flag_ops(&state).await {
                    result.sync_errors.push(message);
                }
                Json(result).into_response()
            }
            Err(err) => store_error_response(err),
        };
    }
    let target = move_target.unwrap();
    let mut synced_ids: Vec<String> = Vec::new();
    let mut local_ids: Vec<String> = Vec::new();
    let mut known: std::collections::HashSet<String> = std::collections::HashSet::new();
    for email in &emails {
        if foreign_ids.contains(&email.id) {
            continue;
        }
        known.insert(email.id.clone());
        if email.imap_locations.is_empty() {
            local_ids.push(email.id.clone());
        } else {
            synced_ids.push(email.id.clone());
        }
    }
    // Ids not found locally are reported as not_found by the local path.
    for id in &allowed_ids {
        if !known.contains(id) {
            local_ids.push(id.clone());
        }
    }

    let mut result = webmail_core::model::BulkResult {
        errors: foreign_errors,
        ..Default::default()
    };
    if !synced_ids.is_empty() {
        match execute_server_moves(
            &state,
            settings.clone(),
            synced_ids,
            target.to_string(),
            None,
            target == "delete",
            req.source_folder.clone(),
        )
        .await
        {
            Ok(batch) => apply_move_outcomes(&state, &settings, batch, &mut result),
            // Whole-batch failure (incl. account changed): nothing was
            // mirrored locally.
            Err(message) => result.sync_errors.push(message),
        }
    }
    if !local_ids.is_empty() {
        let bulk_req = BulkRequest {
            ids: local_ids,
            action: req.action.clone(),
            label: req.label.clone(),
            source_folder: req.source_folder.clone(),
        };
        match run_store_blocking(&state, move |store| store.bulk(bulk_req)).await {
            Ok(local) => {
                result.updated += local.updated;
                result.deleted.extend(local.deleted);
                result.errors.extend(local.errors);
            }
            Err(err) => return store_error_response(err),
        }
    }
    Json(result).into_response()
}

/// finalize_send failed AFTER SMTP delivery: the mail is already out,
/// only the local Sent copy / draft consumption failed. The response
/// must say so plainly or the user will resend and duplicate it.
fn finalize_failure_response(delivered: bool, err: webmail_core::store::StoreError) -> Response {
    if delivered {
        error_json(
            StatusCode::INTERNAL_SERVER_ERROR,
            format!(
                "郵件已寄出，請勿重寄；但本機「已寄出」副本儲存失敗（{err}），草稿可能仍保留，請重新整理後確認，勿再次寄送同一封"
            ),
        )
    } else {
        store_error_response(err)
    }
}

async fn send_mail(State(state): State<AppState>, ApiJson(req): ApiJson<SendRequest>) -> Response {
    let prepared = match state.store.prepare_send(req) {
        Ok(prepared) => prepared,
        Err(err) => return store_error_response(err),
    };
    let settings = state.store.settings();
    let smtp_configured = settings.smtp_configured();
    let outgoing_attachments = if smtp_configured {
        match state.store.outgoing_attachments(&prepared.email) {
            Ok(items) => items,
            Err(err) => {
                state.store.discard_prepared_send(&prepared);
                return store_error_response(err);
            }
        }
    } else {
        Vec::new()
    };
    if smtp_configured && !settings_account_unchanged(&state.store, &settings) {
        state.store.discard_prepared_send(&prepared);
        return error_json(StatusCode::CONFLICT, ACCOUNT_CHANGED_MESSAGE);
    }
    let delivered = if smtp_configured {
        let email = prepared.email.clone();
        let in_reply_to = prepared.in_reply_to.clone();
        let task_settings = settings.clone();
        match tokio::task::spawn_blocking(move || {
            mailio::send_via_smtp(&task_settings, &email, in_reply_to.as_deref(), &outgoing_attachments)
        })
        .await
        {
            Ok(Ok(())) => true,
            Ok(Err(message)) => {
                state.store.discard_prepared_send(&prepared);
                return error_json(StatusCode::BAD_GATEWAY, message);
            }
            Err(err) => {
                state.store.discard_prepared_send(&prepared);
                return error_json(StatusCode::INTERNAL_SERVER_ERROR, format!("寄送工作失敗：{err}"));
            }
        }
    } else {
        false
    };
    match state.store.finalize_send(prepared) {
        Ok(email) => {
            let mut value = serde_json::to_value(&email).unwrap_or_else(|_| json!({}));
            if let Some(obj) = value.as_object_mut() {
                obj.insert("delivered".to_string(), Value::Bool(delivered));
                obj.insert("smtpConfigured".to_string(), Value::Bool(smtp_configured));
            }
            (StatusCode::CREATED, Json(value)).into_response()
        }
        Err(err) => finalize_failure_response(delivered, err),
    }
}

async fn save_draft(State(state): State<AppState>, ApiJson(req): ApiJson<DraftRequest>) -> Response {
    match state.store.save_draft(req) {
        Ok(email) => Json(email).into_response(),
        Err(err) => store_error_response(err),
    }
}

// ---------------------------------------------------------------------------
// Compose uploads (attachments + pasted inline images)
// ---------------------------------------------------------------------------
async fn upload_file(State(state): State<AppState>, mut multipart: Multipart) -> Response {
    loop {
        match multipart.next_field().await {
            Ok(Some(field)) => {
                let field_name = field.name().unwrap_or("").to_string();
                let file_name = field.file_name().map(|s| s.to_string());
                let mime = field.content_type().map(|s| s.to_string());
                if file_name.is_none() && field_name != "file" {
                    continue;
                }
                let bytes = match field.bytes().await {
                    Ok(bytes) => bytes,
                    Err(err) => {
                        return error_json(
                            err.status(),
                            format!("讀取上傳內容失敗（可能超過大小上限）：{err}"),
                        )
                    }
                };
                if bytes.is_empty() {
                    continue;
                }
                return match state.store.store_upload(file_name.as_deref(), mime.as_deref(), bytes.to_vec()) {
                    Ok(info) => (StatusCode::CREATED, Json(info)).into_response(),
                    Err(err) => store_error_response(err),
                };
            }
            Ok(None) => break,
            Err(err) => {
                return error_json(err.status(), format!("上傳格式錯誤（可能超過大小上限）：{err}"))
            }
        }
    }
    error_json(StatusCode::BAD_REQUEST, "沒有收到上傳的檔案")
}

async fn upload_preview(
    State(state): State<AppState>,
    headers: HeaderMap,
    ApiPath(id): ApiPath<String>,
    ApiQuery(params): ApiQuery<AttachmentParams>,
) -> Response {
    match state.store.upload(&id) {
        Ok((info, path)) => {
            let force_download = params.download.as_deref() == Some("1") || params.download.as_deref() == Some("true");
            let disposition = if !force_download && info.kind == "image" { "inline" } else { "attachment" };
            attachment_file_response(&headers, &info.name, &info.mime, path, disposition, "讀取上傳檔案").await
        }
        Err(err) => store_error_response(err),
    }
}

// ---------------------------------------------------------------------------
// Account settings (IMAP / SMTP)
// ---------------------------------------------------------------------------
async fn get_settings(State(state): State<AppState>) -> Json<PublicSettings> {
    Json(state.store.public_settings())
}

async fn update_settings(State(state): State<AppState>, ApiJson(req): ApiJson<SettingsUpdate>) -> Response {
    let before = state.store.settings();
    match state.store.update_settings(&req) {
        Ok(settings) => {
            if !before.microsoft_refresh_token.is_empty() && !settings.microsoft_connected {
                // Client ID / email changed and the grant was dropped:
                // the cached token must not resurrect it later.
                webmail_core::oauth::forget_tokens(&before);
            }
            // Reconnect watchers right away only when connection-
            // relevant settings changed. Poll interval / name /
            // remote-image saves apply live and must not drop IDLE.
            if webmail_core::idle::watch_relevant_change(&before, &state.store.settings()) {
                state.sync.notify_settings_changed();
            }
            Json(settings).into_response()
        }
        Err(err) => store_error_response(err),
    }
}

#[derive(Serialize)]
struct ProtocolCheck {
    ok: bool,
    #[serde(skip_serializing_if = "is_false")]
    skipped: bool,
    message: String,
}

fn is_false(value: &bool) -> bool {
    !*value
}

impl ProtocolCheck {
    fn ok(message: String) -> Self {
        Self { ok: true, skipped: false, message }
    }
    fn failed(message: impl Into<String>) -> Self {
        Self { ok: false, skipped: false, message: message.into() }
    }
    fn skipped(message: impl Into<String>) -> Self {
        Self { ok: false, skipped: true, message: message.into() }
    }
}

async fn test_settings(State(state): State<AppState>, ApiJson(req): ApiJson<SettingsUpdate>) -> Response {
    let settings = match state.store.merge_settings_update(&req) {
        Ok(settings) => settings,
        Err(err) => return store_error_response(err),
    };

    let imap_settings = settings.clone();
    let imap_task = tokio::task::spawn_blocking(move || {
        if !imap_settings.imap_configured() {
            ProtocolCheck::skipped("尚未填寫 IMAP 伺服器，略過收信測試")
        } else if !imap_settings.credential_ready() {
            ProtocolCheck::failed(imap_settings.credential_missing_message())
        } else {
            match mailio::test_imap(&imap_settings) {
                Ok(message) => ProtocolCheck::ok(message),
                Err(message) => ProtocolCheck::failed(message),
            }
        }
    });

    let smtp_settings = settings.clone();
    let smtp_task = tokio::task::spawn_blocking(move || {
        if !smtp_settings.smtp_configured() {
            ProtocolCheck::skipped("尚未填寫 SMTP 伺服器，略過寄信測試")
        } else if !smtp_settings.credential_ready() {
            // Password mode without a password can still probe an
            // unauthenticated relay; OAuth mode must sign in first.
            if smtp_settings.is_microsoft_oauth() {
                ProtocolCheck::failed(smtp_settings.credential_missing_message())
            } else {
                match mailio::test_smtp(&smtp_settings) {
                    Ok(message) => ProtocolCheck::ok(message),
                    Err(message) => ProtocolCheck::failed(message),
                }
            }
        } else {
            match mailio::test_smtp(&smtp_settings) {
                Ok(message) => ProtocolCheck::ok(message),
                Err(message) => ProtocolCheck::failed(message),
            }
        }
    });

    let (imap, smtp) = tokio::join!(imap_task, smtp_task);
    let imap = imap.unwrap_or_else(|err| ProtocolCheck::failed(format!("IMAP 測試執行失敗：{err}")));
    let smtp = smtp.unwrap_or_else(|err| ProtocolCheck::failed(format!("SMTP 測試執行失敗：{err}")));
    Json(json!({ "imap": imap, "smtp": smtp })).into_response()
}

// ---------------------------------------------------------------------------
// Microsoft OAuth2 (Hotmail / Outlook.com personal accounts)
// ---------------------------------------------------------------------------

const MICROSOFT_CALLBACK_PATH: &str = "/api/oauth/microsoft/callback";
const MICROSOFT_PENDING_TTL: Duration = Duration::from_secs(600);

fn html_escape(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// Standalone result page shown in the browser tab Microsoft redirects
/// to. Plain HTML (no SPA assets) so it works even before the frontend
/// is built; the settings modal notices completion by polling settings.
fn microsoft_callback_page(ok: bool, title: &str, detail: &str) -> Response {
    let (icon, color) = if ok { ("✓", "#1a7f4b") } else { ("✕", "#b3261e") };
    let body = format!(
        "<!DOCTYPE html><html lang=\"zh-Hant\"><head><meta charset=\"utf-8\">\
         <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\
         <title>{title} - WebMailA</title></head>\
         <body style=\"font-family:system-ui,'Microsoft JhengHei',sans-serif;background:#f6f4ef;color:#222;display:flex;align-items:center;justify-content:center;min-height:100vh;margin:0\">\
         <main style=\"background:#fff;border-radius:16px;padding:40px 48px;max-width:520px;box-shadow:0 8px 32px rgba(0,0,0,.12);text-align:center\">\
         <div style=\"font-size:44px;color:{color};line-height:1\">{icon}</div>\
         <h1 style=\"font-size:22px;margin:16px 0 8px\">{title}</h1>\
         <p style=\"color:#555;line-height:1.7;margin:0\">{detail}</p>\
         <p style=\"color:#888;font-size:13px;margin-top:24px\">可以關閉這個分頁，回到 WebMailA 繼續。</p>\
         </main></body></html>",
        title = html_escape(title),
        detail = html_escape(detail),
    );
    let status = if ok { StatusCode::OK } else { StatusCode::BAD_REQUEST };
    (status, Html(body)).into_response()
}

/// Canonical redirect URI for this server instance. Always `localhost`
/// (the value registered in Entra), with the port the request came in
/// on — for the standard deployment that is exactly
/// `http://localhost:8091/api/oauth/microsoft/callback`.
fn microsoft_redirect_uri(headers: &HeaderMap) -> String {
    let port = headers
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .and_then(|host| authority_host_port(host, 8091))
        .map(|(_, port)| port)
        .unwrap_or(8091);
    format!("http://localhost:{port}{MICROSOFT_CALLBACK_PATH}")
}

/// Start the authorization flow. The settings form is saved first (so a
/// just-typed client ID / email / hosts take effect), then a single-use
/// state + PKCE pair is issued and the Microsoft authorize URL returned
/// for the UI to open.
async fn microsoft_oauth_start(
    State(state): State<AppState>,
    headers: HeaderMap,
    ApiJson(req): ApiJson<SettingsUpdate>,
) -> Response {
    let before = state.store.settings();
    let saved = match state.store.update_settings(&req) {
        Ok(saved) => saved,
        Err(err) => return store_error_response(err),
    };
    if !before.microsoft_refresh_token.is_empty() && !saved.microsoft_connected {
        webmail_core::oauth::forget_tokens(&before);
    }
    state.sync.notify_settings_changed();
    let settings = state.store.settings();
    if !settings.is_microsoft_oauth() {
        return error_json(
            StatusCode::BAD_REQUEST,
            "請先把登入方式切換為「Microsoft OAuth2（Hotmail / Outlook.com）」",
        );
    }
    if settings.microsoft_client_id.trim().is_empty() {
        return error_json(
            StatusCode::BAD_REQUEST,
            "尚未填寫 Microsoft 應用程式（client）ID。請先依 docs/microsoft-oauth.md 在 Microsoft Entra 註冊應用程式，再把 Application (client) ID 貼回設定",
        );
    }
    if !settings.imap_configured() {
        return error_json(
            StatusCode::BAD_REQUEST,
            "尚未設定 IMAP 伺服器（個人 Outlook.com 為 outlook.office365.com:993，SSL/TLS）",
        );
    }
    let redirect_uri = microsoft_redirect_uri(&headers);
    let pkce = webmail_core::oauth::new_pkce_pair();
    let state_value = webmail_core::oauth::new_state();
    {
        let mut pending = state.oauth_pending.lock().unwrap_or_else(|e| e.into_inner());
        let now = std::time::Instant::now();
        pending.retain(|_, entry| entry.expires_at > now);
        if pending.len() >= 8 {
            return error_json(
                StatusCode::TOO_MANY_REQUESTS,
                "同時進行的 Microsoft 登入太多，請完成或等待逾時（10 分鐘）後再試",
            );
        }
        pending.insert(
            state_value.clone(),
            PendingMicrosoftAuth {
                code_verifier: pkce.verifier,
                redirect_uri: redirect_uri.clone(),
                email: settings.email.clone(),
                client_id: settings.microsoft_client_id.trim().to_string(),
                expires_at: now + MICROSOFT_PENDING_TTL,
            },
        );
    }
    let authorize_url = webmail_core::oauth::authorize_url(
        &webmail_core::oauth::oauth_base_url(),
        settings.microsoft_client_id.trim(),
        &redirect_uri,
        &state_value,
        &pkce.challenge,
        &settings.email,
    );
    Json(json!({ "authorizeUrl": authorize_url, "redirectUri": redirect_uri })).into_response()
}

#[derive(Deserialize)]
struct MicrosoftCallbackQuery {
    code: Option<String>,
    state: Option<String>,
    error: Option<String>,
    error_description: Option<String>,
}

/// Microsoft redirects the browser here after consent. Validates the
/// single-use state, exchanges the code (PKCE), verifies the signed-in
/// account matches the configured email, tests IMAP/SMTP with the new
/// token, and only then persists anything.
async fn microsoft_oauth_callback(
    State(state): State<AppState>,
    ApiQuery(query): ApiQuery<MicrosoftCallbackQuery>,
) -> Response {
    let Some(state_value) = query.state.clone().filter(|s| !s.is_empty()) else {
        return microsoft_callback_page(
            false,
            "Microsoft 登入失敗",
            "回呼缺少 state 參數，已拒絕。請回到 WebMailA 設定重新點「使用 Microsoft 帳號登入」。",
        );
    };
    // Single-use: the pending entry is consumed whatever happens next,
    // so a captured callback URL cannot be replayed.
    let pending = {
        let mut pending = state.oauth_pending.lock().unwrap_or_else(|e| e.into_inner());
        let now = std::time::Instant::now();
        pending.retain(|_, entry| entry.expires_at > now);
        pending.remove(&state_value)
    };
    let Some(pending) = pending else {
        return microsoft_callback_page(
            false,
            "Microsoft 登入失敗",
            "登入狀態不存在、已逾時（10 分鐘）或已被使用，已拒絕。請回到 WebMailA 設定重新點「使用 Microsoft 帳號登入」。",
        );
    };
    if let Some(error) = &query.error {
        let detail = if error == "access_denied" {
            "你取消了 Microsoft 授權，未儲存任何設定。".to_string()
        } else {
            format!(
                "Microsoft 回傳錯誤（{error}）：{}。未儲存任何設定。",
                query.error_description.as_deref().unwrap_or("")
            )
        };
        return microsoft_callback_page(false, "Microsoft 登入未完成", &detail);
    }
    let Some(code) = query.code.clone().filter(|c| !c.is_empty()) else {
        return microsoft_callback_page(
            false,
            "Microsoft 登入失敗",
            "回呼缺少授權碼（code），未儲存任何設定。請重新登入。",
        );
    };
    let base = webmail_core::oauth::oauth_base_url();
    let client_id = pending.client_id.clone();
    let redirect_uri = pending.redirect_uri.clone();
    let verifier = pending.code_verifier.clone();
    let exchange = tokio::task::spawn_blocking(move || {
        webmail_core::oauth::exchange_code(&base, &client_id, &code, &verifier, &redirect_uri)
    })
    .await;
    let tokens = match exchange {
        Ok(Ok(tokens)) => tokens,
        Ok(Err(err)) => {
            return microsoft_callback_page(false, "Microsoft 登入失敗", &err.message);
        }
        Err(err) => {
            return microsoft_callback_page(
                false,
                "Microsoft 登入失敗",
                &format!("換取 token 的工作失敗：{err}"),
            );
        }
    };
    // The signed-in account must be the configured mailbox; silently
    // binding another account's token would sync the wrong mailbox.
    let Some(account_email) = tokens.account_email.clone() else {
        return microsoft_callback_page(
            false,
            "Microsoft 登入失敗",
            "Microsoft 未回傳帳號 email（id_token 缺少 email claim），無法確認帳號，未儲存授權。",
        );
    };
    if !account_email.eq_ignore_ascii_case(pending.email.trim()) {
        return microsoft_callback_page(
            false,
            "Microsoft 登入失敗",
            &format!(
                "登入的 Microsoft 帳號（{account_email}）與 WebMailA 設定填寫的電子郵件（{}）不一致，未儲存授權。請改用正確帳號登入，或先修改設定中的電子郵件地址。",
                pending.email
            ),
        );
    }
    let current = state.store.settings();
    if !current.email.trim().eq_ignore_ascii_case(pending.email.trim())
        || current.microsoft_client_id.trim() != pending.client_id
    {
        return microsoft_callback_page(
            false,
            "Microsoft 登入失敗",
            "帳號設定在登入期間已變更，未儲存授權。請重新登入。",
        );
    }
    let mut candidate = current.clone();
    candidate.auth_mode = webmail_core::settings::AUTH_MODE_MICROSOFT_OAUTH2.to_string();
    candidate.username = candidate.email.clone();
    candidate.microsoft_refresh_token = tokens.refresh_token.clone();
    candidate.microsoft_access_token = tokens.access_token.clone();
    candidate.microsoft_access_token_expires_at = tokens.expires_at;
    candidate.microsoft_account_email = account_email.clone();
    candidate.microsoft_needs_relogin = false;
    // Verify the token actually works against IMAP/SMTP before saving:
    // a consent that lacks IMAP access (Outlook.com IMAP disabled, or
    // missing API permissions) must fail here, not at first sync.
    webmail_core::oauth::remember_tokens(&candidate, &tokens);
    let probe = candidate.clone();
    let probe_result = tokio::task::spawn_blocking(move || {
        let mut notes = Vec::new();
        if probe.imap_configured() {
            notes.push(mailio::test_imap(&probe)?);
        }
        if probe.smtp_configured() {
            notes.push(mailio::test_smtp(&probe)?);
        }
        Ok::<Vec<String>, String>(notes)
    })
    .await;
    match probe_result {
        Ok(Ok(_notes)) => {}
        Ok(Err(message)) => {
            webmail_core::oauth::forget_tokens(&candidate);
            return microsoft_callback_page(
                false,
                "Microsoft 授權成功，但郵件連線測試失敗",
                &format!(
                    "{message}。未儲存授權。請確認 Outlook.com 已開啟 IMAP 存取（設定 → 郵件 → 同步電子郵件），且 Entra 應用程式已加入 IMAP.AccessAsUser.All / SMTP.Send 權限後重新登入。"
                ),
            );
        }
        Err(err) => {
            webmail_core::oauth::forget_tokens(&candidate);
            return microsoft_callback_page(
                false,
                "Microsoft 登入失敗",
                &format!("郵件連線測試工作失敗：{err}。未儲存授權。"),
            );
        }
    }
    match state.store.save_microsoft_login(&candidate) {
        Ok(_saved) => {
            state.sync.notify_settings_changed();
            microsoft_callback_page(
                true,
                "Microsoft 登入成功",
                &format!(
                    "已連結 {account_email}，IMAP/SMTP 連線測試通過，授權已儲存在本機。WebMailA 設定頁會自動更新狀態。"
                ),
            )
        }
        Err(err) => {
            webmail_core::oauth::forget_tokens(&candidate);
            microsoft_callback_page(false, "Microsoft 登入失敗", &err.to_string())
        }
    }
}

/// Disconnect: clear the locally stored tokens. Microsoft has no
/// revocation endpoint for personal-account refresh tokens, so the
/// response/UI also tells the user where to revoke consent.
async fn microsoft_oauth_disconnect(State(state): State<AppState>) -> Response {
    let settings = state.store.settings();
    webmail_core::oauth::forget_tokens(&settings);
    match state.store.clear_microsoft_tokens() {
        Ok(saved) => {
            state.sync.notify_settings_changed();
            Json(json!({
                "settings": saved,
                "message": "已清除本機儲存的 Microsoft 授權 token。Microsoft 個人帳號沒有提供撤銷端點；若要完全撤銷同意，請到 Microsoft 帳號的「隱私權 → 應用程式與服務」移除此應用程式。",
            }))
            .into_response()
        }
        Err(err) => store_error_response(err),
    }
}

async fn sync_mailbox(State(state): State<AppState>) -> Response {
    let settings = state.store.settings();
    if let Err(message) = settings.ensure_supported_mail_hosts() {
        return error_json(StatusCode::BAD_REQUEST, message);
    }
    if !settings.imap_configured() {
        return error_json(StatusCode::BAD_REQUEST, "尚未設定 IMAP 收信伺服器，請先到「帳號與 IMAP/SMTP 設定」填寫");
    }
    if !settings.credential_ready() {
        return error_json(StatusCode::BAD_REQUEST, settings.credential_missing_message());
    }
    // The snapshot above only drives the early 400s. The actual sync
    // re-reads settings after taking the exclusive lock, so switching
    // accounts while this request waits cannot sync the old account.
    let _ = &settings;
    let store = state.store.clone();
    let coordinator = state.sync.clone();
    let result =
        tokio::task::spawn_blocking(move || coordinator.run_sync_current_blocking(&store)).await;
    match result {
        Ok(Ok(report)) => Json(report).into_response(),
        Ok(Err(message)) => match message.strip_prefix("未設定：") {
            Some(detail) => error_json(StatusCode::BAD_REQUEST, detail.to_string()),
            None => error_json(StatusCode::BAD_GATEWAY, message),
        },
        Err(err) => error_json(StatusCode::INTERNAL_SERVER_ERROR, format!("同步工作失敗：{err}")),
    }
}


/// Discover server folders (LIST + SPECIAL-USE + STATUS) using the saved
/// settings, and persist the defs for the sidebar / move targets.
async fn imap_folders_saved(State(state): State<AppState>) -> Response {
    let settings = state.store.settings();
    discover_folders(&state, settings, true).await
}

/// Same discovery with unsaved form settings (settings modal picker).
/// This is a preview: results are persisted only when the submitted
/// account identity (host + login) matches the saved settings, so probing
/// a different mailbox cannot overwrite the saved folder definitions.
/// A persistence failure is reported, not swallowed.
async fn imap_folders_for_settings(
    State(state): State<AppState>,
    ApiJson(req): ApiJson<SettingsUpdate>,
) -> Response {
    let settings = match state.store.merge_settings_update(&req) {
        Ok(settings) => settings,
        Err(err) => return store_error_response(err),
    };
    let saved = state.store.settings();
    let same_account = saved.imap_host.eq_ignore_ascii_case(&settings.imap_host)
        && saved.imap_port == settings.imap_port
        && saved.imap_security == settings.imap_security
        && saved.login_username() == settings.login_username();
    discover_folders(&state, settings, same_account).await
}

async fn discover_folders(
    state: &AppState,
    settings: webmail_core::settings::AccountSettings,
    persist: bool,
) -> Response {
    if !settings.imap_configured() {
        return error_json(StatusCode::BAD_REQUEST, "尚未設定 IMAP 收信伺服器");
    }
    if !settings.credential_ready() {
        return error_json(StatusCode::BAD_REQUEST, settings.credential_missing_message());
    }
    let task_settings = settings.clone();
    let result =
        tokio::task::spawn_blocking(move || mailio::list_imap_folders(&task_settings)).await;
    match result {
        Ok(Ok(folders)) => {
            // Settings may have changed while discovery ran; never
            // persist one account's folder defs over another's.
            let saved_now = state.store.settings();
            let still_same = saved_now.imap_host.eq_ignore_ascii_case(&settings.imap_host)
                && saved_now.imap_port == settings.imap_port
                && saved_now.imap_security == settings.imap_security
                && saved_now.login_username() == settings.login_username();
            if persist && still_same {
                let defs: Vec<_> = folders.iter().map(|f| f.def()).collect();
                if let Err(err) = state.store.save_server_folders(defs) {
                    return error_json(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        format!("已探索到伺服器資料夾，但儲存定義失敗：{err}"),
                    );
                }
            }
            Json(folders).into_response()
        }
        Ok(Err(message)) => error_json(StatusCode::BAD_GATEWAY, message),
        Err(err) => {
            error_json(StatusCode::INTERNAL_SERVER_ERROR, format!("資料夾探索工作失敗：{err}"))
        }
    }
}

// ---------------------------------------------------------------------------
// Server folder management + move to arbitrary folder
// ---------------------------------------------------------------------------

fn require_imap_settings(
    state: &AppState,
) -> Result<webmail_core::settings::AccountSettings, Response> {
    let settings = state.store.settings();
    if !settings.imap_configured() {
        return Err(error_json(
            StatusCode::BAD_REQUEST,
            "尚未設定 IMAP 收信伺服器，資料夾管理需要連線到郵件伺服器",
        ));
    }
    if !settings.credential_ready() {
        return Err(error_json(
            StatusCode::BAD_REQUEST,
            settings.credential_missing_message(),
        ));
    }
    Ok(settings)
}

fn folder_op_error(message: String) -> Response {
    let validation = ["不能", "已經有", "不存在", "相同", "空白", "太長", "保留名稱"]
        .iter()
        .any(|needle| message.contains(needle));
    error_json(
        if validation { StatusCode::BAD_REQUEST } else { StatusCode::BAD_GATEWAY },
        message,
    )
}

async fn create_imap_folder(
    State(state): State<AppState>,
    ApiJson(req): ApiJson<FolderCreateRequest>,
) -> Response {
    let settings = match require_imap_settings(&state) {
        Ok(settings) => settings,
        Err(resp) => return resp,
    };
    let store = state.store.clone();
    let coordinator = state.sync.clone();
    let result = tokio::task::spawn_blocking(move || {
        let created = coordinator.run_exclusive_blocking(|| {
            if !settings_account_unchanged(&store, &settings) {
                return Err(ACCOUNT_CHANGED_MESSAGE.to_string());
            }
            mailio::create_server_folder(&store, &settings, req.parent_path.as_deref(), &req.name)
        })?;
        // First sync of the new (empty) folder so defs/state/IDLE agree.
        // The folder belongs to the account that created it; if the
        // account changed in between, the coordinator refuses.
        let expected_key = settings.account_key();
        if let Some(def) = store
            .server_folders()
            .into_iter()
            .find(|d| webmail_core::model::folder_names_equal(&d.display_name, &created.path))
        {
            if let Err(message) = coordinator.run_sync_folders_if_current_blocking(
                &store,
                &expected_key,
                &[def.name],
            ) {
                let mut created = created;
                created.message = format!("{}（首次同步失敗：{message}）", created.message);
                return Ok(created);
            }
        }
        Ok::<FolderOpResult, String>(created)
    })
    .await;
    match result {
        Ok(Ok(created)) => {
            state.sync.notify_settings_changed();
            (StatusCode::CREATED, Json(created)).into_response()
        }
        Ok(Err(message)) => folder_op_error(message),
        Err(err) => error_json(
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("建立資料夾工作失敗：{err}"),
        ),
    }
}

async fn rename_imap_folder(
    State(state): State<AppState>,
    ApiJson(req): ApiJson<FolderRenameRequest>,
) -> Response {
    let settings = match require_imap_settings(&state) {
        Ok(settings) => settings,
        Err(resp) => return resp,
    };
    let store = state.store.clone();
    let coordinator = state.sync.clone();
    let result = tokio::task::spawn_blocking(move || {
        coordinator.run_exclusive_blocking(|| {
            if !settings_account_unchanged(&store, &settings) {
                return Err(ACCOUNT_CHANGED_MESSAGE.to_string());
            }
            mailio::rename_server_folder(&store, &settings, &req.path, &req.new_path)
        })
    })
    .await;
    match result {
        Ok(Ok(result)) => {
            state.sync.notify_settings_changed();
            Json(result).into_response()
        }
        Ok(Err(message)) => folder_op_error(message),
        Err(err) => error_json(
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("改名/搬移資料夾工作失敗：{err}"),
        ),
    }
}

async fn delete_imap_folder(
    State(state): State<AppState>,
    ApiJson(req): ApiJson<FolderDeleteRequest>,
) -> Response {
    let settings = match require_imap_settings(&state) {
        Ok(settings) => settings,
        Err(resp) => return resp,
    };
    let store = state.store.clone();
    let coordinator = state.sync.clone();
    let result = tokio::task::spawn_blocking(move || {
        coordinator.run_exclusive_blocking(|| {
            if !settings_account_unchanged(&store, &settings) {
                return Err(ACCOUNT_CHANGED_MESSAGE.to_string());
            }
            mailio::delete_server_folder(&store, &settings, &req.path)
        })
    })
    .await;
    match result {
        Ok(Ok(result)) => {
            state.sync.notify_settings_changed();
            Json(result).into_response()
        }
        Ok(Err(message)) => folder_op_error(message),
        Err(err) => error_json(
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("刪除資料夾工作失敗：{err}"),
        ),
    }
}

/// Move messages to an arbitrary server folder (toolbar "移動到", row
/// context menu, drag-and-drop). Synced mail moves on the server first
/// (UID MOVE); local-only mail can only move between local views.
/// A target that is not checked for sync is added (and synced) after a
/// successful move so the mail stays visible and reconciled.
async fn move_to_folder(
    State(state): State<AppState>,
    ApiJson(req): ApiJson<MoveToFolderRequest>,
) -> Response {
    if req.ids.is_empty() {
        return error_json(StatusCode::BAD_REQUEST, "沒有選取要搬移的郵件");
    }
    if let Some(resp) = ids_limit_error(req.ids.len()) {
        return resp;
    }
    let settings = state.store.settings();
    let defs = state.store.server_folders();
    // Folder names are case-exact (Foo != foo); when both path and
    // local id are supplied they must name the SAME folder.
    let target_def = defs.iter().find(|d| {
        let path_match = req
            .target_path
            .as_deref()
            .map(str::trim)
            .filter(|p| !p.is_empty())
            .map(|p| webmail_core::model::folder_names_equal(&d.display_name, p));
        let id_match = req
            .target_local_id
            .as_deref()
            .map(str::trim)
            .filter(|id| !id.is_empty())
            .map(|id| d.local_id == id);
        match (path_match, id_match) {
            (Some(path), Some(id)) => path && id,
            (Some(path), None) => path,
            (None, Some(id)) => id,
            (None, None) => false,
        }
    }).cloned();
    // Target whitelist: a discovered server folder (matched by path or
    // local id above), or a standard local view. Anything else — notably
    // a caller-invented `imap:<path>` or a path with traversal segments —
    // is rejected instead of being turned into a server MOVE target / a
    // local view id that later becomes a filesystem path.
    const STANDARD_VIEWS: &[&str] = &["inbox", "archive", "trash", "junk", "sent", "drafts"];
    let requested_local_id = req
        .target_local_id
        .as_deref()
        .map(str::trim)
        .filter(|v| !v.is_empty());
    let requested_path = req
        .target_path
        .as_deref()
        .map(str::trim)
        .filter(|v| !v.is_empty());
    if target_def.is_none() {
        // Path names a known folder but the local id names a different
        // one: refuse instead of silently honouring either.
        if let (Some(path), Some(local_id)) = (requested_path, requested_local_id) {
            if defs.iter().any(|d| {
                webmail_core::model::folder_names_equal(&d.display_name, path)
                    && d.local_id != local_id
            }) {
                return error_json(
                    StatusCode::BAD_REQUEST,
                    "目標資料夾路徑與本機檢視不一致，請重新整理後再試",
                );
            }
        }
        let standard = requested_local_id
            .map(|id| STANDARD_VIEWS.contains(&id))
            .unwrap_or(false);
        if !standard {
            return error_json(
                StatusCode::BAD_REQUEST,
                "目標資料夾不存在或不允許：請先探索伺服器資料夾，或選擇標準資料夾（收件匣/封存/刪除的郵件/垃圾郵件/寄件備份/草稿）",
            );
        }
        // A standard view may still carry a server path from the UI; it is
        // ignored here (the mail layer resolves/creates the special folder
        // by local id), never used as a MOVE target. `requested_path` is
        // only honoured when it matched a discovered def above.
        let _ = requested_path;
    }
    let target_local_id = target_def
        .as_ref()
        .map(|d| d.local_id.clone())
        .or_else(|| requested_local_id.map(|id| id.to_string()))
        .unwrap_or_default();
    if target_local_id.is_empty() {
        return error_json(StatusCode::BAD_REQUEST, "沒有指定目標資料夾");
    }
    let target_display = target_def
        .as_ref()
        .map(|d| d.display_name.clone())
        .unwrap_or_else(|| target_local_id.clone());
    let emails = state.store.emails_by_ids(&req.ids);
    let found_ids: std::collections::HashSet<&str> =
        emails.iter().map(|e| e.id.as_str()).collect();
    let missing: Vec<String> = req
        .ids
        .iter()
        .filter(|id| !found_ids.contains(id.as_str()))
        .map(|id| format!("not_found: {id}"))
        .collect();
    // Previous-account mail is refused outright (never moved local-only,
    // never MOVEed on the current account's server).
    let current_key = settings.account_key();
    let (foreign, emails): (Vec<_>, Vec<_>) = emails
        .into_iter()
        .partition(|e| e.belongs_to_other_account(&current_key));
    let foreign_errors: Vec<String> = foreign.iter().map(foreign_account_error).collect();
    let (synced, local): (Vec<_>, Vec<_>) = emails
        .into_iter()
        .partition(|e| !e.imap_locations.is_empty() && !e.remote_deleted);
    let mut result = webmail_core::model::BulkResult {
        updated: 0,
        deleted: Vec::new(),
        server_moved: 0,
        errors: Vec::new(),
        added_to_sync: false,
        target_path: Some(target_display.clone()),
        sync_errors: Vec::new(),
    };
    result.errors.extend(missing);
    result.errors.extend(foreign_errors);
    // Already viewed from the target folder AND holding a server copy
    // there: idempotent success without touching the server (a
    // concurrent request may have moved it first). Mail viewed from
    // another folder that merely also has a target copy (INBOX + All
    // Mail) still goes through the server move, which removes only
    // the source-view copy. The batch helper re-checks this on fresh
    // state inside the lock for mail that moves while waiting.
    let (already, synced): (Vec<_>, Vec<_>) = synced.into_iter().partition(|e| {
        effective_source_view(e, req.source_folder.as_deref(), &defs) == target_local_id
            && e.imap_locations
                .iter()
                .any(|loc| location_matches_view(&loc.folder, &target_local_id, &defs))
    });
    result.updated += already.len();
    result.server_moved += already.len();
    // Local-only mail: only local views make sense (no APPEND upload).
    let local_action = match target_local_id.as_str() {
        "inbox" => Some("inbox"),
        "archive" => Some("archive"),
        "trash" => Some("trash"),
        "junk" => Some("junk"),
        _ => None,
    };
    if !local.is_empty() {
        match local_action {
            Some(action) => {
                let ids: Vec<String> = local.iter().map(|e| e.id.clone()).collect();
                let bulk_req = BulkRequest {
                    ids,
                    action: action.to_string(),
                    label: None,
                    source_folder: req.source_folder.clone(),
                };
                match run_store_blocking(&state, move |store| store.bulk(bulk_req)).await {
                    Ok(local_result) => result.updated += local_result.updated,
                    Err(err) => result.errors.push(err.to_string()),
                }
            }
            None => {
                for email in &local {
                    // remote_deleted mail WAS synced once; its server copy
                    // is gone, so there is nothing to MOVE. Say so plainly
                    // instead of calling it local-only mail.
                    if email.remote_deleted {
                        result.errors.push(format!(
                            "「{}」已不在伺服器的任何同步資料夾（伺服器副本已刪除），無法搬到「{target_display}」；本機副本保留在原處",
                            email.subject
                        ));
                    } else {
                        result.errors.push(format!(
                            "「{}」是本機郵件（未同步自伺服器），不能搬到「{target_display}」",
                            email.subject
                        ));
                    }
                }
            }
        }
    }
    if !synced.is_empty() {
        if !settings.imap_configured() || !settings.credential_ready() {
            result.errors.push(format!(
                "無法在伺服器上搬移郵件：{}",
                if settings.imap_configured() {
                    settings.credential_missing_message()
                } else {
                    "尚未設定 IMAP 伺服器".to_string()
                }
            ));
            return Json(result).into_response();
        }
        // Exact discovered folder only; a missing special folder (e.g.
        // Archive not yet discovered) is resolved/created by local id
        // in the mail layer. Caller-supplied paths are never encoded
        // into a MOVE target. The batch re-reads settings/messages
        // inside the exclusive lock (account switch aborts; already in
        // the target folder is an idempotent success).
        let synced_ids: Vec<String> = synced.iter().map(|e| e.id.clone()).collect();
        match execute_server_moves(
            &state,
            settings.clone(),
            synced_ids,
            target_local_id.clone(),
            target_def.as_ref().map(|d| d.name.clone()),
            false,
            req.source_folder.clone(),
        )
        .await
        {
            Ok(batch) => apply_move_outcomes(&state, &settings, batch, &mut result),
            Err(message) => result.sync_errors.push(message),
        }
    }
    // Auto-add an unsynced target after a successful move, then sync it so
    // its other mail and flags reconcile too.
    if result.server_moved > 0 {
        if let Some(def) = &target_def {
            let was_synced = settings
                .sync_folders()
                .iter()
                .any(|f| webmail_core::model::folder_names_equal(f, &def.name));
            if !was_synced && def.selectable {
                match state.store.add_sync_folder(&def.name) {
                    Ok(true) => {
                        result.added_to_sync = true;
                        state.sync.notify_settings_changed();
                        let store = state.store.clone();
                        let coordinator = state.sync.clone();
                        let expected_key = settings.account_key();
                        let folder = def.name.clone();
                        let sync_result = tokio::task::spawn_blocking(move || {
                            coordinator.run_sync_folders_if_current_blocking(
                                &store,
                                &expected_key,
                                &[folder],
                            )
                        })
                        .await;
                        match sync_result {
                            Ok(Ok(report)) => {
                                for message in report.errors {
                                    result.sync_errors.push(format!(
                                        "郵件已搬移，目標資料夾已加入同步，但首次同步有錯誤：{message}"
                                    ));
                                }
                            }
                            Ok(Err(message)) => result.sync_errors.push(format!(
                                "郵件已搬移，目標資料夾已加入同步，但首次同步失敗：{message}"
                            )),
                            Err(err) => result
                                .sync_errors
                                .push(format!("首次同步工作失敗：{err}")),
                        }
                    }
                    Ok(false) => {}
                    Err(err) => result
                        .errors
                        .push(format!("加入同步清單失敗：{err}")),
                }
            }
        }
    }
    Json(result).into_response()
}

async fn sync_status(State(state): State<AppState>) -> Json<webmail_core::idle::SyncStatus> {
    Json(enriched_sync_status(&state))
}

async fn email_markdown(State(state): State<AppState>, ApiPath(id): ApiPath<String>) -> Response {
    match state.store.email_markdown(&id) {
        Ok(md) => Response::builder()
            .status(StatusCode::OK)
            .header(header::CONTENT_TYPE, "text/markdown; charset=utf-8")
            .header(header::CACHE_CONTROL, "no-store")
            .body(Body::from(md))
            .unwrap_or_else(|_| error_json(StatusCode::INTERNAL_SERVER_ERROR, "無法建立回應")),
        Err(err) => store_error_response(err),
    }
}


/// Original HTML body for the reader's HTML view. New mail carries
/// a vault sidecar (`vault/html/<id>.html`); old mail imported
/// before sidecars existed backfills here on first view: re-fetch
/// the single original .eml, store the HTML, and re-convert the
/// Markdown body (tables/CID images appear) — no full re-sync
/// needed. The HTML is returned as JSON text; the frontend
/// renders it only inside a sandboxed iframe with scripts off
/// and remote images blocked until opt-in.
async fn email_html(State(state): State<AppState>, ApiPath(id): ApiPath<String>) -> Response {
    let email = match state.store.email_by_id(&id) {
        Ok(email) => email,
        Err(err) => return store_error_response(err),
    };
    if let Some(html) = state.store.email_html(&id) {
        return Json(json!({
            "html": html,
            "bodyMd": email.body_md,
            "source": "stored",
        }))
        .into_response();
    }
    if email.imap_locations.is_empty() && email.message_id.is_none() {
        return error_json(StatusCode::NOT_FOUND, "這封郵件沒有原始 HTML 版本（本機郵件或純文字郵件）");
    }
    let raw = match refetch_raw_eml(&state, &id).await {
        Ok(raw) => raw,
        Err(resp) => return resp,
    };
    let parsed = mailio::parse_fetched_message(
        &raw.bytes,
        &raw.folder,
        &email.folder,
        email.read,
        email.starred,
        Vec::new(),
        None,
        raw.imap_uid,
        raw.uid_validity,
    );
    let Some(parsed) = parsed else {
        return error_json(StatusCode::BAD_GATEWAY, "原始郵件解析失敗，無法取得 HTML 版本");
    };
    let Some(html) = parsed.body_html.clone() else {
        return error_json(StatusCode::NOT_FOUND, "這封郵件沒有原始 HTML 版本（純文字郵件）");
    };
    match state.store.backfill_html(&id, &parsed) {
        Ok(body_md) => Json(json!({
            "html": html,
            "bodyMd": body_md,
            "source": "refetched",
        }))
        .into_response(),
        Err(err) => store_error_response(err),
    }
}


fn raw_eml_error_response(err: RawEmlError) -> Response {
    let status = match &err {
        RawEmlError::NotFound(_) => StatusCode::NOT_FOUND,
        RawEmlError::HashMismatch(_) => StatusCode::CONFLICT,
        RawEmlError::Invalid(_) => StatusCode::BAD_REQUEST,
        RawEmlError::Upstream(_) => StatusCode::BAD_GATEWAY,
    };
    error_json(status, err.message().to_string())
}

/// Re-fetch one original .eml from the IMAP server (blocking) and backfill
/// the vault metadata when the message was located via the fallback search.
async fn refetch_raw_eml(state: &AppState, email_id: &str) -> Result<RawEml, Response> {
    let email = state.store.email_by_id(email_id).map_err(store_error_response)?;
    let settings = state.store.settings();
    // Previous-account mail: the original lives on the old server, not
    // the current one. Say so explicitly (404, like a missing original)
    // instead of searching the current account, where a same-Message-ID
    // copy would be a different message.
    if email.belongs_to_other_account(&settings.account_key()) {
        return Err(error_json(
            StatusCode::NOT_FOUND,
            format!(
                "{}；原始郵件不在目前帳號的伺服器上，無法下載或轉寄原文",
                foreign_account_error(&email)
            ),
        ));
    }
    let task_email = email.clone();
    let store = state.store.clone();
    let raw = tokio::task::spawn_blocking(move || {
        // Account switched while this fetch waited: do not fetch from
        // (or backfill metadata from) the previous account.
        if !settings_account_unchanged(&store, &settings) {
            return Err(RawEmlError::Invalid(ACCOUNT_CHANGED_MESSAGE.to_string()));
        }
        mailio::fetch_raw_eml(&settings, &task_email)
    })
        .await
        .map_err(|err| error_json(StatusCode::INTERNAL_SERVER_ERROR, format!("重抓原始郵件工作失敗：{err}")))?
        .map_err(raw_eml_error_response)?;
    // Legacy mail: also backfill calendar/auth parsed from the original.
    if let Err(err) = state
        .store
        .backfill_auth_calendar(&email.id, raw.calendar.clone(), raw.auth.clone())
    {
        eprintln!("[webmaila] 回填行事曆/驗證資料失敗（{}）：{err}", email.id);
    }
    if raw.backfill {
        if let Err(err) = state.store.backfill_raw_metadata(
            &email.id,
            raw.imap_uid,
            raw.uid_validity,
            &raw.folder,
            &raw.sha256,
            raw.size,
        ) {
            eprintln!("[webmaila] 回填原始郵件 metadata 失敗（{}）：{err}", email.id);
        }
    }
    Ok(raw)
}

/// ASCII fallback filename for Content-Disposition (RFC 5987 carries the
/// real, possibly Chinese, name in filename*).
fn ascii_eml_filename(filename: &str) -> String {
    let stem = filename.strip_suffix(".eml").unwrap_or(filename);
    let ascii: String = stem
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.') { c } else { '-' })
        .collect();
    let ascii = ascii.trim_matches('-');
    if ascii.is_empty() {
        "original.eml".to_string()
    } else {
        format!("{ascii}.eml")
    }
}

async fn email_eml(State(state): State<AppState>, ApiPath(id): ApiPath<String>) -> Response {
    let raw = match refetch_raw_eml(&state, &id).await {
        Ok(raw) => raw,
        Err(resp) => return resp,
    };
    let encoded = utf8_percent_encode(&raw.filename, NON_ALPHANUMERIC).to_string();
    let cd = format!(
        "attachment; filename=\"{}\"; filename*=UTF-8''{encoded}",
        ascii_eml_filename(&raw.filename)
    );
    let content_disposition =
        HeaderValue::from_str(&cd).unwrap_or_else(|_| HeaderValue::from_static("attachment"));
    let mut resp = Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "message/rfc822")
        .header(header::CONTENT_DISPOSITION, content_disposition)
        .header(header::CACHE_CONTROL, "no-store")
        .body(Body::from(raw.bytes))
        .unwrap_or_else(|_| error_json(StatusCode::INTERNAL_SERVER_ERROR, "無法建立回應"));
    resp.headers_mut().insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    resp
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ForwardOriginalRequest {
    #[serde(default)]
    to: Vec<String>,
    #[serde(default)]
    cc: Vec<String>,
    #[serde(default)]
    note: String,
}

async fn forward_original(
    State(state): State<AppState>,
    ApiPath(id): ApiPath<String>,
    ApiJson(req): ApiJson<ForwardOriginalRequest>,
) -> Response {
    let source = match state.store.email_by_id(&id) {
        Ok(email) => email,
        Err(err) => return store_error_response(err),
    };
    let settings = state.store.settings();
    if source.belongs_to_other_account(&settings.account_key()) {
        return error_json(
            StatusCode::NOT_FOUND,
            format!(
                "{}；原始郵件不在目前帳號的伺服器上，無法轉寄原文",
                foreign_account_error(&source)
            ),
        );
    }
    if !settings.smtp_configured() {
        return error_json(
            StatusCode::BAD_REQUEST,
            "尚未設定 SMTP 寄信伺服器，請先到「帳號與 IMAP/SMTP 設定」填寫，才能轉寄原文",
        );
    }
    // Validate recipients before touching the mail server.
    let prepared = match state.store.prepare_forward_original(&source, &req.to, &req.cc, &req.note) {
        Ok(prepared) => prepared,
        Err(err) => return store_error_response(err),
    };
    let raw = match refetch_raw_eml(&state, &id).await {
        Ok(raw) => raw,
        Err(resp) => return resp,
    };
    let attachment = Attachment {
        id: "original-eml".to_string(),
        name: raw.filename.clone(),
        mime: "message/rfc822".to_string(),
        size: raw.size,
        kind: "other".to_string(),
        office: false,
        content_id: None,
    };
    let email = prepared.email.clone();
    let task_settings = settings.clone();
    let delivered = match tokio::task::spawn_blocking(move || {
        mailio::send_via_smtp(&task_settings, &email, None, &[(attachment, raw.bytes)])
    })
    .await
    {
        Ok(Ok(())) => true,
        Ok(Err(message)) => return error_json(StatusCode::BAD_GATEWAY, message),
        Err(err) => {
            return error_json(StatusCode::INTERNAL_SERVER_ERROR, format!("寄送工作失敗：{err}"));
        }
    };
    match state.store.finalize_send(prepared) {
        Ok(email) => {
            let mut value = serde_json::to_value(&email).unwrap_or_else(|_| json!({}));
            if let Some(obj) = value.as_object_mut() {
                obj.insert("delivered".to_string(), Value::Bool(delivered));
            }
            (StatusCode::CREATED, Json(value)).into_response()
        }
        Err(err) => finalize_failure_response(delivered, err),
    }
}


#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RsvpRequest {
    response: String,
    #[serde(default)]
    note: String,
}

/// Reply to a calendar invite: sends a METHOD:REPLY text/calendar part to
/// the organizer, saves the sent copy, and records the local RSVP state.
///
/// Idempotent and serialized: requests hold `rsvp_lock` for the whole
/// check-send-record sequence, so a double-click cannot send twice;
/// repeating the same response after it was recorded returns success
/// without re-sending (even if SMTP has since been unconfigured).
/// Changing one's mind (a different response) sends a new reply.
/// Previous-account invites are refused (409) unless the reply is the
/// already-recorded one, which changes nothing.
async fn rsvp(
    State(state): State<AppState>,
    ApiPath(id): ApiPath<String>,
    ApiJson(req): ApiJson<RsvpRequest>,
) -> Response {
    let _rsvp_guard = state.rsvp_lock.lock().await;
    let source = match state.store.email_by_id(&id) {
        Ok(email) => email,
        Err(err) => return store_error_response(err),
    };
    if source
        .calendar
        .as_ref()
        .and_then(|invite| invite.rsvp.as_deref())
        == Some(req.response.as_str())
    {
        let mut value = serde_json::to_value(&source).unwrap_or_else(|_| json!({}));
        if let Some(obj) = value.as_object_mut() {
            obj.insert("delivered".to_string(), Value::Bool(true));
            obj.insert("alreadyReplied".to_string(), Value::Bool(true));
        }
        return (StatusCode::OK, Json(value)).into_response();
    }
    let settings = state.store.settings();
    if source.belongs_to_other_account(&settings.account_key()) {
        return error_json(StatusCode::CONFLICT, foreign_account_error(&source));
    }
    if !settings.smtp_configured() {
        return error_json(
            StatusCode::BAD_REQUEST,
            "尚未設定 SMTP 寄信伺服器，請先到「帳號與 IMAP/SMTP 設定」填寫，才能回覆邀請",
        );
    }
    let prepared = match state.store.prepare_rsvp(&source, &req.response, &req.note) {
        Ok(prepared) => prepared,
        Err(err) => return store_error_response(err),
    };
    let partstat = match req.response.as_str() {
        "accepted" => "ACCEPTED",
        "tentative" => "TENTATIVE",
        "declined" => "DECLINED",
        _ => unreachable!("prepare_rsvp validated the response"),
    };
    let invite = source.calendar.clone().expect("prepare_rsvp checked invite");
    let me = state.store.account_contact();
    let ics = webmail_core::calendar::build_rsvp_ics(&invite, &me, partstat);
    if !settings_account_unchanged(&state.store, &settings) {
        return error_json(StatusCode::CONFLICT, ACCOUNT_CHANGED_MESSAGE);
    }
    let email = prepared.email.clone();
    let in_reply_to = prepared.in_reply_to.clone();
    let task_settings = settings.clone();
    let delivered = match tokio::task::spawn_blocking(move || {
        mailio::send_via_smtp_calendar(
            &task_settings,
            &email,
            in_reply_to.as_deref(),
            &[],
            Some((&ics, "REPLY")),
        )
    })
    .await
    {
        Ok(Ok(())) => true,
        Ok(Err(message)) => return error_json(StatusCode::BAD_GATEWAY, message),
        Err(err) => {
            return error_json(StatusCode::INTERNAL_SERVER_ERROR, format!("寄送工作失敗：{err}"));
        }
    };
    let sent = match state.store.finalize_send(prepared) {
        Ok(email) => email,
        Err(err) => return finalize_failure_response(delivered, err),
    };
    let updated = match state.store.mark_rsvp(&id, &req.response) {
        Ok(email) => email,
        Err(err) => return store_error_response(err),
    };
    let mut value = serde_json::to_value(&updated).unwrap_or_else(|_| json!({}));
    if let Some(obj) = value.as_object_mut() {
        obj.insert("delivered".to_string(), Value::Bool(delivered));
        obj.insert("sentEmailId".to_string(), Value::String(sent.id));
    }
    (StatusCode::CREATED, Json(value)).into_response()
}

#[derive(Deserialize)]
struct MediaParams {
    w: Option<u32>,
    h: Option<u32>,
}

async fn media(ApiPath(key): ApiPath<String>, ApiQuery(params): ApiQuery<MediaParams>) -> Response {
    let base = key.split('.').next().unwrap_or(&key);
    let svg = render_media(
        base,
        params.w.map(|w| w.clamp(1, 4096)),
        params.h.map(|h| h.clamp(1, 4096)),
    );
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "image/svg+xml; charset=utf-8")
        .header(header::X_CONTENT_TYPE_OPTIONS, "nosniff")
        .header(header::CONTENT_SECURITY_POLICY, "sandbox")
        .header(header::CACHE_CONTROL, "public, max-age=31536000, immutable")
        .body(Body::from(svg))
        .unwrap_or_else(|_| error_json(StatusCode::INTERNAL_SERVER_ERROR, "無法產生圖片"))
}

#[derive(Deserialize)]
struct AttachmentParams {
    download: Option<String>,
}

/// Stage a copy of a mail attachment for compose (forward).
async fn stage_attachment(
    State(state): State<AppState>,
    ApiPath((email_id, attachment_id)): ApiPath<(String, String)>,
) -> Response {
    match state.store.stage_attachment(&email_id, &attachment_id) {
        Ok(info) => (StatusCode::CREATED, Json(info)).into_response(),
        Err(err) => store_error_response(err),
    }
}

async fn attachment(
    State(state): State<AppState>,
    headers: HeaderMap,
    ApiPath((email_id, attachment_id)): ApiPath<(String, String)>,
    ApiQuery(params): ApiQuery<AttachmentParams>,
) -> Response {
    match state.store.attachment(&email_id, &attachment_id) {
        Ok((_, att, path)) => {
            let force_download = params.download.as_deref() == Some("1") || params.download.as_deref() == Some("true");
            let disposition = if !force_download && att.kind == "image" { "inline" } else { "attachment" };
            attachment_file_response(&headers, &att.name, &att.mime, path, disposition, "讀取附件").await
        }
        Err(err) => store_error_response(err),
    }
}

/// Version tag for a vault file: size + mtime (nanos). An OnlyOffice
/// write-back replaces the file, so size/mtime change and the ETag
/// rolls over; identical size+mtime rewrites are the residual risk.
fn file_etag(path: &std::path::Path) -> Option<String> {
    let meta = std::fs::metadata(path).ok()?;
    let modified = meta.modified().ok()?;
    let nanos = modified
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    Some(format!("\"{:x}-{:x}\"", meta.len(), nanos))
}

fn if_none_match_matches(headers: &HeaderMap, etag: &str) -> bool {
    let Some(raw) = headers.get(header::IF_NONE_MATCH).and_then(|v| v.to_str().ok()) else {
        return false;
    };
    raw.split(',').any(|candidate| {
        let candidate = candidate.trim();
        candidate == "*" || candidate.strip_prefix("W/").unwrap_or(candidate) == etag
    })
}

/// Serve a vault attachment/upload with private caching. Thumbnails
/// and previews re-request the same URL constantly; `no-store`
/// forced a full re-download every time. Now: `private, max-age`
/// plus ETag revalidation (304, no body read) once stale.
async fn attachment_file_response(
    headers: &HeaderMap,
    filename: &str,
    mime: &str,
    path: PathBuf,
    disposition: &str,
    error_label: &str,
) -> Response {
    let etag_path = path.clone();
    let etag = tokio::task::spawn_blocking(move || file_etag(&etag_path))
        .await
        .ok()
        .flatten();
    if let Some(etag) = &etag {
        if if_none_match_matches(headers, etag) {
            return Response::builder()
                .status(StatusCode::NOT_MODIFIED)
                .header(header::ETAG, etag)
                .header(header::CACHE_CONTROL, "private, max-age=86400")
                .body(Body::empty())
                .unwrap_or_else(|_| error_json(StatusCode::INTERNAL_SERVER_ERROR, "無法建立回應"));
        }
    }
    let read = tokio::task::spawn_blocking(move || std::fs::read(&path)).await;
    match read {
        Ok(Ok(bytes)) => attachment_response(filename, mime, bytes, disposition, etag.as_deref()),
        Ok(Err(err)) => error_json(
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("{error_label}失敗：{err}"),
        ),
        Err(err) => error_json(
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("{error_label}工作失敗：{err}"),
        ),
    }
}

fn attachment_response(filename: &str, mime: &str, bytes: Vec<u8>, disposition: &str, etag: Option<&str>) -> Response {
    // Inline rendering is only for raster images. SVG (scriptable), HTML,
    // PDF-with-JS etc. are forced to download even when the caller asked
    // for inline, so a crafted attachment cannot run script in this
    // origin when opened directly. <img> subresource loads are unaffected
    // by Content-Disposition in practice.
    let mime_base = mime.split(';').next().unwrap_or("").trim().to_ascii_lowercase();
    let inline_allowed = matches!(
        mime_base.as_str(),
        "image/png"
            | "image/jpeg"
            | "image/gif"
            | "image/webp"
            | "image/bmp"
            | "image/x-icon"
            | "image/vnd.microsoft.icon"
    );
    let disposition = if disposition == "inline" && inline_allowed {
        "inline"
    } else {
        "attachment"
    };
    let ext = filename
        .rsplit_once('.')
        .map(|(_, e)| {
            e.chars()
                .filter(|c| c.is_ascii_alphanumeric())
                .take(16)
                .collect::<String>()
        })
        .unwrap_or_default();
    let ext = if ext.is_empty() { "bin".to_string() } else { ext.to_ascii_lowercase() };
    let encoded = utf8_percent_encode(filename, NON_ALPHANUMERIC).to_string();
    let cd = format!("{disposition}; filename=\"attachment.{ext}\"; filename*=UTF-8''{encoded}");
    let content_type = HeaderValue::from_str(mime).unwrap_or_else(|_| HeaderValue::from_static("application/octet-stream"));
    let content_disposition = HeaderValue::from_str(&cd).unwrap_or_else(|_| HeaderValue::from_static("attachment"));
    // Cacheable only when we have a version tag to revalidate
    // against. The OnlyOffice token download passes no ETag and
    // stays no-store: that URL is a capability for the Document
    // Server, not a browser cache entry.
    let cache_control = if etag.is_some() {
        "private, max-age=86400"
    } else {
        "no-store"
    };
    let mut builder = Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, content_type)
        .header(header::CONTENT_DISPOSITION, content_disposition)
        .header(header::CACHE_CONTROL, cache_control);
    if let Some(etag) = etag {
        builder = builder.header(header::ETAG, etag);
    }
    let mut resp = builder
        .body(Body::from(bytes))
        .unwrap_or_else(|_| error_json(StatusCode::INTERNAL_SERVER_ERROR, "無法建立回應"));
    resp.headers_mut().insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    if disposition == "inline" {
        resp.headers_mut().insert(
            header::CONTENT_SECURITY_POLICY,
            HeaderValue::from_static("sandbox"),
        );
    }
    resp
}

// ---------------------------------------------------------------------------
// OnlyOffice
// ---------------------------------------------------------------------------
#[derive(Deserialize)]
struct EditorQuery {
    #[serde(rename = "emailId")]
    email_id: Option<String>,
    #[serde(rename = "attachmentId")]
    attachment_id: Option<String>,
    /// Staged compose upload id (not yet saved as a draft or sent).
    #[serde(rename = "uploadId")]
    upload_id: Option<String>,
    mode: Option<String>,
}

async fn office_editor(State(state): State<AppState>, ApiQuery(query): ApiQuery<EditorQuery>) -> Response {
    let mode = query.mode.as_deref().filter(|m| *m == "edit" || *m == "view");
    let result = if let Some(upload_id) = query.upload_id.as_deref().map(str::trim).filter(|v| !v.is_empty()) {
        state.store.create_upload_editor_session(upload_id, mode)
    } else {
        match (
            query.email_id.as_deref().map(str::trim).filter(|v| !v.is_empty()),
            query.attachment_id.as_deref().map(str::trim).filter(|v| !v.is_empty()),
        ) {
            (Some(email_id), Some(attachment_id)) => state.store.create_editor_session(email_id, attachment_id, mode),
            _ => Err(StoreError::Invalid("缺少 emailId + attachmentId 或 uploadId".to_string())),
        }
    };
    match result {
        Ok(session) => Html(office_page::editor_html(&session)).into_response(),
        Err(StoreError::Office(OfficeError::Disabled)) => {
            let hint = "WEBMAIL_ONLYOFFICE_PUBLIC_URL=http://localhost:8082\nWEBMAIL_ONLYOFFICE_JWT_SECRET=請換成一組足夠長的隨機字串\nWEBMAIL_BACKEND_URL=http://webmaila:8080\n\n# 最簡單的方式：先啟動獨立的 onlyoffice-lite 專案（../onlyoffice-lite）\n# 於 ../onlyoffice-lite：\ndocker compose up -d --build\n# 再回到 WebMailA：\ndocker compose up -d --build\n# 開啟 http://localhost:8080";
            let body = office_page::error_page(
                "這個站台尚未啟用 OnlyOffice",
                "Office 附件的線上編輯需要 OnlyOffice Document Server。請在後端設定下列環境變數後重新啟動，或直接下載附件用本機程式開啟。",
                Some(hint),
                "WebMailA · OnlyOffice 整合未啟用",
            );
            (StatusCode::OK, Html(body)).into_response()
        }
        Err(StoreError::Office(OfficeError::Unsupported)) => {
            let body = office_page::error_page(
                "此附件不支援 OnlyOffice",
                "OnlyOffice 可開啟文字文件（DOCX / DOC / ODT / RTF）、試算表（XLSX / XLS / ODS）與簡報（PPTX / PPT / ODP）。請改用下載。",
                None,
                "WebMailA · OnlyOffice",
            );
            (StatusCode::BAD_REQUEST, Html(body)).into_response()
        }
        Err(StoreError::EmailNotFound | StoreError::AttachmentNotFound) => {
            let body = office_page::error_page(
                "找不到附件",
                "這封郵件或附件可能已被刪除或移動。請回到信箱重新整理後再試一次。",
                None,
                "WebMailA · OnlyOffice",
            );
            (StatusCode::NOT_FOUND, Html(body)).into_response()
        }
        Err(StoreError::Office(OfficeError::Signing(msg))) => {
            let body = office_page::error_page("無法建立 OnlyOffice 工作階段", &msg, None, "WebMailA · OnlyOffice");
            (StatusCode::INTERNAL_SERVER_ERROR, Html(body)).into_response()
        }
        // Missing/invalid parameters are a client error, not a 500.
        Err(StoreError::Invalid(msg)) => {
            let body = office_page::error_page("缺少必要參數", &msg, None, "WebMailA · OnlyOffice");
            (StatusCode::BAD_REQUEST, Html(body)).into_response()
        }
        Err(StoreError::Office(OfficeError::InvalidToken)) => {
            let body = office_page::error_page("連結無效或已過期", "請回到信箱重新開啟附件。", None, "WebMailA · OnlyOffice");
            (StatusCode::BAD_REQUEST, Html(body)).into_response()
        }
        Err(StoreError::Conflict(msg)) => {
            let body = office_page::error_page("狀態衝突", &msg, None, "WebMailA · OnlyOffice");
            (StatusCode::CONFLICT, Html(body)).into_response()
        }
        Err(err) => {
            let body = office_page::error_page("無法開啟 OnlyOffice", &err.to_string(), None, "WebMailA · OnlyOffice");
            (StatusCode::INTERNAL_SERVER_ERROR, Html(body)).into_response()
        }
    }
}

#[derive(Deserialize)]
struct TokenQuery {
    token: String,
}

async fn office_download(State(state): State<AppState>, ApiQuery(query): ApiQuery<TokenQuery>) -> Response {
    match state.store.office_download(&query.token) {
        Ok((att, bytes)) => attachment_response(&att.name, &att.mime, bytes, "attachment", None),
        Err(err) => store_error_response(err),
    }
}

async fn office_callback(
    State(state): State<AppState>,
    // Deliberately NOT ApiQuery/ApiJson: this is the OnlyOffice
    // Document Server protocol endpoint ({error: 0|1}), not the UI API.
    Query(query): Query<TokenQuery>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Json<Value> {
    match handle_office_callback(&state, &query.token, &headers, &body).await {
        Ok(()) => Json(json!({ "error": 0 })),
        Err(message) => {
            eprintln!("[onlyoffice] callback rejected: {message}");
            Json(json!({ "error": 1 }))
        }
    }
}

async fn handle_office_callback(state: &AppState, ref_token: &str, headers: &HeaderMap, body: &Value) -> Result<(), String> {
    let claims = state.store.verify_callback_ref(ref_token).map_err(|e| e.to_string())?;

    let bearer = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|raw| raw.trim().strip_prefix("Bearer ").or_else(|| raw.trim().strip_prefix("bearer ")))
        .map(|s| s.trim().to_string());
    let callback_token = body
        .get("token")
        .and_then(Value::as_str)
        .map(|s| s.to_string())
        .or(bearer)
        .ok_or_else(|| "缺少 OnlyOffice callback token".to_string())?;
    let payload = state.store.verify_callback_token(&callback_token).map_err(|e| format!("callback token 無效：{e}"))?;

    // If the Document Server token carries an expiry, enforce it (the
    // office module cannot: some DS versions omit exp, and our own signed
    // ref token in the callback URL already bounds the window).
    if let Some(exp) = payload.get("exp").and_then(Value::as_i64) {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        if exp < now - 300 {
            return Err("callback token 已過期".to_string());
        }
    }

    // The callback reference is bound to the editor session's
    // document key. A signed payload naming a different key is a
    // late/duplicate callback from an older session: acknowledge it
    // idempotently (error 0, so the Document Server stops retrying)
    // without letting it overwrite newer edits.
    if let Some(expected_key) = &claims.doc_key {
        let payload_key = payload.get("key").and_then(Value::as_str);
        if payload_key != Some(expected_key.as_str()) {
            eprintln!(
                "[onlyoffice] 忽略舊工作階段的 callback（附件 {}）：payload key 與開啟時的文件 key 不符",
                claims.attachment_id
            );
            return Ok(());
        }
    }

    // Status and download URL come ONLY from the signed payload. The
    // unsigned JSON body is never trusted for either (an attacker who can
    // reach this endpoint must not be able to point the download at an
    // arbitrary URL by editing the body around a captured token).
    let status = payload
        .get("status")
        .and_then(Value::as_u64)
        .ok_or_else(|| "callback 簽章 payload 缺少 status".to_string())?;

    match status {
        // 2 = ready for saving, 6 = force save while editing.
        2 | 6 => {
            let url = payload
                .get("url")
                .and_then(Value::as_str)
                .filter(|u| !u.is_empty())
                .ok_or_else(|| "callback 簽章 payload 缺少下載網址".to_string())?
                .to_string();
            // Serialize download + store per attachment: without this,
            // a slow stale download finishing after a fast newer save
            // would overwrite it (arrival order must win).
            let lock = {
                let mut locks = state.office_locks.lock().unwrap_or_else(|e| e.into_inner());
                if locks.len() > 4096 {
                    locks.clear();
                }
                locks
                    .entry(format!("{}/{}", claims.email_id, claims.attachment_id))
                    .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(())))
                    .clone()
            };
            let _guard = lock.lock().await;
            let bytes = download_office_result(&url).await?;
            if bytes.is_empty() {
                return Err("編輯結果是空檔案，拒絕覆寫原附件".to_string());
            }
            state
                .store
                .store_office_result(&claims, &bytes, status)
                .map_err(|e| format!("寫回附件失敗：{e}"))?;
            Ok(())
        }
        // 1 = editing, 4 = closed without changes.
        1 | 4 => Ok(()),
        // 3 = save error, 7 = force-save error: reporting success here
        // would tell the Document Server the edits were saved when
        // they were not.
        3 | 7 => Err(format!("OnlyOffice 回報儲存錯誤（status {status}）")),
        other => Err(format!("OnlyOffice callback status 不支援：{other}")),
    }
}

/// Validate a Document Server result URL. Private/LAN hosts are allowed
/// (the DS normally lives on the same Docker/LAN network and its cache URL
/// points there; the URL itself comes from the signed payload), but the
/// scheme must be http(s), credentials are rejected, and cloud metadata
/// endpoints are always blocked.
fn validate_office_download_url(raw: &str) -> Result<reqwest::Url, String> {
    let url = reqwest::Url::parse(raw).map_err(|e| format!("下載網址無效：{e}"))?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err("下載網址只允許 http/https".to_string());
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err("下載網址不得包含帳號密碼".to_string());
    }
    let host = url
        .host_str()
        .unwrap_or("")
        .trim_matches(['[', ']'])
        .trim_end_matches('.')
        .to_ascii_lowercase();
    // IPv4-mapped IPv6 forms of the metadata address count too.
    let mapped_v4 = host
        .parse::<std::net::Ipv6Addr>()
        .ok()
        .and_then(|ip| ip.to_ipv4_mapped())
        .map(|ip| ip.to_string());
    if host.is_empty()
        || host == "metadata.google.internal"
        || host == "169.254.169.254"
        || host == "fd00:ec2::254"
        || mapped_v4.as_deref() == Some("169.254.169.254")
    {
        return Err("下載網址指向不允許的主機".to_string());
    }
    Ok(url)
}

/// Download edited bytes with a size cap and manually-followed redirects
/// (each hop re-validated), instead of reqwest's automatic redirect
/// following into unvalidated targets.
async fn download_office_result(raw_url: &str) -> Result<Vec<u8>, String> {
    const MAX_OFFICE_BYTES: usize = 200 * 1024 * 1024;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(90))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|e| format!("無法建立下載用戶端：{e}"))?;
    let mut url = validate_office_download_url(raw_url)?;
    for _ in 0..=3 {
        let mut response = client
            .get(url.clone())
            .send()
            .await
            .map_err(|e| format!("下載編輯結果失敗：{e}"))?;
        if response.status().is_redirection() {
            let location = response
                .headers()
                .get(header::LOCATION)
                .and_then(|v| v.to_str().ok())
                .ok_or_else(|| "Document Server 重新導向缺少 Location".to_string())?;
            let next = url
                .join(location)
                .map_err(|e| format!("重新導向網址無效：{e}"))?;
            url = validate_office_download_url(next.as_str())?;
            continue;
        }
        if !response.status().is_success() {
            return Err(format!("Document Server 回傳 {}", response.status()));
        }
        if let Some(len) = response.content_length() {
            if len > MAX_OFFICE_BYTES as u64 {
                return Err("編輯結果超過 200MB 上限，拒絕覆寫".to_string());
            }
        }
        let mut bytes: Vec<u8> = Vec::new();
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|e| format!("讀取編輯結果失敗：{e}"))?
        {
            if bytes.len() + chunk.len() > MAX_OFFICE_BYTES {
                return Err("編輯結果超過 200MB 上限，拒絕覆寫".to_string());
            }
            bytes.extend_from_slice(&chunk);
        }
        return Ok(bytes);
    }
    Err("Document Server 重新導向次數過多".to_string())
}

// ---------------------------------------------------------------------------
// Standalone server + embedded desktop server
// ---------------------------------------------------------------------------
pub async fn serve(listener: tokio::net::TcpListener, state: AppState, static_dir: Option<PathBuf>) -> anyhow::Result<()> {
    let app = build_router(state.store.clone(), static_dir);
    axum::serve(listener, app).await?;
    Ok(())
}

pub struct EmbeddedServer {
    pub base_url: String,
    handle: tokio::task::JoinHandle<anyhow::Result<()>>,
}

impl EmbeddedServer {
    pub fn abort(&self) {
        self.handle.abort();
    }
}

/// Start the API server in-process on an ephemeral loopback port. Used by the Tauri shell.
/// Must be awaited inside a Tokio runtime (Tauri's async runtime works).
pub async fn start_embedded(data_dir: PathBuf) -> anyhow::Result<EmbeddedServer> {
    let std_listener = std::net::TcpListener::bind("127.0.0.1:0")?;
    std_listener.set_nonblocking(true)?;
    let addr = std_listener.local_addr()?;
    let base_url = format!("http://127.0.0.1:{}", addr.port());
    let onlyoffice = OnlyOfficeConfig::from_env(&base_url);
    let store = Arc::new(Store::open(&data_dir, onlyoffice, true)?);
    let state = AppState::new(store);
    // Desktop gets IDLE push sync too (build_router does this for web).
    state.sync.start(state.store.clone());
    let api = api_router().fallback(api_not_found);
    let app: Router<AppState> = Router::new().nest("/api", api);
    let app = app
        .fallback(root_notice)
        .with_state(state)
        .layer(middleware::from_fn(host_origin_guard));
    let handle = tokio::spawn(async move {
        let listener = tokio::net::TcpListener::from_std(std_listener)?;
        axum::serve(listener, app).await?;
        Ok(())
    });
    Ok(EmbeddedServer { base_url, handle })
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::Request;
    use http_body_util::BodyExt;
    use serde_json::json;
    use tower::ServiceExt;

    fn test_state() -> (tempfile::TempDir, AppState) {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(Store::open(dir.path(), None, true).unwrap());
        (dir, AppState::new(store))
    }

    async fn body_json(resp: Response) -> Value {
        let bytes = resp.into_body().collect().await.unwrap().to_bytes();
        serde_json::from_slice(&bytes).unwrap()
    }

    async fn body_text(resp: Response) -> String {
        let bytes = resp.into_body().collect().await.unwrap().to_bytes();
        String::from_utf8_lossy(&bytes).to_string()
    }

    #[tokio::test]
    async fn api_bootstrap_threads_search_and_mutations() {
        let (dir, state) = test_state();
        let app = build_router(state.store.clone(), None);

        let resp = app.clone().oneshot(Request::builder().uri("/api/health").body(Body::empty()).unwrap()).await.unwrap();
        assert_eq!(resp.status(), 200);
        let health = body_json(resp).await;
        assert_eq!(health["ok"], true);
        assert_eq!(health["onlyoffice"], false);

        let resp = app.clone().oneshot(Request::builder().uri("/api/bootstrap").body(Body::empty()).unwrap()).await.unwrap();
        assert_eq!(resp.status(), 200);
        let boot = body_json(resp).await;
        assert_eq!(boot["account"]["email"], "alex.lin@webmaila.app");
        assert_eq!(boot["app"]["onlyofficeEnabled"], false);
        assert_eq!(boot["app"]["onlyofficeEnabled"], false);
        assert!(boot["folders"].as_array().unwrap().len() >= 7);
        assert!(boot["contacts"].as_array().unwrap().len() > 10);

        let resp = app.clone().oneshot(Request::builder().uri("/api/threads?folder=inbox&view=unread").body(Body::empty()).unwrap()).await.unwrap();
        assert_eq!(resp.status(), 200);
        let threads = body_json(resp).await;
        let arr = threads.as_array().unwrap();
        assert!(arr.len() >= 10);
        assert!(arr.iter().all(|t| t["unreadCount"].as_u64().unwrap() >= 1));
        let first_id = arr[0]["id"].as_str().unwrap().to_string();

        let resp = app.clone().oneshot(Request::builder().uri(format!("/api/threads/{first_id}")).body(Body::empty()).unwrap()).await.unwrap();
        let detail = body_json(resp).await;
        assert_eq!(detail["id"], first_id);
        assert!(!detail["messages"].as_array().unwrap().is_empty());

        // Search with operators
        let resp = app.clone().oneshot(Request::builder().uri("/api/threads?folder=inbox&q=from%3Amaya%20is%3Astarred").body(Body::empty()).unwrap()).await.unwrap();
        let searched = body_json(resp).await;
        assert!(searched.as_array().unwrap().iter().any(|t| t["id"] == "t-q4-review"));

        // Mark read (bulk)
        let ids = detail["messages"].as_array().unwrap().iter().map(|m| m["id"].as_str().unwrap().to_string()).collect::<Vec<_>>();
        let req = Request::builder().method("POST").uri("/api/emails/bulk").header("content-type", "application/json").body(Body::from(json!({"ids": ids, "action": "markRead"}).to_string())).unwrap();
        let resp = app.clone().oneshot(req).await.unwrap();
        assert_eq!(resp.status(), 200);
        let result = body_json(resp).await;
        assert!(result["updated"].as_u64().unwrap() >= 1);

        // Send a reply and see it persisted in Sent + Markdown
        let req = Request::builder()
            .method("POST")
            .uri("/api/emails/send")
            .header("content-type", "application/json")
            .body(Body::from(json!({"to": ["Maya Chen <maya@northstar.studio>"], "subject": "Re: Q4 設計衝刺回顧與下一步", "bodyMd": "沒問題，我週四開場。\n\nAlex", "replyToThreadId": "t-q4-review", "replyToEmailId": "m-q4-2"}).to_string()))
            .unwrap();
        let resp = app.clone().oneshot(req).await.unwrap();
        assert_eq!(resp.status(), 201);
        let sent = body_json(resp).await;
        assert_eq!(sent["folder"], "sent");
        assert_eq!(sent["threadId"], "t-q4-review");
        let md_path = dir.path().join("vault/mail/sent").join(format!("{}.md", sent["id"].as_str().unwrap()));
        let md = std::fs::read_to_string(md_path).unwrap();
        assert!(md.contains("沒問題，我週四開場"));
        assert!(md.contains("thread_id: \"t-q4-review\""));

        // Invalid send gets a clean 400
        let req = Request::builder()
            .method("POST")
            .uri("/api/emails/send")
            .header("content-type", "application/json")
            .body(Body::from(json!({"to": [], "subject": "x", "bodyMd": "y"}).to_string()))
            .unwrap();
        let resp = app.clone().oneshot(req).await.unwrap();
        assert_eq!(resp.status(), 400);
        assert!(body_json(resp).await["error"].as_str().unwrap().contains("收件人"));

        // Unknown API path returns JSON 404
        let resp = app.clone().oneshot(Request::builder().uri("/api/nope").body(Body::empty()).unwrap()).await.unwrap();
        assert_eq!(resp.status(), 404);
        assert!(body_json(resp).await["error"].is_string());
    }

    #[tokio::test]
    async fn api_single_mode_rows_detail_and_validation() {
        let (_dir, state) = test_state();
        let app = build_router(state.store.clone(), None);
        let get = |uri: String| {
            let app = app.clone();
            async move { app.oneshot(Request::builder().uri(uri).body(Body::empty()).unwrap()).await.unwrap() }
        };
        // Conversation mode is the default and unchanged.
        let resp = get("/api/threads?folder=inbox&limit=5".into()).await;
        assert_eq!(resp.status(), 200);
        let page = body_json(resp).await;
        let thread_total = page["total"].as_u64().unwrap();
        // Single mode: one row per message, messageCount always 1.
        let resp = get("/api/threads?folder=inbox&limit=5&mode=single".into()).await;
        assert_eq!(resp.status(), 200);
        let page = body_json(resp).await;
        assert!(page["total"].as_u64().unwrap() > thread_total);
        let rows = page["threads"].as_array().unwrap();
        assert!(rows.iter().all(|t| t["messageCount"] == 1 && t["emailIds"].as_array().unwrap().len() == 1));
        assert!(rows.iter().all(|t| t["id"] == t["latestEmailId"] && !t["threadId"].as_str().unwrap().is_empty()));
        let email_id = rows[0]["id"].as_str().unwrap().to_string();
        // Single detail returns exactly that message.
        let resp = get(format!("/api/threads/{email_id}?mode=single")).await;
        assert_eq!(resp.status(), 200);
        let detail = body_json(resp).await;
        assert_eq!(detail["messages"].as_array().unwrap().len(), 1);
        assert_eq!(detail["messages"][0]["id"], email_id);
        // Bootstrap carries message counts for single-mode badges.
        let resp = get("/api/bootstrap".into()).await;
        let boot = body_json(resp).await;
        let inbox = boot["folders"].as_array().unwrap().iter().find(|f| f["id"] == "inbox").unwrap();
        assert_eq!(inbox["emailTotal"], page["total"]);
        assert!(inbox["emailUnread"].as_u64().unwrap() >= inbox["unread"].as_u64().unwrap());
        // Unknown mode is a clean 400 on list and detail.
        for uri in ["/api/threads?folder=inbox&mode=singel", "/api/threads?folder=inbox&limit=5&mode=singel", "/api/threads/t-q4-review?mode=singel"] {
            let resp = get(uri.into()).await;
            assert_eq!(resp.status(), 400, "{uri}");
        }
    }

    #[test]
    fn if_none_match_weak_list_and_star() {
        let mut headers = HeaderMap::new();
        headers.insert(header::IF_NONE_MATCH, HeaderValue::from_static("W/\"abc\", \"def\""));
        assert!(if_none_match_matches(&headers, "\"abc\""));
        assert!(if_none_match_matches(&headers, "\"def\""));
        assert!(!if_none_match_matches(&headers, "\"xyz\""));
        headers.insert(header::IF_NONE_MATCH, HeaderValue::from_static("*"));
        assert!(if_none_match_matches(&headers, "\"anything\""));
        assert!(!if_none_match_matches(&HeaderMap::new(), "\"abc\""));
    }

    #[tokio::test]
    async fn media_markdown_and_attachments_are_served_correctly() {
        let (_dir, state) = test_state();
        let app = build_router(state.store.clone(), None);

        // Media: SVG with requested intrinsic width
        let resp = app.clone().oneshot(Request::builder().uri("/api/media/kyoto?w=640").body(Body::empty()).unwrap()).await.unwrap();
        assert_eq!(resp.status(), 200);
        assert_eq!(resp.headers()[header::CONTENT_TYPE].to_str().unwrap(), "image/svg+xml; charset=utf-8");
        assert!(resp.headers()[header::CACHE_CONTROL].to_str().unwrap().contains("immutable"));
        let svg = body_text(resp).await;
        assert!(svg.starts_with("<svg"));
        assert!(svg.contains("width=\"640\""));
        assert!(svg.contains("height=\"400\""));

        // Unknown keys still return curated artwork deterministically
        let resp = app.clone().oneshot(Request::builder().uri("/api/media/whatever-key").body(Body::empty()).unwrap()).await.unwrap();
        let a = body_text(resp).await;
        let resp = app.clone().oneshot(Request::builder().uri("/api/media/whatever-key").body(Body::empty()).unwrap()).await.unwrap();
        let b = body_text(resp).await;
        assert_eq!(a, b);

        // Raw markdown of a seeded email contains front matter and the body
        let resp = app.clone().oneshot(Request::builder().uri("/api/emails/m-q4-2/markdown").body(Body::empty()).unwrap()).await.unwrap();
        assert_eq!(resp.status(), 200);
        let md = body_text(resp).await;
        assert!(md.starts_with("---\nid: \"m-q4-2\"\n"));
        assert!(md.contains("attachments:\n  - id: \"att-q4-2-1\""));
        assert!(md.contains("Q4 設計衝刺回顧"));

        // Office attachment downloads with UTF-8 filename, privately
        // cacheable with an ETag (thumbnails must not re-download).
        let resp = app.clone().oneshot(Request::builder().uri("/api/emails/m-q4-2/attachments/att-q4-2-1").body(Body::empty()).unwrap()).await.unwrap();
        assert_eq!(resp.status(), 200);
        let cd = resp.headers()[header::CONTENT_DISPOSITION].to_str().unwrap().to_string();
        assert!(cd.starts_with("attachment;"));
        assert!(cd.contains("filename*=UTF-8''"));
        assert_eq!(
            resp.headers()[header::CACHE_CONTROL].to_str().unwrap(),
            "private, max-age=86400"
        );
        let etag = resp.headers()[header::ETAG].to_str().unwrap().to_string();
        assert!(etag.starts_with('"') && etag.ends_with('"'), "{etag}");
        let bytes = resp.into_body().collect().await.unwrap().to_bytes();
        assert!(bytes.starts_with(b"PK"), "pptx should be a zip archive");
        assert!(bytes.len() > 10_000);

        // Revalidation with the same ETag: 304, empty body.
        let resp = app.clone().oneshot(
            Request::builder()
                .uri("/api/emails/m-q4-2/attachments/att-q4-2-1")
                .header(header::IF_NONE_MATCH, &etag)
                .body(Body::empty())
                .unwrap(),
        ).await.unwrap();
        assert_eq!(resp.status(), 304);
        assert_eq!(resp.headers()[header::ETAG].to_str().unwrap(), etag);
        assert!(resp.into_body().collect().await.unwrap().to_bytes().is_empty());

        // A stale ETag gets the full body again.
        let resp = app.clone().oneshot(
            Request::builder()
                .uri("/api/emails/m-q4-2/attachments/att-q4-2-1")
                .header(header::IF_NONE_MATCH, "\"stale\"")
                .body(Body::empty())
                .unwrap(),
        ).await.unwrap();
        assert_eq!(resp.status(), 200);

        // SVG attachments are forced to download (scriptable); raster
        // images would be inline with a CSP sandbox.
        let resp = app.clone().oneshot(Request::builder().uri("/api/emails/m-kyoto-1/attachments/att-kyoto-1-2").body(Body::empty()).unwrap()).await.unwrap();
        assert_eq!(resp.status(), 200);
        assert!(resp.headers()[header::CONTENT_DISPOSITION].to_str().unwrap().starts_with("attachment;"));
        assert_eq!(resp.headers()[header::CONTENT_TYPE].to_str().unwrap(), "image/svg+xml");
        assert_eq!(resp.headers()[header::X_CONTENT_TYPE_OPTIONS].to_str().unwrap(), "nosniff");

        // Missing attachment -> JSON 404
        let resp = app.clone().oneshot(Request::builder().uri("/api/emails/m-q4-2/attachments/nope").body(Body::empty()).unwrap()).await.unwrap();
        assert_eq!(resp.status(), 404);
    }

    #[tokio::test]
    async fn onlyoffice_editor_page_and_disabled_page() {
        let (_dir, state) = test_state();
        let app = build_router(state.store.clone(), None);
        let resp = app.clone().oneshot(Request::builder().uri("/api/office/editor?emailId=m-q4-2&attachmentId=att-q4-2-1").body(Body::empty()).unwrap()).await.unwrap();
        assert_eq!(resp.status(), 200);
        let html = body_text(resp).await;
        assert!(html.contains("尚未啟用 OnlyOffice"));
        assert!(html.contains("WEBMAIL_ONLYOFFICE_PUBLIC_URL"));
        assert!(html.contains("docker compose up -d --build"));

        // Enabled installation renders the editor host page with a signed config and no raw secrets.
        let dir2 = tempfile::tempdir().unwrap();
        let cfg = OnlyOfficeConfig { public_url: "http://localhost:8082".into(), backend_url: "http://webmail:8080".into(), jwt_secret: "super-secret-test".into() };
        let store = Arc::new(Store::open(dir2.path(), Some(cfg), true).unwrap());
        let app = build_router(store, None);
        let resp = app.clone().oneshot(Request::builder().uri("/api/office/editor?emailId=m-brand-1&attachmentId=att-brand-1-1&mode=edit").body(Body::empty()).unwrap()).await.unwrap();
        assert_eq!(resp.status(), 200);
        let html = body_text(resp).await;
        assert!(html.contains("http://localhost:8082/web-apps/apps/api/documents/api.js"));
        assert!(html.contains("品牌規範_v3.docx"));
        assert!(html.contains("DocsAPI.DocEditor"));
        assert!(html.contains("http://webmail:8080/api/office/download?token="));
        assert!(!html.contains("super-secret-test"), "JWT secret must never leak into HTML");
        assert!(html.contains("可編輯"));

        // Read-only mode
        let resp = app.clone().oneshot(Request::builder().uri("/api/office/editor?emailId=m-brand-1&attachmentId=att-brand-1-1&mode=view").body(Body::empty()).unwrap()).await.unwrap();
        let html = body_text(resp).await;
        assert!(html.contains("唯讀檢視"));

        // Non-office attachments get a friendly 400 page
        let resp = app.clone().oneshot(Request::builder().uri("/api/office/editor?emailId=m-kyoto-1&attachmentId=att-kyoto-1-1").body(Body::empty()).unwrap()).await.unwrap();
        assert_eq!(resp.status(), 400);
        let html = body_text(resp).await;
        assert!(html.contains("不支援 OnlyOffice"));

        // Missing attachment gets 404 page
        let resp = app.clone().oneshot(Request::builder().uri("/api/office/editor?emailId=m-q4-2&attachmentId=nope").body(Body::empty()).unwrap()).await.unwrap();
        assert_eq!(resp.status(), 404);
    }

    #[tokio::test]
    async fn onlyoffice_download_and_signed_callback_write_back() {
        use jsonwebtoken::{encode, Algorithm, EncodingKey, Header};
        let dir = tempfile::tempdir().unwrap();
        let secret = "callback-test-secret";
        let cfg = OnlyOfficeConfig { public_url: "http://localhost:8082".into(), backend_url: "http://webmail:8080".into(), jwt_secret: secret.into() };
        let store = Arc::new(Store::open(dir.path(), Some(cfg), true).unwrap());

        // Fake Document Server cache: serves the edited file bytes.
        let edited: &'static [u8] = b"PK\x03\x04edited-by-onlyoffice";
        let cache_app = Router::new().route(
            "/cache/edited.pptx",
            get(move || async move { ([(header::CONTENT_TYPE, "application/octet-stream")], edited) }),
        );
        let cache_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let cache_addr = cache_listener.local_addr().unwrap();
        tokio::spawn(async move {
            let _ = axum::serve(cache_listener, cache_app).await;
        });

        let app = build_router(store.clone(), None);
        // Get a signed download URL from a freshly built session
        let session = store.create_editor_session("m-q4-2", "att-q4-2-1", None).unwrap();
        let dl_url = session.config["document"]["url"].as_str().unwrap().to_string();
        let dl_path = dl_url.strip_prefix("http://webmail:8080").unwrap().to_string();
        let resp = app.clone().oneshot(Request::builder().uri(&dl_path).body(Body::empty()).unwrap()).await.unwrap();
        assert_eq!(resp.status(), 200);
        // Token capability URL for the Document Server: never cached.
        assert_eq!(resp.headers()[header::CACHE_CONTROL].to_str().unwrap(), "no-store");
        assert!(!resp.headers().contains_key(header::ETAG));
        let bytes = resp.into_body().collect().await.unwrap().to_bytes();
        assert!(bytes.starts_with(b"PK"));
        // Tampered token is rejected
        let resp = app.clone().oneshot(Request::builder().uri(format!("{dl_path}tampered")).body(Body::empty()).unwrap()).await.unwrap();
        assert_ne!(resp.status(), 200);

        let cb_url = session.config["editorConfig"]["callbackUrl"].as_str().unwrap().to_string();
        let cb_path = cb_url.strip_prefix("http://webmail:8080").unwrap().to_string();

        let make_callback = |status: u64, url: Option<String>, with_token: bool| -> Request<Body> {
            let mut payload = json!({"key": session.config["document"]["key"], "status": status});
            if let Some(u) = url {
                payload["url"] = Value::String(u);
            }
            let token = encode(&Header::new(Algorithm::HS256), &payload, &EncodingKey::from_secret(secret.as_bytes())).unwrap();
            let mut body = payload.clone();
            if with_token {
                body["token"] = Value::String(token);
            }
            Request::builder()
                .method("POST")
                .uri(&cb_path)
                .header("content-type", "application/json")
                .body(Body::from(body.to_string()))
                .unwrap()
        };

        // Editing statuses are acknowledged without writing
        let resp = app.clone().oneshot(make_callback(1, None, true)).await.unwrap();
        assert_eq!(body_json(resp).await["error"], 0);

        // Missing callback token is rejected
        let resp = app.clone().oneshot(make_callback(2, Some(format!("http://{cache_addr}/cache/edited.pptx")), false)).await.unwrap();
        assert_eq!(body_json(resp).await["error"], 1);

        // Valid save callback downloads edited bytes and overwrites the vault file
        let resp = app.clone().oneshot(make_callback(2, Some(format!("http://{cache_addr}/cache/edited.pptx")), true)).await.unwrap();
        assert_eq!(body_json(resp).await["error"], 0);
        let (_, att, path) = store.attachment("m-q4-2", "att-q4-2-1").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), edited);
        assert_eq!(att.size, edited.len() as u64);

        // Download after callback serves edited bytes
        let resp = app.clone().oneshot(Request::builder().uri(&dl_path).body(Body::empty()).unwrap()).await.unwrap();
        let bytes = resp.into_body().collect().await.unwrap().to_bytes();
        assert_eq!(&bytes[..], edited);

        // Callback token signed with the wrong secret fails
        let bad_token = encode(&Header::new(Algorithm::HS256), &json!({"status": 2, "url": "http://x"}), &EncodingKey::from_secret(b"wrong")).unwrap();
        let resp = app.clone().oneshot(Request::builder().method("POST").uri(&cb_path).header("content-type", "application/json").body(Body::from(json!({"status": 2, "token": bad_token}).to_string())).unwrap()).await.unwrap();
        assert_eq!(body_json(resp).await["error"], 1);
    }
    #[tokio::test]
    async fn host_origin_guard_blocks_rebinding_and_cross_site() {
        let (_dir, state) = test_state();
        let app = build_router(state.store.clone(), None);
        let get = |host: Option<&str>, origin: Option<&str>| {
            let mut builder = Request::builder().uri("/api/health");
            if let Some(host) = host {
                builder = builder.header("host", host);
            }
            if let Some(origin) = origin {
                builder = builder.header("origin", origin);
            }
            builder.body(Body::empty()).unwrap()
        };
        // Same-origin SPA and plain loopback clients pass.
        assert_eq!(app.clone().oneshot(get(Some("localhost:8080"), Some("http://localhost:8080"))).await.unwrap().status(), 200);
        assert_eq!(app.clone().oneshot(get(Some("127.0.0.1:8091"), None)).await.unwrap().status(), 200);
        assert_eq!(app.clone().oneshot(get(Some("[::1]:8080"), Some("http://[::1]:8080"))).await.unwrap().status(), 200);
        // DNS rebinding: attacker hostname resolving to loopback.
        assert_eq!(app.clone().oneshot(get(Some("evil.example.com"), None)).await.unwrap().status(), 403);
        // Cross-site POST from a malicious page (simple request, no preflight).
        let req = Request::builder()
            .method("POST")
            .uri("/api/emails/bulk")
            .header("host", "127.0.0.1:8080")
            .header("origin", "https://evil.example.com")
            .header("content-type", "application/json")
            .body(Body::from(json!({"ids": [], "action": "delete"}).to_string()))
            .unwrap();
        assert_eq!(app.clone().oneshot(req).await.unwrap().status(), 403);
        // Different loopback port is a different origin.
        assert_eq!(app.clone().oneshot(get(Some("localhost:8080"), Some("http://localhost:5173"))).await.unwrap().status(), 403);
        // Tauri webview origin is allowed with an exact-origin CORS echo.
        let resp = app.clone().oneshot(get(Some("127.0.0.1:54321"), Some("tauri://localhost"))).await.unwrap();
        assert_eq!(resp.status(), 200);
        assert_eq!(resp.headers()[header::ACCESS_CONTROL_ALLOW_ORIGIN].to_str().unwrap(), "tauri://localhost");
        let resp = app.clone().oneshot(get(Some("127.0.0.1:54321"), Some("http://tauri.localhost"))).await.unwrap();
        assert_eq!(resp.status(), 200);
        // Tauri preflight.
        let req = Request::builder()
            .method("OPTIONS")
            .uri("/api/emails/bulk")
            .header("host", "127.0.0.1:54321")
            .header("origin", "tauri://localhost")
            .header("access-control-request-method", "POST")
            .body(Body::empty())
            .unwrap();
        let resp = app.clone().oneshot(req).await.unwrap();
        assert_eq!(resp.status(), 204);
        assert_eq!(resp.headers()[header::ACCESS_CONTROL_ALLOW_ORIGIN].to_str().unwrap(), "tauri://localhost");
        // Health must not disclose the vault path.
        let resp = app.clone().oneshot(get(Some("localhost"), None)).await.unwrap();
        let health = body_json(resp).await;
        assert_eq!(health["vaultConfigured"], true);
        assert!(health.get("vault").is_none());
    }

    #[tokio::test]
    async fn move_to_folder_rejects_unknown_target() {
        let (_dir, state) = test_state();
        let app = build_router(state.store.clone(), None);
        for body in [
            json!({"ids": ["m-q4-2"], "targetPath": "../../etc", "targetLocalId": null}),
            json!({"ids": ["m-q4-2"], "targetPath": null, "targetLocalId": "imap:../../etc"}),
            json!({"ids": ["m-q4-2"], "targetPath": "不存在的資料夾", "targetLocalId": null}),
            json!({"ids": ["m-q4-2"], "targetPath": null, "targetLocalId": "starred"}),
        ] {
            let req = Request::builder()
                .method("POST")
                .uri("/api/emails/move-to-folder")
                .header("content-type", "application/json")
                .body(Body::from(body.to_string()))
                .unwrap();
            let resp = app.clone().oneshot(req).await.unwrap();
            assert_eq!(resp.status(), 400, "{body}");
        }
        // Standard view still works for local mail and reports not_found ids.
        let req = Request::builder()
            .method("POST")
            .uri("/api/emails/move-to-folder")
            .header("content-type", "application/json")
            .body(Body::from(json!({"ids": ["m-q4-2", "m-missing"], "targetPath": null, "targetLocalId": "archive"}).to_string()))
            .unwrap();
        let resp = app.clone().oneshot(req).await.unwrap();
        assert_eq!(resp.status(), 200);
        let result = body_json(resp).await;
        assert_eq!(result["updated"], 1);
        assert!(result["errors"].as_array().unwrap().iter().any(|e| e.as_str().unwrap().starts_with("not_found:")));
    }

    #[test]
    fn office_download_url_validation() {
        assert!(validate_office_download_url("http://onlyoffice/cache/f.docx").is_ok());
        assert!(validate_office_download_url("http://192.168.1.10:8082/cache/f.docx").is_ok());
        assert!(validate_office_download_url("file:///etc/passwd").is_err());
        assert!(validate_office_download_url("http://169.254.169.254/latest/meta-data/").is_err());
        assert!(validate_office_download_url("http://metadata.google.internal/").is_err());
        assert!(validate_office_download_url("http://user:pass@onlyoffice/f").is_err());
        assert!(validate_office_download_url("not a url").is_err());
    }

    #[tokio::test]
    async fn office_callback_ignores_unsigned_body_url_and_expired_exp() {
        use jsonwebtoken::{encode, Algorithm, EncodingKey, Header};
        let dir = tempfile::tempdir().unwrap();
        let secret = "callback-test-secret-2";
        let cfg = OnlyOfficeConfig { public_url: "http://localhost:8082".into(), backend_url: "http://webmail:8080".into(), jwt_secret: secret.into() };
        let store = Arc::new(Store::open(dir.path(), Some(cfg), true).unwrap());
        let app = build_router(store.clone(), None);
        let session = store.create_editor_session("m-q4-2", "att-q4-2-1", None).unwrap();
        let cb_url = session.config["editorConfig"]["callbackUrl"].as_str().unwrap().to_string();
        let cb_path = cb_url.strip_prefix("http://webmail:8080").unwrap().to_string();

        // Signed payload has status + the session doc key but NO url;
        // body tries to inject one.
        let token = encode(&Header::new(Algorithm::HS256), &json!({"status": 2, "key": session.doc_key}), &EncodingKey::from_secret(secret.as_bytes())).unwrap();
        let req = Request::builder()
            .method("POST")
            .uri(&cb_path)
            .header("content-type", "application/json")
            .body(Body::from(json!({"status": 2, "url": "http://169.254.169.254/x", "token": token}).to_string()))
            .unwrap();
        let resp = app.clone().oneshot(req).await.unwrap();
        assert_eq!(body_json(resp).await["error"], 1);

        // Expired exp in the signed payload is rejected.
        let token = encode(&Header::new(Algorithm::HS256), &json!({"status": 1, "exp": 1}), &EncodingKey::from_secret(secret.as_bytes())).unwrap();
        let req = Request::builder()
            .method("POST")
            .uri(&cb_path)
            .header("content-type", "application/json")
            .body(Body::from(json!({"status": 1, "token": token}).to_string()))
            .unwrap();
        let resp = app.clone().oneshot(req).await.unwrap();
        assert_eq!(body_json(resp).await["error"], 1);
    }

    #[tokio::test]
    async fn office_callback_with_stale_doc_key_is_idempotently_ignored() {
        use jsonwebtoken::{encode, Algorithm, EncodingKey, Header};
        let dir = tempfile::tempdir().unwrap();
        let secret = "callback-test-secret-r4";
        let cfg = OnlyOfficeConfig { public_url: "http://localhost:8082".into(), backend_url: "http://webmail:8080".into(), jwt_secret: secret.into() };
        let store = Arc::new(Store::open(dir.path(), Some(cfg), true).unwrap());
        let app = build_router(store.clone(), None);
        let session = store.create_editor_session("m-q4-2", "att-q4-2-1", None).unwrap();
        let cb_url = session.config["editorConfig"]["callbackUrl"].as_str().unwrap().to_string();
        let cb_path = cb_url.strip_prefix("http://webmail:8080").unwrap().to_string();
        let (_, _, path) = store.attachment("m-q4-2", "att-q4-2-1").unwrap();
        let before = std::fs::read(&path).unwrap();

        // Late callback from an older session: signed payload names a
        // different document key. It must be acknowledged with
        // error 0 (so the Document Server stops retrying) and must
        // not touch the attachment — even though its URL is hostile.
        let token = encode(
            &Header::new(Algorithm::HS256),
            &json!({"status": 2, "key": "deadbeef-stale-key", "url": "http://169.254.169.254/x"}),
            &EncodingKey::from_secret(secret.as_bytes()),
        )
        .unwrap();
        let req = Request::builder()
            .method("POST")
            .uri(&cb_path)
            .header("content-type", "application/json")
            .body(Body::from(json!({"status": 2, "key": "deadbeef-stale-key", "token": token}).to_string()))
            .unwrap();
        let resp = app.oneshot(req).await.unwrap();
        assert_eq!(body_json(resp).await["error"], 0);
        assert_eq!(std::fs::read(&path).unwrap(), before, "stale callback must not overwrite");
    }

    #[tokio::test]
    async fn raster_upload_is_inline_with_csp_svg_is_attachment() {
        let (_dir, state) = test_state();
        let app = build_router(state.store.clone(), None);
        let png = state.store.store_upload(Some("a.png"), Some("image/png"), vec![0x89, b'P', b'N', b'G']).unwrap();
        let resp = app.clone().oneshot(Request::builder().uri(format!("/api/uploads/{}", png.id)).body(Body::empty()).unwrap()).await.unwrap();
        assert_eq!(resp.status(), 200);
        assert!(resp.headers()[header::CONTENT_DISPOSITION].to_str().unwrap().starts_with("inline;"));
        assert_eq!(resp.headers()[header::CONTENT_SECURITY_POLICY].to_str().unwrap(), "sandbox");
        assert_eq!(resp.headers()[header::X_CONTENT_TYPE_OPTIONS].to_str().unwrap(), "nosniff");
        let svg = state.store.store_upload(Some("a.svg"), Some("image/svg+xml"), b"<svg onload=alert(1)>".to_vec()).unwrap();
        let resp = app.clone().oneshot(Request::builder().uri(format!("/api/uploads/{}", svg.id)).body(Body::empty()).unwrap()).await.unwrap();
        assert_eq!(resp.status(), 200);
        assert!(resp.headers()[header::CONTENT_DISPOSITION].to_str().unwrap().starts_with("attachment;"));
    }


    #[tokio::test]
    async fn probe_move_target_folder_case_exact() {
        let (_dir, state) = test_state();
        let def = |name: &str| webmail_core::model::ServerFolderDef {
            name: name.into(), display_name: name.into(),
            delimiter: Some("/".into()), special_use: None,
            special_use_from_attributes: false,
            local_id: format!("imap:{name}"), selectable: true,
        };
        state.store.save_server_folders(vec![def("Foo"), def("foo")]).unwrap();
        let app = build_router(state.store.clone(), None);
        let req = Request::builder().method("POST").uri("/api/emails/move-to-folder")
            .header("content-type", "application/json")
            .body(Body::from(json!({"ids": ["m-q4-2"], "targetPath": "foo", "targetLocalId": null}).to_string()))
            .unwrap();
        let resp = app.oneshot(req).await.unwrap();
        let result = body_json(resp).await;
        assert_eq!(result["targetPath"], "foo", "{result}");
    }

    #[tokio::test]
    async fn probe_host_origin_malformed_authorities_rejected() {
        let (_dir, state) = test_state();
        let app = build_router(state.store.clone(), None);
        for (host, origin) in [
            ("localhost:8080", "http://localhost:8080:8080"),
            ("localhost:8080", "ftp://localhost:8080"),
            ("localhost:abc", "http://localhost"),
            ("localhost:8080", "http://localhost:+8080"),
        ] {
            let req = Request::builder().uri("/api/health")
                .header("host", host).header("origin", origin)
                .body(Body::empty()).unwrap();
            assert_eq!(app.clone().oneshot(req).await.unwrap().status(), 403, "{host} {origin}");
        }
    }

    #[test]
    fn probe_office_download_url_metadata_variants() {
        for url in [
            "http://169.254.169.254./latest/",
            "http://[::ffff:169.254.169.254]/latest/",
            "http://metadata.google.internal./",
        ] {
            assert!(validate_office_download_url(url).is_err(), "{url}");
        }
    }


    /// Seed a vault, then rewrite index/settings so it contains:
    /// foreign-account mail, local/demo mail, an already-answered local
    /// invite, and current-account synced mail already in Archive.
    /// Current account: current@example.com on 127.0.0.1:1 (unreachable;
    /// nothing in these tests may need a real IMAP connection).
    fn foreign_mail_state() -> (tempfile::TempDir, AppState, ForeignIds) {
        let dir = tempfile::tempdir().unwrap();
        {
            let _store = Store::open(dir.path(), None, true).unwrap();
        }
        let index_path = dir.path().join("index.json");
        let mut index: Value =
            serde_json::from_slice(&std::fs::read(&index_path).unwrap()).unwrap();
        let emails = index["emails"].as_array_mut().unwrap();
        let inbox: Vec<usize> = emails
            .iter()
            .enumerate()
            .filter(|(_, e)| e["folder"] == "inbox")
            .map(|(i, _)| i)
            .collect();
        assert!(inbox.len() >= 4, "seed needs at least 4 inbox mails");
        let (foreign_i, local_i, invite_i, archived_i) =
            (inbox[0], inbox[1], inbox[2], inbox[3]);
        let id_of = |emails: &[Value], i: usize| emails[i]["id"].as_str().unwrap().to_string();
        let ids = ForeignIds {
            foreign: id_of(emails, foreign_i),
            local: id_of(emails, local_i),
            invite: id_of(emails, invite_i),
            archived: id_of(emails, archived_i),
        };
        let calendar = |rsvp: Option<&str>| {
            json!({
                "uid": "evt-foreign-test",
                "method": "REQUEST",
                "summary": "會議",
                "dtstart": "2026-12-25T10:00:00",
                "organizer": {"name": "Org", "email": "org@example.com"},
                "attendees": [],
                "status": "CONFIRMED",
                "rsvp": rsvp,
            })
        };
        // Foreign-account synced mail with an unanswered invite.
        emails[foreign_i]["accountKey"] =
            json!("old@example.com|old@example.com|imap.old.example|993|tls");
        emails[foreign_i]["imapLocations"] =
            json!([{"folder": "INBOX", "uid": 42, "uidValidity": 7}]);
        emails[foreign_i]["imapUid"] = json!(42);
        emails[foreign_i]["uidValidity"] = json!(7);
        emails[foreign_i]["imapFolder"] = json!("INBOX");
        emails[foreign_i]["read"] = json!(false);
        emails[foreign_i]["starred"] = json!(false);
        emails[foreign_i]["labels"] = json!([]);
        emails[foreign_i]["calendar"] = calendar(None);
        // Local/demo mail.
        emails[local_i]["accountKey"] = Value::Null;
        emails[local_i]["imapLocations"] = json!([]);
        emails[local_i]["messageId"] = Value::Null;
        emails[local_i]["read"] = json!(false);
        emails[local_i]["folder"] = json!("inbox");
        // Local invite already answered "accepted".
        emails[invite_i]["accountKey"] = Value::Null;
        emails[invite_i]["imapLocations"] = json!([]);
        emails[invite_i]["messageId"] = Value::Null;
        emails[invite_i]["folder"] = json!("inbox");
        emails[invite_i]["calendar"] = calendar(Some("accepted"));
        // Current-account synced mail already in Archive.
        emails[archived_i]["accountKey"] =
            json!("current@example.com|current@example.com|127.0.0.1|1|none");
        emails[archived_i]["imapLocations"] =
            json!([{"folder": "Archive", "uid": 9, "uidValidity": 7}]);
        emails[archived_i]["folder"] = json!("archive");
        emails[archived_i]["read"] = json!(true);
        std::fs::write(&index_path, serde_json::to_vec(&index).unwrap()).unwrap();
        std::fs::write(
            dir.path().join("settings.json"),
            json!({
                "name": "Current", "email": "current@example.com",
                "username": "current@example.com", "password": "secret",
                "imapHost": "127.0.0.1", "imapPort": 1,
                "imapSecurity": "none", "imapFolder": "INBOX",
                "imapFolders": ["INBOX"], "syncLimit": 10,
                "autoSync": false,
                "smtpHost": "", "smtpPort": 465, "smtpSecurity": "tls"
            })
            .to_string(),
        )
        .unwrap();
        let store = Arc::new(Store::open(dir.path(), None, true).unwrap());
        (dir, AppState::new(store), ids)
    }

    struct ForeignIds {
        foreign: String,
        local: String,
        invite: String,
        archived: String,
    }

    async fn post_json(app: &Router, uri: &str, body: Value) -> Response {
        app.clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(uri)
                    .header("content-type", "application/json")
                    .body(Body::from(body.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn store_error_conflict_maps_to_409() {
        let resp = store_error_response(StoreError::Conflict("草稿已被寄出".into()));
        assert_eq!(resp.status(), 409);
        assert!(body_json(resp).await["error"].as_str().unwrap().contains("草稿已被寄出"));
    }

    #[tokio::test]
    async fn foreign_account_mail_is_never_mutated() {
        let (_dir, state, ids) = foreign_mail_state();
        let app = build_router(state.store.clone(), None);

        // markRead mixed with local mail: only the local one changes.
        let resp = post_json(
            &app,
            "/api/emails/bulk",
            json!({"ids": [ids.foreign, ids.local], "action": "markRead"}),
        )
        .await;
        assert_eq!(resp.status(), 200);
        let result = body_json(resp).await;
        assert_eq!(result["updated"], 1, "{result}");
        assert!(
            result["errors"].as_array().unwrap().iter().any(|e| e
                .as_str()
                .unwrap()
                .contains("此信屬於其他帳號（切換帳號前的郵件），未變更；切回原帳號後再操作")),
            "{result}"
        );
        assert!(!state.store.email_by_id(&ids.foreign).unwrap().read);
        assert!(state.store.email_by_id(&ids.local).unwrap().read);

        // Star / archive / delete / label on foreign mail alone: no-op
        // with an explicit error, never counted as updated. Delete must
        // not destroy the only local copy.
        let label_id = state.store.bootstrap().labels[0].id.clone();
        for body in [
            json!({"ids": [ids.foreign], "action": "star"}),
            json!({"ids": [ids.foreign], "action": "archive"}),
            json!({"ids": [ids.foreign], "action": "delete"}),
            json!({"ids": [ids.foreign], "action": "addLabel", "label": label_id}),
        ] {
            let resp = post_json(&app, "/api/emails/bulk", body.clone()).await;
            assert_eq!(resp.status(), 200, "{body}");
            let result = body_json(resp).await;
            assert_eq!(result["updated"], 0, "{body} -> {result}");
            assert!(
                result["errors"].as_array().unwrap().iter().any(|e| e
                    .as_str()
                    .unwrap()
                    .contains("其他帳號")),
                "{body} -> {result}"
            );
        }
        let foreign = state.store.email_by_id(&ids.foreign).unwrap();
        assert_eq!(foreign.folder, "inbox");
        assert!(!foreign.starred);
        assert!(foreign.labels.is_empty());

        // Move-to-folder refuses foreign mail too.
        let resp = post_json(
            &app,
            "/api/emails/move-to-folder",
            json!({"ids": [ids.foreign], "targetPath": null, "targetLocalId": "archive"}),
        )
        .await;
        let result = body_json(resp).await;
        assert_eq!(result["updated"], 0, "{result}");
        assert!(result["errors"].as_array().unwrap().iter().any(|e| e
            .as_str()
            .unwrap()
            .contains("其他帳號")));
        assert_eq!(state.store.email_by_id(&ids.foreign).unwrap().folder, "inbox");

        // Original .eml / forward-original: explicit 404.
        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/api/emails/{}/eml", ids.foreign))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), 404);
        assert!(body_json(resp).await["error"].as_str().unwrap().contains("其他帳號"));
        let resp = post_json(
            &app,
            &format!("/api/emails/{}/forward-original", ids.foreign),
            json!({"to": ["someone@example.com"]}),
        )
        .await;
        assert_eq!(resp.status(), 404);
        assert!(body_json(resp).await["error"].as_str().unwrap().contains("其他帳號"));

        // RSVP on a foreign invite: 409, nothing recorded.
        let resp = post_json(
            &app,
            &format!("/api/emails/{}/rsvp", ids.foreign),
            json!({"response": "accepted"}),
        )
        .await;
        assert_eq!(resp.status(), 409);
        assert!(body_json(resp).await["error"].as_str().unwrap().contains("其他帳號"));
        assert!(state
            .store
            .email_by_id(&ids.foreign)
            .unwrap()
            .calendar
            .unwrap()
            .rsvp
            .is_none());

        // Bulk-query over the inbox excludes foreign mail and reports it.
        let resp = post_json(
            &app,
            "/api/emails/bulk-query",
            json!({"query": {"folder": "inbox"}, "action": "markRead"}),
        )
        .await;
        assert_eq!(resp.status(), 200);
        let result = body_json(resp).await;
        assert!(
            result["errors"].as_array().unwrap().iter().any(|e| e
                .as_str()
                .unwrap()
                .contains("其他帳號")),
            "{result}"
        );
        assert!(!state.store.email_by_id(&ids.foreign).unwrap().read);
    }

    #[tokio::test]
    async fn move_already_in_target_is_idempotent_success() {
        let (_dir, state, ids) = foreign_mail_state();
        let app = build_router(state.store.clone(), None);
        // Synced current-account mail already in Archive: moving to
        // Archive again succeeds without any IMAP connection (the
        // configured server is unreachable in this fixture).
        for _ in 0..2 {
            let resp = post_json(
                &app,
                "/api/emails/move-to-folder",
                json!({"ids": [ids.archived], "targetPath": null, "targetLocalId": "archive"}),
            )
            .await;
            assert_eq!(resp.status(), 200);
            let result = body_json(resp).await;
            assert_eq!(result["updated"], 1, "{result}");
            assert!(result.get("errors").is_none(), "{result}");
            let resp = post_json(
                &app,
                "/api/emails/bulk",
                json!({"ids": [ids.archived], "action": "archive"}),
            )
            .await;
            let result = body_json(resp).await;
            assert_eq!(result["updated"], 1, "{result}");
        }
    }

    #[tokio::test]
    async fn rsvp_same_response_is_idempotent_and_serialized() {
        let (_dir, state, ids) = foreign_mail_state();
        let app = build_router(state.store.clone(), None);
        // Already accepted; repeating it succeeds without SMTP (SMTP is
        // unconfigured in this fixture, so a re-send would fail).
        let rsvp_uri = format!("/api/emails/{}/rsvp", ids.invite);
        let (first, second) = tokio::join!(
            post_json(&app, &rsvp_uri, json!({"response": "accepted"})),
            post_json(&app, &rsvp_uri, json!({"response": "accepted"})),
        );
        for resp in [first, second] {
            assert_eq!(resp.status(), 200);
            let value = body_json(resp).await;
            assert_eq!(value["alreadyReplied"], true, "{value}");
            assert_eq!(value["delivered"], true, "{value}");
        }
        // Changing one's mind goes through the send path (and fails here
        // only because SMTP is unconfigured); the recorded reply stands.
        let resp = post_json(
            &app,
            &format!("/api/emails/{}/rsvp", ids.invite),
            json!({"response": "declined"}),
        )
        .await;
        assert_eq!(resp.status(), 400);
        assert_eq!(
            state.store.email_by_id(&ids.invite).unwrap().calendar.unwrap().rsvp.as_deref(),
            Some("accepted")
        );
    }

    #[tokio::test]
    async fn extractor_errors_are_chinese_json_with_status_preserved() {
        let (_dir, state) = test_state();
        let app = build_router(state.store.clone(), None);
        let post_raw = |uri: &'static str, body: String| {
            let app = app.clone();
            async move {
                app.oneshot(
                    Request::builder()
                        .method("POST")
                        .uri(uri)
                        .header("content-type", "application/json")
                        .body(Body::from(body))
                        .unwrap(),
                )
                .await
                .unwrap()
            }
        };
        // JSON syntax error -> 400
        let resp = post_raw("/api/emails/bulk", "{".to_string()).await;
        assert_eq!(resp.status(), 400);
        assert!(body_json(resp).await["error"].as_str().unwrap().contains("請求參數錯誤"));
        // Unknown field -> 422
        let resp = post_raw(
            "/api/emails/bulk",
            json!({"ids": [], "action": "markRead", "bogus": 1}).to_string(),
        )
        .await;
        assert_eq!(resp.status(), 422);
        assert!(body_json(resp).await["error"].as_str().unwrap().contains("請求資料格式錯誤"));
        // Wrong type -> 422
        let resp = post_raw(
            "/api/emails/bulk",
            json!({"ids": "x", "action": "markRead"}).to_string(),
        )
        .await;
        assert_eq!(resp.status(), 422);
        // Query type error -> 400
        let resp = app
            .clone()
            .oneshot(Request::builder().uri("/api/threads?limit=abc").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(resp.status(), 400);
        assert!(body_json(resp).await["error"].as_str().unwrap().contains("請求參數錯誤"));
        // Unknown query param on a deny-unknown-fields struct -> Chinese
        // 400; on a lenient struct it is ignored as before.
        let resp = app
            .clone()
            .oneshot(Request::builder().uri("/api/threads?bogus=1").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(resp.status(), 400);
        assert!(body_json(resp).await["error"].is_string());
        let resp = app
            .clone()
            .oneshot(Request::builder().uri("/api/media/kyoto?w=10&bogus=1").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(resp.status(), 200);
        // Oversized JSON body -> 413
        let big = format!(
            "{{\"ids\":[\"{}\"],\"action\":\"markRead\"}}",
            "a".repeat(2 * 1024 * 1024 + 1024)
        );
        let resp = post_raw("/api/emails/bulk", big).await;
        assert_eq!(resp.status(), 413);
        assert!(body_json(resp).await["error"].as_str().unwrap().contains("過大"));
        // Ids cap -> 400 with the limit spelled out (bulk and move).
        let many: Vec<String> = (0..=MAX_IDS_PER_REQUEST).map(|i| format!("m-{i}")).collect();
        let resp = post_json(&app, "/api/emails/bulk", json!({"ids": many, "action": "markRead"})).await;
        assert_eq!(resp.status(), 400);
        assert!(body_json(resp).await["error"].as_str().unwrap().contains("10000"));
        let many: Vec<String> = (0..=MAX_IDS_PER_REQUEST).map(|i| format!("m-{i}")).collect();
        let resp = post_json(
            &app,
            "/api/emails/move-to-folder",
            json!({"ids": many, "targetPath": null, "targetLocalId": "archive"}),
        )
        .await;
        assert_eq!(resp.status(), 400);
        assert!(body_json(resp).await["error"].as_str().unwrap().contains("10000"));
        // Office editor without parameters -> 400, not 500.
        let resp = app
            .clone()
            .oneshot(Request::builder().uri("/api/office/editor").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(resp.status(), 400);
        assert!(body_text(resp).await.contains("缺少"));
    }

    #[tokio::test]
    async fn server_moves_abort_when_account_changed_before_lock() {
        let (_dir, state, ids) = foreign_mail_state();
        // Snapshot naming a different account than the stored settings:
        // the batch must refuse inside the lock instead of operating
        // with the stale snapshot.
        let mut stale = state.store.settings();
        stale.email = "someone-else@example.com".to_string();
        stale.username = "someone-else@example.com".to_string();
        let err = execute_server_moves(
            &state,
            stale,
            vec![ids.archived.clone()],
            "inbox".to_string(),
            None,
            false,
            None,
        )
        .await
        .err()
        .expect("account change must abort the batch");
        assert!(err.contains("帳號設定已變更"), "{err}");
        assert_eq!(state.store.email_by_id(&ids.archived).unwrap().folder, "archive");
        // Manual sync validation happens on fresh settings inside the
        // lock and is reported as a configuration error.
        let (_dir2, state2) = test_state();
        let err = state2
            .sync
            .run_sync_current_blocking(&state2.store)
            .err()
            .expect("unconfigured sync must fail");
        assert!(err.starts_with("未設定："), "{err}");
    }

    #[tokio::test]
    async fn embedded_server_starts_idle_supervisor() {
        let dir = tempfile::tempdir().unwrap();
        // Seed the vault first: settings without an index.json is
        // refused (it would otherwise bury a real account in demo mail).
        {
            let _store = Store::open(dir.path(), None, true).unwrap();
        }
        // Configured but unreachable IMAP: supervisor should still come
        // up and report enabled/connecting-or-backoff via health.
        std::fs::write(
            dir.path().join("settings.json"),
            json!({
                "name": "Ming", "email": "ming@example.com",
                "username": "ming@example.com", "password": "secret",
                "imapHost": "127.0.0.1", "imapPort": 1,
                "imapSecurity": "none", "imapFolder": "INBOX",
                "imapFolders": ["INBOX"], "syncLimit": 10,
                "autoSync": true,
                "smtpHost": "", "smtpPort": 465, "smtpSecurity": "tls"
            })
            .to_string(),
        )
        .unwrap();
        let server = start_embedded(dir.path().to_path_buf()).await.unwrap();
        let client = reqwest::Client::new();
        let mut enabled = false;
        for _ in 0..50 {
            if let Ok(resp) = client
                .get(format!("{}/api/sync/status", server.base_url))
                .send()
                .await
            {
                if let Ok(value) = resp.json::<Value>().await {
                    if value["enabled"] == true {
                        enabled = true;
                        break;
                    }
                }
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        server.abort();
        assert!(enabled, "embedded IDLE supervisor never reported enabled");
    }

    #[tokio::test]
    async fn health_vault_warnings_import_eml_and_rebuild() {
        let (dir, state) = test_state();
        // Orphan .md planted before a fresh open is reported in health.
        std::fs::write(
            dir.path().join("vault/mail/inbox/orphan-y.md"),
            "---\nid: \"orphan-y\"\n---\n\norphan\n",
        )
        .unwrap();
        drop(state);
        let store = Arc::new(Store::open(dir.path(), None, true).unwrap());
        let app = build_router(store, None);

        // Health is liveness-only now; vault health rides bootstrap.
        let resp = app
            .clone()
            .oneshot(Request::builder().uri("/api/health").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(resp.status(), 200);
        assert_eq!(
            resp.headers().get(header::CACHE_CONTROL).unwrap(),
            "no-store"
        );
        assert!(resp.headers().contains_key(header::CONTENT_SECURITY_POLICY));
        let health = body_json(resp).await;
        assert_eq!(health["ok"], true);
        assert!(health.get("vaultHealth").is_none());
        assert!(health.get("idle").is_none());
        let resp = app
            .clone()
            .oneshot(Request::builder().uri("/api/bootstrap").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(resp.status(), 200);
        let boot = body_json(resp).await;
        assert_eq!(boot["vaultHealth"]["orphanMd"], 1);
        assert_eq!(boot["vaultHealth"]["indexFromBackup"], false);
        assert!(!boot["vaultHealth"]["warnings"].as_array().unwrap().is_empty());

        // Import a .eml via multipart.
        let boundary = "----webmaila-test-boundary";
        let eml = "From: Alice <alice@example.com>\r\nTo: alex.lin@webmaila.app\r\nSubject: Server EML test\r\nMessage-ID: <server-eml-1@example.com>\r\nDate: Thu, 25 Dec 2026 10:00:00 +0800\r\nContent-Type: text/plain; charset=utf-8\r\n\r\nserver eml body\r\n";
        let multipart = format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"test.eml\"\r\nContent-Type: message/rfc822\r\n\r\n{eml}\r\n--{boundary}--\r\n"
        );
        let req = Request::builder()
            .method("POST")
            .uri("/api/emails/import-eml")
            .header("content-type", format!("multipart/form-data; boundary={boundary}"))
            .body(Body::from(multipart.clone()))
            .unwrap();
        let resp = app.clone().oneshot(req).await.unwrap();
        assert_eq!(resp.status(), 201);
        let report = body_json(resp).await;
        assert_eq!(report["added"], 1);
        // Again: deduped.
        let req = Request::builder()
            .method("POST")
            .uri("/api/emails/import-eml")
            .header("content-type", format!("multipart/form-data; boundary={boundary}"))
            .body(Body::from(multipart))
            .unwrap();
        let resp = app.clone().oneshot(req).await.unwrap();
        assert_eq!(resp.status(), 201);
        assert_eq!(body_json(resp).await["skipped"], 1);
        // It is searchable in the inbox.
        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/threads?folder=inbox&q=Server%20EML%20test&limit=10")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let page = body_json(resp).await;
        assert_eq!(page["total"], 1);

        // Rebuild requires confirm, then succeeds with a backup name.
        let req = Request::builder()
            .method("POST")
            .uri("/api/vault/rebuild-index")
            .header("content-type", "application/json")
            .body(Body::from(json!({}).to_string()))
            .unwrap();
        let resp = app.clone().oneshot(req).await.unwrap();
        assert_eq!(resp.status(), 400);
        let req = Request::builder()
            .method("POST")
            .uri("/api/vault/rebuild-index")
            .header("content-type", "application/json")
            .body(Body::from(json!({"confirm": true}).to_string()))
            .unwrap();
        let resp = app.clone().oneshot(req).await.unwrap();
        assert_eq!(resp.status(), 200);
        let report = body_json(resp).await;
        assert!(report["rebuilt"].as_u64().unwrap() > 50);
        assert!(report["backupFile"].as_str().unwrap().contains("pre-rebuild"));
    }

    /// Full Microsoft OAuth flow against a mock token endpoint + fake
    /// IMAP server: state mismatch and email mismatch are rejected
    /// without saving tokens; the happy path persists (DPAPI-encrypted
    /// on Windows), the API never returns tokens, state cannot replay,
    /// and disconnect clears the grant.
    #[tokio::test]
    async fn microsoft_oauth_flow_state_email_and_disconnect() {
        use std::io::{BufRead as _, BufReader, Read as _, Write as _};

        // Mock Microsoft token endpoint; id_token email is switchable.
        let id_email = Arc::new(std::sync::Mutex::new("someone-else@hotmail.com".to_string()));
        let token_listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let token_port = token_listener.local_addr().unwrap().port();
        {
            let id_email = id_email.clone();
            std::thread::spawn(move || {
                for stream in token_listener.incoming() {
                    let Ok(mut stream) = stream else { continue };
                    let id_email = id_email.clone();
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
                                    let head =
                                        String::from_utf8_lossy(&buf[..pos]).to_lowercase();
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
                        let email = id_email.lock().unwrap().clone();
                        // base64url({"email":"..."}) without padding
                        let payload = {
                            const A: &[u8] =
                                b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
                            let raw = format!(r#"{{"email":"{email}"}}"#);
                            let bytes = raw.as_bytes();
                            let mut out = String::new();
                            for c in bytes.chunks(3) {
                                let b = [c[0], *c.get(1).unwrap_or(&0), *c.get(2).unwrap_or(&0)];
                                let n =
                                    ((b[0] as u32) << 16) | ((b[1] as u32) << 8) | b[2] as u32;
                                out.push(A[(n >> 18) as usize & 63] as char);
                                out.push(A[(n >> 12) as usize & 63] as char);
                                if c.len() > 1 {
                                    out.push(A[(n >> 6) as usize & 63] as char);
                                }
                                if c.len() > 2 {
                                    out.push(A[n as usize & 63] as char);
                                }
                            }
                            out
                        };
                        let json = format!(
                            r#"{{"access_token":"access-live","refresh_token":"refresh-live-secret","expires_in":3600,"id_token":"h.{payload}.s"}}"#
                        );
                        let response = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{json}",
                            json.len()
                        );
                        let _ = stream.write_all(response.as_bytes());
                    });
                }
            });
        }
        std::env::set_var(
            webmail_core::oauth::OAUTH_BASE_ENV,
            format!("http://127.0.0.1:{token_port}"),
        );

        // Fake IMAP server accepting XOAUTH2 (multiple connections).
        let imap_listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let imap_port = imap_listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for stream in imap_listener.incoming() {
                let Ok(stream) = stream else { continue };
                std::thread::spawn(move || {
                    let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
                    let mut reader = BufReader::new(stream.try_clone().unwrap());
                    let mut writer = stream;
                    let _ = writer.write_all(b"* OK fake IMAP\r\n");
                    loop {
                        let mut line = String::new();
                        if reader.read_line(&mut line).unwrap_or(0) == 0 {
                            break;
                        }
                        let trimmed = line.trim().to_string();
                        let mut parts = trimmed.splitn(2, ' ');
                        let tag = parts.next().unwrap_or("a").to_string();
                        let rest = parts.next().unwrap_or("").to_ascii_uppercase();
                        if rest.starts_with("AUTHENTICATE") {
                            let _ = writer.write_all(b"+ \r\n");
                            let mut payload = String::new();
                            let _ = reader.read_line(&mut payload);
                            let _ = writer
                                .write_all(format!("{tag} OK authenticated\r\n").as_bytes());
                        } else if rest.starts_with("SELECT") || rest.starts_with("EXAMINE") {
                            let _ = writer.write_all(
                                format!("* 1 EXISTS\r\n{tag} OK [READ-WRITE] selected\r\n")
                                    .as_bytes(),
                            );
                        } else if rest.starts_with("LOGOUT") {
                            let _ = writer
                                .write_all(format!("* BYE bye\r\n{tag} OK logout\r\n").as_bytes());
                            break;
                        } else {
                            let _ =
                                writer.write_all(format!("{tag} OK done\r\n").as_bytes());
                        }
                    }
                });
            }
        });

        let (dir, state) = test_state();
        let app = build_router(state.store.clone(), None);
        let form = json!({
            "name": "User", "email": "user@hotmail.com", "username": "user@hotmail.com",
            "authMode": "microsoftOAuth2", "microsoftClientId": "client-123",
            "imapHost": "127.0.0.1", "imapPort": imap_port, "imapSecurity": "none",
            "imapFolder": "INBOX", "imapFolders": ["INBOX"], "syncLimit": 100,
            "autoSync": false, "smtpHost": "", "smtpPort": 587, "smtpSecurity": "starttls"
        });
        let start = |app: Router| {
            let form = form.clone();
            async move {
                let resp = app
                    .oneshot(
                        Request::builder()
                            .method("POST")
                            .uri("/api/oauth/microsoft/start")
                            .header("host", "localhost:8091")
                            .header("content-type", "application/json")
                            .body(Body::from(form.to_string()))
                            .unwrap(),
                    )
                    .await
                    .unwrap();
                assert_eq!(resp.status(), 200);
                let body = body_json(resp).await;
                assert_eq!(
                    body["redirectUri"],
                    "http://localhost:8091/api/oauth/microsoft/callback"
                );
                let url = body["authorizeUrl"].as_str().unwrap().to_string();
                assert!(url.contains("code_challenge_method=S256"), "{url}");
                let raw_state = url
                    .split("state=")
                    .nth(1)
                    .unwrap()
                    .split('&')
                    .next()
                    .unwrap()
                    .to_string();
                raw_state.replace("%2D", "-").replace("%5F", "_")
            }
        };
        let callback = |app: Router, uri: String| async move {
            app.oneshot(
                Request::builder()
                    .uri(uri)
                    .header("host", "localhost:8091")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap()
        };

        // 1) State mismatch: rejected, nothing saved.
        let _state1 = start(app.clone()).await;
        let resp = callback(
            app.clone(),
            "/api/oauth/microsoft/callback?code=abc&state=forged-state".to_string(),
        )
        .await;
        assert_eq!(resp.status(), 400);
        assert!(body_text(resp).await.contains("登入失敗"));
        assert!(state.store.settings().microsoft_refresh_token.is_empty());

        // 2) Email mismatch: rejected, nothing saved.
        let state2 = start(app.clone()).await;
        let resp = callback(
            app.clone(),
            format!("/api/oauth/microsoft/callback?code=abc&state={state2}"),
        )
        .await;
        assert_eq!(resp.status(), 400);
        let page = body_text(resp).await;
        assert!(page.contains("不一致"), "{page}");
        assert!(state.store.settings().microsoft_refresh_token.is_empty());

        // 3) Happy path: IMAP probe passes, tokens saved, API hides them.
        *id_email.lock().unwrap() = "user@hotmail.com".to_string();
        let state3 = start(app.clone()).await;
        let resp = callback(
            app.clone(),
            format!("/api/oauth/microsoft/callback?code=abc&state={state3}"),
        )
        .await;
        assert_eq!(resp.status(), 200);
        assert!(body_text(resp).await.contains("登入成功"));
        let settings = state.store.settings();
        assert_eq!(settings.microsoft_refresh_token, "refresh-live-secret");
        assert_eq!(settings.microsoft_account_email, "user@hotmail.com");
        assert!(settings.credential_ready());
        // settings.json at rest: no plain refresh token on Windows.
        let on_disk = std::fs::read_to_string(dir.path().join("settings.json")).unwrap();
        #[cfg(windows)]
        {
            assert!(on_disk.contains("dpapi:"), "{on_disk}");
            assert!(!on_disk.contains("refresh-live-secret"));
        }
        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/settings")
                    .header("host", "localhost:8091")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let public_text = body_text(resp).await;
        assert!(public_text.contains("\"microsoftConnected\":true"), "{public_text}");
        assert!(!public_text.contains("refresh-live-secret"));
        assert!(!public_text.contains("access-live"));

        // 4) Replay of the same state/code is rejected.
        let resp = callback(
            app.clone(),
            format!("/api/oauth/microsoft/callback?code=abc&state={state3}"),
        )
        .await;
        assert_eq!(resp.status(), 400);

        // 5) Disconnect clears the grant locally.
        let resp = post_json(&app, "/api/oauth/microsoft/disconnect", json!({})).await;
        assert_eq!(resp.status(), 200);
        let body = body_json(resp).await;
        assert_eq!(body["settings"]["microsoftConnected"], false);
        assert!(body["message"].as_str().unwrap().contains("撤銷"));
        assert!(state.store.settings().microsoft_refresh_token.is_empty());

        std::env::remove_var(webmail_core::oauth::OAUTH_BASE_ENV);
    }

}
