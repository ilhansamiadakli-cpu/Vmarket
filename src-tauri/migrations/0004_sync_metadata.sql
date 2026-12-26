CREATE TABLE IF NOT EXISTS sync_state (
    id TEXT PRIMARY KEY CHECK (id = 'default'),
    last_pushed_at TEXT,
    last_pulled_at TEXT,
    last_synced_at TEXT,
    last_error_code TEXT,
    last_error_message TEXT
);

INSERT OR IGNORE INTO sync_state (id) VALUES ('default');

CREATE TABLE IF NOT EXISTS sync_tombstones (
    entity_type TEXT NOT NULL CHECK (entity_type IN ('location_profile', 'basket_item')),
    entity_id TEXT NOT NULL,
    deleted_at TEXT NOT NULL,
    PRIMARY KEY (entity_type, entity_id)
);

CREATE INDEX IF NOT EXISTS idx_sync_tombstones_deleted_at
    ON sync_tombstones(deleted_at DESC);
