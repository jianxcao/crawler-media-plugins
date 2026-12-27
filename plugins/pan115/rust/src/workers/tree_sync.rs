//! Directory-tree export sync (`files/export_dir` UTF-16LE parser) matching `pan-302`.

use std::path::Path;
use std::time::Duration;

use super::AppState;
use crate::config::cloud_path_in_dir;
use crate::store::CloudEntry;

const EXPORT_POLL_INTERVAL: Duration = Duration::from_secs(5);
const EXPORT_TIMEOUT: Duration = Duration::from_secs(15 * 60);

/// Compute the base prefix passed to the `export_dir` parser so two-level roots like
/// `/disk/media` do not duplicate the exported top folder name.
pub fn strm_tree_base_path(cloud_path: &str) -> String {
    let clean = cloud_path.trim().trim_matches('/');
    if clean.is_empty() {
        return String::new();
    }
    let parts: Vec<&str> = clean.split('/').filter(|s| !s.is_empty()).collect();
    if parts.len() <= 2 {
        String::new()
    } else {
        parts[..parts.len() - 2].join("/")
    }
}

/// Decode UTF-16LE bytes (with optional `0xFF 0xFE` BOM) into a UTF-8 `String`.
pub fn decode_utf16le(bytes: &[u8]) -> String {
    let data = if bytes.len() >= 2 && bytes[0] == 0xFF && bytes[1] == 0xFE {
        &bytes[2..]
    } else {
        bytes
    };
    let units: Vec<u16> = data
        .as_chunks::<2>()
        .0
        .iter()
        .copied()
        .map(u16::from_le_bytes)
        .collect();
    String::from_utf16_lossy(&units)
}

fn match_tree_prefix(line: &str) -> Option<(usize, &str)> {
    // Matches `(| )+|-(.*)` exactly as in pan-302's `CRETreePrefixMatch`.
    let mut rest = line;
    let mut pairs = 0usize;
    while let Some(after) = rest.strip_prefix("| ") {
        rest = after;
        pairs += 1;
    }
    if pairs == 0 {
        return None;
    }
    let name = rest.strip_prefix("|-")?;
    Some((pairs, name))
}

fn normalize_joined(base: &str, stack: &[String]) -> String {
    let mut segs: Vec<&str> = Vec::new();
    for s in base.split('/') {
        let t = s.trim();
        if !t.is_empty() {
            segs.push(t);
        }
    }
    for s in stack {
        let t = s.trim_matches('/');
        if !t.is_empty() {
            segs.push(t);
        }
    }
    if segs.is_empty() {
        "/".into()
    } else {
        format!("/{}", segs.join("/"))
    }
}

/// Parse 115's UTF-16LE `export_dir` output and return file paths inside `cloud_dir`.
pub fn parse_tree_entries(bytes: &[u8], cloud_dir: &str) -> Vec<String> {
    let text = decode_utf16le(bytes);
    let base = strm_tree_base_path(cloud_dir);
    let mut lines = text.lines();
    let Some(first_line) = lines.next() else {
        return Vec::new();
    };
    let mut stack: Vec<String> = Vec::new();
    let mut nodes: Vec<String> = Vec::new();
    let mut depth = 0usize;

    let root_sep = "|——";
    if let Some(idx) = first_line.find(root_sep) {
        let mut root_name = first_line[idx + root_sep.len()..]
            .trim_end_matches('\r')
            .to_string();
        if root_name == "根目录" {
            root_name.clear();
        }
        stack.push(root_name);
        nodes.push(normalize_joined(&base, &stack));
    }

    for raw_line in lines {
        let line = raw_line.trim_end_matches('\r');
        if line.is_empty() {
            continue;
        }
        if let Some((pairs, name)) = match_tree_prefix(line) {
            depth = pairs;
            if depth < stack.len() {
                stack[depth] = name.to_string();
                stack.truncate(depth + 1);
            } else {
                stack.push(name.to_string());
                depth = stack.len() - 1;
            }
            nodes.push(normalize_joined(&base, &stack));
        } else if let Some(slot) = stack.get_mut(depth) {
            slot.push('\n');
            slot.push_str(line);
            if let Some(last) = nodes.last_mut() {
                *last = normalize_joined(&base, &stack);
            }
        }
    }

    nodes
        .into_iter()
        .filter(|p| {
            cloud_path_in_dir(p, cloud_dir)
                && Path::new(p).extension().is_some_and(|ext| !ext.is_empty())
        })
        .collect()
}

/// Export directory tree via 115 Cookie `files/export_dir`, parse it locally, and clean up.
pub async fn crawl_via_export_tree(
    state: &AppState,
    root_cid: &str,
    cloud_dir: &str,
) -> Result<Vec<CloudEntry>, String> {
    let trimmed = cloud_dir.trim().trim_matches('/');
    if trimmed.is_empty() {
        return Err("目录树导出模式不支持根目录，请指定具体子目录".into());
    }
    let cookie = state
        .driver
        .cookie_driver()
        .await
        .ok_or_else(|| "目录树导出模式仅支持 Cookie 通道，请先配置 Cookie".to_string())?;
    let dir_id = if !root_cid.trim().is_empty() && root_cid.trim() != "0" {
        root_cid.trim().to_string()
    } else {
        cookie
            .get_dir_id(cloud_dir)
            .await
            .map_err(|e| format!("获取目录 cid 失败: {e}"))?
    };

    tracing::info!(cloud_dir = %cloud_dir, cid = %dir_id, "开始 115 目录树导出同步");
    let export_id = cookie
        .export_dir(&dir_id, "0")
        .await
        .map_err(|e| format!("ExportDir 提交失败: {e}"))?;
    let exported = cookie
        .wait_for_export(&export_id, EXPORT_POLL_INTERVAL, EXPORT_TIMEOUT)
        .await
        .map_err(|e| format!("等待目录树导出完成失败: {e}"))?;
    tracing::info!(
        cloud_dir = %cloud_dir,
        export_id = %export_id,
        file_id = %exported.file_id,
        "目录树导出就绪，开始下载"
    );

    let tmp_path = state
        .env
        .data_dir
        .join("tmp")
        .join(format!("strm_tree_{export_id}.txt"));
    // Download exported UTF-16LE tree using Cookie `/files/download` and forwarding any
    // returned `Set-Cookie` token (115 CDN rejects `.txt` tree downloads without it).
    let dl_res = async {
        let ua = crate::driver::cookie::appver::browser_user_agent();
        let dl_api = format!("{}/files/download", cookie.endpoints.webapi_base);
        let api_resp = state
            .driver
            .client
            .get(&dl_api)
            .header(reqwest::header::COOKIE, &cookie.cookie)
            .header(reqwest::header::USER_AGENT, &ua)
            .query(&[("pickcode", exported.pick_code.as_str())])
            .send()
            .await?
            .error_for_status()?;
        let mut cookie_header = cookie.cookie.clone();
        for val in api_resp.headers().get_all(reqwest::header::SET_COOKIE) {
            if let Ok(s) = val.to_str()
                && let Some(pair) = s.split(';').next()
                && !pair.trim().is_empty()
            {
                cookie_header.push_str("; ");
                cookie_header.push_str(pair.trim());
            }
        }
        let json: serde_json::Value = api_resp.json().await?;
        let file_url = json
            .get("file_url")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                crate::driver::DriverError::Protocol(format!(
                    "files/download 未返回 file_url: {}",
                    json.get("msg").and_then(|v| v.as_str()).unwrap_or("")
                ))
            })?;
        if let Some(parent) = tmp_path.parent() {
            tokio::fs::create_dir_all(parent).await?;
        }
        let resp = state
            .driver
            .client
            .get(file_url)
            .header(reqwest::header::USER_AGENT, &ua)
            .header(reqwest::header::COOKIE, cookie_header)
            .send()
            .await?
            .error_for_status()?;
        let bytes = resp.bytes().await?;
        tokio::fs::write(&tmp_path, &bytes).await?;
        Ok::<(), crate::driver::DriverError>(())
    }
    .await;

    // Best-effort delete exported tree file from 115 cloud regardless of download outcome.
    if !exported.file_id.is_empty() {
        let cookie_del = cookie.clone();
        let fid = exported.file_id.clone();
        tokio::spawn(async move {
            if let Err(err) = cookie_del.delete(std::slice::from_ref(&fid)).await {
                tracing::warn!(file_id = %fid, error = %err, "删除云端临时导出目录树文件失败");
            }
        });
    }

    dl_res.map_err(|e| format!("下载目录树文件失败: {e}"))?;
    let read_res = tokio::fs::read(&tmp_path).await;
    if let Err(error) = tokio::fs::remove_file(&tmp_path).await {
        tracing::warn!(%error, path=%tmp_path.display(), "清理本地导出目录树文件失败");
    }
    let bytes = read_res.map_err(|e| format!("读取目录树文件失败: {e}"))?;

    Ok(parse_cached_entries(state, &bytes, cloud_dir))
}

fn parse_cached_entries(state: &AppState, bytes: &[u8], cloud_dir: &str) -> Vec<CloudEntry> {
    let file_paths = parse_tree_entries(bytes, cloud_dir);
    tracing::info!(cloud_dir = %cloud_dir, files = file_paths.len(), "目录树文件解析完成");

    let mut entries = Vec::with_capacity(file_paths.len());
    for path in file_paths {
        let name = path.rsplit('/').next().unwrap_or("").to_string();
        let cached = state.catalog_db.get_by_path(&path).unwrap_or_else(|error| {
            tracing::warn!(%error, %path, "读取目录缓存失败，保留导出路径");
            None
        });
        let pick_code = cached
            .as_ref()
            .map(|c| c.pick_code.clone())
            .unwrap_or_default();
        let file_id = cached
            .as_ref()
            .map(|c| c.file_id.clone())
            .unwrap_or_default();
        let parent_id = cached
            .as_ref()
            .map(|c| c.parent_id.clone())
            .unwrap_or_default();
        let size = cached.as_ref().map(|c| c.size).unwrap_or(0);
        entries.push(CloudEntry {
            file_id,
            parent_id,
            name,
            path,
            is_dir: false,
            size,
            sha1: String::new(),
            pick_code,
            updated_at: 0,
        });
    }
    entries
}

#[cfg(test)]
mod tests {
    use super::*;

    fn to_utf16le(text: &str, bom: bool) -> Vec<u8> {
        let mut out = Vec::new();
        if bom {
            out.extend_from_slice(&[0xFF, 0xFE]);
        }
        for u in text.encode_utf16() {
            out.extend_from_slice(&u.to_le_bytes());
        }
        out
    }

    #[test]
    fn strm_tree_base_path_matches_pan_302() {
        assert_eq!(strm_tree_base_path("/test"), "");
        assert_eq!(strm_tree_base_path("/disk/media"), "");
        assert_eq!(strm_tree_base_path("disk/media"), "");
        assert_eq!(strm_tree_base_path("/disk/media/anime"), "disk");
    }

    #[test]
    fn parse_tree_entries_handles_bom_nested_dirs_and_multiline_names() {
        let sample = "|——media\r\n| |-movies\r\n| | |-Dune (2021).mkv\r\n| | |-MultiLine\r\nPart2.mp4\r\n| |-notes\r\n| | |-readme.txt\r\n";
        let bytes = to_utf16le(sample, true);
        let parsed = parse_tree_entries(&bytes, "/disk/media");
        assert!(!parsed.contains(&"/media/movies/Dune (2021).mkv".to_string()));

        // Two-level export where 115 root line is `|——根目录` and folder is nested directly under it:
        let sample2 = "|——根目录\n| |-disk\n| | |-media\n| | | |-movies\n| | | | |-Dune (2021).mkv\n| | | | |-Line1\nLine2.mp4\n";
        let files = parse_tree_entries(&to_utf16le(sample2, true), "/disk/media");
        assert_eq!(
            files,
            vec![
                "/disk/media/movies/Dune (2021).mkv",
                "/disk/media/movies/Line1\nLine2.mp4",
            ]
        );

        // Without BOM for deeper directory `/disk/media/anime`
        let sample3 = "|——media\n| |-anime\n| | |-Show\n| | | |-EP01.mkv\n";
        let files3 = parse_tree_entries(&to_utf16le(sample3, false), "/disk/media/anime");
        assert_eq!(files3, vec!["/disk/media/anime/Show/EP01.mkv"]);
    }
}
