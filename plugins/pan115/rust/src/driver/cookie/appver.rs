//! Dynamic 115 web/chrome `appVer` fetching with safe fallback.

use std::sync::{OnceLock, RwLock};
use std::time::Duration;

pub const DEFAULT_APP_VER: &str = "35.6.0.3";
pub const MD5_SALT: &str = "Qclm8MGWUv59TnrR0XPg";
const APP_VERSION_URL: &str = "https://appversion.115.com/1/web/1.0/api/chrome";

fn holder() -> &'static RwLock<String> {
    static APP_VER: OnceLock<RwLock<String>> = OnceLock::new();
    APP_VER.get_or_init(|| RwLock::new(DEFAULT_APP_VER.to_string()))
}

pub fn current_app_ver() -> String {
    holder()
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
}

pub fn browser_user_agent() -> String {
    format!("Mozilla/5.0 115Browser/{}", current_app_ver())
}

pub async fn refresh_app_ver(client: &reqwest::Client) -> bool {
    let resp = client
        .get(APP_VERSION_URL)
        .timeout(Duration::from_secs(15))
        .send()
        .await;
    let Ok(resp) = resp else { return false };
    let Ok(json) = resp.json::<serde_json::Value>().await else {
        return false;
    };
    let ver = json
        .pointer("/data/win/version_code")
        .or_else(|| json.pointer("/data/mac/version_code"))
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty());
    if let Some(v) = ver {
        *holder().write().unwrap_or_else(|e| e.into_inner()) = v.to_string();
        return true;
    }
    false
}
