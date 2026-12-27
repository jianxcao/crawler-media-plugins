//! Shared task and endpoint collection. This runs outside the KV retry loop.
use crate::guest::wit_bindings::crawler::plugin::{
    catalog, log, subscribe,
    types::{ApiError, PageRequest},
};
use crate::logic::{EpRow, PluginConfig, ScheduleCache, SubRow, collect_schedule};
use alloc::{
    collections::BTreeMap,
    string::{String, ToString},
    vec::Vec,
};

fn list_all_subscribes() -> Result<Vec<SubRow>, ApiError> {
    let mut cursor: Option<String> = None;
    let mut out = Vec::new();
    for _ in 0..50 {
        let page = subscribe::list_details(&PageRequest { cursor, limit: 100 })?;
        for item in page.items {
            out.push(SubRow {
                id: item.id,
                media_id: item.media_id,
                title: item.title,
                kind: item.kind,
                year: item.year,
                tmdb_id: item.tmdb_id,
                season: item.season,
                episode_from: item.episode_from,
                episode_to: item.episode_to,
                tracking_state: item.tracking_state,
            });
        }
        match page.next_cursor {
            Some(next) if !next.is_empty() => cursor = Some(next),
            _ => break,
        }
    }
    Ok(out)
}

pub fn schedule(cfg: &PluginConfig, today: &str, now_ms: u64) -> Result<ScheduleCache, ApiError> {
    let subs = list_all_subscribes()?;
    let mut episodes_map: BTreeMap<(String, u32), Vec<EpRow>> = BTreeMap::new();
    let mut releases_map: BTreeMap<String, Option<String>> = BTreeMap::new();
    let mut error_count = 0usize;

    for sub in &subs {
        if !cfg.include_paused && sub.tracking_state != "active" {
            continue;
        }
        let Some(tmdb_id) = sub
            .tmdb_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        if sub.kind == "tv" && cfg.subtypes.iter().any(|s| s == "tv") {
            if let Some(season) = sub.season {
                let key = (tmdb_id.to_string(), season);
                if let alloc::collections::btree_map::Entry::Vacant(entry) = episodes_map.entry(key)
                {
                    match catalog::season_episodes(tmdb_id, season) {
                        Ok(eps) => {
                            entry.insert(
                                eps.into_iter()
                                    .map(|e| EpRow {
                                        episode_number: e.episode_number,
                                        air_date: e.air_date,
                                        name: e.name,
                                    })
                                    .collect(),
                            );
                        }
                        Err(err) => {
                            error_count += 1;
                            let _ = log::write(
                                log::Level::Warn,
                                "catalog season_episodes failed",
                                &[
                                    ("tmdb_id".to_string(), tmdb_id.to_string()),
                                    ("error".to_string(), err.message),
                                ],
                            );
                        }
                    }
                }
            }
        } else if sub.kind == "movie"
            && cfg.subtypes.iter().any(|s| s == "movie")
            && !releases_map.contains_key(tmdb_id)
        {
            match catalog::movie_release(tmdb_id) {
                Ok(rel) => {
                    releases_map.insert(tmdb_id.to_string(), rel);
                }
                Err(err) => {
                    error_count += 1;
                    let _ = log::write(
                        log::Level::Warn,
                        "catalog movie_release failed",
                        &[
                            ("tmdb_id".to_string(), tmdb_id.to_string()),
                            ("error".to_string(), err.message),
                        ],
                    );
                }
            }
        }
    }

    let cache = collect_schedule(
        today,
        now_ms,
        cfg,
        &subs,
        &episodes_map,
        &releases_map,
        error_count,
    );
    Ok(cache)
}
