//! Public playback endpoint `/play/{pick_code}?sig=...` supporting 302 redirect and streaming proxy.

use axum::Router;
use axum::body::Body;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, HeaderValue, Response, StatusCode, header};
use axum::response::IntoResponse;
use axum::routing::get;
use serde::Deserialize;

use crate::config::PlayMode;
use crate::driver::DriverError;
use crate::workers::{AppState, verify_strm_sig};

#[derive(Deserialize)]
pub struct PlayQuery {
    #[serde(default)]
    pub sig: String,
    #[serde(default)]
    pub mode: Option<String>,
}

pub fn router(state: AppState) -> Router {
    Router::new()
        .route("/play/{pick_code}", get(handle_play).head(handle_play))
        .route(
            "/api/v1/plugins/{plugin_id}/public/play/{pick_code}",
            get(handle_public_alias_play).head(handle_public_alias_play),
        )
        .with_state(state)
}

async fn handle_public_alias_play(
    State(state): State<AppState>,
    Path((plugin_id, pick_code)): Path<(String, String)>,
    Query(query): Query<PlayQuery>,
    headers: HeaderMap,
) -> Response<Body> {
    if plugin_id != state.env.plugin_id && plugin_id != "cm.pan115" {
        return (StatusCode::NOT_FOUND, "unknown plugin id").into_response();
    }
    handle_play(State(state), Path(pick_code), Query(query), headers).await
}

async fn handle_play(
    State(state): State<AppState>,
    Path(pick_code): Path<String>,
    Query(query): Query<PlayQuery>,
    headers: HeaderMap,
) -> Response<Body> {
    let cfg = state.config.read().await.clone();
    if !verify_strm_sig(&cfg.strm.sign_secret, &pick_code, &query.sig) {
        return (StatusCode::FORBIDDEN, "invalid or missing signature").into_response();
    }

    let client_ua = headers
        .get(header::USER_AGENT)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("Mozilla/5.0")
        .to_string();

    let link = match state.driver.resolve_download_link(&pick_code, &client_ua).await {
        Ok(l) => l,
        Err(DriverError::NotFound(msg)) => return (StatusCode::NOT_FOUND, msg).into_response(),
        Err(DriverError::NotConfigured(msg)) => {
            return (StatusCode::SERVICE_UNAVAILABLE, msg).into_response();
        }
        Err(DriverError::Unauthorized(msg)) => {
            return (StatusCode::BAD_GATEWAY, msg).into_response();
        }
        Err(err) => {
            tracing::warn!(pick_code = %pick_code, error = %err, "failed to resolve 115 download link");
            return (StatusCode::BAD_GATEWAY, err.to_string()).into_response();
        }
    };

    let effective_mode = match query.mode.as_deref().map(str::to_ascii_lowercase).as_deref() {
        Some("proxy") => PlayMode::Proxy,
        Some("redirect") => PlayMode::Redirect,
        _ => cfg.strm.play_mode,
    };

    match effective_mode {
        PlayMode::Redirect => {
            let Ok(loc) = HeaderValue::from_str(&link.url) else {
                return (StatusCode::BAD_GATEWAY, "invalid upstream redirect url").into_response();
            };
            Response::builder()
                .status(StatusCode::FOUND)
                .header(header::LOCATION, loc)
                .header(header::CACHE_CONTROL, "no-store")
                .body(Body::empty())
                .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
        }
        PlayMode::Proxy => proxy_stream(&state, &link.url, &client_ua, &headers).await,
    }
}

async fn proxy_stream(
    state: &AppState,
    url: &str,
    client_ua: &str,
    incoming: &HeaderMap,
) -> Response<Body> {
    let mut req = state
        .driver
        .client
        .get(url)
        .header(header::USER_AGENT, client_ua);
    if let Some(range) = incoming.get(header::RANGE) {
        req = req.header(header::RANGE, range);
    }
    let resp = match req.send().await {
        Ok(r) => r,
        Err(err) => {
            tracing::warn!(error = %err, "upstream proxy request failed");
            return (StatusCode::BAD_GATEWAY, err.to_string()).into_response();
        }
    };
    let status = StatusCode::from_u16(resp.status().as_u16()).unwrap_or(StatusCode::BAD_GATEWAY);
    let mut builder = Response::builder().status(status);
    for name in [
        header::CONTENT_TYPE,
        header::CONTENT_LENGTH,
        header::CONTENT_RANGE,
        header::ACCEPT_RANGES,
        header::ETAG,
        header::LAST_MODIFIED,
    ] {
        if let Some(val) = resp.headers().get(&name) {
            builder = builder.header(name, val);
        }
    }
    let stream = resp.bytes_stream();
    builder
        .body(Body::from_stream(stream))
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}
