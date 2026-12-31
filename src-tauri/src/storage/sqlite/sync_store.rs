use super::{
    deactivate_all_profiles, map_db_err, row_to_basket_item, row_to_location_profile,
    row_to_product, SqliteRepository,
};
use crate::domain::models::{
    BasketTemplateSyncItem, BasketTemplateSyncRecord, MarketChain, OptimizerSettings,
    PriceHistoryPoint, Store, SyncChangeSet, SyncStateRecord, SyncTombstone, TopQueryItem,
    UnitPriceBasis,
};
use crate::error::AppError;
use rusqlite::{params, OptionalExtension};
use std::collections::{HashMap, HashSet};

impl SqliteRepository {
    pub(super) async fn get_sync_state_impl(&self) -> Result<SyncStateRecord, AppError> {
        self.run_blocking(|conn| {
            let found = conn
                .query_row(
                    "SELECT last_pushed_at, last_pulled_at, last_pulled_rev, last_synced_at,
                            last_error_code, last_error_message
                     FROM sync_state
                     WHERE id = 'default'",
                    [],
                    |row| {
                        Ok(SyncStateRecord {
                            last_pushed_at: row.get(0)?,
                            last_pulled_at: row.get(1)?,
                            last_pulled_rev: row.get::<_, i64>(2)?.max(0),
                            last_synced_at: row.get(3)?,
                            last_error_code: row.get(4)?,
                            last_error_message: row.get(5)?,
                        })
                    },
                )
                .optional()
                .map_err(map_db_err)?;
            Ok(found.unwrap_or_default())
        })
        .await
    }


    pub(super) async fn put_sync_state_impl(&self, state: &SyncStateRecord) -> Result<(), AppError> {
        let state = state.clone();
        self.run_blocking(move |conn| {
            conn.execute(
                "INSERT INTO sync_state (
                    id, last_pushed_at, last_pulled_at, last_pulled_rev, last_synced_at,
                    last_error_code, last_error_message
                 ) VALUES ('default', ?1, ?2, ?3, ?4, ?5, ?6)
                 ON CONFLICT(id) DO UPDATE SET
                     last_pushed_at = excluded.last_pushed_at,
                     last_pulled_at = excluded.last_pulled_at,
                     last_pulled_rev = excluded.last_pulled_rev,
                     last_synced_at = excluded.last_synced_at,
                     last_error_code = excluded.last_error_code,
                     last_error_message = excluded.last_error_message",
                params![
                    state.last_pushed_at,
                    state.last_pulled_at,
                    state.last_pulled_rev.max(0),
                    state.last_synced_at,
                    state.last_error_code,
                    state.last_error_message
                ],
            )
            .map_err(map_db_err)?;
            Ok(())
        })
        .await
    }


    pub(super) async fn collect_sync_changes_since_impl(
        &self,
        since_iso: Option<&str>,
    ) -> Result<SyncChangeSet, AppError> {
        let since = since_iso.unwrap_or("").to_string();
        self.run_blocking(move |conn| {
            let mut changes = SyncChangeSet::default();
            let mut needed_products: HashSet<String> = HashSet::new();
            let mut needed_stores: HashSet<String> = HashSet::new();

            // 1. Konum profilleri
            {
                let mut stmt = conn
                    .prepare(
                        "SELECT id, label, city, district, latitude, longitude, radius_km,
                                is_active, created_at, updated_at
                         FROM location_profiles
                         WHERE ?1 = '' OR updated_at >= ?1
                         ORDER BY updated_at ASC",
                    )
                    .map_err(map_db_err)?;
                let rows = stmt
                    .query_map(params![since], row_to_location_profile)
                    .map_err(map_db_err)?;
                for row in rows {
                    changes.location_profiles.push(row.map_err(map_db_err)?);
                }
            }

            // 2. Sepet kalemleri
            {
                let mut stmt = conn
                    .prepare(
                        "SELECT id, product_key, quantity, note, is_checked, sort_order, created_at, updated_at
                         FROM basket_items
                         WHERE ?1 = '' OR updated_at >= ?1
                         ORDER BY updated_at ASC",
                    )
                    .map_err(map_db_err)?;
                let rows = stmt
                    .query_map(params![since], row_to_basket_item)
                    .map_err(map_db_err)?;
                for row in rows {
                    let item = row.map_err(map_db_err)?;
                    needed_products.insert(item.product_key.clone());
                    changes.basket_items.push(item);
                }
            }

            // 2b. Sepet sablonlari ve alt kalemleri (sablon duzeyinde snapshot)
            {
                let mut tpl_stmt = conn
                    .prepare(
                        "SELECT id, name, sort_order, created_at, updated_at
                         FROM basket_templates
                         WHERE ?1 = '' OR updated_at >= ?1
                         ORDER BY updated_at ASC, id ASC",
                    )
                    .map_err(map_db_err)?;
                let tpl_rows = tpl_stmt
                    .query_map(params![since], |row| {
                        Ok(BasketTemplateSyncRecord {
                            id: row.get(0)?,
                            name: row.get(1)?,
                            sort_order: row.get(2)?,
                            created_at: row.get(3)?,
                            updated_at: row.get(4)?,
                            items: Vec::new(),
                        })
                    })
                    .map_err(map_db_err)?;
                for row in tpl_rows {
                    changes.basket_templates.push(row.map_err(map_db_err)?);
                }

                if !changes.basket_templates.is_empty() {
                    let mut items_by_tpl: HashMap<String, Vec<BasketTemplateSyncItem>> =
                        HashMap::new();
                    let mut item_stmt = conn
                        .prepare(
                            "SELECT id, template_id, product_key, quantity, note, sort_order
                             FROM basket_template_items
                             ORDER BY template_id ASC, sort_order ASC, id ASC",
                        )
                        .map_err(map_db_err)?;
                    let item_rows = item_stmt
                        .query_map([], |row| {
                            Ok(BasketTemplateSyncItem {
                                id: row.get(0)?,
                                template_id: row.get(1)?,
                                product_key: row.get(2)?,
                                quantity: row.get::<_, i64>(3)?.clamp(1, 99) as u32,
                                note: row.get(4)?,
                                sort_order: row.get(5)?,
                            })
                        })
                        .map_err(map_db_err)?;
                    for row in item_rows {
                        let item = row.map_err(map_db_err)?;
                        items_by_tpl
                            .entry(item.template_id.clone())
                            .or_default()
                            .push(item);
                    }

                    for tpl in &mut changes.basket_templates {
                        if let Some(items) = items_by_tpl.remove(&tpl.id) {
                            for item in &items {
                                needed_products.insert(item.product_key.clone());
                            }
                            tpl.items = items;
                        }
                    }
                }
            }

            // 3. Ilk 20 (yalnizca gercek urunler)
            {
                let mut stmt = conn
                    .prepare(
                        "SELECT normalized_query, display_label, canonical_product_key,
                                search_count, view_count, is_pinned, last_interacted_at
                         FROM top_queries
                         WHERE canonical_product_key IS NOT NULL
                           AND view_count > 0
                           AND (?1 = '' OR last_interacted_at >= ?1)
                         ORDER BY last_interacted_at ASC",
                    )
                    .map_err(map_db_err)?;
                let rows = stmt
                    .query_map(params![since], |row| {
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
                for row in rows {
                    let item = row.map_err(map_db_err)?;
                    if let Some(pk) = &item.canonical_product_key {
                        needed_products.insert(pk.clone());
                    }
                    changes.top_queries.push(item);
                }
            }

            // 4. Optimizasyon ayarlari
            {
                let settings = conn
                    .query_row(
                        "SELECT max_stores, min_savings_try, updated_at
                         FROM optimizer_settings
                         WHERE id = 'default' AND (?1 = '' OR updated_at >= ?1)",
                        params![since],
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
                changes.optimizer_settings = settings;
            }

            // 5. Delta fiyat gecmisi (ilk tam push veya yerelde degisen sync_dirty=1 kayitlar)
            {
                let mut stmt = conn
                    .prepare(
                        "SELECT id, product_key, store_id, chain, price_try,
                                unit_price_try, unit_price_basis, is_discounted,
                                observed_at, last_seen_at, source_adapter
                         FROM price_history
                         WHERE ?1 = '' OR sync_dirty = 1
                         ORDER BY last_seen_at ASC",
                    )
                    .map_err(map_db_err)?;
                let rows = stmt
                    .query_map(params![since], |row| {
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
                for row in rows {
                    let (chain_raw, mut point) = row.map_err(map_db_err)?;
                    if let Some(chain) = MarketChain::from_db_str(&chain_raw) {
                        point.chain = chain;
                        needed_products.insert(point.product_key.clone());
                        needed_stores.insert(point.store_id.clone());
                        changes.price_history.push(point);
                    }
                }
            }

            // 6. Silme kayitlari (tombstones)
            {
                let mut stmt = conn
                    .prepare(
                        "SELECT entity_type, entity_id, deleted_at
                         FROM sync_tombstones
                         WHERE ?1 = '' OR deleted_at >= ?1
                         ORDER BY deleted_at ASC",
                    )
                    .map_err(map_db_err)?;
                let rows = stmt
                    .query_map(params![since], |row| {
                        Ok(SyncTombstone {
                            entity_type: row.get(0)?,
                            entity_id: row.get(1)?,
                            deleted_at: row.get(2)?,
                        })
                    })
                    .map_err(map_db_err)?;
                for row in rows {
                    changes.tombstones.push(row.map_err(map_db_err)?);
                }
            }

            // 7. Bagli products ust satirlari (FK butunlugu icin)
            for key in needed_products {
                let prod = conn
                    .query_row(
                        "SELECT product_key, barcode, title, brand, canonical_name, canonical_category,
                                unit_type, net_quantity, pack_count, image_url, source_adapter,
                                first_seen_at, updated_at
                         FROM products
                         WHERE product_key = ?1",
                        params![key],
                        row_to_product,
                    )
                    .optional()
                    .map_err(map_db_err)?;
                if let Some(p) = prod {
                    changes.products.push(p);
                }
            }

            // 8. Bagli stores ust satirlari (FK butunlugu icin)
            for sid in needed_stores {
                let found = conn
                    .query_row(
                        "SELECT id, chain, branch_name, address, latitude, longitude,
                                location_profile_id, source_adapter, updated_at
                         FROM stores
                         WHERE id = ?1",
                        params![sid],
                        |row| {
                            let chain_raw: String = row.get(1)?;
                            Ok((
                                chain_raw,
                                Store {
                                    id: row.get(0)?,
                                    chain: MarketChain::A101,
                                    branch_name: row.get(2)?,
                                    address: row.get(3)?,
                                    latitude: row.get(4)?,
                                    longitude: row.get(5)?,
                                    location_profile_id: row.get(6)?,
                                    source_adapter: row.get(7)?,
                                    updated_at: row.get(8)?,
                                },
                            ))
                        },
                    )
                    .optional()
                    .map_err(map_db_err)?;
                if let Some((chain_raw, mut store)) = found {
                    if let Some(chain) = MarketChain::from_db_str(&chain_raw) {
                        store.chain = chain;
                        changes.stores.push(store);
                    }
                }
            }

            Ok(changes)
        })
        .await
    }


    pub(super) async fn mark_price_history_synced_impl(
        &self,
        synced: &[PriceHistoryPoint],
    ) -> Result<usize, AppError> {
        if synced.is_empty() {
            return Ok(0);
        }
        let targets: Vec<(String, String, i64)> = synced
            .iter()
            .map(|ph| {
                (
                    ph.id.clone(),
                    ph.last_seen_at.clone(),
                    if ph.is_discounted { 1 } else { 0 },
                )
            })
            .collect();
        self.run_blocking(move |conn| {
            let tx = conn.transaction().map_err(map_db_err)?;
            let mut cleared = 0usize;
            for (id, last_seen_at, is_discounted) in targets {
                // Push sirasinda ayni satir yerelde yeniden guncellendiyse sync_dirty=1 korunur.
                let rows = tx
                    .execute(
                        "UPDATE price_history
                         SET sync_dirty = 0
                         WHERE id = ?1
                           AND last_seen_at = ?2
                           AND is_discounted = ?3",
                        params![id, last_seen_at, is_discounted],
                    )
                    .map_err(map_db_err)?;
                cleared += rows;
            }
            tx.commit().map_err(map_db_err)?;
            Ok(cleared)
        })
        .await
    }

    pub(super) async fn apply_remote_sync_changes_impl(&self, changes: &SyncChangeSet) -> Result<usize, AppError> {
        let changes = changes.clone();
        self.run_blocking(move |conn| {
            let tx = conn.transaction().map_err(map_db_err)?;
            let mut applied = 0_usize;

            // 1. Products (ON CONFLICT DO UPDATE, asla INSERT OR REPLACE degil)
            for p in &changes.products {
                let rows = tx
                    .execute(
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
                             updated_at = excluded.updated_at
                         WHERE excluded.updated_at >= products.updated_at",
                        params![
                            p.product_key,
                            p.barcode,
                            p.title,
                            p.brand,
                            p.canonical_name,
                            p.canonical_category,
                            p.unit_type.as_db_str(),
                            p.net_quantity,
                            i64::from(p.pack_count.max(1)),
                            p.image_url,
                            p.source_adapter,
                            p.first_seen_at,
                            p.updated_at
                        ],
                    )
                    .map_err(map_db_err)?;
                applied += rows;
            }

            // 2. Location profiles (stores oncesinde uygulanir; tombstone ve tek aktif profil guvenligi)
            for lp in &changes.location_profiles {
                let tomb_at: Option<String> = tx
                    .query_row(
                        "SELECT deleted_at FROM sync_tombstones WHERE entity_type = 'location_profile' AND entity_id = ?1",
                        params![lp.id],
                        |r| r.get(0),
                    )
                    .optional()
                    .map_err(map_db_err)?;
                if tomb_at.as_deref().is_some_and(|d| d > lp.updated_at.as_str()) {
                    continue;
                }

                let existing_updated: Option<String> = tx
                    .query_row(
                        "SELECT updated_at FROM location_profiles WHERE id = ?1",
                        params![lp.id],
                        |r| r.get(0),
                    )
                    .optional()
                    .map_err(map_db_err)?;
                if existing_updated
                    .as_deref()
                    .is_some_and(|u| u > lp.updated_at.as_str())
                {
                    continue;
                }

                let current_active: Option<(String, String)> = tx
                    .query_row(
                        "SELECT id, updated_at FROM location_profiles WHERE is_active = 1 LIMIT 1",
                        [],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                    .optional()
                    .map_err(map_db_err)?;

                let desired_active = match (&current_active, lp.is_active) {
                    (None, _) => true,
                    (Some((aid, _)), true) if aid == &lp.id => true,
                    (Some((_, a_updated)), true) if lp.updated_at >= *a_updated => {
                        deactivate_all_profiles(&tx)?;
                        true
                    }
                    _ => false,
                };

                let rows = tx
                    .execute(
                        "INSERT INTO location_profiles (
                            id, label, city, district, latitude, longitude, radius_km,
                            is_active, created_at, updated_at
                         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
                         ON CONFLICT(id) DO UPDATE SET
                             label = excluded.label,
                             city = excluded.city,
                             district = excluded.district,
                             latitude = excluded.latitude,
                             longitude = excluded.longitude,
                             radius_km = excluded.radius_km,
                             is_active = excluded.is_active,
                             updated_at = excluded.updated_at",
                        params![
                            lp.id,
                            lp.label,
                            lp.city,
                            lp.district,
                            lp.latitude,
                            lp.longitude,
                            lp.radius_km,
                            if desired_active { 1 } else { 0 },
                            lp.created_at,
                            lp.updated_at
                        ],
                    )
                    .map_err(map_db_err)?;
                applied += rows;
            }

            // 3. Stores (profiller artikk yerelde mevcut; tek sorguda dogrulanmis location_profile_id + LWW)
            for s in &changes.stores {
                let resolved_profile_id = match s.location_profile_id.as_deref() {
                    Some(pid) => tx
                        .query_row(
                            "SELECT id FROM location_profiles WHERE id = ?1",
                            params![pid],
                            |r| r.get::<_, String>(0),
                        )
                        .optional()
                        .map_err(map_db_err)?,
                    None => None,
                };

                let rows = tx
                    .execute(
                        "INSERT INTO stores (
                            id, chain, branch_name, address, latitude, longitude,
                            location_profile_id, source_adapter, updated_at
                         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
                         ON CONFLICT(id) DO UPDATE SET
                             chain = excluded.chain,
                             branch_name = excluded.branch_name,
                             address = COALESCE(excluded.address, stores.address),
                             latitude = COALESCE(excluded.latitude, stores.latitude),
                             longitude = COALESCE(excluded.longitude, stores.longitude),
                             location_profile_id = COALESCE(excluded.location_profile_id, stores.location_profile_id),
                             source_adapter = excluded.source_adapter,
                             updated_at = excluded.updated_at
                         WHERE excluded.updated_at >= stores.updated_at",
                        params![
                            s.id,
                            s.chain.as_db_str(),
                            s.branch_name,
                            s.address,
                            s.latitude,
                            s.longitude,
                            resolved_profile_id,
                            s.source_adapter,
                            s.updated_at
                        ],
                    )
                    .map_err(map_db_err)?;
                applied += rows;
            }

            // 4. Basket items (tombstone ve UNIQUE(product_key) guvenligi)
            for bi in &changes.basket_items {
                let tomb_at: Option<String> = tx
                    .query_row(
                        "SELECT deleted_at FROM sync_tombstones WHERE entity_type = 'basket_item' AND entity_id = ?1",
                        params![bi.id],
                        |r| r.get(0),
                    )
                    .optional()
                    .map_err(map_db_err)?;
                if tomb_at.as_deref().is_some_and(|d| d > bi.updated_at.as_str()) {
                    continue;
                }

                let prod_exists: Option<String> = tx
                    .query_row(
                        "SELECT product_key FROM products WHERE product_key = ?1",
                        params![bi.product_key],
                        |r| r.get(0),
                    )
                    .optional()
                    .map_err(map_db_err)?;
                if prod_exists.is_none() {
                    continue;
                }

                let existing_by_key: Option<(String, String)> = tx
                    .query_row(
                        "SELECT id, updated_at FROM basket_items WHERE product_key = ?1",
                        params![bi.product_key],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                    .optional()
                    .map_err(map_db_err)?;

                if let Some((existing_id, existing_updated)) = existing_by_key {
                    if existing_id != bi.id {
                        if (bi.updated_at.as_str(), bi.id.as_str())
                            < (existing_updated.as_str(), existing_id.as_str())
                        {
                            continue;
                        }
                        let rows = tx
                            .execute(
                                "UPDATE basket_items
                                 SET id = ?2,
                                     quantity = ?3,
                                     note = ?4,
                                     is_checked = ?5,
                                     sort_order = ?6,
                                     updated_at = ?7
                                 WHERE id = ?1",
                                params![
                                    existing_id,
                                    bi.id,
                                    i64::from(bi.quantity.clamp(1, 99)),
                                    bi.note,
                                    if bi.is_checked { 1 } else { 0 },
                                    bi.sort_order,
                                    bi.updated_at
                                ],
                            )
                            .map_err(map_db_err)?;
                        applied += rows;
                    } else {
                        let rows = tx
                            .execute(
                                "UPDATE basket_items
                                 SET quantity = ?2,
                                     note = ?3,
                                     is_checked = ?4,
                                     sort_order = ?5,
                                     updated_at = ?6
                                 WHERE id = ?1 AND updated_at <= ?6",
                                params![
                                    existing_id,
                                    i64::from(bi.quantity.clamp(1, 99)),
                                    bi.note,
                                    if bi.is_checked { 1 } else { 0 },
                                    bi.sort_order,
                                    bi.updated_at
                                ],
                            )
                            .map_err(map_db_err)?;
                        applied += rows;
                    }
                } else {
                    let rows = tx
                        .execute(
                            "INSERT INTO basket_items (
                                id, product_key, quantity, note, is_checked, sort_order, created_at, updated_at
                             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
                             ON CONFLICT(id) DO UPDATE SET
                                 quantity = excluded.quantity,
                                 note = excluded.note,
                                 is_checked = excluded.is_checked,
                                 sort_order = excluded.sort_order,
                                 updated_at = excluded.updated_at
                             WHERE excluded.updated_at >= basket_items.updated_at",
                            params![
                                bi.id,
                                bi.product_key,
                                i64::from(bi.quantity.clamp(1, 99)),
                                bi.note,
                                if bi.is_checked { 1 } else { 0 },
                                bi.sort_order,
                                bi.created_at,
                                bi.updated_at
                            ],
                        )
                        .map_err(map_db_err)?;
                    applied += rows;
                }
            }

            // 4b. Basket templates (sablon duzeyinde LWW snapshot + alt kalem yenileme)
            for tpl in &changes.basket_templates {
                let tomb_at: Option<String> = tx
                    .query_row(
                        "SELECT deleted_at FROM sync_tombstones WHERE entity_type = 'basket_template' AND entity_id = ?1",
                        params![tpl.id],
                        |r| r.get(0),
                    )
                    .optional()
                    .map_err(map_db_err)?;
                if tomb_at.as_deref().is_some_and(|d| d > tpl.updated_at.as_str()) {
                    continue;
                }

                let existing_updated: Option<String> = tx
                    .query_row(
                        "SELECT updated_at FROM basket_templates WHERE id = ?1",
                        params![tpl.id],
                        |r| r.get(0),
                    )
                    .optional()
                    .map_err(map_db_err)?;
                if existing_updated
                    .as_deref()
                    .is_some_and(|u| u > tpl.updated_at.as_str())
                {
                    continue;
                }

                let rows = tx
                    .execute(
                        "INSERT INTO basket_templates (
                            id, name, sort_order, created_at, updated_at
                         ) VALUES (?1, ?2, ?3, ?4, ?5)
                         ON CONFLICT(id) DO UPDATE SET
                             name = excluded.name,
                             sort_order = excluded.sort_order,
                             updated_at = excluded.updated_at
                         WHERE excluded.updated_at >= basket_templates.updated_at",
                        params![
                            tpl.id,
                            tpl.name,
                            tpl.sort_order,
                            tpl.created_at,
                            tpl.updated_at
                        ],
                    )
                    .map_err(map_db_err)?;
                applied += rows;

                tx.execute(
                    "DELETE FROM basket_template_items WHERE template_id = ?1",
                    params![tpl.id],
                )
                .map_err(map_db_err)?;

                for item in &tpl.items {
                    let prod_exists: Option<String> = tx
                        .query_row(
                            "SELECT product_key FROM products WHERE product_key = ?1",
                            params![item.product_key],
                            |r| r.get(0),
                        )
                        .optional()
                        .map_err(map_db_err)?;
                    if prod_exists.is_none() {
                        continue;
                    }
                    let item_rows = tx
                        .execute(
                            "INSERT INTO basket_template_items (
                                id, template_id, product_key, quantity, note, sort_order
                             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                             ON CONFLICT(template_id, product_key) DO UPDATE SET
                                 quantity = excluded.quantity,
                                 note = excluded.note,
                                 sort_order = excluded.sort_order",
                            params![
                                item.id,
                                tpl.id,
                                item.product_key,
                                i64::from(item.quantity.clamp(1, 99)),
                                item.note,
                                item.sort_order
                            ],
                        )
                        .map_err(map_db_err)?;
                    applied += item_rows;
                }
            }

            // 5. Top queries (yalnizca gercek urunler)
            for tq in &changes.top_queries {
                let Some(pk) = tq.canonical_product_key.as_deref() else {
                    continue;
                };
                if tq.view_count == 0 {
                    continue;
                }
                let prod_exists: Option<String> = tx
                    .query_row(
                        "SELECT product_key FROM products WHERE product_key = ?1",
                        params![pk],
                        |r| r.get(0),
                    )
                    .optional()
                    .map_err(map_db_err)?;
                if prod_exists.is_none() {
                    continue;
                }
                let rows = tx
                    .execute(
                        "INSERT INTO top_queries (
                            normalized_query, display_label, canonical_product_key,
                            search_count, view_count, is_pinned, last_interacted_at
                         ) VALUES (?1, ?2, ?3, 0, ?4, ?5, ?6)
                         ON CONFLICT(normalized_query) DO UPDATE SET
                             display_label = CASE WHEN excluded.last_interacted_at >= top_queries.last_interacted_at
                                 THEN excluded.display_label ELSE top_queries.display_label END,
                             canonical_product_key = COALESCE(excluded.canonical_product_key, top_queries.canonical_product_key),
                             view_count = MAX(top_queries.view_count, excluded.view_count),
                             is_pinned = CASE WHEN excluded.last_interacted_at >= top_queries.last_interacted_at
                                 THEN excluded.is_pinned ELSE top_queries.is_pinned END,
                             last_interacted_at = MAX(top_queries.last_interacted_at, excluded.last_interacted_at)",
                        params![
                            tq.normalized_query,
                            tq.display_label,
                            pk,
                            tq.view_count as i64,
                            if tq.is_pinned { 1 } else { 0 },
                            tq.last_interacted_at
                        ],
                    )
                    .map_err(map_db_err)?;
                applied += rows;
            }

            // 6. Optimizer settings (LWW)
            if let Some(opt) = &changes.optimizer_settings {
                let rows = tx
                    .execute(
                        "INSERT INTO optimizer_settings (id, max_stores, min_savings_try, updated_at)
                         VALUES ('default', ?1, ?2, ?3)
                         ON CONFLICT(id) DO UPDATE SET
                             max_stores = excluded.max_stores,
                             min_savings_try = excluded.min_savings_try,
                             updated_at = excluded.updated_at
                         WHERE excluded.updated_at >= optimizer_settings.updated_at",
                        params![
                            i64::from(opt.max_stores.clamp(1, 4)),
                            opt.min_savings_try.max(0.0),
                            opt.updated_at
                        ],
                    )
                    .map_err(map_db_err)?;
                applied += rows;
            }

            // 7. Delta price_history (append-only merge)
            for ph in &changes.price_history {
                let fk_ok: Option<i64> = tx
                    .query_row(
                        "SELECT 1 FROM products p JOIN stores s ON s.id = ?2 WHERE p.product_key = ?1",
                        params![ph.product_key, ph.store_id],
                        |r| r.get(0),
                    )
                    .optional()
                    .map_err(map_db_err)?;
                if fk_ok.is_none() {
                    continue;
                }

                let by_id: Option<String> = tx
                    .query_row(
                        "SELECT last_seen_at FROM price_history WHERE id = ?1",
                        params![ph.id],
                        |r| r.get(0),
                    )
                    .optional()
                    .map_err(map_db_err)?;
                if let Some(existing_last_seen) = by_id {
                    if ph.last_seen_at > existing_last_seen {
                        let rows = tx
                            .execute(
                                "UPDATE price_history
                                 SET last_seen_at = ?2,
                                     is_discounted = ?3,
                                     unit_price_try = COALESCE(?4, unit_price_try),
                                     unit_price_basis = COALESCE(?5, unit_price_basis)
                                 WHERE id = ?1",
                                params![
                                    ph.id,
                                    ph.last_seen_at,
                                    if ph.is_discounted { 1 } else { 0 },
                                    ph.unit_price_try,
                                    ph.unit_price_basis.map(UnitPriceBasis::as_db_str)
                                ],
                            )
                            .map_err(map_db_err)?;
                        applied += rows;
                    }
                    continue;
                }

                let same_obs: Option<(String, String)> = tx
                    .query_row(
                        "SELECT id, last_seen_at
                         FROM price_history
                         WHERE product_key = ?1 AND store_id = ?2
                           AND ABS(price_try - ?3) < 0.005
                           AND observed_at = ?4
                         LIMIT 1",
                        params![ph.product_key, ph.store_id, ph.price_try, ph.observed_at],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                    .optional()
                    .map_err(map_db_err)?;

                if let Some((existing_id, existing_last_seen)) = same_obs {
                    if ph.last_seen_at > existing_last_seen {
                        let rows = tx
                            .execute(
                                "UPDATE price_history
                                 SET last_seen_at = ?2,
                                     is_discounted = ?3,
                                     unit_price_try = COALESCE(?4, unit_price_try),
                                     unit_price_basis = COALESCE(?5, unit_price_basis)
                                 WHERE id = ?1",
                                params![
                                    existing_id,
                                    ph.last_seen_at,
                                    if ph.is_discounted { 1 } else { 0 },
                                    ph.unit_price_try,
                                    ph.unit_price_basis.map(UnitPriceBasis::as_db_str)
                                ],
                            )
                            .map_err(map_db_err)?;
                        applied += rows;
                    }
                } else {
                    let rows = tx
                        .execute(
                            "INSERT OR IGNORE INTO price_history (
                                id, product_key, store_id, chain, price_try,
                                unit_price_try, unit_price_basis, is_discounted,
                                observed_at, last_seen_at, source_adapter, sync_dirty
                             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, 0)",
                            params![
                                ph.id,
                                ph.product_key,
                                ph.store_id,
                                ph.chain.as_db_str(),
                                ph.price_try,
                                ph.unit_price_try,
                                ph.unit_price_basis.map(UnitPriceBasis::as_db_str),
                                if ph.is_discounted { 1 } else { 0 },
                                ph.observed_at,
                                ph.last_seen_at,
                                ph.source_adapter
                            ],
                        )
                        .map_err(map_db_err)?;
                    applied += rows;
                }
            }

            // 8. Tombstones (silme yayilimi)
            for t in &changes.tombstones {
                tx.execute(
                    "INSERT INTO sync_tombstones (entity_type, entity_id, deleted_at)
                     VALUES (?1, ?2, ?3)
                     ON CONFLICT(entity_type, entity_id) DO UPDATE SET
                         deleted_at = MAX(sync_tombstones.deleted_at, excluded.deleted_at)",
                    params![t.entity_type, t.entity_id, t.deleted_at],
                )
                .map_err(map_db_err)?;

                match t.entity_type.as_str() {
                    "location_profile" => {
                        let was_active: Option<i64> = tx
                            .query_row(
                                "SELECT is_active FROM location_profiles WHERE id = ?1 AND updated_at <= ?2",
                                params![t.entity_id, t.deleted_at],
                                |r| r.get(0),
                            )
                            .optional()
                            .map_err(map_db_err)?;
                        let del = tx
                            .execute(
                                "DELETE FROM location_profiles WHERE id = ?1 AND updated_at <= ?2",
                                params![t.entity_id, t.deleted_at],
                            )
                            .map_err(map_db_err)?;
                        applied += del;
                        if was_active == Some(1) {
                            let next_id: Option<String> = tx
                                .query_row(
                                    "SELECT id FROM location_profiles ORDER BY updated_at DESC LIMIT 1",
                                    [],
                                    |r| r.get(0),
                                )
                                .optional()
                                .map_err(map_db_err)?;
                            if let Some(nid) = next_id {
                                tx.execute(
                                    "UPDATE location_profiles SET is_active = 1 WHERE id = ?1",
                                    params![nid],
                                )
                                .map_err(map_db_err)?;
                            }
                        }
                    }
                    "basket_item" => {
                        let del = tx
                            .execute(
                                "DELETE FROM basket_items WHERE id = ?1 AND updated_at <= ?2",
                                params![t.entity_id, t.deleted_at],
                            )
                            .map_err(map_db_err)?;
                        applied += del;
                    }
                    "basket_template" => {
                        let del = tx
                            .execute(
                                "DELETE FROM basket_templates WHERE id = ?1 AND updated_at <= ?2",
                                params![t.entity_id, t.deleted_at],
                            )
                            .map_err(map_db_err)?;
                        applied += del;
                    }
                    _ => {}
                }
            }

            tx.commit().map_err(map_db_err)?;
            Ok(applied)
        })
        .await
    }
}
