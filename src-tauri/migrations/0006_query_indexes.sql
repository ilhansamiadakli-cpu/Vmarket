CREATE INDEX IF NOT EXISTS idx_price_history_product_last_seen
    ON price_history(product_key, last_seen_at DESC);

CREATE INDEX IF NOT EXISTS idx_top_queries_views
    ON top_queries(is_pinned DESC, view_count DESC, last_interacted_at DESC);
