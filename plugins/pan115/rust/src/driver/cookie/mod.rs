//! 115 Cookie driver (file ops, directory creation, UA-bound 302 download links).

pub mod appver;
pub mod checkin;
pub mod ec115;
pub mod fast_sync;
pub mod life_events;
pub mod m115;
pub mod qrcode;
pub mod share;
pub mod upload;

use std::sync::Arc;

use reqwest::Client;
use tokio::sync::Mutex;

use super::rate_limit::HostRateLimiter;
use super::{
    CloudObject, DownloadLink, DriverError, SpaceInfo, json_state_ok, json_val_to_i64,
    json_val_to_string,
};

#[derive(Clone, Debug)]
pub struct CookieEndpoints {
    pub webapi_base: String,
    pub proapi_base: String,
    pub passport_base: String,
    pub life_base: String,
    pub checkin_url: String,
    pub upload_init_url: String,
    pub oss_token_url: String,
    pub offline_url: String,
}

impl Default for CookieEndpoints {
    fn default() -> Self {
        Self {
            webapi_base: "https://webapi.115.com".into(),
            proapi_base: "https://proapi.115.com".into(),
            passport_base: "https://passportapi.115.com".into(),
            life_base: "https://life.115.com".into(),
            checkin_url: checkin::DEFAULT_CHECKIN_URL.into(),
            upload_init_url: "https://uplb.115.com/4.0/initupload.php".into(),
            oss_token_url: "https://uplb.115.com/3.0/gettoken.php".into(),
            offline_url: "https://115.com/web/lixian/?ct=lixian&ac=add_task_url".into(),
        }
    }
}

pub struct CookieDriver {
    pub(crate) client: Client,
    pub(crate) cookie: String,
    pub(crate) endpoints: CookieEndpoints,
    user_info: Arc<Mutex<Option<(i64, String)>>>,
    rate_limiter: Option<Arc<HostRateLimiter>>,
}

impl CookieDriver {
    pub fn new(client: Client, cookie: String) -> Self {
        Self::with_endpoints(client, cookie, CookieEndpoints::default())
    }

    pub fn with_endpoints(client: Client, cookie: String, endpoints: CookieEndpoints) -> Self {
        Self {
            client,
            cookie,
            endpoints,
            user_info: Arc::new(Mutex::new(None)),
            rate_limiter: None,
        }
    }

    pub fn with_rate_limiter(mut self, limiter: Arc<HostRateLimiter>) -> Self {
        self.rate_limiter = Some(limiter);
        self
    }

    pub(crate) async fn pace(&self, url: &str) {
        if let Some(limiter) = &self.rate_limiter {
            limiter.wait_for_url(url).await;
        }
    }

    pub async fn ensure_user_info(&self) -> Result<(i64, String), DriverError> {
        let mut guard = self.user_info.lock().await;
        if let Some(info) = guard.as_ref() {
            return Ok(info.clone());
        }
        let check_url = format!("{}/app/1.0/web/1.0/check/sso", self.endpoints.passport_base);
        let check_json: serde_json::Value = self
            .client
            .get(check_url)
            .header("Cookie", &self.cookie)
            .header("User-Agent", appver::browser_user_agent())
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        let user_id = check_json
            .pointer("/data/user_id")
            .map(json_val_to_i64)
            .unwrap_or(0);
        if user_id <= 0 {
            return Err(DriverError::Unauthorized(
                "cookie login check returned empty user_id".into(),
            ));
        }
        let upload_info_url = format!("{}/app/uploadinfo", self.endpoints.proapi_base);
        let user_key = match self
            .client
            .get(upload_info_url)
            .header("Cookie", &self.cookie)
            .header("User-Agent", appver::browser_user_agent())
            .send()
            .await
        {
            Ok(resp) => resp
                .json::<serde_json::Value>()
                .await
                .ok()
                .and_then(|v| v.get("userkey").map(json_val_to_string))
                .unwrap_or_default(),
            Err(_) => String::new(),
        };
        let info = (user_id, user_key);
        *guard = Some(info.clone());
        Ok(info)
    }

    pub async fn list(&self, parent_id: &str) -> Result<Vec<CloudObject>, DriverError> {
        let cid = if parent_id.trim().is_empty() {
            "0"
        } else {
            parent_id.trim()
        };
        let url = format!("{}/files", self.endpoints.webapi_base);
        let mut out = Vec::new();
        let mut offset = 0usize;
        let limit = 1000usize;
        let mut pages = super::listing::DirectoryPages::default();
        loop {
            self.pace(&url).await;
            let json: serde_json::Value = self
                .client
                .get(&url)
                .header("Cookie", &self.cookie)
                .header("User-Agent", appver::browser_user_agent())
                .query(&[
                    ("aid", "1"),
                    ("cid", cid),
                    ("o", "user_ptime"),
                    ("asc", "0"),
                    ("offset", &offset.to_string()),
                    ("show_dir", "1"),
                    ("limit", &limit.to_string()),
                    ("format", "json"),
                ])
                .send()
                .await?
                .error_for_status()?
                .json()
                .await?;
            if !json.get("state").is_some_and(json_state_ok) {
                return Err(DriverError::Api {
                    code: json.get("errno").map(json_val_to_i64).unwrap_or(-1),
                    message: json
                        .get("error")
                        .and_then(|v| v.as_str())
                        .unwrap_or("cookie list failed")
                        .to_string(),
                });
            }
            let arr = pages.read(&json, cid)?;
            for item in arr {
                let fid = item.get("fid").map(json_val_to_string).unwrap_or_default();
                let cid_item = item.get("cid").map(json_val_to_string).unwrap_or_default();
                let is_dir = fid.is_empty();
                let id = if is_dir { cid_item } else { fid };
                let parent = if is_dir {
                    item.get("pid")
                } else {
                    item.get("cid")
                };
                pages.record(&id, parent, cid)?;
                out.push(CloudObject {
                    id,
                    parent_id: cid.to_string(),
                    name: item
                        .get("n")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string(),
                    is_dir,
                    size: item.get("s").map(json_val_to_i64).unwrap_or(0).max(0) as u64,
                    sha1: item
                        .get("sha")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string(),
                    pick_code: item
                        .get("pc")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string(),
                    updated_at: item.get("te").map(json_val_to_i64).unwrap_or(0),
                });
            }
            if pages.complete(arr.len(), limit) {
                break;
            }
            offset += arr.len();
        }
        Ok(out)
    }

    pub async fn create_folder(&self, parent_id: &str, name: &str) -> Result<String, DriverError> {
        let pid = if parent_id.trim().is_empty() {
            "0"
        } else {
            parent_id.trim()
        };
        let url = format!("{}/files/add", self.endpoints.webapi_base);
        self.pace(&url).await;
        let json: serde_json::Value = self
            .client
            .post(url)
            .header("Cookie", &self.cookie)
            .header("User-Agent", appver::browser_user_agent())
            .form(&[("pid", pid), ("cname", name)])
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        if !json.get("state").is_some_and(json_state_ok) {
            let errno = json.get("errno").map(json_val_to_i64).unwrap_or(-1);
            if errno == 20004
                && let Some(existing) = self
                    .list(pid)
                    .await?
                    .into_iter()
                    .find(|o| o.is_dir && o.name == name)
            {
                return Ok(existing.id);
            }
            return Err(DriverError::Api {
                code: errno,
                message: json
                    .get("error")
                    .and_then(|v| v.as_str())
                    .unwrap_or("create folder failed")
                    .to_string(),
            });
        }
        Ok(json
            .get("cid")
            .or_else(|| json.pointer("/data/cid"))
            .map(json_val_to_string)
            .unwrap_or_default())
    }

    pub async fn mkdirs(&self, cloud_path: &str) -> Result<String, DriverError> {
        self.mkdirs_under("0", cloud_path).await
    }

    pub async fn mkdirs_under(
        &self,
        start_cid: &str,
        rel_path: &str,
    ) -> Result<String, DriverError> {
        let mut cur_id = if start_cid.trim().is_empty() {
            "0".to_string()
        } else {
            start_cid.trim().to_string()
        };
        for seg in rel_path.split('/').filter(|s| !s.trim().is_empty()) {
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
        let url = format!("{}/files/batch_rename", self.endpoints.webapi_base);
        self.pace(&url).await;
        let key = format!("files_new_name[{file_id}]");
        let json: serde_json::Value = self
            .client
            .post(url)
            .header("Cookie", &self.cookie)
            .header("User-Agent", appver::browser_user_agent())
            .form(&[(key.as_str(), new_name)])
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        if !json.get("state").is_some_and(json_state_ok) {
            return Err(DriverError::Api {
                code: json.get("errno").map(json_val_to_i64).unwrap_or(-1),
                message: "cookie rename failed".into(),
            });
        }
        Ok(())
    }

    pub async fn delete(&self, file_ids: &[String]) -> Result<(), DriverError> {
        if file_ids.is_empty() {
            return Ok(());
        }
        let url = format!("{}/rb/delete", self.endpoints.webapi_base);
        self.pace(&url).await;
        let mut form: Vec<(String, String)> = Vec::with_capacity(file_ids.len());
        for (idx, fid) in file_ids.iter().enumerate() {
            form.push((format!("fid[{idx}]"), fid.clone()));
        }
        let json: serde_json::Value = self
            .client
            .post(url)
            .header("Cookie", &self.cookie)
            .header("User-Agent", appver::browser_user_agent())
            .form(&form)
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        if !json.get("state").is_some_and(json_state_ok) {
            return Err(DriverError::Api {
                code: json.get("errno").map(json_val_to_i64).unwrap_or(-1),
                message: "cookie delete failed".into(),
            });
        }
        Ok(())
    }

    pub async fn move_files(&self, to_cid: &str, file_ids: &[String]) -> Result<(), DriverError> {
        if file_ids.is_empty() {
            return Ok(());
        }
        let pid = if to_cid.trim().is_empty() {
            "0"
        } else {
            to_cid.trim()
        };
        let url = format!("{}/files/move", self.endpoints.webapi_base);
        self.pace(&url).await;
        let mut form: Vec<(String, String)> = Vec::with_capacity(file_ids.len() + 1);
        form.push(("pid".into(), pid.to_string()));
        for (idx, fid) in file_ids.iter().enumerate() {
            form.push((format!("fid[{idx}]"), fid.clone()));
        }
        let json: serde_json::Value = self
            .client
            .post(&url)
            .header("Cookie", &self.cookie)
            .header("User-Agent", appver::browser_user_agent())
            .form(&form)
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        if !json.get("state").is_some_and(json_state_ok) {
            return Err(DriverError::Api {
                code: json.get("errno").map(json_val_to_i64).unwrap_or(-1),
                message: json
                    .get("error")
                    .and_then(|v| v.as_str())
                    .unwrap_or("cookie move failed")
                    .to_string(),
            });
        }
        Ok(())
    }

    pub async fn copy_files(&self, to_cid: &str, file_ids: &[String]) -> Result<(), DriverError> {
        if file_ids.is_empty() {
            return Ok(());
        }
        let pid = if to_cid.trim().is_empty() {
            "0"
        } else {
            to_cid.trim()
        };
        let url = format!("{}/files/copy", self.endpoints.webapi_base);
        self.pace(&url).await;
        let mut form: Vec<(String, String)> = Vec::with_capacity(file_ids.len() + 1);
        form.push(("pid".into(), pid.to_string()));
        for (idx, fid) in file_ids.iter().enumerate() {
            form.push((format!("fid[{idx}]"), fid.clone()));
        }
        let json: serde_json::Value = self
            .client
            .post(&url)
            .header("Cookie", &self.cookie)
            .header("User-Agent", appver::browser_user_agent())
            .form(&form)
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        if !json.get("state").is_some_and(json_state_ok) {
            return Err(DriverError::Api {
                code: json.get("errno").map(json_val_to_i64).unwrap_or(-1),
                message: json
                    .get("error")
                    .and_then(|v| v.as_str())
                    .unwrap_or("cookie copy failed")
                    .to_string(),
            });
        }
        Ok(())
    }

    pub async fn space_info(&self) -> Result<SpaceInfo, DriverError> {
        let url = format!("{}/files/index_info", self.endpoints.webapi_base);
        self.pace(&url).await;
        let json: serde_json::Value = self
            .client
            .get(&url)
            .header("Cookie", &self.cookie)
            .header("User-Agent", appver::browser_user_agent())
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        if !json.get("state").is_some_and(json_state_ok) {
            return Err(DriverError::Api {
                code: json.get("errno").map(json_val_to_i64).unwrap_or(-1),
                message: json
                    .get("error")
                    .and_then(|v| v.as_str())
                    .unwrap_or("cookie space_info failed")
                    .to_string(),
            });
        }
        let total = json
            .pointer("/data/space_info/all_total/size")
            .map(json_val_to_i64)
            .unwrap_or(0)
            .max(0) as u64;
        let used = json
            .pointer("/data/space_info/all_use/size")
            .map(json_val_to_i64)
            .unwrap_or(0)
            .max(0) as u64;
        let remain = json
            .pointer("/data/space_info/all_remain/size")
            .map(json_val_to_i64)
            .unwrap_or_else(|| (total.saturating_sub(used)) as i64)
            .max(0) as u64;
        Ok(SpaceInfo {
            total_bytes: total,
            used_bytes: used,
            remain_bytes: remain,
            user_name: String::new(),
            vip: false,
            source: "cookie".into(),
        })
    }

    pub async fn download_url_with_ua(
        &self,
        pick_code: &str,
        client_ua: &str,
    ) -> Result<DownloadLink, DriverError> {
        let key = m115::generate_key();
        let params = serde_json::json!({ "pickcode": pick_code }).to_string();
        let data = m115::encode(params.as_bytes(), &key);
        let t = chrono::Utc::now().timestamp().to_string();
        let url = format!("{}/app/chrome/downurl", self.endpoints.proapi_base);
        self.pace(&url).await;
        let json: serde_json::Value = self
            .client
            .post(url)
            .query(&[("t", t)])
            .header("Cookie", &self.cookie)
            .header("User-Agent", client_ua)
            .form(&[("data", data)])
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        if !json.get("state").is_some_and(json_state_ok) {
            return Err(DriverError::Api {
                code: json.get("errno").map(json_val_to_i64).unwrap_or(-1),
                message: json
                    .get("msg")
                    .or_else(|| json.get("error"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("cookie downurl failed")
                    .to_string(),
            });
        }
        let encoded = json
            .get("data")
            .and_then(|v| v.as_str())
            .ok_or_else(|| DriverError::Protocol("missing encoded downurl data".into()))?;
        let plain = m115::decode(encoded, &key)?;
        let map: serde_json::Value = serde_json::from_slice(&plain)
            .map_err(|e| DriverError::Protocol(format!("invalid decoded downurl JSON: {e}")))?;
        let first = map
            .as_object()
            .and_then(|obj| obj.values().next())
            .ok_or_else(|| DriverError::NotFound("empty downurl result".into()))?;
        let dl_url = first
            .pointer("/url/url")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .ok_or_else(|| DriverError::NotFound("missing url in downurl response".into()))?;
        Ok(DownloadLink {
            url: dl_url.to_string(),
            file_name: first
                .get("file_name")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string(),
            file_size: first
                .get("file_size")
                .map(json_val_to_i64)
                .unwrap_or(0)
                .max(0) as u64,
            ua_used: client_ua.to_string(),
        })
    }

    /// Fetch ancestor chain `(file_id, parent_id, name)` from top-level folder down to `folder_id`.
    pub async fn get_folder_ancestors(
        &self,
        folder_id: &str,
    ) -> Result<Vec<(String, String, String)>, DriverError> {
        let cid = folder_id.trim();
        if cid.is_empty() || cid == "0" {
            return Ok(Vec::new());
        }
        let url = format!("{}/files", self.endpoints.webapi_base);
        self.pace(&url).await;
        let json: serde_json::Value = self
            .client
            .get(&url)
            .header("Cookie", &self.cookie)
            .header("User-Agent", appver::browser_user_agent())
            .query(&[
                ("aid", "1"),
                ("cid", cid),
                ("limit", "1"),
                ("show_dir", "1"),
                ("format", "json"),
            ])
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        parse_cookie_folder_ancestors(&json)
    }
}

/// Parse webapi `/files` `path` breadcrumb array into `(file_id, parent_id, name)` entries.
pub fn parse_cookie_folder_ancestors(
    json: &serde_json::Value,
) -> Result<Vec<(String, String, String)>, DriverError> {
    if !json.get("state").is_some_and(json_state_ok) {
        return Err(DriverError::Api {
            code: json.get("errno").map(json_val_to_i64).unwrap_or(-1),
            message: json
                .get("error")
                .and_then(|v| v.as_str())
                .unwrap_or("cookie folder path lookup failed")
                .to_string(),
        });
    }
    let mut chain = Vec::new();
    let mut prev_id = "0".to_string();
    if let Some(paths) = json.get("path").and_then(|v| v.as_array()) {
        for item in paths {
            let id = item.get("cid").map(json_val_to_string).unwrap_or_default();
            let name = item
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim()
                .to_string();
            if id.is_empty() || id == "0" || name.is_empty() {
                continue;
            }
            chain.push((id.clone(), prev_id, name));
            prev_id = id;
        }
    }
    Ok(chain)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_cookie_files_path_breadcrumbs() {
        let json = serde_json::json!({
            "state": true,
            "path": [
                { "cid": "0", "name": "根目录" },
                { "cid": 111, "name": "disk" },
                { "cid": "222", "name": "media" }
            ]
        });
        let chain = parse_cookie_folder_ancestors(&json).unwrap();
        assert_eq!(
            chain,
            vec![
                ("111".into(), "0".into(), "disk".into()),
                ("222".into(), "111".into(), "media".into()),
            ]
        );
    }
}
