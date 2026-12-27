//! Observable delivery, persistence and acknowledgement guarantees of pan115.
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use axum::{
    Json, Router,
    http::StatusCode,
    routing::{get, post},
};
use cm_pan115::config::LibraryUploadRule;
use cm_pan115::driver::open_api::{OpenApiDriver, OpenApiEndpoints, OpenTokenState};
use cm_pan115::http::build_router;
use cm_pan115::store::StateDb;
use cm_pan115::workers::{AppState, now_ms};
use crawler_process_plugin_sdk::{
    LibraryRefreshAction, ListenTarget, PluginAction, PluginRuntimeEnv,
};
use rusqlite::Connection;
use serde_json::{Value, json};

async fn serve(router: Router) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    format!("http://{addr}")
}

struct Fixture {
    dir: tempfile::TempDir,
    base: String,
    state: AppState,
    http: reqwest::Client,
}

impl Fixture {
    async fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("demo.mkv"), b"hello world").unwrap();
        let state = AppState::init(PluginRuntimeEnv {
            plugin_id: "cm.pan115".into(),
            version: "1.0.8".into(),
            generation: 1,
            listen: ListenTarget::Tcp("127.0.0.1:0".parse().unwrap()),
            data_dir: dir.path().into(),
            library_roots: vec![],
            writable_dirs: BTreeMap::new(),
        })
        .await
        .unwrap();
        state
            .config
            .write()
            .await
            .upload_rules
            .push(LibraryUploadRule {
                library_id: "library".into(),
                enabled: true,
                target_dir: "/".into(),
                delete_local: true,
                min_size_bytes: 0,
            });
        let url = serve(Router::new()
            .route("/open/ufile/files", get(|| async { Json(json!({"state":true, "data":[]})) }))
            .route("/open/upload/init", post(|| async { Json(json!({"state":true,"code":0,"data":{
                "status":2,"file_id":"cloud42","pick_code":"uploaded42", "file_name":"demo.mkv","file_size":11
            }})) }))).await;
        let driver = OpenApiDriver::with_endpoints(
            state.driver.client.clone(),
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
        state
            .driver
            .set_drivers_for_test(None, Some(Arc::new(driver)))
            .await;
        let base = serve(build_router(state.clone())).await;
        Self {
            dir,
            state,
            base,
            http: reqwest::Client::new(),
        }
    }
    fn event(&self) -> Value {
        json!({ "event_kind":"transfer.completed", "event_id":"event42", "schema_version":1,
            "occurred_at":1700000000, "library_id":"library", "root_id":"root", "media_id":"media",
            "file_id":"b242ba65-7fa9-41c6-9e43-4b22f8b18ca4", "file_revision":11,
            "source_version":"source42", "relative_path":"demo.mkv", "total_bytes":11,
            "file_count":1, "is_strm":false, "local_path":self.dir.path().join("demo.mkv") })
    }
    async fn post(&self, path: &str, value: &Value) -> reqwest::Response {
        self.http
            .post(format!("{}{path}", self.base))
            .json(value)
            .send()
            .await
            .unwrap()
    }
    async fn get(&self, path: &str) -> Value {
        self.http
            .get(format!("{}{path}", self.base))
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap()
    }
    async fn settled(&self) -> Value {
        tokio::time::timeout(Duration::from_secs(4), async {
            loop {
                let row = self.get("/admin/uploads").await["items"][0].clone();
                if let Some(status) = row["status"].as_str()
                    && !matches!(status, "uploading" | "queued")
                {
                    return row;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("upload should reach a durable outcome")
    }
    fn db(&self) -> Connection {
        Connection::open(self.dir.path().join("pan115_state.db")).unwrap()
    }
}

#[tokio::test]
async fn transfer_identity_survives_upload_and_rejected_ack_is_visible() {
    let f = Fixture::new().await;
    let ev = f.event();
    let response = f.post("/events", &ev).await;
    assert_eq!(response.status(), StatusCode::ACCEPTED);
    let accepted: Value = response.json().await.unwrap();
    let row = f.settled().await;
    let action = &f.get("/actions/pending").await["items"][0];
    assert_eq!(row["cloud_file_id"], "cloud42");
    for key in ["file_id", "file_revision", "source_version", "root_id"] {
        assert_eq!(action[key], ev[key], "{key} lost in action");
        assert_eq!(row[key], ev[key], "{key} lost when saving upload");
    }
    assert_eq!(row["status"], "awaiting_ack");
    let replay: Value = f.post("/events", &ev).await.json().await.unwrap();
    assert_eq!(replay["job_id"], accepted["job_id"]);
    assert_eq!(
        f.get("/admin/uploads").await["items"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    let path = format!("/actions/{}/ack", action["action_id"].as_str().unwrap());
    let rejected = json!({"outcome":"rejected","detail":"source changed"});
    for _ in 0..2 {
        assert!(f.post(&path, &rejected).await.status().is_success());
    }
    assert!(
        !f.post(&path, &json!({"outcome":"applied"}))
            .await
            .status()
            .is_success()
    );
    let row = f.settled().await;
    assert_eq!(row["status"], "rejected");
    assert_eq!(row["error"], "source changed");
    assert_eq!(f.get("/actions/pending").await["items"], json!([]));
    assert!(f.dir.path().join("demo.mkv").exists());
}

#[tokio::test]
async fn failed_delivery_can_be_retried_after_storage_recovers() {
    let f = Fixture::new().await;
    let db = f.db();
    let ev = f.event();
    for table in ["processed_events", "upload_jobs"] {
        db.execute_batch(&format!(
            "CREATE TRIGGER deny BEFORE INSERT ON {table} BEGIN SELECT RAISE(ABORT,'offline'); END;"
        ))
        .unwrap();
        assert_eq!(
            f.post("/events", &ev).await.status(),
            StatusCode::SERVICE_UNAVAILABLE,
            "{table} unavailable"
        );
        assert_eq!(f.get("/admin/uploads").await["items"], json!([]));
        assert_eq!(f.get("/actions/pending").await["items"], json!([]));
        db.execute_batch("DROP TRIGGER deny").unwrap();
    }
    let accepted: Value = f.post("/events", &ev).await.json().await.unwrap();
    assert!(accepted["job_id"].is_string());
    assert_eq!(f.settled().await["status"], "awaiting_ack");
}

#[tokio::test]
async fn upload_and_replacement_outbox_commit_together_even_on_write_failure() {
    let f = Fixture::new().await;
    let db = f.db();
    db.execute_batch("CREATE TRIGGER deny BEFORE INSERT ON pending_actions BEGIN SELECT RAISE(ABORT,'offline'); END;").unwrap();
    assert_eq!(
        f.post("/events", &f.event()).await.status(),
        StatusCode::ACCEPTED
    );
    let row = f.settled().await;
    assert_eq!(row["status"], "needs_review");
    assert!(row["error"].is_string());
    assert_eq!(f.get("/actions/pending").await["items"], json!([]));
    assert!(f.dir.path().join("demo.mkv").exists());
}

#[tokio::test]
async fn manual_upload_has_no_authority_to_replace_a_file_without_a_version() {
    let f = Fixture::new().await;
    let mut input = f.event();
    input["target_dir"] = json!("/");
    input["delete_local"] = json!(true);
    let response = f.post("/admin/uploads", &input).await;
    assert!(response.status().is_success());
    let row = f.settled().await;
    assert_eq!(row["status"], "uploaded");
    assert_eq!(row["delete_local"], false);
    assert_eq!(f.get("/actions/pending").await["items"], json!([]));
    assert!(f.dir.path().join("demo.mkv").exists());
}

fn refresh(id: &str) -> PluginAction {
    PluginAction::LibraryRefresh(LibraryRefreshAction {
        action_id: id.into(),
        library_id: Some("library".into()),
        ..Default::default()
    })
}

#[tokio::test]
async fn pending_cursor_survives_ack_of_boundary_and_tied_timestamps() {
    let f = Fixture::new().await;
    let now = now_ms();
    for id in ["a", "b", "c", "d"] {
        f.state.state_db.record_action(&refresh(id), now).unwrap();
    }
    let page = f.get("/actions/pending?limit=2").await;
    assert_eq!(page["items"].as_array().unwrap().len(), 2);
    assert_eq!(page["items"][1]["action_id"], "b");
    let cursor = page["next_cursor"]
        .as_str()
        .expect("page two must be reachable");
    assert!(
        f.post("/actions/b/ack", &json!({"outcome":"applied"}))
            .await
            .status()
            .is_success()
    );
    let page: Value = f
        .http
        .get(format!("{}/actions/pending", f.base))
        .query(&[("limit", "2"), ("cursor", cursor)])
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(page["items"][0]["action_id"], "c");
    assert_eq!(page["items"][1]["action_id"], "d");
    assert!(page["next_cursor"].is_null());
}

#[test]
fn durable_action_ids_cannot_be_reused_for_conflicting_payloads() {
    let dir = tempfile::tempdir().unwrap();
    let db = StateDb::open(dir.path()).unwrap();
    let mut act = refresh("act");
    db.record_action(&act, 10).unwrap();
    db.record_action(&act, 11).unwrap();
    if let PluginAction::LibraryRefresh(a) = &mut act {
        a.library_id = Some("other".into());
    }
    assert!(db.record_action(&act, 12).is_err());
    assert!(db.record_action(&refresh(".."), 13).is_err());
}

#[test]
fn existing_unversioned_upload_state_is_preserved_and_rejected() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("pan115_state.db");
    let conn = Connection::open(&path).unwrap();
    conn.execute_batch("CREATE TABLE processed_events(event_id TEXT PRIMARY KEY); INSERT INTO processed_events VALUES('kept');").unwrap();
    drop(conn);
    assert!(StateDb::open(dir.path()).is_err());
    let conn = Connection::open(&path).unwrap();
    assert_eq!(
        conn.query_row("SELECT event_id FROM processed_events", [], |r| r
            .get::<_, String>(0))
            .unwrap(),
        "kept"
    );
}

#[tokio::test]
async fn receipt_and_upload_state_rollback_together_then_replay_exactly() {
    let f = Fixture::new().await;
    assert_eq!(
        f.post("/events", &f.event()).await.status(),
        StatusCode::ACCEPTED
    );
    let row = f.settled().await;
    let path = format!("/actions/replace:{}/ack", row["id"].as_str().unwrap());
    let db = f.db();
    db.execute_batch("CREATE TRIGGER fail_finish BEFORE UPDATE ON upload_jobs BEGIN SELECT RAISE(ABORT, 'offline'); END;").unwrap();
    let applied = json!({"outcome":"applied"});
    assert!(f.post(&path, &applied).await.status().is_server_error());
    assert_eq!(f.settled().await["status"], "awaiting_ack");
    assert_eq!(
        f.get("/actions/pending").await["items"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    db.execute_batch("DROP TRIGGER fail_finish").unwrap();
    for _ in 0..2 {
        assert!(f.post(&path, &applied).await.status().is_success());
    }
    assert_eq!(f.settled().await["status"], "replaced");
    assert_eq!(f.get("/actions/pending").await["items"], json!([]));
    assert_eq!(
        f.post("/actions/absent/ack", &applied).await.status(),
        StatusCode::NOT_FOUND
    );
    assert!(
        f.post(&path, &json!({"outcome":"applied","detail":"changed"}))
            .await
            .status()
            .is_client_error()
    );
    assert_eq!(f.settled().await["status"], "replaced");
}

#[tokio::test]
async fn event_replays_include_rule_skips_and_concurrent_delivery_produces_one_job() {
    let f = Fixture::new().await;
    let ev = f.event();
    let mut skipped = ev.clone();
    skipped["event_id"] = json!("skipped");
    f.state.config.write().await.upload_rules[0].enabled = false;
    assert_eq!(
        f.post("/events", &skipped).await.status(),
        StatusCode::ACCEPTED
    );
    f.state.config.write().await.upload_rules[0].enabled = true;
    assert!(
        f.post("/events", &skipped)
            .await
            .json::<Value>()
            .await
            .unwrap()["job_id"]
            .is_null()
    );
    assert_eq!(f.get("/admin/uploads").await["items"], json!([]));
    let (a, b) = tokio::join!(f.post("/events", &ev), f.post("/events", &ev));
    let first = a.json::<Value>().await.unwrap();
    assert!(first["job_id"].is_string());
    assert_eq!(first["job_id"], b.json::<Value>().await.unwrap()["job_id"]);
    assert_eq!(f.settled().await["status"], "awaiting_ack");
    assert_eq!(
        f.get("/admin/uploads").await["items"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
}

#[tokio::test]
async fn queue_metrics_and_pages_keep_old_unacked_actions_while_pruning_terminal_history() {
    let f = Fixture::new().await;
    let db = &f.state.state_db;
    let old = now_ms() - 400 * 86_400_000;
    for i in 0..205 {
        db.record_action(&refresh(&format!("id:{i}")), old + i)
            .unwrap();
    }
    let ack = json!({"outcome":"applied"});
    assert!(
        f.post("/actions/id:0/ack", &ack)
            .await
            .status()
            .is_success()
    );
    let mut conflict = refresh("id:0");
    if let PluginAction::LibraryRefresh(a) = &mut conflict {
        a.library_id = Some("other".into());
    }
    assert!(db.record_action(&conflict, now_ms()).is_err());
    db.prune_expired_history(now_ms()).unwrap();
    let stats = f.get("/admin/overview").await["stats"].clone();
    assert_eq!(stats["pending_actions"], 204);
    assert!(
        stats["queue_stats"]["oldest_pending_age_ms"]
            .as_i64()
            .unwrap()
            >= 399 * 86_400_000
    );
    let invalid = f
        .http
        .get(format!("{}/actions/pending?cursor=oops", f.base))
        .send()
        .await
        .unwrap();
    assert_eq!(invalid.status(), StatusCode::BAD_REQUEST);
    let first = f.get("/actions/pending?limit=200").await;
    assert_eq!(first["items"][0]["action_id"], "id:1");
    assert_eq!(first["items"].as_array().unwrap().len(), 200);
    assert!(first["next_cursor"].is_string());
}

#[path = "durable_upload/recovery.rs"]
mod recovery;

#[tokio::test]
async fn skipped_or_completed_events_are_replayed_even_if_root_mappings_disappear() {
    let f = Fixture::new().await;
    let mut event = f.event();
    let first = f
        .post("/events", &event)
        .await
        .json::<Value>()
        .await
        .unwrap();
    let job = f.settled().await;
    assert_eq!(job["id"], first["job_id"]);
    event["local_path"] = Value::Null;
    let replay = f.post("/events", &event).await;
    assert_eq!(replay.status(), StatusCode::ACCEPTED);
    assert_eq!(replay.json::<Value>().await.unwrap(), first);
    event["event_id"] = json!("new");
    assert_eq!(
        f.post("/events", &event).await.status(),
        StatusCode::SERVICE_UNAVAILABLE
    );
    assert_eq!(
        f.state
            .state_db
            .queue_stats(now_ms())
            .unwrap()
            .processed_events,
        1
    );
}

#[tokio::test]
async fn manual_queue_is_never_accepted_during_a_storage_failure() {
    let f = Fixture::new().await;
    f.db().execute_batch("CREATE TRIGGER deny BEFORE INSERT ON upload_jobs BEGIN SELECT RAISE(ABORT,'offline'); END;").unwrap();
    let mut input = f.event();
    input["target_dir"] = json!("/");
    assert_eq!(
        f.post("/admin/uploads", &input).await.status(),
        StatusCode::SERVICE_UNAVAILABLE
    );
    assert_eq!(
        f.state
            .state_db
            .queue_stats(now_ms())
            .unwrap()
            .processed_events,
        0
    );
    assert_eq!(f.get("/admin/uploads").await["items"], json!([]));
}

#[tokio::test]
async fn refresh_enqueue_failure_never_reports_a_successful_strm_task() {
    use cm_pan115::store::CloudEntry;
    use cm_pan115::workers::bulk_strm::run_bulk_strm;
    let f = Fixture::new().await;
    let output = f.dir.path().join("local");
    f.state
        .catalog_db
        .upsert_batch(&[CloudEntry {
            file_id: "cloud".into(),
            parent_id: "0".into(),
            name: "demo.mkv".into(),
            path: "/demo.mkv".into(),
            is_dir: false,
            size: 11,
            sha1: String::new(),
            pick_code: "test".into(),
            updated_at: now_ms(),
        }])
        .unwrap();
    f.db().execute_batch("CREATE TRIGGER deny BEFORE INSERT ON pending_actions BEGIN SELECT RAISE(ABORT,'offline'); END;").unwrap();
    let req =
        serde_json::from_value(json!({"output_dir":output,"mode":"db","download_subtitles":false}))
            .unwrap();
    let result = run_bulk_strm(f.state.clone(), req).await;
    assert!(result.is_err(), "{result:?}");
    let task = f.state.state_db.list_strm_tasks(1).unwrap().remove(0);
    assert_eq!(task.status, "failed");
    assert!(task.error.is_some());
    assert!(f.state.action_hub.pending(50).unwrap().is_empty());
}
