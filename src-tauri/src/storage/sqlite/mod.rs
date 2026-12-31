mod aktuel;
pub mod backup;
mod basket;
mod catalog;
mod locations;
mod sync_store;
mod templates;
#[cfg(test)]
mod tests;

use crate::domain::models::{
    AktuelDeal, AktuelSyncState, BackupImportMode, BackupImportSummary, BasketItem,
    BasketItemView, BasketTemplateView, DeltaWriteSummary, InteractionKind, LocalBackupPayload,
    LocationProfile, MarketChain, OptimizerSettings, PriceHistoryPoint, PriceObservation, Product,
    ProductWithOffers, SearchCacheEntry, Store, StoreOffer, SyncChangeSet, SyncStateRecord,
    TopQueryItem, UnitPriceBasis, UnitType,
};
use crate::domain::normalizer::tokenize_for_fts;
use crate::error::{AppError, ErrorCode};
use crate::storage::StorageRepository;
use async_trait::async_trait;
use chrono::{DateTime, SecondsFormat, Utc};
use rusqlite::{params, params_from_iter, Connection, OptionalExtension, Transaction};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::{Arc, Mutex};

const SQLITE_IN_CHUNK_SIZE: usize = 500;
const CURRENT_SCHEMA_VERSION: i64 = 9;

pub(super) const SCHEMA_0001_SQL: &str = include_str!("../../../migrations/0001_initial_schema.sql");
pub(super) const SCHEMA_0002_SQL: &str = include_str!("../../../migrations/0002_basket_and_aktuel.sql");
pub(super) const SCHEMA_0003_SQL: &str = include_str!("../../../migrations/0003_phase3_0_cleanup.sql");
const SCHEMA_0004_SQL: &str = include_str!("../../../migrations/0004_sync_metadata.sql");
const SCHEMA_0005_SQL: &str = include_str!("../../../migrations/0005_sync_revision.sql");
const SCHEMA_0006_SQL: &str = include_str!("../../../migrations/0006_query_indexes.sql");
const SCHEMA_0007_SQL: &str = include_str!("../../../migrations/0007_basket_templates.sql");
pub(super) const SCHEMA_0008_SQL: &str = include_str!("../../../migrations/0008_sync_basket_templates.sql");
pub(super) const SCHEMA_0009_SQL: &str = include_str!("../../../migrations/0009_price_history_sync_dirty.sql");

#[derive(Clone)]
pub struct SqliteRepository {
    conn: Arc<Mutex<Connection>>,
}

impl SqliteRepository {
    pub fn open(path: impl AsRef<Path>) -> Result<Self, AppError> {
        let path_ref = path.as_ref();
        if let Some(parent) = path_ref.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent).map_err(|err| {
                    AppError::new(
                        ErrorCode::SyncDeferred,
                        format!("Veritabani dizini olusturulamadi: {err}"),
                        true,
                    )
                    .with_source("sqlite")
                })?;
            }
        }

        let conn = Connection::open(path_ref).map_err(map_db_err)?;
        Self::init_connection(&conn)?;
        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
        })
    }

    pub fn open_in_memory() -> Result<Self, AppError> {
        let conn = Connection::open_in_memory().map_err(map_db_err)?;
        Self::init_connection(&conn)?;
        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
        })
    }

    fn is_sqlite_busy(err: &rusqlite::Error) -> bool {
        matches!(
            err,
            rusqlite::Error::SqliteFailure(ffi_err, _)
                if ffi_err.code == rusqlite::ErrorCode::DatabaseBusy
                    || ffi_err.code == rusqlite::ErrorCode::DatabaseLocked
        )
    }

    fn enable_wal_with_retry(conn: &Connection) -> Result<(), AppError> {
        for attempt in 0..50 {
            match conn.execute_batch("PRAGMA journal_mode = WAL;") {
                Ok(()) => return Ok(()),
                Err(err) if Self::is_sqlite_busy(&err) && attempt < 49 => {
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
                Err(err) => return Err(map_db_err(err)),
            }
        }
        Ok(())
    }

    fn ensure_schema_migrations_table(conn: &Connection) -> Result<(), AppError> {
        for attempt in 0..50 {
            let exists: Result<Option<i64>, rusqlite::Error> = conn
                .query_row(
                    "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'schema_migrations'",
                    [],
                    |row| row.get(0),
                )
                .optional();
            match exists {
                Ok(Some(_)) => return Ok(()),
                Ok(None) => {}
                Err(err) if Self::is_sqlite_busy(&err) && attempt < 49 => {
                    std::thread::sleep(std::time::Duration::from_millis(10));
                    continue;
                }
                Err(err) => return Err(map_db_err(err)),
            }

            match conn.execute(
                "CREATE TABLE IF NOT EXISTS schema_migrations (
                    version INTEGER PRIMARY KEY,
                    applied_at TEXT NOT NULL
                )",
                [],
            ) {
                Ok(_) => return Ok(()),
                Err(err) if Self::is_sqlite_busy(&err) && attempt < 49 => {
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
                Err(err) => return Err(map_db_err(err)),
            }
        }
        Ok(())
    }

    fn init_connection(conn: &Connection) -> Result<(), AppError> {
        conn.execute_batch(
            "PRAGMA busy_timeout = 5000;
             PRAGMA foreign_keys = ON;
             PRAGMA synchronous = NORMAL;",
        )
        .map_err(map_db_err)?;

        Self::enable_wal_with_retry(conn)?;
        Self::ensure_schema_migrations_table(conn)?;

        let max_version: i64 = conn
            .query_row(
                "SELECT COALESCE(MAX(version), 0) FROM schema_migrations",
                [],
                |row| row.get(0),
            )
            .map_err(map_db_err)?;

        if max_version > CURRENT_SCHEMA_VERSION {
            return Err(AppError::new(
                ErrorCode::SyncDeferred,
                format!(
                    "Yerel veritabani daha yeni bir sema surumune ait (v{max_version} > desteklenen v{CURRENT_SCHEMA_VERSION}); lutfen uygulamayi guncelleyin"
                ),
                false,
            )
            .with_source("sqlite"));
        }

        Self::apply_migration(conn, 1, SCHEMA_0001_SQL)?;
        Self::apply_migration(conn, 2, SCHEMA_0002_SQL)?;
        Self::apply_migration(conn, 3, SCHEMA_0003_SQL)?;
        Self::apply_migration(conn, 4, SCHEMA_0004_SQL)?;
        Self::apply_migration(conn, 5, SCHEMA_0005_SQL)?;
        Self::apply_migration(conn, 6, SCHEMA_0006_SQL)?;
        Self::apply_migration(conn, 7, SCHEMA_0007_SQL)?;
        Self::apply_migration(conn, 8, SCHEMA_0008_SQL)?;
        Self::apply_migration(conn, 9, SCHEMA_0009_SQL)?;

        Ok(())
    }

    pub(super) fn apply_migration(conn: &Connection, version: i64, sql: &str) -> Result<(), AppError> {
        Self::ensure_schema_migrations_table(conn)?;

        // Hizli yol: migration zaten uygulanmissa yazma kilidi almadan don
        let applied: Option<i64> = conn
            .query_row(
                "SELECT version FROM schema_migrations WHERE version = ?1",
                params![version],
                |row| row.get(0),
            )
            .optional()
            .map_err(map_db_err)?;

        if applied.is_some() {
            return Ok(());
        }

        conn.execute_batch("BEGIN IMMEDIATE").map_err(map_db_err)?;
        let outcome = (|| -> Result<(), AppError> {
            // Double-checked locking: yazma kilidi altinda tekrar kontrol et
            let already_applied: Option<i64> = conn
                .query_row(
                    "SELECT version FROM schema_migrations WHERE version = ?1",
                    params![version],
                    |row| row.get(0),
                )
                .optional()
                .map_err(map_db_err)?;
            if already_applied.is_some() {
                conn.execute_batch("COMMIT").map_err(map_db_err)?;
                return Ok(());
            }

            conn.execute_batch(sql).map_err(map_db_err)?;
            conn.execute(
                "INSERT INTO schema_migrations (version, applied_at) VALUES (?1, ?2)",
                params![version, now_rfc3339()],
            )
            .map_err(map_db_err)?;
            conn.execute_batch("COMMIT").map_err(map_db_err)?;
            tracing::info!(version, "SQLite migration uygulandi");
            Ok(())
        })();
        if let Err(err) = outcome {
            let _ = conn.execute_batch("ROLLBACK");
            tracing::error!(
                version,
                error = %err.message,
                "SQLite migration basarisiz, rollback yapildi"
            );
            return Err(err);
        }

        Ok(())
    }

    pub(super) async fn run_blocking<F, T>(&self, op: F) -> Result<T, AppError>
    where
        F: FnOnce(&mut Connection) -> Result<T, AppError> + Send + 'static,
        T: Send + 'static,
    {
        let conn = Arc::clone(&self.conn);
        tokio::task::spawn_blocking(move || {
            let mut guard = conn.lock().map_err(|_| {
                AppError::new(
                    ErrorCode::SyncDeferred,
                    "Veritabani kilidi alinamadi",
                    true,
                )
                .with_source("sqlite")
            })?;
            op(&mut guard)
        })
        .await
        .map_err(|err| {
            AppError::new(
                ErrorCode::SyncDeferred,
                format!("Veritabani gorevi tamamlanamadi: {err}"),
                true,
            )
            .with_source("sqlite")
        })?
    }

    pub async fn journal_mode(&self) -> Result<String, AppError> {
        self.run_blocking(|conn| {
            conn.query_row("PRAGMA journal_mode", [], |row| row.get(0))
                .map_err(map_db_err)
        })
        .await
    }
}

pub(super) fn now_rfc3339() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true)
}

pub(super) fn map_db_err(err: rusqlite::Error) -> AppError {
    AppError::new(
        ErrorCode::SyncDeferred,
        format!("Yerel veritabani hatasi: {err}"),
        true,
    )
    .with_source("sqlite")
}

pub(super) fn row_to_location_profile(row: &rusqlite::Row<'_>) -> rusqlite::Result<LocationProfile> {
    let is_active_int: i64 = row.get(7)?;
    Ok(LocationProfile {
        id: row.get(0)?,
        label: row.get(1)?,
        city: row.get(2)?,
        district: row.get(3)?,
        latitude: row.get(4)?,
        longitude: row.get(5)?,
        radius_km: row.get(6)?,
        is_active: is_active_int == 1,
        created_at: row.get(8)?,
        updated_at: row.get(9)?,
    })
}

pub(super) fn row_to_product(row: &rusqlite::Row<'_>) -> rusqlite::Result<Product> {
    let unit_raw: String = row.get(6)?;
    let pack_count_raw: i64 = row.get(8)?;
    Ok(Product {
        product_key: row.get(0)?,
        barcode: row.get(1)?,
        title: row.get(2)?,
        brand: row.get(3)?,
        canonical_name: row.get(4)?,
        canonical_category: row.get(5)?,
        unit_type: UnitType::from_db_str(&unit_raw),
        net_quantity: row.get(7)?,
        pack_count: pack_count_raw.max(1) as u32,
        image_url: row.get(9)?,
        source_adapter: row.get(10)?,
        first_seen_at: row.get(11)?,
        updated_at: row.get(12)?,
    })
}

pub(super) fn load_products_with_offers(
    conn: &Connection,
    ordered_keys: &[String],
    location_profile_id: &str,
) -> Result<Vec<ProductWithOffers>, AppError> {
    if ordered_keys.is_empty() {
        return Ok(Vec::new());
    }

    let mut seen = HashSet::with_capacity(ordered_keys.len());
    let mut unique_keys: Vec<&str> = Vec::with_capacity(ordered_keys.len());
    for key in ordered_keys {
        if seen.insert(key.as_str()) {
            unique_keys.push(key.as_str());
        }
    }

    let mut products_map: HashMap<String, Product> = HashMap::with_capacity(unique_keys.len());
    let mut offers_map: HashMap<String, Vec<StoreOffer>> = HashMap::with_capacity(unique_keys.len());

    for chunk in unique_keys.chunks(SQLITE_IN_CHUNK_SIZE) {
        let prod_placeholders = (1..=chunk.len())
            .map(|i| format!("?{i}"))
            .collect::<Vec<_>>()
            .join(", ");

        let prod_sql = format!(
            "SELECT product_key, barcode, title, brand, canonical_name, canonical_category,
                    unit_type, net_quantity, pack_count, image_url, source_adapter,
                    first_seen_at, updated_at
             FROM products
             WHERE product_key IN ({prod_placeholders})"
        );
        let mut prod_stmt = conn.prepare(&prod_sql).map_err(map_db_err)?;
        let prod_rows = prod_stmt
            .query_map(params_from_iter(chunk.iter().copied()), row_to_product)
            .map_err(map_db_err)?;
        for row in prod_rows {
            let product = row.map_err(map_db_err)?;
            products_map.insert(product.product_key.clone(), product);
        }

        let offer_placeholders = (2..=(chunk.len() + 1))
            .map(|i| format!("?{i}"))
            .collect::<Vec<_>>()
            .join(", ");

        let offer_sql = format!(
            "SELECT product_key, store_id, chain, branch_name, price_try,
                    unit_price_try, unit_price_basis, is_discounted,
                    observed_at, last_seen_at, source_adapter
             FROM (
                 SELECT ph.product_key, ph.store_id, ph.chain, s.branch_name, ph.price_try,
                        ph.unit_price_try, ph.unit_price_basis, ph.is_discounted,
                        ph.observed_at, ph.last_seen_at, ph.source_adapter,
                        ROW_NUMBER() OVER (
                            PARTITION BY ph.product_key, ph.store_id
                            ORDER BY ph.observed_at DESC, ph.last_seen_at DESC, ph.id DESC
                        ) AS rn
                 FROM price_history ph
                 JOIN stores s ON s.id = ph.store_id
                 WHERE s.location_profile_id = ?1
                   AND ph.product_key IN ({offer_placeholders})
             )
             WHERE rn = 1
             ORDER BY product_key ASC, COALESCE(unit_price_try, price_try) ASC, price_try ASC"
        );
        let mut offer_stmt = conn.prepare(&offer_sql).map_err(map_db_err)?;
        let offer_params = std::iter::once(location_profile_id).chain(chunk.iter().copied());
        let offer_rows = offer_stmt
            .query_map(params_from_iter(offer_params), |row| {
                let product_key: String = row.get(0)?;
                let chain_raw: String = row.get(2)?;
                let basis_raw: Option<String> = row.get(6)?;
                let discounted_int: i64 = row.get(7)?;
                Ok((
                    product_key,
                    chain_raw,
                    StoreOffer {
                        store_id: row.get(1)?,
                        chain: MarketChain::A101,
                        branch_name: row.get(3)?,
                        price_try: row.get(4)?,
                        unit_price_try: row.get(5)?,
                        unit_price_basis: basis_raw.as_deref().and_then(UnitPriceBasis::from_db_str),
                        is_discounted: discounted_int == 1,
                        observed_at: row.get(8)?,
                        last_seen_at: row.get(9)?,
                        source_adapter: row.get(10)?,
                    },
                ))
            })
            .map_err(map_db_err)?;

        for row in offer_rows {
            let (product_key, chain_raw, mut offer) = row.map_err(map_db_err)?;
            if let Some(chain) = MarketChain::from_db_str(&chain_raw) {
                offer.chain = chain;
                offers_map.entry(product_key).or_default().push(offer);
            }
        }
    }

    let mut out = Vec::with_capacity(products_map.len());
    for key in ordered_keys {
        if let Some(product) = products_map.remove(key) {
            let offers = offers_map.remove(key).unwrap_or_default();
            out.push(ProductWithOffers {
                product,
                offers,
                aktuel_badges: Vec::new(),
            });
        }
    }
    Ok(out)
}

pub(super) fn build_fts_match_query(raw_query: &str) -> Option<String> {
    let tokens = tokenize_for_fts(raw_query);
    if tokens.is_empty() {
        return None;
    }
    let clauses: Vec<String> = tokens
        .into_iter()
        .map(|tok| format!("\"{}\"*", tok.replace('"', "")))
        .collect();
    Some(clauses.join(" AND "))
}

pub(super) fn deactivate_all_profiles(tx: &Transaction<'_>) -> Result<(), AppError> {
    tx.execute("UPDATE location_profiles SET is_active = 0 WHERE is_active = 1", [])
        .map_err(map_db_err)?;
    Ok(())
}

#[async_trait]
impl StorageRepository for SqliteRepository {
    // Konum Profilleri ve Subeler
    async fn list_location_profiles(&self) -> Result<Vec<LocationProfile>, AppError> {
        self.list_location_profiles_impl().await
    }

    async fn get_active_location_profile(&self) -> Result<Option<LocationProfile>, AppError> {
        self.get_active_location_profile_impl().await
    }

    async fn upsert_location_profile(
        &self,
        profile: LocationProfile,
    ) -> Result<LocationProfile, AppError> {
        self.upsert_location_profile_impl(profile).await
    }

    async fn set_active_location_profile(
        &self,
        profile_id: &str,
    ) -> Result<LocationProfile, AppError> {
        self.set_active_location_profile_impl(profile_id).await
    }

    async fn delete_location_profile(&self, profile_id: &str) -> Result<(), AppError> {
        self.delete_location_profile_impl(profile_id).await
    }

    async fn get_cached_stores_for_profile(
        &self,
        profile_id: &str,
        max_age_hours: i64,
    ) -> Result<Vec<Store>, AppError> {
        self.get_cached_stores_for_profile_impl(profile_id, max_age_hours)
            .await
    }

    async fn upsert_stores(&self, stores: &[Store]) -> Result<(), AppError> {
        self.upsert_stores_impl(stores).await
    }

    // Katalog, FTS5, Delta Fiyat Gecmisi, Arama Onbellegi ve Ilk 20
    async fn upsert_products(&self, products: &[Product]) -> Result<(), AppError> {
        self.upsert_products_impl(products).await
    }

    async fn search_local_products_fts(
        &self,
        query: &str,
        location_profile_id: &str,
        limit: usize,
    ) -> Result<Vec<ProductWithOffers>, AppError> {
        self.search_local_products_fts_impl(query, location_profile_id, limit)
            .await
    }

    async fn record_price_observations(
        &self,
        observations: &[PriceObservation],
    ) -> Result<DeltaWriteSummary, AppError> {
        self.record_price_observations_impl(observations).await
    }

    async fn get_latest_offers_for_products(
        &self,
        product_keys: &[String],
        location_profile_id: &str,
    ) -> Result<Vec<ProductWithOffers>, AppError> {
        self.get_latest_offers_for_products_impl(product_keys, location_profile_id)
            .await
    }

    async fn get_price_history(
        &self,
        product_key: &str,
        days: u32,
    ) -> Result<Vec<PriceHistoryPoint>, AppError> {
        self.get_price_history_impl(product_key, days).await
    }

    async fn get_search_cache(
        &self,
        location_profile_id: &str,
        normalized_query: &str,
    ) -> Result<Option<SearchCacheEntry>, AppError> {
        self.get_search_cache_impl(location_profile_id, normalized_query)
            .await
    }

    async fn put_search_cache(&self, entry: &SearchCacheEntry) -> Result<(), AppError> {
        self.put_search_cache_impl(entry).await
    }

    async fn record_query_interaction(
        &self,
        normalized_query: &str,
        display_label: &str,
        product_key: Option<&str>,
        kind: InteractionKind,
    ) -> Result<(), AppError> {
        self.record_query_interaction_impl(normalized_query, display_label, product_key, kind)
            .await
    }

    async fn get_top_queries(&self, limit: usize) -> Result<Vec<TopQueryItem>, AppError> {
        self.get_top_queries_impl(limit).await
    }

    // Market Defteri / Sepet ve Optimizasyon Ayarlari
    async fn list_basket_items(
        &self,
        location_profile_id: Option<&str>,
    ) -> Result<Vec<BasketItemView>, AppError> {
        self.list_basket_items_impl(location_profile_id).await
    }

    async fn add_basket_item(
        &self,
        product_key: &str,
        quantity: u32,
        note: Option<&str>,
    ) -> Result<BasketItem, AppError> {
        self.add_basket_item_impl(product_key, quantity, note).await
    }

    async fn update_basket_item(
        &self,
        item_id: &str,
        quantity: Option<u32>,
        note: Option<Option<String>>,
        is_checked: Option<bool>,
    ) -> Result<BasketItem, AppError> {
        self.update_basket_item_impl(item_id, quantity, note, is_checked)
            .await
    }

    async fn remove_basket_item(&self, item_id: &str) -> Result<(), AppError> {
        self.remove_basket_item_impl(item_id).await
    }

    async fn clear_checked_basket_items(&self) -> Result<usize, AppError> {
        self.clear_checked_basket_items_impl().await
    }

    // Market Defteri Sablonlari
    async fn list_basket_templates(&self) -> Result<Vec<BasketTemplateView>, AppError> {
        self.list_basket_templates_impl().await
    }

    async fn save_basket_as_template(
        &self,
        name: &str,
        product_keys: Option<&[String]>,
    ) -> Result<BasketTemplateView, AppError> {
        self.save_basket_as_template_impl(name, product_keys).await
    }

    async fn apply_basket_template(
        &self,
        template_id: &str,
        product_keys: Option<&[String]>,
    ) -> Result<usize, AppError> {
        self.apply_basket_template_impl(template_id, product_keys)
            .await
    }

    async fn add_template_item(
        &self,
        template_id: &str,
        product_key: &str,
        quantity: u32,
        note: Option<&str>,
    ) -> Result<BasketTemplateView, AppError> {
        self.add_template_item_impl(template_id, product_key, quantity, note)
            .await
    }

    async fn remove_template_item(
        &self,
        template_id: &str,
        product_key: &str,
    ) -> Result<(), AppError> {
        self.remove_template_item_impl(template_id, product_key)
            .await
    }

    async fn delete_basket_template(&self, template_id: &str) -> Result<(), AppError> {
        self.delete_basket_template_impl(template_id).await
    }

    async fn get_optimizer_settings(&self) -> Result<OptimizerSettings, AppError> {
        self.get_optimizer_settings_impl().await
    }

    async fn save_optimizer_settings(
        &self,
        settings: OptimizerSettings,
    ) -> Result<OptimizerSettings, AppError> {
        self.save_optimizer_settings_impl(settings).await
    }

    async fn get_profile_catalog_offers(
        &self,
        location_profile_id: &str,
        categories: &[String],
        product_keys: &[String],
    ) -> Result<Vec<ProductWithOffers>, AppError> {
        self.get_profile_catalog_offers_impl(location_profile_id, categories, product_keys)
            .await
    }

    // Haftalik Aktuel Firsatlar
    async fn upsert_aktuel_deals(
        &self,
        source_adapter: &str,
        deals: &[AktuelDeal],
    ) -> Result<usize, AppError> {
        self.upsert_aktuel_deals_impl(source_adapter, deals).await
    }

    async fn list_active_aktuel_deals(
        &self,
        as_of_date: &str,
    ) -> Result<Vec<AktuelDeal>, AppError> {
        self.list_active_aktuel_deals_impl(as_of_date).await
    }

    async fn get_aktuel_deal_by_id(
        &self,
        deal_id: &str,
    ) -> Result<Option<AktuelDeal>, AppError> {
        self.get_aktuel_deal_by_id_impl(deal_id).await
    }

    async fn get_aktuel_sync_state(
        &self,
        source_adapter: &str,
    ) -> Result<Option<AktuelSyncState>, AppError> {
        self.get_aktuel_sync_state_impl(source_adapter).await
    }

    async fn list_aktuel_sync_states(&self) -> Result<Vec<AktuelSyncState>, AppError> {
        self.list_aktuel_sync_states_impl().await
    }

    async fn put_aktuel_sync_state(&self, state: &AktuelSyncState) -> Result<(), AppError> {
        self.put_aktuel_sync_state_impl(state).await
    }

    // Cihazlar Arasi Senkronizasyon (Turso HTTP /v2/pipeline)
    async fn get_sync_state(&self) -> Result<SyncStateRecord, AppError> {
        self.get_sync_state_impl().await
    }

    async fn put_sync_state(&self, state: &SyncStateRecord) -> Result<(), AppError> {
        self.put_sync_state_impl(state).await
    }

    async fn collect_sync_changes_since(
        &self,
        since_iso: Option<&str>,
    ) -> Result<SyncChangeSet, AppError> {
        self.collect_sync_changes_since_impl(since_iso).await
    }

    async fn mark_price_history_synced(
        &self,
        synced: &[PriceHistoryPoint],
    ) -> Result<usize, AppError> {
        self.mark_price_history_synced_impl(synced).await
    }

    async fn apply_remote_sync_changes(&self, changes: &SyncChangeSet) -> Result<usize, AppError> {
        self.apply_remote_sync_changes_impl(changes).await
    }

    // Yerel JSON Yedekleme ve Geri Yukleme
    async fn export_local_backup(&self) -> Result<LocalBackupPayload, AppError> {
        self.export_local_backup_impl().await
    }

    async fn import_local_backup(
        &self,
        payload: LocalBackupPayload,
        mode: BackupImportMode,
    ) -> Result<BackupImportSummary, AppError> {
        self.import_local_backup_impl(payload, mode).await
    }
}

pub(super) fn row_to_basket_item(row: &rusqlite::Row<'_>) -> rusqlite::Result<BasketItem> {
    let checked_int: i64 = row.get(4)?;
    Ok(BasketItem {
        id: row.get(0)?,
        product_key: row.get(1)?,
        quantity: row.get::<_, i64>(2)?.clamp(1, 99) as u32,
        note: row.get(3)?,
        is_checked: checked_int == 1,
        sort_order: row.get(5)?,
        created_at: row.get(6)?,
        updated_at: row.get(7)?,
    })
}

pub(super) fn load_products_without_offers(
    conn: &Connection,
    ordered_keys: &[String],
) -> Result<Vec<ProductWithOffers>, AppError> {
    let mut out = Vec::with_capacity(ordered_keys.len());
    for key in ordered_keys {
        let product = conn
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
        if let Some(product) = product {
            out.push(ProductWithOffers {
                product,
                offers: Vec::new(),
                aktuel_badges: Vec::new(),
            });
        }
    }
    Ok(out)
}

pub fn is_cache_fresh(entry: &SearchCacheEntry, now: DateTime<Utc>) -> bool {
    DateTime::parse_from_rfc3339(&entry.expires_at)
        .map(|exp| exp.with_timezone(&Utc) > now)
        .unwrap_or(false)
}

