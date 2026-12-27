//! HTTP router assembly for `cm.pan115` over UDS (`.sock`) or standalone TCP.

pub mod admin;
pub mod admin_auth;
pub mod admin_extra;
pub mod play;

use std::sync::atomic::Ordering;

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::routing::{get, post};
use axum::{Json, Router};
use crawler_process_plugin_sdk::{HealthResponse, HealthStatus, HostEvent};

use crate::workers::AppState;
use crate::workers::upload::handle_transfer_completed;

pub fn build_router(state: AppState) -> Router {
    let core = Router::new()
        .route("/healthz", get(health))
        .route("/health", get(health))
        .route("/config", get(admin::get_config).put(admin::update_config))
        .route("/events", post(handle_event))
        .with_state(state.clone());

    core.merge(admin::router(state.clone()))
        .merge(admin_auth::router(state.clone()))
        .merge(admin_extra::router(state.clone()))
        .merge(play::router(state.clone()))
        .merge(state.action_hub.router())
}

async fn health(State(state): State<AppState>) -> Json<HealthResponse> {
    let active_jobs = state.active_jobs.load(Ordering::Relaxed);
    let draining = state.draining.load(Ordering::Relaxed);
    Json(HealthResponse {
        status: if draining {
            HealthStatus::Draining
        } else {
            HealthStatus::Ok
        },
        version: state.env.version.clone(),
        active_jobs,
        drainable: active_jobs == 0,
        detail: None,
    })
}

async fn handle_event(
    State(state): State<AppState>,
    Json(event): Json<HostEvent>,
) -> impl IntoResponse {
    match event {
        HostEvent::TransferCompleted(ev) => {
            let queued_job = match handle_transfer_completed(state, ev).await {
                Ok(id) => id,
                Err(error) => {
                    tracing::error!(%error,"持久化整理事件失败，等待宿主重投");
                    return (
                        StatusCode::SERVICE_UNAVAILABLE,
                        Json(serde_json::json!({"accepted":false})),
                    );
                }
            };
            (
                StatusCode::ACCEPTED,
                Json(serde_json::json!({
                    "accepted": true,
                    "job_id": queued_job,
                })),
            )
        }
        HostEvent::HostLibrariesUpdated(ev) => {
            let count = ev.library_roots.len();
            *state.library_roots.write().await = ev.library_roots;
            tracing::info!(event_id = %ev.event_id, libraries = count, "已更新宿主媒体库根目录快照");
            (
                StatusCode::OK,
                Json(serde_json::json!({
                    "accepted": true,
                    "libraries": count,
                })),
            )
        }
    }
}
