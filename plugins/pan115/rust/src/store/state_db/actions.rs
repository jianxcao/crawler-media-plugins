//! Transport and application share one durable action. The cursor is independent of
//! the row's continued existence, so acknowledging the boundary cannot skip a page.
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use crawler_process_plugin_sdk::{
    ActionAckOutcome, ActionAckRequest, PendingActionsPage, PluginAction, validate_action_id,
};
use rusqlite::{OptionalExtension, Transaction, params};
use serde::Serialize;

use super::{StateDb, StoreError, UploadJobRecord};

#[derive(Serialize)]
pub struct QueueStats {
    pub pending_actions: i64,
    pub oldest_pending_age_ms: Option<i64>,
    pub acknowledged_actions: i64,
    pub processed_events: i64,
    pub uploads: i64,
    pub needs_review: i64,
}

pub(super) fn insert_action(
    tx: &Transaction<'_>,
    action: &PluginAction,
    now: i64,
) -> Result<bool, StoreError> {
    insert_linked_action(tx, action, now, None)
}

pub(super) fn insert_linked_action(
    tx: &Transaction<'_>,
    action: &PluginAction,
    now: i64,
    job_id: Option<&str>,
) -> Result<bool, StoreError> {
    let id = action.action_id();
    validate_action_id(id).map_err(StoreError::Invalid)?;
    let kind = match action {
        PluginAction::ReplaceWithStrm(_) => "replace_with_strm",
        PluginAction::LibraryRefresh(_) => "library_refresh",
    };
    let json = serde_json::to_string(action)?;
    if tx.execute(
        "INSERT INTO pending_actions (action_id,kind,payload_json,created_at,upload_id)
         VALUES (?1,?2,?3,?4,?5) ON CONFLICT(action_id) DO NOTHING",
        params![id, kind, json, now, job_id],
    )? == 1
    {
        return Ok(true);
    }
    let same: bool = tx.query_row(
        "SELECT payload_json=?2 AND upload_id IS ?3 FROM pending_actions WHERE action_id=?1",
        params![id, json, job_id],
        |r| r.get(0),
    )?;
    if !same {
        return Err(StoreError::Invalid(
            "action ID already bound to a different payload".into(),
        ));
    }
    Ok(false)
}

fn decode_cursor(cursor: &str) -> Result<(i64, String), StoreError> {
    let bytes = URL_SAFE_NO_PAD
        .decode(cursor)
        .map_err(|_| StoreError::InvalidCursor)?;
    let (ts, id): (i64, String) =
        serde_json::from_slice(&bytes).map_err(|_| StoreError::InvalidCursor)?;
    validate_action_id(&id).map_err(|_| StoreError::InvalidCursor)?;
    Ok((ts, id))
}

impl StateDb {
    pub fn record_action(&self, action: &PluginAction, now: i64) -> Result<bool, StoreError> {
        let mut conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let tx = conn.transaction()?;
        let inserted = insert_action(&tx, action, now)?;
        tx.commit()?;
        Ok(inserted)
    }

    pub fn pending_page(
        &self,
        cursor: Option<&str>,
        limit: usize,
    ) -> Result<PendingActionsPage, StoreError> {
        let (at, id) = cursor
            .map(decode_cursor)
            .transpose()?
            .unwrap_or((i64::MIN, String::new()));
        let limit = limit.clamp(1, 200);
        let mut rows = {
            let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
            let mut stmt = conn.prepare_cached(
                "SELECT created_at,action_id,payload_json FROM pending_actions
                 WHERE acked_at IS NULL AND (created_at,action_id) > (?1,?2)
                 ORDER BY created_at,action_id LIMIT ?3",
            )?;
            stmt.query_map(params![at, id, limit + 1], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?
        };
        let next_cursor = if rows.len() > limit {
            rows.truncate(limit);
            let (at, id, _) = &rows[limit - 1];
            Some(URL_SAFE_NO_PAD.encode(serde_json::to_vec(&(at, id))?))
        } else {
            None
        };
        let items = rows
            .into_iter()
            .map(|(_, id, raw)| {
                let action: PluginAction = serde_json::from_str(&raw)?;
                if action.action_id() != id {
                    return Err(StoreError::Invalid("stored action ID mismatch".into()));
                }
                Ok(action)
            })
            .collect::<Result<_, StoreError>>()?;
        Ok(PendingActionsPage { items, next_cursor })
    }

    pub fn ack_action(
        &self,
        id: &str,
        ack: &ActionAckRequest,
        now: i64,
    ) -> Result<Option<UploadJobRecord>, StoreError> {
        let (outcome, status, error) = match ack.outcome {
            ActionAckOutcome::Applied => ("applied", "replaced", None),
            ActionAckOutcome::Duplicate => ("duplicate", "replaced", None),
            ActionAckOutcome::Rejected => ("rejected", "rejected", ack.detail.as_deref()),
        };
        let mut conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let tx = conn.transaction()?;
        let link = tx
            .query_row(
                "UPDATE pending_actions SET ack_outcome=?2, ack_detail=?3, acked_at=?4
             WHERE action_id=?1 AND acked_at IS NULL RETURNING upload_id",
                params![id, outcome, ack.detail, now],
                |r| r.get::<_, Option<String>>(0),
            )
            .optional()?;
        let Some(upload_id) = link else {
            let same = tx.query_row(
                "SELECT ack_outcome IS ?2 AND ack_detail IS ?3 FROM pending_actions WHERE action_id=?1",
                params![id,outcome,ack.detail], |r| r.get::<_,bool>(0),
            ).optional()?;
            return match same {
                Some(true) => Ok(None),
                Some(false) => Err(StoreError::ReceiptConflict),
                None => Err(StoreError::UnknownAction),
            };
        };
        let job = if let Some(job_id) = upload_id {
            if tx.execute(
                "UPDATE upload_jobs SET status=?2, error=?3, updated_at=?4 WHERE id=?1 AND status='awaiting_ack'",
                params![job_id,status,error,now],
            )? != 1 {
                return Err(StoreError::Invalid("pending action has no awaiting upload".into()));
            }
            Some(super::uploads::read_job(&tx, &job_id)?)
        } else {
            None
        };
        tx.commit()?;
        Ok(job)
    }

    pub fn queue_stats(&self, now: i64) -> Result<QueueStats, StoreError> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        Ok(conn.query_row(
            "SELECT COUNT(*), MIN(created_at), (SELECT COUNT(*) FROM pending_actions),
             (SELECT COUNT(*) FROM processed_events), (SELECT COUNT(*) FROM upload_jobs),
             (SELECT COUNT(*) FROM upload_jobs WHERE status='needs_review')
             FROM pending_actions WHERE acked_at IS NULL",
            [],
            |r| {
                let pending_actions = r.get(0)?;
                let oldest = r.get::<_, Option<i64>>(1)?;
                Ok(QueueStats {
                    pending_actions,
                    oldest_pending_age_ms: oldest.map(|t| now.saturating_sub(t).max(0)),
                    acknowledged_actions: r.get::<_, i64>(2)? - pending_actions,
                    processed_events: r.get(3)?,
                    uploads: r.get(4)?,
                    needs_review: r.get(5)?,
                })
            },
        )?)
    }
}
