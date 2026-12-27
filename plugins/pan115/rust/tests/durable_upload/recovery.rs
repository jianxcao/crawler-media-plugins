use super::*;
use cm_pan115::workers::upload::spawn_upload_recovery;

const SHA1: &str = "2aae6c35c94fcfb415dbe95f408b9ce91ee846ed";

impl Fixture {
    fn interrupted(&self, status: &str) {
        let db = self.db();
        db.execute(
            "INSERT INTO processed_events VALUES('event42','transfer.completed',?1)",
            [now_ms()],
        )
        .unwrap();
        db.execute("INSERT INTO upload_jobs(id,event_id,library_id,root_id,file_id,file_revision,source_version,
              cloud_parent_id,cloud_name,content_sha1,relative_path,local_path,target_dir,status,size_bytes,
              delete_local,created_at,updated_at) VALUES('job42','event42','library','root',?1,11,'source42',
              '0','demo.mkv',?2,'demo.mkv',?3,'/',?4,11,1,?5,?5)",
              rusqlite::params![self.event()["file_id"].as_str(),SHA1.to_ascii_uppercase(),self.dir.path().join("demo.mkv").to_str(),status,now_ms()]).unwrap();
    }
    async fn restart(&self, files: Option<Value>) -> AppState {
        let reopened = AppState::init(self.state.env.clone()).await.unwrap();
        if let Some(files) = files.clone() {
            // No upload route. A new cloud action must refer to the previously uploaded file.
            let url = serve(Router::new().route(
                "/open/ufile/files",
                get(
                    move |axum::extract::Query(q): axum::extract::Query<
                        BTreeMap<String, String>,
                    >| async move {
                        assert_eq!(q.get("cid").unwrap(), "0");
                        Json(json!({"state":true,"data":files}))
                    },
                ),
            ))
            .await;
            let driver = OpenApiDriver::with_endpoints(
                reopened.driver.client.clone(),
                "app".into(),
                OpenTokenState {
                    access_token: "test".into(),
                    refresh_token: String::new(),
                    expires_at: chrono::Utc::now().timestamp() + 3600,
                },
                OpenApiEndpoints {
                    passport_base: url.clone(),
                    proapi_base: url.clone(),
                    qrcode_base: url,
                },
                None,
            );
            reopened
                .driver
                .set_drivers_for_test(None, Some(Arc::new(driver)))
                .await;
        }
        let mut state = reopened;
        if files.is_none() {
            state.driver = self.state.driver.clone();
        }
        spawn_upload_recovery(state.clone())
            .unwrap()
            .await
            .unwrap()
            .unwrap();
        state
    }
}

fn remote() -> Value {
    json!({"fid":"previous", "fn":"demo.mkv","fc":1,"pc":"verified","fs":11,"sha1":SHA1})
}

#[tokio::test]
async fn restart_resumes_only_queued_jobs_and_commits_exactly_one_action() {
    let f = Fixture::new().await;
    f.interrupted("queued");
    for _ in 0..2 {
        let state = f.restart(None).await;
        let job = state.state_db.get_upload_job("job42").unwrap().unwrap();
        assert_eq!(job.status, "awaiting_ack");
        assert_eq!(job.cloud_file_id, "cloud42");
        assert_eq!(state.action_hub.pending(50).unwrap().len(), 1);
    }
}

#[tokio::test]
async fn restart_reconciles_one_exact_remote_match_before_replacement() {
    let f = Fixture::new().await;
    f.interrupted("uploading");
    let state = f.restart(Some(json!([remote()]))).await;
    let job = state.state_db.get_upload_job("job42").unwrap().unwrap();
    assert_eq!(job.status, "awaiting_ack");
    assert_eq!(job.cloud_file_id, "previous");
    let action = serde_json::to_value(&state.action_hub.pending(50).unwrap()[0]).unwrap();
    assert_eq!(action["file_id"], f.event()["file_id"]);
    assert!(action["strm_url"].as_str().unwrap().contains("verified"));
}

#[tokio::test]
async fn restart_never_reuploads_an_uncertain_remote_outcome() {
    let mut bad = vec![json!([]), json!([remote(), remote()])];
    for field in ["sha1", "fs", "fn", "pc", "fid"] {
        let mut file = remote();
        file[field] = Value::Null;
        bad.push(json!([file]));
    }
    for files in bad {
        let f = Fixture::new().await;
        f.interrupted("uploading");
        let state = f.restart(Some(files.clone())).await;
        let job = state.state_db.get_upload_job("job42").unwrap().unwrap();
        assert_eq!(job.status, "needs_review", "{files}");
        assert!(job.error.is_some());
        assert!(state.action_hub.pending(50).unwrap().is_empty());
        assert!(f.dir.path().join("demo.mkv").exists());
    }
}

#[tokio::test]
async fn local_file_changes_or_missing_event_version_never_authorize_replacement() {
    for key in [
        "file_id",
        "file_revision",
        "source_version",
        "root_id",
        "total_bytes",
    ] {
        let f = Fixture::new().await;
        let mut ev = f.event();
        ev[key] = if key == "total_bytes" {
            json!(10)
        } else {
            Value::Null
        };
        let res = f.post("/events", &ev).await;
        assert_eq!(res.status(), StatusCode::ACCEPTED);
        let job = f.settled().await;
        if key == "total_bytes" {
            assert_eq!(job["status"], "failed");
        } else {
            assert_eq!(job["status"], "uploaded");
            assert_eq!(job["delete_local"], false);
        }
        assert_eq!(f.get("/actions/pending").await["items"], json!([]));
    }
}

#[tokio::test]
async fn retention_removes_only_confirmed_actions_terminal_jobs_and_orphan_dedup_rows() {
    let f = Fixture::new().await;
    f.interrupted("uploading");
    let state = f.restart(Some(json!([remote()]))).await;
    let db = &state.state_db;
    let future = now_ms() + 400 * 86_400_000;
    db.prune_expired_history(future).unwrap();
    let stats = db.queue_stats(future).unwrap();
    assert_eq!(
        (stats.pending_actions, stats.processed_events, stats.uploads),
        (1, 1, 1)
    );
    assert!(
        f.post(
            "/actions/replace:job42/ack",
            &json!({"outcome":"duplicate"})
        )
        .await
        .status()
        .is_success()
    );
    assert_eq!(
        db.get_upload_job("job42").unwrap().unwrap().status,
        "replaced"
    );
    db.prune_expired_history(future).unwrap();
    let stats = db.queue_stats(future).unwrap();
    assert_eq!(
        (
            stats.acknowledged_actions,
            stats.processed_events,
            stats.uploads
        ),
        (0, 0, 0)
    );
}

#[tokio::test]
async fn a_same_size_local_change_during_upload_or_before_reconciliation_keeps_local_file() {
    for restarting in [true, false] {
        let f = Fixture::new().await;
        let path = f.dir.path().join("demo.mkv");
        if restarting {
            f.interrupted("uploading");
            std::fs::write(&path, b"other bytes").unwrap();
            f.restart(Some(json!([remote()]))).await;
        } else {
            let target = path.clone();
            let base=serve(Router::new().route("/open/upload/init",post(move || async move {
                std::fs::write(&target,b"other bytes").unwrap();
                Json(json!({"state":true,"data":{"status":2,"file_id":"original","pick_code":"one"}}))
            }))).await;
            let driver = OpenApiDriver::with_endpoints(
                f.state.driver.client.clone(),
                "app".into(),
                OpenTokenState {
                    access_token: "test".into(),
                    refresh_token: String::new(),
                    expires_at: chrono::Utc::now().timestamp() + 3600,
                },
                OpenApiEndpoints {
                    passport_base: base.clone(),
                    proapi_base: base.clone(),
                    qrcode_base: base,
                },
                None,
            );
            f.state
                .driver
                .set_drivers_for_test(None, Some(Arc::new(driver)))
                .await;
            assert_eq!(
                f.post("/events", &f.event()).await.status(),
                StatusCode::ACCEPTED
            );
        }
        assert_eq!(f.settled().await["status"], "needs_review");
        assert_eq!(f.get("/actions/pending").await["items"], json!([]));
        assert_eq!(std::fs::read(&path).unwrap(), b"other bytes");
    }
}

#[tokio::test]
async fn restart_refuses_an_explicitly_different_parent_or_an_incomplete_listing() {
    for case in [
        "other_parent",
        "other_directory",
        "short_page",
        "non_advancing_page",
    ] {
        let f = Fixture::new().await;
        f.interrupted("uploading");
        let mut entry = remote();
        if case == "other_parent" {
            entry["pid"] = json!("42");
        }
        let base =
            serve(Router::new().route(
                "/open/ufile/files",
                get(
                    move |axum::extract::Query(q): axum::extract::Query<
                        BTreeMap<String, String>,
                    >| async move {
                        let offset = q["offset"].parse::<usize>().unwrap();
                        let mut page = json!({"state":true,"data":[entry]});
                        if case == "other_directory" {
                            page["cid"] = json!("other");
                        }
                        if matches!(case, "short_page" | "non_advancing_page") {
                            page["count"] = json!(2);
                            if offset > 0 && case == "short_page" {
                                page["data"] = json!([]);
                            }
                        }
                        Json(page)
                    },
                ),
            ))
            .await;
        let driver = OpenApiDriver::with_endpoints(
            f.state.driver.client.clone(),
            "app".into(),
            OpenTokenState {
                access_token: "test".into(),
                refresh_token: String::new(),
                expires_at: chrono::Utc::now().timestamp() + 3600,
            },
            OpenApiEndpoints {
                passport_base: base.clone(),
                proapi_base: base.clone(),
                qrcode_base: base,
            },
            None,
        );
        f.state
            .driver
            .set_drivers_for_test(None, Some(Arc::new(driver)))
            .await;
        let state = f.restart(None).await;
        let job = state.state_db.get_upload_job("job42").unwrap().unwrap();
        assert_eq!(job.status, "needs_review", "{case}");
        assert!(state.action_hub.pending(50).unwrap().is_empty());
    }
}

#[tokio::test(flavor = "current_thread")]
async fn startup_recovery_excludes_jobs_admitted_after_history_cleanup() {
    let f = Fixture::new().await;
    f.db().execute_batch("INSERT INTO processed_events VALUES('expired','manual',0);
        INSERT INTO upload_jobs(id,event_id,library_id,relative_path,local_path,target_dir,status,created_at,updated_at)
        VALUES('old','expired','library','relative','local','/','uploaded',0,0);").unwrap();
    let recovery = spawn_upload_recovery(f.state.clone()).unwrap();
    // The worker cannot start until we yield. Expire the previous last row,
    // then simulate a newly accepted upload already crossing its network boundary.
    f.state.state_db.prune_expired_history(now_ms()).unwrap();
    assert!(f.state.state_db.get_upload_job("old").unwrap().is_none());
    f.interrupted("uploading");
    recovery.await.unwrap().unwrap();
    let active = f.state.state_db.get_upload_job("job42").unwrap().unwrap();
    assert_eq!(active.status, "uploading");
    assert!(active.error.is_none());
}
