//! Upload intent, crossed network boundary, and linked action receipt.
use crawler_process_plugin_sdk::PluginAction;
use rusqlite::{Connection, OptionalExtension, Row, params};

use super::{StateDb, StoreError, UploadJobRecord, actions::insert_linked_action};

fn upload(r: &Row<'_>) -> rusqlite::Result<UploadJobRecord> {
    Ok(UploadJobRecord {
        id: r.get("id")?,
        event_id: r.get("event_id")?,
        library_id: r.get("library_id")?,
        root_id: r.get("root_id")?,
        file_id: r.get("file_id")?,
        file_revision: r.get("file_revision")?,
        source_version: r.get("source_version")?,
        relative_path: r.get("relative_path")?,
        local_path: r.get("local_path")?,
        target_dir: r.get("target_dir")?,
        cloud_parent_id: r.get("cloud_parent_id")?,
        cloud_name: r.get("cloud_name")?,
        content_sha1: r.get("content_sha1")?,
        status: r.get("status")?,
        progress_pct: r.get("progress_pct")?,
        size_bytes: r.get("size_bytes")?,
        cloud_file_id: r.get("cloud_file_id")?,
        pick_code: r.get("pick_code")?,
        strm_url: r.get("strm_url")?,
        delete_local: r.get("delete_local")?,
        rapid_hit: r.get("rapid_hit")?,
        error: r.get("error")?,
        created_at: r.get("created_at")?,
        updated_at: r.get("updated_at")?,
    })
}

pub(super) fn read_job(db: &Connection, id: &str) -> rusqlite::Result<UploadJobRecord> {
    db.query_row("SELECT * FROM upload_jobs WHERE id=?1", [id], upload)
}

impl StateDb {
    /// Missing root mappings must not turn a replay into a failed delivery.
    /// A known skip returns None. An unprocessed event stays retryable.
    pub(crate) fn replay_unresolved(&self, event: &str) -> Result<Option<String>, StoreError> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        conn.query_row(
            "SELECT u.id FROM processed_events p LEFT JOIN upload_jobs u ON u.event_id=p.event_id
             WHERE p.event_id=?1",
            [event],
            |row| row.get(0),
        )
        .optional()?
        .ok_or_else(|| StoreError::Invalid("无法解析媒体库根目录，等待宿主更新后重投".into()))
    }

    /// An accepted skip is as durable as a queued upload. Replays return the original
    /// job ID (or skip), even after a rule change. Only the inserter starts work.
    pub(crate) fn accept_event(
        &self,
        event: &str,
        kind: &str,
        now: i64,
        job: Option<&UploadJobRecord>,
    ) -> Result<(bool, Option<String>), StoreError> {
        let mut conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let tx = conn.transaction()?;
        let inserted = tx.execute(
            "INSERT INTO processed_events(event_id,event_kind,processed_at) VALUES (?1,?2,?3)
             ON CONFLICT(event_id) DO NOTHING",
            params![event, kind, now],
        )? == 1;
        let id = if !inserted {
            tx.query_row(
                "SELECT id FROM upload_jobs WHERE event_id=?1",
                [event],
                |r| r.get(0),
            )
            .optional()?
        } else if let Some(j) = job {
            tx.execute(
                "INSERT INTO upload_jobs(id,event_id,library_id,root_id,file_id,file_revision,source_version,
                 relative_path,local_path,target_dir,status,size_bytes,delete_local,created_at,updated_at)
                 VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,'queued',?11,?12,?13,?13)",
                params![j.id,event,j.library_id,j.root_id,j.file_id,j.file_revision,j.source_version,
                 j.relative_path,j.local_path,j.target_dir,j.size_bytes,j.delete_local,now],
            )?;
            Some(j.id.clone())
        } else {
            None
        };
        tx.commit()?;
        Ok((inserted, id))
    }

    pub fn get_upload_job(&self, id: &str) -> Result<Option<UploadJobRecord>, StoreError> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        Ok(read_job(&conn, id).optional()?)
    }

    pub fn list_upload_jobs(&self, limit: usize) -> Result<Vec<UploadJobRecord>, StoreError> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let mut stmt = conn.prepare_cached(
            "SELECT * FROM upload_jobs ORDER BY created_at DESC,id DESC LIMIT ?1",
        )?;
        Ok(stmt
            .query_map([limit.clamp(1, 500)], upload)?
            .collect::<rusqlite::Result<_>>()?)
    }

    // Capture the boundary before the HTTP listener admits new deliveries. Recovery
    // cannot mistake a freshly started upload for an interrupted one. AUTOINCREMENT
    // keeps this boundary valid when retention deletes the former highest row.
    pub(crate) fn upload_boundary(&self) -> Result<i64, StoreError> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        Ok(conn.query_row(
            "SELECT COALESCE(MAX(sequence),0) FROM upload_jobs",
            [],
            |r| r.get(0),
        )?)
    }

    pub(crate) fn recovery_page(
        &self,
        high: i64,
        after: &(i64, String),
    ) -> Result<Vec<UploadJobRecord>, StoreError> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let mut stmt = conn.prepare_cached(
            "SELECT * FROM upload_jobs WHERE status IN ('queued','uploading')
             AND sequence <= ?1 AND (created_at,id)>(?2,?3) ORDER BY created_at,id LIMIT 32",
        )?;
        Ok(stmt
            .query_map(params![high, after.0, after.1], upload)?
            .collect::<rusqlite::Result<_>>()?)
    }

    pub(crate) fn start_upload(&self, job: &UploadJobRecord) -> Result<bool, StoreError> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        Ok(conn.execute(
            "UPDATE upload_jobs SET status='uploading',cloud_parent_id=?2,cloud_name=?3,content_sha1=?4,updated_at=?5
             WHERE id=?1 AND status='queued' AND size_bytes=?6",
            params![job.id,job.cloud_parent_id,job.cloud_name,job.content_sha1,job.updated_at,job.size_bytes],
        )? == 1)
    }

    pub(crate) fn finish_upload(
        &self,
        job: &UploadJobRecord,
        action: Option<&PluginAction>,
    ) -> Result<(), StoreError> {
        let mut conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let tx = conn.transaction()?;
        let from = if job.status == "failed" {
            "queued"
        } else {
            "uploading"
        };
        if (job.status=="awaiting_ack") != action.is_some() || tx.execute(
            "UPDATE upload_jobs SET status=?2,progress_pct=?3,cloud_file_id=?4,pick_code=?5,strm_url=?6,
             rapid_hit=?7,error=?8,updated_at=?9 WHERE id=?1 AND status=?10",
            params![job.id,job.status,job.progress_pct,job.cloud_file_id,job.pick_code,job.strm_url,
             job.rapid_hit,job.error,job.updated_at,from],
        )? != 1 {
            return Err(StoreError::Invalid("upload has no matching active attempt".into()));
        }
        if let Some(action) = action {
            insert_linked_action(&tx, action, job.updated_at, Some(&job.id))?;
        }
        tx.commit()?;
        Ok(())
    }
}
