-- Market Radar Migration 0007: Tekrar Kullanilabilir Market Defteri Sablonlari

CREATE TABLE IF NOT EXISTS basket_templates (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    sort_order INTEGER NOT NULL DEFAULT 0,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS basket_template_items (
    id TEXT PRIMARY KEY,
    template_id TEXT NOT NULL REFERENCES basket_templates(id) ON DELETE CASCADE,
    product_key TEXT NOT NULL REFERENCES products(product_key) ON DELETE CASCADE,
    quantity INTEGER NOT NULL DEFAULT 1 CHECK (quantity >= 1 AND quantity <= 99),
    note TEXT,
    sort_order INTEGER NOT NULL DEFAULT 0,
    UNIQUE(template_id, product_key)
);

CREATE INDEX IF NOT EXISTS idx_basket_template_items_tpl
    ON basket_template_items(template_id, sort_order ASC);
