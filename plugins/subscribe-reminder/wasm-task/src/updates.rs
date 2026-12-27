use crate::kv_update::{Kv, update};
use crate::logic::{
    KV_REMINDER_STATE, KV_SCHEDULE_CACHE, ReminderState, ScheduleCache, format_episode_label,
};
use alloc::string::ToString;

/// A refresh updates only run metadata. An older or refresh-only invocation
/// cannot roll back a concurrently delivered notification.
pub fn save_reminder<K: Kv>(
    kv: &K,
    run_ms: u64,
    errors: usize,
    notification: Option<(&str, usize)>,
) -> Result<ReminderState, K::Error> {
    let (value, ()) = update(kv, KV_REMINDER_STATE, |old: Option<ReminderState>| {
        let mut state = old.unwrap_or(ReminderState {
            last_notified_date: None,
            last_notify_count: 0,
            last_run_ms: 0,
            last_error_count: 0,
        });
        if let Some((date, count)) = notification {
            match state.last_notified_date.as_deref() {
                Some(last) if last > date => {}
                Some(last) if last == date => {
                    state.last_notify_count = state.last_notify_count.max(count)
                }
                _ => {
                    state.last_notified_date = Some(date.to_string());
                    state.last_notify_count = count;
                }
            }
        }
        if run_ms >= state.last_run_ms {
            state.last_run_ms = run_ms;
            state.last_error_count = errors;
        }
        (state, ())
    })?;
    Ok(value)
}

fn merge_same_day(mut cache: ScheduleCache, other: &ScheduleCache) -> ScheduleCache {
    for entry in &other.today_tv {
        if let Some(tv) = cache
            .today_tv
            .iter_mut()
            .find(|t| t.media_id == entry.media_id && t.season == entry.season)
        {
            tv.episode_numbers.extend_from_slice(&entry.episode_numbers);
            tv.episode_numbers.sort_unstable();
            tv.episode_numbers.dedup();
            tv.episode_label = format_episode_label(tv.season, &tv.episode_numbers);
            for name in &entry.episode_names {
                if !tv.episode_names.contains(name) {
                    tv.episode_names.push(name.clone());
                }
            }
        } else {
            cache.today_tv.push(entry.clone());
        }
    }
    for entry in &other.today_movie {
        if !cache
            .today_movie
            .iter()
            .any(|m| m.media_id == entry.media_id)
        {
            cache.today_movie.push(entry.clone());
        }
    }
    for entry in &other.upcoming {
        if !cache
            .upcoming
            .iter()
            .any(|i| i.date == entry.date && i.media_id == entry.media_id && i.label == entry.label)
        {
            cache.upcoming.push(entry.clone());
        }
    }
    cache.upcoming.sort_by(|a, b| a.date.cmp(&b.date));
    cache
}

/// Successful, newer full refreshes remove obsolete entries. A time tie or
/// partial refresh retains independent results for the same scheduled day.
pub fn save_cache<K: Kv>(kv: &K, delta: &ScheduleCache) -> Result<ScheduleCache, K::Error> {
    let (value, ()) = update(kv, KV_SCHEDULE_CACHE, |old: Option<ScheduleCache>| {
        let next = match old {
            Some(old)
                if old.today == delta.today
                    && old.updated_at_ms > delta.updated_at_ms
                    && old.error_count > 0 =>
            {
                merge_same_day(old, delta)
            }
            Some(old)
                if old.updated_at_ms > delta.updated_at_ms
                    || (old.updated_at_ms == delta.updated_at_ms && old.today > delta.today) =>
            {
                old
            }
            Some(old)
                if old.today == delta.today
                    && (old.updated_at_ms == delta.updated_at_ms || delta.error_count > 0) =>
            {
                merge_same_day(delta.clone(), &old)
            }
            _ => delta.clone(),
        };
        (next, ())
    })?;
    Ok(value)
}
