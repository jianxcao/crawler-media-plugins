//! Only a committed, versioned host transfer may request a STRM replacement.
mod destination;
mod execute;
mod recovery;

use std::path::PathBuf;

use crawler_process_plugin_sdk::TransferCompletedEvent;
use serde::Deserialize;

use super::{AppState, now_ms};
use crate::store::{StoreError, UploadJobRecord};
pub use recovery::spawn_upload_recovery;

#[derive(Clone, Debug, Deserialize)]
pub struct ManualUploadRequest {
    pub local_path: String,
    pub library_id: String,
    pub root_id: Option<String>,
    pub relative_path: String,
    pub target_dir: String,
}

fn versioned(job: &UploadJobRecord) -> bool {
    !job.root_id.trim().is_empty()
        && job
            .file_id
            .as_deref()
            .is_some_and(|id| uuid::Uuid::parse_str(id).is_ok())
        && job.file_revision.is_some_and(|r| r > 0)
        && job
            .source_version
            .as_deref()
            .is_some_and(|v| !v.trim().is_empty() && v != "missing")
}

fn dispatch(state: AppState, job: UploadJobRecord) {
    tracing::info!(job_id=%job.id, "上传任务已入队");
    let _ = state.upload_tx.send(job.clone());
    let guard = state.track_job();
    tokio::spawn(async move {
        let _guard = guard;
        execute::run(&state, job).await;
    });
}

pub async fn handle_transfer_completed(
    state: AppState,
    ev: TransferCompletedEvent,
) -> Result<Option<String>, StoreError> {
    let rule = state
        .config
        .read()
        .await
        .rule_for_library(&ev.library_id)
        .cloned();
    let now = now_ms();
    let kind = "transfer.completed";
    let Some(rule) = rule.filter(|r| !ev.is_strm && ev.total_bytes >= r.min_size_bytes) else {
        let (_, id) = state.state_db.accept_event(&ev.event_id, kind, now, None)?;
        return Ok(id);
    };
    let path = {
        let roots = state.library_roots.read().await;
        state.resolve_local_path(
            &roots,
            &ev.library_id,
            ev.root_id.as_deref(),
            &ev.relative_path,
            ev.local_path.as_deref(),
        )
    };
    let Some(path) = path else {
        return state.state_db.replay_unresolved(&ev.event_id);
    };
    let mut job = UploadJobRecord {
        id: uuid::Uuid::new_v4().to_string(),
        event_id: ev.event_id,
        library_id: ev.library_id,
        root_id: ev.root_id.unwrap_or_default(),
        file_id: ev.file_id,
        file_revision: ev.file_revision,
        source_version: ev.source_version,
        relative_path: ev.relative_path,
        local_path: path.to_string_lossy().into_owned(),
        target_dir: rule.target_dir,
        status: "queued".into(),
        size_bytes: ev.total_bytes,
        created_at: now,
        updated_at: now,
        ..Default::default()
    };
    job.delete_local = rule.delete_local && versioned(&job);
    let (new, id) = state
        .state_db
        .accept_event(&job.event_id, kind, now, Some(&job))?;
    if new {
        dispatch(state, job);
    }
    Ok(id)
}

#[derive(Debug, thiserror::Error)]
pub enum ManualUploadError {
    #[error("本地路径必须指向可读文件")]
    InvalidPath,
    #[error("暂时无法保存上传任务")]
    Storage(#[from] StoreError),
}

pub async fn enqueue_manual_upload(
    state: AppState,
    req: ManualUploadRequest,
) -> Result<UploadJobRecord, ManualUploadError> {
    let path = PathBuf::from(req.local_path.trim());
    let meta = tokio::fs::metadata(&path)
        .await
        .map_err(|_| ManualUploadError::InvalidPath)?;
    if !meta.is_file() {
        return Err(ManualUploadError::InvalidPath);
    }
    let id = uuid::Uuid::new_v4().to_string();
    let now = now_ms();
    let job = UploadJobRecord {
        event_id: format!("manual:{id}"),
        id,
        library_id: req.library_id,
        root_id: req.root_id.unwrap_or_default(),
        relative_path: req.relative_path,
        local_path: path.to_string_lossy().into_owned(),
        target_dir: req.target_dir,
        status: "queued".into(),
        size_bytes: meta.len(),
        created_at: now,
        updated_at: now,
        ..Default::default()
    };
    let (inserted, _) = state
        .state_db
        .accept_event(&job.event_id, "manual", now, Some(&job))?;
    if !inserted {
        return Err(StoreError::Invalid("手动上传标识冲突".into()).into());
    }
    dispatch(state, job.clone());
    Ok(job)
}
