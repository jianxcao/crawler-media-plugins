//! Admin API routes proxied by the host under `/api/v1/plugins/cm.pan115/endpoints/admin/*`.

use std::collections::HashSet;
use std::convert::Infallible;
use std::time::Duration;

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::routing::{get, post};
use axum::{Json, Router};
use crawler_process_plugin_sdk::{LibraryRefreshAction, PluginAction};
use futures_util::Stream;
use serde::Deserialize;
use tokio_stream::StreamExt;
use tokio_stream::wrappers::BroadcastStream;

use crate::config::{
    CheckInConfig, LibraryUploadRule, LifeEventsConfig, PlayMode, StrmMappingRule,
};
use crate::workers::bulk_strm::{BulkStrmRequest, spawn_bulk_strm, spawn_strm_mapping};
use crate::workers::life_events::remove_local_strm_for_cloud;
use crate::workers::upload::{ManualUploadRequest, enqueue_manual_upload};
use crate::workers::{AppState, build_strm_url, now_ms};

pub fn router(state: AppState) -> Router {
    Router::new()
        .route("/admin/overview", get(overview))
        .route("/admin/config", get(get_config).put(update_config))
        .route("/admin/cloud/list", get(cloud_list))
        .route("/admin/cloud/search", get(cloud_search))
        .route("/admin/cloud/play-url", get(cloud_play_url))
        .route("/admin/cloud/mkdir", post(cloud_mkdir))
        .route("/admin/cloud/rename", post(cloud_rename))
        .route("/admin/cloud/move", post(cloud_move))
        .route("/admin/cloud/copy", post(cloud_copy))
        .route("/admin/cloud/delete", post(cloud_delete))
        .route("/admin/cloud/space", get(cloud_space))
        .route("/admin/cloud/refresh-cache", post(cloud_refresh_cache))
        .route("/admin/cloud/cache/invalidate", post(cloud_cache_invalidate))
        .route("/admin/uploads", get(list_uploads).post(create_upload))
        .route("/admin/uploads/stream", get(stream_uploads))
        .route("/admin/strm/tasks", get(list_strm_tasks))
        .route("/admin/strm/generate", post(generate_strm))
        .route("/admin/strm/mappings/{id}/run", post(run_mapping_route))
        .with_state(state)
}

pub(super) type ApiResult = Result<Json<serde_json::Value>, (StatusCode, Json<serde_json::Value>)>;

pub(super) fn err_json(status: StatusCode, msg: impl ToString) -> (StatusCode, Json<serde_json::Value>) {
    (status, Json(serde_json::json!({ "error": msg.to_string() })))
}

async fn overview(State(state): State<AppState>) -> ApiResult {
    let caps = state.driver.capabilities().await;
    let cfg = state.config.read().await.public_summary();
    let library_roots = state.library_roots.read().await.clone();
    let writable_dirs = state.allowed_writable_dirs();
    let catalog_count = state.catalog_db.count_entries().unwrap_or(0);
    let pending_actions = state.action_hub.pending(200).len();
    let uploads = state.state_db.list_upload_jobs(10).unwrap_or_default();
    let checkins = state.state_db.list_checkin_history(1).unwrap_or_default();
    let (last_event_id, last_poll_at) = state.state_db.life_event_cursor().unwrap_or((0, 0));

    Ok(Json(serde_json::json!({
        "version": state.env.version,
        "plugin_id": state.env.plugin_id,
        "runtime_mode": state.runtime_mode(),
        "suggested_public_base_url": state.suggested_public_base_url(),
        "capabilities": caps,
        "config": cfg,
        "library_roots": library_roots,
        "writable_dirs": writable_dirs,
        "stats": {
            "catalog_entries": catalog_count,
            "pending_actions": pending_actions,
            "recent_uploads": uploads.len(),
            "last_checkin": checkins.first(),
            "life_event_cursor": last_event_id,
            "life_event_last_poll_at": last_poll_at,
        }
    })))
}

pub async fn get_config(State(state): State<AppState>) -> Json<serde_json::Value> {
    let summary = state.config.read().await.public_summary();
    Json(serde_json::to_value(summary).unwrap_or_default())
}

#[derive(Deserialize)]
pub struct UpdateConfigRequest {
    #[serde(default)]
    pub cookie: Option<String>,
    #[serde(default)]
    pub qr_app: Option<String>,
    #[serde(default)]
    pub open_app_id: Option<String>,
    #[serde(default)]
    pub public_base_url: Option<String>,
    #[serde(default)]
    pub play_mode: Option<PlayMode>,
    #[serde(default)]
    pub link_cache_ttl_secs: Option<u64>,
    #[serde(default)]
    pub dir_cache_ttl_secs: Option<u64>,
    #[serde(default)]
    pub media_exts: Option<Vec<String>>,
    #[serde(default)]
    pub subtitle_exts: Option<Vec<String>>,
    #[serde(default)]
    pub delete_guard_ratio: Option<f64>,
    #[serde(default)]
    pub jump_dirs: Option<Vec<String>>,
    #[serde(default)]
    pub download_subtitles: Option<bool>,
    #[serde(default)]
    pub skip_existing_strm: Option<bool>,
    #[serde(default)]
    pub strm_mappings: Option<Vec<StrmMappingRule>>,
    #[serde(default)]
    pub upload_rules: Option<Vec<LibraryUploadRule>>,
    #[serde(default)]
    pub checkin: Option<CheckInConfig>,
    #[serde(default)]
    pub life_events: Option<LifeEventsConfig>,
    #[serde(default)]
    pub qps: Option<f64>,
}

pub async fn update_config(
    State(state): State<AppState>,
    Json(req): Json<UpdateConfigRequest>,
) -> ApiResult {
    let mut next = state.config.read().await.clone();
    if let Some(c) = req.cookie {
        next.cookie.cookie = c.trim().to_string();
    }
    if let Some(app) = req.qr_app.filter(|s| !s.trim().is_empty()) {
        next.cookie.qr_app = app.trim().to_string();
    }
    if let Some(app_id) = req.open_app_id.filter(|s| !s.trim().is_empty()) {
        next.open_api.app_id = app_id.trim().to_string();
    }
    if let Some(base) = req.public_base_url.filter(|s| !s.trim().is_empty()) {
        next.strm.public_base_url = base.trim().trim_end_matches('/').to_string();
    }
    if let Some(mode) = req.play_mode {
        next.strm.play_mode = mode;
    }
    if let Some(ttl) = req.link_cache_ttl_secs {
        next.strm.link_cache_ttl_secs = ttl.clamp(30, 86400);
    }
    if let Some(dir_ttl) = req.dir_cache_ttl_secs {
        next.strm.dir_cache_ttl_secs = dir_ttl.clamp(30, 604800);
    }
    if let Some(exts) = req.media_exts {
        next.strm.media_exts = exts;
    }
    if let Some(exts) = req.subtitle_exts {
        next.strm.subtitle_exts = exts;
    }
    if let Some(ratio) = req.delete_guard_ratio {
        next.strm.delete_guard_ratio = ratio.clamp(0.01, 1.0);
    }
    if let Some(jump) = req.jump_dirs {
        next.strm.jump_dirs = jump;
    }
    if let Some(dl_subs) = req.download_subtitles {
        next.strm.download_subtitles = dl_subs;
    }
    if let Some(skip) = req.skip_existing_strm {
        next.strm.skip_existing_strm = skip;
    }
    if let Some(mappings) = req.strm_mappings {
        next.strm_mappings = mappings;
    }
    if let Some(rules) = req.upload_rules {
        next.upload_rules = rules;
    }
    if let Some(ci) = req.checkin {
        next.checkin = ci;
    }
    if let Some(le) = req.life_events {
        next.life_events = le;
    }
    if let Some(qps) = req.qps {
        next.qps = qps.clamp(0.1, 20.0);
    }
    let summary = next.public_summary();
    state
        .save_and_reload_config(next)
        .await
        .map_err(|e| err_json(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    Ok(Json(serde_json::to_value(summary).unwrap_or_default()))
}

#[derive(Deserialize)]
struct CloudListQuery {
    #[serde(default = "default_zero")]
    cid: String,
    #[serde(default)]
    parent_path: String,
    #[serde(default)]
    force: bool,
    #[serde(default)]
    source: String,
}

pub(super) fn default_zero() -> String {
    "0".into()
}

async fn cloud_list(State(state): State<AppState>, Query(q): Query<CloudListQuery>) -> ApiResult {
    if q.source.eq_ignore_ascii_case("db") {
        let items = state
            .catalog_db
            .list_children(&q.cid)
            .map_err(|e| err_json(StatusCode::INTERNAL_SERVER_ERROR, e))?;
        let synced_at = state
            .catalog_db
            .get_dir_sync_state(&q.cid)
            .ok()
            .flatten()
            .map(|s| s.synced_at)
            .unwrap_or(0);
        return Ok(Json(serde_json::json!({
            "source": "db",
            "synced_at": synced_at,
            "items": items,
        })));
    }
    let force = q.force || q.source.eq_ignore_ascii_case("api");
    let ttl = state.config.read().await.strm.dir_cache_ttl_secs;
    let listing = state
        .dir_cache
        .list_dir(&state.driver, &state.catalog_db, &q.cid, &q.parent_path, force, ttl)
        .await
        .map_err(|e| err_json(StatusCode::BAD_GATEWAY, e))?;
    Ok(Json(serde_json::json!({
        "source": listing.source,
        "synced_at": listing.synced_at,
        "stale_ttl_secs": listing.stale_ttl_secs,
        "items": listing.items,
    })))
}

#[derive(Deserialize)]
struct CloudSearchQuery {
    #[serde(default)]
    q: String,
    limit: Option<usize>,
}

async fn cloud_search(State(state): State<AppState>, Query(q): Query<CloudSearchQuery>) -> ApiResult {
    let items = state
        .catalog_db
        .search_entries(&q.q, q.limit.unwrap_or(100))
        .map_err(|e| err_json(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    Ok(Json(serde_json::json!({ "items": items })))
}

#[derive(Deserialize)]
struct PlayUrlQuery {
    #[serde(default)]
    pick_code: String,
}

async fn cloud_play_url(State(state): State<AppState>, Query(q): Query<PlayUrlQuery>) -> ApiResult {
    let pick_code = q.pick_code.trim();
    if pick_code.is_empty() {
        return Err(err_json(StatusCode::BAD_REQUEST, "pick_code is required"));
    }
    let cfg = state.config.read().await.clone();
    let url = build_strm_url(
        &cfg.strm.public_base_url,
        &state.env.plugin_id,
        &cfg.strm.sign_secret,
        pick_code,
    );
    Ok(Json(serde_json::json!({
        "pick_code": pick_code,
        "url": url,
        "redirect_url": format!("{url}&mode=redirect"),
        "proxy_url": format!("{url}&mode=proxy"),
    })))
}

#[derive(Deserialize)]
struct MkdirReq {
    path: String,
    #[serde(default)]
    parent_cid: String,
}

async fn cloud_mkdir(State(state): State<AppState>, Json(req): Json<MkdirReq>) -> ApiResult {
    let path = req.path.trim();
    let parent_cid = req.parent_cid.trim();
    let cid = if !path.starts_with('/') && !parent_cid.is_empty() && parent_cid != "0" {
        state.driver.mkdirs_under(parent_cid, path).await
    } else {
        state.driver.mkdirs(path).await
    }
    .map_err(|e| err_json(StatusCode::BAD_GATEWAY, e))?;
    if parent_cid.is_empty() || parent_cid == "0" {
        state.dir_cache.invalidate_all(&state.catalog_db);
    } else {
        state.dir_cache.mark_dir_dirty(&state.catalog_db, parent_cid);
    }
    Ok(Json(serde_json::json!({ "ok": true, "cid": cid })))
}

#[derive(Deserialize)]
struct RenameReq {
    file_id: String,
    new_name: String,
}

async fn cloud_rename(State(state): State<AppState>, Json(req): Json<RenameReq>) -> ApiResult {
    state
        .driver
        .rename(&req.file_id, &req.new_name)
        .await
        .map_err(|e| err_json(StatusCode::BAD_GATEWAY, e))?;
    if let Ok(Some(pid)) = state
        .catalog_db
        .update_entry_name(&req.file_id, &req.new_name, now_ms())
    {
        state.dir_cache.mark_dir_dirty(&state.catalog_db, &pid);
    }
    Ok(Json(serde_json::json!({ "ok": true })))
}

#[derive(Deserialize)]
struct MoveReq {
    file_ids: Vec<String>,
    to_cid: String,
    #[serde(default)]
    from_cid: String,
}

async fn cloud_move(State(state): State<AppState>, Json(req): Json<MoveReq>) -> ApiResult {
    state
        .driver
        .move_files(&req.to_cid, &req.file_ids)
        .await
        .map_err(|e| err_json(StatusCode::BAD_GATEWAY, e))?;
    for id in &req.file_ids {
        let _ = state.catalog_db.delete_by_id(id);
    }
    if req.from_cid.trim().is_empty() {
        state.dir_cache.invalidate_all(&state.catalog_db);
    } else {
        state.dir_cache.mark_dir_dirty(&state.catalog_db, &req.from_cid);
        state.dir_cache.mark_dir_dirty(&state.catalog_db, &req.to_cid);
    }
    Ok(Json(serde_json::json!({ "ok": true })))
}

#[derive(Deserialize)]
struct CopyReq {
    file_ids: Vec<String>,
    to_cid: String,
}

async fn cloud_copy(State(state): State<AppState>, Json(req): Json<CopyReq>) -> ApiResult {
    state
        .driver
        .copy_files(&req.to_cid, &req.file_ids)
        .await
        .map_err(|e| err_json(StatusCode::BAD_GATEWAY, e))?;
    state.dir_cache.mark_dir_dirty(&state.catalog_db, &req.to_cid);
    Ok(Json(serde_json::json!({ "ok": true })))
}

#[derive(Deserialize)]
struct DeleteReq {
    file_ids: Vec<String>,
    #[serde(default)]
    parent_cid: String,
}

async fn cloud_delete(State(state): State<AppState>, Json(req): Json<DeleteReq>) -> ApiResult {
    let mut paths_to_clean = Vec::new();
    let mut ids_to_delete = Vec::new();
    for id in &req.file_ids {
        ids_to_delete.push(id.clone());
        if let Ok(Some(entry)) = state.catalog_db.get_by_id(id) {
            if entry.is_dir {
                if let Ok(children) = state.catalog_db.list_under_prefix(&entry.path) {
                    for child in children {
                        ids_to_delete.push(child.file_id);
                        if !child.is_dir {
                            paths_to_clean.push(child.path);
                        }
                    }
                }
            } else {
                paths_to_clean.push(entry.path);
            }
        }
    }

    state
        .driver
        .delete(&req.file_ids)
        .await
        .map_err(|e| err_json(StatusCode::BAD_GATEWAY, e))?;
    for id in &ids_to_delete {
        let _ = state.catalog_db.delete_by_id(id);
    }
    if !req.parent_cid.trim().is_empty() {
        state.dir_cache.mark_dir_dirty(&state.catalog_db, &req.parent_cid);
    }

    if !paths_to_clean.is_empty() {
        let cfg = state.config.read().await.clone();
        let roots = state.library_roots.read().await.clone();
        let allowed = state.allowed_writable_dirs();
        let media_exts: HashSet<String> = cfg
            .strm
            .media_exts
            .iter()
            .map(|s| s.trim_start_matches('.').to_ascii_lowercase())
            .collect();
        let mut removed = Vec::new();
        let mut seen = HashSet::new();
        for cloud_path in &paths_to_clean {
            if let Some(p) =
                remove_local_strm_for_cloud(&cfg, &roots, &allowed, &media_exts, cloud_path).await
            {
                let s = p.to_string_lossy().to_string();
                if seen.insert(s.clone()) {
                    removed.push(s);
                }
            }
        }
        if !removed.is_empty() {
            state.enqueue_action(PluginAction::LibraryRefresh(LibraryRefreshAction {
                action_id: format!("delete-refresh:{}", uuid::Uuid::new_v4()),
                library_id: None,
                root_id: None,
                relative_paths: Vec::new(),
                paths: removed,
            }));
        }
    }
    Ok(Json(serde_json::json!({ "ok": true })))
}

async fn cloud_space(State(state): State<AppState>) -> ApiResult {
    let info = state
        .driver
        .space_info()
        .await
        .map_err(|e| err_json(StatusCode::BAD_GATEWAY, e))?;
    Ok(Json(serde_json::to_value(info).unwrap_or_default()))
}

async fn cloud_refresh_cache(State(state): State<AppState>) -> Json<serde_json::Value> {
    state.driver.link_cache.clear().await;
    Json(serde_json::json!({ "ok": true }))
}

#[derive(Deserialize)]
struct CacheInvalidateReq {
    #[serde(default)]
    cid: Option<String>,
    #[serde(default)]
    clear_all: bool,
}

async fn cloud_cache_invalidate(
    State(state): State<AppState>,
    Json(req): Json<CacheInvalidateReq>,
) -> Json<serde_json::Value> {
    if req.clear_all {
        let _ = state.catalog_db.clear_all();
        state.dir_cache.invalidate_all(&state.catalog_db);
    } else if let Some(cid) = req.cid.as_deref().filter(|s| !s.trim().is_empty()) {
        state.dir_cache.mark_dir_dirty(&state.catalog_db, cid);
    } else {
        state.dir_cache.invalidate_all(&state.catalog_db);
    }
    Json(serde_json::json!({ "ok": true }))
}

#[derive(Deserialize)]
pub(super) struct LimitQuery {
    pub(super) limit: Option<usize>,
}

async fn list_uploads(State(state): State<AppState>, Query(q): Query<LimitQuery>) -> ApiResult {
    let items = state
        .state_db
        .list_upload_jobs(q.limit.unwrap_or(100))
        .map_err(|e| err_json(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    Ok(Json(serde_json::json!({ "items": items })))
}

async fn create_upload(
    State(state): State<AppState>,
    Json(req): Json<ManualUploadRequest>,
) -> ApiResult {
    let job = enqueue_manual_upload(state, req)
        .await
        .map_err(|e| err_json(StatusCode::BAD_REQUEST, e))?;
    Ok(Json(serde_json::to_value(job).unwrap_or_default()))
}

async fn stream_uploads(
    State(state): State<AppState>,
) -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    let rx = state.upload_tx.subscribe();
    let stream = BroadcastStream::new(rx).filter_map(|item| {
        let job = item.ok()?;
        let data = serde_json::to_string(&job).ok()?;
        Some(Ok(Event::default().id(job.id).event("upload").data(data)))
    });
    Sse::new(stream).keep_alive(
        KeepAlive::new()
            .interval(Duration::from_secs(20))
            .text("keepalive"),
    )
}

async fn list_strm_tasks(State(state): State<AppState>, Query(q): Query<LimitQuery>) -> ApiResult {
    let items = state
        .state_db
        .list_strm_tasks(q.limit.unwrap_or(50))
        .map_err(|e| err_json(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    Ok(Json(serde_json::json!({ "items": items })))
}

async fn generate_strm(
    State(state): State<AppState>,
    Json(req): Json<BulkStrmRequest>,
) -> Result<(StatusCode, Json<serde_json::Value>), (StatusCode, Json<serde_json::Value>)> {
    let task = spawn_bulk_strm(state, req)
        .await
        .map_err(|e| err_json(StatusCode::BAD_REQUEST, e))?;
    Ok((
        StatusCode::ACCEPTED,
        Json(serde_json::to_value(task).unwrap_or_default()),
    ))
}

#[derive(Deserialize, Default)]
struct RunMappingReq {
    #[serde(default)]
    mode: Option<String>,
}

async fn run_mapping_route(
    State(state): State<AppState>,
    Path(id): Path<String>,
    body: Option<Json<RunMappingReq>>,
) -> Result<(StatusCode, Json<serde_json::Value>), (StatusCode, Json<serde_json::Value>)> {
    let mode_override = body.and_then(|Json(r)| r.mode);
    let rule = state
        .config
        .read()
        .await
        .strm_mappings
        .iter()
        .find(|r| r.id == id)
        .cloned()
        .ok_or_else(|| err_json(StatusCode::NOT_FOUND, format!("未找到映射规则：{id}")))?;
    let task = spawn_strm_mapping(state, rule, mode_override)
        .await
        .map_err(|e| err_json(StatusCode::BAD_REQUEST, e))?;
    Ok((
        StatusCode::ACCEPTED,
        Json(serde_json::to_value(task).unwrap_or_default()),
    ))
}

#[cfg(test)]
mod tests {
    mod deletion;

    use std::collections::BTreeMap;
    use std::sync::{Arc, Mutex};

    use axum::extract::Form;
    use axum::routing::{get, post};
    use axum::{Json, Router};
    use crawler_process_plugin_sdk::{ListenTarget, PluginAction, PluginRuntimeEnv};
    use tokio::net::TcpListener;

    use super::*;
    use crate::driver::cookie::{CookieDriver, CookieEndpoints};
    use crate::driver::open_api::{OpenApiDriver, OpenApiEndpoints, OpenTokenState};
    use crate::store::CloudEntry;

    async fn setup_admin_test_state(
        data_dir: &std::path::Path,
        strm_dir: &std::path::Path,
        created_pids: Arc<Mutex<Vec<(String, String)>>>,
    ) -> AppState {
        let app = Router::new()
            .route(
                "/open/ufile/files",
                get(|| async { Json(serde_json::json!({ "state": true, "data": [] })) }),
            )
            .route(
                "/open/folder/add",
                post({
                    let slot = created_pids.clone();
                    move |Form(form): Form<Vec<(String, String)>>| {
                        let slot = slot.clone();
                        async move {
                            let pid = form
                                .iter()
                                .find(|(k, _)| k == "pid")
                                .map(|(_, v)| v.clone())
                                .unwrap_or_default();
                            let name = form
                                .iter()
                                .find(|(k, _)| k == "file_name")
                                .map(|(_, v)| v.clone())
                                .unwrap_or_default();
                            slot.lock().unwrap().push((pid, name));
                            Json(serde_json::json!({
                                "state": true,
                                "data": { "file_id": "new-dir-1" }
                            }))
                        }
                    }
                }),
            )
            .route(
                "/rb/delete",
                post(|| async { Json(serde_json::json!({ "state": true })) }),
            );
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let mut writable_dirs = BTreeMap::new();
        writable_dirs.insert("strm_output".into(), vec![strm_dir.to_path_buf()]);
        let env = PluginRuntimeEnv {
            plugin_id: "cm.pan115".into(),
            version: "1.0.3".into(),
            generation: 1,
            listen: ListenTarget::Tcp("127.0.0.1:0".parse().unwrap()),
            data_dir: data_dir.to_path_buf(),
            writable_dirs,
            library_roots: Vec::new(),
        };
        let state = AppState::init(env).await.unwrap();
        let mut cfg = state.config.read().await.clone();
        cfg.strm_mappings.push(StrmMappingRule {
            id: "test-map".into(),
            name: "test".into(),
            enabled: true,
            cloud_cid: "test-cid".into(),
            cloud_dir: "/test".into(),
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
        let open = OpenApiDriver::with_endpoints(
            client.clone(),
            "123".into(),
            OpenTokenState {
                access_token: "tok".into(),
                refresh_token: "rt".into(),
                expires_at: chrono::Utc::now().timestamp() + 3600,
            },
            OpenApiEndpoints {
                passport_base: base.clone(),
                proapi_base: base.clone(),
                qrcode_base: String::new(),
            },
            None,
        );
        let cookie = CookieDriver::with_endpoints(
            client,
            "UID=1; CID=2; SEID=3".into(),
            CookieEndpoints {
                webapi_base: base.clone(),
                proapi_base: base.clone(),
                life_base: base.clone(),
                passport_base: base,
                ..CookieEndpoints::default()
            },
        );
        state
            .driver
            .set_drivers_for_test(Some(Arc::new(cookie)), Some(Arc::new(open)))
            .await;
        state
    }

    #[tokio::test]
    async fn cloud_mkdir_honors_parent_cid_for_relative_path_and_root_for_absolute() {
        let tmp = tempfile::tempdir().unwrap();
        let strm_dir = tmp.path().join("strm");
        std::fs::create_dir_all(&strm_dir).unwrap();
        let created = Arc::new(Mutex::new(Vec::new()));
        let state = setup_admin_test_state(&tmp.path().join("data"), &strm_dir, created.clone()).await;

        let _ = cloud_mkdir(
            State(state.clone()),
            Json(MkdirReq {
                path: "child".into(),
                parent_cid: "parent-123".into(),
            }),
        )
        .await
        .unwrap();
        let _ = cloud_mkdir(
            State(state),
            Json(MkdirReq {
                path: "/test/abs-child".into(),
                parent_cid: "parent-123".into(),
            }),
        )
        .await
        .unwrap();

        let calls = created.lock().unwrap().clone();
        assert_eq!(calls[0], ("parent-123".into(), "child".into()));
        assert_eq!(calls[1], ("0".into(), "test".into()));
        assert_eq!(calls[2], ("new-dir-1".into(), "abs-child".into()));
    }

    #[tokio::test]
    async fn cloud_delete_removes_local_strm_and_enqueues_path_refresh() {
        let tmp = tempfile::tempdir().unwrap();
        let strm_dir = tmp.path().join("strm");
        let strm_file = strm_dir.join("test/demo/Movie.strm");
        std::fs::create_dir_all(strm_file.parent().unwrap()).unwrap();
        std::fs::write(&strm_file, "http://127.0.0.1/play/pc1\n").unwrap();
        let created = Arc::new(Mutex::new(Vec::new()));
        let state = setup_admin_test_state(&tmp.path().join("data"), &strm_dir, created).await;

        state
            .catalog_db
            .upsert_batch(&[CloudEntry {
                file_id: "f-del-1".into(),
                parent_id: "d-1".into(),
                name: "Movie.mp4".into(),
                path: "/test/demo/Movie.mp4".into(),
                is_dir: false,
                size: 100,
                sha1: String::new(),
                pick_code: "pc1".into(),
                updated_at: 100,
            }])
            .unwrap();

        let _ = cloud_delete(
            State(state.clone()),
            Json(DeleteReq {
                file_ids: vec!["f-del-1".into()],
                parent_cid: "d-1".into(),
            }),
        )
        .await
        .unwrap();

        assert!(!strm_file.exists(), "local .strm must be deleted immediately");
        let actions = state.action_hub.pending(50);
        assert_eq!(actions.len(), 1);
        match &actions[0] {
            PluginAction::LibraryRefresh(a) => {
                assert!(a.library_id.is_none());
                let canon = std::fs::canonicalize(&strm_dir)
                    .unwrap()
                    .join("test/demo/Movie.strm");
                assert_eq!(a.paths, vec![canon.to_string_lossy().to_string()]);
            }
            other => panic!("unexpected action: {other:?}"),
        }
    }
}
