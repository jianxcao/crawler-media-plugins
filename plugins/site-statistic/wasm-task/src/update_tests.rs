use crate::{
    kv_update::{read, test_store::TestStore},
    logic::*,
    updates::*,
};
use std::collections::BTreeMap;

fn snapshot(id: &str, time: u64, amount: u64) -> (String, SiteDailySnapshot) {
    (
        id.into(),
        SiteDailySnapshot {
            site_id: id.into(),
            observed_at_ms: time,
            uploaded: Some(amount),
            ..Default::default()
        },
    )
}

#[test]
fn concurrent_first_write_keeps_both_sites_and_dates_and_latest_valid_sample() {
    let kv = TestStore::default();
    let day = "2026-12-21";
    let key = snap_key(day);
    let other = BTreeMap::from([snapshot("a", 20, 12), snapshot("b", 30, 4)]);
    kv.race(&key, &other);
    kv.race(KV_DATES_INDEX, &vec!["2026-12-20", "2026-12-22"]);
    let mut changes = BTreeMap::from([snapshot("a", 10, 3), snapshot("c", 20, 8)]);
    changes.insert(
        "b".into(),
        SiteDailySnapshot {
            error: Some("timeout".into()),
            observed_at_ms: 50,
            ..Default::default()
        },
    );
    let kept = save_day(&kv, day, &changes, 30).unwrap();
    assert_eq!(kept, ["2026-12-20", day, "2026-12-22"]);
    let result: BTreeMap<String, SiteDailySnapshot> = read(&kv, &key).unwrap().unwrap();
    assert_eq!(result.len(), 3);
    assert_eq!(result["a"].uploaded, Some(12));
    assert_eq!(result["b"].uploaded, Some(4));
    assert_eq!(result["c"].uploaded, Some(8));
}

#[test]
fn only_the_committed_date_window_is_pruned_and_notify_time_never_regresses() {
    let kv = TestStore::default();
    kv.seed(KV_DATES_INDEX, &["2026-12-20"]);
    kv.seed(
        &snap_key("2026-12-20"),
        &BTreeMap::from([snapshot("old", 5, 1)]),
    );
    kv.race(KV_DATES_INDEX, &["2026-12-20", "2026-12-22"]);
    let kept = save_day(
        &kv,
        "2026-12-21",
        &BTreeMap::from([snapshot("s", 12, 5)]),
        2,
    )
    .unwrap();
    assert_eq!(kept, ["2026-12-21", "2026-12-22"]);
    assert!(
        read::<serde_json::Value, _>(&kv, &snap_key("2026-12-20"))
            .unwrap()
            .is_none()
    );
    let latest = LastNotifyState {
        date: "2026-12-22".into(),
        notify_type: "all".into(),
        sent_at_ms: 200,
        fingerprint: "fresh".into(),
    };
    kv.race(KV_LAST_NOTIFY, &latest);
    let older = LastNotifyState {
        date: "2026-12-21".into(),
        sent_at_ms: 100,
        fingerprint: "old".into(),
        ..latest.clone()
    };
    assert_eq!(save_notification(&kv, &older).unwrap(), latest);
    assert_eq!(
        read::<LastNotifyState, _>(&kv, KV_LAST_NOTIFY).unwrap(),
        Some(latest)
    );
}

#[test]
fn conflict_exhaustion_or_invalid_history_is_reported_without_clobbering_the_index() {
    let mut kv = TestStore::default();
    kv.seed(KV_DATES_INDEX, &"damaged");
    assert_eq!(
        save_day(&kv, "2026-12-21", &BTreeMap::new(), 30),
        Err("invalid JSON")
    );
    assert_eq!(
        read::<String, _>(&kv, KV_DATES_INDEX).unwrap().unwrap(),
        "damaged"
    );
    for error in ["quota", "conflict"] {
        kv.blocked = Some(error);
        assert_eq!(
            save_day(
                &kv,
                "2026-12-21",
                &BTreeMap::from([snapshot("s", 12, 5)]),
                30
            ),
            Err(error)
        );
    }
}

#[test]
fn a_failed_refresh_cannot_discard_a_successful_bonus_only_observation() {
    let kv = TestStore::default();
    let day = "2026-12-22";
    let key = snap_key(day);
    let sample = SiteDailySnapshot {
        site_id: "a".into(),
        bonus: Some(12.5),
        observed_at_ms: 20,
        ..Default::default()
    };
    kv.race(&key, &BTreeMap::from([("a", sample.clone())]));
    let failure = SiteDailySnapshot {
        site_id: "a".into(),
        error: Some("timeout".into()),
        observed_at_ms: 30,
        ..Default::default()
    };
    save_day(&kv, day, &BTreeMap::from([("a".into(), failure)]), 30).unwrap();
    let result: BTreeMap<String, SiteDailySnapshot> = read(&kv, &key).unwrap().unwrap();
    assert_eq!(result["a"], sample);
}
