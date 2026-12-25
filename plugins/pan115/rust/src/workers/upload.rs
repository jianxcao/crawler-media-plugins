//! Automatic (`transfer.completed`) and manual upload worker -> `replace_with_strm`.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crawler_process_plugin_sdk::{PluginAction, ReplaceWithStrmAction, TransferCompletedEvent};
use serde::Deserialize;

use super::cache_dir::join_cloud_path;
use super::{AppState, build_strm_url, now_ms};
use crate::store::{CloudEntry, UploadJobRecord};

#[derive(Clone, Debug, Deserialize)]
pub struct ManualUploadRequest {
    pub local_path: String,
    pub library_id: String,
    #[serde(default)]
    pub root_id: Option<String>,
    pub relative_path: String,
    pub target_dir: String,
    #[serde(default = "default_true")]
    pub delete_local: bool,
}

fn default_true() -> bool {
    true
}

/// Handle a `transfer.completed` event from the host. Returns `Some(job_id)` when queued.
pub async fn handle_transfer_completed(
    state: AppState,
    ev: TransferCompletedEvent,
) -> Option<String> {
    if ev.is_strm {
        tracing::debug!(event_id = %ev.event_id, "ignoring transfer.completed for .strm item");
        return None;
    }
    match state
        .state_db
        .mark_event_if_new(&ev.event_id, "transfer.completed", now_ms())
    {
        Ok(true) => {}
        Ok(false) => {
            tracing::debug!(event_id = %ev.event_id, "duplicate transfer.completed event ignored");
            return None;
        }
        Err(err) => {
            tracing::error!(event_id = %ev.event_id, error = %err, "failed to dedup transfer event");
            return None;
        }
    }

    let cfg = state.config.read().await.clone();
    let Some(rule) = cfg.rule_for_library(&ev.library_id).cloned() else {
        tracing::debug!(library_id = %ev.library_id, "no enabled upload rule for library");
        return None;
    };
    if ev.total_bytes < rule.min_size_bytes {
        tracing::info!(
            event_id = %ev.event_id,
            bytes = ev.total_bytes,
            min = rule.min_size_bytes,
            "skipping upload below min_size_bytes"
        );
        return None;
    }

    let roots = state.library_roots.read().await.clone();
    let Some(local_path) = state.resolve_local_path(
        &roots,
        &ev.library_id,
        ev.root_id.as_deref(),
        &ev.relative_path,
        ev.local_path.as_deref(),
    ) else {
        tracing::warn!(
            event_id = %ev.event_id,
            library_id = %ev.library_id,
            "cannot resolve local_path for transfer.completed event"
        );
        return None;
    };

    let job_id = uuid::Uuid::new_v4().to_string();
    let now = now_ms();
    let job = UploadJobRecord {
        id: job_id.clone(),
        event_id: ev.event_id.clone(),
        library_id: ev.library_id.clone(),
        root_id: ev.root_id.clone().unwrap_or_default(),
        relative_path: ev.relative_path.clone(),
        local_path: local_path.to_string_lossy().to_string(),
        target_dir: rule.target_dir.clone(),
        status: "queued".into(),
        progress_pct: 0.0,
        size_bytes: ev.total_bytes,
        cloud_file_id: String::new(),
        pick_code: String::new(),
        strm_url: String::new(),
        delete_local: rule.delete_local,
        rapid_hit: false,
        error: None,
        created_at: now,
        updated_at: now,
    };
    persist_and_broadcast(&state, &job);

    let state_bg = state.clone();
    let job_bg = job.clone();
    tokio::spawn(async move {
        execute_upload_job(state_bg, job_bg, local_path).await;
    });
    Some(job_id)
}

pub async fn enqueue_manual_upload(
    state: AppState,
    req: ManualUploadRequest,
) -> Result<UploadJobRecord, String> {
    let local_path = PathBuf::from(req.local_path.trim());
    let meta = tokio::fs::metadata(&local_path)
        .await
        .map_err(|e| format!("cannot stat local_path {}: {e}", local_path.display()))?;
    if !meta.is_file() {
        return Err("local_path must be a regular file".into());
    }
    let job_id = uuid::Uuid::new_v4().to_string();
    let now = now_ms();
    let job = UploadJobRecord {
        id: job_id.clone(),
        event_id: format!("manual:{job_id}"),
        library_id: req.library_id,
        root_id: req.root_id.unwrap_or_default(),
        relative_path: req.relative_path,
        local_path: local_path.to_string_lossy().to_string(),
        target_dir: req.target_dir,
        status: "queued".into(),
        progress_pct: 0.0,
        size_bytes: meta.len(),
        cloud_file_id: String::new(),
        pick_code: String::new(),
        strm_url: String::new(),
        delete_local: req.delete_local,
        rapid_hit: false,
        error: None,
        created_at: now,
        updated_at: now,
    };
    persist_and_broadcast(&state, &job);

    let state_bg = state.clone();
    let job_bg = job.clone();
    tokio::spawn(async move {
        execute_upload_job(state_bg, job_bg, local_path).await;
    });
    Ok(job)
}

async fn execute_upload_job(state: AppState, mut job: UploadJobRecord, local_path: PathBuf) {
    let _guard = state.track_job();
    job.status = "uploading".into();
    job.updated_at = now_ms();
    persist_and_broadcast(&state, &job);

    let res = run_upload_inner(&state, &mut job, &local_path).await;
    match res {
        Ok(()) => {
            job.status = "completed".into();
            job.progress_pct = 100.0;
            job.error = None;
            job.updated_at = now_ms();
            persist_and_broadcast(&state, &job);
            tracing::info!(
                job_id = %job.id,
                pick_code = %job.pick_code,
                rapid_hit = job.rapid_hit,
                "upload job completed and replace_with_strm action enqueued"
            );
        }
        Err(err) => {
            job.status = "failed".into();
            job.error = Some(err.clone());
            job.updated_at = now_ms();
            persist_and_broadcast(&state, &job);
            tracing::error!(job_id = %job.id, error = %err, "upload job failed");
        }
    }
}

async fn run_upload_inner(
    state: &AppState,
    job: &mut UploadJobRecord,
    local_path: &Path,
) -> Result<(), String> {
    let meta = tokio::fs::metadata(local_path)
        .await
        .map_err(|e| format!("failed to stat {}: {e}", local_path.display()))?;
    job.size_bytes = meta.len();

    let target_dir = join_cloud_parent_dir(&job.target_dir, &job.relative_path);
    let file_name = local_path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .filter(|n| !n.is_empty())
        .ok_or_else(|| "cannot determine upload filename".to_string())?;

    let parent_id = state
        .driver
        .mkdirs(&target_dir)
        .await
        .map_err(|e| format!("mkdirs {target_dir} failed: {e}"))?;

    let last_emit = Arc::new(Mutex::new(Instant::now() - Duration::from_secs(5)));
    let state_cb = state.clone();
    let job_snapshot = Arc::new(Mutex::new(job.clone()));
    let job_cb = job_snapshot.clone();
    let on_progress = move |pct: f64| {
        let should_emit = {
            let mut guard = last_emit.lock().unwrap_or_else(|p| p.into_inner());
            if pct >= 100.0 || guard.elapsed() >= Duration::from_millis(400) {
                *guard = Instant::now();
                true
            } else {
                false
            }
        };
        if should_emit {
            let mut snap = job_cb.lock().unwrap_or_else(|p| p.into_inner());
            snap.progress_pct = pct.clamp(0.0, 100.0);
            snap.updated_at = now_ms();
            let cloned = snap.clone();
            drop(snap);
            let _ = state_cb.upload_tx.send(cloned);
        }
    };

    let outcome = state
        .driver
        .put_file(&parent_id, local_path, &file_name, &on_progress)
        .await
        .map_err(|e| format!("upload failed: {e}"))?;

    let now = now_ms();
    let _ = state.catalog_db.upsert_batch(&[CloudEntry {
        file_id: outcome.file_id.clone(),
        parent_id: parent_id.clone(),
        name: outcome.name.clone(),
        path: join_cloud_path(&target_dir, &outcome.name),
        is_dir: false,
        size: outcome.size,
        sha1: outcome.sha1.clone(),
        pick_code: outcome.pick_code.clone(),
        updated_at: now,
    }]);
    state.dir_cache.mark_dir_dirty(&state.catalog_db, &parent_id);

    let cfg = state.config.read().await.clone();
    let strm_url = build_strm_url(
        &cfg.strm.public_base_url,
        &state.env.plugin_id,
        &cfg.strm.sign_secret,
        &outcome.pick_code,
    );

    job.cloud_file_id = outcome.file_id;
    job.pick_code = outcome.pick_code;
    job.size_bytes = outcome.size;
    job.rapid_hit = outcome.rapid_hit;
    job.strm_url = strm_url.clone();

    let action = PluginAction::ReplaceWithStrm(ReplaceWithStrmAction {
        action_id: format!("replace:{}", job.id),
        library_id: job.library_id.clone(),
        root_id: (!job.root_id.is_empty()).then(|| job.root_id.clone()),
        relative_path: job.relative_path.clone(),
        strm_url,
        delete_local: job.delete_local,
        expected_size_bytes: Some(job.size_bytes),
    });
    state.enqueue_action(action);
    Ok(())
}

fn join_cloud_parent_dir(target_dir: &str, relative_path: &str) -> String {
    let base = target_dir.trim().trim_end_matches('/');
    let rel_parent = Path::new(relative_path.trim_start_matches('/'))
        .parent()
        .map(|p| p.to_string_lossy().replace('\\', "/"))
        .unwrap_or_default();
    let rel_parent = rel_parent.trim_matches('/');
    match (base.is_empty(), rel_parent.is_empty()) {
        (true, true) => "/".into(),
        (true, false) => format!("/{rel_parent}"),
        (false, true) => {
            if base.starts_with('/') {
                base.to_string()
            } else {
                format!("/{base}")
            }
        }
        (false, false) => {
            if base.starts_with('/') {
                format!("{base}/{rel_parent}")
            } else {
                format!("/{base}/{rel_parent}")
            }
        }
    }
}

fn persist_and_broadcast(state: &AppState, job: &UploadJobRecord) {
    if let Err(err) = state.state_db.upsert_upload_job(job) {
        tracing::error!(job_id = %job.id, error = %err, "failed to persist upload job");
    }
    let _ = state.upload_tx.send(job.clone());
}
