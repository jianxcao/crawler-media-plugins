//! Public playback endpoints `/play/{pick_code}?sig=...` and `/play/_path?path=...&sig=...`
//! supporting 302 redirect and streaming proxy.

use axum::Router;
use axum::body::Body;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, HeaderValue, Response, StatusCode, header};
use axum::response::IntoResponse;
use axum::routing::get;
use serde::Deserialize;

use crate::config::{Pan115Config, PlayMode};
use crate::driver::DriverError;
use crate::workers::{AppState, verify_strm_sig};

#[derive(Deserialize)]
pub struct PlayQuery {
    #[serde(default)]
    pub sig: String,
    #[serde(default)]
    pub mode: Option<String>,
}

#[derive(Deserialize)]
pub struct PlayByPathQuery {
    #[serde(default)]
    pub path: String,
    #[serde(default)]
    pub sig: String,
    #[serde(default)]
    pub mode: Option<String>,
}

pub fn router(state: AppState) -> Router {
    Router::new()
        .route("/play/_path", get(handle_play_by_path).head(handle_play_by_path))
        .route("/play/{pick_code}", get(handle_play).head(handle_play))
        .route(
            "/api/v1/plugins/{plugin_id}/public/play/_path",
            get(handle_public_alias_play_by_path).head(handle_public_alias_play_by_path),
        )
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

async fn handle_public_alias_play_by_path(
    State(state): State<AppState>,
    Path(plugin_id): Path<String>,
    Query(query): Query<PlayByPathQuery>,
    headers: HeaderMap,
) -> Response<Body> {
    if plugin_id != state.env.plugin_id && plugin_id != "cm.pan115" {
        return (StatusCode::NOT_FOUND, "unknown plugin id").into_response();
    }
    handle_play_by_path(State(state), Query(query), headers).await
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
    serve_pick_code_playback(&state, &cfg, &pick_code, query.mode.as_deref(), &headers).await
}

async fn handle_play_by_path(
    State(state): State<AppState>,
    Query(query): Query<PlayByPathQuery>,
    headers: HeaderMap,
) -> Response<Body> {
    let trimmed = query.path.trim().trim_matches('/');
    if trimmed.is_empty() {
        return (StatusCode::BAD_REQUEST, "missing path").into_response();
    }
    let norm_path = format!("/{trimmed}");
    let cfg = state.config.read().await.clone();
    if !verify_strm_sig(&cfg.strm.sign_secret, &norm_path, &query.sig) {
        return (StatusCode::FORBIDDEN, "invalid or missing signature").into_response();
    }
    let pick_code = match state.catalog_db.get_by_path(&norm_path) {
        Ok(Some(entry)) if !entry.pick_code.trim().is_empty() => entry.pick_code,
        _ => match state.driver.resolve_path_to_entry(&norm_path).await {
            Ok(entry) if !entry.pick_code.trim().is_empty() => {
                let pc = entry.pick_code.clone();
                let _ = state.catalog_db.upsert_batch(&[entry]);
                pc
            }
            Ok(_) => {
                return (StatusCode::NOT_FOUND, "resolved entry has empty pick_code")
                    .into_response();
            }
            Err(DriverError::NotFound(msg)) => {
                return (StatusCode::NOT_FOUND, msg).into_response();
            }
            Err(DriverError::NotConfigured(msg)) => {
                return (StatusCode::SERVICE_UNAVAILABLE, msg).into_response();
            }
            Err(err) => {
                tracing::warn!(path = %norm_path, error = %err, "failed to resolve cloud path for playback");
                return (StatusCode::BAD_GATEWAY, err.to_string()).into_response();
            }
        },
    };
    serve_pick_code_playback(&state, &cfg, &pick_code, query.mode.as_deref(), &headers).await
}

async fn serve_pick_code_playback(
    state: &AppState,
    cfg: &Pan115Config,
    pick_code: &str,
    mode_override: Option<&str>,
    headers: &HeaderMap,
) -> Response<Body> {
    let client_ua = headers
        .get(header::USER_AGENT)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("Mozilla/5.0")
        .to_string();

    let link = match state.driver.resolve_download_link(pick_code, &client_ua).await {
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

    let effective_mode = match mode_override.map(str::to_ascii_lowercase).as_deref() {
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
        PlayMode::Proxy => proxy_stream(state, &link.url, &client_ua, headers).await,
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

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::sync::Arc;

    use axum::Json;
    use crawler_process_plugin_sdk::{ListenTarget, PluginRuntimeEnv};
    use tokio::net::TcpListener;

    use super::*;
    use crate::driver::cookie::{CookieDriver, CookieEndpoints};
    use crate::driver::cookie::m115;
    use crate::store::CloudEntry;
    use crate::workers::compute_strm_sig;

    #[tokio::test]
    async fn play_by_path_verifies_sig_and_redirects_via_catalog_db() {
        let tmp = tempfile::tempdir().unwrap();
        let app = Router::new().route(
            "/app/chrome/downurl",
            axum::routing::post(|axum::extract::Form(form): axum::extract::Form<Vec<(String, String)>>| async move {
                let data = form.iter().find(|(k, _)| k == "data").unwrap().1.clone();
                let key = m115::generate_key();
                let _ = data;
                let _ = key;
                Json(serde_json::json!({ "state": false, "errno": 99, "msg": "mock" }))
            }),
        );
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let env = PluginRuntimeEnv {
            plugin_id: "cm.pan115".into(),
            version: "1.0.4".into(),
            generation: 1,
            listen: ListenTarget::Tcp("127.0.0.1:0".parse().unwrap()),
            data_dir: tmp.path().to_path_buf(),
            writable_dirs: BTreeMap::new(),
            library_roots: Vec::new(),
        };
        let state = AppState::init(env).await.unwrap();
        let secret = state.config.read().await.strm.sign_secret.clone();
        state
            .catalog_db
            .upsert_batch(&[CloudEntry {
                file_id: "f1".into(),
                parent_id: "d1".into(),
                name: "Demo.mkv".into(),
                path: "/test/Demo.mkv".into(),
                is_dir: false,
                size: 1024,
                sha1: String::new(),
                pick_code: "pc_demo".into(),
                updated_at: 10,
            }])
            .unwrap();
        let drv = CookieDriver::with_endpoints(
            reqwest::Client::new(),
            "UID=1; CID=2; SEID=3".into(),
            CookieEndpoints {
                webapi_base: base.clone(),
                proapi_base: base,
                ..CookieEndpoints::default()
            },
        );
        state.driver.set_drivers_for_test(Some(Arc::new(drv)), None).await;
        state
            .driver
            .link_cache
            .put(
                "pc_demo",
                "TestUA/1.0",
                crate::driver::DownloadLink {
                    url: "https://cdn.example.invalid/demo.mkv".into(),
                    file_name: "Demo.mkv".into(),
                    file_size: 1024,
                    ua_used: "TestUA/1.0".into(),
                },
                std::time::Duration::from_secs(60),
            )
            .await;

        let mut hdrs = HeaderMap::new();
        hdrs.insert(header::USER_AGENT, HeaderValue::from_static("TestUA/1.0"));

        let bad = handle_play_by_path(
            State(state.clone()),
            Query(PlayByPathQuery {
                path: "/test/Demo.mkv".into(),
                sig: "deadbeef".into(),
                mode: None,
            }),
            hdrs.clone(),
        )
        .await;
        assert_eq!(bad.status(), StatusCode::FORBIDDEN);

        let good_sig = compute_strm_sig(&secret, "/test/Demo.mkv");
        let ok = handle_play_by_path(
            State(state),
            Query(PlayByPathQuery {
                path: "/test/Demo.mkv".into(),
                sig: good_sig,
                mode: Some("redirect".into()),
            }),
            hdrs,
        )
        .await;
        assert_eq!(ok.status(), StatusCode::FOUND);
        assert_eq!(
            ok.headers().get(header::LOCATION).unwrap().to_str().unwrap(),
            "https://cdn.example.invalid/demo.mkv"
        );
    }
}
