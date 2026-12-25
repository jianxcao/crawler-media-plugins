//! Admin API routes proxied by the host under `/api/v1/plugins/cm.pan115/endpoints/admin/*`.

use std::convert::Infallible;
use std::time::Duration;

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::routing::{get, post};
use axum::{Json, Router};
use futures_util::Stream;
use serde::Deserialize;
use tokio_stream::StreamExt;
use tokio_stream::wrappers::BroadcastStream;

use crate::config::{
    CheckInConfig, LibraryUploadRule, LifeEventsConfig, PlayMode, StrmMappingRule,
};
use crate::driver::cookie::qrcode::{QRCODE_APPS, QrCodeAuthClient};
use crate::driver::open_api::{OpenApiDriver, OpenTokenState};
use crate::workers::bulk_strm::{BulkStrmRequest, run_bulk_strm, run_strm_mapping};
use crate::workers::upload::{ManualUploadRequest, enqueue_manual_upload};
use crate::workers::{AppState, build_strm_url, now_ms};

pub fn router(state: AppState) -> Router {
    Router::new()
        .route("/admin/overview", get(overview))
        .route("/admin/config", get(get_config).put(update_config))
        .route("/admin/auth/cookie/apps", get(cookie_qr_apps))
        .route("/admin/auth/cookie/qr/start", post(cookie_qr_start))
        .route("/admin/auth/cookie/qr/status", get(cookie_qr_status))
        .route("/admin/auth/cookie/qr/exchange", post(cookie_qr_exchange))
        .route("/admin/auth/cookie/set", post(cookie_set))
        .route("/admin/auth/open/qr/start", post(open_qr_start))
        .route("/admin/auth/open/qr/status", get(open_qr_status))
        .route("/admin/auth/open/qr/exchange", post(open_qr_exchange))
        .route("/admin/auth/open/refresh", post(open_refresh))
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

async fn cookie_qr_apps() -> Json<serde_json::Value> {
    Json(serde_json::json!({ "apps": QRCODE_APPS }))
}

#[derive(Deserialize)]
struct CookieQrStartReq {
    #[serde(default)]
    app: String,
}

async fn cookie_qr_start(
    State(state): State<AppState>,
    Json(req): Json<CookieQrStartReq>,
) -> ApiResult {
    let default_app = state.config.read().await.cookie.qr_app.clone();
    let app = if req.app.trim().is_empty() {
        default_app
    } else {
        req.app.trim().to_string()
    };
    let qr = QrCodeAuthClient::new(state.driver.client.clone());
    let token = qr
        .start(&app)
        .await
        .map_err(|e| err_json(StatusCode::BAD_GATEWAY, e))?;
    state
        .cookie_qr_apps
        .write()
        .await
        .insert(token.uid.clone(), app);
    Ok(Json(serde_json::to_value(token).unwrap_or_default()))
}

#[derive(Deserialize)]
struct QrStatusQuery {
    uid: String,
    time: i64,
    sign: String,
}

async fn cookie_qr_status(
    State(state): State<AppState>,
    Query(q): Query<QrStatusQuery>,
) -> ApiResult {
    let qr = QrCodeAuthClient::new(state.driver.client.clone());
    let status = qr
        .status(&q.uid, q.time, &q.sign)
        .await
        .map_err(|e| err_json(StatusCode::BAD_GATEWAY, e))?;
    Ok(Json(serde_json::to_value(status).unwrap_or_default()))
}

#[derive(Deserialize)]
struct CookieQrExchangeReq {
    uid: String,
    #[serde(default)]
    app: String,
}

async fn cookie_qr_exchange(
    State(state): State<AppState>,
    Json(req): Json<CookieQrExchangeReq>,
) -> ApiResult {
    let mapped_app = state.cookie_qr_apps.write().await.remove(&req.uid);
    let default_app = state.config.read().await.cookie.qr_app.clone();
    let app = if !req.app.trim().is_empty() {
        req.app.trim().to_string()
    } else {
        mapped_app.unwrap_or(default_app)
    };
    let qr = QrCodeAuthClient::new(state.driver.client.clone());
    let cookie = qr
        .exchange(&app, &req.uid)
        .await
        .map_err(|e| err_json(StatusCode::BAD_GATEWAY, e))?;
    let mut next = state.config.read().await.clone();
    next.cookie.cookie = cookie;
    next.cookie.qr_app = app;
    state
        .save_and_reload_config(next)
        .await
        .map_err(|e| err_json(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    let caps = state.driver.capabilities().await;
    Ok(Json(serde_json::json!({ "ok": true, "capabilities": caps })))
}

#[derive(Deserialize)]
struct CookieSetReq {
    cookie: String,
}

async fn cookie_set(State(state): State<AppState>, Json(req): Json<CookieSetReq>) -> ApiResult {
    let mut next = state.config.read().await.clone();
    next.cookie.cookie = req.cookie.trim().to_string();
    state
        .save_and_reload_config(next)
        .await
        .map_err(|e| err_json(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    let caps = state.driver.capabilities().await;
    Ok(Json(serde_json::json!({ "ok": true, "capabilities": caps })))
}

#[derive(Deserialize, Default)]
struct OpenQrStartReq {
    #[serde(default)]
    app_id: String,
}

fn render_qr_svg_data_url(content: &str) -> Option<String> {
    use base64::{Engine, engine::general_purpose::STANDARD};
    let trimmed = content.trim();
    if trimmed.is_empty() {
        return None;
    }
    let code = qrcode::QrCode::new(trimmed.as_bytes()).ok()?;
    let svg = code
        .render::<qrcode::render::svg::Color>()
        .min_dimensions(220, 220)
        .dark_color(qrcode::render::svg::Color("#000000"))
        .light_color(qrcode::render::svg::Color("#ffffff"))
        .build();
    Some(format!(
        "data:image/svg+xml;base64,{}",
        STANDARD.encode(svg.as_bytes())
    ))
}

async fn open_qr_start(
    State(state): State<AppState>,
    body: Option<Json<OpenQrStartReq>>,
) -> ApiResult {
    let req_app_id = body
        .map(|Json(r)| r.app_id.trim().to_string())
        .unwrap_or_default();
    let stored_app_id = state.config.read().await.open_api.app_id.trim().to_string();
    let app_id = if !req_app_id.is_empty() {
        req_app_id
    } else {
        stored_app_id.clone()
    };
    if app_id.is_empty() {
        return Err(err_json(
            StatusCode::BAD_REQUEST,
            "请先填写 115 Open API 的 Client ID (App ID)",
        ));
    }
    if app_id != stored_app_id {
        let mut next = state.config.read().await.clone();
        next.open_api.app_id = app_id.clone();
        state
            .save_and_reload_config(next)
            .await
            .map_err(|e| err_json(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    }

    let tmp = OpenApiDriver::new(
        state.driver.client.clone(),
        app_id,
        OpenTokenState {
            access_token: String::new(),
            refresh_token: String::new(),
            expires_at: 0,
        },
        None,
    );
    let session = tmp
        .start_pkce_qr()
        .await
        .map_err(|e| err_json(StatusCode::BAD_GATEWAY, e))?;
    state
        .open_qr_verifiers
        .write()
        .await
        .insert(session.uid.clone(), session.verifier.clone());
    let qrcode_url = render_qr_svg_data_url(&session.qrcode).unwrap_or_default();
    Ok(Json(serde_json::json!({
        "uid": session.uid,
        "time": session.time,
        "sign": session.sign,
        "qrcode": session.qrcode,
        "qrcode_url": qrcode_url,
    })))
}

async fn open_qr_status(
    State(state): State<AppState>,
    Query(q): Query<QrStatusQuery>,
) -> ApiResult {
    let app_id = state.config.read().await.open_api.app_id.clone();
    let tmp = OpenApiDriver::new(
        state.driver.client.clone(),
        app_id,
        OpenTokenState {
            access_token: String::new(),
            refresh_token: String::new(),
            expires_at: 0,
        },
        None,
    );
    let (status, msg) = tmp
        .poll_qr_status(&q.uid, q.time, &q.sign)
        .await
        .map_err(|e| err_json(StatusCode::BAD_GATEWAY, e))?;
    Ok(Json(serde_json::json!({ "status": status, "msg": msg })))
}

#[derive(Deserialize)]
struct OpenQrExchangeReq {
    uid: String,
}

async fn open_qr_exchange(
    State(state): State<AppState>,
    Json(req): Json<OpenQrExchangeReq>,
) -> ApiResult {
    let Some(verifier) = state.open_qr_verifiers.write().await.remove(&req.uid) else {
        return Err(err_json(StatusCode::BAD_REQUEST, "qr session not found or expired"));
    };
    let app_id = state.config.read().await.open_api.app_id.clone();
    let tmp = OpenApiDriver::new(
        state.driver.client.clone(),
        app_id,
        OpenTokenState {
            access_token: String::new(),
            refresh_token: String::new(),
            expires_at: 0,
        },
        None,
    );
    let tokens = tmp
        .exchange_device_code(&req.uid, &verifier)
        .await
        .map_err(|e| err_json(StatusCode::BAD_GATEWAY, e))?;
    let mut next = state.config.read().await.clone();
    next.open_api.access_token = tokens.access_token;
    next.open_api.refresh_token = tokens.refresh_token;
    next.open_api.token_expires_at = tokens.expires_at;
    state
        .save_and_reload_config(next)
        .await
        .map_err(|e| err_json(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    let caps = state.driver.capabilities().await;
    Ok(Json(serde_json::json!({
        "ok": true,
        "expires_at": tokens.expires_at,
        "capabilities": caps,
    })))
}

async fn open_refresh(State(state): State<AppState>) -> ApiResult {
    let Some(drv) = state.driver.open_api_driver().await else {
        return Err(err_json(StatusCode::BAD_REQUEST, "open api is not configured"));
    };
    let tokens = drv
        .refresh_token_now()
        .await
        .map_err(|e| err_json(StatusCode::BAD_GATEWAY, e))?;
    Ok(Json(serde_json::json!({
        "ok": true,
        "expires_at": tokens.expires_at,
    })))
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
    let cid = state
        .driver
        .mkdirs(&req.path)
        .await
        .map_err(|e| err_json(StatusCode::BAD_GATEWAY, e))?;
    if req.parent_cid.trim().is_empty() {
        state.dir_cache.invalidate_all(&state.catalog_db);
    } else {
        state.dir_cache.mark_dir_dirty(&state.catalog_db, &req.parent_cid);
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
    state
        .driver
        .delete(&req.file_ids)
        .await
        .map_err(|e| err_json(StatusCode::BAD_GATEWAY, e))?;
    for id in &req.file_ids {
        let _ = state.catalog_db.delete_by_id(id);
    }
    if !req.parent_cid.trim().is_empty() {
        state.dir_cache.mark_dir_dirty(&state.catalog_db, &req.parent_cid);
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
) -> ApiResult {
    let task = run_bulk_strm(state, req)
        .await
        .map_err(|e| err_json(StatusCode::BAD_REQUEST, e))?;
    Ok(Json(serde_json::to_value(task).unwrap_or_default()))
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
) -> ApiResult {
    let mode_override = body.and_then(|Json(r)| r.mode);
    let rule = state
        .config
        .read()
        .await
        .strm_mappings
        .iter()
        .find(|r| r.id == id)
        .cloned()
        .ok_or_else(|| err_json(StatusCode::NOT_FOUND, format!("mapping rule not found: {id}")))?;
    let task = run_strm_mapping(state, rule, mode_override)
        .await
        .map_err(|e| err_json(StatusCode::BAD_REQUEST, e))?;
    Ok(Json(serde_json::to_value(task).unwrap_or_default()))
}
