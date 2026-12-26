DELETE FROM aktuel_deals WHERE source_adapter = 'bim_aktuel';
DELETE FROM aktuel_sync_state WHERE source_adapter = 'bim_aktuel';
DELETE FROM top_queries WHERE canonical_product_key IS NULL OR view_count <= 0;
