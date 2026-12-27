mod cache;

use super::*;
use std::path::Path;

fn entry(id: &str, parent: &str, path: &str, is_dir: bool) -> CloudEntry {
    CloudEntry {
        file_id: id.into(),
        parent_id: parent.into(),
        name: path.rsplit('/').next().unwrap().into(),
        path: path.into(),
        is_dir,
        size: 100,
        sha1: String::new(),
        pick_code: if is_dir { String::new() } else { id.into() },
        updated_at: 100,
    }
}

fn seed_strm(out: &Path, file: &CloudEntry) -> std::path::PathBuf {
    let path = out
        .join(file.path.trim_start_matches('/'))
        .with_extension("strm");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, format!("http://localhost/play/{}\n", file.pick_code)).unwrap();
    path
}

async fn serve(app: Router) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    base
}

async fn delete(state: &AppState, ids: &[&str]) -> StatusCode {
    let base = serve(router(state.clone())).await;
    reqwest::Client::new()
        .post(format!("{base}/admin/cloud/delete"))
        .json(&serde_json::json!({"file_ids":ids, "parent_cid":"test-cid"}))
        .send()
        .await
        .unwrap()
        .status()
}

#[tokio::test]
async fn cloud_delete_requires_both_parent_chain_and_literal_path_for_descendants() {
    let tmp = tempfile::tempdir().unwrap();
    let out = tmp.path().join("strm");
    let state = setup_admin_test_state(&tmp.path().join("data"), &out, Default::default()).await;
    let root = entry("show", "test-cid", "/test/Show_1", true);
    let nested = entry("season", "show", "/test/Show_1/S1", true);
    let target = entry("target", "season", "/test/Show_1/S1/E01.mkv", false);
    let target_path = seed_strm(&out, &target);
    state.catalog_db.upsert_batch(&[root]).unwrap();
    state
        .catalog_db
        .replace_children("show", "/test/Show_1", &[nested], 123)
        .unwrap();
    state
        .catalog_db
        .replace_children("season", "/test/Show_1/S1", &[target], 123)
        .unwrap();
    let keep = [
        entry("sibling", "other", "/test/Show11/Other.mp4", false),
        entry("case", "case-id", "/test/show_1/Another.mkv", false),
        entry(
            "orphan",
            "missing",
            "/test/Show_1/unknown/Orphan.mkv",
            false,
        ),
        entry("moved", "other", "/test/Show_1/S1/Moved.mkv", false),
        entry("stale", "show", "/test/Show_12/Stale.mkv", false),
        entry("loose", "uncached", "/test/Uncached/Offline.mkv", false),
    ];
    let files: Vec<_> = keep.iter().map(|file| seed_strm(&out, file)).collect();
    state.catalog_db.upsert_batch(&keep).unwrap();
    assert_eq!(delete(&state, &["show", "uncached"]).await, StatusCode::OK);
    assert!(!target_path.exists());
    for (file, path) in keep.iter().zip(files) {
        assert!(path.exists(), "must preserve {}", file.path);
        assert_eq!(
            state.catalog_db.get_by_id(&file.file_id).unwrap().as_ref(),
            Some(file)
        );
    }
    for id in ["show", "season", "target"] {
        assert!(state.catalog_db.get_by_id(id).unwrap().is_none());
        assert!(state.catalog_db.get_dir_sync_state(id).unwrap().is_none());
    }
    let actions = state.action_hub.pending(50).unwrap();
    let [PluginAction::LibraryRefresh(action)] = actions.as_slice() else {
        panic!("unexpected actions {actions:?}")
    };
    assert_eq!(action.paths.len(), 1);
    assert!(action.paths[0].ends_with("/test/Show_1/S1/E01.strm"));
}

#[tokio::test]
async fn cloud_delete_revalidates_moved_files_and_reused_paths_after_remote_response() {
    let tmp = tempfile::tempdir().unwrap();
    let out = tmp.path().join("strm");
    let state = setup_admin_test_state(&tmp.path().join("data"), &out, Default::default()).await;
    let old = entry("film", "show", "/test/Show/Movie.mp4", false);
    let local = seed_strm(&out, &old);
    state
        .catalog_db
        .upsert_batch(&[entry("show", "test-cid", "/test/Show", true), old])
        .unwrap();
    let catalog = state.catalog_db.clone();
    let base = serve(Router::new().route(
        "/rb/delete",
        post(move || {
            let catalog = catalog.clone();
            async move {
                catalog
                    .upsert_batch(&[
                        entry("film", "elsewhere", "/test/Elsewhere/Movie.mp4", false),
                        entry("replacement", "show", "/test/Show/Movie.mp4", false),
                    ])
                    .unwrap();
                Json(serde_json::json!({"state":true}))
            }
        }),
    ))
    .await;
    let cookie = CookieDriver::with_endpoints(
        reqwest::Client::new(),
        "UID=1; CID=2; SEID=3".into(),
        CookieEndpoints {
            webapi_base: base,
            ..CookieEndpoints::default()
        },
    );
    state
        .driver
        .set_drivers_for_test(Some(Arc::new(cookie)), None)
        .await;
    assert_eq!(delete(&state, &["show"]).await, StatusCode::OK);
    assert!(local.exists());
    assert_eq!(
        state
            .catalog_db
            .get_by_id("film")
            .unwrap()
            .unwrap()
            .parent_id,
        "elsewhere"
    );
    assert!(state.catalog_db.get_by_id("replacement").unwrap().is_some());
    assert!(state.action_hub.pending(50).unwrap().is_empty());
}

#[tokio::test]
async fn cloud_delete_rejects_root_and_preserves_files_with_changed_local_identity() {
    let tmp = tempfile::tempdir().unwrap();
    let out = tmp.path().join("strm");
    let state = setup_admin_test_state(&tmp.path().join("data"), &out, Default::default()).await;
    let original = entry("movie", "test-cid", "/test/local.mkv", false);
    let file = seed_strm(&out, &original);
    std::fs::write(&file, "http://localhost/play/new_pick_code\n").unwrap();
    state.catalog_db.upsert_batch(&[original]).unwrap();
    assert_eq!(
        delete(&state, &["0", "movie"]).await,
        StatusCode::BAD_REQUEST
    );
    assert!(state.catalog_db.get_by_id("movie").unwrap().is_some());
    assert_eq!(delete(&state, &["movie"]).await, StatusCode::OK);
    assert!(state.catalog_db.get_by_id("movie").unwrap().is_none());
    assert_eq!(
        std::fs::read_to_string(file).unwrap(),
        "http://localhost/play/new_pick_code\n"
    );
    assert!(state.action_hub.pending(50).unwrap().is_empty());
}

#[cfg(unix)]
#[tokio::test]
async fn cloud_delete_never_follows_local_directory_aliases_into_a_sibling() {
    let tmp = tempfile::tempdir().unwrap();
    let out = tmp.path().join("strm");
    let state = setup_admin_test_state(&tmp.path().join("data"), &out, Default::default()).await;
    let sibling = entry("other", "other-id", "/test/Other/Shared.mkv", false);
    let local = seed_strm(&out, &sibling);
    std::os::unix::fs::symlink(out.join("test/Other"), out.join("test/Alias")).unwrap();
    state
        .catalog_db
        .upsert_batch(&[
            entry("alias", "test-cid", "/test/Alias", true),
            CloudEntry {
                pick_code: "other".into(),
                ..entry("copy", "alias", "/test/Alias/Shared.mkv", false)
            },
            sibling,
        ])
        .unwrap();
    assert_eq!(delete(&state, &["alias"]).await, StatusCode::OK);
    assert!(local.exists());
    assert!(state.catalog_db.get_by_id("other").unwrap().is_some());
    assert!(state.action_hub.pending(50).unwrap().is_empty());
}

#[tokio::test]
async fn cloud_delete_refresh_counts_in_overview_even_beyond_the_action_page_limit() {
    let tmp = tempfile::tempdir().unwrap();
    let out = tmp.path().join("strm");
    let state = setup_admin_test_state(&tmp.path().join("data"), &out, Default::default()).await;
    for i in 0..200 {
        state
            .action_hub
            .try_enqueue(PluginAction::LibraryRefresh(LibraryRefreshAction {
                action_id: format!("refresh-{i}"),
                library_id: None,
                root_id: None,
                relative_paths: vec![],
                paths: vec![format!("/tmp/file-{i}.strm")],
            }))
            .unwrap();
    }
    let entry = entry("last", "test-cid", "/test/Last.mkv", false);
    seed_strm(&out, &entry);
    state.catalog_db.upsert_batch(&[entry]).unwrap();
    assert_eq!(delete(&state, &["last"]).await, StatusCode::OK);
    let base = serve(router(state)).await;
    let overview: serde_json::Value = reqwest::Client::new()
        .get(format!("{base}/admin/overview"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let stats = &overview["stats"];
    assert_eq!(stats["pending_actions"], 201);
    assert_eq!(stats["queue_stats"]["pending_actions"], 201);
    assert!(stats["queue_stats"]["oldest_pending_age_ms"].is_number());
    assert_eq!(stats["queue_stats"]["acknowledged_actions"], 0);
}

#[tokio::test]
async fn cloud_delete_after_rename_and_move_only_affects_confirmed_descendants() {
    let tmp = tempfile::tempdir().unwrap();
    let out = tmp.path().join("strm");
    let state = setup_admin_test_state(&tmp.path().join("data"), &out, Default::default()).await;
    let original = entry("video", "season", "/test/Show%/S1/Film.mp4", false);
    let sibling = entry("other", "uncached", "/test/Show%/Ignored.mp4", false);
    let old = seed_strm(&out, &original);
    let keep = seed_strm(&out, &sibling);
    let db = &state.catalog_db;
    db.replace_children(
        "test-cid",
        "/test",
        &[
            entry("root", "test-cid", "/test/Show%", true),
            entry("dst", "test-cid", "/test/Library", true),
        ],
        10,
    )
    .unwrap();
    db.replace_children(
        "root",
        "/test/Show%",
        &[entry("season", "root", "/test/Show%/S1", true)],
        10,
    )
    .unwrap();
    db.replace_children("season", "/test/Show%/S1", &[original], 10)
        .unwrap();
    db.replace_children("dst", "/test/Library", &[], 10)
        .unwrap();
    db.upsert_batch(std::slice::from_ref(&sibling)).unwrap();
    let base = serve(router(state.clone())).await;
    let client = reqwest::Client::new();
    let send = |route, body| {
        client
            .post(format!("{base}/admin/cloud/{route}"))
            .json(&body)
            .send()
    };
    assert_eq!(
        send(
            "rename",
            serde_json::json!({"file_id":"root", "new_name":"Show_1"})
        )
        .await
        .unwrap()
        .status(),
        StatusCode::OK
    );
    assert_eq!(
        db.get_by_id("video").unwrap().unwrap().path,
        "/test/Show_1/S1/Film.mp4"
    );
    for id in ["root", "season", "test-cid"] {
        assert!(db.get_dir_sync_state(id).unwrap().is_none(), "stale {id}");
    }
    assert!(!old.exists());
    let renamed = out.join("test/Show_1/S1/Film.strm");
    assert!(renamed.exists());
    assert_eq!(
        send(
            "move",
            serde_json::json!({"file_ids":["root"], "from_cid":"test-cid", "to_cid":"dst"})
        )
        .await
        .unwrap()
        .status(),
        StatusCode::OK
    );
    assert_eq!(db.get_by_id("root").unwrap().unwrap().parent_id, "dst");
    assert_eq!(
        db.get_by_id("video").unwrap().unwrap().path,
        "/test/Library/Show_1/S1/Film.mp4"
    );
    assert!(db.get_dir_sync_state("dst").unwrap().is_none());
    assert!(!renamed.exists());
    assert!(out.join("test/Library/Show_1/S1/Film.strm").exists());
    assert!(keep.exists());
    assert_eq!(db.get_by_id("other").unwrap(), Some(sibling));
    assert_eq!(state.action_hub.pending(50).unwrap().len(), 2);
    assert_eq!(
        send(
            "delete",
            serde_json::json!({"file_ids":["root"], "parent_cid":"dst"})
        )
        .await
        .unwrap()
        .status(),
        StatusCode::OK
    );
    assert!(!out.join("test/Library/Show_1/S1/Film.strm").exists());
    assert!(keep.exists());
    assert!(db.get_by_id("video").unwrap().is_none());
}

#[tokio::test]
async fn cloud_delete_never_uses_uncertain_or_reused_directory_identity() {
    let tmp = tempfile::tempdir().unwrap();
    let out = tmp.path().join("strm");
    let state = setup_admin_test_state(&tmp.path().join("data"), &out, Default::default()).await;
    let stale = entry("file", "dir", "/test/Show%/Movie.mkv", false);
    let local = seed_strm(&out, &stale);
    state
        .catalog_db
        .upsert_batch(&[entry("dir", "test-cid", "/test/Show%", true), stale.clone()])
        .unwrap();
    let catalog = state.catalog_db.clone();
    let base = serve(Router::new().route(
        "/rb/delete",
        post(move || {
            let catalog = catalog.clone();
            async move {
                catalog
                    .upsert_batch(&[entry("dir", "elsewhere", "/elsewhere/Show%", true)])
                    .unwrap();
                Json(serde_json::json!({"state":true}))
            }
        }),
    ))
    .await;
    let cookie = CookieDriver::with_endpoints(
        reqwest::Client::new(),
        "UID=1; CID=2; SEID=3".into(),
        CookieEndpoints {
            webapi_base: base,
            ..CookieEndpoints::default()
        },
    );
    state
        .driver
        .set_drivers_for_test(Some(Arc::new(cookie)), None)
        .await;
    assert_eq!(delete(&state, &["dir"]).await, StatusCode::OK);
    assert!(local.exists());
    assert_eq!(state.catalog_db.get_by_id("file").unwrap(), Some(stale));
    assert_eq!(
        state
            .catalog_db
            .get_by_id("dir")
            .unwrap()
            .unwrap()
            .parent_id,
        "elsewhere"
    );
    assert!(state.action_hub.pending(50).unwrap().is_empty());
}

#[tokio::test]
async fn cloud_delete_preserves_unrelated_local_urls_and_stale_parents() {
    let tmp = tempfile::tempdir().unwrap();
    let out = tmp.path().join("strm");
    let state = setup_admin_test_state(&tmp.path().join("data"), &out, Default::default()).await;
    let foreign = entry("foreign", "test-cid", "/test/Remote.mkv", false);
    let stale = entry("moved", "new-parent", "/test/Other/Current.mkv", false);
    let external = seed_strm(&out, &foreign);
    std::fs::write(&external, "https://unrelated.invalid/play/foreign\n").unwrap();
    let moved = seed_strm(&out, &stale);
    state
        .catalog_db
        .upsert_batch(&[foreign, stale.clone()])
        .unwrap();
    assert_eq!(delete(&state, &["foreign", "moved"]).await, StatusCode::OK);
    assert!(external.exists());
    assert!(moved.exists());
    assert_eq!(state.catalog_db.get_by_id("moved").unwrap(), Some(stale));
    assert!(state.action_hub.pending(50).unwrap().is_empty());
}

#[tokio::test]
async fn cloud_move_to_missing_destination_keeps_the_tree_until_authoritative_listing() {
    let tmp = tempfile::tempdir().unwrap();
    let out = tmp.path().join("strm");
    let state = setup_admin_test_state(&tmp.path().join("data"), &out, Default::default()).await;
    let root = entry("root", "test-cid", "/test/Show%", true);
    let video = entry("video", "root", "/test/Show%/Part.mp4", false);
    let path = seed_strm(&out, &video);
    state
        .catalog_db
        .replace_children("test-cid", "/test", std::slice::from_ref(&root), 100)
        .unwrap();
    state
        .catalog_db
        .replace_children("root", &root.path, std::slice::from_ref(&video), 100)
        .unwrap();
    let base = serve(router(state.clone())).await;
    let resp = reqwest::Client::new()
        .post(format!("{base}/admin/cloud/move"))
        .json(&serde_json::json!({"file_ids":["root"], "from_cid":"test-cid", "to_cid":"uncached"}))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert!(path.exists());
    assert_eq!(state.catalog_db.get_by_id("root").unwrap(), Some(root));
    assert_eq!(state.catalog_db.get_by_id("video").unwrap(), Some(video));
    for cid in ["root", "test-cid"] {
        assert!(state.catalog_db.get_dir_sync_state(cid).unwrap().is_none());
    }
    assert!(state.action_hub.pending(50).unwrap().is_empty());
}

#[tokio::test]
async fn cloud_move_preserves_original_when_the_destination_disappears_during_the_request() {
    let tmp = tempfile::tempdir().unwrap();
    let out = tmp.path().join("strm");
    let state = setup_admin_test_state(&tmp.path().join("data"), &out, Default::default()).await;
    let file = entry("film", "test-cid", "/test/Video.mp4", false);
    let original = seed_strm(&out, &file);
    let catalog = state.catalog_db.clone();
    catalog
        .upsert_batch(&[file.clone(), entry("dst", "test-cid", "/test/Other", true)])
        .unwrap();
    let base = serve(Router::new().route(
        "/files/move",
        post(move || {
            let catalog = catalog.clone();
            async move {
                catalog.delete_by_id("dst").unwrap();
                Json(serde_json::json!({"state":true}))
            }
        }),
    ))
    .await;
    let cookie = CookieDriver::with_endpoints(
        reqwest::Client::new(),
        "UID=1; CID=2; SEID=3".into(),
        CookieEndpoints {
            webapi_base: base,
            ..CookieEndpoints::default()
        },
    );
    state
        .driver
        .set_drivers_for_test(Some(Arc::new(cookie)), None)
        .await;
    let base = serve(router(state.clone())).await;
    let resp = reqwest::Client::new()
        .post(format!("{base}/admin/cloud/move"))
        .json(&serde_json::json!({"file_ids":["film"], "from_cid":"test-cid", "to_cid":"dst"}))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert!(original.exists());
    assert!(!out.join("test/Other/Video.strm").exists());
    assert_eq!(state.catalog_db.get_by_id("film").unwrap(), Some(file));
    assert!(state.action_hub.pending(50).unwrap().is_empty());
}

#[cfg(unix)]
#[tokio::test]
async fn cloud_move_keeps_original_when_the_mapped_destination_aliases_a_sibling() {
    let tmp = tempfile::tempdir().unwrap();
    let out = tmp.path().join("strm");
    let state = setup_admin_test_state(&tmp.path().join("data"), &out, Default::default()).await;
    let file = entry("film", "test-cid", "/test/Video.mp4", false);
    let original = seed_strm(&out, &file);
    std::fs::create_dir_all(out.join("test/Other")).unwrap();
    std::os::unix::fs::symlink(out.join("test/Other"), out.join("test/Alias")).unwrap();
    state
        .catalog_db
        .upsert_batch(&[file, entry("dst", "test-cid", "/test/Alias", true)])
        .unwrap();
    let base = serve(router(state.clone())).await;
    let resp = reqwest::Client::new()
        .post(format!("{base}/admin/cloud/move"))
        .json(&serde_json::json!({"file_ids":["film"], "from_cid":"test-cid", "to_cid":"dst"}))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert!(original.exists());
    assert!(!out.join("test/Other/Video.strm").exists());
    assert!(state.action_hub.pending(50).unwrap().is_empty());
}

#[tokio::test]
async fn cloud_delete_recovers_a_failed_refresh_once_at_startup_without_redeleting_a_replacement() {
    let tmp = tempfile::tempdir().unwrap();
    let data = tmp.path().join("data");
    let out = tmp.path().join("strm");
    let state = setup_admin_test_state(&data, &out, Default::default()).await;
    let first = entry("first", "test-cid", "/test/One.mkv", false);
    let second = entry("second", "test-cid", "/test/Two.mkv", false);
    let gone = seed_strm(&out, &first);
    let replaced = seed_strm(&out, &second);
    state.catalog_db.upsert_batch(&[first, second]).unwrap();
    let conn = rusqlite::Connection::open(data.join("pan115_state.db")).unwrap();
    conn.execute_batch(
        "CREATE TRIGGER interrupt_refresh BEFORE INSERT ON pending_actions
        BEGIN SELECT RAISE(ABORT, 'interrupted before refresh'); END;",
    )
    .unwrap();
    assert!(delete(&state, &["first", "second"]).await.is_server_error());
    assert!(!gone.exists());
    assert!(!replaced.exists());
    assert!(state.action_hub.pending(50).unwrap().is_empty());
    let replacement = entry("replacement", "test-cid", "/test/Two.mkv", false);
    seed_strm(&out, &replacement);
    state
        .catalog_db
        .upsert_batch(std::slice::from_ref(&replacement))
        .unwrap();
    conn.execute_batch("DROP TRIGGER interrupt_refresh;")
        .unwrap();
    drop(conn);
    let env = state.env.clone();
    drop(state);
    let state = AppState::init(env.clone()).await.unwrap();
    tokio::time::timeout(Duration::from_secs(2), async {
        while state.action_hub.pending(50).unwrap().is_empty() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    assert!(replaced.exists());
    assert_eq!(
        state.catalog_db.get_by_id("replacement").unwrap(),
        Some(replacement)
    );
    let actions = state.action_hub.pending(50).unwrap();
    let [PluginAction::LibraryRefresh(action)] = actions.as_slice() else {
        panic!("unexpected actions {actions:?}")
    };
    assert_eq!(action.paths.len(), 1);
    assert!(action.paths[0].ends_with("/test/One.strm"));
    drop(state);
    let state = AppState::init(env).await.unwrap();
    assert_eq!(state.action_hub.pending(50).unwrap().len(), 1);
}

async fn use_cookie_api(state: &AppState, api: Router) {
    let cookie = CookieDriver::with_endpoints(
        reqwest::Client::new(),
        "UID=1; CID=2; SEID=3".into(),
        CookieEndpoints {
            webapi_base: serve(api).await,
            ..CookieEndpoints::default()
        },
    );
    state
        .driver
        .set_drivers_for_test(Some(Arc::new(cookie)), None)
        .await;
}

#[tokio::test]
async fn cloud_delete_does_not_remove_a_same_url_replacement_created_during_the_request() {
    let tmp = tempfile::tempdir().unwrap();
    let out = tmp.path().join("strm");
    let state = setup_admin_test_state(&tmp.path().join("data"), &out, Default::default()).await;
    let film = entry("film", "test-cid", "/test/Video.mp4", false);
    let original = seed_strm(&out, &film);
    let spare = out.join("test/Spare.strm");
    std::fs::copy(&original, &spare).unwrap();
    state.catalog_db.upsert_batch(&[film]).unwrap();
    let target = original.clone();
    use_cookie_api(
        &state,
        Router::new().route(
            "/rb/delete",
            post(move || {
                let spare = spare.clone();
                let target = target.clone();
                async move {
                    std::fs::rename(spare, target).unwrap();
                    Json(serde_json::json!({"state":true}))
                }
            }),
        ),
    )
    .await;
    assert_eq!(delete(&state, &["film"]).await, StatusCode::OK);
    assert!(original.exists());
    assert!(state.catalog_db.get_by_id("film").unwrap().is_none());
    assert!(state.action_hub.pending(50).unwrap().is_empty());
}

#[cfg(unix)]
#[tokio::test]
async fn cloud_delete_cannot_cross_an_alias_inside_the_configured_output_directory() {
    let tmp = tempfile::tempdir().unwrap();
    let out = tmp.path().join("strm");
    let state = setup_admin_test_state(&tmp.path().join("data"), &out, Default::default()).await;
    let film = entry("film", "test-cid", "/test/Video.mp4", false);
    let local = seed_strm(&out.join("Sibling/Real"), &film);
    std::os::unix::fs::symlink(out.join("Sibling"), out.join("Alias")).unwrap();
    state.config.write().await.strm_mappings[0].output_dir =
        out.join("Alias/Real").to_string_lossy().into_owned();
    state.catalog_db.upsert_batch(&[film]).unwrap();
    assert_eq!(delete(&state, &["film"]).await, StatusCode::OK);
    assert!(local.exists());
    assert!(state.action_hub.pending(50).unwrap().is_empty());
}
