//! A new head must never hide the tail of the window currently being received.
//! Read overlapping pages using the previous last ID as the continuity check.

use std::collections::HashSet;

use super::{AppState, LifeEventItem, LifeEventsPollSummary, now_ms};
use crate::driver::cookie::life_events::{
    LIFE_EVENT_COPY_FILE, LIFE_EVENT_COPY_FOLDER, LIFE_EVENT_DELETE_FILE, LIFE_EVENT_FILE_RENAME,
    LIFE_EVENT_FOLDER_RENAME, LIFE_EVENT_MOVE_FILE, LIFE_EVENT_NEW_FOLDER,
    LIFE_EVENT_RECEIVE_FILES, LIFE_EVENT_UPLOAD_FILE,
};
use crate::driver::{LifeEventPage, RawLifeEvent};
use crate::store::state_db::life::Checkpoint;

const MAX_PAGES_PER_POLL: usize = 5;
const PAGE_LIMIT: usize = 64;

pub(super) async fn receive(state: &AppState, app: &str) -> Result<LifeEventsPollSummary, String> {
    let saved = state
        .state_db
        .life_checkpoint()
        .map_err(|e| e.to_string())?;
    let mut cursor = saved.unwrap_or(Checkpoint {
        seeding: true,
        ..Default::default()
    });
    let mut fetched = 0;
    let mut inserted = 0;
    let mut pages = HashSet::new();
    for _ in 0..MAX_PAGES_PER_POLL {
        let page = state
            .driver
            .fetch_life_event_page(app, PAGE_LIMIT, cursor.next_offset)
            .await
            .map_err(|e| format!("读取生活事件失败: {e}"))?;
        if page.has_more
            && (page.events.is_empty()
                || page.next_offset <= cursor.next_offset
                || !pages.insert(page.events.iter().map(|e| e.id).collect::<Vec<_>>()))
        {
            return Err("生活事件分页没有进展，保留接收断点".into());
        }
        cursor.last_poll_at = now_ms();
        let rows = accept_page(&mut cursor, page)?;
        fetched += rows.len();
        inserted += state
            .state_db
            .receive_life_page(cursor, &rows)
            .map_err(|e| format!("保存生活事件和接收断点失败: {e}"))?;
        if cursor.window_end == 0 {
            break;
        }
    }
    Ok(LifeEventsPollSummary {
        fetched,
        inserted,
        last_event_id: cursor.last_event_id,
        triggered_strm_sync: false,
    })
}

fn accept_page(
    cursor: &mut Checkpoint,
    mut page: LifeEventPage,
) -> Result<Vec<(LifeEventItem, bool)>, String> {
    if cursor.window_end > 0
        && cursor.next_offset == 0
        && !page.has_more
        && page.events.iter().all(|e| e.id > cursor.window_end)
    {
        return Err("未完成的生活事件窗口暂时不可见，保留接收断点".into());
    }
    if cursor.window_end == 0 {
        cursor.window_end = page
            .events
            .iter()
            .map(|e| e.id)
            .max()
            .unwrap_or(0)
            .max(cursor.last_event_id);
    }
    if cursor.anchor_id != 0 {
        if let Some(pos) = page.events.iter().position(|e| e.id == cursor.anchor_id) {
            page.events.drain(..=pos);
            // The new head can move the anchor to the very last slot. Re-read the
            // overlap at its new offset instead of dropping it or stalling here.
            if page.events.is_empty() && page.has_more && page.next_offset > cursor.next_offset + 1
            {
                cursor.next_offset = page.next_offset - 1;
                return Ok(Vec::new());
            }
        } else {
            // Concurrent appends move our anchor to a later page. If the feed has
            // shortened, restart at the head of the same window and deduplicate by ID.
            if page.has_more && page.events.iter().all(|e| e.id > cursor.anchor_id) {
                cursor.next_offset = page.next_offset;
            } else {
                cursor.next_offset = 0;
                cursor.anchor_id = 0;
            }
            return Ok(Vec::new());
        }
    }
    let complete = !page.has_more || page.events.iter().any(|e| e.id <= cursor.last_event_id);
    if !complete {
        let tail = page
            .events
            .last()
            .map(|e| e.id)
            .ok_or("生活事件分页缺少新的尾部事件")?;
        if page.next_offset <= cursor.next_offset + 1
            || (cursor.anchor_id > 0 && tail >= cursor.anchor_id)
        {
            return Err("生活事件分页未向旧水位推进".into());
        }
        cursor.next_offset = page.next_offset - 1;
        cursor.anchor_id = tail;
    }
    let rows = page
        .events
        .into_iter()
        .filter(|e| e.id > cursor.last_event_id && e.id <= cursor.window_end)
        .map(|event| {
            let pending = !cursor.seeding
                && matches!(
                    event.event_type,
                    LIFE_EVENT_NEW_FOLDER
                        | LIFE_EVENT_DELETE_FILE
                        | LIFE_EVENT_COPY_FOLDER
                        | LIFE_EVENT_FOLDER_RENAME
                        | LIFE_EVENT_UPLOAD_FILE
                        | LIFE_EVENT_RECEIVE_FILES
                        | LIFE_EVENT_COPY_FILE
                        | LIFE_EVENT_MOVE_FILE
                        | LIFE_EVENT_FILE_RENAME
                );
            (record(event, cursor.last_poll_at), pending)
        })
        .collect();
    if complete {
        cursor.seeding = false;
        cursor.last_event_id = cursor.window_end;
        cursor.window_end = 0;
        cursor.next_offset = 0;
        cursor.anchor_id = 0;
    }
    Ok(rows)
}

fn record(event: RawLifeEvent, synced_at: i64) -> LifeEventItem {
    LifeEventItem {
        event_id: event.id,
        event_type: event.event_type,
        file_id: event.file_id,
        parent_id: event.parent_id,
        file_name: event.file_name,
        pick_code: event.pick_code,
        update_time: event.update_time,
        raw_date: event.date,
        synced_at,
    }
}
