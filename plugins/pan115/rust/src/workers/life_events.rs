//! 115 life-events polling worker keeping `pan115_catalog.db` (and optional `.strm` dir) in sync.

use std::collections::HashSet;
use std::time::Duration;

use serde::Serialize;

use super::bulk_strm::run_strm_mapping;
use super::{AppState, now_ms};
use crate::config::cloud_path_in_dir;
use crate::driver::cookie::life_events::{
    LIFE_EVENT_COPY_FILE, LIFE_EVENT_DELETE_FILE, LIFE_EVENT_FILE_RENAME, LIFE_EVENT_FOLDER_RENAME,
    LIFE_EVENT_MOVE_FILE, LIFE_EVENT_RECEIVE_FILES, LIFE_EVENT_UPLOAD_FILE,
};
use crate::store::{CloudEntry, LifeEventItem};

const MAX_PAGES_PER_POLL: usize = 5;
const PAGE_LIMIT: usize = 64;

#[derive(Clone, Debug, Serialize)]
pub struct LifeEventsPollSummary {
    pub fetched: usize,
    pub inserted: usize,
    pub last_event_id: i64,
    pub triggered_strm_sync: bool,
}

pub async fn run_life_events_poll(state: &AppState) -> Result<LifeEventsPollSummary, String> {
    let cfg = state.config.read().await.clone();
    let app = cfg.life_events.app.clone();
    let (mut cursor, _) = state
        .state_db
        .life_event_cursor()
        .map_err(|e| format!("failed to read life event cursor: {e}"))?;
    let initial_cursor = cursor;
    let mut offset = 0usize;
    let mut collected = Vec::new();
    let mut max_seen = cursor;
    let now = now_ms();

    for _ in 0..MAX_PAGES_PER_POLL {
        let page = state
            .driver
            .fetch_life_event_page(&app, PAGE_LIMIT, offset)
            .await
            .map_err(|e| format!("fetch life events failed: {e}"))?;
        if page.events.is_empty() {
            break;
        }
        let mut hit_seen = false;
        for ev in page.events {
            if ev.id <= initial_cursor {
                hit_seen = true;
                continue;
            }
            if ev.id > max_seen {
                max_seen = ev.id;
            }
            collected.push(LifeEventItem {
                event_id: ev.id,
                event_type: ev.event_type,
                file_id: ev.file_id,
                parent_id: ev.parent_id,
                file_name: ev.file_name,
                pick_code: ev.pick_code,
                update_time: ev.update_time,
                raw_date: ev.date,
                synced_at: now,
            });
        }
        if hit_seen || !page.has_more {
            break;
        }
        offset = page.next_offset;
    }

    let inserted = state
        .state_db
        .insert_life_events(&collected)
        .map_err(|e| format!("insert life events failed: {e}"))?;
    cursor = max_seen;
    state
        .state_db
        .save_life_event_cursor(cursor, now)
        .map_err(|e| format!("save life event cursor failed: {e}"))?;

    let mut changed_paths = Vec::new();
    for item in &collected {
        match item.event_type {
            LIFE_EVENT_DELETE_FILE => {
                if let Ok(Some(existing)) = state.catalog_db.get_by_id(&item.file_id) {
                    changed_paths.push(existing.path);
                }
                let _ = state.catalog_db.delete_by_id(&item.file_id);
                let _ = state.catalog_db.invalidate_dir(&item.parent_id);
            }
            LIFE_EVENT_UPLOAD_FILE
            | LIFE_EVENT_RECEIVE_FILES
            | LIFE_EVENT_COPY_FILE
            | LIFE_EVENT_MOVE_FILE
            | LIFE_EVENT_FILE_RENAME
            | LIFE_EVENT_FOLDER_RENAME => {
                let parent_path = state
                    .catalog_db
                    .get_by_id(&item.parent_id)
                    .ok()
                    .flatten()
                    .map(|p| p.path)
                    .unwrap_or_default();
                let full_path = if parent_path.is_empty() || parent_path == "/" {
                    format!("/{}", item.file_name)
                } else {
                    format!("{}/{}", parent_path.trim_end_matches('/'), item.file_name)
                };
                changed_paths.push(full_path.clone());
                let is_dir = item.event_type == LIFE_EVENT_FOLDER_RENAME;
                let existing_size = state
                    .catalog_db
                    .get_by_id(&item.file_id)
                    .ok()
                    .flatten()
                    .map(|e| e.size)
                    .unwrap_or(0);
                let _ = state.catalog_db.upsert_batch(&[CloudEntry {
                    file_id: item.file_id.clone(),
                    parent_id: item.parent_id.clone(),
                    name: item.file_name.clone(),
                    path: full_path,
                    is_dir,
                    size: existing_size,
                    sha1: String::new(),
                    pick_code: item.pick_code.clone(),
                    updated_at: item.update_time,
                }]);
                let _ = state.catalog_db.invalidate_dir(&item.parent_id);
            }
            _ => {}
        }
    }

    let mut triggered_rule_ids = HashSet::new();
    for changed in &changed_paths {
        if let Some(best) = cfg
            .strm_mappings
            .iter()
            .filter(|r| r.enabled && r.life_event_sync && cloud_path_in_dir(changed, &r.cloud_dir))
            .max_by_key(|r| r.cloud_dir.trim_matches('/').len())
        {
            triggered_rule_ids.insert(best.id.clone());
        }
    }
    let triggered_strm_sync = !triggered_rule_ids.is_empty();
    for rule in cfg
        .strm_mappings
        .into_iter()
        .filter(|r| triggered_rule_ids.contains(&r.id))
    {
        let state_bg = state.clone();
        let rule_id = rule.id.clone();
        tokio::spawn(async move {
            if let Err(err) = run_strm_mapping(state_bg, rule, Some("db".into())).await {
                tracing::warn!(rule_id = %rule_id, error = %err, "life-event triggered strm mapping failed");
            }
        });
    }

    Ok(LifeEventsPollSummary {
        fetched: collected.len(),
        inserted,
        last_event_id: cursor,
        triggered_strm_sync,
    })
}

pub fn spawn_life_events_poller(state: AppState) {
    tokio::spawn(async move {
        loop {
            let cfg = state.config.read().await.clone();
            let interval = cfg.life_events.poll_interval_secs.max(30);
            tokio::time::sleep(Duration::from_secs(interval)).await;
            if !cfg.life_events.enabled {
                continue;
            }
            if !state.driver.capabilities().await.can_life_events {
                continue;
            }
            if let Err(err) = run_life_events_poll(&state).await {
                tracing::warn!(error = %err, "periodic life events poll failed");
            }
        }
    });
}
