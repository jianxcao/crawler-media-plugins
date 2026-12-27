use std::path::Path;

use super::{AppState, StoreError, UploadJobRecord, execute, versioned};
use crate::driver::{UploadOutcome, hash_file_sha1};
use tokio::task::JoinHandle;

/// Called once before serving HTTP. Admit only pre-existing intents, then process
/// bounded pages in the background without delaying the health endpoint.
pub fn spawn_upload_recovery(
    state: AppState,
) -> Result<JoinHandle<Result<(), StoreError>>, StoreError> {
    let boundary = state.state_db.upload_boundary()?;
    let guard = state.track_job();
    Ok(tokio::spawn(async move {
        let _guard = guard;
        let mut after = (i64::MIN, String::new());
        loop {
            let page = match state.state_db.recovery_page(boundary, &after) {
                Ok(page) => page,
                Err(error) => {
                    tracing::error!(%error,"无法读取待恢复上传任务");
                    return Err(error);
                }
            };
            if page.is_empty() {
                return Ok(());
            }
            for job in page {
                after = (job.created_at, job.id.clone());
                tracing::info!(job_id=%job.id,status=%job.status,"恢复上传任务");
                if job.status == "queued" {
                    execute::run(&state, job).await;
                    continue;
                }
                match reconcile(&state, &job).await {
                    Ok(remote) => execute::complete(&state, job, remote).await,
                    Err(reason) => execute::failed(&state, job, reason.into()),
                }
            }
        }
    }))
}

async fn reconcile(state: &AppState, job: &UploadJobRecord) -> Result<UploadOutcome, &'static str> {
    if job.cloud_parent_id.is_empty()
        || job.cloud_name.is_empty()
        || job.content_sha1.len() != 40
        || !job.content_sha1.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return Err("缺少上传目标或内容摘要");
    }
    let files = state
        .driver
        .list(&job.cloud_parent_id)
        .await
        .map_err(|_| "无法核对云端目录")?;
    let mut matches = files.into_iter().filter(|file| {
        !file.is_dir
            && file.parent_id == job.cloud_parent_id
            && file.name == job.cloud_name
            && file.size == job.size_bytes
            && file.sha1.eq_ignore_ascii_case(&job.content_sha1)
    });
    let file = matches.next().ok_or("云端未找到完全匹配的文件")?;
    if matches.next().is_some() {
        return Err("多个云端文件匹配同一上传任务");
    }
    if versioned(job) {
        let local = hash_file_sha1(Path::new(&job.local_path))
            .await
            .map_err(|_| "无法核对本地文件")?;
        if local.file_size != job.size_bytes
            || !local.sha1_upper.eq_ignore_ascii_case(&job.content_sha1)
        {
            return Err("本地源文件与已上传内容不一致");
        }
    }
    Ok(UploadOutcome {
        file_id: file.id,
        name: file.name,
        pick_code: file.pick_code,
        size: file.size,
        sha1: file.sha1,
        rapid_hit: false,
    })
}
