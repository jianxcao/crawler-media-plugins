//! Gather each observation once. CAS retries only merge the collected values.
use crate::guest::wit_bindings::crawler::plugin::{
    log, site,
    types::{ApiError, PageRequest},
};
use crate::logic::SiteDailySnapshot;
use alloc::{
    collections::BTreeMap,
    string::{String, ToString},
    vec::Vec,
};

pub fn list_enabled_sites() -> Result<Vec<(String, String, String)>, ApiError> {
    let mut cursor: Option<String> = None;
    let mut out = Vec::new();
    for _ in 0..50 {
        let page = site::list(&PageRequest { cursor, limit: 100 })?;
        for item in page.items {
            if item.enabled {
                out.push((item.id, item.handle, item.name));
            }
        }
        match page.next_cursor {
            Some(next) if !next.is_empty() => cursor = Some(next),
            _ => break,
        }
    }
    Ok(out)
}

pub fn observe(
    targets: &[(String, String, String)],
    today: &str,
    now_ms: u64,
    force: bool,
) -> BTreeMap<String, SiteDailySnapshot> {
    let mut changes = BTreeMap::new();
    for (id, handle, name) in targets {
        let identity = SiteDailySnapshot {
            site_id: id.clone(),
            name: name.clone(),
            updated_day: today.to_string(),
            observed_at_ms: now_ms,
            ..Default::default()
        };
        let sample = match site::stats_detail(handle, force) {
            Ok(stats) => SiteDailySnapshot {
                uploaded: stats.uploaded,
                downloaded: stats.downloaded,
                ratio: stats.ratio,
                bonus: stats.bonus,
                seeding: stats.seeding,
                seeding_size: stats.seeding_size,
                username: stats.username,
                user_level: stats.user_level,
                ..identity
            },
            Err(err) => {
                let _ = log::write(
                    log::Level::Warn,
                    "site stats_detail failed",
                    &[
                        ("site_id".to_string(), id.clone()),
                        ("error".to_string(), err.message.clone()),
                    ],
                );
                SiteDailySnapshot {
                    error: Some(err.message),
                    ..identity
                }
            }
        };
        changes.insert(id.clone(), sample);
    }
    changes
}
