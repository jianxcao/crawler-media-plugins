//! `pan115_catalog.db`: independent 115 cloud directory cache with per-dir sync metadata.

mod listings;
mod subtree;

use listings::{Listing, Listings};

pub(crate) use subtree::{EntryChange, valid_segment};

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

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DirSyncState {
    pub parent_id: String,
    pub dir_path: String,
    pub synced_at: i64,
    pub item_count: u64,
}

#[derive(Clone)]
pub struct CatalogDb {
    conn: Arc<Mutex<Connection>>,
    listings: Arc<Listings>,
}

pub(super) const LAYOUT: super::layout::Layout = super::layout::Layout {
    file: "pan115_catalog.db",
    application_id: 0x50314341,
    version: 1,
    synchronous: "NORMAL",
    ddl: &[include_str!("catalog.sql")],
};

impl CatalogDb {
    pub fn open(data_dir: &Path) -> Result<Self, StoreError> {
        let conn = LAYOUT.open(data_dir)?;
        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
            listings: Default::default(),
        })
    }

    pub fn upsert_batch(&self, entries: &[CloudEntry]) -> Result<(), StoreError> {
        let mut conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let tx = conn.transaction()?;
        upsert_entries_in_tx(&tx, entries)?;
        tx.commit()?;
        Ok(())
    }

    /// Atomically replace all cached children of `parent_id` and record sync metadata.
    /// Distinguishes an empty synced directory (`item_count = 0`) from an unsynced directory.
    pub fn replace_children(
        &self,
        parent_id: &str,
        dir_path: &str,
        entries: &[CloudEntry],
        synced_at_ms: i64,
    ) -> Result<(), StoreError> {
        let listing = self.start_listing(parent_id);
        self.replace_listing(listing, dir_path, entries, synced_at_ms)
    }

    pub(crate) fn start_listing(&self, parent_id: &str) -> Listing {
        self.listings.start(normalize_cid(parent_id))
    }

    pub(crate) fn replace_listing(
        &self,
        listing: Listing,
        dir_path: &str,
        entries: &[CloudEntry],
        synced_at_ms: i64,
    ) -> Result<(), StoreError> {
        let pid = &listing.parent_id;
        let norm_path = if dir_path.trim().is_empty() {
            "/"
        } else {
            dir_path.trim()
        };
        let mut conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        if !self.listings.take_current(&listing) {
            return Err(StoreError::Invalid("目录在读取期间已变化，请刷新".into()));
        }
        let tx = conn.transaction()?;
        tx.execute(
            "DELETE FROM cloud_entries WHERE parent_id = ?1",
            params![pid],
        )?;
        upsert_entries_in_tx(&tx, entries)?;
        tx.execute(
            "INSERT INTO dir_sync_state (parent_id, dir_path, synced_at, item_count)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(parent_id) DO UPDATE SET
               dir_path = excluded.dir_path,
               synced_at = excluded.synced_at,
               item_count = excluded.item_count",
            params![
                pid,
                norm_path,
                synced_at_ms,
                i64::try_from(entries.len()).unwrap_or(i64::MAX),
            ],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn get_dir_sync_state(&self, parent_id: &str) -> Result<Option<DirSyncState>, StoreError> {
        let pid = normalize_cid(parent_id);
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let row = conn
            .query_row(
                "SELECT parent_id, dir_path, synced_at, item_count
                 FROM dir_sync_state WHERE parent_id = ?1",
                params![pid],
                |r| {
                    let count: i64 = r.get(3)?;
                    Ok(DirSyncState {
                        parent_id: r.get(0)?,
                        dir_path: r.get(1)?,
                        synced_at: r.get(2)?,
                        item_count: count.max(0) as u64,
                    })
                },
            )
            .optional()?;
        Ok(row)
    }

    /// Mark a directory stale so the next DB-first listing refreshes from 115.
    /// Existing `cloud_entries` rows remain intact for offline/prefix fallback until re-synced.
    pub fn invalidate_dir(&self, parent_id: &str) -> Result<(), StoreError> {
        let pid = normalize_cid(parent_id);
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        self.listings.cancel(pid);
        conn.execute(
            "DELETE FROM dir_sync_state WHERE parent_id = ?1",
            params![pid],
        )?;
        Ok(())
    }

    pub fn invalidate_all_dirs(&self) -> Result<(), StoreError> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        self.listings.cancel_all();
        conn.execute("DELETE FROM dir_sync_state", [])?;
        Ok(())
    }

    pub fn clear_all(&self) -> Result<(), StoreError> {
        let mut conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let tx = conn.transaction()?;
        self.listings.cancel_all();
        tx.execute("DELETE FROM cloud_entries", [])?;
        tx.execute("DELETE FROM dir_sync_state", [])?;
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

    /// Update an entry's name and recompute its full path (replacing the last segment).
    /// Returns the entry's `parent_id` if found so callers can invalidate that directory.
    pub fn update_entry_name(
        &self,
        file_id: &str,
        new_name: &str,
        updated_at: i64,
    ) -> Result<Option<String>, StoreError> {
        let tree = self.snapshot_subtree(file_id)?;
        let Some(mut root) = tree.first().cloned() else {
            return Ok(None);
        };
        let parent_id = root.parent_id.clone();
        root.path = replace_last_segment(&root.path, new_name);
        root.name = new_name.to_string();
        root.updated_at = updated_at;
        let confirmed = self.commit_changes(&EntryChange::relocate(tree, root), false)?;
        Ok(confirmed.contains(file_id).then_some(parent_id))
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

    pub fn get_by_path(&self, path: &str) -> Result<Option<CloudEntry>, StoreError> {
        let trimmed = path.trim().trim_matches('/');
        let norm = if trimmed.is_empty() {
            "/".to_string()
        } else {
            format!("/{trimmed}")
        };
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let row = conn
            .query_row(
                "SELECT file_id, parent_id, name, path, is_dir, size, sha1, pick_code, updated_at
                 FROM cloud_entries WHERE path = ?1 LIMIT 1",
                params![norm],
                row_to_entry,
            )
            .optional()?;
        Ok(row)
    }

    pub fn list_children(&self, parent_id: &str) -> Result<Vec<CloudEntry>, StoreError> {
        let pid = normalize_cid(parent_id);
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let mut stmt = conn.prepare(
            "SELECT file_id, parent_id, name, path, is_dir, size, sha1, pick_code, updated_at
             FROM cloud_entries WHERE parent_id = ?1 ORDER BY is_dir DESC, name ASC",
        )?;
        let rows = stmt
            .query_map(params![pid], row_to_entry)?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn search_entries(
        &self,
        keyword: &str,
        limit: usize,
    ) -> Result<Vec<CloudEntry>, StoreError> {
        let trimmed = keyword.trim();
        if trimmed.is_empty() {
            return Ok(Vec::new());
        }
        let pattern = format!("%{}%", escape_like(trimmed));
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let mut stmt = conn.prepare(
            "SELECT file_id, parent_id, name, path, is_dir, size, sha1, pick_code, updated_at
             FROM cloud_entries
             WHERE LOWER(name) LIKE LOWER(?1) ESCAPE '\\' OR LOWER(path) LIKE LOWER(?1) ESCAPE '\\'
             ORDER BY is_dir DESC, path ASC
             LIMIT ?2",
        )?;
        let rows = stmt
            .query_map(params![pattern, limit.clamp(1, 500) as i64], row_to_entry)?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn list_under_prefix(&self, path_prefix: &str) -> Result<Vec<CloudEntry>, StoreError> {
        let norm = path_prefix.trim_matches('/');
        // '/' and '0' are adjacent bytes in the BINARY collation. Exclude the directory
        // itself (including a synthetic root) and retain the index range for descendants.
        let (lower, upper) = if norm.is_empty() {
            ("/".to_string(), "0".to_string())
        } else {
            (format!("/{norm}/"), format!("/{norm}0"))
        };
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let mut stmt = conn.prepare(
            "SELECT file_id, parent_id, name, path, is_dir, size, sha1, pick_code, updated_at
             FROM cloud_entries WHERE path > ?1 COLLATE BINARY AND path < ?2 COLLATE BINARY
             ORDER BY path ASC",
        )?;
        let rows = stmt
            .query_map(params![lower, upper], row_to_entry)?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// Return non-directory files under `path_prefix` whose extension matches `exts`.
    pub fn list_matching_exts_under_prefix(
        &self,
        path_prefix: &str,
        exts: &[String],
    ) -> Result<Vec<CloudEntry>, StoreError> {
        if exts.is_empty() {
            return Ok(Vec::new());
        }
        let allowed: std::collections::HashSet<String> = exts
            .iter()
            .map(|s| s.trim_start_matches('.').to_ascii_lowercase())
            .filter(|s| !s.is_empty())
            .collect();
        let all = self.list_under_prefix(path_prefix)?;
        Ok(all
            .into_iter()
            .filter(|e| {
                !e.is_dir
                    && Path::new(&e.name)
                        .extension()
                        .and_then(|ext| ext.to_str())
                        .is_some_and(|ext| allowed.contains(&ext.to_ascii_lowercase()))
            })
            .collect())
    }

    pub fn count_entries(&self) -> Result<u64, StoreError> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let count: i64 = conn.query_row("SELECT COUNT(*) FROM cloud_entries", [], |r| r.get(0))?;
        Ok(count.max(0) as u64)
    }
}

fn upsert_entries_in_tx(
    tx: &rusqlite::Transaction<'_>,
    entries: &[CloudEntry],
) -> Result<(), StoreError> {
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
            normalize_cid(&e.parent_id),
            e.name,
            e.path,
            if e.is_dir { 1i64 } else { 0i64 },
            i64::try_from(e.size).unwrap_or(i64::MAX),
            e.sha1,
            e.pick_code,
            e.updated_at,
        ])?;
    }
    Ok(())
}

fn normalize_cid(cid: &str) -> &str {
    let trimmed = cid.trim();
    if trimmed.is_empty() { "0" } else { trimmed }
}

fn replace_last_segment(old_path: &str, new_name: &str) -> String {
    let trimmed = old_path.trim_end_matches('/');
    match trimmed.rsplit_once('/') {
        Some(("", _)) => format!("/{new_name}"),
        Some((parent, _)) => format!("{parent}/{new_name}"),
        None => format!("/{new_name}"),
    }
}

fn escape_like(input: &str) -> String {
    input
        .replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_")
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

    fn mk_entry(id: &str, parent: &str, name: &str, path: &str, is_dir: bool) -> CloudEntry {
        CloudEntry {
            file_id: id.into(),
            parent_id: parent.into(),
            name: name.into(),
            path: path.into(),
            is_dir,
            size: if is_dir { 0 } else { 1024 },
            sha1: String::new(),
            pick_code: if is_dir {
                String::new()
            } else {
                format!("pc_{id}")
            },
            updated_at: 10,
        }
    }

    #[test]
    fn catalog_prefix_is_literal_case_sensitive_and_directory_bounded() {
        let dir = tempfile::tempdir().unwrap();
        let db = CatalogDb::open(dir.path()).unwrap();
        let folders = ["Show_1", "Show11", "ShowA1", "Show%1", "show_1", "Show_12"];
        for folder in folders {
            let path = format!("/Media/{folder}/movie.srt");
            db.upsert_batch(&[mk_entry(folder, "1", "movie.srt", &path, false)])
                .unwrap();
        }
        assert_eq!(db.list_under_prefix("/").unwrap().len(), 6);
        for folder in folders {
            let found = db
                .list_matching_exts_under_prefix(&format!("/Media/{folder}/"), &["srt".into()])
                .unwrap();
            let ids: Vec<_> = found.iter().map(|e| e.file_id.as_str()).collect();
            assert_eq!(ids, [folder]);
        }
    }

    #[test]
    fn catalog_prefix_is_literal_after_reopen_and_incompatible_files_are_rejected_intact() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("pan115_catalog.db");
        let item = mk_entry("1", "0", "Film.mkv", "/Film.mkv", false);
        let db = CatalogDb::open(dir.path()).unwrap();
        db.upsert_batch(std::slice::from_ref(&item)).unwrap();
        drop(db);
        let db = CatalogDb::open(dir.path()).unwrap();
        assert_eq!(db.list_under_prefix("/").unwrap(), [item]);
        drop(db);
        let raw = Connection::open(&path).unwrap();
        raw.execute_batch("PRAGMA user_version=999").unwrap();
        assert!(CatalogDb::open(dir.path()).is_err());
        assert_eq!(
            raw.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            999
        );
        assert_eq!(
            raw.query_row("SELECT name FROM cloud_entries", [], |r| r
                .get::<_, String>(0))
                .unwrap(),
            "Film.mkv"
        );
    }

    #[test]
    fn catalog_prefix_is_literal_only_on_verified_layout_and_never_repairs_damaged_indexes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("pan115_catalog.db");
        drop(CatalogDb::open(dir.path()).unwrap());
        let raw = Connection::open(path).unwrap();
        raw.execute_batch("DROP INDEX idx_cloud_entries_path")
            .unwrap();
        assert!(CatalogDb::open(dir.path()).is_err());
        assert!(
            raw.prepare("SELECT path FROM cloud_entries INDEXED BY idx_cloud_entries_path")
                .is_err()
        );
    }

    #[test]
    fn catalog_db_upsert_list_prefix_and_delete() {
        let dir = tempfile::tempdir().unwrap();
        let db = CatalogDb::open(dir.path()).unwrap();
        db.upsert_batch(&[
            mk_entry("1", "0", "Movies", "/Movies", true),
            mk_entry("2", "1", "Demo.mkv", "/Movies/Demo.mkv", false),
            mk_entry("3", "1", "Demo.srt", "/Movies/Demo.srt", false),
        ])
        .unwrap();
        assert_eq!(db.count_entries().unwrap(), 3);
        assert_eq!(
            db.get_by_path("/Movies/Demo.mkv").unwrap().unwrap().file_id,
            "2"
        );
        assert_eq!(
            db.get_by_path("Movies/Demo.mkv").unwrap().unwrap().file_id,
            "2"
        );
        assert!(db.get_by_path("/Movies/Missing.mkv").unwrap().is_none());
        assert_eq!(db.list_children("1").unwrap().len(), 2);
        assert_eq!(db.list_under_prefix("/Movies").unwrap().len(), 2);
        let subs = db
            .list_matching_exts_under_prefix("/Movies", &["srt".into()])
            .unwrap();
        assert_eq!(subs.len(), 1);
        assert_eq!(subs[0].name, "Demo.srt");
        db.delete_by_id("2").unwrap();
        assert_eq!(db.count_entries().unwrap(), 2);
    }

    #[test]
    fn replace_children_removes_deleted_items_and_tracks_empty_dirs() {
        let dir = tempfile::tempdir().unwrap();
        let db = CatalogDb::open(dir.path()).unwrap();

        assert!(db.get_dir_sync_state("1").unwrap().is_none());

        db.replace_children(
            "1",
            "/Movies",
            &[
                mk_entry("10", "1", "A.mkv", "/Movies/A.mkv", false),
                mk_entry("11", "1", "B.mkv", "/Movies/B.mkv", false),
            ],
            1000,
        )
        .unwrap();
        assert_eq!(db.list_children("1").unwrap().len(), 2);
        let st = db.get_dir_sync_state("1").unwrap().unwrap();
        assert_eq!(st.synced_at, 1000);
        assert_eq!(st.item_count, 2);

        // Force refresh sees B removed.
        db.replace_children(
            "1",
            "/Movies",
            &[mk_entry("10", "1", "A.mkv", "/Movies/A.mkv", false)],
            2000,
        )
        .unwrap();
        let children = db.list_children("1").unwrap();
        assert_eq!(children.len(), 1);
        assert_eq!(children[0].file_id, "10");

        // Empty directory is recorded as synced with item_count = 0.
        db.replace_children("9", "/Empty", &[], 3000).unwrap();
        let empty_st = db.get_dir_sync_state("9").unwrap().unwrap();
        assert_eq!(empty_st.item_count, 0);

        // Invalidate drops sync state while preserving rows.
        db.invalidate_dir("1").unwrap();
        assert!(db.get_dir_sync_state("1").unwrap().is_none());
        assert_eq!(db.list_children("1").unwrap().len(), 1);
    }

    #[test]
    fn search_and_update_entry_name_work() {
        let dir = tempfile::tempdir().unwrap();
        let db = CatalogDb::open(dir.path()).unwrap();
        db.upsert_batch(&[
            mk_entry(
                "20",
                "1",
                "Interstellar.mkv",
                "/Movies/Interstellar.mkv",
                false,
            ),
            mk_entry("21", "1", "Dune_2021.mkv", "/Movies/Dune_2021.mkv", false),
        ])
        .unwrap();

        let hits = db.search_entries("inter", 10).unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].file_id, "20");

        // Underscore must be escaped properly in LIKE.
        assert_eq!(db.search_entries("Dune_2", 10).unwrap().len(), 1);

        let pid = db
            .update_entry_name("20", "Interstellar.4K.mkv", 99)
            .unwrap();
        assert_eq!(pid.as_deref(), Some("1"));
        let renamed = db.get_by_id("20").unwrap().unwrap();
        assert_eq!(renamed.name, "Interstellar.4K.mkv");
        assert_eq!(renamed.path, "/Movies/Interstellar.4K.mkv");
    }
}
