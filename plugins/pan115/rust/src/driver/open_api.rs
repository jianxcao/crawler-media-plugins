//! 115 Open API driver (PKCE OAuth, single-lock refresh rotation, upload with 128 KiB preHash, 302 downurl).

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use base64::{Engine, engine::general_purpose::STANDARD};
use rand::RngCore;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::sync::{Mutex, RwLock};

use super::oss::{OssCredentials, OssUploadParams, upload_simple_or_multipart};
use super::rate_limit::HostRateLimiter;
use super::{
    CloudObject, DownloadLink, DriverError, SpaceInfo, UploadOutcome, hash_file_range_sha1,
    hash_file_sha1, json_state_ok, json_val_to_i64, json_val_to_string,
};

const TOKEN_REFRESH_SKEW_SECS: i64 = 300;
const PRE_HASH_BYTES: usize = 128 * 1024;

#[derive(Clone, Debug)]
pub struct OpenApiEndpoints {
    pub passport_base: String,
    pub proapi_base: String,
    pub qrcode_base: String,
}

impl Default for OpenApiEndpoints {
    fn default() -> Self {
        Self {
            passport_base: "https://passportapi.115.com".into(),
            proapi_base: "https://proapi.115.com".into(),
            qrcode_base: "https://qrcodeapi.115.com".into(),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct OpenTokenState {
    pub access_token: String,
    pub refresh_token: String,
    pub expires_at: i64,
}

#[derive(Clone, Debug, Serialize)]
pub struct OpenQrSession {
    pub uid: String,
    pub time: i64,
    pub sign: String,
    pub qrcode: String,
    pub verifier: String,
}

pub type TokenRefreshedCallback = Arc<dyn Fn(OpenTokenState) + Send + Sync>;

pub struct OpenApiDriver {
    client: Client,
    pub app_id: String,
    endpoints: OpenApiEndpoints,
    tokens: Arc<RwLock<OpenTokenState>>,
    /// Serializes `refresh_token` rotation so concurrent callers never invalidate the 1-year token.
    refresh_lock: Arc<Mutex<()>>,
    on_refreshed: Option<TokenRefreshedCallback>,
    rate_limiter: Option<Arc<HostRateLimiter>>,
}

impl OpenApiDriver {
    pub fn new(
        client: Client,
        app_id: String,
        tokens: OpenTokenState,
        on_refreshed: Option<TokenRefreshedCallback>,
    ) -> Self {
        Self::with_endpoints(client, app_id, tokens, OpenApiEndpoints::default(), on_refreshed)
    }

    pub fn with_endpoints(
        client: Client,
        app_id: String,
        tokens: OpenTokenState,
        endpoints: OpenApiEndpoints,
        on_refreshed: Option<TokenRefreshedCallback>,
    ) -> Self {
        Self {
            client,
            app_id,
            endpoints,
            tokens: Arc::new(RwLock::new(tokens)),
            refresh_lock: Arc::new(Mutex::new(())),
            on_refreshed,
            rate_limiter: None,
        }
    }

    pub fn with_rate_limiter(mut self, limiter: Arc<HostRateLimiter>) -> Self {
        self.rate_limiter = Some(limiter);
        self
    }

    async fn pace(&self, url: &str) {
        if let Some(limiter) = &self.rate_limiter {
            limiter.wait_for_url(url).await;
        }
    }

    pub async fn start_pkce_qr(&self) -> Result<OpenQrSession, DriverError> {
        let mut raw = [0u8; 32];
        rand::thread_rng().fill_bytes(&mut raw);
        let verifier = hex::encode(raw);
        let challenge = generate_code_challenge(&verifier);
        let url = format!("{}/open/authDeviceCode", self.endpoints.passport_base);
        let json: serde_json::Value = self
            .client
            .post(url)
            .form(&[
                ("client_id", self.app_id.as_str()),
                ("code_challenge", challenge.as_str()),
                ("code_challenge_method", "sha256"),
            ])
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        if !json.get("state").is_some_and(json_state_ok) {
            return Err(DriverError::Api {
                code: json.get("code").map(json_val_to_i64).unwrap_or(-1),
                message: json
                    .get("message")
                    .and_then(|v| v.as_str())
                    .unwrap_or("authDeviceCode failed")
                    .to_string(),
            });
        }
        let d = &json["data"];
        Ok(OpenQrSession {
            uid: d.get("uid").map(json_val_to_string).unwrap_or_default(),
            time: d.get("time").map(json_val_to_i64).unwrap_or(0),
            sign: d.get("sign").map(json_val_to_string).unwrap_or_default(),
            qrcode: d.get("qrcode").map(json_val_to_string).unwrap_or_default(),
            verifier,
        })
    }

    pub async fn poll_qr_status(&self, uid: &str, time: i64, sign: &str) -> Result<(i32, String), DriverError> {
        let url = format!("{}/get/status/", self.endpoints.qrcode_base);
        let resp = match self
            .client
            .get(url)
            .query(&[("uid", uid), ("time", &time.to_string()), ("sign", sign)])
            .timeout(Duration::from_secs(12))
            .send()
            .await
        {
            Ok(r) => r,
            Err(e) if e.is_timeout() => {
                return Ok((0, "等待扫码中".into()));
            }
            Err(e) => return Err(DriverError::Http(e)),
        };
        let json: serde_json::Value = resp.error_for_status()?.json().await?;
        let status = json.pointer("/data/status").map(json_val_to_i64).unwrap_or(0) as i32;
        let msg = json
            .pointer("/data/msg")
            .or_else(|| json.get("msg"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        Ok((status, msg))
    }

    pub async fn exchange_device_code(&self, uid: &str, verifier: &str) -> Result<OpenTokenState, DriverError> {
        let url = format!("{}/open/deviceCodeToToken", self.endpoints.passport_base);
        let json: serde_json::Value = self
            .client
            .post(url)
            .form(&[("uid", uid), ("code_verifier", verifier)])
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        if !json.get("state").is_some_and(json_state_ok) {
            return Err(DriverError::Api {
                code: json.get("code").map(json_val_to_i64).unwrap_or(-1),
                message: "deviceCodeToToken failed".into(),
            });
        }
        let d = &json["data"];
        let expires_in = d.get("expires_in").map(json_val_to_i64).unwrap_or(7200);
        let next = OpenTokenState {
            access_token: d.get("access_token").map(json_val_to_string).unwrap_or_default(),
            refresh_token: d.get("refresh_token").map(json_val_to_string).unwrap_or_default(),
            expires_at: chrono::Utc::now().timestamp() + expires_in,
        };
        *self.tokens.write().await = next.clone();
        if let Some(cb) = &self.on_refreshed {
            cb(next.clone());
        }
        Ok(next)
    }

    fn expiring_soon(state: &OpenTokenState) -> bool {
        state.expires_at <= 0
            || chrono::Utc::now().timestamp() + TOKEN_REFRESH_SKEW_SECS >= state.expires_at
    }

    pub async fn ensure_access_token(&self) -> Result<String, DriverError> {
        {
            let snap = self.tokens.read().await;
            if !snap.access_token.is_empty() && !Self::expiring_soon(&snap) {
                return Ok(snap.access_token.clone());
            }
        }
        let _guard = self.refresh_lock.lock().await;
        {
            let snap = self.tokens.read().await;
            if !snap.access_token.is_empty() && !Self::expiring_soon(&snap) {
                return Ok(snap.access_token.clone());
            }
        }
        self.refresh_token_locked().await
    }

    pub async fn refresh_token_now(&self) -> Result<OpenTokenState, DriverError> {
        let _guard = self.refresh_lock.lock().await;
        let _ = self.refresh_token_locked().await?;
        Ok(self.tokens.read().await.clone())
    }

    async fn refresh_token_locked(&self) -> Result<String, DriverError> {
        let cur_rt = self.tokens.read().await.refresh_token.trim().to_string();
        if cur_rt.is_empty() {
            return Err(DriverError::Unauthorized("open api refresh_token is empty".into()));
        }
        let url = format!("{}/open/refreshToken", self.endpoints.passport_base);
        let json: serde_json::Value = self
            .client
            .post(url)
            .form(&[("refresh_token", cur_rt.as_str())])
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        if !json.get("state").is_some_and(json_state_ok) {
            return Err(DriverError::Api {
                code: json.get("code").map(json_val_to_i64).unwrap_or(-1),
                message: json
                    .get("message")
                    .and_then(|v| v.as_str())
                    .unwrap_or("refreshToken failed")
                    .to_string(),
            });
        }
        let d = &json["data"];
        let access = d.get("access_token").map(json_val_to_string).unwrap_or_default();
        if access.is_empty() {
            return Err(DriverError::Protocol("refreshToken returned empty access_token".into()));
        }
        let refresh = d
            .get("refresh_token")
            .map(json_val_to_string)
            .filter(|s| !s.is_empty())
            .unwrap_or(cur_rt);
        let expires_in = d.get("expires_in").map(json_val_to_i64).unwrap_or(7200);
        let next = OpenTokenState {
            access_token: access.clone(),
            refresh_token: refresh,
            expires_at: chrono::Utc::now().timestamp() + expires_in,
        };
        *self.tokens.write().await = next.clone();
        if let Some(cb) = &self.on_refreshed {
            cb(next);
        }
        Ok(access)
    }

    pub async fn list(&self, parent_id: &str) -> Result<Vec<CloudObject>, DriverError> {
        let token = self.ensure_access_token().await?;
        let cid = if parent_id.trim().is_empty() { "0" } else { parent_id.trim() };
        let url = format!("{}/open/ufile/files", self.endpoints.proapi_base);
        let mut out = Vec::new();
        let mut offset = 0usize;
        let limit = 1000usize;
        loop {
            self.pace(&url).await;
            let json: serde_json::Value = self
                .client
                .get(&url)
                .bearer_auth(&token)
                .query(&[
                    ("cid", cid),
                    ("show_dir", "1"),
                    ("offset", &offset.to_string()),
                    ("limit", &limit.to_string()),
                ])
                .send()
                .await?
                .error_for_status()?
                .json()
                .await?;
            if !json.get("state").is_some_and(json_state_ok) {
                return Err(DriverError::Api {
                    code: json.get("code").map(json_val_to_i64).unwrap_or(-1),
                    message: json
                        .get("message")
                        .and_then(|v| v.as_str())
                        .unwrap_or("open list failed")
                        .to_string(),
                });
            }
            let arr = json
                .get("data")
                .and_then(|v| v.as_array())
                .map(Vec::as_slice)
                .unwrap_or(&[]);
            for item in arr {
                let is_dir = item.get("fc").map(json_val_to_i64).unwrap_or(1) == 0;
                out.push(CloudObject {
                    id: item.get("fid").map(json_val_to_string).unwrap_or_default(),
                    parent_id: cid.to_string(),
                    name: item.get("fn").and_then(|v| v.as_str()).unwrap_or("").to_string(),
                    is_dir,
                    size: item.get("fs").map(json_val_to_i64).unwrap_or(0).max(0) as u64,
                    sha1: item.get("sha1").and_then(|v| v.as_str()).unwrap_or("").to_string(),
                    pick_code: item.get("pc").and_then(|v| v.as_str()).unwrap_or("").to_string(),
                    updated_at: item.get("upt").map(json_val_to_i64).unwrap_or(0),
                });
            }
            if arr.len() < limit {
                break;
            }
            offset += arr.len();
        }
        Ok(out)
    }

    pub async fn create_folder(&self, parent_id: &str, name: &str) -> Result<String, DriverError> {
        let token = self.ensure_access_token().await?;
        let pid = if parent_id.trim().is_empty() { "0" } else { parent_id.trim() };
        let url = format!("{}/open/folder/add", self.endpoints.proapi_base);
        let json: serde_json::Value = self
            .client
            .post(url)
            .bearer_auth(&token)
            .form(&[("pid", pid), ("file_name", name)])
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        if !json.get("state").is_some_and(json_state_ok) {
            let code = json.get("code").map(json_val_to_i64).unwrap_or(-1);
            if code == 20004
                && let Some(existing) = self
                    .list(pid)
                    .await?
                    .into_iter()
                    .find(|o| o.is_dir && o.name == name)
            {
                return Ok(existing.id);
            }
            return Err(DriverError::Api {
                code,
                message: json
                    .get("message")
                    .and_then(|v| v.as_str())
                    .unwrap_or("open create_folder failed")
                    .to_string(),
            });
        }
        Ok(json.pointer("/data/file_id").map(json_val_to_string).unwrap_or_default())
    }

    pub async fn mkdirs(&self, cloud_path: &str) -> Result<String, DriverError> {
        let mut cur_id = "0".to_string();
        for seg in cloud_path.split('/').filter(|s| !s.trim().is_empty()) {
            let children = self.list(&cur_id).await?;
            if let Some(existing) = children.into_iter().find(|o| o.is_dir && o.name == seg) {
                cur_id = existing.id;
            } else {
                cur_id = self.create_folder(&cur_id, seg).await?;
            }
        }
        Ok(cur_id)
    }

    pub async fn rename(&self, file_id: &str, new_name: &str) -> Result<(), DriverError> {
        let token = self.ensure_access_token().await?;
        let url = format!("{}/open/ufile/update", self.endpoints.proapi_base);
        let json: serde_json::Value = self
            .client
            .post(url)
            .bearer_auth(&token)
            .form(&[("file_id", file_id), ("file_name", new_name)])
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        if !json.get("state").is_some_and(json_state_ok) {
            return Err(DriverError::Api {
                code: json.get("code").map(json_val_to_i64).unwrap_or(-1),
                message: "open rename failed".into(),
            });
        }
        Ok(())
    }

    pub async fn delete(&self, file_ids: &[String]) -> Result<(), DriverError> {
        if file_ids.is_empty() {
            return Ok(());
        }
        let token = self.ensure_access_token().await?;
        let url = format!("{}/open/ufile/delete", self.endpoints.proapi_base);
        self.pace(&url).await;
        let joined = file_ids.join(",");
        let json: serde_json::Value = self
            .client
            .post(url)
            .bearer_auth(&token)
            .form(&[("file_ids", joined.as_str())])
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        if !json.get("state").is_some_and(json_state_ok) {
            return Err(DriverError::Api {
                code: json.get("code").map(json_val_to_i64).unwrap_or(-1),
                message: "open delete failed".into(),
            });
        }
        Ok(())
    }

    pub async fn move_files(&self, to_cid: &str, file_ids: &[String]) -> Result<(), DriverError> {
        if file_ids.is_empty() {
            return Ok(());
        }
        let pid = if to_cid.trim().is_empty() { "0" } else { to_cid.trim() };
        let token = self.ensure_access_token().await?;
        let url = format!("{}/open/ufile/move", self.endpoints.proapi_base);
        self.pace(&url).await;
        let joined = file_ids.join(",");
        let json: serde_json::Value = self
            .client
            .post(&url)
            .bearer_auth(&token)
            .form(&[("to_cid", pid), ("file_ids", joined.as_str())])
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        if !json.get("state").is_some_and(json_state_ok) {
            return Err(DriverError::Api {
                code: json.get("code").map(json_val_to_i64).unwrap_or(-1),
                message: json
                    .get("message")
                    .and_then(|v| v.as_str())
                    .unwrap_or("open move failed")
                    .to_string(),
            });
        }
        Ok(())
    }

    pub async fn copy_files(&self, to_cid: &str, file_ids: &[String]) -> Result<(), DriverError> {
        if file_ids.is_empty() {
            return Ok(());
        }
        let pid = if to_cid.trim().is_empty() { "0" } else { to_cid.trim() };
        let token = self.ensure_access_token().await?;
        let url = format!("{}/open/ufile/copy", self.endpoints.proapi_base);
        self.pace(&url).await;
        let joined = file_ids.join(",");
        let json: serde_json::Value = self
            .client
            .post(&url)
            .bearer_auth(&token)
            .form(&[("pid", pid), ("file_id", joined.as_str())])
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        if !json.get("state").is_some_and(json_state_ok) {
            return Err(DriverError::Api {
                code: json.get("code").map(json_val_to_i64).unwrap_or(-1),
                message: json
                    .get("message")
                    .and_then(|v| v.as_str())
                    .unwrap_or("open copy failed")
                    .to_string(),
            });
        }
        Ok(())
    }

    pub async fn space_info(&self) -> Result<SpaceInfo, DriverError> {
        let token = self.ensure_access_token().await?;
        let url = format!("{}/open/user/info", self.endpoints.proapi_base);
        self.pace(&url).await;
        let json: serde_json::Value = self
            .client
            .get(&url)
            .bearer_auth(&token)
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        if !json.get("state").is_some_and(json_state_ok) {
            return Err(DriverError::Api {
                code: json.get("code").map(json_val_to_i64).unwrap_or(-1),
                message: json
                    .get("message")
                    .and_then(|v| v.as_str())
                    .unwrap_or("open user/info failed")
                    .to_string(),
            });
        }
        let d = &json["data"];
        let total = d
            .pointer("/rt_space_info/all_total/size")
            .map(json_val_to_i64)
            .unwrap_or(0)
            .max(0) as u64;
        let used = d
            .pointer("/rt_space_info/all_use/size")
            .map(json_val_to_i64)
            .unwrap_or(0)
            .max(0) as u64;
        let remain = d
            .pointer("/rt_space_info/all_remain/size")
            .map(json_val_to_i64)
            .unwrap_or_else(|| (total.saturating_sub(used)) as i64)
            .max(0) as u64;
        let user_name = d
            .get("user_name")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let vip = d
            .pointer("/vip_info/level_name")
            .and_then(|v| v.as_str())
            .is_some_and(|s| !s.trim().is_empty());
        Ok(SpaceInfo {
            total_bytes: total,
            used_bytes: used,
            remain_bytes: remain,
            user_name,
            vip,
            source: "open_api".into(),
        })
    }

    pub async fn download_url_with_ua(
        &self,
        pick_code: &str,
        client_ua: &str,
    ) -> Result<DownloadLink, DriverError> {
        let token = self.ensure_access_token().await?;
        let url = format!("{}/open/ufile/downurl", self.endpoints.proapi_base);
        self.pace(&url).await;
        let json: serde_json::Value = self
            .client
            .post(url)
            .bearer_auth(&token)
            .header("User-Agent", client_ua)
            .form(&[("pick_code", pick_code)])
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        if !json.get("state").is_some_and(json_state_ok) {
            return Err(DriverError::Api {
                code: json.get("code").map(json_val_to_i64).unwrap_or(-1),
                message: json
                    .get("message")
                    .and_then(|v| v.as_str())
                    .unwrap_or("open downurl failed")
                    .to_string(),
            });
        }
        let first = json
            .get("data")
            .and_then(|v| v.as_object())
            .and_then(|m| m.values().next())
            .ok_or_else(|| DriverError::NotFound("empty open downurl response".into()))?;
        let dl_url = first
            .pointer("/url/url")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .ok_or_else(|| DriverError::NotFound("missing url in open downurl".into()))?;
        Ok(DownloadLink {
            url: dl_url.to_string(),
            file_name: first.get("file_name").and_then(|v| v.as_str()).unwrap_or("").to_string(),
            file_size: first.get("file_size").map(json_val_to_i64).unwrap_or(0).max(0) as u64,
            ua_used: client_ua.to_string(),
        })
    }

    pub async fn put_file(
        &self,
        parent_id: &str,
        file_path: &Path,
        file_name: &str,
        on_progress: &(dyn Fn(f64) + Send + Sync),
    ) -> Result<UploadOutcome, DriverError> {
        let token = self.ensure_access_token().await?;
        let (file_size, sha1_upper, pre_hash) = hash_file_sha1(file_path, PRE_HASH_BYTES).await?;
        let target = if parent_id.trim().is_empty() {
            "U_1_0".to_string()
        } else if parent_id.starts_with("U_") {
            parent_id.to_string()
        } else {
            format!("U_1_{}", parent_id.trim())
        };
        let mut init_json = self
            .upload_init(&token, file_name, file_size, &target, &sha1_upper, &pre_hash, "", "")
            .await?;
        let mut status = init_json.pointer("/data/status").map(json_val_to_i64).unwrap_or(0);
        if matches!(status, 6..=8) {
            let sign_key = init_json
                .pointer("/data/sign_key")
                .map(json_val_to_string)
                .unwrap_or_default();
            let sign_check = init_json
                .pointer("/data/sign_check")
                .map(json_val_to_string)
                .unwrap_or_default();
            if let Some((s, e)) = sign_check.split_once('-') {
                let start = s.trim().parse::<u64>().unwrap_or(0);
                let end = e.trim().parse::<u64>().unwrap_or(0);
                let sign_val = hash_file_range_sha1(file_path, start, end).await?;
                init_json = self
                    .upload_init(
                        &token,
                        file_name,
                        file_size,
                        &target,
                        &sha1_upper,
                        &pre_hash,
                        &sign_key,
                        &sign_val,
                    )
                    .await?;
                status = init_json.pointer("/data/status").map(json_val_to_i64).unwrap_or(0);
            }
        }
        let d = &init_json["data"];
        if status == 2 {
            on_progress(100.0);
            return Ok(UploadOutcome {
                file_id: d.get("file_id").map(json_val_to_string).unwrap_or_default(),
                pick_code: d.get("pick_code").map(json_val_to_string).unwrap_or_default(),
                name: file_name.to_string(),
                size: file_size,
                sha1: sha1_upper,
                rapid_hit: true,
            });
        }
        let bucket = d.get("bucket").map(json_val_to_string).unwrap_or_default();
        let object = d.get("object").map(json_val_to_string).unwrap_or_default();
        if bucket.is_empty() || object.is_empty() {
            return Err(DriverError::Api {
                code: status,
                message: format!("open upload init missing bucket/object (status={status})"),
            });
        }
        let oss_creds = self.get_upload_token(&token).await?;
        let cb_raw = d.pointer("/callback/callback").and_then(|v| v.as_str()).unwrap_or("").to_string();
        let cb_var = d.pointer("/callback/callback_var").and_then(|v| v.as_str()).unwrap_or("").to_string();
        let cb = upload_simple_or_multipart(
            &self.client,
            &oss_creds,
            &OssUploadParams {
                bucket,
                object,
                callback: cb_raw,
                callback_var: cb_var,
            },
            file_path,
            file_size,
            on_progress,
        )
        .await?;
        Ok(UploadOutcome {
            file_id: if cb.file_id.is_empty() {
                d.get("file_id").map(json_val_to_string).unwrap_or_default()
            } else {
                cb.file_id
            },
            pick_code: if cb.pick_code.is_empty() {
                d.get("pick_code").map(json_val_to_string).unwrap_or_default()
            } else {
                cb.pick_code
            },
            name: file_name.to_string(),
            size: file_size,
            sha1: sha1_upper,
            rapid_hit: false,
        })
    }

    #[allow(clippy::too_many_arguments)]
    async fn upload_init(
        &self,
        token: &str,
        file_name: &str,
        file_size: u64,
        target: &str,
        file_id: &str,
        pre_id: &str,
        sign_key: &str,
        sign_val: &str,
    ) -> Result<serde_json::Value, DriverError> {
        let url = format!("{}/open/upload/init", self.endpoints.proapi_base);
        let size_str = file_size.to_string();
        let mut form = vec![
            ("file_name", file_name),
            ("file_size", size_str.as_str()),
            ("target", target),
            ("fileid", file_id),
            ("preid", pre_id),
        ];
        if !sign_key.is_empty() && !sign_val.is_empty() {
            form.push(("sign_key", sign_key));
            form.push(("sign_val", sign_val));
        }
        let json: serde_json::Value = self
            .client
            .post(url)
            .bearer_auth(token)
            .form(&form)
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        if !json.get("state").is_some_and(json_state_ok) {
            return Err(DriverError::Api {
                code: json.get("code").map(json_val_to_i64).unwrap_or(-1),
                message: json
                    .get("message")
                    .and_then(|v| v.as_str())
                    .unwrap_or("open upload init failed")
                    .to_string(),
            });
        }
        Ok(json)
    }

    async fn get_upload_token(&self, token: &str) -> Result<OssCredentials, DriverError> {
        let url = format!("{}/open/upload/get_token", self.endpoints.proapi_base);
        let json: serde_json::Value = self
            .client
            .get(url)
            .bearer_auth(token)
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        if !json.get("state").is_some_and(json_state_ok) {
            return Err(DriverError::Api {
                code: json.get("code").map(json_val_to_i64).unwrap_or(-1),
                message: "open upload/get_token failed".into(),
            });
        }
        let d = &json["data"];
        Ok(OssCredentials {
            endpoint: d.get("endpoint").map(json_val_to_string).unwrap_or_default(),
            access_key_id: d.get("AccessKeyId").map(json_val_to_string).unwrap_or_default(),
            access_key_secret: d.get("AccessKeySecret").map(json_val_to_string).unwrap_or_default(),
            security_token: d.get("SecurityToken").map(json_val_to_string).unwrap_or_default(),
        })
    }
}

/// Match `pan-302/drivers/115_open/utils.go::GenerateCodeChallenge`: standard Base64(SHA-256(verifier)).
pub fn generate_code_challenge(verifier: &str) -> String {
    STANDARD.encode(Sha256::digest(verifier.as_bytes()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn code_challenge_uses_standard_base64_sha256() {
        let verifier = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
        let expected = STANDARD.encode(Sha256::digest(verifier.as_bytes()));
        assert_eq!(generate_code_challenge(verifier), expected);
        assert!(expected.ends_with('='));
    }
}
