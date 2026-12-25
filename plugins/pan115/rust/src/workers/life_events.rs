//! 115 life-events polling worker keeping `pan115_catalog.db` (and optional `.strm` dir) in sync.

use std::time::Duration;

use serde::Serialize;

use super::bulk_strm::{BulkStrmRequest, run_bulk_strm};
use super::{AppState, now_ms};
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

    let mut catalog_changed = false;
    for item in &collected {
        match item.event_type {
            LIFE_EVENT_DELETE_FILE => {
                let _ = state.catalog_db.delete_by_id(&item.file_id);
                let _ = state.catalog_db.invalidate_dir(&item.parent_id);
                catalog_changed = true;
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
                catalog_changed = true;
            }
            _ => {}
        }
    }

    let mut triggered_strm_sync = false;
    if catalog_changed
        && !cfg.life_events.sync_cloud_dir.trim().is_empty()
        && !cfg.life_events.strm_output_dir.trim().is_empty()
    {
        triggered_strm_sync = true;
        let state_bg = state.clone();
        let req = BulkStrmRequest {
            mode: "db".into(),
            cloud_cid: "0".into(),
            cloud_dir: cfg.life_events.sync_cloud_dir.clone(),
            output_dir: cfg.life_events.strm_output_dir.clone(),
            library_id: (!cfg.life_events.sync_library_id.trim().is_empty())
                .then(|| cfg.life_events.sync_library_id.clone()),
            root_id: (!cfg.life_events.sync_root_id.trim().is_empty())
                .then(|| cfg.life_events.sync_root_id.clone()),
            prune_stale: false,
            jump_dirs: None,
            download_subtitles: None,
            skip_existing_strm: None,
        };
        tokio::spawn(async move {
            if let Err(err) = run_bulk_strm(state_bg, req).await {
                tracing::warn!(error = %err, "life-event triggered strm sync failed");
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
