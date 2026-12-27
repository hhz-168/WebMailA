//! WebMailA desktop shell.
//!
//! On startup the Tauri process opens the same Markdown mail vault used by the web build
//! and starts the shared Axum backend in-process on an ephemeral loopback port. The Svelte
//! frontend asks for that port through the `api_base` command and then talks HTTP exactly
//! like the browser build, so there is only one implementation of every feature.

use std::path::PathBuf;
use std::process::Command;
use tauri::{Manager, State};
use webmail_server::EmbeddedServer;

struct BackendState {
    base_url: String,
    data_dir: String,
    _server: EmbeddedServer,
}

/// Base URL of the in-process API server, e.g. `http://127.0.0.1:51342`.
#[tauri::command]
fn api_base(state: State<'_, BackendState>) -> String {
    state.base_url.clone()
}

/// Diagnostics for the about panel.
#[tauri::command]
fn desktop_info(state: State<'_, BackendState>) -> serde_json::Value {
    serde_json::json!({
        "apiBase": state.base_url,
        "version": env!("CARGO_PKG_VERSION"),
        "platform": std::env::consts::OS,
        "arch": std::env::consts::ARCH,
        // The actual directory in use, not a placeholder hint.
        "dataDir": state.data_dir,
    })
}

/// Open an http(s) URL in the user's default browser. Used for OnlyOffice editing tabs and
/// attachment downloads that should be handled natively outside the WebView.
#[tauri::command]
fn open_external(url: String) -> Result<(), String> {
    let trimmed = url.trim();
    let lower = trimmed.to_ascii_lowercase();
    if !(lower.starts_with("http://") || lower.starts_with("https://") || lower.starts_with("mailto:")) {
        return Err("只允許開啟 http、https 或 mailto 連結".to_string());
    }
    if trimmed.chars().any(|c| c.is_control() || c == '"' || c == '\\') {
        return Err("連結包含不允許的字元".to_string());
    }

    // Not `cmd /C start`: cmd re-parses the URL, so `&` in a query
    // string (OnlyOffice links) truncates it and can inject commands.
    // rundll32 receives the URL as one argument.
    #[cfg(target_os = "windows")]
    let result = Command::new("rundll32")
        .args(["url.dll,FileProtocolHandler", trimmed])
        .spawn();
    #[cfg(target_os = "macos")]
    let result = Command::new("open").arg(trimmed).spawn();
    #[cfg(all(unix, not(target_os = "macos")))]
    let result = Command::new("xdg-open").arg(trimmed).spawn();

    result.map(|_| ()).map_err(|e| format!("無法開啟系統瀏覽器：{e}"))
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        // Second launch focuses the existing window instead of opening
        // a second process that dies on the data-directory lock.
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            if let Some(window) = app.get_webview_window("main") {
                let _ = window.unminimize();
                let _ = window.show();
                let _ = window.set_focus();
            }
        }))
        .setup(|app| {
            // Desktop data lives in the OS app-data directory unless explicitly overridden.
            // `WEBMAIL_DATA_DIR` is handy for development and automated tests.
            let data_dir = match std::env::var("WEBMAIL_DATA_DIR") {
                Ok(v) if !v.trim().is_empty() => PathBuf::from(v),
                _ => {
                    let base = app
                        .path()
                        .app_data_dir()
                        .unwrap_or_else(|_| PathBuf::from("webmaila-data"));
                    base.join("WebMailA")
                }
            };
            if let Err(err) = std::fs::create_dir_all(&data_dir) {
                eprintln!("[webmaila] 無法建立資料目錄 {}：{err}", data_dir.display());
            }
            eprintln!("[webmaila] vault data dir: {}", data_dir.display());

            let data_dir_display = data_dir.display().to_string();
            let server = tauri::async_runtime::block_on(async move { webmail_server::start_embedded(data_dir).await })?;
            eprintln!("[webmaila] embedded API: {}", server.base_url);
            app.manage(BackendState {
                base_url: server.base_url.clone(),
                data_dir: data_dir_display,
                _server: server,
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![api_base, desktop_info, open_external])
        .run(tauri::generate_context!())
        .expect("error while running WebMailA");
}
