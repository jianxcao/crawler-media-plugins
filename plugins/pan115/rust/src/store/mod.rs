//! Independent plugin-owned SQLite databases inside `CM_PLUGIN_DATA_DIR`.

pub mod catalog_db;
pub mod state_db;

pub use catalog_db::{CatalogDb, CloudEntry, DirSyncState};
pub use state_db::{
    CheckInRecord, LifeEventItem, PendingActionRecord, StateDb, StrmTaskRecord, UploadJobRecord,
};

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("sqlite error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("json error: {0}")]
    Json(#[from] serde_json::Error),
}
