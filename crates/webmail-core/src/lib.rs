//! WebMailA core: domain model, Markdown mail vault, demo seed, media art and OnlyOffice signing.
//!
//! This crate is shared by the standalone Axum web server (Docker / browser) and the
//! Tauri desktop shell, so both targets behave identically.

pub mod calendar;
pub mod idle;
pub mod keywords;
pub mod mailio;
pub mod markdown;
pub mod media;
pub mod model;
pub mod oauth;
pub mod office;
pub mod seed;
pub mod settings;
pub mod store;

pub use model::{BulkResult, DraftRequest, SendRequest};
pub use settings::{AccountSettings, PublicSettings, SettingsUpdate};
pub use store::{BulkQueryRequest, BulkRequest, Store, StoreError, ThreadQuery};
