//! Bulk `.strm` generator (`cache`, `api`, and `db` modes) with `jump_dirs`,
//! `skip_existing_strm`, `download_subtitles`, and `delete_guard_ratio`.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::Instant;

use crawler_process_plugin_sdk::{LibraryRefreshAction, PluginAction};
use serde::Deserialize;

use super::fast_strm::crawl_fast_two_stage;
use super::tree_sync::crawl_via_export_tree;
use super::{AppState, build_strm_path_url, build_strm_url, ensure_within_allowed_dirs, now_ms};
use crate::config::{
    StrmConfig, StrmMappingRule, map_cloud_path_to_rel, resolve_mapping_output_dir,
};
use crate::store::{CloudEntry, StrmTaskRecord};

#[derive(Clone, Debug, Deserialize)]
pub struct BulkStrmRequest {
    /// `"cache"` (DB-first, fetches missing/expired dirs), `"api"` (force refresh), or `"db"` (offline).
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
    #[serde(default)]
    pub keep_cloud_prefix: bool,
    #[serde(default)]
    pub jump_dirs: Option<Vec<String>>,
    #[serde(default)]
    pub download_subtitles: Option<bool>,
    #[serde(default)]
    pub skip_existing_strm: Option<bool>,
}

/// Resolve a `StrmMappingRule` to its local output path and build a `BulkStrmRequest`.
async fn build_mapping_request(
    state: &AppState,
    rule: StrmMappingRule,
    mode_override: Option<String>,
) -> Result<BulkStrmRequest, String> {
    let roots = state.library_roots.read().await.clone();
    let output_dir = resolve_mapping_output_dir(&rule, &roots)?;
    let mode = mode_override
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| {
            if rule.mode.trim().is_empty() {
                "cache".into()
            } else {
                rule.mode.clone()
            }
        });
    Ok(BulkStrmRequest {
        mode,
        cloud_cid: if rule.cloud_cid.trim().is_empty() {
            "0".into()
        } else {
            rule.cloud_cid
        },
        cloud_dir: rule.cloud_dir,
        output_dir: output_dir.to_string_lossy().to_string(),
        library_id: (!rule.library_id.trim().is_empty()).then_some(rule.library_id),
        root_id: (!rule.root_id.trim().is_empty()).then_some(rule.root_id),
        prune_stale: rule.prune_stale,
        keep_cloud_prefix: rule.keep_cloud_prefix,
        jump_dirs: (!rule.jump_dirs.is_empty()).then_some(rule.jump_dirs),
        download_subtitles: Some(rule.download_subtitles),
        skip_existing_strm: Some(rule.skip_existing_strm),
    })
}

/// Resolve a `StrmMappingRule` to its local output path and execute a bulk `.strm` sync synchronously.
pub async fn run_strm_mapping(
    state: AppState,
    rule: StrmMappingRule,
    mode_override: Option<String>,
) -> Result<StrmTaskRecord, String> {
    let req = build_mapping_request(&state, rule, mode_override).await?;
    run_bulk_strm(state, req).await
}

/// Resolve a `StrmMappingRule`, persist a `running` task, and spawn the sync in the background.
pub async fn spawn_strm_mapping(
    state: AppState,
    rule: StrmMappingRule,
    mode_override: Option<String>,
) -> Result<StrmTaskRecord, String> {
    let req = build_mapping_request(&state, rule, mode_override).await?;
    spawn_bulk_strm(state, req).await
}

fn default_mode() -> String {
    "cache".into()
}
fn default_root_cid() -> String {
    "0".into()
}
fn default_cloud_dir() -> String {
    "/".into()
}

fn prepare_bulk_strm(
    state: &AppState,
    req: &BulkStrmRequest,
) -> Result<(StrmTaskRecord, PathBuf), String> {
    let allowed = state.allowed_writable_dirs();
    let output_dir = ensure_within_allowed_dirs(Path::new(req.output_dir.trim()), &allowed)?;
    std::fs::create_dir_all(&output_dir)
        .map_err(|e| format!("创建输出目录 {} 失败: {e}", output_dir.display()))?;

    let task_id = uuid::Uuid::new_v4().to_string();
    let now = now_ms();
    let task = StrmTaskRecord {
        id: task_id,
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
    state
        .state_db
        .upsert_strm_task(&task)
        .map_err(|e| e.to_string())?;
    Ok((task, output_dir))
}

/// Validate output dir, persist a `running` task, and execute in a detached background task.
pub async fn spawn_bulk_strm(
    state: AppState,
    req: BulkStrmRequest,
) -> Result<StrmTaskRecord, String> {
    let (task, output_dir) = prepare_bulk_strm(&state, &req)?;
    let ret = task.clone();
    let state_bg = state.clone();
    tokio::spawn(async move {
        if let Err(error) = execute_and_finalize_bulk_strm(state_bg, req, output_dir, task).await {
            tracing::error!(%error, "批量生成 STRM 后台任务未成功");
        }
    });
    Ok(ret)
}

pub async fn run_bulk_strm(
    state: AppState,
    req: BulkStrmRequest,
) -> Result<StrmTaskRecord, String> {
    let (task, output_dir) = prepare_bulk_strm(&state, &req)?;
    execute_and_finalize_bulk_strm(state, req, output_dir, task).await
}

async fn execute_and_finalize_bulk_strm(
    state: AppState,
    req: BulkStrmRequest,
    output_dir: PathBuf,
    mut task: StrmTaskRecord,
) -> Result<StrmTaskRecord, String> {
    let started = Instant::now();
    tracing::info!(
        task_id = %task.id,
        mode = %task.mode,
        cloud_dir = %task.cloud_dir,
        output_dir = %task.output_dir,
        "开始批量生成 STRM 任务"
    );

    let _guard = state.track_job();
    match execute_bulk_strm(&state, &req, &output_dir, &mut task).await {
        Ok((sub_count, skipped)) => {
            task.status = "completed".into();
            task.updated_at = now_ms();
            state
                .state_db
                .upsert_strm_task(&task)
                .map_err(|e| e.to_string())?;
            tracing::info!(
                task_id = %task.id,
                mode = %task.mode,
                cloud_dir = %task.cloud_dir,
                total = task.total_files,
                written = task.written_files,
                skipped = skipped,
                deleted = task.deleted_files,
                subtitles = sub_count,
                elapsed_ms = started.elapsed().as_millis() as u64,
                "批量生成 STRM 任务完成"
            );
            Ok(task)
        }
        Err(err) => {
            task.status = "failed".into();
            task.error = Some(err.clone());
            task.updated_at = now_ms();
            if let Err(error) = state.state_db.upsert_strm_task(&task) {
                tracing::error!(task_id=%task.id, %error, "无法保存 STRM 任务失败状态");
            }
            tracing::error!(
                task_id = %task.id,
                mode = %task.mode,
                cloud_dir = %task.cloud_dir,
                elapsed_ms = started.elapsed().as_millis() as u64,
                error = %err,
                "批量生成 STRM 任务失败"
            );
            Err(err)
        }
    }
}

async fn execute_bulk_strm(
    state: &AppState,
    req: &BulkStrmRequest,
    output_dir: &Path,
    task: &mut StrmTaskRecord,
) -> Result<(u64, u64), String> {
    let cfg = state.config.read().await.clone();
    let jump_dirs: Vec<String> = req
        .jump_dirs
        .clone()
        .unwrap_or_else(|| cfg.strm.jump_dirs.clone())
        .into_iter()
        .map(|s| s.trim().trim_matches('/').to_ascii_lowercase())
        .filter(|s| !s.is_empty())
        .collect();
    let skip_existing = req
        .skip_existing_strm
        .unwrap_or(cfg.strm.skip_existing_strm);
    let download_subs = req
        .download_subtitles
        .unwrap_or(cfg.strm.download_subtitles);

    let entries = discover_entries(state, req, &jump_dirs, cfg.strm.dir_cache_ttl_secs).await?;
    let Generated {
        expected_rel_paths,
        mut refresh_abs_paths,
        skipped,
    } = generate_files(state, req, output_dir, task, &cfg.strm, &jump_dirs, entries).await?;

    if req.prune_stale {
        let prune_root = resolve_prune_root(output_dir, &req.cloud_dir, req.keep_cloud_prefix);
        let deleted_paths = prune_stale_strm_files(
            output_dir,
            &prune_root,
            &expected_rel_paths,
            cfg.strm.delete_guard_ratio,
        )
        .await?;
        task.deleted_files = deleted_paths.len() as u64;
        if task.deleted_files > 0 {
            tracing::info!(
                task_id = %task.id,
                prune_root = %prune_root.display(),
                deleted = task.deleted_files,
                "已清理失效的本地 STRM 文件"
            );
        }
        for p in deleted_paths {
            refresh_abs_paths.push(p.to_string_lossy().to_string());
        }
    }

    let mut subs_downloaded = 0u64;
    if download_subs {
        subs_downloaded = download_companion_subtitles(
            state,
            &req.cloud_dir,
            output_dir,
            &cfg.strm.subtitle_exts,
            &jump_dirs,
            skip_existing,
            req.keep_cloud_prefix,
        )
        .await;
    }

    if !refresh_abs_paths.is_empty() {
        let count = refresh_abs_paths.len();
        state
            .action_hub
            .try_enqueue(PluginAction::LibraryRefresh(LibraryRefreshAction {
                action_id: format!("refresh:{}", task.id),
                library_id: None,
                root_id: None,
                relative_paths: Vec::new(),
                paths: refresh_abs_paths,
            }))?;
        tracing::info!(task_id = %task.id, count = count, "已通知宿主刷新受影响的媒体路径");
    }
    Ok((subs_downloaded, skipped))
}

async fn discover_entries(
    state: &AppState,
    req: &BulkStrmRequest,
    jump_dirs: &[String],
    ttl_secs: u64,
) -> Result<Vec<CloudEntry>, String> {
    match req.mode.trim().to_ascii_lowercase().as_str() {
        "fast" => crawl_fast_two_stage(state, &req.cloud_cid, &req.cloud_dir).await,
        "tree" => crawl_via_export_tree(state, &req.cloud_cid, &req.cloud_dir).await,
        "db" => state
            .catalog_db
            .list_under_prefix(&req.cloud_dir)
            .map_err(|e| format!("catalog_db query failed: {e}")),
        mode => {
            crawl_via_dir_cache(
                state,
                &req.cloud_cid,
                &req.cloud_dir,
                mode == "api",
                ttl_secs,
                jump_dirs,
            )
            .await
        }
    }
}

struct Generated {
    expected_rel_paths: HashSet<String>,
    refresh_abs_paths: Vec<String>,
    skipped: u64,
}

async fn generate_files(
    state: &AppState,
    req: &BulkStrmRequest,
    output_dir: &Path,
    task: &mut StrmTaskRecord,
    strm: &StrmConfig,
    jump_dirs: &[String],
    entries: Vec<CloudEntry>,
) -> Result<Generated, String> {
    let skip_existing = req.skip_existing_strm.unwrap_or(strm.skip_existing_strm);
    let media_exts: HashSet<String> = strm
        .media_exts
        .iter()
        .map(|s| s.trim_start_matches('.').to_ascii_lowercase())
        .collect();
    let mut expected_rel_paths = HashSet::new();
    let mut refresh_abs_paths = Vec::new();
    let mut written = 0u64;
    let mut skipped = 0u64;
    let mut total = 0u64;

    for entry in entries {
        if entry.is_dir {
            continue;
        }
        let has_pick_code = !entry.pick_code.trim().is_empty();
        if !has_pick_code && !req.mode.trim().eq_ignore_ascii_case("tree") {
            continue;
        }
        if should_skip_path(&entry.path, jump_dirs) {
            continue;
        }
        if !has_allowed_ext(&entry.name, &media_exts) {
            continue;
        }
        total += 1;
        let rel = map_cloud_path_to_rel(&entry.path, &req.cloud_dir, req.keep_cloud_prefix);
        if rel.is_empty() {
            continue;
        }
        let strm_rel = replace_ext_with_strm(&rel);
        let target_path = output_dir.join(&strm_rel);
        expected_rel_paths.insert(strm_rel.clone());
        if skip_existing && target_path.exists() {
            skipped += 1;
        } else {
            if let Some(parent) = target_path.parent() {
                tokio::fs::create_dir_all(parent)
                    .await
                    .map_err(|e| format!("创建目录 {} 失败: {e}", parent.display()))?;
            }
            let url = if has_pick_code {
                build_strm_url(
                    &strm.public_base_url,
                    &state.env.plugin_id,
                    &strm.sign_secret,
                    &entry.pick_code,
                )
            } else {
                build_strm_path_url(
                    &strm.public_base_url,
                    &state.env.plugin_id,
                    &strm.sign_secret,
                    &entry.path,
                )
            };
            if write_strm_if_changed(&target_path, &url).await? {
                refresh_abs_paths.push(target_path.to_string_lossy().to_string());
                written += 1;
            } else {
                skipped += 1;
            }
        }
        if total.is_multiple_of(2000) {
            task.total_files = total;
            task.written_files = written;
            task.updated_at = now_ms();
            state
                .state_db
                .upsert_strm_task(task)
                .map_err(|e| e.to_string())?;
            tracing::info!(
                task_id = %task.id,
                processed = total,
                written = written,
                skipped = skipped,
                "正在批量生成 STRM 文件"
            );
        }
    }

    task.total_files = total;
    task.written_files = written;

    Ok(Generated {
        expected_rel_paths,
        refresh_abs_paths,
        skipped,
    })
}

async fn crawl_via_dir_cache(
    state: &AppState,
    root_cid: &str,
    cloud_dir: &str,
    force: bool,
    ttl_secs: u64,
    jump_dirs: &[String],
) -> Result<Vec<CloudEntry>, String> {
    let base = {
        let trimmed = cloud_dir.trim().trim_end_matches('/');
        if trimmed.is_empty() {
            "/".to_string()
        } else {
            trimmed.to_string()
        }
    };
    let mut stack = vec![(root_cid.to_string(), base)];
    let mut all_files = Vec::new();

    while let Some((cid, dir_path)) = stack.pop() {
        if should_skip_path(&dir_path, jump_dirs) {
            continue;
        }
        let listing = state
            .dir_cache
            .list_dir(
                &state.driver,
                &state.catalog_db,
                &cid,
                &dir_path,
                force,
                ttl_secs,
            )
            .await
            .map_err(|e| format!("list cid={cid} failed: {e}"))?;
        for entry in listing.items {
            if should_skip_path(&entry.path, jump_dirs) {
                continue;
            }
            if entry.is_dir {
                stack.push((entry.file_id.clone(), entry.path.clone()));
            } else {
                all_files.push(entry);
            }
        }
    }
    Ok(all_files)
}

async fn download_companion_subtitles(
    state: &AppState,
    cloud_dir: &str,
    output_dir: &Path,
    subtitle_exts: &[String],
    jump_dirs: &[String],
    skip_existing: bool,
    keep_cloud_prefix: bool,
) -> u64 {
    let subs = match state
        .catalog_db
        .list_matching_exts_under_prefix(cloud_dir, subtitle_exts)
    {
        Ok(list) => list,
        Err(err) => {
            tracing::warn!(error = %err, "查询本地目录缓存字幕记录失败");
            return 0;
        }
    };
    let mut downloaded = 0u64;
    for sub in subs {
        if sub.pick_code.trim().is_empty() || should_skip_path(&sub.path, jump_dirs) {
            continue;
        }
        let rel = map_cloud_path_to_rel(&sub.path, cloud_dir, keep_cloud_prefix);
        if rel.is_empty() {
            continue;
        }
        let dest = output_dir.join(rel);
        if skip_existing && dest.exists() {
            continue;
        }
        match state.driver.download_to_file(&sub.pick_code, &dest).await {
            Ok(_) => downloaded += 1,
            Err(err) => {
                tracing::warn!(path = %sub.path, error = %err, "字幕下载失败");
            }
        }
    }
    downloaded
}

pub fn should_skip_path(path: &str, jump_dirs: &[String]) -> bool {
    if jump_dirs.is_empty() {
        return false;
    }
    let norm = path.trim().trim_matches('/').to_ascii_lowercase();
    if norm.is_empty() {
        return false;
    }
    for rule in jump_dirs {
        if norm == *rule || norm.starts_with(&format!("{rule}/")) {
            return true;
        }
        if !rule.contains('/') && norm.split('/').any(|seg| seg == rule) {
            return true;
        }
    }
    false
}

pub(crate) fn has_allowed_ext(name: &str, exts: &HashSet<String>) -> bool {
    Path::new(name)
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| exts.contains(&e.to_ascii_lowercase()))
        .unwrap_or(false)
}

pub(crate) fn replace_ext_with_strm(rel: &str) -> String {
    let p = Path::new(rel);
    let mut out = p
        .with_extension("strm")
        .to_string_lossy()
        .replace('\\', "/");
    if out.is_empty() {
        out = format!("{rel}.strm");
    }
    out
}

pub(crate) async fn write_strm_if_changed(path: &Path, url: &str) -> Result<bool, String> {
    let content = format!("{url}\n");
    if let Ok(existing) = tokio::fs::read_to_string(path).await
        && existing == content
    {
        return Ok(false);
    }
    let tmp = path.with_extension(format!("strm.tmp.{}", uuid::Uuid::new_v4()));
    tokio::fs::write(&tmp, content.as_bytes())
        .await
        .map_err(|e| format!("write {} failed: {e}", tmp.display()))?;
    if let Err(e) = tokio::fs::rename(&tmp, path).await {
        let _ = tokio::fs::remove_file(&tmp).await;
        return Err(format!("rename {} failed: {e}", path.display()));
    }
    Ok(true)
}

pub(crate) fn resolve_prune_root(
    output_dir: &Path,
    cloud_dir: &str,
    keep_cloud_prefix: bool,
) -> PathBuf {
    if !keep_cloud_prefix {
        return output_dir.to_path_buf();
    }
    let clean = cloud_dir.trim().trim_matches('/');
    if clean.is_empty() {
        output_dir.to_path_buf()
    } else {
        output_dir.join(clean)
    }
}

async fn prune_stale_strm_files(
    output_dir: &Path,
    prune_root: &Path,
    expected: &HashSet<String>,
    guard_ratio: f64,
) -> Result<Vec<PathBuf>, String> {
    if !prune_root.exists() {
        return Ok(Vec::new());
    }
    let existing = collect_strm_files(output_dir, prune_root).await?;
    if existing.is_empty() {
        return Ok(Vec::new());
    }
    let stale: Vec<PathBuf> = existing
        .iter()
        .filter(|(rel, _)| !expected.contains(rel))
        .map(|(_, full)| full.clone())
        .collect();
    if stale.is_empty() {
        return Ok(Vec::new());
    }
    let ratio = stale.len() as f64 / existing.len() as f64;
    let limit = guard_ratio.clamp(0.01, 1.0);
    if existing.len() >= 5 && ratio > limit {
        return Err(format!(
            "触发防误删保护：失效 {} / 共 {} ({:.1}%)，超过阈值 {:.1}%",
            stale.len(),
            existing.len(),
            ratio * 100.0,
            limit * 100.0
        ));
    }
    let mut deleted = Vec::new();
    for path in stale {
        if tokio::fs::remove_file(&path).await.is_ok() {
            deleted.push(path);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn should_skip_path_matches_segment_and_prefix() {
        let rules = vec!["temp".to_string(), "movies/trailers".to_string()];
        assert!(should_skip_path("/Movies/temp/clip.mkv", &rules));
        assert!(should_skip_path("/Movies/Trailers/t1.mkv", &rules));
        assert!(!should_skip_path("/Movies/Dune/Dune.mkv", &rules));
    }

    #[tokio::test]
    async fn prune_stale_scopes_to_cloud_prefix_and_preserves_siblings() {
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("strm");
        let media_dir = out.join("disk/media");
        let sibling_dir = out.join("test");
        std::fs::create_dir_all(&media_dir).unwrap();
        std::fs::create_dir_all(&sibling_dir).unwrap();

        let keep_media = media_dir.join("keep.strm");
        let stale_media = media_dir.join("old.strm");
        let sibling_keep = sibling_dir.join("keep.strm");
        std::fs::write(&keep_media, "http://example/keep\n").unwrap();
        std::fs::write(&stale_media, "http://example/old\n").unwrap();
        std::fs::write(&sibling_keep, "http://example/test\n").unwrap();

        let prune_root = resolve_prune_root(&out, "/disk/media", true);
        let mut expected = HashSet::new();
        expected.insert("disk/media/keep.strm".to_string());

        let deleted = prune_stale_strm_files(&out, &prune_root, &expected, 1.0)
            .await
            .unwrap();
        assert_eq!(deleted, vec![stale_media.clone()]);
        assert!(keep_media.exists());
        assert!(!stale_media.exists());
        assert!(
            sibling_keep.exists(),
            "sibling directory outside cloud_dir must never be pruned"
        );
    }
}
