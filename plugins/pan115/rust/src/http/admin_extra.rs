//! Extra admin handlers for share transfer, offline downloads, check-in, and life events.

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;

use super::admin::{ApiResult, LimitQuery, default_zero, err_json, storage_error};
use crate::workers::AppState;
use crate::workers::checkin::run_checkin_once;
use crate::workers::life_events::run_life_events_poll;

pub fn router(state: AppState) -> Router {
    Router::new()
        .route("/admin/share/list", post(share_list))
        .route("/admin/share/save", post(share_save))
        .route("/admin/offline/add", post(offline_add))
        .route("/admin/checkin/status", get(checkin_status))
        .route("/admin/checkin/run", post(checkin_run))
        .route("/admin/checkin/history", get(checkin_history))
        .route("/admin/life-events/status", get(life_events_status))
        .route("/admin/life-events/enable", post(life_events_enable))
        .route("/admin/life-events/disable", post(life_events_disable))
        .route("/admin/life-events/poll", post(life_events_poll))
        .route("/admin/life-events/list", get(life_events_list))
        .route("/admin/logs", get(plugin_logs_list))
        .route("/admin/logs/clear", post(plugin_logs_clear))
        .route(
            "/admin/logs/level",
            get(plugin_logs_level_get).put(plugin_logs_level_set),
        )
        .route("/admin/strm/tasks/{id}", get(get_strm_task))
        .with_state(state)
}

#[derive(Deserialize)]
struct ShareListReq {
    share_url: String,
    #[serde(default)]
    parent_cid: String,
}

async fn share_list(State(state): State<AppState>, Json(req): Json<ShareListReq>) -> ApiResult {
    let items = state
        .driver
        .list_share(&req.share_url, &req.parent_cid)
        .await
        .map_err(|e| err_json(StatusCode::BAD_GATEWAY, e))?;
    Ok(Json(serde_json::json!({ "items": items })))
}

#[derive(Deserialize)]
struct ShareSaveReq {
    share_url: String,
    #[serde(default = "default_zero")]
    target_cid: String,
    #[serde(default)]
    file_ids: Vec<String>,
}

async fn share_save(State(state): State<AppState>, Json(req): Json<ShareSaveReq>) -> ApiResult {
    let saved = state
        .driver
        .save_share(&req.target_cid, &req.share_url, &req.file_ids)
        .await
        .map_err(|e| err_json(StatusCode::BAD_GATEWAY, e))?;
    state
        .dir_cache
        .mark_dir_dirty(&state.catalog_db, &req.target_cid)
        .map_err(|e| err_json(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    Ok(Json(serde_json::json!({ "ok": true, "saved": saved })))
}

#[derive(Deserialize)]
struct OfflineAddReq {
    #[serde(default = "default_zero")]
    target_cid: String,
    urls: Vec<String>,
}

async fn offline_add(State(state): State<AppState>, Json(req): Json<OfflineAddReq>) -> ApiResult {
    let results = state
        .driver
        .add_offline_urls(&req.target_cid, &req.urls)
        .await
        .map_err(|e| err_json(StatusCode::BAD_GATEWAY, e))?;
    Ok(Json(serde_json::json!({ "ok": true, "results": results })))
}

async fn checkin_status(State(state): State<AppState>) -> ApiResult {
    let caps = state.driver.capabilities().await;
    let cfg = state.config.read().await.checkin.clone();
    let history = state
        .state_db
        .list_checkin_history(10)
        .map_err(storage_error)?;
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
    let (cursor, last_poll_at) = state.state_db.life_event_cursor().map_err(storage_error)?;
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
    Ok(Json(serde_json::json!({ "ok": true, "enabled": true })))
}

async fn life_events_disable(State(state): State<AppState>) -> ApiResult {
    let mut next = state.config.read().await.clone();
    next.life_events.enabled = false;
    state
        .save_and_reload_config(next)
        .await
        .map_err(|e| err_json(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    Ok(Json(serde_json::json!({ "ok": true, "enabled": false })))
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

#[derive(Deserialize)]
struct PluginLogsQuery {
    limit: Option<usize>,
    level: Option<String>,
    q: Option<String>,
    since_id: Option<u64>,
}

async fn plugin_logs_list(
    State(state): State<AppState>,
    Query(q): Query<PluginLogsQuery>,
) -> ApiResult {
    let res = state.log_buffer.query(
        q.limit.unwrap_or(200),
        q.level.as_deref(),
        q.q.as_deref(),
        q.since_id,
    );
    Ok(Json(serde_json::to_value(res).unwrap_or_default()))
}

async fn plugin_logs_clear(State(state): State<AppState>) -> ApiResult {
    state.log_buffer.clear();
    Ok(Json(serde_json::json!({ "ok": true })))
}

async fn plugin_logs_level_get(State(state): State<AppState>) -> ApiResult {
    Ok(Json(
        serde_json::json!({ "level": state.log_level.current() }),
    ))
}

#[derive(Deserialize)]
struct SetLogLevelReq {
    level: String,
}

async fn plugin_logs_level_set(
    State(state): State<AppState>,
    Json(req): Json<SetLogLevelReq>,
) -> ApiResult {
    let level = state
        .log_level
        .set_level(&req.level)
        .map_err(|e| err_json(StatusCode::BAD_REQUEST, e))?;
    tracing::info!(level = %level, "已切换运行日志级别");
    Ok(Json(serde_json::json!({ "ok": true, "level": level })))
}

async fn get_strm_task(State(state): State<AppState>, Path(id): Path<String>) -> ApiResult {
    let task = state
        .state_db
        .get_strm_task(&id)
        .map_err(|e| err_json(StatusCode::INTERNAL_SERVER_ERROR, e))?
        .ok_or_else(|| err_json(StatusCode::NOT_FOUND, format!("未找到 STRM 任务：{id}")))?;
    Ok(Json(serde_json::to_value(task).unwrap_or_default()))
}
