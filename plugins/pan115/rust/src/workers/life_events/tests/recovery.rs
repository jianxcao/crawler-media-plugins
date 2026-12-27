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
            feed: Arc::new(Mutex::new(
                json!({"state":1, "data":{"list":[], "next_page":0}}),
            )),
        }
    }

    async fn open(&self) -> AppState {
        setup_mock_state(&self.data, &self.output, self.feed.clone()).await
    }

    fn publish(&self, events: Vec<Value>) {
        *self.feed.lock().unwrap() = json!({"state":1,"data":{"list":events,"next_page":0}});
    }

    fn target(&self, file: &str) -> PathBuf {
        self.output
            .join("disk/media/china/DemoShow/Season 1")
            .join(file)
    }

    fn interrupt_refresh(&self, active: bool) {
        let db = rusqlite::Connection::open(self.data.join("pan115_state.db")).unwrap();
        db.execute_batch(if active {
            "CREATE TRIGGER fail_refresh BEFORE INSERT ON pending_actions
             BEGIN SELECT RAISE(ABORT, 'simulated interruption before refresh'); END;"
        } else {
            "DROP TRIGGER fail_refresh;"
        })
        .unwrap();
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
    state
        .state_db
        .save_life_event_cursor(100, now_ms())
        .unwrap();
    let mut events: Vec<_> = (0..321)
        .rev()
        .map(|i| json!({"id":101+2*i,"type":999}))
        .collect();
    events[320] = event(101, 2, "first", "First.mkv");
    events[319] = event(103, 2, "renamed", "Before.mkv");
    events[0] = event(741, 24, "renamed", "After.mkv");
    events.push(json!({"id":100, "type":999}));
    fixture.publish(events.clone());
    let partial = run_life_events_poll(&state).await.unwrap();
    assert_eq!(
        partial.last_event_id, 100,
        "the missing tail must not be skipped"
    );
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
    let before = state.action_hub.pending(50).unwrap().len();
    assert_eq!(run_life_events_poll(&state).await.unwrap().inserted, 0);
    assert_eq!(state.action_hub.pending(50).unwrap().len(), before);
}

#[tokio::test]
async fn empty_initial_feed_is_seeded_once_and_subsequent_first_event_is_applied() {
    let fixture = Fixture::new();
    let state = fixture.open().await;
    assert!(
        !run_life_events_poll(&state)
            .await
            .unwrap()
            .triggered_strm_sync
    );
    fixture.publish(vec![event(50, 2, "first", "First.mkv")]);
    assert!(
        run_life_events_poll(&state)
            .await
            .unwrap()
            .triggered_strm_sync
    );
    assert!(fixture.target("First.strm").exists());
}

#[tokio::test]
async fn failed_write_is_pending_despite_retention_and_replayed_on_reopen_without_redelivery() {
    let fixture = Fixture::new();
    let state = fixture.open().await;
    state
        .state_db
        .save_life_event_cursor(100, now_ms())
        .unwrap();
    fixture.publish(vec![event(301, 2, "file", "Retry.mkv")]);
    fs::write(fixture.output.join("disk"), "blocked").unwrap();
    assert!(run_life_events_poll(&state).await.is_err());
    assert_eq!(state.state_db.life_event_cursor().unwrap().0, 301);
    assert!(state.action_hub.pending(50).unwrap().is_empty());
    state.state_db.prune_expired_history(i64::MAX).unwrap();
    assert_eq!(state.state_db.list_life_events(10).unwrap().len(), 1);
    drop(state);

    fixture.publish(vec![]);
    fs::remove_file(fixture.output.join("disk")).unwrap();
    let state = fixture.open().await;
    let replay = run_life_events_poll(&state).await.unwrap();
    assert!(replay.triggered_strm_sync);
    assert!(fixture.target("Retry.strm").exists());
    assert_eq!(state.action_hub.pending(50).unwrap().len(), 1);
    assert!(
        !run_life_events_poll(&state)
            .await
            .unwrap()
            .triggered_strm_sync
    );
    assert_eq!(state.action_hub.pending(50).unwrap().len(), 1);
}

#[tokio::test]
async fn crash_after_create_rename_and_delete_replays_refresh_even_if_files_already_changed() {
    let fixture = Fixture::new();
    let mut state = fixture.open().await;
    state
        .state_db
        .save_life_event_cursor(100, now_ms())
        .unwrap();
    for (i, (kind, name, expected)) in [
        (2, "Old.mkv", vec!["Old.strm"]),
        (24, "New.mkv", vec!["New.strm", "Old.strm"]),
        (22, "New.mkv", vec!["New.strm"]),
    ]
    .into_iter()
    .enumerate()
    {
        fixture.interrupt_refresh(true);
        fixture.publish(vec![event(200 + i as i64, kind, "file", name)]);
        assert!(run_life_events_poll(&state).await.is_err());
        assert_eq!(fixture.target("Old.strm").exists(), i == 0);
        assert_eq!(fixture.target("New.strm").exists(), i == 1);
        assert_eq!(state.action_hub.pending(50).unwrap().len(), i);
        drop(state);
        fixture.interrupt_refresh(false);
        fixture.publish(vec![]);
        state = fixture.open().await;
        assert!(
            run_life_events_poll(&state)
                .await
                .unwrap()
                .triggered_strm_sync
        );
        let actions = state.action_hub.pending(50).unwrap();
        assert_eq!(actions.len(), i + 1);
        assert!(
            actions
                .iter()
                .any(|a| matches!(a, PluginAction::LibraryRefresh(refresh)
            if refresh.paths.len() == expected.len() && expected.iter().all(|suffix|
                refresh.paths.iter().any(|p| p.ends_with(suffix)))))
        );
        assert!(
            !run_life_events_poll(&state)
                .await
                .unwrap()
                .triggered_strm_sync
        );
        assert_eq!(state.action_hub.pending(50).unwrap().len(), i + 1);
    }
}

#[tokio::test]
async fn delayed_delete_cannot_remove_uncached_or_moved_files_by_guessed_path() {
    let fixture = Fixture::new();
    let state = fixture.open().await;
    state
        .state_db
        .save_life_event_cursor(100, now_ms())
        .unwrap();
    fixture.publish(vec![event(101, 2, "real", "Current.mkv")]);
    run_life_events_poll(&state).await.unwrap();
    fixture.publish(vec![event(102, 22, "missing", "Current.mkv")]);
    assert!(
        !run_life_events_poll(&state)
            .await
            .unwrap()
            .triggered_strm_sync
    );
    let mut stale = event(103, 22, "real", "Old.mkv");
    stale["parent_id"] = json!("old-parent");
    fixture.publish(vec![stale]);
    assert!(
        !run_life_events_poll(&state)
            .await
            .unwrap()
            .triggered_strm_sync
    );
    assert!(fixture.target("Current.strm").exists());
    assert_eq!(
        state
            .catalog_db
            .get_by_id("real")
            .unwrap()
            .unwrap()
            .parent_id,
        "season-1"
    );
    assert_eq!(state.action_hub.pending(50).unwrap().len(), 1);
}

#[tokio::test]
async fn database_error_cannot_commit_a_page_without_its_checkpoint() {
    let fixture = Fixture::new();
    let state = fixture.open().await;
    state
        .state_db
        .save_life_event_cursor(100, now_ms())
        .unwrap();
    fixture.publish(vec![event(410, 2, "f", "Atomic.mkv")]);
    let db = rusqlite::Connection::open(fixture.data.join("pan115_state.db")).unwrap();
    db.execute_batch(
        "CREATE TRIGGER interrupt_checkpoint BEFORE UPDATE ON life_event_state
                       BEGIN SELECT RAISE(ABORT, 'checkpoint interrupted'); END;",
    )
    .unwrap();
    assert!(run_life_events_poll(&state).await.is_err());
    assert!(state.state_db.list_life_events(10).unwrap().is_empty());
    assert_eq!(state.state_db.life_event_cursor().unwrap().0, 100);
    assert!(!fixture.target("Atomic.strm").exists());
    db.execute_batch("DROP TRIGGER interrupt_checkpoint;")
        .unwrap();
    assert_eq!(run_life_events_poll(&state).await.unwrap().inserted, 1);
    assert!(fixture.target("Atomic.strm").exists());
}

#[tokio::test]
async fn duplicate_events_apply_once_in_order_and_never_replay_obsolete_names() {
    let fixture = Fixture::new();
    let state = fixture.open().await;
    state
        .state_db
        .save_life_event_cursor(100, now_ms())
        .unwrap();
    let create = event(117, 2, "file", "Initial.mkv");
    fixture.publish(vec![
        create.clone(),
        event(152, 24, "file", "Final.mkv"),
        create,
    ]);
    let summary = run_life_events_poll(&state).await.unwrap();
    assert_eq!(summary.inserted, 2);
    assert_eq!(
        state.catalog_db.get_by_id("file").unwrap().unwrap().name,
        "Final.mkv"
    );
    assert!(fixture.target("Final.strm").exists());
    assert!(!fixture.target("Initial.strm").exists());
}

#[tokio::test]
async fn upstream_non_progress_does_not_advance_past_an_unfinished_window() {
    let fixture = Fixture::new();
    let state = fixture.open().await;
    state
        .state_db
        .save_life_event_cursor(100, now_ms())
        .unwrap();
    *fixture.feed.lock().unwrap() = json!({"state":1,"data":{"next_page":1,
        "list":[event(150, 2, "file", "New.mkv")]}});
    assert!(run_life_events_poll(&state).await.is_err());
    assert_eq!(state.state_db.life_event_cursor().unwrap().0, 100);
    assert!(!fixture.target("New.strm").exists());
    fixture.publish(vec![
        event(150, 2, "file", "New.mkv"),
        event(115, 2, "older", "Old.mkv"),
    ]);
    run_life_events_poll(&state).await.unwrap();
    assert!(fixture.target("New.strm").exists());
    assert!(fixture.target("Old.strm").exists());
}

#[tokio::test]
async fn folder_event_completes_only_its_subtree_and_cannot_prune_siblings() {
    let fixture = Fixture::new();
    let state = fixture.open().await;
    state
        .state_db
        .save_life_event_cursor(100, now_ms())
        .unwrap();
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
    assert_eq!(state.action_hub.pending(50).unwrap().len(), 1);
}

#[tokio::test]
async fn cached_folder_relocation_keeps_orphans_and_replays_both_paths_after_interruption() {
    let fixture = Fixture::new();
    let state = fixture.open().await;
    state
        .state_db
        .save_life_event_cursor(100, now_ms())
        .unwrap();
    fixture.publish(vec![event(101, 2, "first", "First.mkv")]);
    run_life_events_poll(&state).await.unwrap();
    let mut orphan = state.catalog_db.get_by_id("first").unwrap().unwrap();
    orphan.file_id = "unknown".into();
    orphan.parent_id = "not-season-1".into();
    orphan.name = "Orphan.mkv".into();
    orphan.path = orphan.path.replace("First.mkv", &orphan.name);
    orphan.pick_code = "pc_unknown".into();
    state
        .catalog_db
        .upsert_batch(std::slice::from_ref(&orphan))
        .unwrap();
    fs::write(
        fixture.target("Orphan.strm"),
        "http://localhost/play/pc_unknown\n",
    )
    .unwrap();
    let mut rename = event(102, 20, "season-1", "Season 01");
    rename["parent_id"] = json!("show-1");
    fixture.interrupt_refresh(true);
    fixture.publish(vec![rename]);
    assert!(run_life_events_poll(&state).await.is_err());
    assert!(fixture.target("Orphan.strm").exists());
    assert_eq!(state.catalog_db.get_by_id("unknown").unwrap(), Some(orphan));
    assert!(!fixture.target("First.strm").exists());
    assert!(
        fixture
            .output
            .join("disk/media/china/DemoShow/Season 01/First.strm")
            .exists()
    );
    drop(state);
    fixture.interrupt_refresh(false);
    fixture.publish(vec![]);
    let state = fixture.open().await;
    assert!(
        run_life_events_poll(&state)
            .await
            .unwrap()
            .triggered_strm_sync
    );
    let actions = state.action_hub.pending(50).unwrap();
    assert_eq!(actions.len(), 2);
    assert!(
        actions
            .iter()
            .any(|a| matches!(a, PluginAction::LibraryRefresh(refresh)
        if ["Season 01/First.strm", "Season 1/First.strm"].iter().all(|suffix|
             refresh.paths.iter().any(|path| path.ends_with(suffix)))))
    );
}

#[tokio::test]
async fn failed_delete_replay_never_overwrites_a_replacement() {
    let fixture = Fixture::new();
    let state = fixture.open().await;
    state
        .state_db
        .save_life_event_cursor(100, now_ms())
        .unwrap();
    fixture.publish(vec![event(101, 2, "file", "Current.mkv")]);
    run_life_events_poll(&state).await.unwrap();
    let mut replacement = state.catalog_db.get_by_id("file").unwrap().unwrap();
    fixture.interrupt_refresh(true);
    fixture.publish(vec![event(102, 22, "file", "Current.mkv")]);
    assert!(run_life_events_poll(&state).await.is_err());
    replacement.file_id = "replacement".into();
    replacement.pick_code = "pc_replacement".into();
    state
        .catalog_db
        .upsert_batch(std::slice::from_ref(&replacement))
        .unwrap();
    let path = fixture.target("Current.strm");
    fs::write(&path, "http://localhost/play/pc_replacement\n").unwrap();
    drop(state);
    fixture.interrupt_refresh(false);
    fixture.publish(vec![]);
    let state = fixture.open().await;
    run_life_events_poll(&state).await.unwrap();
    assert_eq!(
        fs::read_to_string(path).unwrap(),
        "http://localhost/play/pc_replacement\n"
    );
    assert_eq!(
        state.catalog_db.get_by_id("replacement").unwrap(),
        Some(replacement)
    );
}

#[tokio::test]
async fn changed_feed_during_an_unfinished_window_does_not_drop_the_tail() {
    let fixture = Fixture::new();
    let state = fixture.open().await;
    state
        .state_db
        .save_life_event_cursor(100, now_ms())
        .unwrap();
    let mut feed: Vec<_> = (102..=500)
        .rev()
        .map(|i| json!({"id":i,"type":999}))
        .collect();
    feed.push(event(101, 2, "first", "Tail.mkv"));
    fixture.publish(feed.clone());
    assert_eq!(
        run_life_events_poll(&state).await.unwrap().last_event_id,
        100
    );
    // The old offset now points past the end. Losing the overlap must not close this window.
    feed.drain(0..120);
    fixture.publish(feed);
    for _ in 0..3 {
        let summary = run_life_events_poll(&state).await.unwrap();
        if summary.last_event_id == 500 {
            break;
        }
    }
    assert_eq!(state.state_db.life_event_cursor().unwrap().0, 500);
    assert!(fixture.target("Tail.strm").exists());
    assert_eq!(state.state_db.list_life_events(500).unwrap().len(), 400);
}

#[tokio::test]
async fn concurrent_polls_have_one_owner_and_allow_subsequent_polls() {
    let fixture = Fixture::new();
    let state = fixture.open().await;
    state
        .state_db
        .save_life_event_cursor(100, now_ms())
        .unwrap();
    fixture.publish(vec![event(101, 2, "first", "First.mkv")]);
    let (a, b) = tokio::join!(run_life_events_poll(&state), run_life_events_poll(&state));
    assert!(a.is_ok() ^ b.is_ok());
    assert!(fixture.target("First.strm").exists());
    assert_eq!(state.action_hub.pending(50).unwrap().len(), 1);
    fixture.publish(vec![event(102, 2, "next", "Next.mkv")]);
    assert!(
        run_life_events_poll(&state)
            .await
            .unwrap()
            .triggered_strm_sync
    );
    assert!(fixture.target("Next.strm").exists());
    assert_eq!(state.action_hub.pending(50).unwrap().len(), 2);
}

#[tokio::test]
async fn a_failed_intent_commit_has_no_file_effect_and_replays_when_the_feed_is_unavailable() {
    let fixture = Fixture::new();
    let state = fixture.open().await;
    state
        .state_db
        .save_life_event_cursor(100, now_ms())
        .unwrap();
    fixture.publish(vec![event(101, 2, "first", "First.mkv")]);
    let db = rusqlite::Connection::open(fixture.data.join("pan115_state.db")).unwrap();
    db.execute_batch(
        "CREATE TRIGGER interrupt_intent BEFORE UPDATE OF intent_json ON life_events
        BEGIN SELECT RAISE(ABORT, 'interrupted before intent'); END;",
    )
    .unwrap();
    assert!(run_life_events_poll(&state).await.is_err());
    assert_eq!(state.state_db.life_event_cursor().unwrap().0, 101);
    assert!(!fixture.target("First.strm").exists());
    assert!(state.catalog_db.get_by_id("first").unwrap().is_none());
    assert!(state.action_hub.pending(50).unwrap().is_empty());
    db.execute_batch("DROP TRIGGER interrupt_intent;").unwrap();
    drop(state);
    *fixture.feed.lock().unwrap() = json!({"state":false,"errno":1,"error":"unavailable"});
    let state = fixture.open().await;
    assert!(run_life_events_poll(&state).await.is_err());
    assert!(fixture.target("First.strm").exists());
    assert_eq!(state.action_hub.pending(50).unwrap().len(), 1);
    fixture.publish(vec![]);
    assert!(
        !run_life_events_poll(&state)
            .await
            .unwrap()
            .triggered_strm_sync
    );
}

#[tokio::test]
async fn overlap_at_the_end_of_a_full_page_still_advances_to_the_missing_tail() {
    let fixture = Fixture::new();
    let state = fixture.open().await;
    state
        .state_db
        .save_life_event_cursor(100, now_ms())
        .unwrap();
    let mut events: Vec<_> = (102..=421)
        .rev()
        .map(|i| json!({"id":i,"type":999}))
        .collect();
    events.push(event(101, 2, "first", "Tail.mkv"));
    fixture.publish(events.clone());
    assert_eq!(
        run_life_events_poll(&state).await.unwrap().last_event_id,
        100
    );
    events.splice(0..0, (422..=484).rev().map(|i| json!({"id":i,"type":999})));
    fixture.publish(events);
    for _ in 0..3 {
        if run_life_events_poll(&state).await.unwrap().last_event_id == 484 {
            break;
        }
    }
    assert_eq!(state.state_db.life_event_cursor().unwrap().0, 484);
    assert!(fixture.target("Tail.strm").exists());
    assert_eq!(state.state_db.list_life_events(500).unwrap().len(), 384);
}

#[tokio::test]
async fn failed_delete_replay_does_not_unlink_recreated_local_file_even_with_the_same_pick_code() {
    let fixture = Fixture::new();
    let state = fixture.open().await;
    state
        .state_db
        .save_life_event_cursor(100, now_ms())
        .unwrap();
    fixture.publish(vec![event(101, 2, "file", "Current.mkv")]);
    run_life_events_poll(&state).await.unwrap();
    let original = fixture.target("Current.strm");
    let replacement = fixture.target("New.strm");
    fs::copy(&original, &replacement).unwrap();
    fixture.interrupt_refresh(true);
    fixture.publish(vec![event(102, 22, "file", "Current.mkv")]);
    assert!(run_life_events_poll(&state).await.is_err());
    assert!(!original.exists());
    fs::rename(&replacement, &original).unwrap();
    drop(state);
    fixture.interrupt_refresh(false);
    fixture.publish(vec![]);
    let state = fixture.open().await;
    run_life_events_poll(&state).await.unwrap();
    assert!(original.exists());
}

#[tokio::test]
async fn generated_paths_with_a_custom_base_are_refreshed_after_removal() {
    let fixture = Fixture::new();
    let state = fixture.open().await;
    state.config.write().await.strm.public_base_url = "https://host.invalid/media".into();
    state
        .state_db
        .save_life_event_cursor(100, now_ms())
        .unwrap();
    fixture.publish(vec![event(101, 2, "file", "Current.mkv")]);
    run_life_events_poll(&state).await.unwrap();
    let original = fixture.target("Current.strm");
    assert!(
        fs::read_to_string(&original)
            .unwrap()
            .starts_with("https://host.invalid/media/api/v1/")
    );
    fixture.publish(vec![event(102, 22, "file", "Current.mkv")]);
    assert!(
        run_life_events_poll(&state)
            .await
            .unwrap()
            .triggered_strm_sync
    );
    assert!(!original.exists());
}

#[tokio::test]
async fn empty_feed_during_an_incomplete_window_keeps_receipt_open_for_the_missing_tail() {
    let fixture = Fixture::new();
    let state = fixture.open().await;
    state
        .state_db
        .save_life_event_cursor(100, now_ms())
        .unwrap();
    let mut feed: Vec<_> = (102..=421)
        .rev()
        .map(|i| json!({"id":i,"type":999}))
        .collect();
    feed.push(event(101, 2, "tail", "Tail.mkv"));
    fixture.publish(feed.clone());
    assert_eq!(
        run_life_events_poll(&state).await.unwrap().last_event_id,
        100
    );
    fixture.publish(vec![]);
    let _ = run_life_events_poll(&state).await;
    assert_eq!(state.state_db.life_event_cursor().unwrap().0, 100);
    fixture.publish(feed);
    for _ in 0..3 {
        if run_life_events_poll(&state).await.unwrap().last_event_id == 421 {
            break;
        }
    }
    assert_eq!(state.state_db.life_event_cursor().unwrap().0, 421);
    assert!(fixture.target("Tail.strm").exists());
}

#[tokio::test]
async fn initial_multi_page_history_remains_history_across_restart_and_new_events_are_applied() {
    let fixture = Fixture::new();
    let state = fixture.open().await;
    let mut feed: Vec<_> = (102..=421)
        .rev()
        .map(|i| json!({"id":i,"type":999}))
        .collect();
    feed.push(event(101, 2, "tail", "History.mkv"));
    fixture.publish(feed.clone());
    let first = run_life_events_poll(&state).await.unwrap();
    assert!(!first.triggered_strm_sync);
    assert_eq!(first.last_event_id, 0);
    drop(state);
    feed.insert(0, event(500, 2, "new", "Today.mkv"));
    fixture.publish(feed);
    let state = fixture.open().await;
    for _ in 0..3 {
        if run_life_events_poll(&state).await.unwrap().last_event_id == 500 {
            break;
        }
    }
    assert_eq!(state.state_db.life_event_cursor().unwrap().0, 500);
    assert_eq!(state.state_db.list_life_events(500).unwrap().len(), 322);
    assert!(fixture.target("Today.strm").exists());
    assert!(!fixture.target("History.strm").exists());
    assert_eq!(state.action_hub.pending(50).unwrap().len(), 1);
}

#[tokio::test]
async fn inconsistent_folder_event_must_not_turn_a_cached_file_into_a_directory() {
    let fixture = Fixture::new();
    let state = fixture.open().await;
    state
        .state_db
        .save_life_event_cursor(100, now_ms())
        .unwrap();
    fixture.publish(vec![event(101, 2, "file", "Film.mkv")]);
    run_life_events_poll(&state).await.unwrap();
    let before = state.catalog_db.get_by_id("file").unwrap().unwrap();
    fixture.publish(vec![event(102, 20, "file", "Folder")]);
    assert!(
        !run_life_events_poll(&state)
            .await
            .unwrap()
            .triggered_strm_sync
    );
    assert_eq!(state.catalog_db.get_by_id("file").unwrap(), Some(before));
    assert!(fixture.target("Film.strm").exists());
}

#[tokio::test]
async fn truncated_feed_with_only_newer_entries_does_not_bypass_previous_window() {
    let fixture = Fixture::new();
    let state = fixture.open().await;
    state
        .state_db
        .save_life_event_cursor(100, now_ms())
        .unwrap();
    let mut feed: Vec<_> = (102..=421)
        .rev()
        .map(|i| json!({"id":i,"type":999}))
        .collect();
    feed.push(event(101, 2, "tail", "Tail.mkv"));
    fixture.publish(feed.clone());
    assert_eq!(
        run_life_events_poll(&state).await.unwrap().last_event_id,
        100
    );
    fixture.publish(vec![event(500, 2, "new", "New.mkv")]);
    let _ = run_life_events_poll(&state).await;
    assert_eq!(state.state_db.life_event_cursor().unwrap().0, 100);
    feed.insert(0, event(500, 2, "new", "New.mkv"));
    fixture.publish(feed);
    for _ in 0..4 {
        if run_life_events_poll(&state).await.unwrap().last_event_id == 500 {
            break;
        }
    }
    assert_eq!(state.state_db.life_event_cursor().unwrap().0, 500);
    assert!(fixture.target("Tail.strm").exists());
    assert!(fixture.target("New.strm").exists());
}
