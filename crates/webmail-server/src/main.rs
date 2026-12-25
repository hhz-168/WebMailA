use anyhow::Context;
use std::path::PathBuf;
use std::sync::Arc;
use tokio::net::TcpListener;
use webmail_core::office::OnlyOfficeConfig;
use webmail_core::Store;
use webmail_server::{serve, AppState};

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    // Loopback by default: this API has no authentication. Binding a
    // non-loopback address is an explicit opt-in via WEBMAIL_HOST (e.g.
    // 0.0.0.0 inside Docker, where the port mapping decides exposure).
    let host = std::env::var("WEBMAIL_HOST").unwrap_or_else(|_| "127.0.0.1".to_string());
    let is_loopback = matches!(host.as_str(), "127.0.0.1" | "::1" | "localhost")
        || host.parse::<std::net::IpAddr>().map(|ip| ip.is_loopback()).unwrap_or(false);
    if !is_loopback {
        eprintln!(
            "[webmaila] 警告：WEBMAIL_HOST={host} 不是 loopback。此 API 沒有身分驗證，任何能連到此埠的人都能讀寫郵件；請只在有防火牆/反向代理保護時這樣綁定，並視需要設定 WEBMAIL_ALLOWED_HOSTS。"
        );
    }
    let port: u16 = std::env::var("WEBMAIL_PORT")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(8080);
    let data_dir = PathBuf::from(std::env::var("WEBMAIL_DATA_DIR").unwrap_or_else(|_| "./data".to_string()));
    let static_dir = std::env::var("WEBMAIL_STATIC_DIR")
        .ok()
        .filter(|v| !v.trim().is_empty())
        .map(PathBuf::from);
    let public_url = std::env::var("WEBMAIL_PUBLIC_URL").unwrap_or_else(|_| format!("http://localhost:{}", port));
    let onlyoffice = OnlyOfficeConfig::from_env(&public_url);

    let store = Arc::new(Store::open(&data_dir, onlyoffice.clone(), true).context("無法開啟 WebMailA 郵件庫")?);
    println!("WebMailA server {} 資料目錄：{}", env!("CARGO_PKG_VERSION"), store.data_dir().display());
    println!("  Markdown 郵件庫：{}", store.vault_dir().display());
    match &onlyoffice {
        Some(cfg) => println!("  OnlyOffice：已啟用（public={} backend={}）", cfg.public_url, cfg.backend_url),
        None => println!("  OnlyOffice：未設定（設定 WEBMAIL_ONLYOFFICE_PUBLIC_URL 與 WEBMAIL_ONLYOFFICE_JWT_SECRET 後啟用）"),
    }
    if let Some(dir) = &static_dir {
        println!("  前端靜態檔：{}", dir.display());
    }

    let listener = TcpListener::bind((host.as_str(), port))
        .await
        .with_context(|| format!("無法監聽 {}:{}", host, port))?;
    println!("  http://{}:{}", if host == "0.0.0.0" { "localhost" } else { &host }, port);

    serve(listener, AppState::new(store), static_dir).await
}
