use std::path::Path;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use super::{AppState, UploadJobRecord, destination::join_cloud_parent_dir, now_ms, versioned};
use crate::driver::{UploadDigest, UploadOutcome, hash_file_sha1};
use crate::store::CloudEntry;
use crate::workers::{build_strm_url, cache_dir::join_cloud_path};
use crawler_process_plugin_sdk::{PluginAction, ReplaceWithStrmAction};

#[derive(PartialEq)]
struct SourceStamp {
    size: u64,
    modified: std::time::SystemTime,
    #[cfg(unix)]
    id: (u64, u64, i64, i64),
}

async fn observe(path: &Path) -> Result<SourceStamp, String> {
    #[cfg(unix)]
    use std::os::unix::fs::MetadataExt;
    let meta = tokio::fs::metadata(path)
        .await
        .map_err(|_| "本地源文件不可读")?;
    if !meta.is_file() {
        return Err("本地源文件不是普通文件".into());
    }
    Ok(SourceStamp {
        size: meta.len(),
        modified: meta.modified().map_err(|_| "无法核对源文件修改时间")?,
        #[cfg(unix)]
        id: (meta.dev(), meta.ino(), meta.ctime(), meta.ctime_nsec()),
    })
}

async fn prepare(
    state: &AppState,
    job: &mut UploadJobRecord,
) -> Result<(SourceStamp, UploadDigest), String> {
    let path = Path::new(&job.local_path);
    let original = observe(path).await?;
    if original.size != job.size_bytes {
        return Err("本地源文件大小已变化".into());
    }
    job.cloud_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or("无法确定文件名")?
        .to_owned();
    let digest = hash_file_sha1(path)
        .await
        .map_err(|_| "读取本地文件摘要失败")?;
    let target = join_cloud_parent_dir(&job.target_dir, &job.relative_path);
    job.cloud_parent_id = state
        .driver
        .mkdirs(&target)
        .await
        .map_err(|_| "无法确定上传目标目录")?;
    if job.cloud_parent_id.is_empty() {
        return Err("目标目录缺少云端 ID".into());
    }
    if original != observe(path).await? || digest.file_size != job.size_bytes {
        return Err("上传前源文件已变化".into());
    }
    job.content_sha1 = digest.sha1_upper.clone();
    job.updated_at = now_ms();
    Ok((original, digest))
}

pub(super) async fn run(state: &AppState, mut job: UploadJobRecord) {
    let (original, digest) = match prepare(state, &mut job).await {
        Ok(input) => input,
        Err(err) => return failed(state, job, err),
    };
    match state.state_db.start_upload(&job) {
        Ok(true) => {}
        Ok(false) => return,
        Err(error) => {
            tracing::error!(job_id=%job.id,%error,"未能提交上传意图，未发起上传");
            return failed(state, job, "未能保存上传目标".into());
        }
    }
    job.status = "uploading".into();
    let _ = state.upload_tx.send(job.clone());
    let last = Mutex::new(Instant::now() - Duration::from_secs(5));
    let progress = |pct: f64| {
        let mut last = last.lock().unwrap_or_else(|e| e.into_inner());
        if pct < 100.0 && last.elapsed() < Duration::from_millis(400) {
            return;
        }
        *last = Instant::now();
        drop(last);
        let mut snapshot = job.clone();
        snapshot.progress_pct = pct.clamp(0.0, 100.0);
        snapshot.updated_at = now_ms();
        let _ = state.upload_tx.send(snapshot);
    };
    let path = Path::new(&job.local_path);
    let result = state
        .driver
        .put_file(
            &job.cloud_parent_id,
            path,
            &job.cloud_name,
            digest,
            &progress,
        )
        .await;
    let Ok(outcome) = result else {
        return failed(state, job, "未能确认云端上传结果，请核对云端文件".into());
    };
    job.cloud_file_id = outcome.file_id.clone();
    job.pick_code = outcome.pick_code.clone();
    if observe(path).await.ok().as_ref() != Some(&original) {
        return failed(state, job, "上传期间本地源文件发生变化".into());
    }
    complete(state, job, outcome).await;
}

pub(super) fn failed(state: &AppState, mut job: UploadJobRecord, error: String) {
    job.status = if job.status == "queued" {
        "failed"
    } else {
        "needs_review"
    }
    .into();
    job.updated_at = now_ms();
    tracing::warn!(job_id=%job.id, status=%job.status, %error,"上传未完成");
    job.error = Some(error);
    match state.state_db.finish_upload(&job, None) {
        Ok(()) => {
            let _ = state.upload_tx.send(job);
        }
        Err(error) => {
            tracing::error!(job_id=%job.id,%error,"无法保存上传异常，保留原任务以便重启核对")
        }
    }
}

fn replacement(job: &UploadJobRecord) -> PluginAction {
    PluginAction::ReplaceWithStrm(ReplaceWithStrmAction {
        action_id: format!("replace:{}", job.id),
        library_id: job.library_id.clone(),
        root_id: Some(job.root_id.clone()),
        file_id: job.file_id.clone(),
        file_revision: job.file_revision,
        source_version: job.source_version.clone(),
        relative_path: job.relative_path.clone(),
        strm_url: job.strm_url.clone(),
        delete_local: job.delete_local,
        expected_size_bytes: Some(job.size_bytes),
    })
}

pub(super) async fn complete(state: &AppState, mut job: UploadJobRecord, result: UploadOutcome) {
    job.cloud_file_id = result.file_id;
    job.pick_code = result.pick_code;
    if job.cloud_file_id.trim().is_empty()
        || job.pick_code.trim().is_empty()
        || result.name != job.cloud_name
        || job.size_bytes != result.size
        || !job.content_sha1.eq_ignore_ascii_case(&result.sha1)
    {
        return failed(state, job, "云端返回的文件身份不完整或不一致".into());
    }
    let strm = state.config.read().await.strm.clone();
    job.strm_url = build_strm_url(
        &strm.public_base_url,
        &state.env.plugin_id,
        &strm.sign_secret,
        &job.pick_code,
    );
    job.rapid_hit = result.rapid_hit;
    job.updated_at = now_ms();
    job.progress_pct = 100.0;
    let action = versioned(&job).then(|| replacement(&job));
    job.status = if action.is_some() {
        "awaiting_ack"
    } else {
        "uploaded"
    }
    .into();
    if let Err(error) = state.state_db.finish_upload(&job, action.as_ref()) {
        tracing::error!(job_id=%job.id,%error,"云端结果与替换动作提交失败");
        return failed(state, job, "云端上传成功，提交结果失败，请人工核对".into());
    }
    tracing::info!(job_id=%job.id,status=%job.status,"已保存云端上传结果");
    let _ = state.upload_tx.send(job.clone());
    if let Some(action) = action {
        state.action_hub.publish_committed(action);
    }
    let target = join_cloud_parent_dir(&job.target_dir, &job.relative_path);
    let entry = CloudEntry {
        file_id: job.cloud_file_id,
        parent_id: job.cloud_parent_id.clone(),
        path: join_cloud_path(&target, &job.cloud_name),
        name: job.cloud_name,
        is_dir: false,
        size: job.size_bytes,
        sha1: job.content_sha1,
        pick_code: job.pick_code,
        updated_at: job.updated_at,
    };
    if let Err(error) = state.catalog_db.upsert_batch(&[entry]) {
        tracing::warn!(job_id=%job.id,%error,"更新上传目录缓存失败，等待重新同步");
    }
    if let Err(error) = state
        .dir_cache
        .mark_dir_dirty(&state.catalog_db, &job.cloud_parent_id)
    {
        tracing::warn!(%error, "上传后目录缓存失效失败");
    }
}
