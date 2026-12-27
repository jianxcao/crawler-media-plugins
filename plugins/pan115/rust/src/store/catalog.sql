CREATE TABLE cloud_entries (
    file_id TEXT PRIMARY KEY,
    parent_id TEXT NOT NULL,
    name TEXT NOT NULL,
    path TEXT NOT NULL,
    is_dir INTEGER NOT NULL,
    size INTEGER NOT NULL DEFAULT 0,
    sha1 TEXT NOT NULL DEFAULT '',
    pick_code TEXT NOT NULL DEFAULT '',
    updated_at INTEGER NOT NULL
);
CREATE INDEX idx_cloud_entries_parent ON cloud_entries(parent_id);
CREATE INDEX idx_cloud_entries_path ON cloud_entries(path);
CREATE INDEX idx_cloud_entries_pick ON cloud_entries(pick_code);
CREATE TABLE dir_sync_state (
    parent_id TEXT PRIMARY KEY,
    dir_path TEXT NOT NULL,
    synced_at INTEGER NOT NULL,
    item_count INTEGER NOT NULL DEFAULT 0
);
