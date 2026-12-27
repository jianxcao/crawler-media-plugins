use crate::{
    kv_update::{read, test_store::TestStore},
    logic::*,
    updates::*,
};

#[test]
fn refresh_does_not_erase_a_concurrent_reminder_or_revive_an_older_date() {
    let kv = TestStore::default();
    let observed = ReminderState {
        last_notified_date: Some("2026-12-22".into()),
        last_notify_count: 3,
        last_run_ms: 100,
        last_error_count: 2,
    };
    kv.race(KV_REMINDER_STATE, &observed);
    let merged = save_reminder(&kv, 200, 1, None).unwrap();
    assert_eq!(
        merged,
        ReminderState {
            last_run_ms: 200,
            last_error_count: 1,
            ..observed
        }
    );
    assert_eq!(
        save_reminder(&kv, 150, 5, Some(("2026-12-20", 9))).unwrap(),
        merged
    );
    assert_eq!(
        read::<ReminderState, _>(&kv, KV_REMINDER_STATE).unwrap(),
        Some(merged)
    );
    let next = save_reminder(&kv, 160, 4, Some(("2026-12-23", 0))).unwrap();
    assert_eq!(next.last_notified_date.as_deref(), Some("2026-12-23"));
    assert_eq!((next.last_run_ms, next.last_notify_count), (200, 0));
}

#[test]
fn stale_cache_response_does_not_replace_a_new_day_or_drop_concurrent_updates() {
    let kv = TestStore::default();
    let movie = |id: &str| MovieUpdateItem {
        media_id: id.into(),
        subscribe_id: id.into(),
        title: id.into(),
        year: None,
        release_date: "2026-12-22".into(),
    };
    let fresh = ScheduleCache {
        today: "2026-12-22".into(),
        updated_at_ms: 200,
        today_movie: vec![movie("B")],
        ..Default::default()
    };
    let stale = ScheduleCache {
        today: "2026-12-21".into(),
        updated_at_ms: 100,
        ..Default::default()
    };
    kv.race(KV_SCHEDULE_CACHE, &fresh);
    assert_eq!(save_cache(&kv, &stale).unwrap(), fresh);
    let same = ScheduleCache {
        today_movie: vec![movie("A")],
        ..fresh.clone()
    };
    let merged = save_cache(&kv, &same).unwrap();
    assert_eq!(merged.today_movie.len(), 2);
    assert!(merged.today_movie.contains(&movie("A")) && merged.today_movie.contains(&movie("B")));
    let next = ScheduleCache {
        updated_at_ms: 300,
        today_movie: vec![],
        ..fresh
    };
    assert_eq!(
        save_cache(&kv, &next).unwrap(),
        next,
        "a complete newer refresh can remove obsolete entries"
    );
}

#[test]
fn no_blind_fallback_after_a_conflict_or_damaged_value() {
    let mut kv = TestStore::default();
    kv.seed(KV_REMINDER_STATE, &false);
    assert_eq!(save_reminder(&kv, 100, 0, None), Err("invalid JSON"));
    assert_eq!(
        read::<bool, _>(&kv, KV_REMINDER_STATE).unwrap(),
        Some(false)
    );
    for error in ["quota", "conflict"] {
        kv.blocked = Some(error);
        assert_eq!(save_cache(&kv, &ScheduleCache::default()), Err(error));
    }
}

#[test]
fn two_partial_same_day_refreshes_keep_both_results_even_when_the_older_finishes_last() {
    let kv = TestStore::default();
    let partial = |id: &str, updated_at_ms| ScheduleCache {
        today: "2026-12-22".into(),
        error_count: 1,
        updated_at_ms,
        today_movie: vec![MovieUpdateItem {
            media_id: id.into(),
            subscribe_id: id.into(),
            title: id.into(),
            year: None,
            release_date: "2026-12-22".into(),
        }],
        ..Default::default()
    };
    kv.race(KV_SCHEDULE_CACHE, &partial("A", 200));
    let result = save_cache(&kv, &partial("B", 100)).unwrap();
    assert_eq!(result.updated_at_ms, 200);
    assert_eq!(result.today_movie.len(), 2);
    assert!(result.today_movie.iter().any(|m| m.media_id == "A"));
    assert!(result.today_movie.iter().any(|m| m.media_id == "B"));
}
