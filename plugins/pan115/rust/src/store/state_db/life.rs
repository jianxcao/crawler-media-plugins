//! Receipt and application are independent. A page is durable only together with its
//! checkpoint, and only complete windows are eligible for ordered application.

use std::sync::atomic::{AtomicBool, Ordering};

use crawler_process_plugin_sdk::PluginAction;
use rusqlite::{OptionalExtension, Transaction, params};

use super::{LifeEventItem, StateDb, StoreError, insert_action};

pub(super) const SCHEMA: &str = "
CREATE TABLE life_event_state (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    last_event_id INTEGER NOT NULL,
    last_poll_at INTEGER NOT NULL,
    window_end INTEGER NOT NULL,
    next_offset INTEGER NOT NULL,
    anchor_id INTEGER NOT NULL,
    seeding INTEGER NOT NULL CHECK (seeding IN (0, 1))
);
CREATE TABLE admin_cloud_changes (
    action_id TEXT PRIMARY KEY NOT NULL,
    intent_json TEXT NOT NULL
);
CREATE TABLE life_events (
    event_id INTEGER PRIMARY KEY CHECK (event_id > 0),
    event_type INTEGER NOT NULL,
    file_id TEXT NOT NULL,
    parent_id TEXT NOT NULL,
    file_name TEXT NOT NULL,
    pick_code TEXT NOT NULL DEFAULT '',
    update_time INTEGER NOT NULL,
    raw_date TEXT NOT NULL DEFAULT '',
    synced_at INTEGER NOT NULL,
    intent_json TEXT,
    applied_at INTEGER
);
CREATE INDEX idx_life_pending ON life_events(event_id) WHERE applied_at IS NULL;
CREATE INDEX idx_life_history ON life_events(synced_at) WHERE applied_at IS NOT NULL;
";

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Checkpoint {
    /// All events through this ID are durable. IDs need not be consecutive.
    pub last_event_id: i64,
    pub last_poll_at: i64,
    /// The first page fixes the head. Events added later belong to the next window.
    pub window_end: i64,
    pub next_offset: usize,
    pub anchor_id: i64,
    pub seeding: bool,
}

struct PollLease<'a>(&'a AtomicBool);

impl Drop for PollLease<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

fn insert_events<'a>(
    tx: &Transaction<'_>,
    items: impl Iterator<Item = (&'a LifeEventItem, bool)>,
) -> Result<usize, StoreError> {
    let mut stmt = tx.prepare_cached(
        "INSERT INTO life_events
         (event_id, event_type, file_id, parent_id, file_name, pick_code, update_time, raw_date, synced_at, applied_at)
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10) ON CONFLICT(event_id) DO NOTHING",
    )?;
    let mut inserted = 0;
    for (item, pending) in items {
        inserted += stmt.execute(params![
            item.event_id,
            item.event_type,
            item.file_id,
            item.parent_id,
            item.file_name,
            item.pick_code,
            item.update_time,
            item.raw_date,
            item.synced_at,
            (!pending).then_some(item.synced_at)
        ])?;
    }
    Ok(inserted)
}

fn read_event(r: &rusqlite::Row<'_>) -> rusqlite::Result<LifeEventItem> {
    Ok(LifeEventItem {
        event_id: r.get(0)?,
        event_type: r.get(1)?,
        file_id: r.get(2)?,
        parent_id: r.get(3)?,
        file_name: r.get(4)?,
        pick_code: r.get(5)?,
        update_time: r.get(6)?,
        raw_date: r.get(7)?,
        synced_at: r.get(8)?,
    })
}

impl StateDb {
    /// The timer and HTTP endpoint share one poller. Cancellation drops the lease.
    pub(crate) fn start_life_poll(&self) -> Option<impl Drop + '_> {
        self.life_polling
            .compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed)
            .ok()
            .map(|_| PollLease(&self.life_polling))
    }

    pub(crate) fn life_checkpoint(&self) -> Result<Option<Checkpoint>, StoreError> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        Ok(conn.query_row(
            "SELECT last_event_id, last_poll_at, window_end, next_offset, anchor_id, seeding FROM life_event_state WHERE id = 1",
            [],
            |r| Ok(Checkpoint { last_event_id: r.get(0)?, last_poll_at: r.get(1)?, window_end: r.get(2)?, next_offset: r.get(3)?, anchor_id: r.get(4)?, seeding: r.get(5)? }),
        ).optional()?)
    }

    pub fn life_event_cursor(&self) -> Result<(i64, i64), StoreError> {
        let c = self.life_checkpoint()?.unwrap_or_default();
        Ok((c.last_event_id, c.last_poll_at))
    }

    #[cfg(test)]
    pub(crate) fn save_life_event_cursor(
        &self,
        last_event_id: i64,
        last_poll_at: i64,
    ) -> Result<(), StoreError> {
        self.receive_life_page(
            Checkpoint {
                last_event_id,
                last_poll_at,
                ..Default::default()
            },
            &[],
        )?;
        Ok(())
    }

    pub(crate) fn receive_life_page(
        &self,
        cursor: Checkpoint,
        items: &[(LifeEventItem, bool)],
    ) -> Result<usize, StoreError> {
        let mut conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let tx = conn.transaction()?;
        let inserted = insert_events(&tx, items.iter().map(|(event, pending)| (event, *pending)))?;
        tx.execute(
            "INSERT INTO life_event_state (id, last_event_id, last_poll_at, window_end, next_offset, anchor_id, seeding)
             VALUES (1, ?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(id) DO UPDATE SET last_event_id=excluded.last_event_id, last_poll_at=excluded.last_poll_at,
               window_end=excluded.window_end, next_offset=excluded.next_offset, anchor_id=excluded.anchor_id, seeding=excluded.seeding",
            params![cursor.last_event_id, cursor.last_poll_at, cursor.window_end, cursor.next_offset, cursor.anchor_id, cursor.seeding],
        )?;
        tx.commit()?;
        Ok(inserted)
    }

    pub(crate) fn pending_life_events(
        &self,
    ) -> Result<Vec<(LifeEventItem, Option<String>)>, StoreError> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let mut stmt = conn.prepare_cached(
            "SELECT event_id, event_type, file_id, parent_id, file_name, pick_code, update_time, raw_date, synced_at, intent_json
             FROM life_events WHERE applied_at IS NULL AND event_id <= (SELECT last_event_id FROM life_event_state WHERE id = 1)
             ORDER BY event_id LIMIT 64",
        )?;
        Ok(stmt
            .query_map([], |r| Ok((read_event(r)?, r.get(9)?)))?
            .collect::<Result<Vec<_>, _>>()?)
    }

    pub(crate) fn save_life_intent(&self, event_id: i64, intent: &str) -> Result<(), StoreError> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        if conn.execute(
            "UPDATE life_events SET intent_json = ?2
                         WHERE event_id = ?1 AND applied_at IS NULL AND intent_json IS NULL",
            params![event_id, intent],
        )? != 1
        {
            return Err(StoreError::Invalid(format!("stale life event {event_id}")));
        }
        Ok(())
    }

    /// Returns true only when a new action committed and needs broadcasting.
    pub(crate) fn finish_life_event(
        &self,
        event_id: i64,
        action: Option<&PluginAction>,
        now: i64,
    ) -> Result<bool, StoreError> {
        let mut conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let tx = conn.transaction()?;
        if tx.execute(
            "UPDATE life_events SET applied_at = ?2, intent_json = NULL
                       WHERE event_id = ?1 AND applied_at IS NULL",
            params![event_id, now],
        )? != 1
        {
            return Err(StoreError::Invalid(format!("stale life event {event_id}")));
        }
        let inserted = match action {
            Some(action) => insert_action(&tx, action, now)?,
            None => false,
        };
        tx.commit()?;
        Ok(inserted)
    }

    pub(crate) fn save_admin_intent(&self, id: &str, intent: &str) -> Result<(), StoreError> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        conn.execute(
            "INSERT INTO admin_cloud_changes(action_id, intent_json) VALUES (?1, ?2)",
            params![id, intent],
        )?;
        Ok(())
    }

    pub(crate) fn admin_intent_ids(&self) -> Result<Vec<String>, StoreError> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let mut stmt =
            conn.prepare_cached("SELECT action_id FROM admin_cloud_changes ORDER BY rowid")?;
        Ok(stmt
            .query_map([], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?)
    }

    pub(crate) fn admin_intent(&self, id: &str) -> Result<String, StoreError> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        Ok(conn.query_row(
            "SELECT intent_json FROM admin_cloud_changes WHERE action_id=?1",
            [id],
            |r| r.get(0),
        )?)
    }

    pub(crate) fn finish_admin_change(
        &self,
        id: &str,
        action: Option<&PluginAction>,
        now: i64,
    ) -> Result<bool, StoreError> {
        let mut conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let tx = conn.transaction()?;
        if tx.execute("DELETE FROM admin_cloud_changes WHERE action_id=?1", [id])? != 1 {
            return Err(StoreError::Invalid(format!("stale admin operation {id}")));
        }
        let inserted = match action {
            Some(action) => insert_action(&tx, action, now)?,
            None => false,
        };
        tx.commit()?;
        Ok(inserted)
    }

    pub fn list_life_events(&self, limit: usize) -> Result<Vec<LifeEventItem>, StoreError> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let mut stmt = conn.prepare(
            "SELECT event_id, event_type, file_id, parent_id, file_name, pick_code, update_time, raw_date, synced_at
             FROM life_events ORDER BY event_id DESC LIMIT ?1",
        )?;
        Ok(stmt
            .query_map([limit.clamp(1, 500)], read_event)?
            .collect::<Result<Vec<_>, _>>()?)
    }
}
