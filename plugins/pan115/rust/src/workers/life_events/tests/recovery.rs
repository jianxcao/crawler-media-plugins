use super::*;
use serde_json::{Value, json};
use std::fs;

struct Fixture {
    _tmp: tempfile::TempDir,
    data: PathBuf,
    output: PathBuf,
    feed: Arc<Mutex<Value>>,
}

impl Fixture {
    fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let data = tmp.path().join("data");
        let output = tmp.path().join("strm");
        fs::create_dir_all(&output).unwrap();
        Self {
            _tmp: tmp,
            data,
            output,
            feed: Arc::new(Mutex::new(json!({"state":1, "data":{"list":[], "next_page":0}}))),
        }
    }

    async fn open(&self) -> AppState {
        setup_mock_state(&self.data, &self.output, self.feed.clone()).await
    }

    fn publish(&self, events: Vec<Value>) {
        *self.feed.lock().unwrap() = json!({"state":1,"data":{"list":events,"next_page":0}});
    }

    fn target(&self, file: &str) -> PathBuf {
        self.output.join("disk/media/china/DemoShow/Season 1").join(file)
    }

    fn interrupt_refresh(&self, active: bool) {
        let db = rusqlite::Connection::open(self.data.join("pan115_state.db")).unwrap();
        db.execute_batch(if active {
            "CREATE TRIGGER fail_refresh BEFORE INSERT ON pending_actions
             BEGIN SELECT RAISE(ABORT, 'simulated interruption before refresh'); END;"
        } else {
            "DROP TRIGGER fail_refresh;"
        }).unwrap();
    }
}

fn event(id: i64, kind: i32, file: &str, name: &str) -> Value {
    json!({
        "id":id, "type":kind, "file_id":file, "parent_id":"season-1",
        "file_name":name, "pick_code":format!("pc_{file}"), "update_time":1700000000+id,
    })
}

#[tokio::test]
async fn poll_resumes_partial_window_across_restart_and_new_head_without_assuming_contiguous_ids() {
    let fixture = Fixture::new();
    let state = fixture.open().await;
    state.state_db.save_life_event_cursor(100, now_ms()).unwrap();
    let mut events: Vec<_> = (0..321).rev().map(|i| json!({"id":101+2*i,"type":999})).collect();
    events[320] = event(101, 2, "first", "First.mkv");
    events[319] = event(103, 2, "renamed", "Before.mkv");
    events[0] = event(741, 24, "renamed", "After.mkv");
    events.push(json!({"id":100, "type":999}));
    fixture.publish(events.clone());
    let partial = run_life_events_poll(&state).await.unwrap();
    assert_eq!(partial.last_event_id, 100, "the missing tail must not be skipped");
    assert!(!partial.triggered_strm_sync);
    assert!(!state.state_db.list_life_events(500).unwrap().is_empty());
    assert!(!fixture.target("After.strm").exists());
    drop(state);

    events.splice(0..0, (0..80).rev().map(|i| json!({"id":800+i,"type":999})));
    events.insert(0, event(950, 2, "new", "Head.mkv"));
    fixture.publish(events);
    let state = fixture.open().await;
    for _ in 0..4 {
        if run_life_events_poll(&state).await.unwrap().last_event_id == 950 {
            break;
        }
    }
    assert_eq!(state.state_db.life_event_cursor().unwrap().0, 950);
    let history = state.state_db.list_life_events(500).unwrap();
    assert_eq!(history.len(), 402);
    assert_eq!(history.last().unwrap().event_id, 101);
    assert!(fixture.target("First.strm").exists());
    assert!(fixture.target("Head.strm").exists());
    assert!(fixture.target("After.strm").exists());
    assert!(!fixture.target("Before.strm").exists());
    let before = state.action_hub.pending(50).len();
    assert_eq!(run_life_events_poll(&state).await.unwrap().inserted, 0);
    assert_eq!(state.action_hub.pending(50).len(), before);
}

#[tokio::test]
async fn empty_initial_feed_is_seeded_once_and_subsequent_first_event_is_applied() {
    let fixture = Fixture::new();
    let state = fixture.open().await;
    assert!(!run_life_events_poll(&state).await.unwrap().triggered_strm_sync);
    fixture.publish(vec![event(50, 2, "first", "First.mkv")]);
    assert!(run_life_events_poll(&state).await.unwrap().triggered_strm_sync);
    assert!(fixture.target("First.strm").exists());
}

#[tokio::test]
async fn failed_write_is_pending_despite_retention_and_replayed_on_reopen_without_redelivery() {
    let fixture = Fixture::new();
    let state = fixture.open().await;
    state.state_db.save_life_event_cursor(100, now_ms()).unwrap();
    fixture.publish(vec![event(301, 2, "file", "Retry.mkv")]);
    fs::write(fixture.output.join("disk"), "blocked").unwrap();
    assert!(run_life_events_poll(&state).await.is_err());
    assert_eq!(state.state_db.life_event_cursor().unwrap().0, 301);
    assert!(state.action_hub.pending(50).is_empty());
    state.state_db.prune_expired_history(i64::MAX).unwrap();
    assert_eq!(state.state_db.list_life_events(10).unwrap().len(), 1);
    drop(state);

    fixture.publish(vec![]);
    fs::remove_file(fixture.output.join("disk")).unwrap();
    let state = fixture.open().await;
    let replay = run_life_events_poll(&state).await.unwrap();
    assert!(replay.triggered_strm_sync);
    assert!(fixture.target("Retry.strm").exists());
    assert_eq!(state.action_hub.pending(50).len(), 1);
    assert!(!run_life_events_poll(&state).await.unwrap().triggered_strm_sync);
    assert_eq!(state.action_hub.pending(50).len(), 1);
}

#[tokio::test]
async fn crash_after_create_rename_and_delete_replays_refresh_even_if_files_already_changed() {
    let fixture = Fixture::new();
    let mut state = fixture.open().await;
    state.state_db.save_life_event_cursor(100, now_ms()).unwrap();
    for (i, (kind, name, expected)) in [
        (2, "Old.mkv", vec!["Old.strm"]),
        (24, "New.mkv", vec!["New.strm", "Old.strm"]),
        (22, "New.mkv", vec!["New.strm"]),
    ].into_iter().enumerate() {
        fixture.interrupt_refresh(true);
        fixture.publish(vec![event(200 + i as i64, kind, "file", name)]);
        assert!(run_life_events_poll(&state).await.is_err());
        assert_eq!(fixture.target("Old.strm").exists(), i == 0);
        assert_eq!(fixture.target("New.strm").exists(), i == 1);
        assert_eq!(state.action_hub.pending(50).len(), i);
        drop(state);
        fixture.interrupt_refresh(false);
        fixture.publish(vec![]);
        state = fixture.open().await;
        assert!(run_life_events_poll(&state).await.unwrap().triggered_strm_sync);
        let actions = state.action_hub.pending(50);
        assert_eq!(actions.len(), i+1);
        assert!(actions.iter().any(|a| matches!(a, PluginAction::LibraryRefresh(refresh)
            if refresh.paths.len() == expected.len() && expected.iter().all(|suffix|
                refresh.paths.iter().any(|p| p.ends_with(suffix))))));
        assert!(!run_life_events_poll(&state).await.unwrap().triggered_strm_sync);
        assert_eq!(state.action_hub.pending(50).len(), i+1);
    }
}

#[tokio::test]
async fn delayed_delete_cannot_remove_uncached_or_moved_files_by_guessed_path() {
    let fixture = Fixture::new();
    let state = fixture.open().await;
    state.state_db.save_life_event_cursor(100, now_ms()).unwrap();
    fixture.publish(vec![event(101, 2, "real", "Current.mkv")]);
    run_life_events_poll(&state).await.unwrap();
    fixture.publish(vec![event(102, 22, "missing", "Current.mkv")]);
    assert!(!run_life_events_poll(&state).await.unwrap().triggered_strm_sync);
    let mut stale = event(103, 22, "real", "Old.mkv");
    stale["parent_id"] = json!("old-parent");
    fixture.publish(vec![stale]);
    assert!(!run_life_events_poll(&state).await.unwrap().triggered_strm_sync);
    assert!(fixture.target("Current.strm").exists());
    assert_eq!(state.catalog_db.get_by_id("real").unwrap().unwrap().parent_id, "season-1");
    assert_eq!(state.action_hub.pending(50).len(), 1);
}

#[tokio::test]
async fn database_error_cannot_commit_a_page_without_its_checkpoint() {
    let fixture = Fixture::new();
    let state = fixture.open().await;
    state.state_db.save_life_event_cursor(100, now_ms()).unwrap();
    fixture.publish(vec![event(410, 2, "f", "Atomic.mkv")]);
    let db = rusqlite::Connection::open(fixture.data.join("pan115_state.db")).unwrap();
    db.execute_batch("CREATE TRIGGER interrupt_checkpoint BEFORE UPDATE ON life_event_state
                       BEGIN SELECT RAISE(ABORT, 'checkpoint interrupted'); END;").unwrap();
    assert!(run_life_events_poll(&state).await.is_err());
    assert!(state.state_db.list_life_events(10).unwrap().is_empty());
    assert_eq!(state.state_db.life_event_cursor().unwrap().0, 100);
    assert!(!fixture.target("Atomic.strm").exists());
    db.execute_batch("DROP TRIGGER interrupt_checkpoint;").unwrap();
    assert_eq!(run_life_events_poll(&state).await.unwrap().inserted, 1);
    assert!(fixture.target("Atomic.strm").exists());
}

#[tokio::test]
async fn duplicate_events_apply_once_in_order_and_never_replay_obsolete_names() {
    let fixture = Fixture::new();
    let state = fixture.open().await;
    state.state_db.save_life_event_cursor(100, now_ms()).unwrap();
    let create = event(117, 2, "file", "Initial.mkv");
    fixture.publish(vec![create.clone(), event(152, 24, "file", "Final.mkv"), create]);
    let summary = run_life_events_poll(&state).await.unwrap();
    assert_eq!(summary.inserted, 2);
    assert_eq!(state.catalog_db.get_by_id("file").unwrap().unwrap().name, "Final.mkv");
    assert!(fixture.target("Final.strm").exists());
    assert!(!fixture.target("Initial.strm").exists());
}

#[tokio::test]
async fn upstream_non_progress_does_not_advance_past_an_unfinished_window() {
    let fixture = Fixture::new();
    let state = fixture.open().await;
    state.state_db.save_life_event_cursor(100, now_ms()).unwrap();
    *fixture.feed.lock().unwrap() = json!({"state":1,"data":{"next_page":1,
        "list":[event(150, 2, "file", "New.mkv")]}});
    assert!(run_life_events_poll(&state).await.is_err());
    assert_eq!(state.state_db.life_event_cursor().unwrap().0, 100);
    assert!(!fixture.target("New.strm").exists());
    fixture.publish(vec![event(150, 2, "file", "New.mkv"), event(115, 2, "older", "Old.mkv")]);
    run_life_events_poll(&state).await.unwrap();
    assert!(fixture.target("New.strm").exists());
    assert!(fixture.target("Old.strm").exists());
}

#[tokio::test]
async fn folder_event_completes_only_its_subtree_and_cannot_prune_siblings() {
    let fixture = Fixture::new();
    let state = fixture.open().await;
    state.state_db.save_life_event_cursor(100, now_ms()).unwrap();
    state.config.write().await.strm_mappings[0].prune_stale = true;
    let sibling = fixture.output.join("disk/media/Other/Elsewhere.strm");
    fs::create_dir_all(sibling.parent().unwrap()).unwrap();
    fs::write(&sibling, "http://localhost/play/other\n").unwrap();
    let mut copy = event(102, 18, "season-1", "Season 1");
    copy["parent_id"] = json!("0");
    fixture.publish(vec![copy]);
    let result = run_life_events_poll(&state).await.unwrap();
    assert!(result.triggered_strm_sync);
    assert!(fixture.target("Episode.strm").exists());
    assert!(sibling.exists());
    assert_eq!(state.action_hub.pending(50).len(), 1);
}
