//! Ultra-fast two-stage STRM crawler matching `pan-302`:
//! - Cookie: `chrome/downfolders` (all subdirs) + `webapi/files?show_dir=0` (all files)
//! - Open API: `/open/ufile/files?show_dir=0&cur=0` (all files) + deduped `folder/get_info` ancestors

use std::collections::HashMap;
use std::sync::Arc;

use super::AppState;
use crate::driver::cookie::CookieDriver;
use crate::driver::cookie::fast_sync::DownloadDirItem;
use crate::driver::open_api::OpenApiDriver;
use crate::store::CloudEntry;

const MAX_ANCESTOR_HOPS: usize = 64;

pub async fn crawl_fast_two_stage(
    state: &AppState,
    root_cid: &str,
    cloud_dir: &str,
) -> Result<Vec<CloudEntry>, String> {
    let clean = cloud_dir.trim().trim_matches('/');
    let has_cookie = state.driver.cookie_driver().await;
    let has_open = state.driver.open_api_driver().await;

    if let Some(cookie) = has_cookie
        && !clean.is_empty()
    {
        match crawl_cookie_two_stage(state, &cookie, clean).await {
            Ok(files) => return Ok(files),
            Err(err) => {
                if let Some(open) = &has_open {
                    tracing::warn!(cloud_dir = %cloud_dir, error = %err, "Cookie 超快速迭代失败，回退至 Open API 递归拉取");
                    return crawl_open_recursive(state, open, root_cid, clean).await;
                }
                return Err(err);
            }
        }
    }
    if let Some(open) = has_open {
        return crawl_open_recursive(state, &open, root_cid, clean).await;
    }
    Err("超快速迭代需要配置 Cookie 或 Open API 凭据".into())
}

async fn crawl_cookie_two_stage(
    state: &AppState,
    cookie: &Arc<CookieDriver>,
    clean_root: &str,
) -> Result<Vec<CloudEntry>, String> {
    let cloud_path = format!("/{clean_root}");
    tracing::info!(cloud_dir = %cloud_path, "开始 Cookie 两阶段超快速迭代");
    let pick_code = cookie
        .get_dir_pick_code(&cloud_path)
        .await
        .map_err(|e| format!("获取目录 pick_code 失败: {e}"))?;
    let (root, dirs) = cookie
        .download_dirs_by_pick_code(&pick_code)
        .await
        .map_err(|e| format!("downfolders 拉取目录失败: {e}"))?;
    if root.file_id.is_empty() {
        return Err(format!("downfolders 未返回根目录信息: {cloud_path}"));
    }
    tracing::info!(cloud_dir = %cloud_path, dirs = dirs.len(), "目录树 downfolders 加载完成");
    let files = cookie
        .list_all_files_by_dir_id(&root.file_id)
        .await
        .map_err(|e| format!("show_dir=0 拉取全部文件失败: {e}"))?;
    tracing::info!(cloud_dir = %cloud_path, files = files.len(), "全量文件列表拉取完成");

    let mut db_batch = Vec::with_capacity(dirs.len() + files.len() + 1);
    db_batch.push(CloudEntry {
        file_id: root.file_id.clone(),
        parent_id: root.parent_id.clone(),
        name: if root.name.is_empty() {
            clean_root.rsplit('/').next().unwrap_or(clean_root).to_string()
        } else {
            root.name.clone()
        },
        path: cloud_path.clone(),
        is_dir: true,
        size: 0,
        sha1: String::new(),
        pick_code: pick_code.clone(),
        updated_at: 0,
    });
    for item in dirs.values() {
        if item.file_id == root.file_id {
            continue;
        }
        let Some(rel) = find_rel_path(&item.file_id, &root.file_id, &dirs) else {
            continue;
        };
        db_batch.push(CloudEntry {
            file_id: item.file_id.clone(),
            parent_id: item.parent_id.clone(),
            name: item.name.clone(),
            path: join_clean(clean_root, &rel),
            is_dir: true,
            size: 0,
            sha1: String::new(),
            pick_code: String::new(),
            updated_at: 0,
        });
    }

    let mut file_entries = Vec::with_capacity(files.len());
    for f in files {
        let full_path = if f.parent_id == root.file_id || f.parent_id.is_empty() {
            format!("/{clean_root}/{}", f.name)
        } else if let Some(rel) = find_rel_path(&f.parent_id, &root.file_id, &dirs) {
            format!("{}/{}", join_clean(clean_root, &rel), f.name)
        } else {
            tracing::warn!(name = %f.name, pid = %f.parent_id, "跳过父目录缺失的文件");
            continue;
        };
        let entry = CloudEntry {
            file_id: f.id,
            parent_id: f.parent_id,
            name: f.name,
            path: full_path,
            is_dir: false,
            size: f.size,
            sha1: f.sha1,
            pick_code: f.pick_code,
            updated_at: f.updated_at,
        };
        db_batch.push(entry.clone());
        file_entries.push(entry);
    }

    // Do NOT touch `dir_sync_state`: bulk snapshots do not guarantee per-dir browse TTL semantics.
    let db = state.catalog_db.clone();
    let batch_len = db_batch.len();
    let _ = tokio::task::spawn_blocking(move || db.upsert_batch(&db_batch)).await;
    tracing::info!(
        cloud_dir = %cloud_path,
        dirs = dirs.len(),
        files = file_entries.len(),
        cached = batch_len,
        "Cookie 两阶段超快速迭代完成并写入目录缓存"
    );
    Ok(file_entries)
}

async fn crawl_open_recursive(
    state: &AppState,
    open: &Arc<OpenApiDriver>,
    root_cid: &str,
    clean_root: &str,
) -> Result<Vec<CloudEntry>, String> {
    let dir_id = if !root_cid.trim().is_empty() && root_cid.trim() != "0" {
        root_cid.trim().to_string()
    } else if clean_root.is_empty() {
        "0".to_string()
    } else {
        open.get_dir_id_by_path(clean_root)
            .await
            .map_err(|e| format!("open api 解析目录失败: {e}"))?
    };
    let files = open
        .list_all_files_recursive(&dir_id)
        .await
        .map_err(|e| format!("open api 递归拉取文件失败: {e}"))?;

    let mut parent_paths: HashMap<String, String> = HashMap::new();
    let mut pending_dirs: HashMap<String, CloudEntry> = HashMap::new();
    let mut file_entries = Vec::with_capacity(files.len());

    for f in files {
        let parent_path = if f.parent_id.is_empty() || f.parent_id == "0" {
            "/".to_string()
        } else if let Some(cached) = parent_paths.get(&f.parent_id) {
            cached.clone()
        } else if let Ok(Some(db_dir)) = state.catalog_db.get_by_id(&f.parent_id)
            && db_dir.path.starts_with('/')
        {
            parent_paths.insert(f.parent_id.clone(), db_dir.path.clone());
            db_dir.path
        } else {
            let chain = open
                .get_folder_ancestors(&f.parent_id)
                .await
                .map_err(|e| format!("open api 获取父目录 {} 失败: {e}", f.parent_id))?;
            let mut cur_path = String::new();
            for (id, pid, name) in chain {
                cur_path.push('/');
                cur_path.push_str(name.trim_matches('/'));
                parent_paths.insert(id.clone(), cur_path.clone());
                pending_dirs.insert(
                    id.clone(),
                    CloudEntry {
                        file_id: id,
                        parent_id: pid,
                        name,
                        path: cur_path.clone(),
                        is_dir: true,
                        size: 0,
                        sha1: String::new(),
                        pick_code: String::new(),
                        updated_at: 0,
                    },
                );
            }
            parent_paths
                .get(&f.parent_id)
                .cloned()
                .ok_or_else(|| format!("未解析到父目录路径: {}", f.parent_id))?
        };
        let full_path = if parent_path == "/" {
            format!("/{}", f.name)
        } else {
            format!("{}/{}", parent_path.trim_end_matches('/'), f.name)
        };
        file_entries.push(CloudEntry {
            file_id: f.id,
            parent_id: f.parent_id,
            name: f.name,
            path: full_path,
            is_dir: false,
            size: f.size,
            sha1: f.sha1,
            pick_code: f.pick_code,
            updated_at: f.updated_at,
        });
    }

    let mut db_batch: Vec<CloudEntry> = pending_dirs.into_values().collect();
    db_batch.extend(file_entries.iter().cloned());
    if !db_batch.is_empty() {
        let db = state.catalog_db.clone();
        let _ = tokio::task::spawn_blocking(move || db.upsert_batch(&db_batch)).await;
    }
    tracing::info!(
        cloud_dir = %clean_root,
        files = file_entries.len(),
        "Open API 递归迭代完成并写入目录缓存"
    );
    Ok(file_entries)
}

fn find_rel_path(
    start_id: &str,
    root_id: &str,
    dirs: &HashMap<String, DownloadDirItem>,
) -> Option<String> {
    let mut segs = Vec::new();
    let mut cur = start_id;
    for _ in 0..MAX_ANCESTOR_HOPS {
        if cur == root_id || cur == "0" || cur.is_empty() {
            segs.reverse();
            return Some(segs.join("/"));
        }
        let item = dirs.get(cur)?;
        segs.push(item.name.as_str());
        cur = item.parent_id.as_str();
    }
    None
}

fn join_clean(root: &str, rel: &str) -> String {
    let r = root.trim_matches('/');
    let s = rel.trim_matches('/');
    if s.is_empty() {
        format!("/{r}")
    } else {
        format!("/{r}/{s}")
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::sync::{Arc, Mutex};

    use axum::extract::Query;
    use axum::routing::get;
    use axum::{Json, Router};
    use crawler_process_plugin_sdk::{ListenTarget, PluginRuntimeEnv};
    use tokio::net::TcpListener;

    use super::*;
    use crate::driver::cookie::CookieEndpoints;
    use crate::driver::open_api::{OpenApiEndpoints, OpenTokenState};

    async fn mock_state(base: &str, cookie: bool, open: bool) -> (tempfile::TempDir, AppState) {
        let tmp = tempfile::tempdir().unwrap();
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
        let client = reqwest::Client::new();
        let c = cookie.then(|| {
            Arc::new(CookieDriver::with_endpoints(
                client.clone(),
                "UID=1; CID=2; SEID=3".into(),
                CookieEndpoints {
                    webapi_base: base.into(),
                    proapi_base: base.into(),
                    ..CookieEndpoints::default()
                },
            ))
        });
        let o = open.then(|| {
            Arc::new(OpenApiDriver::with_endpoints(
                client,
                "123".into(),
                OpenTokenState {
                    access_token: "tok".into(),
                    refresh_token: "rt".into(),
                    expires_at: chrono::Utc::now().timestamp() + 3600,
                },
                OpenApiEndpoints {
                    passport_base: base.into(),
                    proapi_base: base.into(),
                    qrcode_base: String::new(),
                },
                None,
            ))
        });
        state.driver.set_drivers_for_test(c, o).await;
        (tmp, state)
    }

    #[tokio::test]
    async fn cookie_two_stage_fast_sync_reconstructs_paths_and_persists_catalog() {
        let app = Router::new()
            .route(
                "/files/getid",
                get(|| async { Json(serde_json::json!({ "state": true, "id": "1" })) }),
            )
            .route(
                "/files",
                get(|Query(q): Query<HashMap<String, String>>| async move {
                    if q.get("show_dir").map(String::as_str) == Some("0") {
                        Json(serde_json::json!({
                            "state": true,
                            "cid": "10",
                            "limit": 7000,
                            "count": 1,
                            "data": [
                                { "fid": "f1", "pid": "", "cid": "20", "n": "Dune.mkv", "s": 500, "pc": "pc_f1", "te": 1 }
                            ]
                        }))
                    } else {
                        Json(serde_json::json!({
                            "state": true,
                            "data": [
                                { "fid": "", "cid": "10", "n": "media", "pc": "pc_media" }
                            ]
                        }))
                    }
                }),
            )
            .route(
                "/app/chrome/downfolders",
                get(|| async {
                    Json(serde_json::json!({
                        "state": true,
                        "data": {
                            "root": { "fid": "10", "pid": "1", "fn": "media" },
                            "list": [{ "fid": "20", "pid": "10", "fn": "movies" }],
                            "has_next_page": false
                        }
                    }))
                }),
            );
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { let _ = axum::serve(listener, app).await; });

        let (_tmp, state) = mock_state(&base, true, false).await;
        let files = crawl_fast_two_stage(&state, "10", "/disk/media").await.unwrap();
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].path, "/disk/media/movies/Dune.mkv");
        assert_eq!(files[0].pick_code, "pc_f1");
        assert!(state.catalog_db.get_by_path("/disk/media/movies/Dune.mkv").unwrap().is_some());
        assert!(state.catalog_db.get_dir_sync_state("20").unwrap().is_none());
    }

    #[tokio::test]
    async fn open_api_recursive_fast_sync_dedups_folder_info_calls() {
        let info_calls = Arc::new(Mutex::new(0usize));
        let app = Router::new()
            .route(
                "/open/ufile/files",
                get(|| async {
                    Json(serde_json::json!({
                        "state": true,
                        "limit": 1150,
                        "count": 2,
                        "data": [
                            { "fid": "e1", "pid": "s1", "fn": "E01.mkv", "fc": 1, "fs": 10, "pc": "pc1" },
                            { "fid": "e2", "pid": "s1", "fn": "E02.mkv", "fc": 1, "fs": 20, "pc": "pc2" }
                        ]
                    }))
                }),
            )
            .route(
                "/open/folder/get_info",
                get({
                    let calls = info_calls.clone();
                    move || {
                        let calls = calls.clone();
                        async move {
                            *calls.lock().unwrap() += 1;
                            Json(serde_json::json!({
                                "state": true,
                                "data": {
                                    "file_id": "s1",
                                    "file_name": "Season 1",
                                    "paths": [{ "file_id": "0", "file_name": "root" }, { "file_id": "d1", "file_name": "disk" }]
                                }
                            }))
                        }
                    }
                }),
            );
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { let _ = axum::serve(listener, app).await; });

        let (_tmp, state) = mock_state(&base, false, true).await;
        let files = crawl_fast_two_stage(&state, "d1", "/disk").await.unwrap();
        assert_eq!(files.len(), 2);
        assert_eq!(*info_calls.lock().unwrap(), 1, "must query ancestor chain once per parent_id");
        assert_eq!(files[0].path, "/disk/Season 1/E01.mkv");
        assert_eq!(files[1].path, "/disk/Season 1/E02.mkv");
    }
}
