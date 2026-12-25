//! Admin authentication routes (Cookie QR/manual/raw copy & Open API PKCE QR/refresh).

use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;

use crate::driver::cookie::qrcode::{QRCODE_APPS, QrCodeAuthClient};
use crate::driver::open_api::{OpenApiDriver, OpenTokenState};
use crate::workers::AppState;

use super::admin::{ApiResult, err_json};

pub fn router(state: AppState) -> Router {
    Router::new()
        .route("/admin/auth/cookie/apps", get(cookie_qr_apps))
        .route("/admin/auth/cookie/qr/start", post(cookie_qr_start))
        .route("/admin/auth/cookie/qr/status", get(cookie_qr_status))
        .route("/admin/auth/cookie/qr/exchange", post(cookie_qr_exchange))
        .route("/admin/auth/cookie/set", post(cookie_set))
        .route("/admin/auth/cookie/raw", get(cookie_raw))
        .route("/admin/auth/open/qr/start", post(open_qr_start))
        .route("/admin/auth/open/qr/status", get(open_qr_status))
        .route("/admin/auth/open/qr/exchange", post(open_qr_exchange))
        .route("/admin/auth/open/refresh", post(open_refresh))
        .with_state(state)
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

async fn cookie_raw(State(state): State<AppState>) -> ApiResult {
    let cookie = state.config.read().await.cookie.cookie.clone();
    Ok(Json(serde_json::json!({ "cookie": cookie })))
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
