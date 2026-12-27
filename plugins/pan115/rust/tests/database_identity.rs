//! Verify that each plugin database can be reopened only by its own definition.
use cm_pan115::store::{CatalogDb, StateDb};
use rusqlite::Connection;
use std::path::Path;

fn header(dir: &Path, name: &str) -> (i64, i64, String) {
    let db = Connection::open(dir.join(name)).unwrap();
    (
        db.pragma_query_value(None, "application_id", |r| r.get(0))
            .unwrap(),
        db.pragma_query_value(None, "user_version", |r| r.get(0))
            .unwrap(),
        db.pragma_query_value(None, "journal_mode", |r| r.get(0))
            .unwrap(),
    )
}

const STATE: &str = "pan115_state.db";
const CATALOG: &str = "pan115_catalog.db";

#[test]
fn state_and_catalog_reopen_with_distinct_identities_and_reject_swapped_files() {
    let dir = tempfile::tempdir().unwrap();
    for _ in 0..2 {
        drop(StateDb::open(dir.path()).unwrap());
        drop(CatalogDb::open(dir.path()).unwrap());
    }
    let state = header(dir.path(), STATE);
    let catalog = header(dir.path(), CATALOG);
    for (identity, version, mode) in [&state, &catalog] {
        assert_ne!(*identity, 0);
        assert_eq!(*version, 1);
        assert_eq!(mode, "wal");
    }
    assert_ne!(state.0, catalog.0);
    let rename =
        |a: &str, b: &str| std::fs::rename(dir.path().join(a), dir.path().join(b)).unwrap();
    rename(STATE, "swap");
    rename(CATALOG, STATE);
    rename("swap", CATALOG);
    assert!(StateDb::open(dir.path()).is_err());
    assert!(CatalogDb::open(dir.path()).is_err());
    assert_eq!(header(dir.path(), STATE), catalog);
    assert_eq!(header(dir.path(), CATALOG), state);
}

#[test]
fn existing_files_with_bad_headers_or_schema_are_never_patched() {
    for filename in [STATE, CATALOG] {
        for damage in [
            "PRAGMA application_id=0; PRAGMA user_version=0;",
            "PRAGMA user_version=900;",
            "CREATE TABLE unexpected (id INTEGER);",
            if filename == STATE {
                "ALTER TABLE upload_jobs ADD COLUMN extra INTEGER;"
            } else {
                "ALTER TABLE cloud_entries ADD COLUMN extra INTEGER;"
            },
            if filename == STATE {
                "DROP INDEX idx_upload_jobs_created;"
            } else {
                "DROP INDEX idx_cloud_entries_path;"
            },
        ] {
            let temp = tempfile::tempdir().unwrap();
            let dir = temp.path();
            let open = || {
                if filename == STATE {
                    StateDb::open(dir).map(drop)
                } else {
                    CatalogDb::open(dir).map(drop)
                }
            };
            open().unwrap();
            let path = dir.join(filename);
            let db = Connection::open(&path).unwrap();
            db.execute_batch(damage).unwrap();
            db.pragma_update(None, "journal_mode", "DELETE").unwrap();
            drop(db);
            let contents = std::fs::read(&path).unwrap();
            assert!(open().is_err(), "{filename} accepted {damage}");
            assert_eq!(std::fs::read(&path).unwrap(), contents);
        }
    }
}

#[tokio::test]
async fn invalid_peer_is_refused_before_creating_or_pruning_any_other_database() {
    use cm_pan115::workers::AppState;
    use crawler_process_plugin_sdk::{ListenTarget, PluginRuntimeEnv};
    for invalid in [STATE, CATALOG] {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        let path = dir.join(invalid);
        Connection::open(&path)
            .unwrap()
            .execute_batch(
                "CREATE TABLE unversioned(id TEXT); INSERT INTO unversioned VALUES ('retain');",
            )
            .unwrap();
        let original = std::fs::read(&path).unwrap();
        let env = PluginRuntimeEnv {
            plugin_id: "cm.pan115".into(),
            version: "test".into(),
            generation: 1,
            listen: ListenTarget::Tcp("127.0.0.1:0".parse().unwrap()),
            data_dir: dir.into(),
            library_roots: vec![],
            writable_dirs: Default::default(),
        };
        assert!(AppState::init(env.clone()).await.is_err());
        assert_eq!(std::fs::read(&path).unwrap(), original);
        assert_eq!(std::fs::read_dir(dir).unwrap().count(), 1);
        if invalid == CATALOG {
            drop(StateDb::open(dir).unwrap());
            let db = Connection::open(dir.join(STATE)).unwrap();
            db.execute(
                "INSERT INTO processed_events VALUES ('retain','transfer.completed',0)",
                [],
            )
            .unwrap();
            assert!(AppState::init(env).await.is_err());
            assert_eq!(
                db.query_row("SELECT count(*) FROM processed_events", [], |r| r
                    .get::<_, i64>(0))
                    .unwrap(),
                1
            );
        }
    }
}

#[test]
fn overlapping_initializers_observe_one_complete_layout() {
    for filename in [STATE, CATALOG] {
        for turn in 0..12 {
            let temp = tempfile::tempdir().unwrap();
            let path = temp.path();
            let db = Connection::open(path.join(filename)).unwrap();
            db.pragma_update(None, "journal_mode", "WAL").unwrap();
            let barrier = std::sync::Barrier::new(4);
            std::thread::scope(|scope| {
                for index in 0..4 {
                    let barrier = &barrier;
                    scope.spawn(move || {
                        barrier.wait();
                        if index > 0 {
                            std::thread::sleep(std::time::Duration::from_micros(
                                turn * 80 + index * 60,
                            ));
                        }
                        if filename == STATE {
                            StateDb::open(path).unwrap();
                        } else {
                            CatalogDb::open(path).unwrap();
                        }
                    });
                }
            });
            assert_eq!(header(path, filename).1, 1);
        }
    }
}
