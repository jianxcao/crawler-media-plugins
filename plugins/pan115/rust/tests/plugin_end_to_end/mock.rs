use super::*;

pub(super) async fn mock_115_server() -> (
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
