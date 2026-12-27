//! Independent plugin-owned SQLite databases inside `CM_PLUGIN_DATA_DIR`.

pub mod catalog_db;
mod layout;
pub mod state_db;

pub use catalog_db::{CatalogDb, CloudEntry, DirSyncState};
pub use state_db::{CheckInRecord, LifeEventItem, StateDb, StrmTaskRecord, UploadJobRecord};

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error(
        "incompatible SQLite layout: {0}. Keep the original and its backup, then use a separate empty data directory"
    )]
    Layout(String),
    #[error("invalid state: {0}")]
    Invalid(String),
    #[error("unknown action")]
    UnknownAction,
    #[error("conflicting action receipt")]
    ReceiptConflict,
    #[error("invalid action cursor")]
    InvalidCursor,
    #[error("sqlite error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("json error: {0}")]
    Json(#[from] serde_json::Error),
}

/// Validate both existing files before creating any missing peer or pruning history.
pub(crate) fn preflight(dir: &std::path::Path) -> Result<(), StoreError> {
    catalog_db::LAYOUT.preflight(dir)?;
    state_db::LAYOUT.preflight(dir)
}
