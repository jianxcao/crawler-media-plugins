//! Recursive flat file listing (`show_dir=0&cur=0`) and path lookup for Open API driver.

use super::cookie::fast_sync::split_parent_and_name;
use super::open_api::OpenApiDriver;
use super::{CloudObject, DriverError, json_state_ok, json_val_to_i64, json_val_to_string};

const OPEN_RECURSIVE_LIMIT: usize = 1150;

impl OpenApiDriver {
    /// Fetch all files recursively inside `dir_id` via `/open/ufile/files` with `show_dir=0&cur=0`.
    pub async fn list_all_files_recursive(
        &self,
        dir_id: &str,
    ) -> Result<Vec<CloudObject>, DriverError> {
        let token = self.ensure_access_token().await?;
        let cid = if dir_id.trim().is_empty() {
            "0"
        } else {
            dir_id.trim()
        };
        let url = format!("{}/open/ufile/files", self.endpoints.proapi_base);
        let mut all = Vec::new();
        let mut offset = 0usize;
        let mut page_limit = OPEN_RECURSIVE_LIMIT;
        let mut page = 1usize;
        loop {
            self.pace(&url).await;
            let json: serde_json::Value = self
                .client
                .get(&url)
                .bearer_auth(&token)
                .query(&[
                    ("aid", "1"),
                    ("cid", cid),
                    ("o", "user_ptime"),
                    ("asc", "1"),
                    ("offset", &offset.to_string()),
                    ("show_dir", "0"),
                    ("cur", "0"),
                    ("limit", &page_limit.to_string()),
                    ("snap", "0"),
                    ("natsort", "0"),
                    ("record_open_time", "1"),
                    ("fc_mix", "0"),
                ])
                .send()
                .await?
                .error_for_status()?
                .json()
                .await?;
            let (items, server_limit, count) = parse_open_recursive_page(&json, cid)?;
            let got = items.len();
            all.extend(items);
            if server_limit > 0 {
                page_limit = server_limit;
            }
            if page == 1 || page.is_multiple_of(5) {
                tracing::info!(
                    cid = cid,
                    page = page,
                    fetched = all.len(),
                    total = count,
                    "Open API 递归拉取文件进度"
                );
            } else {
                tracing::debug!(
                    cid = cid,
                    page = page,
                    fetched = all.len(),
                    total = count,
                    "Open API 分页拉取文件"
                );
            }
            if got == 0 || (count > 0 && offset + got >= count) || got < page_limit {
                break;
            }
            offset += got;
            page += 1;
        }
        Ok(all)
    }

    /// Resolve a cloud directory path to its `file_id` via `POST /open/folder/get_info`.
    pub async fn get_dir_id_by_path(&self, cloud_path: &str) -> Result<String, DriverError> {
        let trimmed = cloud_path.trim().trim_matches('/');
        if trimmed.is_empty() {
            return Ok("0".into());
        }
        let norm = format!("/{trimmed}");
        let token = self.ensure_access_token().await?;
        let url = format!("{}/open/folder/get_info", self.endpoints.proapi_base);
        self.pace(&url).await;
        let json: serde_json::Value = self
            .client
            .post(&url)
            .bearer_auth(&token)
            .form(&[("path", norm.as_str())])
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
                    .unwrap_or("open folder/get_info by path failed")
                    .to_string(),
            });
        }
        let fid = json
            .pointer("/data/file_id")
            .map(json_val_to_string)
            .unwrap_or_default();
        if fid.is_empty() || fid == "0" {
            return Err(DriverError::NotFound(format!("目录不存在: {norm}")));
        }
        Ok(fid)
    }

    /// Resolve a cloud file or directory path to its `CloudObject`.
    pub async fn resolve_path_to_object(&self, cloud_path: &str) -> Result<CloudObject, DriverError> {
        let (parent_path, name) = split_parent_and_name(cloud_path)?;
        let parent_id = match self.get_dir_id_by_path(&parent_path).await {
            Ok(id) => id,
            Err(_) => {
                let mut cur = "0".to_string();
                for seg in parent_path.split('/').filter(|s| !s.trim().is_empty()) {
                    let children = self.list(&cur).await?;
                    cur = children
                        .into_iter()
                        .find(|o| o.is_dir && o.name == seg)
                        .map(|o| o.id)
                        .ok_or_else(|| DriverError::NotFound(format!("目录不存在: {parent_path}")))?;
                }
                cur
            }
        };
        let children = self.list(&parent_id).await?;
        children
            .into_iter()
            .find(|o| o.name == name)
            .ok_or_else(|| DriverError::NotFound(format!("路径不存在: {cloud_path}")))
    }
}

pub fn parse_open_recursive_page(
    json: &serde_json::Value,
    fallback_cid: &str,
) -> Result<(Vec<CloudObject>, usize, usize), DriverError> {
    if !json.get("state").is_some_and(json_state_ok) {
        return Err(DriverError::Api {
            code: json.get("code").map(json_val_to_i64).unwrap_or(-1),
            message: json
                .get("message")
                .and_then(|v| v.as_str())
                .unwrap_or("open recursive list failed")
                .to_string(),
        });
    }
    let limit = json.get("limit").map(json_val_to_i64).unwrap_or(0).max(0) as usize;
    let count = json.get("count").map(json_val_to_i64).unwrap_or(0).max(0) as usize;
    let arr = json
        .get("data")
        .and_then(|v| v.as_array())
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        let fc = item.get("fc").map(json_val_to_i64).unwrap_or(1);
        if fc == 0 {
            continue;
        }
        let fid = item.get("fid").map(json_val_to_string).unwrap_or_default();
        if fid.is_empty() {
            continue;
        }
        let pid = item.get("pid").map(json_val_to_string).unwrap_or_default();
        out.push(CloudObject {
            id: fid,
            parent_id: if pid.is_empty() {
                fallback_cid.to_string()
            } else {
                pid
            },
            name: item
                .get("fn")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string(),
            is_dir: false,
            size: item.get("fs").map(json_val_to_i64).unwrap_or(0).max(0) as u64,
            sha1: item
                .get("sha1")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string(),
            pick_code: item
                .get("pc")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string(),
            updated_at: item.get("upt").map(json_val_to_i64).unwrap_or(0),
        });
    }
    Ok((out, limit, count))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_open_recursive_files_page_and_skips_dirs() {
        let json = serde_json::json!({
            "state": true,
            "limit": 1150,
            "count": 2,
            "data": [
                { "fid": "d1", "pid": "0", "fn": "Folder", "fc": 0 },
                { "fid": "f1", "pid": "d1", "fn": "Show.mkv", "fc": 1, "fs": 2048, "pc": "pc_open", "upt": 99 }
            ]
        });
        let (items, limit, count) = parse_open_recursive_page(&json, "0").unwrap();
        assert_eq!((limit, count, items.len()), (1150, 2, 1));
        assert_eq!(items[0].parent_id, "d1");
        assert_eq!(items[0].pick_code, "pc_open");
    }
}
