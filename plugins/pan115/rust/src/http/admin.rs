//! Admin API routes proxied by the host under `/api/v1/plugins/cm.pan115/endpoints/admin/*`.

use std::convert::Infallible;
use std::time::Duration;

use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::routing::{get, post};
use axum::{Json, Router};
use futures_util::Stream;
use serde::Deserialize;
use tokio_stream::StreamExt;
use tokio_stream::wrappers::BroadcastStream;

use crate::config::{CheckInConfig, LibraryUploadRule, LifeEventsConfig, PlayMode};
use crate::driver::cookie::qrcode::{QRCODE_APPS, QrCodeAuthClient};
use crate::driver::open_api::{OpenApiDriver, OpenTokenState};
use crate::store::CloudEntry;
use crate::workers::bulk_strm::{BulkStrmRequest, run_bulk_strm};
use crate::workers::checkin::run_checkin_once;
use crate::workers::life_events::run_life_events_poll;
use crate::workers::upload::{ManualUploadRequest, enqueue_manual_upload};
use crate::workers::{AppState, now_ms};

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
        .route("/admin/cloud/mkdir", post(cloud_mkdir))
        .route("/admin/cloud/rename", post(cloud_rename))
        .route("/admin/cloud/delete", post(cloud_delete))
        .route("/admin/cloud/refresh-cache", post(cloud_refresh_cache))
        .route("/admin/uploads", get(list_uploads).post(create_upload))
        .route("/admin/uploads/stream", get(stream_uploads))
        .route("/admin/strm/tasks", get(list_strm_tasks))
        .route("/admin/strm/generate", post(generate_strm))
        .route("/admin/checkin/status", get(checkin_status))
        .route("/admin/checkin/run", post(checkin_run))
        .route("/admin/checkin/history", get(checkin_history))
        .route("/admin/life-events/status", get(life_events_status))
        .route("/admin/life-events/enable", post(life_events_enable))
        .route("/admin/life-events/poll", post(life_events_poll))
        .route("/admin/life-events/list", get(life_events_list))
        .with_state(state)
}

type ApiResult = Result<Json<serde_json::Value>, (StatusCode, Json<serde_json::Value>)>;

fn err_json(status: StatusCode, msg: impl ToString) -> (StatusCode, Json<serde_json::Value>) {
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
    pub media_exts: Option<Vec<String>>,
    #[serde(default)]
    pub subtitle_exts: Option<Vec<String>>,
    #[serde(default)]
    pub delete_guard_ratio: Option<f64>,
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
    if let Some(exts) = req.media_exts {
        next.strm.media_exts = exts;
    }
    if let Some(exts) = req.subtitle_exts {
        next.strm.subtitle_exts = exts;
    }
    if let Some(ratio) = req.delete_guard_ratio {
        next.strm.delete_guard_ratio = ratio.clamp(0.01, 1.0);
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

async fn open_qr_start(State(state): State<AppState>) -> ApiResult {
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
    let session = tmp
        .start_pkce_qr()
        .await
        .map_err(|e| err_json(StatusCode::BAD_GATEWAY, e))?;
    state
        .open_qr_verifiers
        .write()
        .await
        .insert(session.uid.clone(), session.verifier.clone());
    Ok(Json(serde_json::json!({
        "uid": session.uid,
        "time": session.time,
        "sign": session.sign,
        "qrcode": session.qrcode,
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
    source: String,
}

fn default_zero() -> String {
    "0".into()
}

async fn cloud_list(State(state): State<AppState>, Query(q): Query<CloudListQuery>) -> ApiResult {
    if q.source.eq_ignore_ascii_case("db") {
        let items = state
            .catalog_db
            .list_children(&q.cid)
            .map_err(|e| err_json(StatusCode::INTERNAL_SERVER_ERROR, e))?;
        return Ok(Json(serde_json::json!({ "source": "db", "items": items })));
    }
    let objs = state
        .driver
        .list(&q.cid)
        .await
        .map_err(|e| err_json(StatusCode::BAD_GATEWAY, e))?;
    let now = now_ms();
    let base = q.parent_path.trim_end_matches('/');
    let entries: Vec<CloudEntry> = objs
        .into_iter()
        .map(|o| {
            let path = if base.is_empty() || base == "/" {
                format!("/{}", o.name)
            } else {
                format!("{base}/{}", o.name)
            };
            CloudEntry {
                file_id: o.id,
                parent_id: o.parent_id,
                name: o.name,
                path,
                is_dir: o.is_dir,
                size: o.size,
                sha1: o.sha1,
                pick_code: o.pick_code,
                updated_at: if o.updated_at > 0 { o.updated_at } else { now },
            }
        })
        .collect();
    let _ = state.catalog_db.upsert_batch(&entries);
    Ok(Json(serde_json::json!({ "source": "api", "items": entries })))
}

#[derive(Deserialize)]
struct MkdirReq {
    path: String,
}

async fn cloud_mkdir(State(state): State<AppState>, Json(req): Json<MkdirReq>) -> ApiResult {
    let cid = state
        .driver
        .mkdirs(&req.path)
        .await
        .map_err(|e| err_json(StatusCode::BAD_GATEWAY, e))?;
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
    Ok(Json(serde_json::json!({ "ok": true })))
}

#[derive(Deserialize)]
struct DeleteReq {
    file_ids: Vec<String>,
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
    Ok(Json(serde_json::json!({ "ok": true })))
}

async fn cloud_refresh_cache(State(state): State<AppState>) -> Json<serde_json::Value> {
    state.driver.link_cache.clear().await;
    Json(serde_json::json!({ "ok": true }))
}

#[derive(Deserialize)]
struct LimitQuery {
    limit: Option<usize>,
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

async fn checkin_status(State(state): State<AppState>) -> ApiResult {
    let caps = state.driver.capabilities().await;
    let cfg = state.config.read().await.checkin.clone();
    let history = state.state_db.list_checkin_history(10).unwrap_or_default();
    Ok(Json(serde_json::json!({
        "supported": caps.can_checkin,
        "note": caps.checkin_note,
        "config": cfg,
        "latest": history.first(),
        "history": history,
    })))
}

async fn checkin_run(State(state): State<AppState>) -> ApiResult {
    let outcome = run_checkin_once(&state)
        .await
        .map_err(|e| err_json(StatusCode::BAD_GATEWAY, e))?;
    Ok(Json(serde_json::to_value(outcome).unwrap_or_default()))
}

async fn checkin_history(State(state): State<AppState>, Query(q): Query<LimitQuery>) -> ApiResult {
    let items = state
        .state_db
        .list_checkin_history(q.limit.unwrap_or(30))
        .map_err(|e| err_json(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    Ok(Json(serde_json::json!({ "items": items })))
}

async fn life_events_status(State(state): State<AppState>) -> ApiResult {
    let caps = state.driver.capabilities().await;
    let cfg = state.config.read().await.life_events.clone();
    let (cursor, last_poll_at) = state.state_db.life_event_cursor().unwrap_or((0, 0));
    Ok(Json(serde_json::json!({
        "supported": caps.can_life_events,
        "note": caps.life_events_note,
        "config": cfg,
        "last_event_id": cursor,
        "last_poll_at": last_poll_at,
    })))
}

async fn life_events_enable(State(state): State<AppState>) -> ApiResult {
    let app = state.config.read().await.life_events.app.clone();
    state
        .driver
        .enable_life_events(&app)
        .await
        .map_err(|e| err_json(StatusCode::BAD_GATEWAY, e))?;
    let mut next = state.config.read().await.clone();
    next.life_events.enabled = true;
    state
        .save_and_reload_config(next)
        .await
        .map_err(|e| err_json(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    Ok(Json(serde_json::json!({ "ok": true })))
}

async fn life_events_poll(State(state): State<AppState>) -> ApiResult {
    let summary = run_life_events_poll(&state)
        .await
        .map_err(|e| err_json(StatusCode::BAD_GATEWAY, e))?;
    Ok(Json(serde_json::to_value(summary).unwrap_or_default()))
}

async fn life_events_list(State(state): State<AppState>, Query(q): Query<LimitQuery>) -> ApiResult {
    let items = state
        .state_db
        .list_life_events(q.limit.unwrap_or(100))
        .map_err(|e| err_json(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    Ok(Json(serde_json::json!({ "items": items })))
}
