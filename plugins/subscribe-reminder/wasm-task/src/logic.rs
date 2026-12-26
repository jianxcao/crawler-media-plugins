//! Pure `no_std + alloc` logic for `cm.subscribe-reminder` matching MoviePilot SubscribeReminder v2.0.0.

use alloc::collections::BTreeMap;
use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use serde::{Deserialize, Serialize};

pub const KV_SCHEDULE_CACHE: &str = "schedule_cache";
pub const KV_REMINDER_STATE: &str = "reminder_state";
pub const CACHE_TTL_MS: u64 = 3_600_000;
pub const NOTIFY_BATCH_SIZE: usize = 8;

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
pub struct PluginConfig {
    #[serde(default = "default_notify_hour")]
    pub notify_hour: u8,
    #[serde(default = "default_tz_offset")]
    pub timezone_offset_minutes: i32,
    #[serde(default = "default_subtypes")]
    pub subtypes: Vec<String>,
    #[serde(default)]
    pub include_paused: bool,
    #[serde(default = "default_upcoming_days")]
    pub upcoming_days: u32,
    #[serde(default = "default_true")]
    pub notify_enabled: bool,
}

fn default_notify_hour() -> u8 {
    9
}
fn default_tz_offset() -> i32 {
    480
}
fn default_subtypes() -> Vec<String> {
    alloc::vec!["tv".to_string(), "movie".to_string()]
}
fn default_upcoming_days() -> u32 {
    7
}
fn default_true() -> bool {
    true
}

impl Default for PluginConfig {
    fn default() -> Self {
        Self {
            notify_hour: default_notify_hour(),
            timezone_offset_minutes: default_tz_offset(),
            subtypes: default_subtypes(),
            include_paused: false,
            upcoming_days: default_upcoming_days(),
            notify_enabled: true,
        }
    }
}

pub fn parse_config(raw: &str) -> PluginConfig {
    let mut cfg: PluginConfig = serde_json::from_str(raw).unwrap_or_default();
    if cfg.notify_hour > 23 {
        cfg.notify_hour = 9;
    }
    cfg.timezone_offset_minutes = cfg.timezone_offset_minutes.clamp(-720, 840);
    cfg.upcoming_days = cfg.upcoming_days.clamp(1, 14);
    cfg.subtypes = cfg
        .subtypes
        .into_iter()
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| s == "tv" || s == "movie")
        .collect();
    if cfg.subtypes.is_empty() {
        cfg.subtypes = default_subtypes();
    }
    cfg
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct TaskPayload {
    #[serde(default)]
    pub force: bool,
    #[serde(default)]
    pub send_notify: Option<bool>,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
pub struct ReminderState {
    pub last_notified_date: Option<String>,
    pub last_notify_count: usize,
    pub last_run_ms: u64,
    pub last_error_count: usize,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
pub struct TvUpdateItem {
    pub media_id: String,
    pub subscribe_id: String,
    pub title: String,
    pub year: Option<u32>,
    pub season: u32,
    pub episode_numbers: Vec<u32>,
    pub episode_label: String,
    pub episode_names: Vec<String>,
    pub air_date: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
pub struct MovieUpdateItem {
    pub media_id: String,
    pub subscribe_id: String,
    pub title: String,
    pub year: Option<u32>,
    pub release_date: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
pub struct UpcomingItem {
    pub date: String,
    pub kind: String,
    pub media_id: String,
    pub subscribe_id: String,
    pub title: String,
    pub year: Option<u32>,
    pub label: String,
    pub detail: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
pub struct ScheduleCache {
    pub today: String,
    pub updated_at_ms: u64,
    pub today_tv: Vec<TvUpdateItem>,
    pub today_movie: Vec<MovieUpdateItem>,
    pub upcoming: Vec<UpcomingItem>,
    pub error_count: usize,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct NotifyResult {
    pub sent: bool,
    pub batch_count: usize,
    pub reason: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct SummaryResponse {
    pub today: String,
    pub updated_at_ms: u64,
    pub notify_hour: u8,
    pub notify_enabled: bool,
    pub upcoming_days: u32,
    pub today_tv: Vec<TvUpdateItem>,
    pub today_movie: Vec<MovieUpdateItem>,
    pub upcoming: Vec<UpcomingItem>,
    pub last_notified_date: Option<String>,
    pub last_notify_count: usize,
    pub last_run_ms: u64,
    pub error_count: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub notify_result: Option<NotifyResult>,
}

#[derive(Clone, Debug)]
pub struct SubRow {
    pub id: String,
    pub media_id: String,
    pub title: String,
    pub kind: String,
    pub year: Option<u32>,
    pub tmdb_id: Option<String>,
    pub season: Option<u32>,
    pub episode_from: Option<u32>,
    pub episode_to: Option<u32>,
    pub tracking_state: String,
}

#[derive(Clone, Debug)]
pub struct EpRow {
    pub episode_number: u32,
    pub air_date: Option<String>,
    pub name: Option<String>,
}

pub fn days_from_civil(year: i32, month: u32, day: u32) -> i64 {
    let y = i64::from(year) - if month <= 2 { 1 } else { 0 };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = (y - era * 400) as u64;
    let m = u64::from(month);
    let d = u64::from(day);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe as i64 - 719_468
}

pub fn civil_from_days(days: i64) -> (i32, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = (y + if m <= 2 { 1 } else { 0 }) as i32;
    (year, m as u32, d as u32)
}

pub fn local_date_and_hour(epoch_ms: u64, tz_offset_minutes: i32) -> (String, u8) {
    let secs = (epoch_ms / 1000) as i64 + i64::from(tz_offset_minutes) * 60;
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let hour = (rem / 3_600) as u8;
    let (y, m, d) = civil_from_days(days);
    (format!("{y:04}-{m:02}-{d:02}"), hour)
}

pub fn parse_date_days(date: &str) -> Option<i64> {
    let date = date.split('T').next()?.trim();
    let mut parts = date.split('-');
    let y: i32 = parts.next()?.parse().ok()?;
    let m: u32 = parts.next()?.parse().ok()?;
    let d: u32 = parts.next()?.parse().ok()?;
    if parts.next().is_some() || !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    let days = days_from_civil(y, m, d);
    if civil_from_days(days) != (y, m, d) {
        return None;
    }
    Some(days)
}

pub fn normalize_date(raw: &str) -> Option<String> {
    let s = raw.split('T').next()?.trim();
    let _ = parse_date_days(s)?;
    Some(s.to_string())
}

pub fn display_title(title: &str, year: Option<u32>) -> String {
    match year {
        Some(y) => format!("{title} ({y})"),
        None => title.to_string(),
    }
}

pub fn format_episode_label(season: u32, episodes: &[u32]) -> String {
    let mut sorted = episodes.to_vec();
    sorted.sort_unstable();
    sorted.dedup();
    if sorted.is_empty() {
        return format!("S{season:02}");
    }
    if sorted.len() == 1 {
        return format!("S{season:02}E{:02}", sorted[0]);
    }
    let contiguous = sorted.windows(2).all(|w| w[1] == w[0] + 1);
    if contiguous {
        format!(
            "S{season:02}E{:02}-E{:02}",
            sorted[0],
            sorted[sorted.len() - 1]
        )
    } else {
        let mut parts = Vec::with_capacity(sorted.len());
        parts.push(format!("S{season:02}E{:02}", sorted[0]));
        for ep in &sorted[1..] {
            parts.push(format!("E{ep:02}"));
        }
        parts.join(", ")
    }
}

pub fn should_refresh_and_notify(
    cfg: &PluginConfig,
    payload: &TaskPayload,
    today: &str,
    local_hour: u8,
    now_ms: u64,
    cache: Option<&ScheduleCache>,
    state: Option<&ReminderState>,
) -> (bool, bool) {
    let notify_due = cfg.notify_enabled
        && local_hour >= cfg.notify_hour
        && state.and_then(|s| s.last_notified_date.as_deref()) != Some(today);
    if payload.force {
        let send = payload.send_notify.unwrap_or(cfg.notify_enabled);
        return (true, send);
    }
    let cache_stale = match cache {
        None => true,
        Some(c) => c.today != today || now_ms.saturating_sub(c.updated_at_ms) >= CACHE_TTL_MS,
    };
    let send = payload.send_notify.unwrap_or(notify_due);
    (cache_stale || notify_due || send, send)
}

pub fn collect_schedule(
    today: &str,
    now_ms: u64,
    cfg: &PluginConfig,
    subs: &[SubRow],
    episodes_map: &BTreeMap<(String, u32), Vec<EpRow>>,
    releases_map: &BTreeMap<String, Option<String>>,
    error_count: usize,
) -> ScheduleCache {
    let Some(today_days) = parse_date_days(today) else {
        return ScheduleCache {
            today: today.to_string(),
            updated_at_ms: now_ms,
            error_count,
            ..Default::default()
        };
    };
    let max_days = today_days + i64::from(cfg.upcoming_days);
    let allow_tv = cfg.subtypes.iter().any(|s| s == "tv");
    let allow_movie = cfg.subtypes.iter().any(|s| s == "movie");

    let mut today_tv = Vec::new();
    let mut today_movie = Vec::new();
    let mut upcoming = Vec::new();
    let mut seen_tv = Vec::<(String, u32)>::new();
    let mut seen_movie = Vec::<String>::new();

    for sub in subs {
        if !cfg.include_paused && sub.tracking_state != "active" {
            continue;
        }
        let Some(tmdb_id) = sub.tmdb_id.as_deref().map(str::trim).filter(|s| !s.is_empty()) else {
            continue;
        };
        if sub.kind == "tv" && allow_tv {
            let Some(season) = sub.season else {
                continue;
            };
            let dedupe_key = (sub.media_id.clone(), season);
            if seen_tv.contains(&dedupe_key) {
                continue;
            }
            seen_tv.push(dedupe_key);
            let Some(eps) = episodes_map.get(&(tmdb_id.to_string(), season)) else {
                continue;
            };
            let mut by_day: BTreeMap<String, Vec<&EpRow>> = BTreeMap::new();
            for ep in eps {
                if let Some(from) = sub.episode_from
                    && ep.episode_number < from
                {
                    continue;
                }
                if let Some(to) = sub.episode_to
                    && ep.episode_number > to
                {
                    continue;
                }
                let Some(air_raw) = ep.air_date.as_deref() else {
                    continue;
                };
                let Some(air_day) = normalize_date(air_raw) else {
                    continue;
                };
                let Some(day_num) = parse_date_days(&air_day) else {
                    continue;
                };
                if day_num >= today_days && day_num <= max_days {
                    by_day.entry(air_day).or_default().push(ep);
                }
            }
            for (day, list) in by_day {
                let nums: Vec<u32> = list.iter().map(|e| e.episode_number).collect();
                let names: Vec<String> = list.iter().filter_map(|e| e.name.clone()).collect();
                let label = format_episode_label(season, &nums);
                if day == today {
                    today_tv.push(TvUpdateItem {
                        media_id: sub.media_id.clone(),
                        subscribe_id: sub.id.clone(),
                        title: sub.title.clone(),
                        year: sub.year,
                        season,
                        episode_numbers: nums,
                        episode_label: label,
                        episode_names: names,
                        air_date: day,
                    });
                } else {
                    upcoming.push(UpcomingItem {
                        date: day,
                        kind: "tv".to_string(),
                        media_id: sub.media_id.clone(),
                        subscribe_id: sub.id.clone(),
                        title: sub.title.clone(),
                        year: sub.year,
                        label,
                        detail: names.join(" / "),
                    });
                }
            }
        } else if sub.kind == "movie" && allow_movie {
            if seen_movie.contains(&sub.media_id) {
                continue;
            }
            seen_movie.push(sub.media_id.clone());
            let Some(Some(rel_raw)) = releases_map.get(tmdb_id) else {
                continue;
            };
            let Some(rel_day) = normalize_date(rel_raw) else {
                continue;
            };
            let Some(day_num) = parse_date_days(&rel_day) else {
                continue;
            };
            if day_num == today_days {
                today_movie.push(MovieUpdateItem {
                    media_id: sub.media_id.clone(),
                    subscribe_id: sub.id.clone(),
                    title: sub.title.clone(),
                    year: sub.year,
                    release_date: rel_day,
                });
            } else if day_num > today_days && day_num <= max_days {
                upcoming.push(UpcomingItem {
                    date: rel_day,
                    kind: "movie".to_string(),
                    media_id: sub.media_id.clone(),
                    subscribe_id: sub.id.clone(),
                    title: sub.title.clone(),
                    year: sub.year,
                    label: "上映".to_string(),
                    detail: String::new(),
                });
            }
        }
    }

    today_tv.sort_by(|a, b| a.title.cmp(&b.title).then_with(|| a.season.cmp(&b.season)));
    today_movie.sort_by(|a, b| a.title.cmp(&b.title));
    upcoming.sort_by(|a, b| a.date.cmp(&b.date).then_with(|| a.title.cmp(&b.title)));

    ScheduleCache {
        today: today.to_string(),
        updated_at_ms: now_ms,
        today_tv,
        today_movie,
        upcoming,
        error_count,
    }
}

pub fn build_tv_notification_batches(items: &[TvUpdateItem]) -> Vec<(String, String)> {
    items
        .chunks(NOTIFY_BATCH_SIZE)
        .map(|chunk| {
            let mut body = String::new();
            for item in chunk {
                body.push_str(&format!(
                    "📺 {} {}\n",
                    display_title(&item.title, item.year),
                    item.episode_label
                ));
            }
            ("电视剧更新".to_string(), body.trim_end().to_string())
        })
        .collect()
}

pub fn build_movie_notification_batches(items: &[MovieUpdateItem]) -> Vec<(String, String)> {
    items
        .chunks(NOTIFY_BATCH_SIZE)
        .map(|chunk| {
            let mut body = String::new();
            for item in chunk {
                body.push_str(&format!(
                    "🎬 {}\n",
                    display_title(&item.title, item.year)
                ));
            }
            ("电影更新".to_string(), body.trim_end().to_string())
        })
        .collect()
}

pub fn build_summary_response(
    today: &str,
    cfg: &PluginConfig,
    cache: Option<&ScheduleCache>,
    state: Option<&ReminderState>,
) -> SummaryResponse {
    SummaryResponse {
        today: today.to_string(),
        updated_at_ms: cache.map_or(0, |c| c.updated_at_ms),
        notify_hour: cfg.notify_hour,
        notify_enabled: cfg.notify_enabled,
        upcoming_days: cfg.upcoming_days,
        today_tv: cache.map(|c| c.today_tv.clone()).unwrap_or_default(),
        today_movie: cache.map(|c| c.today_movie.clone()).unwrap_or_default(),
        upcoming: cache.map(|c| c.upcoming.clone()).unwrap_or_default(),
        last_notified_date: state.and_then(|s| s.last_notified_date.clone()),
        last_notify_count: state.map_or(0, |s| s.last_notify_count),
        last_run_ms: state.map_or(0, |s| s.last_run_ms),
        error_count: cache.map_or(0, |c| c.error_count),
        notify_result: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn episode_label_formats_single_contiguous_and_disjoint() {
        assert_eq!(format_episode_label(1, &[5]), "S01E05");
        assert_eq!(format_episode_label(2, &[6, 5]), "S02E05-E06");
        assert_eq!(format_episode_label(1, &[5, 7]), "S01E05, E07");
    }

    #[test]
    fn collect_schedule_and_batches_filter_today_and_upcoming() {
        let cfg = PluginConfig::default();
        let subs = alloc::vec![
            SubRow {
                id: "s1".into(),
                media_id: "m1".into(),
                title: "绝命毒师".into(),
                kind: "tv".into(),
                year: Some(2008),
                tmdb_id: Some("1396".into()),
                season: Some(1),
                episode_from: Some(1),
                episode_to: Some(7),
                tracking_state: "active".into(),
            },
            SubRow {
                id: "s2".into(),
                media_id: "m2".into(),
                title: "沙丘".into(),
                kind: "movie".into(),
                year: Some(2026),
                tmdb_id: Some("438631".into()),
                season: None,
                episode_from: None,
                episode_to: None,
                tracking_state: "active".into(),
            },
        ];
        let mut episodes = BTreeMap::new();
        episodes.insert(
            ("1396".into(), 1),
            alloc::vec![
                EpRow { episode_number: 5, air_date: Some("2026-12-25".into()), name: Some("EP5".into()) },
                EpRow { episode_number: 6, air_date: Some("2026-12-25".into()), name: Some("EP6".into()) },
                EpRow { episode_number: 7, air_date: Some("2026-12-27".into()), name: Some("EP7".into()) },
            ],
        );
        let mut releases = BTreeMap::new();
        releases.insert("438631".into(), Some("2026-12-25T00:00:00Z".into()));

        let cache = collect_schedule("2026-12-25", 1000, &cfg, &subs, &episodes, &releases, 0);
        assert_eq!(cache.today_tv.len(), 1);
        assert_eq!(cache.today_tv[0].episode_label, "S01E05-E06");
        assert_eq!(cache.today_movie.len(), 1);
        assert_eq!(cache.upcoming.len(), 1);
        assert_eq!(cache.upcoming[0].date, "2026-12-27");

        let tv_batches = build_tv_notification_batches(&cache.today_tv);
        assert_eq!(tv_batches.len(), 1);
        assert_eq!(tv_batches[0].0, "电视剧更新");
        assert!(tv_batches[0].1.contains("绝命毒师 (2008) S01E05-E06"));

        let mv_batches = build_movie_notification_batches(&cache.today_movie);
        assert_eq!(mv_batches.len(), 1);
        assert_eq!(mv_batches[0].0, "电影更新");
        assert!(mv_batches[0].1.contains("沙丘 (2026)"));
    }

    #[test]
    fn notification_batches_split_at_eight_items() {
        let items: Vec<TvUpdateItem> = (0..10)
            .map(|i| TvUpdateItem {
                media_id: format!("m{i}"),
                subscribe_id: format!("s{i}"),
                title: format!("剧{i}"),
                year: None,
                season: 1,
                episode_numbers: alloc::vec![1],
                episode_label: "S01E01".into(),
                episode_names: alloc::vec![],
                air_date: "2026-12-25".into(),
            })
            .collect();
        let batches = build_tv_notification_batches(&items);
        assert_eq!(batches.len(), 2);
        assert_eq!(batches[0].1.lines().count(), 8);
        assert_eq!(batches[1].1.lines().count(), 2);
    }
}
