use super::{build_fts_match_query, load_products_with_offers, map_db_err, now_rfc3339, SqliteRepository};
use crate::domain::models::{
    DeltaWriteSummary, InteractionKind, MarketChain, PriceHistoryPoint, PriceObservation, Product,
    ProductWithOffers, SearchCacheEntry, TopQueryItem, UnitPriceBasis,
};
use crate::error::{AppError, ErrorCode};
use chrono::{Duration, SecondsFormat, Utc};
use rusqlite::{params, OptionalExtension};
use ulid::Ulid;

impl SqliteRepository {
    pub(super) async fn upsert_products_impl(&self, products: &[Product]) -> Result<(), AppError> {
        let products = products.to_vec();
        self.run_blocking(move |conn| {
            let tx = conn.transaction().map_err(map_db_err)?;
            for product in products {
                // ON DELETE CASCADE nedeniyle INSERT OR REPLACE kesinlikle kullanilmaz.
                tx.execute(
                    "INSERT INTO products (
                        product_key, barcode, title, brand, canonical_name, canonical_category,
                        unit_type, net_quantity, pack_count, image_url, source_adapter,
                        first_seen_at, updated_at
                    ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)
                    ON CONFLICT(product_key) DO UPDATE SET
                        barcode = COALESCE(excluded.barcode, products.barcode),
                        title = excluded.title,
                        brand = COALESCE(excluded.brand, products.brand),
                        canonical_name = excluded.canonical_name,
                        canonical_category = COALESCE(excluded.canonical_category, products.canonical_category),
                        unit_type = excluded.unit_type,
                        net_quantity = excluded.net_quantity,
                        pack_count = excluded.pack_count,
                        image_url = COALESCE(excluded.image_url, products.image_url),
                        source_adapter = excluded.source_adapter,
                        updated_at = excluded.updated_at",
                    params![
                        product.product_key,
                        product.barcode,
                        product.title,
                        product.brand,
                        product.canonical_name,
                        product.canonical_category,
                        product.unit_type.as_db_str(),
                        product.net_quantity,
                        i64::from(product.pack_count.max(1)),
                        product.image_url,
                        product.source_adapter,
                        product.first_seen_at,
                        product.updated_at
                    ],
                )
                .map_err(map_db_err)?;
            }
            tx.commit().map_err(map_db_err)?;
            Ok(())
        })
        .await
    }


    pub(super) async fn search_local_products_fts_impl(
        &self,
        query: &str,
        location_profile_id: &str,
        limit: usize,
    ) -> Result<Vec<ProductWithOffers>, AppError> {
        let query = query.to_string();
        let location_profile_id = location_profile_id.to_string();
        self.run_blocking(move |conn| {
            let Some(match_expr) = build_fts_match_query(&query) else {
                return Ok(Vec::new());
            };

            let mut stmt = conn
                .prepare(
                    "SELECT p.product_key
                     FROM products_fts fts
                     JOIN products p ON p.rowid = fts.rowid
                     WHERE products_fts MATCH ?1
                     ORDER BY bm25(products_fts), p.updated_at DESC
                     LIMIT ?2",
                )
                .map_err(map_db_err)?;

            let key_rows = stmt
                .query_map(params![match_expr, limit as i64], |row| row.get::<_, String>(0))
                .map_err(map_db_err)?;

            let mut keys = Vec::new();
            for row in key_rows {
                keys.push(row.map_err(map_db_err)?);
            }

            load_products_with_offers(conn, &keys, &location_profile_id)
        })
        .await
    }


    pub(super) async fn record_price_observations_impl(
        &self,
        observations: &[PriceObservation],
    ) -> Result<DeltaWriteSummary, AppError> {
        let observations = observations.to_vec();
        self.run_blocking(move |conn| {
            let tx = conn.transaction().map_err(map_db_err)?;
            let mut summary = DeltaWriteSummary::default();

            for obs in observations {
                let latest: Option<(String, f64, String)> = tx
                    .query_row(
                        "SELECT id, price_try, last_seen_at
                         FROM price_history
                         WHERE product_key = ?1 AND store_id = ?2
                         ORDER BY observed_at DESC, last_seen_at DESC, id DESC
                         LIMIT 1",
                        params![obs.product_key, obs.store_id],
                        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
                    )
                    .optional()
                    .map_err(map_db_err)?;

                match latest {
                    Some((existing_id, existing_price, existing_last_seen))
                        if (existing_price - obs.price_try).abs() < 0.005 =>
                    {
                        let next_last_seen = if obs.observed_at > existing_last_seen {
                            obs.observed_at
                        } else {
                            now_rfc3339()
                        };
                        tx.execute(
                            "UPDATE price_history
                             SET last_seen_at = ?2,
                                 is_discounted = ?3,
                                 unit_price_try = COALESCE(?4, unit_price_try),
                                 unit_price_basis = COALESCE(?5, unit_price_basis),
                                 sync_dirty = 1
                             WHERE id = ?1",
                            params![
                                existing_id,
                                next_last_seen,
                                if obs.is_discounted { 1 } else { 0 },
                                obs.unit_price_try,
                                obs.unit_price_basis.map(UnitPriceBasis::as_db_str)
                            ],
                        )
                        .map_err(map_db_err)?;
                        summary.touched += 1;
                    }
                    _ => {
                        let id = Ulid::new().to_string();
                        tx.execute(
                            "INSERT INTO price_history (
                                id, product_key, store_id, chain, price_try,
                                unit_price_try, unit_price_basis, is_discounted,
                                observed_at, last_seen_at, source_adapter, sync_dirty
                            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, 1)",
                            params![
                                id,
                                obs.product_key,
                                obs.store_id,
                                obs.chain.as_db_str(),
                                obs.price_try,
                                obs.unit_price_try,
                                obs.unit_price_basis.map(UnitPriceBasis::as_db_str),
                                if obs.is_discounted { 1 } else { 0 },
                                obs.observed_at,
                                obs.observed_at,
                                obs.source_adapter
                            ],
                        )
                        .map_err(map_db_err)?;
                        summary.inserted += 1;
                    }
                }
            }

            tx.commit().map_err(map_db_err)?;
            Ok(summary)
        })
        .await
    }


    pub(super) async fn get_latest_offers_for_products_impl(
        &self,
        product_keys: &[String],
        location_profile_id: &str,
    ) -> Result<Vec<ProductWithOffers>, AppError> {
        let keys = product_keys.to_vec();
        let location_profile_id = location_profile_id.to_string();
        self.run_blocking(move |conn| load_products_with_offers(conn, &keys, &location_profile_id))
            .await
    }


    pub(super) async fn get_price_history_impl(
        &self,
        product_key: &str,
        days: u32,
    ) -> Result<Vec<PriceHistoryPoint>, AppError> {
        let product_key = product_key.to_string();
        self.run_blocking(move |conn| {
            let cutoff = (Utc::now() - Duration::days(i64::from(days)))
                .to_rfc3339_opts(SecondsFormat::Secs, true);

            let mut stmt = conn
                .prepare(
                    "SELECT id, product_key, store_id, chain, price_try,
                            unit_price_try, unit_price_basis, is_discounted,
                            observed_at, last_seen_at, source_adapter
                     FROM price_history
                     WHERE product_key = ?1
                       AND last_seen_at >= ?2
                     ORDER BY observed_at ASC, last_seen_at ASC, id ASC",
                )
                .map_err(map_db_err)?;

            let rows = stmt
                .query_map(params![product_key, cutoff], |row| {
                    let chain_raw: String = row.get(3)?;
                    let basis_raw: Option<String> = row.get(6)?;
                    let discounted_int: i64 = row.get(7)?;
                    Ok((
                        chain_raw,
                        PriceHistoryPoint {
                            id: row.get(0)?,
                            product_key: row.get(1)?,
                            store_id: row.get(2)?,
                            chain: MarketChain::A101,
                            price_try: row.get(4)?,
                            unit_price_try: row.get(5)?,
                            unit_price_basis: basis_raw
                                .as_deref()
                                .and_then(UnitPriceBasis::from_db_str),
                            is_discounted: discounted_int == 1,
                            observed_at: row.get(8)?,
                            last_seen_at: row.get(9)?,
                            source_adapter: row.get(10)?,
                        },
                    ))
                })
                .map_err(map_db_err)?;

            let mut points = Vec::new();
            for row in rows {
                let (chain_raw, mut point) = row.map_err(map_db_err)?;
                if let Some(chain) = MarketChain::from_db_str(&chain_raw) {
                    point.chain = chain;
                    points.push(point);
                }
            }
            Ok(points)
        })
        .await
    }


    pub(super) async fn get_search_cache_impl(
        &self,
        location_profile_id: &str,
        normalized_query: &str,
    ) -> Result<Option<SearchCacheEntry>, AppError> {
        let cache_key = format!("{location_profile_id}:{normalized_query}");
        self.run_blocking(move |conn| {
            let row = conn
                .query_row(
                    "SELECT cache_key, location_profile_id, normalized_query,
                            result_product_keys_json, partial_errors_json,
                            fetched_at, expires_at
                     FROM search_cache
                     WHERE cache_key = ?1",
                    params![cache_key],
                    |row| {
                        Ok((
                            row.get::<_, String>(0)?,
                            row.get::<_, String>(1)?,
                            row.get::<_, String>(2)?,
                            row.get::<_, String>(3)?,
                            row.get::<_, Option<String>>(4)?,
                            row.get::<_, String>(5)?,
                            row.get::<_, String>(6)?,
                        ))
                    },
                )
                .optional()
                .map_err(map_db_err)?;

            let Some((
                cache_key,
                location_profile_id,
                normalized_query,
                keys_json,
                partial_errors_json,
                fetched_at,
                expires_at,
            )) = row
            else {
                return Ok(None);
            };

            let result_product_keys: Vec<String> =
                serde_json::from_str(&keys_json).unwrap_or_default();

            Ok(Some(SearchCacheEntry {
                cache_key,
                location_profile_id,
                normalized_query,
                result_product_keys,
                partial_errors_json,
                fetched_at,
                expires_at,
            }))
        })
        .await
    }


    pub(super) async fn put_search_cache_impl(&self, entry: &SearchCacheEntry) -> Result<(), AppError> {
        let entry = entry.clone();
        self.run_blocking(move |conn| {
            let keys_json =
                serde_json::to_string(&entry.result_product_keys).map_err(|err| {
                    AppError::new(
                        ErrorCode::SyncDeferred,
                        format!("Arama onbellegi serilestirilemedi: {err}"),
                        false,
                    )
                    .with_source("sqlite")
                })?;

            conn.execute(
                "INSERT INTO search_cache (
                    cache_key, location_profile_id, normalized_query,
                    result_product_keys_json, partial_errors_json, fetched_at, expires_at
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
                ON CONFLICT(cache_key) DO UPDATE SET
                    result_product_keys_json = excluded.result_product_keys_json,
                    partial_errors_json = excluded.partial_errors_json,
                    fetched_at = excluded.fetched_at,
                    expires_at = excluded.expires_at",
                params![
                    entry.cache_key,
                    entry.location_profile_id,
                    entry.normalized_query,
                    keys_json,
                    entry.partial_errors_json,
                    entry.fetched_at,
                    entry.expires_at
                ],
            )
            .map_err(map_db_err)?;
            Ok(())
        })
        .await
    }


    pub(super) async fn record_query_interaction_impl(
        &self,
        normalized_query: &str,
        display_label: &str,
        product_key: Option<&str>,
        kind: InteractionKind,
    ) -> Result<(), AppError> {
        // Debounce kaynakli yarim aramalarin Ilk 20 listesine yazilmasini kesin olarak engelle.
        if matches!(kind, InteractionKind::Search) {
            return Ok(());
        }
        let Some(product_key) = product_key.map(str::trim).filter(|k| !k.is_empty()) else {
            return Ok(());
        };
        let normalized_query = normalized_query.trim().to_string();
        if normalized_query.is_empty() {
            return Ok(());
        }
        let display_label = display_label.trim().to_string();
        let product_key = product_key.to_string();

        self.run_blocking(move |conn| {
            let now = now_rfc3339();

            conn.execute(
                "INSERT INTO top_queries (
                    normalized_query, display_label, canonical_product_key,
                    search_count, view_count, is_pinned, last_interacted_at
                ) VALUES (?1, ?2, ?3, 0, 1, 0, ?4)
                ON CONFLICT(normalized_query) DO UPDATE SET
                    display_label = excluded.display_label,
                    canonical_product_key = COALESCE(excluded.canonical_product_key, top_queries.canonical_product_key),
                    view_count = top_queries.view_count + 1,
                    last_interacted_at = excluded.last_interacted_at",
                params![normalized_query, display_label, product_key, now],
            )
            .map_err(map_db_err)?;
            Ok(())
        })
        .await
    }


    pub(super) async fn get_top_queries_impl(&self, limit: usize) -> Result<Vec<TopQueryItem>, AppError> {
        self.run_blocking(move |conn| {
            let mut stmt = conn
                .prepare(
                    "SELECT normalized_query, display_label, canonical_product_key,
                            search_count, view_count, is_pinned, last_interacted_at
                     FROM top_queries
                     WHERE canonical_product_key IS NOT NULL AND view_count > 0
                     ORDER BY is_pinned DESC, view_count DESC, last_interacted_at DESC
                     LIMIT ?1",
                )
                .map_err(map_db_err)?;

            let rows = stmt
                .query_map(params![limit as i64], |row| {
                    let pinned: i64 = row.get(5)?;
                    Ok(TopQueryItem {
                        normalized_query: row.get(0)?,
                        display_label: row.get(1)?,
                        canonical_product_key: row.get(2)?,
                        search_count: row.get::<_, i64>(3)?.max(0) as u64,
                        view_count: row.get::<_, i64>(4)?.max(0) as u64,
                        is_pinned: pinned == 1,
                        last_interacted_at: row.get(6)?,
                    })
                })
                .map_err(map_db_err)?;

            let mut out = Vec::new();
            for row in rows {
                out.push(row.map_err(map_db_err)?);
            }
            Ok(out)
        })
        .await
    }

}
