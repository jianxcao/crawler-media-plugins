//! A database belongs to one plugin role, with exactly the production definitions.
use std::collections::BTreeMap;
use std::path::Path;

use rusqlite::{Connection, OpenFlags, TransactionBehavior};

use super::StoreError;

pub(super) struct Layout {
    pub file: &'static str,
    pub application_id: i64,
    pub version: i64,
    pub synchronous: &'static str,
    pub ddl: &'static [&'static str],
}

type Definitions = BTreeMap<(String, String), String>;

fn definitions(db: &Connection) -> rusqlite::Result<Definitions> {
    db.prepare("SELECT type,name,sql FROM sqlite_schema WHERE name NOT GLOB 'sqlite_*'")?
        .query_map([], |r| Ok(((r.get(0)?, r.get(1)?), r.get(2)?)))?
        .collect()
}

impl Layout {
    fn create(&self, db: &Connection) -> Result<(), StoreError> {
        for ddl in self.ddl {
            db.execute_batch(ddl)?;
        }
        db.pragma_update(None, "application_id", self.application_id)?;
        db.pragma_update(None, "user_version", self.version)?;
        Ok(())
    }

    // An empty, unclaimed file is the only valid candidate for creation.
    fn empty_or_valid(&self, db: &Connection) -> Result<bool, StoreError> {
        let app: i64 = db.pragma_query_value(None, "application_id", |r| r.get(0))?;
        let version: i64 = db.pragma_query_value(None, "user_version", |r| r.get(0))?;
        let found = definitions(db)?;
        if (app, version) == (0, 0) && found.is_empty() {
            return Ok(true);
        }
        if (app, version) != (self.application_id, self.version) {
            return Err(StoreError::Layout(format!(
                "{} expected application_id {} and user_version {}, found {app} and {version}",
                self.file, self.application_id, self.version
            )));
        }
        let reference = Connection::open_in_memory()?;
        self.create(&reference)?;
        let expected = definitions(&reference)?;
        if let Some(key) = expected
            .keys()
            .chain(found.keys())
            .find(|key| expected.get(*key) != found.get(*key))
        {
            return Err(StoreError::Layout(format!(
                "{} unexpected or missing {} {}",
                self.file, key.0, key.1
            )));
        }
        Ok(false)
    }

    pub fn preflight(&self, dir: &Path) -> Result<(), StoreError> {
        let path = dir.join(self.file);
        if path.try_exists()? {
            let mut db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
            // Identity and schema must describe the same commit if another opener
            // finishes initializing between the two reads.
            let snapshot = db.transaction()?;
            self.empty_or_valid(&snapshot)?;
            snapshot.commit()?;
        }
        Ok(())
    }

    pub fn open(&self, dir: &Path) -> Result<Connection, StoreError> {
        std::fs::create_dir_all(dir)?;
        self.preflight(dir)?;
        let mut db = Connection::open(dir.join(self.file))?;
        db.pragma_update(None, "foreign_keys", true)?;
        db.pragma_update(None, "synchronous", self.synchronous)?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if self.empty_or_valid(&tx)? {
            self.create(&tx)?;
        }
        tx.commit()?;
        let journal: String =
            db.pragma_update_and_check(None, "journal_mode", "WAL", |row| row.get(0))?;
        if !journal.eq_ignore_ascii_case("wal") {
            return Err(StoreError::Layout(format!(
                "{} cannot enable WAL",
                self.file
            )));
        }
        Ok(db)
    }
}
