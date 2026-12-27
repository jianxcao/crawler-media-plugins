mod recovery;

use axum::extract::Query;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use axum::routing::get;
use axum::{Json, Router};
use crawler_process_plugin_sdk::{ListenTarget, PluginAction, PluginRuntimeEnv};
use tokio::net::TcpListener;

use super::*;
use crate::driver::cookie::{CookieDriver, CookieEndpoints};
use crate::driver::open_api::{OpenApiDriver, OpenApiEndpoints, OpenTokenState};

async fn setup_mock_state(
    data_dir: &std::path::Path,
    strm_dir: &std::path::Path,
    events_slot: Arc<Mutex<serde_json::Value>>,
) -> AppState {
    let app = Router::new()
        .route(
            "/behavior/detail",
            get({
                let slot = events_slot.clone();
                move |Query(query): Query<HashMap<String, String>>| {
                    let slot = slot.clone();
                    async move {
                        let mut response = slot.lock().unwrap().clone();
                        let offset = query["offset"].parse::<usize>().unwrap();
                        let limit = query["limit"].parse::<usize>().unwrap();
                        if let Some(list) = response["data"]["list"].as_array() {
                            let more = list.len() > offset + limit;
                            let page: Vec<_> =
                                list.iter().skip(offset).take(limit).cloned().collect();
                            response["data"]["list"] = serde_json::Value::Array(page);
                            if more {
                                response["data"]["next_page"] = serde_json::json!(1);
                            }
                        }
                        Json(response)
                    }
                }
            }),
        )
        .route(
            "/files",
            get(|Query(query): Query<HashMap<String, String>>| async move {
                if query["cid"] == "season-1" {
                    Json(serde_json::json!({"state":true,"data":[{
                        "fid":"episode", "n":"Episode.mkv", "pc":"pc_episode", "s":100
                    }]}))
                } else {
                    Json(serde_json::json!({"state":true,"data":[]}))
                }
            }),
        )
        .route(
            "/open/folder/get_info",
            get(|| async {
                Json(serde_json::json!({
                    "state": true,
                    "data": {
                        "file_id": "season-1",
                        "file_name": "Season 1",
                        "file_category": "0",
                        "paths": [
                            { "file_id": "0", "file_name": "root" },
                            { "file_id": "disk", "file_name": "disk" },
                            { "file_id": "media", "file_name": "media" },
                            { "file_id": "china", "file_name": "china" },
                            { "file_id": "show-1", "file_name": "DemoShow" }
                        ]
                    }
                }))
            }),
        );
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let base = format!("http://{addr}");
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let mut env = PluginRuntimeEnv {
        plugin_id: "cm.pan115".into(),
        version: "1.0.0".into(),
        generation: 1,
        listen: ListenTarget::Tcp("127.0.0.1:0".parse().unwrap()),
        data_dir: data_dir.to_path_buf(),
        writable_dirs: std::collections::BTreeMap::new(),
        library_roots: Vec::new(),
    };
    env.writable_dirs
        .insert("strm_output".into(), vec![strm_dir.to_path_buf()]);
    let state = AppState::init(env).await.unwrap();
    let mut cfg = state.config.read().await.clone();
    cfg.strm.public_base_url = "http://127.0.0.1:18765".into();
    cfg.strm_mappings.clear();
    cfg.strm_mappings.push(StrmMappingRule {
        id: "r1".into(),
        name: "All".into(),
        enabled: true,
        cloud_cid: "0".into(),
        cloud_dir: "/disk/media".into(),
        library_id: String::new(),
        root_id: String::new(),
        target_subdir: String::new(),
        output_dir: strm_dir.to_string_lossy().to_string(),
        keep_cloud_prefix: true,
        mode: "cache".into(),
        jump_dirs: Vec::new(),
        download_subtitles: false,
        skip_existing_strm: true,
        prune_stale: false,
        schedule_enabled: false,
        interval_minutes: 60,
        life_event_sync: true,
    });
    state.save_and_reload_config(cfg).await.unwrap();

    let client = reqwest::Client::new();
    let cookie = CookieDriver::with_endpoints(
        client.clone(),
        "UID=1; CID=2; SEID=3".into(),
        CookieEndpoints {
            webapi_base: base.clone(),
            proapi_base: base.clone(),
            life_base: base.clone(),
            passport_base: base.clone(),
            ..CookieEndpoints::default()
        },
    );
    let open = OpenApiDriver::with_endpoints(
        client,
        "123".into(),
        OpenTokenState {
            access_token: "tok".into(),
            refresh_token: "rt".into(),
            expires_at: chrono::Utc::now().timestamp() + 3600,
        },
        OpenApiEndpoints {
            passport_base: base.clone(),
            proapi_base: base,
            qrcode_base: String::new(),
        },
        None,
    );
    state
        .driver
        .set_drivers_for_test(Some(Arc::new(cookie)), Some(Arc::new(open)))
        .await;
    state
}

#[tokio::test]
async fn uncached_parent_id_resolved_remotely_writes_strm_and_enqueues_path_refresh() {
    let tmp = tempfile::tempdir().unwrap();
    let data_dir = tmp.path().join("data");
    let strm_dir = tmp.path().join("strm");
    std::fs::create_dir_all(&strm_dir).unwrap();
    let slot = Arc::new(Mutex::new(serde_json::json!({
        "state": 1,
        "data": { "next_page": 0, "list": [] }
    })));
    let state = setup_mock_state(&data_dir, &strm_dir, slot.clone()).await;
    state
        .state_db
        .save_life_event_cursor(100, now_ms())
        .unwrap();

    *slot.lock().unwrap() = serde_json::json!({
        "state": 1,
        "data": {
            "next_page": 0,
            "list": [
                {
                    "id": 200,
                    "type": 2,
                    "file_id": "ep-1",
                    "parent_id": "season-1",
                    "file_name": "DemoShow - S01E01.mp4",
                    "pick_code": "pc_ep1",
                    "update_time": 1700000001
                }
            ]
        }
    });

    let summary = run_life_events_poll(&state).await.unwrap();
    assert_eq!(summary.inserted, 1);
    assert!(summary.triggered_strm_sync);
    let expected = std::fs::canonicalize(&strm_dir)
        .unwrap()
        .join("disk/media/china/DemoShow/Season 1/DemoShow - S01E01.strm");
    assert!(expected.exists(), "expected {}", expected.display());
    let actions = state.action_hub.pending(50).unwrap();
    assert_eq!(actions.len(), 1);
    match &actions[0] {
        PluginAction::LibraryRefresh(a) => {
            assert!(a.library_id.is_none());
            assert!(a.paths.contains(&expected.to_string_lossy().to_string()));
        }
        other => panic!("unexpected action: {other:?}"),
    }

    // Delete event removes local .strm and enqueues path-based refresh.
    *slot.lock().unwrap() = serde_json::json!({
        "state": 1,
        "data": {
            "next_page": 0,
            "list": [
                {
                    "id": 201,
                    "type": 22,
                    "file_id": "ep-1",
                    "parent_id": "season-1",
                    "file_name": "DemoShow - S01E01.mp4",
                    "pick_code": "",
                    "update_time": 1700000002
                }
            ]
        }
    });
    let del_summary = run_life_events_poll(&state).await.unwrap();
    assert!(del_summary.triggered_strm_sync);
    assert!(!expected.exists());
    let actions = state.action_hub.pending(50).unwrap();
    assert_eq!(actions.len(), 2);
}

#[tokio::test]
async fn initial_zero_cursor_records_events_without_writing_strm() {
    let tmp = tempfile::tempdir().unwrap();
    let data_dir = tmp.path().join("data");
    let strm_dir = tmp.path().join("strm");
    std::fs::create_dir_all(&strm_dir).unwrap();
    let slot = Arc::new(Mutex::new(serde_json::json!({
        "state": 1,
        "data": {
            "next_page": 0,
            "list": [
                {
                    "id": 500,
                    "type": 2,
                    "file_id": "old-ep",
                    "parent_id": "season-1",
                    "file_name": "Old - S01E01.mp4",
                    "pick_code": "pc_old",
                    "update_time": 1700000000
                }
            ]
        }
    })));
    let state = setup_mock_state(&data_dir, &strm_dir, slot).await;
    let summary = run_life_events_poll(&state).await.unwrap();
    assert_eq!(summary.inserted, 1);
    assert_eq!(summary.last_event_id, 500);
    assert!(!summary.triggered_strm_sync);
    assert!(state.action_hub.pending(50).unwrap().is_empty());
}

#[tokio::test]
async fn new_folder_with_bogus_zero_parent_id_does_not_poison_path_lookup() {
    let tmp = tempfile::tempdir().unwrap();
    let data_dir = tmp.path().join("data");
    let strm_dir = tmp.path().join("strm");
    std::fs::create_dir_all(&strm_dir).unwrap();
    let slot = Arc::new(Mutex::new(serde_json::json!({
        "state": 1,
        "data": { "next_page": 0, "list": [] }
    })));
    let state = setup_mock_state(&data_dir, &strm_dir, slot.clone()).await;
    state
        .state_db
        .save_life_event_cursor(100, now_ms())
        .unwrap();

    // Real 115 behavior/detail returns newest-first AND sends parent_id="0" for type 17 NEW_FOLDER.
    *slot.lock().unwrap() = serde_json::json!({
        "state": 1,
        "data": {
            "next_page": 0,
            "list": [
                {
                    "id": 202,
                    "type": 23,
                    "file_id": "ep-copy",
                    "parent_id": "season-1",
                    "file_name": "Season 1 - E02.mp4",
                    "pick_code": "pc_copy2",
                    "update_time": 1700000002
                },
                {
                    "id": 201,
                    "type": 17,
                    "file_id": "season-1",
                    "parent_id": "0",
                    "file_name": "Season 1",
                    "pick_code": "",
                    "update_time": 1700000001
                }
            ]
        }
    });

    let summary = run_life_events_poll(&state).await.unwrap();
    assert_eq!(summary.inserted, 2);
    assert!(
        summary.triggered_strm_sync,
        "copy inside newly created folder must trigger strm sync"
    );
    let expected = std::fs::canonicalize(&strm_dir)
        .unwrap()
        .join("disk/media/china/DemoShow/Season 1/Season 1 - E02.strm");
    assert!(expected.exists(), "expected {}", expected.display());
    let dir_row = state.catalog_db.get_by_id("season-1").unwrap().unwrap();
    assert_eq!(dir_row.path, "/disk/media/china/DemoShow/Season 1");
}
