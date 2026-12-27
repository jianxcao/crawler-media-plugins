use super::*;

#[tokio::test]
async fn cloud_delete_cache_invalidation_reports_storage_errors_without_destroying_rows() {
    let tmp = tempfile::tempdir().unwrap();
    let data = tmp.path().join("data");
    let out = tmp.path().join("strm");
    let state = setup_admin_test_state(&data, &out, Default::default()).await;
    let file = entry("film", "test-cid", "/test/Video.mp4", false);
    let local = seed_strm(&out, &file);
    state
        .catalog_db
        .replace_children("test-cid", "/test", std::slice::from_ref(&file), 100)
        .unwrap();
    let conn = rusqlite::Connection::open(data.join("pan115_catalog.db")).unwrap();
    conn.execute_batch(
        "CREATE TRIGGER interrupt_invalidation BEFORE DELETE ON dir_sync_state
        BEGIN SELECT RAISE(ABORT, 'interrupted cache write'); END;",
    )
    .unwrap();
    let base = serve(router(state.clone())).await;
    let client = reqwest::Client::new();
    for body in [
        serde_json::json!({"cid":"test-cid"}),
        serde_json::json!({"clear_all":true}),
        serde_json::json!({}),
    ] {
        let response = client
            .post(format!("{base}/admin/cloud/cache/invalidate"))
            .json(&body)
            .send()
            .await
            .unwrap();
        assert!(response.status().is_server_error());
        assert_eq!(
            state.catalog_db.get_by_id("film").unwrap().as_ref(),
            Some(&file)
        );
        assert!(
            state
                .catalog_db
                .get_dir_sync_state("test-cid")
                .unwrap()
                .is_some()
        );
        assert!(local.exists());
    }
    conn.execute_batch("DROP TRIGGER interrupt_invalidation;")
        .unwrap();
    assert!(
        client
            .post(format!("{base}/admin/cloud/cache/invalidate"))
            .json(&serde_json::json!({"cid":"test-cid"}))
            .send()
            .await
            .unwrap()
            .status()
            .is_success()
    );
    assert!(
        state
            .catalog_db
            .get_dir_sync_state("test-cid")
            .unwrap()
            .is_none()
    );
    assert!(local.exists());
}

#[tokio::test]
async fn cloud_delete_invalidates_in_flight_listings_without_reinserting_old_rows() {
    let tmp = tempfile::tempdir().unwrap();
    let out = tmp.path().join("strm");
    let state = setup_admin_test_state(&tmp.path().join("data"), &out, Default::default()).await;
    let film = entry("film", "test-cid", "/test/Video.mp4", false);
    let path = seed_strm(&out, &film);
    state.catalog_db.upsert_batch(&[film]).unwrap();
    let started = Arc::new(tokio::sync::Notify::new());
    let release = Arc::new(tokio::sync::Notify::new());
    let gate = (started.clone(), release.clone());
    use_cookie_api(&state, Router::new().route("/rb/delete", post(||async { Json(serde_json::json!({"state":true})) }))
        .route("/files", get(move || {
            let (started, release) = gate.clone();
            async move {
                started.notify_one();
                release.notified().await;
                Json(serde_json::json!({"state":true,"data":[{"fid":"film","n":"Video.mp4","s":100,"pc":"film","te":100}]}))
            }
        }))).await;
    let s = state.clone();
    let listing = tokio::spawn(async move {
        s.dir_cache
            .list_dir(&s.driver, &s.catalog_db, "test-cid", "/test", true, 300)
            .await
    });
    started.notified().await;
    assert_eq!(delete(&state, &["film"]).await, StatusCode::OK);
    assert!(!path.exists());
    release.notify_one();
    let result = listing.await.unwrap();
    assert!(state.catalog_db.get_by_id("film").unwrap().is_none());
    assert!(
        state
            .catalog_db
            .get_dir_sync_state("test-cid")
            .unwrap()
            .is_none()
    );
    if let Ok(listing) = result {
        assert!(listing.items.is_empty())
    }
}

#[tokio::test]
async fn cloud_delete_status_does_not_report_zero_progress_after_a_storage_failure() {
    let tmp = tempfile::tempdir().unwrap();
    let data = tmp.path().join("data");
    let out = tmp.path().join("strm");
    let state = setup_admin_test_state(&data, &out, Default::default()).await;
    state
        .state_db
        .save_life_event_cursor(250, now_ms())
        .unwrap();
    let base = serve(crate::http::build_router(state)).await;
    let conn = rusqlite::Connection::open(data.join("pan115_state.db")).unwrap();
    conn.execute_batch("ALTER TABLE life_event_state RENAME TO unavailable")
        .unwrap();
    let client = reqwest::Client::new();
    for route in ["overview", "life-events/status"] {
        let response = client
            .get(format!("{base}/admin/{route}"))
            .send()
            .await
            .unwrap();
        assert!(response.status().is_server_error(), "{route}");
    }
    conn.execute_batch("ALTER TABLE unavailable RENAME TO life_event_state")
        .unwrap();
    let response: serde_json::Value = client
        .get(format!("{base}/admin/life-events/status"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(response["last_event_id"], 250);
}

#[tokio::test]
async fn cloud_delete_failed_listing_commit_does_not_masquerade_as_a_fresh_cache() {
    let tmp = tempfile::tempdir().unwrap();
    let data = tmp.path().join("data");
    let out = tmp.path().join("strm");
    let state = setup_admin_test_state(&data, &out, Default::default()).await;
    let stale = entry("stale", "test-cid", "/test/Old.mp4", false);
    state.catalog_db.upsert_batch(&[stale]).unwrap();
    let conn = rusqlite::Connection::open(data.join("pan115_catalog.db")).unwrap();
    conn.execute_batch("CREATE TRIGGER interrupt_listing BEFORE INSERT ON dir_sync_state BEGIN SELECT RAISE(ABORT, 'write failure'); END;").unwrap();
    use_cookie_api(&state, Router::new().route("/files", get(|| async { Json(serde_json::json!({"state":true,"data":[{"fid":"new","n":"New.mp4","s":100,"pc":"new","te":100}]})) }))).await;
    let result = state
        .dir_cache
        .list_dir(
            &state.driver,
            &state.catalog_db,
            "test-cid",
            "/test",
            true,
            300,
        )
        .await;
    if let Ok(listing) = result {
        assert_eq!(listing.items[0].file_id, "new");
        assert_eq!(listing.synced_at, 0);
    }
    assert!(state.catalog_db.get_by_id("stale").unwrap().is_some());
    assert!(
        state
            .catalog_db
            .get_dir_sync_state("test-cid")
            .unwrap()
            .is_none()
    );
}
