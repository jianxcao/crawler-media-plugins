//! End-to-end tests for `cm.pan115` HTTP server, HMAC playback (302 & Range proxy),
//! `transfer.completed` -> mock 115 rapid upload -> `replace_with_strm`, check-in & life events.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::extract::{Form, Query};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::IntoResponse;
use axum::routing::{get, post};
use axum::{Json, Router};
use cm_pan115::config::{LibraryUploadRule, PlayMode};
use cm_pan115::driver::cookie::{CookieDriver, CookieEndpoints};
use cm_pan115::driver::open_api::{OpenApiDriver, OpenApiEndpoints, OpenTokenState};
use cm_pan115::http::build_router;
use cm_pan115::workers::{AppState, compute_strm_sig};
use crawler_process_plugin_sdk::{
    ActionAckOutcome, ActionAckRequest, HostEvent, LibraryRootEntry, LibraryRoots, ListenTarget,
    PendingActionsResponse, PluginAction, PluginRuntimeEnv, TransferCompletedEvent,
};
use serde_json::json;

async fn spawn_axum(router: Router) -> std::net::SocketAddr {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, router).await;
    });
    addr
}

async fn mock_115_server() -> (
    std::net::SocketAddr,
    Arc<Mutex<Option<String>>>,
    Arc<std::sync::atomic::AtomicUsize>,
    Arc<std::sync::atomic::AtomicUsize>,
) {
    let seen_ua: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
    let list_calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let list_phase = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let ua_clone = seen_ua.clone();
    let calls_clone = list_calls.clone();
    let phase_clone = list_phase.clone();

    let app = Router::new()
        .route(
            "/files",
            get({
                move |Query(q): Query<BTreeMap<String, String>>| {
                    let calls = calls_clone.clone();
                    let phase = phase_clone.clone();
                    async move {
                        calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                        let cid = q.get("cid").map(String::as_str).unwrap_or("0");
                        let data = if cid == "dir-skip" {
                            json!([
                                { "fid": "f-skip", "n": "SkipMe.mkv", "s": 100, "pc": "pc_skip", "te": 10 }
                            ])
                        } else if phase.load(std::sync::atomic::Ordering::SeqCst) == 0 {
                            json!([
                                { "cid": "dir-skip", "n": "temp", "te": 10 },
                                { "fid": "f-keep", "n": "Keep.mkv", "s": 200, "pc": "pc_stream", "te": 20 },
                                { "fid": "f-sub", "n": "Keep.srt", "s": 16, "pc": "pc_stream", "te": 20 },
                                { "fid": "f-gone", "n": "Gone.mkv", "s": 50, "pc": "pc_gone", "te": 20 }
                            ])
                        } else {
                            json!([
                                { "fid": "f-keep", "n": "Keep.mkv", "s": 200, "pc": "pc_stream", "te": 20 }
                            ])
                        };
                        Json(json!({ "state": true, "data": data }))
                    }
                }
            }),
        )
        .route(
            "/files/move",
            post(|| async { Json(json!({ "state": true })) }),
        )
        .route(
            "/files/copy",
            post(|| async { Json(json!({ "state": true })) }),
        )
        .route(
            "/open/user/info",
            get(|| async {
                Json(json!({
                    "state": true,
                    "code": 0,
                    "data": {
                        "user_name": "demo_user",
                        "vip_info": { "level_name": "VIP" },
                        "rt_space_info": {
                            "all_total": { "size": 10_000 },
                            "all_use": { "size": 2_500 },
                            "all_remain": { "size": 7_500 }
                        }
                    }
                }))
            }),
        )
        .route(
            "/share/snap",
            get(|| async {
                Json(json!({
                    "state": true,
                    "data": {
                        "list": [
                            { "fid": "sf-1", "n": "Shared.mkv", "s": 1024, "fc": 1 }
                        ]
                    }
                }))
            }),
        )
        .route(
            "/share/receive",
            post(|| async { Json(json!({ "state": true })) }),
        )
        .route(
            "/web/lixian/",
            post(|| async { Json(json!({ "state": true, "msg": "ok" })) }),
        )
        .route(
            "/open/ufile/downurl",
            post({
                move |headers: HeaderMap, Form(_form): Form<BTreeMap<String, String>>| {
                    let ua_clone = ua_clone.clone();
                    async move {
                        let ua = headers
                            .get(header::USER_AGENT)
                            .and_then(|v| v.to_str().ok())
                            .unwrap_or("")
                            .to_string();
                        *ua_clone.lock().unwrap() = Some(ua);
                        Json(json!({
                            "state": true,
                            "code": 0,
                            "data": {
                                "100": {
                                    "file_name": "demo.mkv",
                                    "file_size": 10,
                                    "url": { "url": "https://cdn.example.com/demo.mkv?token=1" }
                                }
                            }
                        }))
                    }
                }
            }),
        )
        .route(
            "/open/folder/get_info",
            get(|| async {
                Json(json!({ "state": true, "code": 0, "data": [] }))
            }),
        )
        .route(
            "/open/ufile/files",
            get(|| async {
                Json(json!({ "state": true, "code": 0, "data": [], "count": 0 }))
            }),
        )
        .route(
            "/open/folder/add",
            post(|| async {
                Json(json!({ "state": true, "code": 0, "data": { "file_id": "folder-1" } }))
            }),
        )
        .route(
            "/open/upload/init",
            post(|| async {
                Json(json!({
                    "state": true,
                    "code": 0,
                    "data": {
                        "status": 2,
                        "file_id": "cloud-f-1",
                        "pick_code": "pc_rapid_1",
                        "file_name": "demo.mkv",
                        "file_size": 11
                    }
                }))
            }),
        )
        .route(
            "/stream/demo.mkv",
            get(|headers: HeaderMap| async move {
                let bytes = b"0123456789abcdef";
                if let Some(range) = headers.get(header::RANGE).and_then(|v| v.to_str().ok())
                    && range == "bytes=2-5"
                {
                    return (
                        StatusCode::PARTIAL_CONTENT,
                        [
                            (header::CONTENT_RANGE, "bytes 2-5/16"),
                            (header::ACCEPT_RANGES, "bytes"),
                        ],
                        &bytes[2..6],
                    )
                        .into_response();
                }
                (StatusCode::OK, &bytes[..]).into_response()
            }),
        )
        .route(
            "/app/1.0/web/1.0/check/sso",
            get(|| async {
                Json(json!({ "state": true, "data": { "user_id": 42 } }))
            }),
        )
        .route(
            "/app/uploadinfo",
            get(|| async { Json(json!({ "userkey": "uk-1" })) }),
        )
        .route(
            "/android/2.0/user/points_sign",
            get(|| async {
                Json(json!({ "state": true, "code": 0, "data": { "is_sign_today": 0 } }))
            })
            .post(|| async {
                Json(json!({ "state": true, "code": 0, "message": "ok" }))
            }),
        )
        .route(
            "/behavior/detail",
            get(|Query(_q): Query<BTreeMap<String, String>>| async {
                Json(json!({
                    "state": true,
                    "data": {
                        "next_page": 0,
                        "list": [
                            {
                                "id": 5001,
                                "type": 2,
                                "file_id": "9991",
                                "parent_id": "0",
                                "file_name": "LifeDemo.mkv",
                                "pick_code": "pc_life_1",
                                "update_time": 1_700_000_000,
                                "date": "2026-12-25"
                            }
                        ]
                    }
                }))
            }),
        );

    let addr = spawn_axum(app).await;
    (addr, seen_ua, list_calls, list_phase)
}

#[tokio::test]
async fn plugin_health_play_redirect_proxy_upload_checkin_and_life_events() {
    let data_dir = tempfile::tempdir().unwrap();
    let media_dir = tempfile::tempdir().unwrap();
    let local_file = media_dir.path().join("demo.mkv");
    tokio::fs::write(&local_file, b"hello world").await.unwrap();

    let (mock_addr, seen_ua, list_calls, list_phase) = mock_115_server().await;
    let mock_base = format!("http://{mock_addr}");

    let env = PluginRuntimeEnv {
        plugin_id: "cm.pan115".into(),
        version: "1.0.0".into(),
        generation: 1,
        listen: ListenTarget::Tcp("127.0.0.1:0".parse().unwrap()),
        data_dir: data_dir.path().to_path_buf(),
        library_roots: vec![LibraryRoots {
            library_id: "lib-1".into(),
            name: "Movies".into(),
            roots: vec![LibraryRootEntry {
                root_id: "r1".into(),
                path: media_dir.path().to_path_buf(),
            }],
        }],
        writable_dirs: BTreeMap::new(),
    };
    let state = AppState::init(env).await.unwrap();

    // Configure rule & mock drivers.
    {
        let mut cfg = state.config.write().await;
        cfg.strm.public_base_url = "http://127.0.0.1:18765".into();
        cfg.strm.play_mode = PlayMode::Redirect;
        cfg.upload_rules.push(LibraryUploadRule {
            library_id: "lib-1".into(),
            enabled: true,
            target_dir: "/Movies".into(),
            delete_local: true,
            min_size_bytes: 0,
        });
    }
    let open = Arc::new(OpenApiDriver::with_endpoints(
        state.driver.client.clone(),
        "100197296".into(),
        OpenTokenState {
            access_token: "tok-1".into(),
            refresh_token: "rt-1".into(),
            expires_at: chrono::Utc::now().timestamp() + 3600,
        },
        OpenApiEndpoints {
            passport_base: mock_base.clone(),
            proapi_base: mock_base.clone(),
            qrcode_base: mock_base.clone(),
        },
        None,
    ));
    let cookie = Arc::new(CookieDriver::with_endpoints(
        state.driver.client.clone(),
        "UID=1; CID=2".into(),
        CookieEndpoints {
            webapi_base: mock_base.clone(),
            proapi_base: mock_base.clone(),
            passport_base: mock_base.clone(),
            life_base: mock_base.clone(),
            checkin_url: format!("{mock_base}/android/2.0/user/points_sign"),
            upload_init_url: format!("{mock_base}/4.0/initupload.php"),
            oss_token_url: format!("{mock_base}/3.0/gettoken.php"),
            offline_url: format!("{mock_base}/web/lixian/"),
        },
    ));
    state
        .driver
        .set_drivers_for_test(Some(cookie), Some(open))
        .await;

    let secret = state.config.read().await.strm.sign_secret.clone();
    let plugin_addr = spawn_axum(build_router(state.clone())).await;
    let base = format!("http://{plugin_addr}");
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();

    // 1. Health check.
    let health = client.get(format!("{base}/healthz")).send().await.unwrap();
    assert_eq!(health.status(), StatusCode::OK);

    // 2. Bad HMAC rejected.
    let bad = client
        .get(format!("{base}/play/pc_rapid_1?sig=deadbeef"))
        .send()
        .await
        .unwrap();
    assert_eq!(bad.status(), StatusCode::FORBIDDEN);

    // 3. Valid HMAC -> 302 redirect with forwarded User-Agent.
    let sig = compute_strm_sig(&secret, "pc_rapid_1");
    let redir = client
        .get(format!("{base}/play/pc_rapid_1?sig={sig}"))
        .header(header::USER_AGENT, "Infuse/8.0")
        .send()
        .await
        .unwrap();
    assert_eq!(redir.status(), StatusCode::FOUND);
    assert_eq!(
        redir.headers().get(header::LOCATION).unwrap().to_str().unwrap(),
        "https://cdn.example.com/demo.mkv?token=1"
    );
    assert_eq!(seen_ua.lock().unwrap().as_deref(), Some("Infuse/8.0"));

    // 4. Proxy mode Range 206 streaming.
    state
        .driver
        .link_cache
        .put(
            "pc_stream",
            "VLC/3.0",
            cm_pan115::driver::DownloadLink {
                url: format!("{mock_base}/stream/demo.mkv"),
                file_name: "demo.mkv".into(),
                file_size: 16,
                ua_used: "VLC/3.0".into(),
            },
            Duration::from_secs(60),
        )
        .await;
    let stream_sig = compute_strm_sig(&secret, "pc_stream");
    let proxied = client
        .get(format!("{base}/play/pc_stream?sig={stream_sig}&mode=proxy"))
        .header(header::USER_AGENT, "VLC/3.0")
        .header(header::RANGE, "bytes=2-5")
        .send()
        .await
        .unwrap();
    assert_eq!(proxied.status(), StatusCode::PARTIAL_CONTENT);
    assert_eq!(proxied.bytes().await.unwrap().as_ref(), b"2345");

    // 5. transfer.completed -> rapid upload -> replace_with_strm -> ack.
    let ev = HostEvent::TransferCompleted(TransferCompletedEvent {
        event_id: "ev-upload-1".into(),
        schema_version: 1,
        occurred_at: 1_700_000_000,
        library_id: "lib-1".into(),
        root_id: Some("r1".into()),
        media_id: "m1".into(),
        relative_path: "demo.mkv".into(),
        local_path: Some(local_file.to_string_lossy().to_string()),
        file_count: 1,
        total_bytes: 11,
        is_strm: false,
    });
    let resp = client
        .post(format!("{base}/events"))
        .json(&ev)
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::ACCEPTED);

    let mut pending_items = Vec::new();
    for _ in 0..40 {
        let p: PendingActionsResponse = client
            .get(format!("{base}/actions/pending"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        if !p.items.is_empty() {
            pending_items = p.items;
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(pending_items.len(), 1);
    let action_id = match &pending_items[0] {
        PluginAction::ReplaceWithStrm(a) => {
            assert_eq!(a.library_id, "lib-1");
            assert!(a.strm_url.contains("/api/v1/plugins/cm.pan115/public/play/pc_rapid_1?sig="));
            a.action_id.clone()
        }
        other => panic!("unexpected action: {other:?}"),
    };
    let ack = client
        .post(format!("{base}/actions/{action_id}/ack"))
        .json(&ActionAckRequest {
            outcome: ActionAckOutcome::Applied,
            detail: None,
        })
        .send()
        .await
        .unwrap();
    assert_eq!(ack.status(), StatusCode::OK);
    let p_after: PendingActionsResponse = client
        .get(format!("{base}/actions/pending"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(p_after.items.is_empty());

    // 6. Check-in & life events via admin API.
    let ci: serde_json::Value = client
        .post(format!("{base}/admin/checkin/run"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(ci["signed"], true);

    let le: serde_json::Value = client
        .post(format!("{base}/admin/life-events/poll"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(le["inserted"], 1);
    assert_eq!(le["last_event_id"], 5001);

    // 7. DB-first directory cache + search + force refresh removes deleted item.
    let l1: serde_json::Value = client
        .get(format!("{base}/admin/cloud/list?cid=0&parent_path=/"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(l1["source"], "remote");
    assert_eq!(list_calls.load(std::sync::atomic::Ordering::SeqCst), 1);

    let l2: serde_json::Value = client
        .get(format!("{base}/admin/cloud/list?cid=0&parent_path=/"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(l2["source"], "cache");
    assert_eq!(list_calls.load(std::sync::atomic::Ordering::SeqCst), 1);

    let search: serde_json::Value = client
        .get(format!("{base}/admin/cloud/search?q=keep"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(search["items"].as_array().unwrap().len(), 2);

    // 8. STRM generation in `cache` mode skips `temp` dir and downloads companion `.srt`.
    let strm_dir = tempfile::tempdir().unwrap();
    let browser_ua = cm_pan115::driver::cookie::appver::browser_user_agent();
    state
        .driver
        .link_cache
        .put(
            "pc_stream",
            &browser_ua,
            cm_pan115::driver::DownloadLink {
                url: format!("{mock_base}/stream/demo.mkv"),
                file_name: "Keep.srt".into(),
                file_size: 16,
                ua_used: browser_ua.clone(),
            },
            Duration::from_secs(60),
        )
        .await;
    let strm_resp = client
        .post(format!("{base}/admin/strm/generate"))
        .json(&json!({
            "mode": "cache",
            "cloud_cid": "0",
            "cloud_dir": "/",
            "output_dir": strm_dir.path().to_string_lossy(),
            "prune_stale": false,
            "jump_dirs": ["temp"],
            "download_subtitles": true,
            "skip_existing_strm": true
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(strm_resp.status(), StatusCode::ACCEPTED);
    let strm_init: serde_json::Value = strm_resp.json().await.unwrap();
    assert_eq!(strm_init["status"], "running");
    let strm_res = wait_strm_task_done(&client, &base, strm_init["id"].as_str().unwrap()).await;
    assert_eq!(strm_res["status"], "completed");
    assert!(strm_dir.path().join("Keep.strm").exists());
    assert!(strm_dir.path().join("Keep.srt").exists());
    assert!(!strm_dir.path().join("temp").exists());

    // Force refresh sees `f-gone` deleted remotely.
    list_phase.store(1, std::sync::atomic::Ordering::SeqCst);
    let l3: serde_json::Value = client
        .get(format!("{base}/admin/cloud/list?cid=0&parent_path=/&force=true"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(l3["source"], "remote");
    assert_eq!(list_calls.load(std::sync::atomic::Ordering::SeqCst), 2);
    assert_eq!(l3["items"].as_array().unwrap().len(), 1);

    // 9. Space, move, copy, share list/save, offline add.
    let space: serde_json::Value = client
        .get(format!("{base}/admin/cloud/space"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(space["total_bytes"], 10_000);
    assert_eq!(space["user_name"], "demo_user");

    let mv = client
        .post(format!("{base}/admin/cloud/move"))
        .json(&json!({ "file_ids": ["f-keep"], "to_cid": "1", "from_cid": "0" }))
        .send()
        .await
        .unwrap();
    assert_eq!(mv.status(), StatusCode::OK);

    let cp = client
        .post(format!("{base}/admin/cloud/copy"))
        .json(&json!({ "file_ids": ["f-keep"], "to_cid": "2" }))
        .send()
        .await
        .unwrap();
    assert_eq!(cp.status(), StatusCode::OK);

    let share_items: serde_json::Value = client
        .post(format!("{base}/admin/share/list"))
        .json(&json!({ "share_url": "https://115.com/s/sw123?password=pw" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(share_items["items"].as_array().unwrap().len(), 1);

    let share_save: serde_json::Value = client
        .post(format!("{base}/admin/share/save"))
        .json(&json!({
            "share_url": "https://115.com/s/sw123?password=pw",
            "target_cid": "0",
            "file_ids": ["sf-1"]
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(share_save["saved"], 1);

    let offline: serde_json::Value = client
        .post(format!("{base}/admin/offline/add"))
        .json(&json!({
            "target_cid": "0",
            "urls": ["magnet:?xt=urn:btih:0123456789abcdef"]
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(offline["results"][0]["ok"], true);

    // 10. Signed play-url helper + standalone `/api/v1/plugins/{id}/public/play/{pick_code}` alias.
    let play_url_resp: serde_json::Value = client
        .get(format!("{base}/admin/cloud/play-url?pick_code=pc_rapid_1"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let full_url = play_url_resp["url"].as_str().unwrap();
    assert!(full_url.contains("/api/v1/plugins/cm.pan115/public/play/pc_rapid_1?sig="));
    let parsed_path = url::Url::parse(full_url).unwrap();
    let path_and_query = format!(
        "{}?{}",
        parsed_path.path(),
        parsed_path.query().unwrap_or("")
    );
    let alias_redir = client
        .get(format!("{base}{path_and_query}"))
        .header(header::USER_AGENT, "IINA/1.3")
        .send()
        .await
        .unwrap();
    assert_eq!(alias_redir.status(), StatusCode::FOUND);
    assert_eq!(seen_ua.lock().unwrap().as_deref(), Some("IINA/1.3"));

    // 11. STRM mapping rule strips cloud_dir prefix (`/disk/media/china` -> `<tmp>/test/china`).
    let mapped_out = tempfile::tempdir().unwrap();
    let target_dir = mapped_out.path().join("test/china");
    state
        .catalog_db
        .upsert_batch(&[cm_pan115::store::CloudEntry {
            file_id: "map-f1".into(),
            parent_id: "map-d1".into(),
            name: "E01.mkv".into(),
            path: "/disk/media/china/Show/E01.mkv".into(),
            is_dir: false,
            size: 1024,
            sha1: String::new(),
            pick_code: "pc_rapid_1".into(),
            updated_at: 100,
        }])
        .unwrap();
    let put_cfg = client
        .put(format!("{base}/admin/config"))
        .json(&json!({
            "strm_mappings": [{
                "id": "map-china",
                "name": "国产剧",
                "enabled": true,
                "cloud_cid": "0",
                "cloud_dir": "/disk/media/china",
                "output_dir": target_dir.to_string_lossy(),
                "keep_cloud_prefix": false,
                "mode": "db",
                "skip_existing_strm": true
            }]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(put_cfg.status(), StatusCode::OK);
    let run_map_resp = client
        .post(format!("{base}/admin/strm/mappings/map-china/run"))
        .json(&json!({ "mode": "db" }))
        .send()
        .await
        .unwrap();
    assert_eq!(run_map_resp.status(), StatusCode::ACCEPTED);
    let run_map_init: serde_json::Value = run_map_resp.json().await.unwrap();
    assert_eq!(run_map_init["status"], "running");
    let run_map = wait_strm_task_done(&client, &base, run_map_init["id"].as_str().unwrap()).await;
    assert_eq!(run_map["status"], "completed");
    assert_eq!(run_map["written_files"], 1);
    assert!(target_dir.join("Show/E01.strm").exists());
    assert!(!target_dir.join("disk/media/china/Show/E01.strm").exists());

    // Log level API roundtrip
    let lvl_get: serde_json::Value = client
        .get(format!("{base}/admin/logs/level"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(lvl_get["level"], "info");
    let lvl_put: serde_json::Value = client
        .put(format!("{base}/admin/logs/level"))
        .json(&json!({ "level": "debug" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(lvl_put["level"], "debug");
    let lvl_back: serde_json::Value = client
        .put(format!("{base}/admin/logs/level"))
        .json(&json!({ "level": "info" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(lvl_back["level"], "info");

    // 12. Overview exposes runtime_mode & suggested_public_base_url; admin cookie raw copy works.
    let ov: serde_json::Value = client
        .get(format!("{base}/admin/overview"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(ov["runtime_mode"], "standalone");
    assert_eq!(ov["suggested_public_base_url"], "http://127.0.0.1:0");

    client
        .post(format!("{base}/admin/auth/cookie/set"))
        .json(&json!({ "cookie": "UID=demo; CID=cid123; SEID=seid456" }))
        .send()
        .await
        .unwrap();
    let raw_ck: serde_json::Value = client
        .get(format!("{base}/admin/auth/cookie/raw"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(raw_ck["cookie"], "UID=demo; CID=cid123; SEID=seid456");
}

async fn wait_strm_task_done(
    client: &reqwest::Client,
    base: &str,
    task_id: &str,
) -> serde_json::Value {
    for _ in 0..100 {
        let task: serde_json::Value = client
            .get(format!("{base}/admin/strm/tasks/{task_id}"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        if task["status"] != "running" {
            return task;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("STRM task {task_id} did not finish within timeout");
}
