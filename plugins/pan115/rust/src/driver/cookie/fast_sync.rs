//! Fast two-stage listing (`chrome/downfolders` + `webapi/files?show_dir=0`),
//! directory export (`files/export_dir`), and path resolution for the Cookie driver.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use super::{CookieDriver, appver};
use crate::driver::{CloudObject, DriverError, json_state_ok, json_val_to_i64, json_val_to_string};

const MAX_LIST_LIMIT: usize = 7000;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DownloadDirItem {
    pub file_id: String,
    pub parent_id: String,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExportDirResult {
    pub export_id: String,
    pub file_id: String,
    pub file_name: String,
    pub pick_code: String,
}

impl CookieDriver {
    /// Resolve a cloud directory path to its `cid` (`"/"` / empty -> `"0"`).
    pub async fn get_dir_id(&self, cloud_path: &str) -> Result<String, DriverError> {
        let trimmed = cloud_path.trim().trim_matches('/');
        if trimmed.is_empty() {
            return Ok("0".into());
        }
        let url = format!("{}/files/getid", self.endpoints.webapi_base);
        self.pace(&url).await;
        let json: serde_json::Value = self
            .client
            .get(&url)
            .header("Cookie", &self.cookie)
            .header("User-Agent", appver::browser_user_agent())
            .query(&[("path", trimmed)])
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
                    .unwrap_or("files/getid failed")
                    .to_string(),
            });
        }
        let cid = json.get("id").map(json_val_to_string).unwrap_or_default();
        if cid.is_empty() || cid == "0" {
            return Err(DriverError::NotFound(format!("目录不存在: /{trimmed}")));
        }
        Ok(cid)
    }

    /// Resolve a non-root directory path to its `pick_code` by listing its parent directory.
    pub async fn get_dir_pick_code(&self, cloud_path: &str) -> Result<String, DriverError> {
        let (parent_path, base) = split_parent_and_name(cloud_path)?;
        let parent_id = self.get_dir_id(&parent_path).await?;
        let children = self.list(&parent_id).await?;
        children
            .into_iter()
            .find(|o| o.is_dir && o.name == base)
            .map(|o| o.pick_code)
            .filter(|pc| !pc.trim().is_empty())
            .ok_or_else(|| DriverError::NotFound(format!("未找到目录 pick_code: {cloud_path}")))
    }

    /// Resolve any cloud file or directory path to its `CloudObject`.
    pub async fn resolve_path_to_object(&self, cloud_path: &str) -> Result<CloudObject, DriverError> {
        let (parent_path, name) = split_parent_and_name(cloud_path)?;
        let parent_id = self.get_dir_id(&parent_path).await?;
        let children = self.list(&parent_id).await?;
        children
            .into_iter()
            .find(|o| o.name == name)
            .ok_or_else(|| DriverError::NotFound(format!("路径不存在: {cloud_path}")))
    }

    /// Fetch the complete subtree of subdirectories under `pick_code` via `chrome/downfolders`.
    pub async fn download_dirs_by_pick_code(
        &self,
        pick_code: &str,
    ) -> Result<(DownloadDirItem, HashMap<String, DownloadDirItem>), DriverError> {
        let url = format!("{}/app/chrome/downfolders", self.endpoints.proapi_base);
        let mut dirs = HashMap::new();
        let mut root = DownloadDirItem::default();
        let mut page = 1usize;
        loop {
            self.pace(&url).await;
            let json: serde_json::Value = self
                .client
                .get(&url)
                .header("Cookie", &self.cookie)
                .header("User-Agent", appver::browser_user_agent())
                .query(&[("pickcode", pick_code), ("page", &page.to_string())])
                .send()
                .await?
                .error_for_status()?
                .json()
                .await?;
            let (page_root, items, has_next) = parse_downfolders_page(&json)?;
            if !page_root.file_id.is_empty() {
                root = page_root;
            }
            for item in items {
                dirs.insert(item.file_id.clone(), item);
            }
            tracing::debug!(
                page = page,
                dirs = dirs.len(),
                has_next = has_next,
                "downfolders 分页拉取目录"
            );
            if !has_next {
                break;
            }
            page += 1;
        }
        Ok((root, dirs))
    }

    /// Fetch all files recursively inside `dir_id` via `webapi/files?show_dir=0`.
    pub async fn list_all_files_by_dir_id(
        &self,
        dir_id: &str,
    ) -> Result<Vec<CloudObject>, DriverError> {
        let cid = if dir_id.trim().is_empty() {
            "0"
        } else {
            dir_id.trim()
        };
        let url = format!("{}/files", self.endpoints.webapi_base);
        let mut all = Vec::new();
        let mut offset = 0usize;
        let mut page_limit = MAX_LIST_LIMIT;
        let mut page = 1usize;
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
                    ("asc", "1"),
                    ("offset", &offset.to_string()),
                    ("show_dir", "0"),
                    ("limit", &page_limit.to_string()),
                    ("snap", "0"),
                    ("natsort", "0"),
                    ("record_open_time", "1"),
                    ("format", "json"),
                    ("fc_mix", "0"),
                ])
                .send()
                .await?
                .error_for_status()?
                .json()
                .await?;
            let (items, server_limit, count) = parse_recursive_files_page(&json, cid)?;
            let got = items.len();
            all.extend(items);
            if server_limit > 0 {
                page_limit = server_limit;
            }
            if page == 1 {
                tracing::info!(
                    cid = cid,
                    total = count,
                    limit = page_limit,
                    fetched = all.len(),
                    "开始拉取 115 子树全量文件（第 1 页）"
                );
            } else if page.is_multiple_of(5) {
                tracing::info!(
                    cid = cid,
                    page = page,
                    fetched = all.len(),
                    total = count,
                    "正在分页拉取 115 子树文件"
                );
            } else {
                tracing::debug!(
                    cid = cid,
                    page = page,
                    fetched = all.len(),
                    total = count,
                    "分页拉取 115 子树文件"
                );
            }
            if got == 0 || (count > 0 && all.len() >= count) || (count == 0 && got < page_limit) {
                break;
            }
            offset += got;
            page += 1;
        }
        Ok(all)
    }

    /// Submit a directory-tree export job via `files/export_dir`.
    pub async fn export_dir(&self, dir_id: &str, target_cid: &str) -> Result<String, DriverError> {
        let target = if target_cid.trim().is_empty() {
            "0"
        } else {
            target_cid.trim()
        };
        let target_param = format!("U_1_{target}");
        let url = format!("{}/files/export_dir", self.endpoints.webapi_base);
        self.pace(&url).await;
        let json: serde_json::Value = self
            .client
            .post(&url)
            .header("Cookie", &self.cookie)
            .header("User-Agent", appver::browser_user_agent())
            .form(&[("file_ids", dir_id), ("target", target_param.as_str())])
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
                    .unwrap_or("export_dir failed")
                    .to_string(),
            });
        }
        let data = parse_export_dir_data(json.get("data"))?;
        let Some(res) = data else {
            return Err(DriverError::Protocol("export_dir returned empty data".into()));
        };
        if res.export_id.is_empty() {
            return Err(DriverError::Protocol("export_dir missing export_id".into()));
        }
        Ok(res.export_id)
    }

    /// Poll `files/export_dir?export_id=...` until the exported file is ready with a `pick_code`.
    pub async fn wait_for_export(
        &self,
        export_id: &str,
        poll_interval: Duration,
        timeout: Duration,
    ) -> Result<ExportDirResult, DriverError> {
        let url = format!("{}/files/export_dir", self.endpoints.webapi_base);
        let deadline = Instant::now() + timeout;
        loop {
            self.pace(&url).await;
            let json: serde_json::Value = self
                .client
                .get(&url)
                .header("Cookie", &self.cookie)
                .header("User-Agent", appver::browser_user_agent())
                .query(&[("export_id", export_id)])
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
                        .unwrap_or("export_dir status query failed")
                        .to_string(),
                });
            }
            if let Some(res) = parse_export_dir_data(json.get("data"))?
                && res.export_id == export_id
                && !res.pick_code.is_empty()
            {
                return Ok(res);
            }
            if Instant::now() >= deadline {
                return Err(DriverError::Protocol(format!(
                    "export_dir timed out waiting for export_id={export_id}"
                )));
            }
            tokio::time::sleep(poll_interval).await;
        }
    }
}

pub fn split_parent_and_name(cloud_path: &str) -> Result<(String, String), DriverError> {
    let trimmed = cloud_path.trim().trim_matches('/');
    if trimmed.is_empty() {
        return Err(DriverError::Protocol("根目录不支持此操作".into()));
    }
    match trimmed.rsplit_once('/') {
        Some((parent, name)) => Ok((format!("/{parent}"), name.to_string())),
        None => Ok(("/".to_string(), trimmed.to_string())),
    }
}

pub fn parse_downfolders_page(
    json: &serde_json::Value,
) -> Result<(DownloadDirItem, Vec<DownloadDirItem>, bool), DriverError> {
    if !json.get("state").is_some_and(json_state_ok) {
        return Err(DriverError::Api {
            code: json.get("errno").map(json_val_to_i64).unwrap_or(-1),
            message: json
                .get("error")
                .and_then(|v| v.as_str())
                .unwrap_or("downfolders failed")
                .to_string(),
        });
    }
    let data = &json["data"];
    let parse_item = |v: &serde_json::Value| DownloadDirItem {
        file_id: v.get("fid").map(json_val_to_string).unwrap_or_default(),
        parent_id: v.get("pid").map(json_val_to_string).unwrap_or_default(),
        name: v
            .get("fn")
            .and_then(|s| s.as_str())
            .unwrap_or("")
            .to_string(),
    };
    let root = data.get("root").map(parse_item).unwrap_or_default();
    let list = data
        .get("list")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .map(parse_item)
                .filter(|d| !d.file_id.is_empty())
                .collect()
        })
        .unwrap_or_default();
    let has_next = data
        .get("has_next_page")
        .is_some_and(json_state_ok);
    Ok((root, list, has_next))
}

/// Parse `webapi/files?show_dir=0` response.
/// NOTE (pan-302 pitfall): on file rows `pid` is often empty; `cid` carries the real parent folder ID.
pub fn parse_recursive_files_page(
    json: &serde_json::Value,
    expected_cid: &str,
) -> Result<(Vec<CloudObject>, usize, usize), DriverError> {
    if !json.get("state").is_some_and(json_state_ok) {
        return Err(DriverError::Api {
            code: json.get("errno").map(json_val_to_i64).unwrap_or(-1),
            message: json
                .get("error")
                .and_then(|v| v.as_str())
                .unwrap_or("cookie recursive list failed")
                .to_string(),
        });
    }
    let returned_cid = json.get("cid").map(json_val_to_string).unwrap_or_default();
    if !expected_cid.is_empty()
        && expected_cid != "0"
        && !returned_cid.is_empty()
        && returned_cid != expected_cid
    {
        return Err(DriverError::NotFound(format!(
            "list returned mismatched cid: expected {expected_cid}, got {returned_cid}"
        )));
    }
    let limit = json.get("limit").map(json_val_to_i64).unwrap_or(0).max(0) as usize;
    let count = json.get("count").map(json_val_to_i64).unwrap_or(0).max(0) as usize;
    let arr = json
        .get("data")
        .and_then(|v| v.as_array())
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let mut items = Vec::with_capacity(arr.len());
    for item in arr {
        let fid = item.get("fid").map(json_val_to_string).unwrap_or_default();
        if fid.is_empty() {
            continue;
        }
        let pid_raw = item.get("pid").map(json_val_to_string).unwrap_or_default();
        let parent_id = if !pid_raw.trim().is_empty() {
            pid_raw
        } else {
            item.get("cid").map(json_val_to_string).unwrap_or_default()
        };
        items.push(CloudObject {
            id: fid,
            parent_id,
            name: item
                .get("n")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string(),
            is_dir: false,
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
    Ok((items, limit, count))
}

/// Handle 115's dual `data` shapes: `[]`/`null` (queued) vs object (submitted/ready).
pub fn parse_export_dir_data(
    raw: Option<&serde_json::Value>,
) -> Result<Option<ExportDirResult>, DriverError> {
    let Some(val) = raw else {
        return Ok(None);
    };
    let Some(obj) = val.as_object() else {
        return Ok(None);
    };
    if obj.is_empty() {
        return Ok(None);
    }
    Ok(Some(ExportDirResult {
        export_id: obj.get("export_id").map(json_val_to_string).unwrap_or_default(),
        file_id: obj.get("file_id").map(json_val_to_string).unwrap_or_default(),
        file_name: obj
            .get("file_name")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string(),
        pick_code: obj
            .get("pick_code")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string(),
    }))
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use axum::routing::post;
    use axum::{Json, Router};
    use tokio::net::TcpListener;

    use super::*;
    use crate::driver::cookie::CookieEndpoints;

    #[test]
    fn downfolders_and_show_dir_zero_cid_fallback_parse_correctly() {
        let df = serde_json::json!({
            "state": true,
            "data": {
                "root": { "fid": "100", "pid": "0", "fn": "media" },
                "list": [
                    { "fid": "200", "pid": "100", "fn": "movies" }
                ],
                "has_next_page": true
            }
        });
        let (root, list, has_next) = parse_downfolders_page(&df).unwrap();
        assert_eq!(root.file_id, "100");
        assert_eq!(list.len(), 1);
        assert!(has_next);

        let rec = serde_json::json!({
            "state": true,
            "cid": "100",
            "limit": 7000,
            "count": 1,
            "data": [
                { "fid": "f1", "pid": "", "cid": "200", "n": "Dune.mkv", "s": 1234, "pc": "pc1", "te": 50 }
            ]
        });
        let (files, limit, count) = parse_recursive_files_page(&rec, "100").unwrap();
        assert_eq!((limit, count, files.len()), (7000, 1, 1));
        assert_eq!(files[0].parent_id, "200", "must fall back to cid when pid is empty");
        assert_eq!(files[0].pick_code, "pc1");
    }

    #[tokio::test]
    async fn wait_for_export_handles_empty_array_until_ready() {
        let polls = Arc::new(Mutex::new(0usize));
        let app = Router::new().route(
            "/files/export_dir",
            post(|| async {
                Json(serde_json::json!({
                    "state": true,
                    "data": { "export_id": 42 }
                }))
            })
            .get({
                let polls = polls.clone();
                move || {
                    let polls = polls.clone();
                    async move {
                        let mut c = polls.lock().unwrap();
                        *c += 1;
                        if *c < 2 {
                            Json(serde_json::json!({ "state": true, "data": [] }))
                        } else {
                            Json(serde_json::json!({
                                "state": true,
                                "data": {
                                    "export_id": "42",
                                    "file_id": "999",
                                    "file_name": "tree.txt",
                                    "pick_code": "pc_tree"
                                }
                            }))
                        }
                    }
                }
            }),
        );
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        let drv = CookieDriver::with_endpoints(
            reqwest::Client::new(),
            "UID=1; CID=2; SEID=3".into(),
            CookieEndpoints {
                webapi_base: base.clone(),
                proapi_base: base,
                ..CookieEndpoints::default()
            },
        );
        let eid = drv.export_dir("100", "0").await.unwrap();
        assert_eq!(eid, "42");
        let res = drv
            .wait_for_export(&eid, Duration::from_millis(10), Duration::from_secs(2))
            .await
            .unwrap();
        assert_eq!(res.pick_code, "pc_tree");
        assert_eq!(res.file_id, "999");
    }
}
