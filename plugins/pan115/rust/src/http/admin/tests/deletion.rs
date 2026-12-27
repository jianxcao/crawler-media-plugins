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
    let path = out.join(file.path.trim_start_matches('/')).with_extension("strm");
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
    state.catalog_db.replace_children("show", "/test/Show_1", &[nested], 123).unwrap();
    state.catalog_db.replace_children("season", "/test/Show_1/S1", &[target], 123).unwrap();
    let keep = [
        entry("sibling", "other", "/test/Show11/Other.mp4", false),
        entry("case", "case-id", "/test/show_1/Another.mkv", false),
        entry("orphan", "missing", "/test/Show_1/unknown/Orphan.mkv", false),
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
        assert_eq!(state.catalog_db.get_by_id(&file.file_id).unwrap().as_ref(), Some(file));
    }
    for id in ["show", "season", "target"] {
        assert!(state.catalog_db.get_by_id(id).unwrap().is_none());
        assert!(state.catalog_db.get_dir_sync_state(id).unwrap().is_none());
    }
    let actions = state.action_hub.pending(50);
    let [PluginAction::LibraryRefresh(action)] = actions.as_slice() else { panic!("unexpected actions {actions:?}") };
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
    state.catalog_db.upsert_batch(&[entry("show", "test-cid", "/test/Show", true), old]).unwrap();
    let catalog = state.catalog_db.clone();
    let base = serve(Router::new().route("/rb/delete", post(move || {
        let catalog = catalog.clone();
        async move {
            catalog.upsert_batch(&[
                entry("film", "elsewhere", "/test/Elsewhere/Movie.mp4", false),
                entry("replacement", "show", "/test/Show/Movie.mp4", false),
            ]).unwrap();
            Json(serde_json::json!({"state":true}))
        }
    }))).await;
    let cookie = CookieDriver::with_endpoints(
        reqwest::Client::new(),
        "UID=1; CID=2; SEID=3".into(),
        CookieEndpoints { webapi_base: base, ..CookieEndpoints::default() },
    );
    state.driver.set_drivers_for_test(Some(Arc::new(cookie)), None).await;
    assert_eq!(delete(&state, &["show"]).await, StatusCode::OK);
    assert!(local.exists());
    assert_eq!(state.catalog_db.get_by_id("film").unwrap().unwrap().parent_id, "elsewhere");
    assert!(state.catalog_db.get_by_id("replacement").unwrap().is_some());
    assert!(state.action_hub.pending(50).is_empty());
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
    assert_eq!(delete(&state, &["0", "movie"]).await, StatusCode::BAD_REQUEST);
    assert!(state.catalog_db.get_by_id("movie").unwrap().is_some());
    assert_eq!(delete(&state, &["movie"]).await, StatusCode::OK);
    assert!(state.catalog_db.get_by_id("movie").unwrap().is_none());
    assert_eq!(std::fs::read_to_string(file).unwrap(), "http://localhost/play/new_pick_code\n");
    assert!(state.action_hub.pending(50).is_empty());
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
    state.catalog_db.upsert_batch(&[
        entry("alias", "test-cid", "/test/Alias", true),
        CloudEntry { pick_code: "other".into(), ..entry("copy", "alias", "/test/Alias/Shared.mkv", false) },
        sibling,
    ]).unwrap();
    assert_eq!(delete(&state, &["alias"]).await, StatusCode::OK);
    assert!(local.exists());
    assert!(state.catalog_db.get_by_id("other").unwrap().is_some());
    assert!(state.action_hub.pending(50).is_empty());
}

#[tokio::test]
async fn cloud_delete_refresh_counts_in_overview_even_beyond_the_action_page_limit() {
    let tmp = tempfile::tempdir().unwrap();
    let out = tmp.path().join("strm");
    let state = setup_admin_test_state(&tmp.path().join("data"), &out, Default::default()).await;
    for i in 0..200 {
        state.enqueue_action(PluginAction::LibraryRefresh(LibraryRefreshAction {
            action_id: format!("refresh-{i}"),
            library_id: None,
            root_id: None,
            relative_paths: vec![],
            paths: vec![format!("/tmp/file-{i}.strm")],
        }));
    }
    let entry = entry("last", "test-cid", "/test/Last.mkv", false);
    seed_strm(&out, &entry);
    state.catalog_db.upsert_batch(&[entry]).unwrap();
    assert_eq!(delete(&state, &["last"]).await, StatusCode::OK);
    let base = serve(router(state)).await;
    let overview: serde_json::Value = reqwest::Client::new()
        .get(format!("{base}/admin/overview"))
        .send().await.unwrap().json().await.unwrap();
    let stats = &overview["stats"];
    assert_eq!(stats["pending_actions"], 201);
    assert_eq!(stats["queue_stats"]["pending_actions"], 201);
    assert!(stats["queue_stats"]["oldest_pending_age_ms"].is_number());
    assert_eq!(stats["queue_stats"]["acknowledged_actions"], 0);
}
