//! `pan115_catalog.db`: independent 115 cloud directory cache.

use std::path::Path;
use std::sync::{Arc, Mutex};

use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};

use super::StoreError;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CloudEntry {
    pub file_id: String,
    pub parent_id: String,
    pub name: String,
    pub path: String,
    pub is_dir: bool,
    pub size: u64,
    pub sha1: String,
    pub pick_code: String,
    pub updated_at: i64,
}

#[derive(Clone)]
pub struct CatalogDb {
    conn: Arc<Mutex<Connection>>,
}

impl CatalogDb {
    pub fn open(data_dir: &Path) -> Result<Self, StoreError> {
        std::fs::create_dir_all(data_dir)?;
        let path = data_dir.join("pan115_catalog.db");
        let conn = Connection::open(path)?;
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA synchronous = NORMAL;
             CREATE TABLE IF NOT EXISTS cloud_entries (
                 file_id TEXT PRIMARY KEY,
                 parent_id TEXT NOT NULL,
                 name TEXT NOT NULL,
                 path TEXT NOT NULL,
                 is_dir INTEGER NOT NULL,
                 size INTEGER NOT NULL DEFAULT 0,
                 sha1 TEXT NOT NULL DEFAULT '',
                 pick_code TEXT NOT NULL DEFAULT '',
                 updated_at INTEGER NOT NULL
             );
             CREATE INDEX IF NOT EXISTS idx_cloud_entries_parent ON cloud_entries(parent_id);
             CREATE INDEX IF NOT EXISTS idx_cloud_entries_path ON cloud_entries(path);
             CREATE INDEX IF NOT EXISTS idx_cloud_entries_pick ON cloud_entries(pick_code);",
        )?;
        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
        })
    }

    pub fn upsert_batch(&self, entries: &[CloudEntry]) -> Result<(), StoreError> {
        let mut conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let tx = conn.transaction()?;
        {
            let mut stmt = tx.prepare_cached(
                "INSERT INTO cloud_entries (file_id, parent_id, name, path, is_dir, size, sha1, pick_code, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
                 ON CONFLICT(file_id) DO UPDATE SET
                   parent_id = excluded.parent_id,
                   name = excluded.name,
                   path = excluded.path,
                   is_dir = excluded.is_dir,
                   size = excluded.size,
                   sha1 = excluded.sha1,
                   pick_code = excluded.pick_code,
                   updated_at = excluded.updated_at",
            )?;
            for e in entries {
                stmt.execute(params![
                    e.file_id,
                    e.parent_id,
                    e.name,
                    e.path,
                    if e.is_dir { 1i64 } else { 0i64 },
                    i64::try_from(e.size).unwrap_or(i64::MAX),
                    e.sha1,
                    e.pick_code,
                    e.updated_at,
                ])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn delete_by_id(&self, file_id: &str) -> Result<(), StoreError> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        conn.execute(
            "DELETE FROM cloud_entries WHERE file_id = ?1",
            params![file_id],
        )?;
        Ok(())
    }

    pub fn get_by_id(&self, file_id: &str) -> Result<Option<CloudEntry>, StoreError> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let row = conn
            .query_row(
                "SELECT file_id, parent_id, name, path, is_dir, size, sha1, pick_code, updated_at
                 FROM cloud_entries WHERE file_id = ?1",
                params![file_id],
                row_to_entry,
            )
            .optional()?;
        Ok(row)
    }

    pub fn list_children(&self, parent_id: &str) -> Result<Vec<CloudEntry>, StoreError> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let mut stmt = conn.prepare(
            "SELECT file_id, parent_id, name, path, is_dir, size, sha1, pick_code, updated_at
             FROM cloud_entries WHERE parent_id = ?1 ORDER BY is_dir DESC, name ASC",
        )?;
        let rows = stmt
            .query_map(params![parent_id], row_to_entry)?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn list_under_prefix(&self, path_prefix: &str) -> Result<Vec<CloudEntry>, StoreError> {
        let norm = path_prefix.trim_end_matches('/');
        let pattern = if norm.is_empty() {
            "/%".to_string()
        } else {
            format!("{norm}/%")
        };
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let mut stmt = conn.prepare(
            "SELECT file_id, parent_id, name, path, is_dir, size, sha1, pick_code, updated_at
             FROM cloud_entries WHERE path LIKE ?1 ORDER BY path ASC",
        )?;
        let rows = stmt
            .query_map(params![pattern], row_to_entry)?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn count_entries(&self) -> Result<u64, StoreError> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let count: i64 =
            conn.query_row("SELECT COUNT(*) FROM cloud_entries", [], |r| r.get(0))?;
        Ok(count.max(0) as u64)
    }
}

fn row_to_entry(row: &rusqlite::Row<'_>) -> rusqlite::Result<CloudEntry> {
    let is_dir: i64 = row.get(4)?;
    let size: i64 = row.get(5)?;
    Ok(CloudEntry {
        file_id: row.get(0)?,
        parent_id: row.get(1)?,
        name: row.get(2)?,
        path: row.get(3)?,
        is_dir: is_dir != 0,
        size: size.max(0) as u64,
        sha1: row.get(6)?,
        pick_code: row.get(7)?,
        updated_at: row.get(8)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_db_upsert_list_prefix_and_delete() {
        let dir = tempfile::tempdir().unwrap();
        let db = CatalogDb::open(dir.path()).unwrap();
        db.upsert_batch(&[
            CloudEntry {
                file_id: "1".into(),
                parent_id: "0".into(),
                name: "Movies".into(),
                path: "/Movies".into(),
                is_dir: true,
                size: 0,
                sha1: String::new(),
                pick_code: String::new(),
                updated_at: 10,
            },
            CloudEntry {
                file_id: "2".into(),
                parent_id: "1".into(),
                name: "Demo.mkv".into(),
                path: "/Movies/Demo.mkv".into(),
                is_dir: false,
                size: 1234,
                sha1: "AABB".into(),
                pick_code: "pc123".into(),
                updated_at: 20,
            },
        ])
        .unwrap();
        assert_eq!(db.count_entries().unwrap(), 2);
        assert_eq!(db.list_children("1").unwrap().len(), 1);
        assert_eq!(db.list_under_prefix("/Movies").unwrap().len(), 1);
        db.delete_by_id("2").unwrap();
        assert_eq!(db.count_entries().unwrap(), 1);
    }
}
