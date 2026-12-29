use super::{
    map_db_err, now_rfc3339, row_to_basket_item, row_to_location_profile, row_to_product,
    SqliteRepository,
};
use crate::domain::models::{
    BackupImportMode, BackupImportSummary, BasketTemplateItemView, BasketTemplateView,
    LocalBackupPayload, OptimizerSettings, TopQueryItem,
};
use crate::error::{AppError, ErrorCode};
use chrono::{DateTime, Duration, SecondsFormat, Utc};
use rusqlite::{params, OptionalExtension, TransactionBehavior};
use std::collections::{HashMap, HashSet};

pub const LOCAL_BACKUP_SCHEMA_VERSION: u32 = 1;
pub const LOCAL_BACKUP_APP_NAME: &str = "Vmarket";

/// Geri yuklenen kaydin updated_at degerinin mevcut bir silme (tombstone) kaydindan
/// kesin olarak ileri olmasini saglar (ayni saniyede sil + geri yukle yarisini onler).
fn advance_past_tombstone(base_ts: &str, tomb_deleted_at: Option<&str>) -> String {
    let Some(tomb) = tomb_deleted_at else {
        return base_ts.to_string();
    };
    if base_ts > tomb {
        return base_ts.to_string();
    }
    DateTime::parse_from_rfc3339(tomb)
        .map(|dt| {
            (dt.with_timezone(&Utc) + Duration::seconds(1))
                .to_rfc3339_opts(SecondsFormat::Secs, true)
        })
        .unwrap_or_else(|_| base_ts.to_string())
}

impl SqliteRepository {
    pub(super) async fn export_local_backup_impl(&self) -> Result<LocalBackupPayload, AppError> {
        self.run_blocking(|conn| {
            // 1. Konum profilleri
            let mut prof_stmt = conn
                .prepare(
                    "SELECT id, label, city, district, latitude, longitude, radius_km,
                            is_active, created_at, updated_at
                     FROM location_profiles
                     ORDER BY is_active DESC, created_at ASC",
                )
                .map_err(map_db_err)?;
            let prof_rows = prof_stmt
                .query_map([], row_to_location_profile)
                .map_err(map_db_err)?;
            let mut location_profiles = Vec::new();
            for row in prof_rows {
                location_profiles.push(row.map_err(map_db_err)?);
            }

            // 2. Yalnizca basket_items, basket_template_items ve top_queries tarafindan referans verilen urunler
            let mut prod_stmt = conn
                .prepare(
                    "SELECT product_key, barcode, title, brand, canonical_name, canonical_category,
                            unit_type, net_quantity, pack_count, image_url, source_adapter,
                            first_seen_at, updated_at
                     FROM products
                     WHERE product_key IN (
                         SELECT product_key FROM basket_items
                         UNION
                         SELECT product_key FROM basket_template_items
                         UNION
                         SELECT canonical_product_key FROM top_queries WHERE canonical_product_key IS NOT NULL
                     )
                     ORDER BY product_key ASC",
                )
                .map_err(map_db_err)?;
            let prod_rows = prod_stmt
                .query_map([], row_to_product)
                .map_err(map_db_err)?;
            let mut products = Vec::new();
            for row in prod_rows {
                products.push(row.map_err(map_db_err)?);
            }

            // 3. Aktif Market Defteri kalemleri
            let mut basket_stmt = conn
                .prepare(
                    "SELECT id, product_key, quantity, note, is_checked, sort_order,
                            created_at, updated_at
                     FROM basket_items
                     ORDER BY sort_order ASC, created_at ASC",
                )
                .map_err(map_db_err)?;
            let basket_rows = basket_stmt
                .query_map([], row_to_basket_item)
                .map_err(map_db_err)?;
            let mut basket_items = Vec::new();
            for row in basket_rows {
                basket_items.push(row.map_err(map_db_err)?);
            }

            // 4. Sablonlar ve alt kalemleri
            let mut tpl_stmt = conn
                .prepare(
                    "SELECT id, name, sort_order, created_at, updated_at
                     FROM basket_templates
                     ORDER BY sort_order ASC, created_at ASC",
                )
                .map_err(map_db_err)?;
            let tpl_rows = tpl_stmt
                .query_map([], |row| {
                    Ok(BasketTemplateView {
                        id: row.get(0)?,
                        name: row.get(1)?,
                        sort_order: row.get(2)?,
                        created_at: row.get(3)?,
                        updated_at: row.get(4)?,
                        items: Vec::new(),
                    })
                })
                .map_err(map_db_err)?;
            let mut basket_templates = Vec::new();
            for row in tpl_rows {
                basket_templates.push(row.map_err(map_db_err)?);
            }

            if !basket_templates.is_empty() {
                let mut item_stmt = conn
                    .prepare(
                        "SELECT bti.id, bti.template_id, bti.product_key, p.title, p.brand,
                                bti.quantity, bti.note, bti.sort_order
                         FROM basket_template_items bti
                         JOIN products p ON p.product_key = bti.product_key
                         ORDER BY bti.template_id ASC, bti.sort_order ASC, bti.id ASC",
                    )
                    .map_err(map_db_err)?;
                let item_rows = item_stmt
                    .query_map([], |row| {
                        Ok(BasketTemplateItemView {
                            id: row.get(0)?,
                            template_id: row.get(1)?,
                            product_key: row.get(2)?,
                            title: row.get(3)?,
                            brand: row.get(4)?,
                            quantity: row.get::<_, i64>(5)?.clamp(1, 99) as u32,
                            note: row.get(6)?,
                            sort_order: row.get(7)?,
                        })
                    })
                    .map_err(map_db_err)?;
                let mut items_by_tpl: HashMap<String, Vec<BasketTemplateItemView>> = HashMap::new();
                for row in item_rows {
                    let item = row.map_err(map_db_err)?;
                    items_by_tpl
                        .entry(item.template_id.clone())
                        .or_default()
                        .push(item);
                }
                for tpl in &mut basket_templates {
                    if let Some(items) = items_by_tpl.remove(&tpl.id) {
                        tpl.items = items;
                    }
                }
            }

            // 5. Optimizasyon ayarlari
            let optimizer_settings = conn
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

            // 6. Sik aranan / sabitlenmis sorgular
            let mut tq_stmt = conn
                .prepare(
                    "SELECT normalized_query, display_label, canonical_product_key,
                            search_count, view_count, is_pinned, last_interacted_at
                     FROM top_queries
                     ORDER BY is_pinned DESC, view_count DESC, last_interacted_at DESC",
                )
                .map_err(map_db_err)?;
            let tq_rows = tq_stmt
                .query_map([], |row| {
                    let pinned_int: i64 = row.get(5)?;
                    Ok(TopQueryItem {
                        normalized_query: row.get(0)?,
                        display_label: row.get(1)?,
                        canonical_product_key: row.get(2)?,
                        search_count: row.get::<_, i64>(3)?.max(0) as u64,
                        view_count: row.get::<_, i64>(4)?.max(0) as u64,
                        is_pinned: pinned_int == 1,
                        last_interacted_at: row.get(6)?,
                    })
                })
                .map_err(map_db_err)?;
            let mut top_queries = Vec::new();
            for row in tq_rows {
                top_queries.push(row.map_err(map_db_err)?);
            }

            Ok(LocalBackupPayload {
                schema_version: LOCAL_BACKUP_SCHEMA_VERSION,
                app: LOCAL_BACKUP_APP_NAME.to_string(),
                exported_at: now_rfc3339(),
                location_profiles,
                products,
                basket_items,
                basket_templates,
                optimizer_settings,
                top_queries,
            })
        })
        .await
    }

    pub(super) async fn import_local_backup_impl(
        &self,
        payload: LocalBackupPayload,
        mode: BackupImportMode,
    ) -> Result<BackupImportSummary, AppError> {
        if payload.app != LOCAL_BACKUP_APP_NAME {
            return Err(AppError::new(
                ErrorCode::AdapterSchemaDrift,
                "Bu dosya geçerli bir Vmarket yedeği değil",
                false,
            )
            .with_source("backup"));
        }
        if payload.schema_version != LOCAL_BACKUP_SCHEMA_VERSION {
            return Err(AppError::new(
                ErrorCode::AdapterSchemaDrift,
                format!(
                    "Desteklenmeyen yedek sürümü: v{} (beklenen: v{})",
                    payload.schema_version, LOCAL_BACKUP_SCHEMA_VERSION
                ),
                false,
            )
            .with_source("backup"));
        }

        self.run_blocking(move |conn| {
            let tx = conn
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(map_db_err)?;
            let is_merge = mode == BackupImportMode::Merge;
            let restore_now = now_rfc3339();

            // 1. Urunler (FK hedefi — ON CONFLICT DO UPDATE, INSERT OR REPLACE kullanilmaz)
            let product_sql = if is_merge {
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
                    net_quantity = COALESCE(excluded.net_quantity, products.net_quantity),
                    pack_count = excluded.pack_count,
                    image_url = COALESCE(excluded.image_url, products.image_url),
                    source_adapter = excluded.source_adapter,
                    updated_at = excluded.updated_at
                WHERE excluded.updated_at >= products.updated_at"
            } else {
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
                    net_quantity = COALESCE(excluded.net_quantity, products.net_quantity),
                    pack_count = excluded.pack_count,
                    image_url = COALESCE(excluded.image_url, products.image_url),
                    source_adapter = excluded.source_adapter,
                    updated_at = excluded.updated_at"
            };
            for p in &payload.products {
                tx.execute(
                    product_sql,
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
            }

            // 2. Konum profilleri (mevcut aktif profil varsa tek-aktif kisitini koru)
            let existing_active_count: i64 = tx
                .query_row(
                    "SELECT COUNT(*) FROM location_profiles WHERE is_active = 1",
                    [],
                    |row| row.get(0),
                )
                .map_err(map_db_err)?;
            let has_existing_active = existing_active_count > 0;
            let mut activated_from_backup = false;
            let mut imported_profiles = 0usize;

            let profile_sql = if is_merge {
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
                    updated_at = excluded.updated_at
                WHERE excluded.updated_at >= location_profiles.updated_at"
            } else {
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
                    updated_at = excluded.updated_at"
            };
            for prof in &payload.location_profiles {
                let will_be_active =
                    !has_existing_active && prof.is_active && !activated_from_backup;
                if will_be_active {
                    activated_from_backup = true;
                }
                let exists_locally = tx
                    .query_row(
                        "SELECT 1 FROM location_profiles WHERE id = ?1",
                        params![prof.id],
                        |_| Ok(true),
                    )
                    .optional()
                    .map_err(map_db_err)?
                    .unwrap_or(false);
                let effective_updated_at = if !exists_locally {
                    let tomb_at: Option<String> = tx
                        .query_row(
                            "SELECT deleted_at FROM sync_tombstones WHERE entity_type = 'location_profile' AND entity_id = ?1",
                            params![prof.id],
                            |row| row.get(0),
                        )
                        .optional()
                        .map_err(map_db_err)?;
                    let base_ts = std::cmp::max(restore_now.as_str(), prof.updated_at.as_str());
                    advance_past_tombstone(base_ts, tomb_at.as_deref())
                } else {
                    prof.updated_at.clone()
                };
                let changed = tx
                    .execute(
                        profile_sql,
                        params![
                            prof.id,
                            prof.label,
                            prof.city,
                            prof.district,
                            prof.latitude,
                            prof.longitude,
                            prof.radius_km.clamp(1.0, 50.0),
                            if will_be_active { 1 } else { 0 },
                            prof.created_at,
                            effective_updated_at
                        ],
                    )
                    .map_err(map_db_err)?;
                if changed > 0 {
                    tx.execute(
                        "DELETE FROM sync_tombstones WHERE entity_type = 'location_profile' AND entity_id = ?1",
                        params![prof.id],
                    )
                    .map_err(map_db_err)?;
                    imported_profiles += 1;
                }
            }

            // 3. Aktif Market Defteri ve sablonlar
            // ReplaceBasketAndTemplates modunda mevcut sepet ve sablonlar temizlenir;
            // products, price_history, location_profiles ve top_queries korunur.
            if mode == BackupImportMode::ReplaceBasketAndTemplates {
                let existing_ids: Vec<String> = {
                    let mut stmt = tx
                        .prepare("SELECT id FROM basket_items")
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
                let restored_ids: HashSet<&str> = payload
                    .basket_items
                    .iter()
                    .map(|item| item.id.as_str())
                    .collect();
                for id in existing_ids {
                    if restored_ids.contains(id.as_str()) {
                        continue;
                    }
                    tx.execute(
                        "INSERT INTO sync_tombstones (entity_type, entity_id, deleted_at)
                         VALUES ('basket_item', ?1, ?2)
                         ON CONFLICT(entity_type, entity_id) DO UPDATE SET
                             deleted_at = MAX(sync_tombstones.deleted_at, excluded.deleted_at)",
                        params![id, restore_now],
                    )
                    .map_err(map_db_err)?;
                }

                let existing_tpl_ids: Vec<String> = {
                    let mut stmt = tx
                        .prepare("SELECT id FROM basket_templates")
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
                let restored_tpl_ids: HashSet<&str> = payload
                    .basket_templates
                    .iter()
                    .map(|tpl| tpl.id.as_str())
                    .collect();
                for id in existing_tpl_ids {
                    if restored_tpl_ids.contains(id.as_str()) {
                        continue;
                    }
                    tx.execute(
                        "INSERT INTO sync_tombstones (entity_type, entity_id, deleted_at)
                         VALUES ('basket_template', ?1, ?2)
                         ON CONFLICT(entity_type, entity_id) DO UPDATE SET
                             deleted_at = MAX(sync_tombstones.deleted_at, excluded.deleted_at)",
                        params![id, restore_now],
                    )
                    .map_err(map_db_err)?;
                }

                tx.execute("DELETE FROM basket_items", [])
                    .map_err(map_db_err)?;
                tx.execute("DELETE FROM basket_templates", [])
                    .map_err(map_db_err)?;
            }

            let basket_sql = if is_merge {
                "INSERT INTO basket_items (
                    id, product_key, quantity, note, is_checked, sort_order,
                    created_at, updated_at
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
                ON CONFLICT(product_key) DO UPDATE SET
                    quantity = excluded.quantity,
                    note = COALESCE(excluded.note, basket_items.note),
                    is_checked = excluded.is_checked,
                    sort_order = excluded.sort_order,
                    updated_at = excluded.updated_at
                WHERE excluded.updated_at >= basket_items.updated_at"
            } else {
                "INSERT INTO basket_items (
                    id, product_key, quantity, note, is_checked, sort_order,
                    created_at, updated_at
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
                ON CONFLICT(product_key) DO UPDATE SET
                    quantity = excluded.quantity,
                    note = COALESCE(excluded.note, basket_items.note),
                    is_checked = excluded.is_checked,
                    sort_order = excluded.sort_order,
                    updated_at = excluded.updated_at"
            };
            let mut imported_basket_items = 0usize;
            for item in &payload.basket_items {
                let effective_updated_at = if !is_merge {
                    let tomb_at: Option<String> = tx
                        .query_row(
                            "SELECT deleted_at FROM sync_tombstones WHERE entity_type = 'basket_item' AND entity_id = ?1",
                            params![item.id],
                            |row| row.get(0),
                        )
                        .optional()
                        .map_err(map_db_err)?;
                    let base_ts = std::cmp::max(restore_now.as_str(), item.updated_at.as_str());
                    advance_past_tombstone(base_ts, tomb_at.as_deref())
                } else {
                    let exists_by_key = tx
                        .query_row(
                            "SELECT 1 FROM basket_items WHERE product_key = ?1",
                            params![item.product_key],
                            |_| Ok(true),
                        )
                        .optional()
                        .map_err(map_db_err)?
                        .unwrap_or(false);
                    if !exists_by_key {
                        let tomb_at: Option<String> = tx
                            .query_row(
                                "SELECT deleted_at FROM sync_tombstones WHERE entity_type = 'basket_item' AND entity_id = ?1",
                                params![item.id],
                                |row| row.get(0),
                            )
                            .optional()
                            .map_err(map_db_err)?;
                        let base_ts = std::cmp::max(restore_now.as_str(), item.updated_at.as_str());
                        advance_past_tombstone(base_ts, tomb_at.as_deref())
                    } else {
                        item.updated_at.clone()
                    }
                };
                let changed = tx
                    .execute(
                        basket_sql,
                        params![
                            item.id,
                            item.product_key,
                            i64::from(item.quantity.clamp(1, 99)),
                            item.note,
                            if item.is_checked { 1 } else { 0 },
                            item.sort_order,
                            item.created_at,
                            effective_updated_at
                        ],
                    )
                    .map_err(map_db_err)?;
                if !is_merge || changed > 0 {
                    tx.execute(
                        "DELETE FROM sync_tombstones WHERE entity_type = 'basket_item' AND entity_id = ?1",
                        params![item.id],
                    )
                    .map_err(map_db_err)?;
                    imported_basket_items += 1;
                }
            }

            // 4. Sablonlar ve alt kalemleri
            let template_sql = if is_merge {
                "INSERT INTO basket_templates (
                    id, name, sort_order, created_at, updated_at
                ) VALUES (?1, ?2, ?3, ?4, ?5)
                ON CONFLICT(id) DO UPDATE SET
                    name = excluded.name,
                    sort_order = excluded.sort_order,
                    updated_at = excluded.updated_at
                WHERE excluded.updated_at >= basket_templates.updated_at"
            } else {
                "INSERT INTO basket_templates (
                    id, name, sort_order, created_at, updated_at
                ) VALUES (?1, ?2, ?3, ?4, ?5)
                ON CONFLICT(id) DO UPDATE SET
                    name = excluded.name,
                    sort_order = excluded.sort_order,
                    updated_at = excluded.updated_at"
            };
            let mut imported_templates = 0usize;
            for tpl in &payload.basket_templates {
                let effective_updated_at = if !is_merge {
                    let tomb_at: Option<String> = tx
                        .query_row(
                            "SELECT deleted_at FROM sync_tombstones WHERE entity_type = 'basket_template' AND entity_id = ?1",
                            params![tpl.id],
                            |row| row.get(0),
                        )
                        .optional()
                        .map_err(map_db_err)?;
                    let base_ts = std::cmp::max(restore_now.as_str(), tpl.updated_at.as_str());
                    advance_past_tombstone(base_ts, tomb_at.as_deref())
                } else {
                    let exists_locally = tx
                        .query_row(
                            "SELECT 1 FROM basket_templates WHERE id = ?1",
                            params![tpl.id],
                            |_| Ok(true),
                        )
                        .optional()
                        .map_err(map_db_err)?
                        .unwrap_or(false);
                    if !exists_locally {
                        let tomb_at: Option<String> = tx
                            .query_row(
                                "SELECT deleted_at FROM sync_tombstones WHERE entity_type = 'basket_template' AND entity_id = ?1",
                                params![tpl.id],
                                |row| row.get(0),
                            )
                            .optional()
                            .map_err(map_db_err)?;
                        let base_ts = std::cmp::max(restore_now.as_str(), tpl.updated_at.as_str());
                        advance_past_tombstone(base_ts, tomb_at.as_deref())
                    } else {
                        tpl.updated_at.clone()
                    }
                };

                let changed = tx
                    .execute(
                        template_sql,
                        params![
                            tpl.id,
                            tpl.name,
                            tpl.sort_order,
                            tpl.created_at,
                            effective_updated_at
                        ],
                    )
                    .map_err(map_db_err)?;

                if !is_merge || changed > 0 {
                    tx.execute(
                        "DELETE FROM sync_tombstones WHERE entity_type = 'basket_template' AND entity_id = ?1",
                        params![tpl.id],
                    )
                    .map_err(map_db_err)?;
                    tx.execute(
                        "DELETE FROM basket_template_items WHERE template_id = ?1",
                        params![tpl.id],
                    )
                    .map_err(map_db_err)?;
                    for item in &tpl.items {
                        tx.execute(
                            "INSERT INTO basket_template_items (
                                id, template_id, product_key, quantity, note, sort_order
                            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                            ON CONFLICT(template_id, product_key) DO UPDATE SET
                                quantity = excluded.quantity,
                                note = COALESCE(excluded.note, basket_template_items.note),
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
                    }
                    imported_templates += 1;
                }
            }

            // 5. Optimizasyon ayarlari
            if let Some(ref settings) = payload.optimizer_settings {
                let updated_at = if settings.updated_at.trim().is_empty() {
                    now_rfc3339()
                } else {
                    settings.updated_at.clone()
                };
                let min_savings = if settings.min_savings_try.is_finite() {
                    settings.min_savings_try.max(0.0)
                } else {
                    50.0
                };
                let settings_sql = if is_merge {
                    "INSERT INTO optimizer_settings (id, max_stores, min_savings_try, updated_at)
                     VALUES ('default', ?1, ?2, ?3)
                     ON CONFLICT(id) DO UPDATE SET
                         max_stores = excluded.max_stores,
                         min_savings_try = excluded.min_savings_try,
                         updated_at = excluded.updated_at
                     WHERE excluded.updated_at >= optimizer_settings.updated_at"
                } else {
                    "INSERT INTO optimizer_settings (id, max_stores, min_savings_try, updated_at)
                     VALUES ('default', ?1, ?2, ?3)
                     ON CONFLICT(id) DO UPDATE SET
                         max_stores = excluded.max_stores,
                         min_savings_try = excluded.min_savings_try,
                         updated_at = excluded.updated_at"
                };
                tx.execute(
                    settings_sql,
                    params![i64::from(settings.max_stores.clamp(1, 4)), min_savings, updated_at],
                )
                .map_err(map_db_err)?;
            }

            // 6. Sik aranan / sabitlenmis sorgular
            let mut imported_top_queries = 0usize;
            for tq in &payload.top_queries {
                let valid_product_key: Option<&str> = match tq.canonical_product_key.as_deref() {
                    Some(pk) => {
                        let exists: Option<String> = tx
                            .query_row(
                                "SELECT product_key FROM products WHERE product_key = ?1",
                                params![pk],
                                |row| row.get(0),
                            )
                            .optional()
                            .map_err(map_db_err)?;
                        exists.as_deref().map(|_| pk)
                    }
                    None => None,
                };

                tx.execute(
                    "INSERT INTO top_queries (
                        normalized_query, display_label, canonical_product_key,
                        search_count, view_count, is_pinned, last_interacted_at
                    ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
                    ON CONFLICT(normalized_query) DO UPDATE SET
                        display_label = excluded.display_label,
                        canonical_product_key = COALESCE(excluded.canonical_product_key, top_queries.canonical_product_key),
                        search_count = MAX(top_queries.search_count, excluded.search_count),
                        view_count = MAX(top_queries.view_count, excluded.view_count),
                        is_pinned = MAX(top_queries.is_pinned, excluded.is_pinned),
                        last_interacted_at = MAX(top_queries.last_interacted_at, excluded.last_interacted_at)",
                    params![
                        tq.normalized_query,
                        tq.display_label,
                        valid_product_key,
                        tq.search_count.min(i64::MAX as u64) as i64,
                        tq.view_count.min(i64::MAX as u64) as i64,
                        if tq.is_pinned { 1 } else { 0 },
                        tq.last_interacted_at
                    ],
                )
                .map_err(map_db_err)?;
                imported_top_queries += 1;
            }

            tx.commit().map_err(map_db_err)?;

            Ok(BackupImportSummary {
                profiles: imported_profiles,
                basket_items: imported_basket_items,
                templates: imported_templates,
                top_queries: imported_top_queries,
            })
        })
        .await
    }
}
