-- 1. Market Defteri / Sepet Kalemleri (15+ kalemlik liste)
CREATE TABLE IF NOT EXISTS basket_items (
    id TEXT PRIMARY KEY,
    product_key TEXT NOT NULL REFERENCES products(product_key) ON DELETE CASCADE,
    quantity INTEGER NOT NULL DEFAULT 1 CHECK (quantity >= 1 AND quantity <= 99),
    note TEXT,
    is_checked INTEGER NOT NULL DEFAULT 0 CHECK (is_checked IN (0, 1)),
    sort_order INTEGER NOT NULL DEFAULT 0,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

-- Ayni urun tekrar "+ Listeye Ekle" yapildiginda cift satir yerine adet artirimi
CREATE UNIQUE INDEX IF NOT EXISTS idx_basket_items_product_key
    ON basket_items(product_key);

CREATE INDEX IF NOT EXISTS idx_basket_items_order
    ON basket_items(is_checked ASC, sort_order ASC, created_at ASC);

-- 2. Kullanici Sepet Optimizasyonu Ayarlari (Tek satir, senkron uyumlu)
CREATE TABLE IF NOT EXISTS optimizer_settings (
    id TEXT PRIMARY KEY CHECK (id = 'default'),
    max_stores INTEGER NOT NULL DEFAULT 2 CHECK (max_stores BETWEEN 1 AND 4),
    min_savings_try REAL NOT NULL DEFAULT 50.0 CHECK (min_savings_try >= 0.0),
    updated_at TEXT NOT NULL
);

INSERT OR IGNORE INTO optimizer_settings (id, max_stores, min_savings_try, updated_at)
VALUES ('default', 2, 50.0, '1970-01-01T00:00:00Z');

-- 3. Muadil Havuzu Hizlandirma Indeksi (mevcut products tablosu uzerinde)
CREATE INDEX IF NOT EXISTS idx_products_category_unit
    ON products(canonical_category, unit_type)
    WHERE canonical_category IS NOT NULL;

-- 4. Haftalik Aktuel Firsatlar (Yalnizca urun altinda kucuk rozet icin; sifir bildirim)
CREATE TABLE IF NOT EXISTS aktuel_deals (
    id TEXT PRIMARY KEY,
    chain TEXT NOT NULL CHECK (chain IN ('A101', 'BIM', 'SOK', 'MIGROS')),
    source_adapter TEXT NOT NULL,
    external_ref TEXT NOT NULL,
    title TEXT NOT NULL,
    brand TEXT,
    canonical_name TEXT NOT NULL,
    unit_type TEXT NOT NULL CHECK (unit_type IN ('GRAM', 'MILLILITER', 'PIECE', 'UNKNOWN')),
    net_quantity REAL,
    pack_count INTEGER NOT NULL DEFAULT 1,
    promo_price_try REAL NOT NULL CHECK (promo_price_try > 0),
    unit_price_try REAL,
    unit_price_basis TEXT CHECK (unit_price_basis IN ('KG', 'L', 'PIECE')),
    valid_from TEXT NOT NULL,
    valid_until TEXT,
    date_label TEXT NOT NULL,
    badge_label TEXT NOT NULL,
    image_url TEXT,
    fetched_at TEXT NOT NULL,
    UNIQUE(source_adapter, external_ref, valid_from)
);

CREATE INDEX IF NOT EXISTS idx_aktuel_deals_active
    ON aktuel_deals(chain, valid_from, valid_until);

CREATE INDEX IF NOT EXISTS idx_aktuel_deals_canonical
    ON aktuel_deals(canonical_name);

-- 5. Aktuel Kaynak TTL Takibi (6 saatte bir yenileme, ag yoksa sessiz onbellek)
CREATE TABLE IF NOT EXISTS aktuel_sync_state (
    source_adapter TEXT PRIMARY KEY,
    last_fetched_at TEXT NOT NULL,
    expires_at TEXT NOT NULL,
    item_count INTEGER NOT NULL DEFAULT 0,
    last_error_code TEXT
);
