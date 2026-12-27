CREATE TABLE processed_events (
    event_id TEXT PRIMARY KEY NOT NULL,
    event_kind TEXT NOT NULL,
    processed_at INTEGER NOT NULL
);
CREATE INDEX idx_processed_events_time ON processed_events(processed_at);
CREATE TABLE upload_jobs (
    sequence INTEGER PRIMARY KEY AUTOINCREMENT,
    id TEXT NOT NULL UNIQUE,
    event_id TEXT NOT NULL UNIQUE REFERENCES processed_events(event_id),
    library_id TEXT NOT NULL,
    root_id TEXT NOT NULL DEFAULT '',
    file_id TEXT,
    file_revision INTEGER,
    source_version TEXT,
    cloud_parent_id TEXT NOT NULL DEFAULT '',
    cloud_name TEXT NOT NULL DEFAULT '',
    content_sha1 TEXT NOT NULL DEFAULT '',
    relative_path TEXT NOT NULL,
    local_path TEXT NOT NULL,
    target_dir TEXT NOT NULL,
    status TEXT NOT NULL CHECK (status IN ('queued','uploading','awaiting_ack','uploaded','replaced','rejected','needs_review','failed')),
    progress_pct REAL NOT NULL DEFAULT 0,
    size_bytes INTEGER NOT NULL DEFAULT 0,
    cloud_file_id TEXT NOT NULL DEFAULT '',
    pick_code TEXT NOT NULL DEFAULT '',
    strm_url TEXT NOT NULL DEFAULT '',
    delete_local INTEGER NOT NULL DEFAULT 0,
    rapid_hit INTEGER NOT NULL DEFAULT 0,
    error TEXT,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    CHECK ((delete_local = 0 AND status NOT IN ('awaiting_ack','replaced','rejected')) OR
           (file_id IS NOT NULL AND file_id <> '' AND file_revision IS NOT NULL AND file_revision > 0 AND
            source_version IS NOT NULL AND source_version <> '' AND root_id <> ''))
);
CREATE INDEX idx_upload_jobs_created ON upload_jobs(created_at DESC,id DESC);
CREATE INDEX idx_upload_jobs_recovery ON upload_jobs(created_at,id) WHERE status IN ('queued','uploading');
CREATE INDEX idx_upload_jobs_review ON upload_jobs(updated_at) WHERE status='needs_review';
CREATE INDEX idx_upload_jobs_terminal ON upload_jobs(updated_at) WHERE status IN ('uploaded','replaced','rejected','failed');
CREATE TABLE pending_actions (
    action_id TEXT PRIMARY KEY NOT NULL,
    upload_id TEXT UNIQUE REFERENCES upload_jobs(id),
    kind TEXT NOT NULL,
    payload_json TEXT NOT NULL,
    ack_outcome TEXT,
    ack_detail TEXT,
    created_at INTEGER NOT NULL,
    acked_at INTEGER,
    CHECK ((acked_at IS NULL AND ack_outcome IS NULL AND ack_detail IS NULL) OR
           (acked_at IS NOT NULL AND ack_outcome IS NOT NULL AND ack_outcome IN ('applied','duplicate','rejected')))
);
CREATE INDEX idx_pending_actions ON pending_actions(created_at,action_id) WHERE acked_at IS NULL;
CREATE INDEX idx_acked_actions ON pending_actions(acked_at) WHERE acked_at IS NOT NULL;
CREATE TABLE checkin_history (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    day_key TEXT NOT NULL,
    status TEXT NOT NULL,
    message TEXT NOT NULL,
    created_at INTEGER NOT NULL
);
CREATE TABLE strm_tasks (
    id TEXT PRIMARY KEY,
    mode TEXT NOT NULL,
    cloud_dir TEXT NOT NULL,
    output_dir TEXT NOT NULL,
    status TEXT NOT NULL,
    total_files INTEGER NOT NULL DEFAULT 0,
    written_files INTEGER NOT NULL DEFAULT 0,
    deleted_files INTEGER NOT NULL DEFAULT 0,
    error TEXT,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);
