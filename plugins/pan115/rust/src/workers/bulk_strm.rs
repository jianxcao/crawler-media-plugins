//! Bulk `.strm` generator (`api` and `db` modes) with `delete_guard_ratio` burst protection.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use crawler_process_plugin_sdk::{LibraryRefreshAction, PluginAction};
use serde::Deserialize;

use super::{AppState, build_strm_url, ensure_within_allowed_dirs, now_ms};
use crate::store::{CloudEntry, StrmTaskRecord};

#[derive(Clone, Debug, Deserialize)]
pub struct BulkStrmRequest {
    #[serde(default = "default_mode")]
    pub mode: String,
    #[serde(default = "default_root_cid")]
    pub cloud_cid: String,
    #[serde(default = "default_cloud_dir")]
    pub cloud_dir: String,
    pub output_dir: String,
    #[serde(default)]
    pub library_id: Option<String>,
    #[serde(default)]
    pub root_id: Option<String>,
    #[serde(default)]
    pub prune_stale: bool,
}

fn default_mode() -> String {
    "api".into()
}
fn default_root_cid() -> String {
    "0".into()
}
fn default_cloud_dir() -> String {
    "/".into()
}

pub async fn run_bulk_strm(
    state: AppState,
    req: BulkStrmRequest,
) -> Result<StrmTaskRecord, String> {
    let allowed = state.allowed_writable_dirs();
    let output_dir = ensure_within_allowed_dirs(Path::new(req.output_dir.trim()), &allowed)?;
    tokio::fs::create_dir_all(&output_dir)
        .await
        .map_err(|e| format!("failed to create output_dir {}: {e}", output_dir.display()))?;

    let task_id = uuid::Uuid::new_v4().to_string();
    let now = now_ms();
    let mut task = StrmTaskRecord {
        id: task_id.clone(),
        mode: req.mode.clone(),
        cloud_dir: req.cloud_dir.clone(),
        output_dir: output_dir.to_string_lossy().to_string(),
        status: "running".into(),
        total_files: 0,
        written_files: 0,
        deleted_files: 0,
        error: None,
        created_at: now,
        updated_at: now,
    };
    let _ = state.state_db.upsert_strm_task(&task);

    let _guard = state.track_job();
    match execute_bulk_strm(&state, &req, &output_dir, &mut task).await {
        Ok(()) => {
            task.status = "completed".into();
            task.updated_at = now_ms();
            let _ = state.state_db.upsert_strm_task(&task);
            Ok(task)
        }
        Err(err) => {
            task.status = "failed".into();
            task.error = Some(err.clone());
            task.updated_at = now_ms();
            let _ = state.state_db.upsert_strm_task(&task);
            Err(err)
        }
    }
}

async fn execute_bulk_strm(
    state: &AppState,
    req: &BulkStrmRequest,
    output_dir: &Path,
    task: &mut StrmTaskRecord,
) -> Result<(), String> {
    let cfg = state.config.read().await.clone();
    let media_exts: HashSet<String> = cfg
        .strm
        .media_exts
        .iter()
        .map(|s| s.trim_start_matches('.').to_ascii_lowercase())
        .collect();

    let entries = if req.mode.eq_ignore_ascii_case("db") {
        state
            .catalog_db
            .list_under_prefix(&req.cloud_dir)
            .map_err(|e| format!("catalog_db query failed: {e}"))?
    } else {
        crawl_and_cache(state, &req.cloud_cid, &req.cloud_dir).await?
    };

    let prefix = req.cloud_dir.trim_end_matches('/');
    let mut expected_rel_paths = HashSet::new();
    let mut refresh_paths = Vec::new();
    let mut written = 0u64;
    let mut total = 0u64;

    for entry in entries {
        if entry.is_dir || entry.pick_code.trim().is_empty() {
            continue;
        }
        if !has_allowed_ext(&entry.name, &media_exts) {
            continue;
        }
        total += 1;
        let rel = entry
            .path
            .strip_prefix(prefix)
            .unwrap_or(&entry.path)
            .trim_start_matches('/');
        if rel.is_empty() {
            continue;
        }
        let strm_rel = replace_ext_with_strm(rel);
        let target_path = output_dir.join(&strm_rel);
        if let Some(parent) = target_path.parent() {
            tokio::fs::create_dir_all(parent)
                .await
                .map_err(|e| format!("mkdir {} failed: {e}", parent.display()))?;
        }
        let url = build_strm_url(
            &cfg.strm.public_base_url,
            &state.env.plugin_id,
            &cfg.strm.sign_secret,
            &entry.pick_code,
        );
        write_strm_if_changed(&target_path, &url).await?;
        expected_rel_paths.insert(strm_rel.clone());
        refresh_paths.push(strm_rel);
        written += 1;
    }

    task.total_files = total;
    task.written_files = written;

    if req.prune_stale {
        let deleted =
            prune_stale_strm_files(output_dir, &expected_rel_paths, cfg.strm.delete_guard_ratio)
                .await?;
        task.deleted_files = deleted;
    }

    if let Some(lib_id) = req.library_id.as_deref().filter(|s| !s.trim().is_empty())
        && !refresh_paths.is_empty()
    {
        state.enqueue_action(PluginAction::LibraryRefresh(LibraryRefreshAction {
            action_id: format!("refresh:{}", task.id),
            library_id: lib_id.to_string(),
            root_id: req.root_id.clone().filter(|s| !s.trim().is_empty()),
            relative_paths: refresh_paths,
        }));
    }
    Ok(())
}

async fn crawl_and_cache(
    state: &AppState,
    root_cid: &str,
    cloud_dir: &str,
) -> Result<Vec<CloudEntry>, String> {
    let base = if cloud_dir.trim().is_empty() {
        "/".to_string()
    } else {
        cloud_dir.trim_end_matches('/').to_string()
    };
    let mut stack = vec![(root_cid.to_string(), base)];
    let mut all_files = Vec::new();
    let mut batch = Vec::new();
    let now = now_ms();

    while let Some((cid, dir_path)) = stack.pop() {
        let objects = state
            .driver
            .list(&cid)
            .await
            .map_err(|e| format!("list cid={cid} failed: {e}"))?;
        for obj in objects {
            let full_path = if dir_path == "/" || dir_path.is_empty() {
                format!("/{}", obj.name)
            } else {
                format!("{dir_path}/{}", obj.name)
            };
            let entry = CloudEntry {
                file_id: obj.id.clone(),
                parent_id: obj.parent_id.clone(),
                name: obj.name,
                path: full_path.clone(),
                is_dir: obj.is_dir,
                size: obj.size,
                sha1: obj.sha1,
                pick_code: obj.pick_code,
                updated_at: if obj.updated_at > 0 { obj.updated_at } else { now },
            };
            if entry.is_dir {
                stack.push((entry.file_id.clone(), full_path));
            } else {
                all_files.push(entry.clone());
            }
            batch.push(entry);
            if batch.len() >= 200 {
                let _ = state.catalog_db.upsert_batch(&batch);
                batch.clear();
            }
        }
    }
    if !batch.is_empty() {
        let _ = state.catalog_db.upsert_batch(&batch);
    }
    Ok(all_files)
}

fn has_allowed_ext(name: &str, exts: &HashSet<String>) -> bool {
    Path::new(name)
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| exts.contains(&e.to_ascii_lowercase()))
        .unwrap_or(false)
}

fn replace_ext_with_strm(rel: &str) -> String {
    let p = Path::new(rel);
    let mut out = p.with_extension("strm").to_string_lossy().replace('\\', "/");
    if out.is_empty() {
        out = format!("{rel}.strm");
    }
    out
}

async fn write_strm_if_changed(path: &Path, url: &str) -> Result<(), String> {
    let content = format!("{url}\n");
    if let Ok(existing) = tokio::fs::read_to_string(path).await
        && existing == content
    {
        return Ok(());
    }
    let tmp = path.with_extension(format!("strm.tmp.{}", uuid::Uuid::new_v4()));
    tokio::fs::write(&tmp, content.as_bytes())
        .await
        .map_err(|e| format!("write {} failed: {e}", tmp.display()))?;
    tokio::fs::rename(&tmp, path)
        .await
        .map_err(|e| format!("rename {} failed: {e}", path.display()))?;
    Ok(())
}

async fn prune_stale_strm_files(
    output_dir: &Path,
    expected: &HashSet<String>,
    guard_ratio: f64,
) -> Result<u64, String> {
    let existing = collect_strm_files(output_dir, output_dir).await?;
    if existing.is_empty() {
        return Ok(0);
    }
    let stale: Vec<PathBuf> = existing
        .iter()
        .filter(|(rel, _)| !expected.contains(rel))
        .map(|(_, full)| full.clone())
        .collect();
    if stale.is_empty() {
        return Ok(0);
    }
    let ratio = stale.len() as f64 / existing.len() as f64;
    let limit = guard_ratio.clamp(0.01, 1.0);
    if existing.len() >= 5 && ratio > limit {
        return Err(format!(
            "delete guard triggered: {} stale / {} total ({:.1}%) exceeds limit {:.1}%",
            stale.len(),
            existing.len(),
            ratio * 100.0,
            limit * 100.0
        ));
    }
    let mut deleted = 0u64;
    for path in stale {
        if tokio::fs::remove_file(&path).await.is_ok() {
            deleted += 1;
        }
    }
    Ok(deleted)
}

async fn collect_strm_files(base: &Path, cur: &Path) -> Result<Vec<(String, PathBuf)>, String> {
    let mut out = Vec::new();
    let mut stack = vec![cur.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let mut rd = tokio::fs::read_dir(&dir)
            .await
            .map_err(|e| format!("read_dir {} failed: {e}", dir.display()))?;
        while let Ok(Some(entry)) = rd.next_entry().await {
            let path = entry.path();
            let Ok(ft) = entry.file_type().await else {
                continue;
            };
            if ft.is_dir() {
                stack.push(path);
            } else if ft.is_file()
                && path.extension().and_then(|e| e.to_str()) == Some("strm")
                && let Ok(rel) = path.strip_prefix(base)
            {
                out.push((rel.to_string_lossy().replace('\\', "/"), path));
            }
        }
    }
    Ok(out)
}
