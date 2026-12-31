-- 0009: price_history yerel degisiklik (sync_dirty) takibi
-- Eski tarihli observed_at/last_seen_at kayitlarinin veya saat farkinin push filtresinde
-- kaybolmasini onler ve tekrarli sync'lerde gereksiz tam tablo gonderimini engeller.

ALTER TABLE price_history
    ADD COLUMN sync_dirty INTEGER NOT NULL DEFAULT 1 CHECK (sync_dirty IN (0, 1));

CREATE INDEX IF NOT EXISTS idx_price_history_sync_dirty
    ON price_history(sync_dirty, last_seen_at ASC)
    WHERE sync_dirty = 1;
