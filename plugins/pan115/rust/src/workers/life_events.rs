//! 115 life-events polling worker keeping `pan115_catalog.db` and `.strm` files in sync
//! incrementally, pushing path-based `library_refresh` actions to the host for immediate ingest.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::time::Duration;

use crawler_process_plugin_sdk::{LibraryRefreshAction, PluginAction};
use serde::Serialize;

use super::bulk_strm::{
    has_allowed_ext, replace_ext_with_strm, run_strm_mapping, should_skip_path,
    write_strm_if_changed,
};
use super::{AppState, build_strm_url, ensure_within_allowed_dirs, now_ms};
use crate::config::{
    Pan115Config, StrmMappingRule, cloud_path_in_dir, map_cloud_path_to_rel,
    resolve_mapping_output_dir,
};
use crate::driver::cookie::life_events::{
    LIFE_EVENT_COPY_FILE, LIFE_EVENT_COPY_FOLDER, LIFE_EVENT_DELETE_FILE, LIFE_EVENT_FILE_RENAME,
    LIFE_EVENT_FOLDER_RENAME, LIFE_EVENT_MOVE_FILE, LIFE_EVENT_NEW_FOLDER,
    LIFE_EVENT_RECEIVE_FILES, LIFE_EVENT_UPLOAD_FILE,
};
use crate::store::{CloudEntry, LifeEventItem};

const MAX_PAGES_PER_POLL: usize = 5;
const PAGE_LIMIT: usize = 64;

#[derive(Clone, Debug, Serialize)]
pub struct LifeEventsPollSummary {
    pub fetched: usize,
    pub inserted: usize,
    pub last_event_id: i64,
    pub triggered_strm_sync: bool,
}

pub async fn run_life_events_poll(state: &AppState) -> Result<LifeEventsPollSummary, String> {
    let cfg = state.config.read().await.clone();
    let app = cfg.life_events.app.clone();
    let (initial_cursor, _) = state
        .state_db
        .life_event_cursor()
        .map_err(|e| format!("failed to read life event cursor: {e}"))?;
    let mut offset = 0usize;
    let mut collected = Vec::new();
    let mut max_seen = initial_cursor;
    let now = now_ms();

    for _ in 0..MAX_PAGES_PER_POLL {
        let page = state
            .driver
            .fetch_life_event_page(&app, PAGE_LIMIT, offset)
            .await
            .map_err(|e| format!("fetch life events failed: {e}"))?;
        if page.events.is_empty() {
            break;
        }
        let mut hit_seen = false;
        for ev in page.events {
            if ev.id <= initial_cursor {
                hit_seen = true;
                continue;
            }
            if ev.id > max_seen {
                max_seen = ev.id;
            }
            collected.push(LifeEventItem {
                event_id: ev.id,
                event_type: ev.event_type,
                file_id: ev.file_id,
                parent_id: ev.parent_id,
                file_name: ev.file_name,
                pick_code: ev.pick_code,
                update_time: ev.update_time,
                raw_date: ev.date,
                synced_at: now,
            });
        }
        if hit_seen || !page.has_more {
            break;
        }
        offset = page.next_offset;
    }

    let inserted = state
        .state_db
        .insert_life_events(&collected)
        .map_err(|e| format!("insert life events failed: {e}"))?;
    let _ = state.state_db.prune_expired_history(now);
    state
        .state_db
        .save_life_event_cursor(max_seen, now)
        .map_err(|e| format!("save life event cursor failed: {e}"))?;

    // On initial seed (`initial_cursor == 0`), record events & advance cursor without mass-writing.
    if initial_cursor == 0 {
        return Ok(LifeEventsPollSummary {
            fetched: collected.len(),
            inserted,
            last_event_id: max_seen,
            triggered_strm_sync: false,
        });
    }

    let triggered_strm_sync =
        apply_incremental_events(state, &cfg, &collected, max_seen, now).await;

    Ok(LifeEventsPollSummary {
        fetched: collected.len(),
        inserted,
        last_event_id: max_seen,
        triggered_strm_sync,
    })
}

async fn apply_incremental_events(
    state: &AppState,
    cfg: &Pan115Config,
    collected: &[LifeEventItem],
    cursor: i64,
    now: i64,
) -> bool {
    let roots = state.library_roots.read().await.clone();
    let allowed = state.allowed_writable_dirs();
    let media_exts: HashSet<String> = cfg
        .strm
        .media_exts
        .iter()
        .map(|s| s.trim_start_matches('.').to_ascii_lowercase())
        .collect();
    let mut parent_cache: HashMap<String, String> = HashMap::new();
    let mut changed_paths: Vec<String> = Vec::new();
    let mut seen_changed: HashSet<String> = HashSet::new();
    let mut subtree_rule_ids: HashSet<String> = HashSet::new();

    let mut push_changed = |path: PathBuf| {
        let s = path.to_string_lossy().to_string();
        if seen_changed.insert(s.clone()) {
            changed_paths.push(s);
        }
    };

    // Process oldest-first so NEW_FOLDER precedes UPLOAD_FILE within the same poll batch.
    for item in collected.iter().rev() {
        match item.event_type {
            LIFE_EVENT_NEW_FOLDER => {
                // 115 behavior/detail emits parent_id="0" for type 17 even for nested folders.
                // Resolve the folder's real ancestor chain remotely; never insert a bogus root row.
                if let Some((full_path, real_parent_id)) =
                    resolve_folder_path_remotely(state, &item.file_id, &mut parent_cache).await
                {
                    parent_cache.insert(item.file_id.clone(), full_path);
                    if !real_parent_id.is_empty() {
                        let _ = state.catalog_db.invalidate_dir(&real_parent_id);
                    }
                }
            }
            LIFE_EVENT_DELETE_FILE => {
                let existing = state.catalog_db.get_by_id(&item.file_id).ok().flatten();
                let deleted_path = match existing {
                    Some(entry) if entry.path.starts_with('/') => Some(entry.path),
                    _ => resolve_parent_path(state, &item.parent_id, &mut parent_cache)
                        .await
                        .map(|p| join_cloud_path(&p, &item.file_name)),
                };
                let _ = state.catalog_db.delete_by_id(&item.file_id);
                let _ = state.catalog_db.invalidate_dir(&item.parent_id);
                if let Some(cloud_path) = deleted_path
                    && let Some(removed) =
                        remove_local_strm_for_cloud(cfg, &roots, &allowed, &media_exts, &cloud_path)
                            .await
                {
                    push_changed(removed);
                }
            }
            LIFE_EVENT_COPY_FOLDER | LIFE_EVENT_FOLDER_RENAME => {
                let resolved = if item.parent_id.trim().is_empty() || item.parent_id.trim() == "0" {
                    resolve_folder_path_remotely(state, &item.file_id, &mut parent_cache).await
                } else {
                    match resolve_parent_path(state, &item.parent_id, &mut parent_cache).await {
                        Some(parent_path) => {
                            let full = join_cloud_path(&parent_path, &item.file_name);
                            parent_cache.insert(item.file_id.clone(), full.clone());
                            let _ = state.catalog_db.upsert_batch(&[CloudEntry {
                                file_id: item.file_id.clone(),
                                parent_id: item.parent_id.clone(),
                                name: item.file_name.clone(),
                                path: full.clone(),
                                is_dir: true,
                                size: 0,
                                sha1: String::new(),
                                pick_code: String::new(),
                                updated_at: item.update_time,
                            }]);
                            Some((full, item.parent_id.clone()))
                        }
                        None => None,
                    }
                };
                let Some((full_path, real_parent_id)) = resolved else {
                    continue;
                };
                let _ = state.catalog_db.invalidate_dir(&real_parent_id);
                if let Some(rule) = best_life_event_rule(cfg, &full_path) {
                    subtree_rule_ids.insert(rule.id.clone());
                }
            }
            LIFE_EVENT_UPLOAD_FILE
            | LIFE_EVENT_RECEIVE_FILES
            | LIFE_EVENT_COPY_FILE
            | LIFE_EVENT_MOVE_FILE
            | LIFE_EVENT_FILE_RENAME => {
                let prev = state.catalog_db.get_by_id(&item.file_id).ok().flatten();
                let Some(parent_path) =
                    resolve_parent_path(state, &item.parent_id, &mut parent_cache).await
                else {
                    tracing::warn!(
                        event_id = item.event_id,
                        parent_id = %item.parent_id,
                        file_name = %item.file_name,
                        "unable to resolve parent folder path for life event"
                    );
                    continue;
                };
                let full_path = join_cloud_path(&parent_path, &item.file_name);
                let is_dir = prev.as_ref().is_some_and(|e| e.is_dir);
                let existing_size = prev.as_ref().map(|e| e.size).unwrap_or(0);
                let _ = state.catalog_db.upsert_batch(&[CloudEntry {
                    file_id: item.file_id.clone(),
                    parent_id: item.parent_id.clone(),
                    name: item.file_name.clone(),
                    path: full_path.clone(),
                    is_dir,
                    size: existing_size,
                    sha1: String::new(),
                    pick_code: item.pick_code.clone(),
                    updated_at: item.update_time,
                }]);
                let _ = state.catalog_db.invalidate_dir(&item.parent_id);
                if let Some(old_entry) = prev
                    && old_entry.path != full_path
                    && !old_entry.is_dir
                    && let Some(removed) = remove_local_strm_for_cloud(
                        cfg,
                        &roots,
                        &allowed,
                        &media_exts,
                        &old_entry.path,
                    )
                    .await
                {
                    push_changed(removed);
                }
                if is_dir {
                    if let Some(rule) = best_life_event_rule(cfg, &full_path) {
                        subtree_rule_ids.insert(rule.id.clone());
                    }
                    continue;
                }
                if let Some(written) = write_local_strm_for_cloud(
                    state,
                    cfg,
                    &roots,
                    &allowed,
                    &media_exts,
                    &full_path,
                    &item.file_name,
                    &item.pick_code,
                )
                .await
                {
                    push_changed(written);
                }
            }
            _ => {}
        }
    }

    if !changed_paths.is_empty() {
        state.enqueue_action(PluginAction::LibraryRefresh(LibraryRefreshAction {
            action_id: format!("life-refresh:{cursor}:{now}"),
            library_id: None,
            root_id: None,
            relative_paths: Vec::new(),
            paths: changed_paths.clone(),
        }));
    }

    let triggered = !changed_paths.is_empty() || !subtree_rule_ids.is_empty();
    for rule in cfg
        .strm_mappings
        .iter()
        .filter(|r| subtree_rule_ids.contains(&r.id))
        .cloned()
    {
        let state_bg = state.clone();
        let rule_id = rule.id.clone();
        tokio::spawn(async move {
            if let Err(err) = run_strm_mapping(state_bg, rule, Some("cache".into())).await {
                tracing::warn!(rule_id = %rule_id, error = %err, "life-event subtree strm sync failed");
            }
        });
    }
    triggered
}

async fn resolve_folder_path_remotely(
    state: &AppState,
    folder_id: &str,
    cache: &mut HashMap<String, String>,
) -> Option<(String, String)> {
    let fid = folder_id.trim();
    if fid.is_empty() || fid == "0" {
        return None;
    }
    match state.driver.resolve_folder_ancestors(fid).await {
        Ok(ancestors) if !ancestors.is_empty() => {
            // Do NOT touch `dir_sync_state`: ancestor lookup is not a full directory listing.
            let _ = state.catalog_db.upsert_batch(&ancestors);
            for anc in &ancestors {
                cache.insert(anc.file_id.clone(), anc.path.clone());
            }
            ancestors
                .iter()
                .find(|a| a.file_id == fid)
                .map(|a| (a.path.clone(), a.parent_id.clone()))
        }
        Ok(_) => None,
        Err(err) => {
            tracing::warn!(folder_id = %fid, error = %err, "remote folder ancestor lookup failed");
            None
        }
    }
}

async fn resolve_parent_path(
    state: &AppState,
    parent_id: &str,
    cache: &mut HashMap<String, String>,
) -> Option<String> {
    let pid = parent_id.trim();
    if pid.is_empty() || pid == "0" {
        return Some("/".into());
    }
    if let Some(cached) = cache.get(pid) {
        return Some(cached.clone());
    }
    if let Ok(Some(entry)) = state.catalog_db.get_by_id(pid)
        && entry.path.starts_with('/')
        && !entry.path.is_empty()
    {
        cache.insert(pid.to_string(), entry.path.clone());
        return Some(entry.path);
    }
    match state.driver.resolve_folder_ancestors(pid).await {
        Ok(ancestors) if !ancestors.is_empty() => {
            // Do NOT touch `dir_sync_state`: ancestor lookup is not a full directory listing.
            let _ = state.catalog_db.upsert_batch(&ancestors);
            for anc in &ancestors {
                cache.insert(anc.file_id.clone(), anc.path.clone());
            }
            cache.get(pid).cloned()
        }
        Ok(_) => None,
        Err(err) => {
            tracing::warn!(parent_id = %pid, error = %err, "remote parent folder lookup failed");
            None
        }
    }
}

fn join_cloud_path(parent_path: &str, name: &str) -> String {
    let trimmed = parent_path.trim().trim_end_matches('/');
    if trimmed.is_empty() || trimmed == "/" {
        format!("/{}", name.trim_start_matches('/'))
    } else {
        format!("{trimmed}/{}", name.trim_start_matches('/'))
    }
}

fn best_life_event_rule<'a>(cfg: &'a Pan115Config, cloud_path: &str) -> Option<&'a StrmMappingRule> {
    cfg.strm_mappings
        .iter()
        .filter(|r| r.enabled && r.life_event_sync && cloud_path_in_dir(cloud_path, &r.cloud_dir))
        .max_by_key(|r| r.cloud_dir.trim_matches('/').len())
}

fn normalized_jump_dirs(cfg: &Pan115Config, rule: &StrmMappingRule) -> Vec<String> {
    let src = if !rule.jump_dirs.is_empty() {
        &rule.jump_dirs
    } else {
        &cfg.strm.jump_dirs
    };
    src.iter()
        .map(|s| s.trim().trim_matches('/').to_ascii_lowercase())
        .filter(|s| !s.is_empty())
        .collect()
}

fn compute_strm_target(
    roots: &[crawler_process_plugin_sdk::LibraryRoots],
    allowed: &[PathBuf],
    rule: &StrmMappingRule,
    cloud_path: &str,
) -> Option<PathBuf> {
    let base_out = resolve_mapping_output_dir(rule, roots).ok()?;
    let safe_out = ensure_within_allowed_dirs(&base_out, allowed).ok()?;
    let rel = map_cloud_path_to_rel(cloud_path, &rule.cloud_dir, rule.keep_cloud_prefix);
    if rel.is_empty() {
        return None;
    }
    let strm_rel = replace_ext_with_strm(&rel);
    ensure_within_allowed_dirs(&safe_out.join(strm_rel), allowed).ok()
}

#[allow(clippy::too_many_arguments)]
async fn write_local_strm_for_cloud(
    state: &AppState,
    cfg: &Pan115Config,
    roots: &[crawler_process_plugin_sdk::LibraryRoots],
    allowed: &[PathBuf],
    media_exts: &HashSet<String>,
    cloud_path: &str,
    file_name: &str,
    pick_code: &str,
) -> Option<PathBuf> {
    if pick_code.trim().is_empty() || !has_allowed_ext(file_name, media_exts) {
        return None;
    }
    let rule = best_life_event_rule(cfg, cloud_path)?;
    let jump_dirs = normalized_jump_dirs(cfg, rule);
    if should_skip_path(cloud_path, &jump_dirs) {
        return None;
    }
    let target = compute_strm_target(roots, allowed, rule, cloud_path)?;
    if let Some(parent) = target.parent()
        && let Err(err) = tokio::fs::create_dir_all(parent).await
    {
        tracing::warn!(path = %parent.display(), error = %err, "failed to create strm parent dir");
        return None;
    }
    let url = build_strm_url(
        &cfg.strm.public_base_url,
        &state.env.plugin_id,
        &cfg.strm.sign_secret,
        pick_code,
    );
    match write_strm_if_changed(&target, &url).await {
        Ok(true) => Some(target),
        Ok(false) => None,
        Err(err) => {
            tracing::warn!(path = %target.display(), error = %err, "incremental strm write failed");
            None
        }
    }
}

pub(crate) async fn remove_local_strm_for_cloud(
    cfg: &Pan115Config,
    roots: &[crawler_process_plugin_sdk::LibraryRoots],
    allowed: &[PathBuf],
    media_exts: &HashSet<String>,
    cloud_path: &str,
) -> Option<PathBuf> {
    let file_name = cloud_path.rsplit('/').next().unwrap_or("");
    if !has_allowed_ext(file_name, media_exts) {
        return None;
    }
    let rule = best_life_event_rule(cfg, cloud_path)?;
    let target = compute_strm_target(roots, allowed, rule, cloud_path)?;
    if !target.exists() {
        return None;
    }
    match tokio::fs::remove_file(&target).await {
        Ok(()) => Some(target),
        Err(err) => {
            tracing::warn!(path = %target.display(), error = %err, "incremental strm delete failed");
            None
        }
    }
}

pub fn spawn_life_events_poller(state: AppState) {
    tokio::spawn(async move {
        loop {
            let cfg = state.config.read().await.clone();
            let interval = cfg.life_events.poll_interval_secs.max(30);
            tokio::time::sleep(Duration::from_secs(interval)).await;
            if !cfg.life_events.enabled {
                continue;
            }
            if !state.driver.capabilities().await.can_life_events {
                continue;
            }
            if let Err(err) = run_life_events_poll(&state).await {
                tracing::warn!(error = %err, "periodic life events poll failed");
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use axum::routing::get;
    use axum::{Json, Router};
    use crawler_process_plugin_sdk::{ListenTarget, PluginRuntimeEnv};
    use tokio::net::TcpListener;

    use super::*;
    use crate::driver::cookie::{CookieDriver, CookieEndpoints};
    use crate::driver::open_api::{OpenApiDriver, OpenApiEndpoints, OpenTokenState};

    async fn setup_mock_state(
        data_dir: &std::path::Path,
        strm_dir: &std::path::Path,
        events_slot: Arc<Mutex<serde_json::Value>>,
    ) -> AppState {
        let app = Router::new()
            .route(
                "/behavior/detail",
                get({
                    let slot = events_slot.clone();
                    move || {
                        let slot = slot.clone();
                        async move { Json(slot.lock().unwrap().clone()) }
                    }
                }),
            )
            .route(
                "/open/folder/get_info",
                get(|| async {
                    Json(serde_json::json!({
                        "state": true,
                        "data": {
                            "file_id": "season-1",
                            "file_name": "Season 1",
                            "file_category": "0",
                            "paths": [
                                { "file_id": "0", "file_name": "root" },
                                { "file_id": "disk", "file_name": "disk" },
                                { "file_id": "media", "file_name": "media" },
                                { "file_id": "china", "file_name": "china" },
                                { "file_id": "show-1", "file_name": "DemoShow" }
                            ]
                        }
                    }))
                }),
            );
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let base = format!("http://{addr}");
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let mut env = PluginRuntimeEnv {
            plugin_id: "cm.pan115".into(),
            version: "1.0.0".into(),
            generation: 1,
            listen: ListenTarget::Tcp("127.0.0.1:0".parse().unwrap()),
            data_dir: data_dir.to_path_buf(),
            writable_dirs: std::collections::BTreeMap::new(),
            library_roots: Vec::new(),
        };
        env.writable_dirs
            .insert("strm_output".into(), vec![strm_dir.to_path_buf()]);
        let state = AppState::init(env).await.unwrap();
        let mut cfg = state.config.read().await.clone();
        cfg.strm.public_base_url = "http://127.0.0.1:18765".into();
        cfg.strm_mappings.push(StrmMappingRule {
            id: "r1".into(),
            name: "All".into(),
            enabled: true,
            cloud_cid: "0".into(),
            cloud_dir: "/disk/media".into(),
            library_id: String::new(),
            root_id: String::new(),
            target_subdir: String::new(),
            output_dir: strm_dir.to_string_lossy().to_string(),
            keep_cloud_prefix: true,
            mode: "cache".into(),
            jump_dirs: Vec::new(),
            download_subtitles: false,
            skip_existing_strm: true,
            prune_stale: false,
            schedule_enabled: false,
            interval_minutes: 60,
            life_event_sync: true,
        });
        state.save_and_reload_config(cfg).await.unwrap();

        let client = reqwest::Client::new();
        let cookie = CookieDriver::with_endpoints(
            client.clone(),
            "UID=1; CID=2; SEID=3".into(),
            CookieEndpoints {
                webapi_base: base.clone(),
                proapi_base: base.clone(),
                life_base: base.clone(),
                passport_base: base.clone(),
                ..CookieEndpoints::default()
            },
        );
        let open = OpenApiDriver::with_endpoints(
            client,
            "123".into(),
            OpenTokenState {
                access_token: "tok".into(),
                refresh_token: "rt".into(),
                expires_at: chrono::Utc::now().timestamp() + 3600,
            },
            OpenApiEndpoints {
                passport_base: base.clone(),
                proapi_base: base,
                qrcode_base: String::new(),
            },
            None,
        );
        state
            .driver
            .set_drivers_for_test(Some(Arc::new(cookie)), Some(Arc::new(open)))
            .await;
        state
    }

    #[tokio::test]
    async fn uncached_parent_id_resolved_remotely_writes_strm_and_enqueues_path_refresh() {
        let tmp = tempfile::tempdir().unwrap();
        let data_dir = tmp.path().join("data");
        let strm_dir = tmp.path().join("strm");
        std::fs::create_dir_all(&strm_dir).unwrap();
        let slot = Arc::new(Mutex::new(serde_json::json!({
            "state": 1,
            "data": { "next_page": 0, "list": [] }
        })));
        let state = setup_mock_state(&data_dir, &strm_dir, slot.clone()).await;
        state.state_db.save_life_event_cursor(100, now_ms()).unwrap();

        *slot.lock().unwrap() = serde_json::json!({
            "state": 1,
            "data": {
                "next_page": 0,
                "list": [
                    {
                        "id": 200,
                        "type": 2,
                        "file_id": "ep-1",
                        "parent_id": "season-1",
                        "file_name": "DemoShow - S01E01.mp4",
                        "pick_code": "pc_ep1",
                        "update_time": 1700000001
                    }
                ]
            }
        });

        let summary = run_life_events_poll(&state).await.unwrap();
        assert_eq!(summary.inserted, 1);
        assert!(summary.triggered_strm_sync);
        let expected = std::fs::canonicalize(&strm_dir)
            .unwrap()
            .join("disk/media/china/DemoShow/Season 1/DemoShow - S01E01.strm");
        assert!(expected.exists(), "expected {}", expected.display());
        let actions = state.state_db.list_unacked_actions().unwrap();
        assert_eq!(actions.len(), 1);
        match &actions[0] {
            PluginAction::LibraryRefresh(a) => {
                assert!(a.library_id.is_none());
                assert!(a.paths.contains(&expected.to_string_lossy().to_string()));
            }
            other => panic!("unexpected action: {other:?}"),
        }

        // Delete event removes local .strm and enqueues path-based refresh.
        *slot.lock().unwrap() = serde_json::json!({
            "state": 1,
            "data": {
                "next_page": 0,
                "list": [
                    {
                        "id": 201,
                        "type": 22,
                        "file_id": "ep-1",
                        "parent_id": "season-1",
                        "file_name": "DemoShow - S01E01.mp4",
                        "pick_code": "",
                        "update_time": 1700000002
                    }
                ]
            }
        });
        let del_summary = run_life_events_poll(&state).await.unwrap();
        assert!(del_summary.triggered_strm_sync);
        assert!(!expected.exists());
        let actions = state.state_db.list_unacked_actions().unwrap();
        assert_eq!(actions.len(), 2);
    }

    #[tokio::test]
    async fn initial_zero_cursor_records_events_without_writing_strm() {
        let tmp = tempfile::tempdir().unwrap();
        let data_dir = tmp.path().join("data");
        let strm_dir = tmp.path().join("strm");
        std::fs::create_dir_all(&strm_dir).unwrap();
        let slot = Arc::new(Mutex::new(serde_json::json!({
            "state": 1,
            "data": {
                "next_page": 0,
                "list": [
                    {
                        "id": 500,
                        "type": 2,
                        "file_id": "old-ep",
                        "parent_id": "season-1",
                        "file_name": "Old - S01E01.mp4",
                        "pick_code": "pc_old",
                        "update_time": 1700000000
                    }
                ]
            }
        })));
        let state = setup_mock_state(&data_dir, &strm_dir, slot).await;
        let summary = run_life_events_poll(&state).await.unwrap();
        assert_eq!(summary.inserted, 1);
        assert_eq!(summary.last_event_id, 500);
        assert!(!summary.triggered_strm_sync);
        assert!(state.state_db.list_unacked_actions().unwrap().is_empty());
    }

    #[tokio::test]
    async fn new_folder_with_bogus_zero_parent_id_does_not_poison_path_lookup() {
        let tmp = tempfile::tempdir().unwrap();
        let data_dir = tmp.path().join("data");
        let strm_dir = tmp.path().join("strm");
        std::fs::create_dir_all(&strm_dir).unwrap();
        let slot = Arc::new(Mutex::new(serde_json::json!({
            "state": 1,
            "data": { "next_page": 0, "list": [] }
        })));
        let state = setup_mock_state(&data_dir, &strm_dir, slot.clone()).await;
        state.state_db.save_life_event_cursor(100, now_ms()).unwrap();

        // Real 115 behavior/detail returns newest-first AND sends parent_id="0" for type 17 NEW_FOLDER.
        *slot.lock().unwrap() = serde_json::json!({
            "state": 1,
            "data": {
                "next_page": 0,
                "list": [
                    {
                        "id": 202,
                        "type": 23,
                        "file_id": "ep-copy",
                        "parent_id": "season-1",
                        "file_name": "Season 1 - E02.mp4",
                        "pick_code": "pc_copy2",
                        "update_time": 1700000002
                    },
                    {
                        "id": 201,
                        "type": 17,
                        "file_id": "season-1",
                        "parent_id": "0",
                        "file_name": "Season 1",
                        "pick_code": "",
                        "update_time": 1700000001
                    }
                ]
            }
        });

        let summary = run_life_events_poll(&state).await.unwrap();
        assert_eq!(summary.inserted, 2);
        assert!(summary.triggered_strm_sync, "copy inside newly created folder must trigger strm sync");
        let expected = std::fs::canonicalize(&strm_dir)
            .unwrap()
            .join("disk/media/china/DemoShow/Season 1/Season 1 - E02.strm");
        assert!(expected.exists(), "expected {}", expected.display());
        let dir_row = state.catalog_db.get_by_id("season-1").unwrap().unwrap();
        assert_eq!(dir_row.path, "/disk/media/china/DemoShow/Season 1");
    }
}
