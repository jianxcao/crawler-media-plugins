use crate::kv_update::{Kv, read, update};
use crate::logic::{
    KV_DATES_INDEX, KV_LAST_NOTIFY, LastNotifyState, SiteDailySnapshot, prune_dates, snap_key,
};
use alloc::{
    collections::BTreeMap,
    string::{String, ToString},
    vec::Vec,
};

type Snapshots = BTreeMap<String, SiteDailySnapshot>;

fn merge_sites(mut previous: Snapshots, changes: &Snapshots) -> Snapshots {
    for (id, delta) in changes {
        if let Some(current) = previous.get(id) {
            // A transient failure must not replace a valid reading. Among
            // comparable samples a delayed request must not roll back time.
            if (delta.error.is_some() && current.error.is_none())
                || (current.observed_at_ms > delta.observed_at_ms
                    && (current.error.is_none() || delta.error.is_some()))
            {
                continue;
            }
        }
        previous.insert(id.clone(), delta.clone());
    }
    previous
}

pub fn save_day<K: Kv>(
    kv: &K,
    today: &str,
    changes: &Snapshots,
    retain: usize,
) -> Result<Vec<String>, K::Error> {
    if !changes.is_empty() {
        update(kv, &snap_key(today), |old: Option<Snapshots>| {
            (merge_sites(old.unwrap_or_default(), changes), ())
        })?;
    }
    let (kept, removed) = update(kv, KV_DATES_INDEX, |old: Option<Vec<String>>| {
        let mut dates = old.unwrap_or_default();
        if !changes.is_empty() {
            dates.push(today.to_string());
        }
        prune_dates(dates, retain)
    })?;
    // Cleanup is based only on the winning index, and guarded against both a
    // concurrent re-addition and a changed snapshot.
    for old in removed {
        let key = snap_key(&old);
        if let Some(entry) = kv.get(&key)?
            && read::<Vec<String>, _>(kv, KV_DATES_INDEX)?
                .is_some_and(|dates| !dates.contains(&old))
        {
            kv.delete(&key, &entry.tag)?;
        }
    }
    Ok(kept)
}

pub fn save_notification<K: Kv>(
    kv: &K,
    delta: &LastNotifyState,
) -> Result<LastNotifyState, K::Error> {
    let (state, ()) = update(kv, KV_LAST_NOTIFY, |latest: Option<LastNotifyState>| {
        let newest = latest
            .filter(|s| s.sent_at_ms >= delta.sent_at_ms)
            .unwrap_or_else(|| delta.clone());
        (newest, ())
    })?;
    Ok(state)
}
