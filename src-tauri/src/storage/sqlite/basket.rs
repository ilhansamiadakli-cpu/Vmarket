use super::{
    load_products_with_offers, load_products_without_offers, map_db_err, now_rfc3339,
    row_to_basket_item, SqliteRepository,
};
use crate::domain::models::{
    BasketItem, BasketItemView, OptimizerSettings, ProductWithOffers,
};
use crate::domain::normalizer::fold_turkish_ascii;
use crate::error::{AppError, ErrorCode};
use rusqlite::{params, OptionalExtension};
use std::collections::{HashMap, HashSet};
use ulid::Ulid;

impl SqliteRepository {
    pub(super) async fn list_basket_items_impl(
        &self,
        location_profile_id: Option<&str>,
    ) -> Result<Vec<BasketItemView>, AppError> {
        let profile_id = location_profile_id.map(str::to_string);
        self.run_blocking(move |conn| {
            let mut stmt = conn
                .prepare(
                    "SELECT id, product_key, quantity, note, is_checked, sort_order, created_at, updated_at
                     FROM basket_items
                     ORDER BY is_checked ASC, sort_order ASC, created_at ASC",
                )
                .map_err(map_db_err)?;

            let rows = stmt
                .query_map([], row_to_basket_item)
                .map_err(map_db_err)?;

            let mut items = Vec::new();
            for row in rows {
                items.push(row.map_err(map_db_err)?);
            }

            if items.is_empty() {
                return Ok(Vec::new());
            }

            let keys: Vec<String> = items.iter().map(|i| i.product_key.clone()).collect();
            let loaded = match profile_id.as_deref() {
                Some(pid) => load_products_with_offers(conn, &keys, pid)?,
                None => load_products_without_offers(conn, &keys)?,
            };

            let mut by_key: HashMap<String, ProductWithOffers> = loaded
                .into_iter()
                .map(|p| (p.product.product_key.clone(), p))
                .collect();

            let mut views = Vec::with_capacity(items.len());
            for item in items {
                if let Some(pwo) = by_key.remove(&item.product_key) {
                    views.push(BasketItemView {
                        item,
                        product: pwo.product,
                        offers: pwo.offers,
                        aktuel_badges: Vec::new(),
                    });
                }
            }
            Ok(views)
        })
        .await
    }


    pub(super) async fn add_basket_item_impl(
        &self,
        product_key: &str,
        quantity: u32,
        note: Option<&str>,
    ) -> Result<BasketItem, AppError> {
        let product_key = product_key.trim().to_string();
        let clamped_qty = quantity.clamp(1, 99);
        let note = note
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);

        self.run_blocking(move |conn| {
            let product_title: Option<String> = conn
                .query_row(
                    "SELECT title FROM products WHERE product_key = ?1",
                    params![product_key],
                    |row| row.get(0),
                )
                .optional()
                .map_err(map_db_err)?;

            let Some(product_title) = product_title else {
                return Err(AppError::new(
                    ErrorCode::OptPartialStock,
                    "Secilen urun yerel katalogda bulunamadi",
                    false,
                )
                .with_source("sqlite"));
            };

            let next_sort: i64 = conn
                .query_row(
                    "SELECT COALESCE(MAX(sort_order), -1) + 1 FROM basket_items",
                    [],
                    |row| row.get(0),
                )
                .map_err(map_db_err)?;

            let now = now_rfc3339();
            let id = Ulid::new().to_string();

            conn.execute(
                "INSERT INTO basket_items (
                    id, product_key, quantity, note, is_checked, sort_order, created_at, updated_at
                ) VALUES (?1, ?2, ?3, ?4, 0, ?5, ?6, ?6)
                ON CONFLICT(product_key) DO UPDATE SET
                    quantity = MIN(99, basket_items.quantity + excluded.quantity),
                    note = COALESCE(excluded.note, basket_items.note),
                    is_checked = 0,
                    updated_at = excluded.updated_at",
                params![id, product_key, i64::from(clamped_qty), note, next_sort, now],
            )
            .map_err(map_db_err)?;

            let normalized = fold_turkish_ascii(&product_title);
            if !normalized.is_empty() {
                let _ = conn.execute(
                    "INSERT INTO top_queries (
                        normalized_query, display_label, canonical_product_key,
                        search_count, view_count, is_pinned, last_interacted_at
                    ) VALUES (?1, ?2, ?3, 0, 1, 0, ?4)
                    ON CONFLICT(normalized_query) DO UPDATE SET
                        display_label = excluded.display_label,
                        canonical_product_key = excluded.canonical_product_key,
                        view_count = top_queries.view_count + 1,
                        last_interacted_at = excluded.last_interacted_at",
                    params![normalized, product_title, product_key, now],
                );
            }

            let persisted: BasketItem = conn
                .query_row(
                    "SELECT id, product_key, quantity, note, is_checked, sort_order, created_at, updated_at
                     FROM basket_items
                     WHERE product_key = ?1",
                    params![product_key],
                    row_to_basket_item,
                )
                .map_err(map_db_err)?;

            conn.execute(
                "DELETE FROM sync_tombstones WHERE entity_type = 'basket_item' AND entity_id = ?1",
                params![persisted.id],
            )
            .map_err(map_db_err)?;

            Ok(persisted)
        })
        .await
    }


    pub(super) async fn update_basket_item_impl(
        &self,
        item_id: &str,
        quantity: Option<u32>,
        note: Option<Option<String>>,
        is_checked: Option<bool>,
    ) -> Result<BasketItem, AppError> {
        let item_id = item_id.trim().to_string();
        self.run_blocking(move |conn| {
            let mut current = conn
                .query_row(
                    "SELECT id, product_key, quantity, note, is_checked, sort_order, created_at, updated_at
                     FROM basket_items
                     WHERE id = ?1",
                    params![item_id],
                    row_to_basket_item,
                )
                .optional()
                .map_err(map_db_err)?
                .ok_or_else(|| {
                    AppError::new(
                        ErrorCode::OptPartialStock,
                        "Sepet kalemi bulunamadi",
                        false,
                    )
                    .with_source("sqlite")
                })?;

            if let Some(q) = quantity {
                current.quantity = q.clamp(1, 99);
            }
            if let Some(next_note) = note {
                current.note = next_note
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string);
            }
            if let Some(checked) = is_checked {
                current.is_checked = checked;
            }
            current.updated_at = now_rfc3339();

            conn.execute(
                "UPDATE basket_items
                 SET quantity = ?2,
                     note = ?3,
                     is_checked = ?4,
                     updated_at = ?5
                 WHERE id = ?1",
                params![
                    current.id,
                    i64::from(current.quantity),
                    current.note,
                    if current.is_checked { 1 } else { 0 },
                    current.updated_at
                ],
            )
            .map_err(map_db_err)?;

            Ok(current)
        })
        .await
    }


    pub(super) async fn remove_basket_item_impl(&self, item_id: &str) -> Result<(), AppError> {
        let item_id = item_id.trim().to_string();
        self.run_blocking(move |conn| {
            let tx = conn.transaction().map_err(map_db_err)?;
            let deleted = tx
                .execute("DELETE FROM basket_items WHERE id = ?1", params![item_id])
                .map_err(map_db_err)?;
            if deleted > 0 {
                tx.execute(
                    "INSERT INTO sync_tombstones (entity_type, entity_id, deleted_at)
                     VALUES ('basket_item', ?1, ?2)
                     ON CONFLICT(entity_type, entity_id) DO UPDATE SET
                         deleted_at = MAX(sync_tombstones.deleted_at, excluded.deleted_at)",
                    params![item_id, now_rfc3339()],
                )
                .map_err(map_db_err)?;
            }
            tx.commit().map_err(map_db_err)?;
            Ok(())
        })
        .await
    }


    pub(super) async fn clear_checked_basket_items_impl(&self) -> Result<usize, AppError> {
        self.run_blocking(|conn| {
            let tx = conn.transaction().map_err(map_db_err)?;
            let checked_ids: Vec<String> = {
                let mut stmt = tx
                    .prepare("SELECT id FROM basket_items WHERE is_checked = 1")
                    .map_err(map_db_err)?;
                let rows = stmt
                    .query_map([], |row| row.get::<_, String>(0))
                    .map_err(map_db_err)?;
                let mut ids = Vec::new();
                for row in rows {
                    ids.push(row.map_err(map_db_err)?);
                }
                ids
            };
            let deleted = tx
                .execute("DELETE FROM basket_items WHERE is_checked = 1", [])
                .map_err(map_db_err)?;
            let now = now_rfc3339();
            for id in checked_ids {
                tx.execute(
                    "INSERT INTO sync_tombstones (entity_type, entity_id, deleted_at)
                     VALUES ('basket_item', ?1, ?2)
                     ON CONFLICT(entity_type, entity_id) DO UPDATE SET
                         deleted_at = MAX(sync_tombstones.deleted_at, excluded.deleted_at)",
                    params![id, now],
                )
                .map_err(map_db_err)?;
            }
            tx.commit().map_err(map_db_err)?;
            Ok(deleted)
        })
        .await
    }


    pub(super) async fn get_optimizer_settings_impl(&self) -> Result<OptimizerSettings, AppError> {
        self.run_blocking(|conn| {
            let found = conn
                .query_row(
                    "SELECT max_stores, min_savings_try, updated_at
                     FROM optimizer_settings
                     WHERE id = 'default'",
                    [],
                    |row| {
                        Ok(OptimizerSettings {
                            max_stores: row.get::<_, i64>(0)?.clamp(1, 4) as u32,
                            min_savings_try: row.get::<_, f64>(1)?.max(0.0),
                            updated_at: row.get(2)?,
                        })
                    },
                )
                .optional()
                .map_err(map_db_err)?;

            Ok(found.unwrap_or_else(|| OptimizerSettings {
                max_stores: 2,
                min_savings_try: 50.0,
                updated_at: now_rfc3339(),
            }))
        })
        .await
    }


    pub(super) async fn save_optimizer_settings_impl(
        &self,
        settings: OptimizerSettings,
    ) -> Result<OptimizerSettings, AppError> {
        let normalized = OptimizerSettings {
            max_stores: settings.max_stores.clamp(1, 4),
            min_savings_try: if settings.min_savings_try.is_finite() {
                settings.min_savings_try.max(0.0)
            } else {
                50.0
            },
            updated_at: if settings.updated_at.trim().is_empty() {
                now_rfc3339()
            } else {
                settings.updated_at
            },
        };

        self.run_blocking(move |conn| {
            conn.execute(
                "INSERT INTO optimizer_settings (id, max_stores, min_savings_try, updated_at)
                 VALUES ('default', ?1, ?2, ?3)
                 ON CONFLICT(id) DO UPDATE SET
                     max_stores = excluded.max_stores,
                     min_savings_try = excluded.min_savings_try,
                     updated_at = excluded.updated_at",
                params![
                    i64::from(normalized.max_stores),
                    normalized.min_savings_try,
                    normalized.updated_at
                ],
            )
            .map_err(map_db_err)?;
            Ok(normalized)
        })
        .await
    }


    pub(super) async fn get_profile_catalog_offers_impl(
        &self,
        location_profile_id: &str,
        categories: &[String],
        product_keys: &[String],
    ) -> Result<Vec<ProductWithOffers>, AppError> {
        let location_profile_id = location_profile_id.to_string();
        let folded_categories: HashSet<String> = categories
            .iter()
            .map(|c| fold_turkish_ascii(c))
            .filter(|c| !c.is_empty())
            .collect();
        let target_keys: HashSet<String> = product_keys.iter().cloned().collect();

        if folded_categories.is_empty() && target_keys.is_empty() {
            return Ok(Vec::new());
        }

        self.run_blocking(move |conn| {
            // Aktif profildeki subelerde en az bir fiyat gozlemi olan urunleri al ve Rust tarafinda
            // Turkce-katlanmis kategori veya product_key ile filtrele.
            let mut stmt = conn
                .prepare(
                    "SELECT DISTINCT p.product_key, p.canonical_category
                     FROM products p
                     JOIN price_history ph ON ph.product_key = p.product_key
                     JOIN stores s ON s.id = ph.store_id
                     WHERE s.location_profile_id = ?1",
                )
                .map_err(map_db_err)?;

            let rows = stmt
                .query_map(params![location_profile_id], |row| {
                    Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?))
                })
                .map_err(map_db_err)?;

            let mut matched_keys = Vec::new();
            for row in rows {
                let (pkey, cat) = row.map_err(map_db_err)?;
                let key_match = target_keys.contains(&pkey);
                let cat_match = cat
                    .as_deref()
                    .map(fold_turkish_ascii)
                    .map(|folded| folded_categories.contains(&folded))
                    .unwrap_or(false);
                if key_match || cat_match {
                    matched_keys.push(pkey);
                }
            }

            load_products_with_offers(conn, &matched_keys, &location_profile_id)
        })
        .await
    }

}
