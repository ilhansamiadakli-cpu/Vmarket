-- Market Radar Migration 0008: sync_tombstones tablosuna basket_template destegi ekle

CREATE TABLE sync_tombstones_new (
    entity_type TEXT NOT NULL CHECK (entity_type IN ('location_profile', 'basket_item', 'basket_template')),
    entity_id TEXT NOT NULL,
    deleted_at TEXT NOT NULL,
    PRIMARY KEY (entity_type, entity_id)
);

INSERT INTO sync_tombstones_new (entity_type, entity_id, deleted_at)
SELECT entity_type, entity_id, deleted_at FROM sync_tombstones;

DROP TABLE sync_tombstones;
ALTER TABLE sync_tombstones_new RENAME TO sync_tombstones;

CREATE INDEX IF NOT EXISTS idx_sync_tombstones_deleted_at
    ON sync_tombstones(deleted_at DESC);
