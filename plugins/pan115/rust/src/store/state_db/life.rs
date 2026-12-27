use rusqlite::{OptionalExtension, params};

use super::{HISTORY_RETENTION_MS, LifeEventItem, StateDb, StoreError};

pub(super) const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS life_event_state (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    last_event_id INTEGER NOT NULL DEFAULT 0,
    last_poll_at INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS life_events (
    event_id INTEGER PRIMARY KEY,
    event_type INTEGER NOT NULL,
    file_id TEXT NOT NULL,
    parent_id TEXT NOT NULL,
    file_name TEXT NOT NULL,
    pick_code TEXT NOT NULL DEFAULT '',
    update_time INTEGER NOT NULL,
    raw_date TEXT NOT NULL DEFAULT '',
    synced_at INTEGER NOT NULL
);
";

impl StateDb {
    pub fn life_event_cursor(&self) -> Result<(i64, i64), StoreError> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let row = conn
            .query_row(
                "SELECT last_event_id, last_poll_at FROM life_event_state WHERE id = 1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        Ok(row.unwrap_or((0, 0)))
    }

    pub fn save_life_event_cursor(&self, last_event_id: i64, last_poll_at: i64) -> Result<(), StoreError> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        conn.execute(
            "INSERT INTO life_event_state (id, last_event_id, last_poll_at) VALUES (1, ?1, ?2)
             ON CONFLICT(id) DO UPDATE SET last_event_id = excluded.last_event_id, last_poll_at = excluded.last_poll_at",
            params![last_event_id, last_poll_at],
        )?;
        Ok(())
    }

    pub fn insert_life_events(&self, items: &[LifeEventItem]) -> Result<usize, StoreError> {
        let mut conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let tx = conn.transaction()?;
        let mut inserted = 0usize;
        {
            let mut stmt = tx.prepare_cached(
                "INSERT OR IGNORE INTO life_events
                 (event_id, event_type, file_id, parent_id, file_name, pick_code, update_time, raw_date, synced_at)
                 VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9)",
            )?;
            for item in items {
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
                ])?;
            }
        }
        if let Some(max_synced) = items.iter().map(|i| i.synced_at).max() {
            let cutoff = max_synced.saturating_sub(HISTORY_RETENTION_MS);
            tx.execute("DELETE FROM life_events WHERE synced_at < ?1", params![cutoff])?;
        }
        tx.commit()?;
        Ok(inserted)
    }

    pub fn list_life_events(&self, limit: usize) -> Result<Vec<LifeEventItem>, StoreError> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let mut stmt = conn.prepare(
            "SELECT event_id, event_type, file_id, parent_id, file_name, pick_code, update_time, raw_date, synced_at
             FROM life_events ORDER BY event_id DESC LIMIT ?1",
        )?;
        let rows = stmt
            .query_map(params![limit.clamp(1, 500) as i64], |r| {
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
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }
}
