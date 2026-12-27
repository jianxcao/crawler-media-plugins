//! Directory mutations use immutable, parent-first snapshots. A remote request may take
//! long enough for a different listing or event to move any part of that tree.

use std::collections::{HashMap, HashSet};

use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};

use super::{CatalogDb, CloudEntry, StoreError, row_to_entry, upsert_entries_in_tx};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) enum EntryChange {
    Add(CloudEntry),
    Delete(CloudEntry),
    Update {
        before: CloudEntry,
        after: CloudEntry,
    },
}

impl EntryChange {
    pub(crate) fn before(&self) -> Option<&CloudEntry> {
        match self {
            Self::Add(_) => None,
            Self::Delete(entry) | Self::Update { before: entry, .. } => Some(entry),
        }
    }

    pub(crate) fn after(&self) -> Option<&CloudEntry> {
        match self {
            Self::Delete(_) => None,
            Self::Add(entry) | Self::Update { after: entry, .. } => Some(entry),
        }
    }

    pub(crate) fn id(&self) -> &str {
        match self {
            Self::Add(entry) | Self::Delete(entry) | Self::Update { before: entry, .. } => {
                &entry.file_id
            }
        }
    }

    /// Rebase only descendants whose full parent chain was proved by `snapshot_subtree`.
    pub(crate) fn relocate(entries: Vec<CloudEntry>, new_root: CloudEntry) -> Vec<Self> {
        let mut entries = entries.into_iter();
        let Some(root) = entries.next() else {
            return vec![Self::Add(new_root)];
        };
        let old_path = root.path.clone();
        let new_path = new_root.path.clone();
        let mut changes = vec![Self::Update {
            before: root,
            after: new_root,
        }];
        for before in entries {
            if let Some(suffix) = before.path.strip_prefix(&old_path) {
                let mut after = before.clone();
                after.path = format!("{new_path}{suffix}");
                changes.push(Self::Update { before, after });
            }
        }
        changes
    }
}

pub(crate) fn valid_segment(name: &str) -> bool {
    !matches!(name, "" | "." | "..")
        && !name.contains(['/', '\\'])
        && !name.chars().any(char::is_control)
}

fn valid_entry(entry: &CloudEntry) -> bool {
    !matches!(entry.file_id.trim(), "" | "0")
        && entry.file_id != entry.parent_id
        && !entry.parent_id.trim().is_empty()
        && entry
            .path
            .strip_prefix('/')
            .is_some_and(|path| path.split('/').all(valid_segment))
        && entry.path.rsplit('/').next() == Some(&entry.name)
}

fn entry_by_id(conn: &Connection, id: &str) -> rusqlite::Result<Option<CloudEntry>> {
    conn.prepare_cached(
        "SELECT file_id, parent_id, name, path, is_dir, size, sha1, pick_code, updated_at
         FROM cloud_entries WHERE file_id = ?1",
    )?
    .query_row([id], row_to_entry)
    .optional()
}

fn path_reused(conn: &Connection, entry: &CloudEntry) -> rusqlite::Result<bool> {
    conn.prepare_cached(
        "SELECT EXISTS(SELECT 1 FROM cloud_entries WHERE path = ?1 AND file_id <> ?2)",
    )?
    .query_row(params![entry.path, entry.file_id], |r| r.get(0))
}

fn child_of(entry: &CloudEntry, parent: &CloudEntry) -> bool {
    parent.is_dir && entry.path == format!("{}/{}", parent.path, entry.name)
}

fn parent_matches(
    conn: &Connection,
    entry: &CloudEntry,
    planned: &HashMap<&str, &EntryChange>,
    confirmed: &HashSet<String>,
    before: bool,
) -> rusqlite::Result<bool> {
    if entry.parent_id == "0" {
        return Ok(entry.path == format!("/{}", entry.name));
    }
    if let Some(parent) = planned.get(entry.parent_id.as_str()) {
        let expected = if before {
            parent.before()
        } else {
            parent.after()
        };
        return Ok(
            confirmed.contains(&entry.parent_id) && expected.is_some_and(|p| child_of(entry, p))
        );
    }
    // An explicit ID can be listed without caching its parent. If present, the parent's
    // path must agree. Descendants always take the verified branch above.
    let Some(parent) = entry_by_id(conn, &entry.parent_id)? else {
        // An existing entry can be renamed in a partially cached parent. A move or
        // creation requires a verified destination even if it existed at planning time.
        return Ok(before
            || planned
                .get(entry.file_id.as_str())
                .and_then(|c| c.before())
                .is_some_and(|old| old.parent_id == entry.parent_id));
    };
    Ok(child_of(entry, &parent) && !path_reused(conn, &parent)?)
}

impl CatalogDb {
    pub(crate) fn snapshot_subtree(&self, id: &str) -> Result<Vec<CloudEntry>, StoreError> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        // Each edge must extend the literal path by precisely the child name. This also
        // makes cycles impossible. Exclude ambiguous paths before following their edges.
        let mut stmt = conn.prepare_cached(
            "WITH RECURSIVE tree AS (
                 SELECT * FROM cloud_entries AS root WHERE root.file_id = ?1
                  AND NOT EXISTS (SELECT 1 FROM cloud_entries WHERE path=root.path AND file_id<>root.file_id)
                 UNION ALL
                 SELECT child.* FROM cloud_entries AS child JOIN tree AS parent
                   ON child.parent_id = parent.file_id AND parent.is_dir = 1
                  AND child.path = parent.path || '/' || child.name
                  AND NOT EXISTS (SELECT 1 FROM cloud_entries WHERE path=child.path AND file_id<>child.file_id)
             )
             SELECT file_id, parent_id, name, path, is_dir, size, sha1, pick_code, updated_at
             FROM tree ORDER BY path",
        )?;
        let mut verified = HashSet::new();
        let mut result = Vec::new();
        for row in stmt.query_map([id], row_to_entry)? {
            let entry = row?;
            if valid_entry(&entry) && (id == entry.file_id || verified.contains(&entry.parent_id)) {
                verified.insert(entry.file_id.clone());
                result.push(entry);
            }
        }
        Ok(result)
    }

    /// Compare the pre-network snapshot and mutate in one transaction. Failed checks
    /// preserve the affected branch and invalidate its sync marker for the next listing.
    pub(crate) fn commit_changes(
        &self,
        changes: &[EntryChange],
        replay: bool,
    ) -> Result<HashSet<String>, StoreError> {
        let planned: HashMap<_, _> = changes.iter().map(|change| (change.id(), change)).collect();
        let mut dirty = HashSet::new();
        let mut confirmed = HashSet::new();
        let mut conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let tx = conn.transaction()?;
        for change in changes {
            let current = entry_by_id(&tx, change.id())?;
            let matches = current.as_ref() == change.before()
                || (replay && current.as_ref() == change.after());
            let mut valid = matches;
            for (entry, before) in [(change.before(), true), (change.after(), false)] {
                let Some(entry) = entry else { continue };
                dirty.insert(entry.parent_id.as_str());
                if entry.is_dir {
                    dirty.insert(entry.file_id.as_str());
                }
                valid = valid
                    && entry.file_id == change.id()
                    && valid_entry(entry)
                    && !path_reused(&tx, entry)?
                    && parent_matches(&tx, entry, &planned, &confirmed, before)?;
            }
            if valid {
                confirmed.insert(change.id().to_owned());
            } else {
                if let Some(entry) = current {
                    self.listings.cancel(&entry.parent_id);
                    tx.execute(
                        "DELETE FROM dir_sync_state WHERE parent_id = ?1",
                        [entry.parent_id],
                    )?;
                }
                tracing::warn!(
                    file_id = change.id(),
                    "云端项目归属变化，保留缓存和本地文件并使目录缓存失效"
                );
            }
        }
        for change in changes.iter().filter(|c| confirmed.contains(c.id())) {
            if let Some(entry) = change.after() {
                upsert_entries_in_tx(&tx, std::slice::from_ref(entry))?;
            } else {
                tx.prepare_cached("DELETE FROM cloud_entries WHERE file_id = ?1")?
                    .execute([change.id()])?;
            }
        }
        for id in dirty {
            self.listings.cancel(id);
            tx.prepare_cached("DELETE FROM dir_sync_state WHERE parent_id = ?1")?
                .execute([id])?;
        }
        tx.commit()?;
        Ok(confirmed)
    }

    /// Recheck the committed identity immediately before touching the local file.
    pub(crate) fn change_still_current(&self, change: &EntryChange) -> Result<bool, StoreError> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        if entry_by_id(&conn, change.id())?.as_ref() != change.after() {
            return Ok(false);
        }
        for entry in change.before().into_iter().chain(change.after()) {
            if path_reused(&conn, entry)? {
                return Ok(false);
            }
        }
        Ok(true)
    }
}
