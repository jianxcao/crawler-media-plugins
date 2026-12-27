//! `pan115_state.db`: independent plugin state (events, uploads, actions, check-in, life events, STRM tasks).

mod actions;
pub(crate) mod life;
mod uploads;

pub use actions::QueueStats;
use actions::insert_action;

use std::path::Path;
use std::sync::{Arc, Mutex};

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

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct UploadJobRecord {
    pub id: String,
    pub event_id: String,
    pub library_id: String,
    pub root_id: String,
    pub file_id: Option<String>,
    pub file_revision: Option<i64>,
    pub source_version: Option<String>,
    pub cloud_parent_id: String,
    pub cloud_name: String,
    pub content_sha1: String,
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
    life_polling: Arc<std::sync::atomic::AtomicBool>,
}

pub(super) const LAYOUT: super::layout::Layout = super::layout::Layout {
    file: "pan115_state.db",
    application_id: 0x50315354,
    version: 1,
    synchronous: "FULL",
    ddl: &[include_str!("state.sql"), life::SCHEMA],
};

impl StateDb {
    pub fn open(data_dir: &Path) -> Result<Self, StoreError> {
        let conn = LAYOUT.open(data_dir)?;
        let db = Self {
            conn: Arc::new(Mutex::new(conn)),
            life_polling: Default::default(),
        };
        db.prune_expired_history(current_epoch_ms())?;
        Ok(db)
    }

    /// Retain receipts and event IDs well beyond the host delivery window. Pending
    /// work, including uploads awaiting manual reconciliation, has no time limit.
    pub fn prune_expired_history(&self, now_ms: i64) -> Result<(usize, usize), StoreError> {
        let cutoff = now_ms.saturating_sub(HISTORY_RETENTION_MS);
        let mut conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let tx = conn.transaction()?;
        let checkins = tx.execute(
            "DELETE FROM checkin_history WHERE created_at < ?1",
            [cutoff],
        )?;
        let events = tx.execute(
            "DELETE FROM life_events WHERE applied_at IS NOT NULL AND synced_at < ?1",
            [cutoff],
        )?;
        tx.execute("DELETE FROM pending_actions WHERE acked_at < ?1", [cutoff])?;
        tx.execute(
            "DELETE FROM upload_jobs WHERE status IN ('uploaded','replaced','rejected','failed')
             AND updated_at < ?1 AND NOT EXISTS (SELECT 1 FROM pending_actions WHERE upload_id=upload_jobs.id)",
            [cutoff],
        )?;
        tx.execute(
            "DELETE FROM processed_events WHERE processed_at < ?1
             AND NOT EXISTS (SELECT 1 FROM upload_jobs WHERE event_id=processed_events.event_id)",
            [cutoff],
        )?;
        tx.commit()?;
        Ok((checkins, events))
    }

    pub fn record_checkin(
        &self,
        day_key: &str,
        status: &str,
        message: &str,
        now_ms: i64,
    ) -> Result<(), StoreError> {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crawler_process_plugin_sdk::{
        ActionAckOutcome, ActionAckRequest, LibraryRefreshAction, PluginAction,
    };

    #[test]
    fn state_db_dedups_events_persists_actions_checkin_and_life_events() {
        let dir = tempfile::tempdir().unwrap();
        let db = StateDb::open(dir.path()).unwrap();
        assert!(
            db.accept_event("ev-1", "transfer.completed", 100, None)
                .unwrap()
                .0
        );
        assert!(
            !db.accept_event("ev-1", "transfer.completed", 101, None)
                .unwrap()
                .0
        );

        let act = PluginAction::LibraryRefresh(LibraryRefreshAction {
            action_id: "act-1".into(),
            library_id: Some("lib-1".into()),
            root_id: None,
            relative_paths: vec!["Movies/Demo.strm".into()],
            paths: Vec::new(),
        });
        db.record_action(&act, 200).unwrap();
        assert_eq!(db.pending_page(None, 50).unwrap().items.len(), 1);
        db.ack_action(
            "act-1",
            &ActionAckRequest {
                outcome: ActionAckOutcome::Applied,
                detail: None,
            },
            201,
        )
        .unwrap();
        assert!(db.pending_page(None, 50).unwrap().items.is_empty());

        let now = current_epoch_ms();
        db.record_checkin("2026-12-25", "signed", "签到成功", now)
            .unwrap();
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

        db.record_checkin("2025-01-01", "signed", "old", old)
            .unwrap();
        db.record_checkin("2026-12-25", "signed", "recent", recent)
            .unwrap();
        let ci = db.list_checkin_history(10).unwrap();
        assert_eq!(ci.len(), 1);
        assert_eq!(ci[0].day_key, "2026-12-25");

        let history = [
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
        ];
        let checkpoint = life::Checkpoint {
            last_event_id: 2,
            last_poll_at: now,
            ..Default::default()
        };
        db.receive_life_page(checkpoint, &history.map(|event| (event, false)))
            .unwrap();
        assert_eq!(db.prune_expired_history(now).unwrap(), (0, 1));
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
