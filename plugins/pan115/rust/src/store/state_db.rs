//! `pan115_state.db`: independent plugin state (events, uploads, actions, check-in, life events, STRM tasks).

use std::path::Path;
use std::sync::{Arc, Mutex};

use crawler_process_plugin_sdk::PluginAction;
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};

use super::StoreError;

/// Retention period for check-in history and life events (365 days).
pub const HISTORY_RETENTION_MS: i64 = 365 * 24 * 60 * 60 * 1000;

fn current_epoch_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct UploadJobRecord {
    pub id: String,
    pub event_id: String,
    pub library_id: String,
    pub root_id: String,
    pub relative_path: String,
    pub local_path: String,
    pub target_dir: String,
    pub status: String,
    pub progress_pct: f64,
    pub size_bytes: u64,
    pub cloud_file_id: String,
    pub pick_code: String,
    pub strm_url: String,
    pub delete_local: bool,
    pub rapid_hit: bool,
    pub error: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PendingActionRecord {
    pub action_id: String,
    pub kind: String,
    pub payload_json: String,
    pub ack_outcome: Option<String>,
    pub ack_detail: Option<String>,
    pub created_at: i64,
    pub acked_at: Option<i64>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CheckInRecord {
    pub id: i64,
    pub day_key: String,
    pub status: String,
    pub message: String,
    pub created_at: i64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct LifeEventItem {
    pub event_id: i64,
    pub event_type: i32,
    pub file_id: String,
    pub parent_id: String,
    pub file_name: String,
    pub pick_code: String,
    pub update_time: i64,
    pub raw_date: String,
    pub synced_at: i64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct StrmTaskRecord {
    pub id: String,
    pub mode: String,
    pub cloud_dir: String,
    pub output_dir: String,
    pub status: String,
    pub total_files: u64,
    pub written_files: u64,
    pub deleted_files: u64,
    pub error: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Clone)]
pub struct StateDb {
    conn: Arc<Mutex<Connection>>,
}

impl StateDb {
    pub fn open(data_dir: &Path) -> Result<Self, StoreError> {
        std::fs::create_dir_all(data_dir)?;
        let path = data_dir.join("pan115_state.db");
        let conn = Connection::open(path)?;
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA synchronous = NORMAL;
             CREATE TABLE IF NOT EXISTS processed_events (
                 event_id TEXT PRIMARY KEY,
                 event_kind TEXT NOT NULL,
                 processed_at INTEGER NOT NULL
             );
             CREATE TABLE IF NOT EXISTS upload_jobs (
                 id TEXT PRIMARY KEY,
                 event_id TEXT NOT NULL,
                 library_id TEXT NOT NULL,
                 root_id TEXT NOT NULL DEFAULT '',
                 relative_path TEXT NOT NULL,
                 local_path TEXT NOT NULL,
                 target_dir TEXT NOT NULL,
                 status TEXT NOT NULL,
                 progress_pct REAL NOT NULL DEFAULT 0,
                 size_bytes INTEGER NOT NULL DEFAULT 0,
                 cloud_file_id TEXT NOT NULL DEFAULT '',
                 pick_code TEXT NOT NULL DEFAULT '',
                 strm_url TEXT NOT NULL DEFAULT '',
                 delete_local INTEGER NOT NULL DEFAULT 1,
                 rapid_hit INTEGER NOT NULL DEFAULT 0,
                 error TEXT,
                 created_at INTEGER NOT NULL,
                 updated_at INTEGER NOT NULL
             );
             CREATE INDEX IF NOT EXISTS idx_upload_jobs_created ON upload_jobs(created_at DESC);
             CREATE TABLE IF NOT EXISTS pending_actions (
                 action_id TEXT PRIMARY KEY,
                 kind TEXT NOT NULL,
                 payload_json TEXT NOT NULL,
                 ack_outcome TEXT,
                 ack_detail TEXT,
                 created_at INTEGER NOT NULL,
                 acked_at INTEGER
             );
             CREATE TABLE IF NOT EXISTS checkin_history (
                 id INTEGER PRIMARY KEY AUTOINCREMENT,
                 day_key TEXT NOT NULL,
                 status TEXT NOT NULL,
                 message TEXT NOT NULL,
                 created_at INTEGER NOT NULL
             );
             CREATE TABLE IF NOT EXISTS life_event_state (
                 id INTEGER PRIMARY KEY CHECK (id = 1),
                 last_event_id INTEGER NOT NULL DEFAULT 0,
                 last_poll_at INTEGER NOT NULL DEFAULT 0
             );
             CREATE TABLE IF NOT EXISTS life_events (
                 event_id INTEGER PRIMARY KEY,
                 event_type INTEGER NOT NULL,
                 file_id TEXT NOT NULL,
                 parent_id TEXT NOT NULL,
                 file_name TEXT NOT NULL,
                 pick_code TEXT NOT NULL DEFAULT '',
                 update_time INTEGER NOT NULL,
                 raw_date TEXT NOT NULL DEFAULT '',
                 synced_at INTEGER NOT NULL
             );
             CREATE TABLE IF NOT EXISTS strm_tasks (
                 id TEXT PRIMARY KEY,
                 mode TEXT NOT NULL,
                 cloud_dir TEXT NOT NULL,
                 output_dir TEXT NOT NULL,
                 status TEXT NOT NULL,
                 total_files INTEGER NOT NULL DEFAULT 0,
                 written_files INTEGER NOT NULL DEFAULT 0,
                 deleted_files INTEGER NOT NULL DEFAULT 0,
                 error TEXT,
                 created_at INTEGER NOT NULL,
                 updated_at INTEGER NOT NULL
             );",
        )?;
        let db = Self {
            conn: Arc::new(Mutex::new(conn)),
        };
        let _ = db.prune_expired_history(current_epoch_ms());
        Ok(db)
    }

    pub fn mark_event_if_new(&self, event_id: &str, event_kind: &str, now_ms: i64) -> Result<bool, StoreError> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let changed = conn.execute(
            "INSERT OR IGNORE INTO processed_events (event_id, event_kind, processed_at) VALUES (?1, ?2, ?3)",
            params![event_id, event_kind, now_ms],
        )?;
        Ok(changed > 0)
    }

    pub fn upsert_upload_job(&self, job: &UploadJobRecord) -> Result<(), StoreError> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        conn.execute(
            "INSERT INTO upload_jobs (
                id, event_id, library_id, root_id, relative_path, local_path, target_dir,
                status, progress_pct, size_bytes, cloud_file_id, pick_code, strm_url,
                delete_local, rapid_hit, error, created_at, updated_at
             ) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18)
             ON CONFLICT(id) DO UPDATE SET
               status = excluded.status,
               progress_pct = excluded.progress_pct,
               size_bytes = excluded.size_bytes,
               cloud_file_id = excluded.cloud_file_id,
               pick_code = excluded.pick_code,
               strm_url = excluded.strm_url,
               rapid_hit = excluded.rapid_hit,
               error = excluded.error,
               updated_at = excluded.updated_at",
            params![
                job.id,
                job.event_id,
                job.library_id,
                job.root_id,
                job.relative_path,
                job.local_path,
                job.target_dir,
                job.status,
                job.progress_pct,
                i64::try_from(job.size_bytes).unwrap_or(i64::MAX),
                job.cloud_file_id,
                job.pick_code,
                job.strm_url,
                if job.delete_local { 1i64 } else { 0i64 },
                if job.rapid_hit { 1i64 } else { 0i64 },
                job.error,
                job.created_at,
                job.updated_at,
            ],
        )?;
        Ok(())
    }

    pub fn get_upload_job(&self, id: &str) -> Result<Option<UploadJobRecord>, StoreError> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        Ok(conn
            .query_row(
                "SELECT id, event_id, library_id, root_id, relative_path, local_path, target_dir,
                        status, progress_pct, size_bytes, cloud_file_id, pick_code, strm_url,
                        delete_local, rapid_hit, error, created_at, updated_at
                 FROM upload_jobs WHERE id = ?1",
                params![id],
                row_to_upload_job,
            )
            .optional()?)
    }

    pub fn list_upload_jobs(&self, limit: usize) -> Result<Vec<UploadJobRecord>, StoreError> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let mut stmt = conn.prepare(
            "SELECT id, event_id, library_id, root_id, relative_path, local_path, target_dir,
                    status, progress_pct, size_bytes, cloud_file_id, pick_code, strm_url,
                    delete_local, rapid_hit, error, created_at, updated_at
             FROM upload_jobs ORDER BY created_at DESC LIMIT ?1",
        )?;
        let rows = stmt
            .query_map(params![limit.clamp(1, 500) as i64], row_to_upload_job)?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn record_action(&self, action: &PluginAction, now_ms: i64) -> Result<(), StoreError> {
        let kind = match action {
            PluginAction::ReplaceWithStrm(_) => "replace_with_strm",
            PluginAction::LibraryRefresh(_) => "library_refresh",
        };
        let payload_json = serde_json::to_string(action)?;
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        conn.execute(
            "INSERT OR IGNORE INTO pending_actions (action_id, kind, payload_json, created_at)
             VALUES (?1, ?2, ?3, ?4)",
            params![action.action_id(), kind, payload_json, now_ms],
        )?;
        Ok(())
    }

    pub fn ack_action(
        &self,
        action_id: &str,
        outcome: &str,
        detail: Option<&str>,
        now_ms: i64,
    ) -> Result<(), StoreError> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        conn.execute(
            "UPDATE pending_actions SET ack_outcome = ?2, ack_detail = ?3, acked_at = ?4
             WHERE action_id = ?1",
            params![action_id, outcome, detail, now_ms],
        )?;
        Ok(())
    }

    pub fn list_unacked_actions(&self) -> Result<Vec<PluginAction>, StoreError> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let mut stmt = conn.prepare(
            "SELECT payload_json FROM pending_actions WHERE acked_at IS NULL ORDER BY created_at ASC",
        )?;
        let raw_list = stmt
            .query_map([], |r| r.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        let mut out = Vec::with_capacity(raw_list.len());
        for raw in raw_list {
            if let Ok(act) = serde_json::from_str::<PluginAction>(&raw) {
                out.push(act);
            }
        }
        Ok(out)
    }

    pub fn prune_expired_history(&self, now_ms: i64) -> Result<(usize, usize), StoreError> {
        let cutoff = now_ms.saturating_sub(HISTORY_RETENTION_MS);
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let checkin_deleted = conn.execute(
            "DELETE FROM checkin_history WHERE created_at < ?1",
            params![cutoff],
        )?;
        let events_deleted = conn.execute(
            "DELETE FROM life_events WHERE synced_at < ?1",
            params![cutoff],
        )?;
        Ok((checkin_deleted, events_deleted))
    }

    pub fn record_checkin(&self, day_key: &str, status: &str, message: &str, now_ms: i64) -> Result<(), StoreError> {
        let cutoff = now_ms.saturating_sub(HISTORY_RETENTION_MS);
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        conn.execute(
            "INSERT INTO checkin_history (day_key, status, message, created_at) VALUES (?1, ?2, ?3, ?4)",
            params![day_key, status, message, now_ms],
        )?;
        conn.execute(
            "DELETE FROM checkin_history WHERE created_at < ?1",
            params![cutoff],
        )?;
        Ok(())
    }

    pub fn list_checkin_history(&self, limit: usize) -> Result<Vec<CheckInRecord>, StoreError> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let mut stmt = conn.prepare(
            "SELECT id, day_key, status, message, created_at
             FROM checkin_history ORDER BY created_at DESC LIMIT ?1",
        )?;
        let rows = stmt
            .query_map(params![limit.clamp(1, 200) as i64], |r| {
                Ok(CheckInRecord {
                    id: r.get(0)?,
                    day_key: r.get(1)?,
                    status: r.get(2)?,
                    message: r.get(3)?,
                    created_at: r.get(4)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn life_event_cursor(&self) -> Result<(i64, i64), StoreError> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let row = conn
            .query_row(
                "SELECT last_event_id, last_poll_at FROM life_event_state WHERE id = 1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        Ok(row.unwrap_or((0, 0)))
    }

    pub fn save_life_event_cursor(&self, last_event_id: i64, last_poll_at: i64) -> Result<(), StoreError> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        conn.execute(
            "INSERT INTO life_event_state (id, last_event_id, last_poll_at) VALUES (1, ?1, ?2)
             ON CONFLICT(id) DO UPDATE SET last_event_id = excluded.last_event_id, last_poll_at = excluded.last_poll_at",
            params![last_event_id, last_poll_at],
        )?;
        Ok(())
    }

    pub fn insert_life_events(&self, items: &[LifeEventItem]) -> Result<usize, StoreError> {
        let mut conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let tx = conn.transaction()?;
        let mut inserted = 0usize;
        {
            let mut stmt = tx.prepare_cached(
                "INSERT OR IGNORE INTO life_events
                 (event_id, event_type, file_id, parent_id, file_name, pick_code, update_time, raw_date, synced_at)
                 VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9)",
            )?;
            for item in items {
                inserted += stmt.execute(params![
                    item.event_id,
                    item.event_type,
                    item.file_id,
                    item.parent_id,
                    item.file_name,
                    item.pick_code,
                    item.update_time,
                    item.raw_date,
                    item.synced_at,
                ])?;
            }
        }
        if let Some(max_synced) = items.iter().map(|i| i.synced_at).max() {
            let cutoff = max_synced.saturating_sub(HISTORY_RETENTION_MS);
            tx.execute("DELETE FROM life_events WHERE synced_at < ?1", params![cutoff])?;
        }
        tx.commit()?;
        Ok(inserted)
    }

    pub fn list_life_events(&self, limit: usize) -> Result<Vec<LifeEventItem>, StoreError> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let mut stmt = conn.prepare(
            "SELECT event_id, event_type, file_id, parent_id, file_name, pick_code, update_time, raw_date, synced_at
             FROM life_events ORDER BY event_id DESC LIMIT ?1",
        )?;
        let rows = stmt
            .query_map(params![limit.clamp(1, 500) as i64], |r| {
                Ok(LifeEventItem {
                    event_id: r.get(0)?,
                    event_type: r.get(1)?,
                    file_id: r.get(2)?,
                    parent_id: r.get(3)?,
                    file_name: r.get(4)?,
                    pick_code: r.get(5)?,
                    update_time: r.get(6)?,
                    raw_date: r.get(7)?,
                    synced_at: r.get(8)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn upsert_strm_task(&self, task: &StrmTaskRecord) -> Result<(), StoreError> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        conn.execute(
            "INSERT INTO strm_tasks (
                id, mode, cloud_dir, output_dir, status, total_files, written_files, deleted_files,
                error, created_at, updated_at
             ) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11)
             ON CONFLICT(id) DO UPDATE SET
               status = excluded.status,
               total_files = excluded.total_files,
               written_files = excluded.written_files,
               deleted_files = excluded.deleted_files,
               error = excluded.error,
               updated_at = excluded.updated_at",
            params![
                task.id,
                task.mode,
                task.cloud_dir,
                task.output_dir,
                task.status,
                i64::try_from(task.total_files).unwrap_or(i64::MAX),
                i64::try_from(task.written_files).unwrap_or(i64::MAX),
                i64::try_from(task.deleted_files).unwrap_or(i64::MAX),
                task.error,
                task.created_at,
                task.updated_at,
            ],
        )?;
        Ok(())
    }

    pub fn get_strm_task(&self, id: &str) -> Result<Option<StrmTaskRecord>, StoreError> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        Ok(conn
            .query_row(
                "SELECT id, mode, cloud_dir, output_dir, status, total_files, written_files, deleted_files,
                        error, created_at, updated_at
                 FROM strm_tasks WHERE id = ?1",
                params![id],
                row_to_strm_task,
            )
            .optional()?)
    }

    pub fn mark_interrupted_strm_tasks(&self, now_ms: i64) -> Result<usize, StoreError> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let changed = conn.execute(
            "UPDATE strm_tasks
             SET status = 'failed',
                 error = '任务因进程重启或连接中断未完成',
                 updated_at = ?1
             WHERE status = 'running'",
            params![now_ms],
        )?;
        Ok(changed)
    }

    pub fn list_strm_tasks(&self, limit: usize) -> Result<Vec<StrmTaskRecord>, StoreError> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let mut stmt = conn.prepare(
            "SELECT id, mode, cloud_dir, output_dir, status, total_files, written_files, deleted_files,
                    error, created_at, updated_at
             FROM strm_tasks ORDER BY created_at DESC LIMIT ?1",
        )?;
        let rows = stmt
            .query_map(params![limit.clamp(1, 200) as i64], row_to_strm_task)?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }
}

fn row_to_strm_task(r: &rusqlite::Row<'_>) -> rusqlite::Result<StrmTaskRecord> {
    let total: i64 = r.get(5)?;
    let written: i64 = r.get(6)?;
    let deleted: i64 = r.get(7)?;
    Ok(StrmTaskRecord {
        id: r.get(0)?,
        mode: r.get(1)?,
        cloud_dir: r.get(2)?,
        output_dir: r.get(3)?,
        status: r.get(4)?,
        total_files: total.max(0) as u64,
        written_files: written.max(0) as u64,
        deleted_files: deleted.max(0) as u64,
        error: r.get(8)?,
        created_at: r.get(9)?,
        updated_at: r.get(10)?,
    })
}

fn row_to_upload_job(r: &rusqlite::Row<'_>) -> rusqlite::Result<UploadJobRecord> {
    let size: i64 = r.get(9)?;
    let del: i64 = r.get(13)?;
    let rapid: i64 = r.get(14)?;
    Ok(UploadJobRecord {
        id: r.get(0)?,
        event_id: r.get(1)?,
        library_id: r.get(2)?,
        root_id: r.get(3)?,
        relative_path: r.get(4)?,
        local_path: r.get(5)?,
        target_dir: r.get(6)?,
        status: r.get(7)?,
        progress_pct: r.get(8)?,
        size_bytes: size.max(0) as u64,
        cloud_file_id: r.get(10)?,
        pick_code: r.get(11)?,
        strm_url: r.get(12)?,
        delete_local: del != 0,
        rapid_hit: rapid != 0,
        error: r.get(15)?,
        created_at: r.get(16)?,
        updated_at: r.get(17)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crawler_process_plugin_sdk::LibraryRefreshAction;

    #[test]
    fn state_db_dedups_events_persists_actions_checkin_and_life_events() {
        let dir = tempfile::tempdir().unwrap();
        let db = StateDb::open(dir.path()).unwrap();
        assert!(db.mark_event_if_new("ev-1", "transfer.completed", 100).unwrap());
        assert!(!db.mark_event_if_new("ev-1", "transfer.completed", 101).unwrap());

        let act = PluginAction::LibraryRefresh(LibraryRefreshAction {
            action_id: "act-1".into(),
            library_id: Some("lib-1".into()),
            root_id: None,
            relative_paths: vec!["Movies/Demo.strm".into()],
            paths: Vec::new(),
        });
        db.record_action(&act, 200).unwrap();
        assert_eq!(db.list_unacked_actions().unwrap().len(), 1);
        db.ack_action("act-1", "applied", None, 201).unwrap();
        assert!(db.list_unacked_actions().unwrap().is_empty());

        let now = current_epoch_ms();
        db.record_checkin("2026-12-25", "signed", "签到成功", now).unwrap();
        assert_eq!(db.list_checkin_history(10).unwrap().len(), 1);

        db.save_life_event_cursor(99, 400).unwrap();
        assert_eq!(db.life_event_cursor().unwrap(), (99, 400));
    }

    #[test]
    fn state_db_prunes_checkin_and_life_events_older_than_one_year() {
        let dir = tempfile::tempdir().unwrap();
        let db = StateDb::open(dir.path()).unwrap();
        let now = 1_800_000_000_000i64;
        let old = now - HISTORY_RETENTION_MS - 1_000;
        let recent = now;

        db.record_checkin("2025-01-01", "signed", "old", old).unwrap();
        db.record_checkin("2026-12-25", "signed", "recent", recent).unwrap();
        let ci = db.list_checkin_history(10).unwrap();
        assert_eq!(ci.len(), 1);
        assert_eq!(ci[0].day_key, "2026-12-25");

        db.insert_life_events(&[
            LifeEventItem {
                event_id: 1,
                event_type: 2,
                file_id: "f1".into(),
                parent_id: "0".into(),
                file_name: "old.mkv".into(),
                pick_code: "p1".into(),
                update_time: old / 1000,
                raw_date: String::new(),
                synced_at: old,
            },
            LifeEventItem {
                event_id: 2,
                event_type: 2,
                file_id: "f2".into(),
                parent_id: "0".into(),
                file_name: "recent.mkv".into(),
                pick_code: "p2".into(),
                update_time: recent / 1000,
                raw_date: String::new(),
                synced_at: recent,
            },
        ])
        .unwrap();
        let evs = db.list_life_events(10).unwrap();
        assert_eq!(evs.len(), 1);
        assert_eq!(evs[0].event_id, 2);

        let (ci_del, ev_del) = db
            .prune_expired_history(now + HISTORY_RETENTION_MS + 1_000)
            .unwrap();
        assert_eq!((ci_del, ev_del), (1, 1));
        assert!(db.list_checkin_history(10).unwrap().is_empty());
        assert!(db.list_life_events(10).unwrap().is_empty());
    }

    #[test]
    fn state_db_marks_only_running_strm_tasks_interrupted() {
        let dir = tempfile::tempdir().unwrap();
        let db = StateDb::open(dir.path()).unwrap();
        let make = |id: &str, status: &str| StrmTaskRecord {
            id: id.into(),
            mode: "fast".into(),
            cloud_dir: "/disk/media".into(),
            output_dir: "/tmp/strm".into(),
            status: status.into(),
            total_files: 0,
            written_files: 0,
            deleted_files: 0,
            error: None,
            created_at: 100,
            updated_at: 100,
        };
        db.upsert_strm_task(&make("t-run", "running")).unwrap();
        db.upsert_strm_task(&make("t-ok", "completed")).unwrap();

        let count = db.mark_interrupted_strm_tasks(200).unwrap();
        assert_eq!(count, 1);

        let running = db.get_strm_task("t-run").unwrap().unwrap();
        assert_eq!(running.status, "failed");
        assert!(running.error.unwrap().contains("中断"));
        assert_eq!(running.updated_at, 200);

        let ok = db.get_strm_task("t-ok").unwrap().unwrap();
        assert_eq!(ok.status, "completed");
        assert!(ok.error.is_none());
    }
}
