//! OnlyOffice Document Server integration: signed editor configuration, signed
//! download/callback references and callback token validation.

use crate::model::{Attachment, ACCOUNT_EMAIL, ACCOUNT_NAME};
use jsonwebtoken::{decode, encode, Algorithm, DecodingKey, EncodingKey, Header, Validation};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};
use thiserror::Error;

pub const DOWNLOAD_TTL_SECS: i64 = 12 * 60 * 60;
pub const CALLBACK_TTL_SECS: i64 = 7 * 24 * 60 * 60;

#[derive(Debug, Error)]
pub enum OfficeError {
    #[error("此站台尚未設定 OnlyOffice Document Server")]
    Disabled,
    #[error("此附件格式不支援 OnlyOffice 開啟")]
    Unsupported,
    #[error("OnlyOffice 憑證無效或已過期")]
    InvalidToken,
    #[error("簽章失敗：{0}")]
    Signing(String),
}

#[derive(Clone, Debug)]
pub struct OnlyOfficeConfig {
    /// URL the browser uses to reach Document Server (e.g. http://localhost:8082).
    pub public_url: String,
    /// URL Document Server uses to reach this WebMailA backend for downloads/callbacks.
    pub backend_url: String,
    pub jwt_secret: String,
}

impl OnlyOfficeConfig {
    /// Read configuration from environment. Disabled unless public URL + JWT secret exist.
    pub fn from_env(default_backend_url: &str) -> Option<Self> {
        let public_url = std::env::var("WEBMAIL_ONLYOFFICE_PUBLIC_URL").ok()?.trim().trim_end_matches('/').to_string();
        let jwt_secret = std::env::var("WEBMAIL_ONLYOFFICE_JWT_SECRET").ok()?.trim().to_string();
        if public_url.is_empty() || jwt_secret.is_empty() {
            return None;
        }
        let backend_url = std::env::var("WEBMAIL_BACKEND_URL")
            .ok()
            .map(|v| v.trim().trim_end_matches('/').to_string())
            .filter(|v| !v.is_empty())
            .unwrap_or_else(|| default_backend_url.trim_end_matches('/').to_string());
        Some(Self { public_url, backend_url, jwt_secret })
    }

    fn encoding_key(&self) -> EncodingKey {
        EncodingKey::from_secret(self.jwt_secret.as_bytes())
    }

    fn decoding_key(&self) -> DecodingKey {
        DecodingKey::from_secret(self.jwt_secret.as_bytes())
    }

    fn now_secs() -> i64 {
        SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
    }

    pub fn sign_ref(
        &self,
        typ: &str,
        email_id: &str,
        attachment_id: &str,
        ttl_secs: i64,
        doc_key: Option<&str>,
    ) -> Result<String, OfficeError> {
        let claims = RefClaims {
            typ: typ.to_string(),
            email_id: email_id.to_string(),
            attachment_id: attachment_id.to_string(),
            exp: Self::now_secs() + ttl_secs,
            doc_key: doc_key.map(|k| k.to_string()),
        };
        encode(&Header::new(Algorithm::HS256), &claims, &self.encoding_key()).map_err(|e| OfficeError::Signing(e.to_string()))
    }

    pub fn verify_ref(&self, token: &str, expected_typ: &str) -> Result<RefClaims, OfficeError> {
        let mut validation = Validation::new(Algorithm::HS256);
        validation.leeway = 30;
        let data = decode::<RefClaims>(token, &self.decoding_key(), &validation).map_err(|_| OfficeError::InvalidToken)?;
        if data.claims.typ != expected_typ {
            return Err(OfficeError::InvalidToken);
        }
        Ok(data.claims)
    }

    /// Sign the full editor config (Document Server expects the token to be the config claims).
    pub fn sign_config(&self, config: &Value) -> Result<String, OfficeError> {
        encode(&Header::new(Algorithm::HS256), config, &self.encoding_key()).map_err(|e| OfficeError::Signing(e.to_string()))
    }

    /// Verify a callback token issued by Document Server and return its payload claims.
    pub fn verify_callback_token(&self, token: &str) -> Result<Value, OfficeError> {
        let mut validation = Validation::new(Algorithm::HS256);
        validation.required_spec_claims.clear();
        validation.validate_exp = false;
        validation.validate_aud = false;
        let data = decode::<Value>(token, &self.decoding_key(), &validation).map_err(|_| OfficeError::InvalidToken)?;
        let mut claims = data.claims;
        // Some Document Server versions wrap the callback body inside a `payload` claim.
        if let Some(inner) = claims.get("payload").cloned() {
            if inner.is_object() && claims.get("status").is_none() {
                claims = inner;
            }
        }
        Ok(claims)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RefClaims {
    pub typ: String,
    #[serde(rename = "emailId")]
    pub email_id: String,
    #[serde(rename = "attachmentId")]
    pub attachment_id: String,
    pub exp: i64,
    /// Document key of the editor session this reference was issued
    /// for (callback references only). A callback whose signed payload
    /// key differs is a late/duplicate from an older session and must
    /// not overwrite newer edits. `None` on references issued before
    /// this field existed (accepted for in-flight sessions only).
    #[serde(default, skip_serializing_if = "Option::is_none", rename = "docKey")]
    pub doc_key: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EditorSession {
    pub config: Value,
    /// Document key embedded in the config; also bound into the
    /// callback reference so stale callbacks can be recognised.
    pub doc_key: String,
    pub can_edit: bool,
    pub file_type: String,
    pub doc_type: String,
    pub filename: String,
    pub public_url: String,
}

pub fn file_extension(filename: &str) -> String {
    // RFC 2047 / Windows filenames arrive with trailing spaces or
    // dots ("報告.xlsx "); the extension must still be recognised
    // or a perfectly good attachment reports Unsupported.
    let name = filename.trim().trim_end_matches([' ', '.']);
    name.rsplit_once('.')
        .map(|(_, e)| e.trim().to_ascii_lowercase())
        .filter(|e| !e.is_empty() && e.chars().all(|c| c.is_ascii_alphanumeric()))
        .unwrap_or_default()
}

/// Extension implied by a known office MIME type, for attachments
/// whose filename carries no (or a generic) extension.
pub fn extension_for_mime(mime: &str) -> Option<&'static str> {
    Some(match mime.split(';').next().unwrap_or("").trim().to_ascii_lowercase().as_str() {
        "application/vnd.openxmlformats-officedocument.wordprocessingml.document" => "docx",
        "application/vnd.ms-word.document.macroenabled.12" => "docm",
        "application/msword" => "doc",
        "application/vnd.oasis.opendocument.text" => "odt",
        "application/rtf" | "text/rtf" => "rtf",
        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet" => "xlsx",
        "application/vnd.ms-excel.sheet.macroenabled.12" => "xlsm",
        "application/vnd.ms-excel" => "xls",
        "application/vnd.oasis.opendocument.spreadsheet" => "ods",
        "text/csv" => "csv",
        "application/vnd.openxmlformats-officedocument.presentationml.presentation" => "pptx",
        "application/vnd.ms-powerpoint.presentation.macroenabled.12" => "pptm",
        "application/vnd.ms-powerpoint" => "ppt",
        "application/vnd.oasis.opendocument.presentation" => "odp",
        _ => return None,
    })
}

pub fn doc_type_for(ext: &str) -> Option<&'static str> {
    match ext {
        // Macro/template formats open view-only (see editable()):
        // editing would silently strip macros on save.
        "docx" | "docm" | "dotx" | "dotm" | "doc" | "odt" | "rtf" | "txt" => Some("word"),
        "xlsx" | "xlsm" | "xlsb" | "xltx" | "xltm" | "xls" | "ods" | "csv" => Some("cell"),
        "pptx" | "pptm" | "potx" | "potm" | "ppsx" | "ppsm" | "ppt" | "odp" => Some("slide"),
        _ => None,
    }
}

fn editable(ext: &str) -> bool {
    matches!(ext, "docx" | "xlsx" | "pptx" | "odt" | "ods" | "odp" | "rtf" | "csv")
}

/// Build the signed OnlyOffice editor configuration for an attachment.
///
/// `version_stamp` must change whenever the file content changes (we use size + mtime) so
/// Document Server does not serve a stale cached document key.
#[allow(clippy::too_many_arguments)]
pub fn build_editor_session(
    cfg: &OnlyOfficeConfig,
    email_id: &str,
    attachment: &Attachment,
    version_stamp: &str,
    requested_mode: Option<&str>,
    user_name: &str,
    user_email: &str,
) -> Result<EditorSession, OfficeError> {
    let mut ext = file_extension(&attachment.name);
    if doc_type_for(&ext).is_none() {
        if let Some(from_mime) = extension_for_mime(&attachment.mime) {
            ext = from_mime.to_string();
        }
    }
    let doc_type = doc_type_for(&ext).ok_or(OfficeError::Unsupported)?;
    let display_name = attachment.name.trim().trim_end_matches([' ', '.']).to_string();
    let can_edit = editable(&ext) && requested_mode != Some("view");
    let mode = if can_edit { "edit" } else { "view" };
    // Edit sessions keep a deterministic key: two tabs editing the
    // same attachment must land in the same Document Server session
    // (co-editing), and the callback reference is bound to that key.
    // View sessions are read-only and never save, so give each one a
    // fresh key instead. Reusing the deterministic key for viewing
    // meant reopening an attachment could rejoin a Document Server
    // session that was still closing / stuck opening (the editor
    // then sits on grey placeholders forever, with no error) — most
    // visible on large presentations (ppt/pptx), whose conversion
    // takes longest. A fresh view key always starts a clean session.
    static VIEW_SESSION_SEQ: AtomicU64 = AtomicU64::new(0);
    let session_nonce = if can_edit {
        String::new()
    } else {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        format!("|view-{nanos}-{}", VIEW_SESSION_SEQ.fetch_add(1, Ordering::Relaxed))
    };
    let mut hasher = Sha256::new();
    hasher.update(
        format!(
            "{}|{}|{}|{}|{}{}",
            email_id, attachment.id, attachment.size, version_stamp, mode, session_nonce
        )
        .as_bytes(),
    );
    let key = hex::encode(&hasher.finalize()[..16]);

    let dl_token = cfg.sign_ref("download", email_id, &attachment.id, DOWNLOAD_TTL_SECS, None)?;
    let cb_token = cfg.sign_ref("callback", email_id, &attachment.id, CALLBACK_TTL_SECS, Some(&key))?;

    let mut config = json!({
        "documentType": doc_type,
        "type": "desktop",
        "width": "100%",
        "height": "100%",
        "document": {
            "fileType": ext,
            "key": key,
            "title": display_name,
            "url": format!("{}/api/office/download?token={}", cfg.backend_url, dl_token),
            "permissions": {
                "edit": can_edit,
                "download": true,
                "print": true,
                "review": false,
                "comment": can_edit,
            }
        },
        "editorConfig": {
            "mode": mode,
            "lang": "zh-TW",
            "callbackUrl": format!("{}/api/office/callback?token={}", cfg.backend_url, cb_token),
            "user": {
                "id": user_email,
                "name": user_name,
            },
            "customization": {
                "autosave": can_edit,
                "forcesave": can_edit,
                "uiTheme": "theme-light",
                "help": false,
                "hideRightMenu": true,
                "compactHeader": false,
            }
        }
    });
    let token = cfg.sign_config(&config)?;
    if let Some(obj) = config.as_object_mut() {
        obj.insert("token".to_string(), Value::String(token));
    }

    Ok(EditorSession {
        config,
        doc_key: key,
        can_edit,
        file_type: ext,
        doc_type: doc_type.to_string(),
        filename: display_name,
        public_url: cfg.public_url.clone(),
    })
}

pub fn default_user() -> (&'static str, &'static str) {
    (ACCOUNT_NAME, ACCOUNT_EMAIL)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg() -> OnlyOfficeConfig {
        OnlyOfficeConfig {
            public_url: "http://localhost:8082".into(),
            backend_url: "http://webmail:8080".into(),
            jwt_secret: "test-secret-please-change".into(),
        }
    }

    fn attachment(name: &str) -> Attachment {
        Attachment {
            id: "att-1".into(),
            name: name.into(),
            mime: "application/octet-stream".into(),
            size: 1234,
            kind: "sheet".into(),
            office: true,
            content_id: None,
        }
    }

    #[test]
    fn builds_signed_editor_config() {
        let session = build_editor_session(&cfg(), "m-1", &attachment("Q4_預算.xlsx"), "v1", None, "Alex Lin", ACCOUNT_EMAIL).unwrap();
        assert!(session.can_edit);
        assert_eq!(session.doc_type, "cell");
        assert_eq!(session.file_type, "xlsx");
        let config = &session.config;
        assert_eq!(config["editorConfig"]["mode"], "edit");
        let token = config["token"].as_str().unwrap();
        // The embedded config token must be verifiable and contain the same document key.
        let mut validation = Validation::new(Algorithm::HS256);
        validation.required_spec_claims.clear();
        validation.validate_exp = false;
        let decoded = jsonwebtoken::decode::<Value>(
            token,
            &DecodingKey::from_secret(cfg().jwt_secret.as_bytes()),
            &validation,
        )
        .unwrap();
        assert_eq!(decoded.claims["document"]["key"], config["document"]["key"]);
        assert!(config["document"]["url"].as_str().unwrap().starts_with("http://webmail:8080/api/office/download?token="));
        assert!(config["editorConfig"]["callbackUrl"].as_str().unwrap().starts_with("http://webmail:8080/api/office/callback?token="));
    }

    #[test]
    fn view_mode_and_legacy_formats_are_read_only() {
        let s = build_editor_session(&cfg(), "m-1", &attachment("deck.pptx"), "v1", Some("view"), "Alex", "a@b.c").unwrap();
        assert!(!s.can_edit);
        assert_eq!(s.config["editorConfig"]["mode"], "view");
        let s = build_editor_session(&cfg(), "m-1", &attachment("old.doc"), "v1", None, "Alex", "a@b.c").unwrap();
        assert!(!s.can_edit);
    }

    #[test]
    fn presentation_sessions_use_slide_type_and_fresh_view_keys() {
        // pptx in view mode (the attachment-chip / OnlyOffice-button
        // path) and legacy ppt (always view-only) must both map to
        // the presentation editor, and each view open must get a
        // fresh document key so it cannot rejoin a stuck/closing
        // Document Server session for the same attachment.
        for (name, ext) in [("deck.pptx", "pptx"), ("deck.ppt", "ppt")] {
            let a = build_editor_session(&cfg(), "m-1", &attachment(name), "v1", Some("view"), "Alex", "a@b.c").unwrap();
            let b = build_editor_session(&cfg(), "m-1", &attachment(name), "v1", Some("view"), "Alex", "a@b.c").unwrap();
            assert_eq!(a.doc_type, "slide", "{name}");
            assert_eq!(a.file_type, ext, "{name}");
            assert_eq!(a.config["documentType"], "slide", "{name}");
            assert_eq!(a.config["document"]["fileType"], ext, "{name}");
            assert!(!a.can_edit, "{name}");
            assert_ne!(a.doc_key, b.doc_key, "{name} view sessions must not reuse a document key");
        }
        // Edit sessions stay deterministic so two editing tabs share
        // one Document Server session (co-editing / callback binding).
        let a = build_editor_session(&cfg(), "m-1", &attachment("deck.pptx"), "v1", Some("edit"), "Alex", "a@b.c").unwrap();
        let b = build_editor_session(&cfg(), "m-1", &attachment("deck.pptx"), "v1", Some("edit"), "Alex", "a@b.c").unwrap();
        assert!(a.can_edit);
        assert_eq!(a.doc_key, b.doc_key);
    }

    #[test]
    fn ref_tokens_roundtrip_and_reject_wrong_type() {
        let c = cfg();
        let dl = c.sign_ref("download", "m-1", "att-1", 60, None).unwrap();
        let claims = c.verify_ref(&dl, "download").unwrap();
        assert_eq!(claims.email_id, "m-1");
        assert!(c.verify_ref(&dl, "callback").is_err());

        let cb = c.sign_ref("callback", "m-1", "att-1", 60, Some("doc-key-1")).unwrap();
        let claims = c.verify_ref(&cb, "callback").unwrap();
        assert_eq!(claims.attachment_id, "att-1");
        assert_eq!(claims.doc_key.as_deref(), Some("doc-key-1"));
    }

    #[test]
    fn callback_token_verification_reads_claims() {
        let c = cfg();
        let payload = json!({"key": "abc", "status": 2, "url": "http://onlyoffice/cache/file.docx"});
        let token = encode(&Header::new(Algorithm::HS256), &payload, &c.encoding_key()).unwrap();
        let claims = c.verify_callback_token(&token).unwrap();
        assert_eq!(claims["status"], 2);
        assert_eq!(claims["url"], "http://onlyoffice/cache/file.docx");
        assert!(c.verify_callback_token("not-a-token").is_err());
    }
    #[test]
    fn probe_slice_c_filename_and_mime() {
        // Trailing space/dot in filename (RFC2047 / Windows) still opens.
        let s = build_editor_session(&cfg(), "m-1", &attachment("報告.xlsx "), "v1", None, "A", "a@b.c").unwrap();
        assert_eq!(s.file_type, "xlsx");
        // No extension but a known office MIME type still opens.
        let mut att = attachment("季度報告");
        att.mime = "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet".into();
        let s = build_editor_session(&cfg(), "m-1", &att, "v1", None, "A", "a@b.c").unwrap();
        assert_eq!(s.file_type, "xlsx");
        assert_eq!(s.doc_type, "cell");
        // Macro formats open view-only (never edit: saving would strip macros).
        let s = build_editor_session(&cfg(), "m-1", &attachment("巨集.xlsm"), "v1", None, "A", "a@b.c").unwrap();
        assert!(!s.can_edit);
        assert_eq!(s.doc_type, "cell");
    }

}
