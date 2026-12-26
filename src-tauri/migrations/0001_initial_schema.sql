CREATE TABLE IF NOT EXISTS schema_migrations (
    version INTEGER PRIMARY KEY,
    applied_at TEXT NOT NULL
);

-- 1. Moduler Konum Profilleri (or. Trabzon / Of, Kahramanmaras / Andirin)
CREATE TABLE IF NOT EXISTS location_profiles (
    id TEXT PRIMARY KEY,
    label TEXT NOT NULL,
    city TEXT NOT NULL,
    district TEXT NOT NULL,
    latitude REAL NOT NULL,
    longitude REAL NOT NULL,
    radius_km REAL NOT NULL DEFAULT 5.0,
    is_active INTEGER NOT NULL DEFAULT 0 CHECK (is_active IN (0, 1)),
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE UNIQUE INDEX IF NOT EXISTS idx_location_profiles_single_active
    ON location_profiles(is_active)
    WHERE is_active = 1;

-- 2. Kesfedilen Zincir Subeleri (yalnizca 4 hedef zincir)
CREATE TABLE IF NOT EXISTS stores (
    id TEXT PRIMARY KEY,
    chain TEXT NOT NULL CHECK (chain IN ('A101', 'BIM', 'SOK', 'MIGROS')),
    branch_name TEXT NOT NULL,
    address TEXT,
    latitude REAL,
    longitude REAL,
    location_profile_id TEXT REFERENCES location_profiles(id) ON DELETE SET NULL,
    source_adapter TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_stores_profile_chain
    ON stores(location_profile_id, chain);

-- 3. Kanonik Urun Katalogu
CREATE TABLE IF NOT EXISTS products (
    product_key TEXT PRIMARY KEY,
    barcode TEXT,
    title TEXT NOT NULL,
    brand TEXT,
    canonical_name TEXT NOT NULL,
    canonical_category TEXT,
    unit_type TEXT NOT NULL CHECK (unit_type IN ('GRAM', 'MILLILITER', 'PIECE', 'UNKNOWN')),
    net_quantity REAL,
    pack_count INTEGER NOT NULL DEFAULT 1,
    image_url TEXT,
    source_adapter TEXT NOT NULL,
    first_seen_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_products_barcode
    ON products(barcode)
    WHERE barcode IS NOT NULL;

-- 4. FTS5 Yerel Arama Indeksi (canonical_name + Rust tarafinda Turkce ASCII katlama)
CREATE VIRTUAL TABLE IF NOT EXISTS products_fts USING fts5(
    title,
    brand,
    canonical_name,
    canonical_category,
    content='products',
    content_rowid='rowid',
    tokenize='unicode61 remove_diacritics 2'
);

CREATE TRIGGER IF NOT EXISTS products_ai AFTER INSERT ON products BEGIN
    INSERT INTO products_fts(rowid, title, brand, canonical_name, canonical_category)
    VALUES (new.rowid, new.title, new.brand, new.canonical_name, new.canonical_category);
END;

CREATE TRIGGER IF NOT EXISTS products_ad AFTER DELETE ON products BEGIN
    INSERT INTO products_fts(products_fts, rowid, title, brand, canonical_name, canonical_category)
    VALUES ('delete', old.rowid, old.title, old.brand, old.canonical_name, old.canonical_category);
END;

CREATE TRIGGER IF NOT EXISTS products_au AFTER UPDATE ON products BEGIN
    INSERT INTO products_fts(products_fts, rowid, title, brand, canonical_name, canonical_category)
    VALUES ('delete', old.rowid, old.title, old.brand, old.canonical_name, old.canonical_category);
    INSERT INTO products_fts(rowid, title, brand, canonical_name, canonical_category)
    VALUES (new.rowid, new.title, new.brand, new.canonical_name, new.canonical_category);
END;

-- 5. Delta Append-Only Fiyat Gecmisi (Uzerine yazma yok)
CREATE TABLE IF NOT EXISTS price_history (
    id TEXT PRIMARY KEY,
    product_key TEXT NOT NULL REFERENCES products(product_key) ON DELETE CASCADE,
    store_id TEXT NOT NULL REFERENCES stores(id) ON DELETE CASCADE,
    chain TEXT NOT NULL CHECK (chain IN ('A101', 'BIM', 'SOK', 'MIGROS')),
    price_try REAL NOT NULL CHECK (price_try >= 0),
    unit_price_try REAL,
    unit_price_basis TEXT CHECK (unit_price_basis IN ('KG', 'L', 'PIECE')),
    is_discounted INTEGER NOT NULL DEFAULT 0 CHECK (is_discounted IN (0, 1)),
    observed_at TEXT NOT NULL,
    last_seen_at TEXT NOT NULL,
    source_adapter TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_price_history_latest
    ON price_history(product_key, store_id, observed_at DESC);

CREATE INDEX IF NOT EXISTS idx_price_history_30d
    ON price_history(product_key, observed_at DESC);

-- 6. Gun Ici TTL Hibrit Arama Onbellegi
CREATE TABLE IF NOT EXISTS search_cache (
    cache_key TEXT PRIMARY KEY,
    location_profile_id TEXT NOT NULL REFERENCES location_profiles(id) ON DELETE CASCADE,
    normalized_query TEXT NOT NULL,
    result_product_keys_json TEXT NOT NULL,
    partial_errors_json TEXT,
    fetched_at TEXT NOT NULL,
    expires_at TEXT NOT NULL
);

-- 7. Sik Aranan / Bakilan Ilk 20 Urun Sayac Tablosu
CREATE TABLE IF NOT EXISTS top_queries (
    normalized_query TEXT PRIMARY KEY,
    display_label TEXT NOT NULL,
    canonical_product_key TEXT REFERENCES products(product_key) ON DELETE SET NULL,
    search_count INTEGER NOT NULL DEFAULT 1,
    view_count INTEGER NOT NULL DEFAULT 0,
    is_pinned INTEGER NOT NULL DEFAULT 0 CHECK (is_pinned IN (0, 1)),
    last_interacted_at TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_top_queries_rank
    ON top_queries(is_pinned DESC, search_count DESC, view_count DESC, last_interacted_at DESC);
