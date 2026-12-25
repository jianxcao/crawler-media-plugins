//! 115 share inspection, transfer/save, and offline download URL submission (Cookie-only).

use serde::{Deserialize, Serialize};
use url::Url;

use super::CookieDriver;
use crate::driver::{DriverError, json_state_ok, json_val_to_i64, json_val_to_string};

const ALLOWED_SHARE_HOSTS: &[&str] = &["115.com", "anxia.com", "115cdn.com"];

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShareUrlInfo {
    pub share_code: String,
    pub receive_code: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShareFile {
    pub file_id: String,
    pub file_name: String,
    pub file_size: u64,
    pub is_dir: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OfflineTaskResult {
    pub url: String,
    pub ok: bool,
    pub message: String,
}

/// Parse a 115 share URL (`115.com`, `anxia.com`, `115cdn.com`) without regex dependencies.
pub fn parse_share_url(raw: &str) -> Result<ShareUrlInfo, DriverError> {
    let trimmed = raw.trim();
    let parsed = Url::parse(trimmed)
        .map_err(|_| DriverError::Protocol(format!("invalid share url: {trimmed}")))?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err(DriverError::Protocol(format!("unsupported share scheme: {}", parsed.scheme())));
    }
    let host = parsed
        .host_str()
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    if !ALLOWED_SHARE_HOSTS.contains(&host.as_str()) {
        return Err(DriverError::Protocol(format!("unsupported share host: {host}")));
    }
    let mut segs = parsed.path_segments().into_iter().flatten();
    if segs.next() != Some("s") {
        return Err(DriverError::Protocol(format!("invalid share path: {}", parsed.path())));
    }
    let code = segs
        .next()
        .unwrap_or("")
        .trim()
        .to_string();
    if code.is_empty() || !code.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return Err(DriverError::Protocol(format!("invalid share code in url: {trimmed}")));
    }
    let receive_code = parsed
        .query_pairs()
        .find(|(k, _)| k == "password")
        .map(|(_, v)| v.trim().to_string())
        .unwrap_or_default();
    Ok(ShareUrlInfo {
        share_code: code,
        receive_code,
    })
}

impl CookieDriver {
    pub async fn list_share(
        &self,
        share_url: &str,
        parent_cid: &str,
    ) -> Result<Vec<ShareFile>, DriverError> {
        let info = parse_share_url(share_url)?;
        let url = format!("{}/share/snap", self.endpoints.webapi_base);
        self.pace(&url).await;
        let json: serde_json::Value = self
            .client
            .get(&url)
            .header("Cookie", &self.cookie)
            .header("User-Agent", super::appver::browser_user_agent())
            .query(&[
                ("share_code", info.share_code.as_str()),
                ("receive_code", info.receive_code.as_str()),
                ("cid", parent_cid.trim()),
                ("offset", "0"),
                ("limit", "1000"),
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
                    .unwrap_or("share snap failed")
                    .to_string(),
            });
        }
        let arr = json
            .pointer("/data/list")
            .and_then(|v| v.as_array())
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let mut out = Vec::with_capacity(arr.len());
        for item in arr {
            let fc = item.get("fc").map(json_val_to_i64).unwrap_or(1);
            let is_dir = fc == 0;
            let file_id = if is_dir {
                item.get("cid").map(json_val_to_string).unwrap_or_default()
            } else {
                item.get("fid").map(json_val_to_string).unwrap_or_default()
            };
            if file_id.is_empty() || file_id == "0" {
                continue;
            }
            out.push(ShareFile {
                file_id,
                file_name: item
                    .get("n")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string(),
                file_size: item.get("s").map(json_val_to_i64).unwrap_or(0).max(0) as u64,
                is_dir,
            });
        }
        Ok(out)
    }

    pub async fn save_share(
        &self,
        target_cid: &str,
        share_url: &str,
        file_ids: &[String],
    ) -> Result<usize, DriverError> {
        let info = parse_share_url(share_url)?;
        let cid = if target_cid.trim().is_empty() {
            "0"
        } else {
            target_cid.trim()
        };
        let ids: Vec<String> = if file_ids.is_empty() {
            self.list_share(share_url, "")
                .await?
                .into_iter()
                .map(|f| f.file_id)
                .collect()
        } else {
            file_ids
                .iter()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect()
        };
        if ids.is_empty() {
            return Err(DriverError::Protocol("no share files to save".into()));
        }
        let url = format!("{}/share/receive", self.endpoints.webapi_base);
        let mut saved = 0usize;
        let mut first_err: Option<DriverError> = None;
        for fid in &ids {
            self.pace(&url).await;
            let resp = self
                .client
                .post(&url)
                .header("Cookie", &self.cookie)
                .header("User-Agent", super::appver::browser_user_agent())
                .form(&[
                    ("share_code", info.share_code.as_str()),
                    ("receive_code", info.receive_code.as_str()),
                    ("file_id", fid.as_str()),
                    ("cid", cid),
                ])
                .send()
                .await;
            match resp {
                Ok(r) => match r.error_for_status() {
                    Ok(ok_r) => match ok_r.json::<serde_json::Value>().await {
                        Ok(json) if json.get("state").is_some_and(json_state_ok) => {
                            saved += 1;
                        }
                        Ok(json) => {
                            let err = DriverError::Api {
                                code: json.get("errno").map(json_val_to_i64).unwrap_or(-1),
                                message: json
                                    .get("error")
                                    .and_then(|v| v.as_str())
                                    .unwrap_or("share receive failed")
                                    .to_string(),
                            };
                            if first_err.is_none() {
                                first_err = Some(err);
                            }
                        }
                        Err(e) => {
                            if first_err.is_none() {
                                first_err = Some(DriverError::Http(e));
                            }
                        }
                    },
                    Err(e) => {
                        if first_err.is_none() {
                            first_err = Some(DriverError::Http(e));
                        }
                    }
                },
                Err(e) => {
                    if first_err.is_none() {
                        first_err = Some(DriverError::Http(e));
                    }
                }
            }
        }
        if saved == 0
            && let Some(err) = first_err
        {
            return Err(err);
        }
        Ok(saved)
    }

    pub async fn add_offline_urls(
        &self,
        target_cid: &str,
        urls: &[String],
    ) -> Result<Vec<OfflineTaskResult>, DriverError> {
        let cid = if target_cid.trim().is_empty() {
            "0"
        } else {
            target_cid.trim()
        };
        let endpoint = self.endpoints.offline_url.clone();
        let mut results = Vec::new();
        for raw in urls {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                continue;
            }
            self.pace(&endpoint).await;
            let res = self
                .client
                .post(&endpoint)
                .header("Cookie", &self.cookie)
                .header("User-Agent", super::appver::browser_user_agent())
                .form(&[("url", trimmed), ("wp_path_id", cid)])
                .send()
                .await;
            match res {
                Ok(resp) => {
                    let status_ok = resp.status().is_success();
                    let body: Option<serde_json::Value> = resp.json().await.ok();
                    let state_ok = body
                        .as_ref()
                        .and_then(|v| v.get("state"))
                        .map(json_state_ok)
                        .unwrap_or(status_ok);
                    let msg = body
                        .as_ref()
                        .and_then(|v| {
                            v.get("error_msg")
                                .or_else(|| v.get("error"))
                                .or_else(|| v.get("msg"))
                        })
                        .and_then(|v| v.as_str())
                        .unwrap_or(if state_ok { "submitted" } else { "offline task failed" })
                        .to_string();
                    results.push(OfflineTaskResult {
                        url: trimmed.to_string(),
                        ok: status_ok && state_ok,
                        message: msg,
                    });
                }
                Err(e) => results.push(OfflineTaskResult {
                    url: trimmed.to_string(),
                    ok: false,
                    message: e.to_string(),
                }),
            }
        }
        Ok(results)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_share_url_accepts_supported_hosts_and_rejects_bad_urls() {
        let a = parse_share_url("https://115.com/s/sw3abc123?password=xy99").unwrap();
        assert_eq!(a.share_code, "sw3abc123");
        assert_eq!(a.receive_code, "xy99");

        let b = parse_share_url("https://anxia.com/s/ab12").unwrap();
        assert_eq!(b.share_code, "ab12");
        assert_eq!(b.receive_code, "");

        let c = parse_share_url("http://115cdn.com/s/ZZ90?password=pw1").unwrap();
        assert_eq!(c.share_code, "ZZ90");
        assert_eq!(c.receive_code, "pw1");

        assert!(parse_share_url("https://evil.com/s/abc").is_err());
        assert!(parse_share_url("https://115.com/file/abc").is_err());
        assert!(parse_share_url("not-a-url").is_err());
    }
}
