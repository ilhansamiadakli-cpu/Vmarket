use crate::domain::models::{
    AktuelDeal, AktuelSyncState, BasketItem, BasketItemView, DeltaWriteSummary, InteractionKind,
    LocationProfile, MarketChain, OptimizerSettings, PriceHistoryPoint, PriceObservation, Product,
    ProductWithOffers, SearchCacheEntry, Store, StoreOffer, SyncChangeSet, SyncStateRecord,
    SyncTombstone, TopQueryItem, UnitPriceBasis, UnitType,
};
use crate::domain::normalizer::{fold_turkish_ascii, tokenize_for_fts};
use crate::error::{AppError, ErrorCode};
use crate::storage::StorageRepository;
use async_trait::async_trait;
use chrono::{DateTime, Duration, SecondsFormat, Utc};
use rusqlite::{params, Connection, OptionalExtension, Transaction};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::{Arc, Mutex};
use ulid::Ulid;

const SCHEMA_0001_SQL: &str = include_str!("../../migrations/0001_initial_schema.sql");
const SCHEMA_0002_SQL: &str = include_str!("../../migrations/0002_basket_and_aktuel.sql");
const SCHEMA_0003_SQL: &str = include_str!("../../migrations/0003_phase3_0_cleanup.sql");
const SCHEMA_0004_SQL: &str = include_str!("../../migrations/0004_sync_metadata.sql");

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

    fn init_connection(conn: &Connection) -> Result<(), AppError> {
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA foreign_keys = ON;
             PRAGMA busy_timeout = 5000;
             PRAGMA synchronous = NORMAL;",
        )
        .map_err(map_db_err)?;

        Self::apply_migration(conn, 1, SCHEMA_0001_SQL)?;
        Self::apply_migration(conn, 2, SCHEMA_0002_SQL)?;
        Self::apply_migration(conn, 3, SCHEMA_0003_SQL)?;
        Self::apply_migration(conn, 4, SCHEMA_0004_SQL)?;

        Ok(())
    }

    fn apply_migration(conn: &Connection, version: i64, sql: &str) -> Result<(), AppError> {
        conn.execute(
            "CREATE TABLE IF NOT EXISTS schema_migrations (
                version INTEGER PRIMARY KEY,
                applied_at TEXT NOT NULL
            )",
            [],
        )
        .map_err(map_db_err)?;

        let applied: Option<i64> = conn
            .query_row(
                "SELECT version FROM schema_migrations WHERE version = ?1",
                params![version],
                |row| row.get(0),
            )
            .optional()
            .map_err(map_db_err)?;

        if applied.is_none() {
            conn.execute_batch(sql).map_err(map_db_err)?;
            conn.execute(
                "INSERT INTO schema_migrations (version, applied_at) VALUES (?1, ?2)",
                params![version, now_rfc3339()],
            )
            .map_err(map_db_err)?;
        }

        Ok(())
    }

    async fn run_blocking<F, T>(&self, op: F) -> Result<T, AppError>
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

fn now_rfc3339() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true)
}

fn map_db_err(err: rusqlite::Error) -> AppError {
    AppError::new(
        ErrorCode::SyncDeferred,
        format!("Yerel veritabani hatasi: {err}"),
        true,
    )
    .with_source("sqlite")
}

fn row_to_location_profile(row: &rusqlite::Row<'_>) -> rusqlite::Result<LocationProfile> {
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

fn row_to_product(row: &rusqlite::Row<'_>) -> rusqlite::Result<Product> {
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

fn load_products_with_offers(
    conn: &Connection,
    ordered_keys: &[String],
    location_profile_id: &str,
) -> Result<Vec<ProductWithOffers>, AppError> {
    if ordered_keys.is_empty() {
        return Ok(Vec::new());
    }

    let mut products_map: HashMap<String, Product> = HashMap::new();
    let mut offers_map: HashMap<String, Vec<StoreOffer>> = HashMap::new();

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

        let Some(product) = product else {
            continue;
        };

        // Her (store_id) icin en son price_history kaydini sec.
        let mut stmt = conn
            .prepare(
                "SELECT ph.store_id, ph.chain, s.branch_name, ph.price_try,
                        ph.unit_price_try, ph.unit_price_basis, ph.is_discounted,
                        ph.observed_at, ph.last_seen_at, ph.source_adapter
                 FROM price_history ph
                 JOIN stores s ON s.id = ph.store_id
                 WHERE ph.product_key = ?1
                   AND s.location_profile_id = ?2
                   AND ph.rowid = (
                       SELECT ph2.rowid
                       FROM price_history ph2
                       WHERE ph2.product_key = ph.product_key
                         AND ph2.store_id = ph.store_id
                       ORDER BY ph2.observed_at DESC, ph2.last_seen_at DESC, ph2.id DESC
                       LIMIT 1
                   )
                 ORDER BY COALESCE(ph.unit_price_try, ph.price_try) ASC, ph.price_try ASC",
            )
            .map_err(map_db_err)?;

        let offer_iter = stmt
            .query_map(params![key, location_profile_id], |row| {
                let chain_raw: String = row.get(1)?;
                let basis_raw: Option<String> = row.get(5)?;
                let discounted_int: i64 = row.get(6)?;
                Ok((
                    chain_raw,
                    StoreOffer {
                        store_id: row.get(0)?,
                        chain: MarketChain::A101,
                        branch_name: row.get(2)?,
                        price_try: row.get(3)?,
                        unit_price_try: row.get(4)?,
                        unit_price_basis: basis_raw.as_deref().and_then(UnitPriceBasis::from_db_str),
                        is_discounted: discounted_int == 1,
                        observed_at: row.get(7)?,
                        last_seen_at: row.get(8)?,
                        source_adapter: row.get(9)?,
                    },
                ))
            })
            .map_err(map_db_err)?;

        let mut offers = Vec::new();
        for item in offer_iter {
            let (chain_raw, mut offer) = item.map_err(map_db_err)?;
            if let Some(chain) = MarketChain::from_db_str(&chain_raw) {
                offer.chain = chain;
                offers.push(offer);
            }
        }

        products_map.insert(key.clone(), product);
        offers_map.insert(key.clone(), offers);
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

fn build_fts_match_query(raw_query: &str) -> Option<String> {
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

fn deactivate_all_profiles(tx: &Transaction<'_>) -> Result<(), AppError> {
    tx.execute("UPDATE location_profiles SET is_active = 0 WHERE is_active = 1", [])
        .map_err(map_db_err)?;
    Ok(())
}

#[async_trait]
impl StorageRepository for SqliteRepository {
    async fn list_location_profiles(&self) -> Result<Vec<LocationProfile>, AppError> {
        self.run_blocking(|conn| {
            let mut stmt = conn
                .prepare(
                    "SELECT id, label, city, district, latitude, longitude, radius_km,
                            is_active, created_at, updated_at
                     FROM location_profiles
                     ORDER BY is_active DESC, label ASC",
                )
                .map_err(map_db_err)?;

            let rows = stmt
                .query_map([], row_to_location_profile)
                .map_err(map_db_err)?;

            let mut profiles = Vec::new();
            for row in rows {
                profiles.push(row.map_err(map_db_err)?);
            }
            Ok(profiles)
        })
        .await
    }

    async fn get_active_location_profile(&self) -> Result<Option<LocationProfile>, AppError> {
        self.run_blocking(|conn| {
            conn.query_row(
                "SELECT id, label, city, district, latitude, longitude, radius_km,
                        is_active, created_at, updated_at
                 FROM location_profiles
                 WHERE is_active = 1
                 LIMIT 1",
                [],
                row_to_location_profile,
            )
            .optional()
            .map_err(map_db_err)
        })
        .await
    }

    async fn upsert_location_profile(
        &self,
        mut profile: LocationProfile,
    ) -> Result<LocationProfile, AppError> {
        self.run_blocking(move |conn| {
            let tx = conn.transaction().map_err(map_db_err)?;

            let existing_active_count: i64 = tx
                .query_row(
                    "SELECT COUNT(*) FROM location_profiles WHERE is_active = 1",
                    [],
                    |row| row.get(0),
                )
                .map_err(map_db_err)?;

            if existing_active_count == 0 {
                profile.is_active = true;
            }

            if profile.is_active {
                deactivate_all_profiles(&tx)?;
            }

            tx.execute(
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
                    profile.id,
                    profile.label,
                    profile.city,
                    profile.district,
                    profile.latitude,
                    profile.longitude,
                    profile.radius_km,
                    if profile.is_active { 1 } else { 0 },
                    profile.created_at,
                    profile.updated_at
                ],
            )
            .map_err(map_db_err)?;

            tx.execute(
                "DELETE FROM sync_tombstones WHERE entity_type = 'location_profile' AND entity_id = ?1",
                params![profile.id],
            )
            .map_err(map_db_err)?;

            tx.commit().map_err(map_db_err)?;
            Ok(profile)
        })
        .await
    }

    async fn set_active_location_profile(
        &self,
        profile_id: &str,
    ) -> Result<LocationProfile, AppError> {
        let profile_id = profile_id.to_string();
        self.run_blocking(move |conn| {
            let tx = conn.transaction().map_err(map_db_err)?;

            let exists: Option<String> = tx
                .query_row(
                    "SELECT id FROM location_profiles WHERE id = ?1",
                    params![profile_id],
                    |row| row.get(0),
                )
                .optional()
                .map_err(map_db_err)?;

            if exists.is_none() {
                return Err(AppError::new(
                    ErrorCode::LocationNoBranch,
                    "Secili konum profili bulunamadi",
                    false,
                )
                .with_source("sqlite"));
            }

            deactivate_all_profiles(&tx)?;
            tx.execute(
                "UPDATE location_profiles SET is_active = 1, updated_at = ?2 WHERE id = ?1",
                params![profile_id, now_rfc3339()],
            )
            .map_err(map_db_err)?;

            let updated = tx
                .query_row(
                    "SELECT id, label, city, district, latitude, longitude, radius_km,
                            is_active, created_at, updated_at
                     FROM location_profiles
                     WHERE id = ?1",
                    params![profile_id],
                    row_to_location_profile,
                )
                .map_err(map_db_err)?;

            tx.commit().map_err(map_db_err)?;
            Ok(updated)
        })
        .await
    }

    async fn delete_location_profile(&self, profile_id: &str) -> Result<(), AppError> {
        let profile_id = profile_id.to_string();
        self.run_blocking(move |conn| {
            let tx = conn.transaction().map_err(map_db_err)?;
            let was_active: Option<i64> = tx
                .query_row(
                    "SELECT is_active FROM location_profiles WHERE id = ?1",
                    params![profile_id],
                    |row| row.get(0),
                )
                .optional()
                .map_err(map_db_err)?;

            let deleted_rows = tx
                .execute(
                    "DELETE FROM location_profiles WHERE id = ?1",
                    params![profile_id],
                )
                .map_err(map_db_err)?;

            if deleted_rows > 0 {
                tx.execute(
                    "INSERT INTO sync_tombstones (entity_type, entity_id, deleted_at)
                     VALUES ('location_profile', ?1, ?2)
                     ON CONFLICT(entity_type, entity_id) DO UPDATE SET
                         deleted_at = MAX(sync_tombstones.deleted_at, excluded.deleted_at)",
                    params![profile_id, now_rfc3339()],
                )
                .map_err(map_db_err)?;
            }

            if was_active == Some(1) {
                let next_id: Option<String> = tx
                    .query_row(
                        "SELECT id FROM location_profiles ORDER BY updated_at DESC LIMIT 1",
                        [],
                        |row| row.get(0),
                    )
                    .optional()
                    .map_err(map_db_err)?;

                if let Some(next_id) = next_id {
                    tx.execute(
                        "UPDATE location_profiles SET is_active = 1 WHERE id = ?1",
                        params![next_id],
                    )
                    .map_err(map_db_err)?;
                }
            }

            tx.commit().map_err(map_db_err)?;
            Ok(())
        })
        .await
    }

    async fn get_cached_stores_for_profile(
        &self,
        profile_id: &str,
        max_age_hours: i64,
    ) -> Result<Vec<Store>, AppError> {
        let profile_id = profile_id.to_string();
        self.run_blocking(move |conn| {
            let cutoff = (Utc::now() - Duration::hours(max_age_hours))
                .to_rfc3339_opts(SecondsFormat::Secs, true);

            let mut stmt = conn
                .prepare(
                    "SELECT id, chain, branch_name, address, latitude, longitude,
                            location_profile_id, source_adapter, updated_at
                     FROM stores
                     WHERE location_profile_id = ?1
                       AND updated_at >= ?2
                     ORDER BY chain ASC, branch_name ASC",
                )
                .map_err(map_db_err)?;

            let rows = stmt
                .query_map(params![profile_id, cutoff], |row| {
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
                })
                .map_err(map_db_err)?;

            let mut stores = Vec::new();
            for row in rows {
                let (chain_raw, mut store) = row.map_err(map_db_err)?;
                if let Some(chain) = MarketChain::from_db_str(&chain_raw) {
                    store.chain = chain;
                    stores.push(store);
                }
            }
            Ok(stores)
        })
        .await
    }

    async fn upsert_stores(&self, stores: &[Store]) -> Result<(), AppError> {
        let stores = stores.to_vec();
        self.run_blocking(move |conn| {
            let tx = conn.transaction().map_err(map_db_err)?;
            for store in stores {
                tx.execute(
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
                        updated_at = excluded.updated_at",
                    params![
                        store.id,
                        store.chain.as_db_str(),
                        store.branch_name,
                        store.address,
                        store.latitude,
                        store.longitude,
                        store.location_profile_id,
                        store.source_adapter,
                        store.updated_at
                    ],
                )
                .map_err(map_db_err)?;
            }
            tx.commit().map_err(map_db_err)?;
            Ok(())
        })
        .await
    }

    async fn upsert_products(&self, products: &[Product]) -> Result<(), AppError> {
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

    async fn search_local_products_fts(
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

    async fn record_price_observations(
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
                                 unit_price_basis = COALESCE(?5, unit_price_basis)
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
                                observed_at, last_seen_at, source_adapter
                            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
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

    async fn get_latest_offers_for_products(
        &self,
        product_keys: &[String],
        location_profile_id: &str,
    ) -> Result<Vec<ProductWithOffers>, AppError> {
        let keys = product_keys.to_vec();
        let location_profile_id = location_profile_id.to_string();
        self.run_blocking(move |conn| load_products_with_offers(conn, &keys, &location_profile_id))
            .await
    }

    async fn get_price_history(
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

    async fn get_search_cache(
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

    async fn put_search_cache(&self, entry: &SearchCacheEntry) -> Result<(), AppError> {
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

    async fn record_query_interaction(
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

    async fn get_top_queries(&self, limit: usize) -> Result<Vec<TopQueryItem>, AppError> {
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

    async fn list_basket_items(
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

    async fn add_basket_item(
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

    async fn update_basket_item(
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

    async fn remove_basket_item(&self, item_id: &str) -> Result<(), AppError> {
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

    async fn clear_checked_basket_items(&self) -> Result<usize, AppError> {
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

    async fn get_optimizer_settings(&self) -> Result<OptimizerSettings, AppError> {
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

    async fn save_optimizer_settings(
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

    async fn get_profile_catalog_offers(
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

    async fn upsert_aktuel_deals(
        &self,
        source_adapter: &str,
        deals: &[AktuelDeal],
    ) -> Result<usize, AppError> {
        let source_adapter = source_adapter.to_string();
        let deals = deals.to_vec();
        self.run_blocking(move |conn| {
            let tx = conn.transaction().map_err(map_db_err)?;
            let mut written = 0_usize;

            for deal in deals {
                tx.execute(
                    "INSERT INTO aktuel_deals (
                        id, chain, source_adapter, external_ref, title, brand, canonical_name,
                        unit_type, net_quantity, pack_count, promo_price_try, unit_price_try,
                        unit_price_basis, valid_from, valid_until, date_label, badge_label,
                        image_url, fetched_at
                    ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19)
                    ON CONFLICT(source_adapter, external_ref, valid_from) DO UPDATE SET
                        chain = excluded.chain,
                        title = excluded.title,
                        brand = excluded.brand,
                        canonical_name = excluded.canonical_name,
                        unit_type = excluded.unit_type,
                        net_quantity = excluded.net_quantity,
                        pack_count = excluded.pack_count,
                        promo_price_try = excluded.promo_price_try,
                        unit_price_try = excluded.unit_price_try,
                        unit_price_basis = excluded.unit_price_basis,
                        valid_until = excluded.valid_until,
                        date_label = excluded.date_label,
                        badge_label = excluded.badge_label,
                        image_url = COALESCE(excluded.image_url, aktuel_deals.image_url),
                        fetched_at = excluded.fetched_at",
                    params![
                        deal.id,
                        deal.chain.as_db_str(),
                        source_adapter,
                        deal.external_ref,
                        deal.title,
                        deal.brand,
                        deal.canonical_name,
                        deal.unit_type.as_db_str(),
                        deal.net_quantity,
                        i64::from(deal.pack_count.max(1)),
                        deal.promo_price_try,
                        deal.unit_price_try,
                        deal.unit_price_basis.map(UnitPriceBasis::as_db_str),
                        deal.valid_from,
                        deal.valid_until,
                        deal.date_label,
                        deal.badge_label,
                        deal.image_url,
                        deal.fetched_at
                    ],
                )
                .map_err(map_db_err)?;
                written += 1;
            }

            tx.commit().map_err(map_db_err)?;
            Ok(written)
        })
        .await
    }

    async fn list_active_aktuel_deals(
        &self,
        as_of_date: &str,
    ) -> Result<Vec<AktuelDeal>, AppError> {
        let as_of_date = as_of_date.trim().to_string();
        self.run_blocking(move |conn| {
            let mut stmt = conn
                .prepare(
                    "SELECT id, chain, source_adapter, external_ref, title, brand, canonical_name,
                            unit_type, net_quantity, pack_count, promo_price_try, unit_price_try,
                            unit_price_basis, valid_from, valid_until, date_label, badge_label,
                            image_url, fetched_at
                     FROM aktuel_deals
                     WHERE COALESCE(valid_until, date(valid_from, '+6 days')) >= ?1
                     ORDER BY valid_from ASC, promo_price_try ASC",
                )
                .map_err(map_db_err)?;

            let rows = stmt
                .query_map(params![as_of_date], |row| {
                    let chain_raw: String = row.get(1)?;
                    let unit_raw: String = row.get(7)?;
                    let pack_raw: i64 = row.get(9)?;
                    let basis_raw: Option<String> = row.get(12)?;
                    Ok((
                        chain_raw,
                        AktuelDeal {
                            id: row.get(0)?,
                            chain: MarketChain::Bim,
                            source_adapter: row.get(2)?,
                            external_ref: row.get(3)?,
                            title: row.get(4)?,
                            brand: row.get(5)?,
                            canonical_name: row.get(6)?,
                            unit_type: UnitType::from_db_str(&unit_raw),
                            net_quantity: row.get(8)?,
                            pack_count: pack_raw.max(1) as u32,
                            promo_price_try: row.get(10)?,
                            unit_price_try: row.get(11)?,
                            unit_price_basis: basis_raw
                                .as_deref()
                                .and_then(UnitPriceBasis::from_db_str),
                            valid_from: row.get(13)?,
                            valid_until: row.get(14)?,
                            date_label: row.get(15)?,
                            badge_label: row.get(16)?,
                            image_url: row.get(17)?,
                            fetched_at: row.get(18)?,
                        },
                    ))
                })
                .map_err(map_db_err)?;

            let mut out = Vec::new();
            for row in rows {
                let (chain_raw, mut deal) = row.map_err(map_db_err)?;
                if let Some(chain) = MarketChain::from_db_str(&chain_raw) {
                    deal.chain = chain;
                    out.push(deal);
                }
            }
            Ok(out)
        })
        .await
    }

    async fn get_aktuel_sync_state(
        &self,
        source_adapter: &str,
    ) -> Result<Option<AktuelSyncState>, AppError> {
        let source_adapter = source_adapter.to_string();
        self.run_blocking(move |conn| {
            conn.query_row(
                "SELECT source_adapter, last_fetched_at, expires_at, item_count, last_error_code
                 FROM aktuel_sync_state
                 WHERE source_adapter = ?1",
                params![source_adapter],
                |row| {
                    Ok(AktuelSyncState {
                        source_adapter: row.get(0)?,
                        last_fetched_at: row.get(1)?,
                        expires_at: row.get(2)?,
                        item_count: row.get::<_, i64>(3)?.max(0) as usize,
                        last_error_code: row.get(4)?,
                    })
                },
            )
            .optional()
            .map_err(map_db_err)
        })
        .await
    }

    async fn put_aktuel_sync_state(&self, state: &AktuelSyncState) -> Result<(), AppError> {
        let state = state.clone();
        self.run_blocking(move |conn| {
            conn.execute(
                "INSERT INTO aktuel_sync_state (
                    source_adapter, last_fetched_at, expires_at, item_count, last_error_code
                ) VALUES (?1, ?2, ?3, ?4, ?5)
                ON CONFLICT(source_adapter) DO UPDATE SET
                    last_fetched_at = excluded.last_fetched_at,
                    expires_at = excluded.expires_at,
                    item_count = excluded.item_count,
                    last_error_code = excluded.last_error_code",
                params![
                    state.source_adapter,
                    state.last_fetched_at,
                    state.expires_at,
                    state.item_count as i64,
                    state.last_error_code
                ],
            )
            .map_err(map_db_err)?;
            Ok(())
        })
        .await
    }

    async fn get_sync_state(&self) -> Result<SyncStateRecord, AppError> {
        self.run_blocking(|conn| {
            let found = conn
                .query_row(
                    "SELECT last_pushed_at, last_pulled_at, last_synced_at, last_error_code, last_error_message
                     FROM sync_state
                     WHERE id = 'default'",
                    [],
                    |row| {
                        Ok(SyncStateRecord {
                            last_pushed_at: row.get(0)?,
                            last_pulled_at: row.get(1)?,
                            last_synced_at: row.get(2)?,
                            last_error_code: row.get(3)?,
                            last_error_message: row.get(4)?,
                        })
                    },
                )
                .optional()
                .map_err(map_db_err)?;
            Ok(found.unwrap_or_default())
        })
        .await
    }

    async fn put_sync_state(&self, state: &SyncStateRecord) -> Result<(), AppError> {
        let state = state.clone();
        self.run_blocking(move |conn| {
            conn.execute(
                "INSERT INTO sync_state (
                    id, last_pushed_at, last_pulled_at, last_synced_at, last_error_code, last_error_message
                 ) VALUES ('default', ?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT(id) DO UPDATE SET
                     last_pushed_at = excluded.last_pushed_at,
                     last_pulled_at = excluded.last_pulled_at,
                     last_synced_at = excluded.last_synced_at,
                     last_error_code = excluded.last_error_code,
                     last_error_message = excluded.last_error_message",
                params![
                    state.last_pushed_at,
                    state.last_pulled_at,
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

    async fn collect_sync_changes_since(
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

            // 5. Delta fiyat gecmisi
            {
                let mut stmt = conn
                    .prepare(
                        "SELECT id, product_key, store_id, chain, price_try,
                                unit_price_try, unit_price_basis, is_discounted,
                                observed_at, last_seen_at, source_adapter
                         FROM price_history
                         WHERE ?1 = '' OR last_seen_at >= ?1 OR observed_at >= ?1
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

    async fn apply_remote_sync_changes(&self, changes: &SyncChangeSet) -> Result<usize, AppError> {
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

            // 2. Stores (eksik location_profile referansi varsa NULL yap)
            for s in &changes.stores {
                let valid_profile_id = match s.location_profile_id.as_deref() {
                    Some(pid) => {
                        let exists_local: Option<String> = tx
                            .query_row(
                                "SELECT id FROM location_profiles WHERE id = ?1",
                                params![pid],
                                |r| r.get(0),
                            )
                            .optional()
                            .map_err(map_db_err)?;
                        let exists_incoming = changes
                            .location_profiles
                            .iter()
                            .any(|lp| lp.id == pid);
                        if exists_local.is_some() || exists_incoming {
                            Some(pid.to_string())
                        } else {
                            None
                        }
                    }
                    None => None,
                };
                // Profile henuz eklenmediyse once NULL koy, step 3 sonrasi guncellemek yerine simdi profilleri once mi eklesek?
                let rows = tx
                    .execute(
                        "INSERT INTO stores (
                            id, chain, branch_name, address, latitude, longitude,
                            location_profile_id, source_adapter, updated_at
                         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, NULL, ?7, ?8)
                         ON CONFLICT(id) DO UPDATE SET
                             chain = excluded.chain,
                             branch_name = excluded.branch_name,
                             address = COALESCE(excluded.address, stores.address),
                             latitude = COALESCE(excluded.latitude, stores.latitude),
                             longitude = COALESCE(excluded.longitude, stores.longitude),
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
                            s.source_adapter,
                            s.updated_at
                        ],
                    )
                    .map_err(map_db_err)?;
                let _ = valid_profile_id;
                applied += rows;
            }

            // 3. Location profiles (tombstone ve tek aktif profil guvenligi)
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

            // Bagli store -> location_profile_id baglantisini simdi guvenle guncelle
            for s in &changes.stores {
                if let Some(pid) = s.location_profile_id.as_deref() {
                    let exists: Option<String> = tx
                        .query_row(
                            "SELECT id FROM location_profiles WHERE id = ?1",
                            params![pid],
                            |r| r.get(0),
                        )
                        .optional()
                        .map_err(map_db_err)?;
                    if exists.is_some() {
                        tx.execute(
                            "UPDATE stores SET location_profile_id = ?2 WHERE id = ?1",
                            params![s.id, pid],
                        )
                        .map_err(map_db_err)?;
                    }
                }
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
                    if existing_id != bi.id && existing_updated > bi.updated_at {
                        continue;
                    }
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
                                "UPDATE price_history SET last_seen_at = ?2 WHERE id = ?1",
                                params![ph.id, ph.last_seen_at],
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
                                "UPDATE price_history SET last_seen_at = ?2 WHERE id = ?1",
                                params![existing_id, ph.last_seen_at],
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
                                observed_at, last_seen_at, source_adapter
                             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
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
                    _ => {}
                }
            }

            tx.commit().map_err(map_db_err)?;
            Ok(applied)
        })
        .await
    }
}

fn row_to_basket_item(row: &rusqlite::Row<'_>) -> rusqlite::Result<BasketItem> {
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

fn load_products_without_offers(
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::normalizer::fold_turkish_ascii;
    use tempfile::tempdir;

    fn sample_profile(id: &str, label: &str, city: &str, district: &str, active: bool) -> LocationProfile {
        let now = now_rfc3339();
        LocationProfile {
            id: id.to_string(),
            label: label.to_string(),
            city: city.to_string(),
            district: district.to_string(),
            latitude: 40.9406,
            longitude: 40.2592,
            radius_km: 5.0,
            is_active: active,
            created_at: now.clone(),
            updated_at: now,
        }
    }

    fn sample_store(id: &str, chain: MarketChain, profile_id: &str, updated_at: &str) -> Store {
        Store {
            id: id.to_string(),
            chain,
            branch_name: format!("{id} Sube"),
            address: None,
            latitude: Some(40.94),
            longitude: Some(40.26),
            location_profile_id: Some(profile_id.to_string()),
            source_adapter: "marketfiyati".to_string(),
            updated_at: updated_at.to_string(),
        }
    }

    fn sample_product(key: &str, title: &str) -> Product {
        let now = now_rfc3339();
        Product {
            product_key: key.to_string(),
            barcode: None,
            title: title.to_string(),
            brand: Some("Teksüt".to_string()),
            canonical_name: fold_turkish_ascii(title),
            canonical_category: Some("Peynir".to_string()),
            unit_type: UnitType::Gram,
            net_quantity: Some(700.0),
            pack_count: 1,
            image_url: None,
            source_adapter: "marketfiyati".to_string(),
            first_seen_at: now.clone(),
            updated_at: now,
        }
    }

    #[tokio::test]
    async fn enables_wal_mode_on_file_database() {
        let dir = tempdir().ok();
        let db_path = dir
            .as_ref()
            .map(|d| d.path().join("test.db"))
            .unwrap_or_default();
        let repo = SqliteRepository::open(&db_path).expect("db acilmali");
        let mode = repo.journal_mode().await.expect("journal_mode okunmali");
        assert_eq!(mode.to_ascii_lowercase(), "wal");
    }

    #[tokio::test]
    async fn enforces_single_active_location_profile() {
        let repo = SqliteRepository::open_in_memory().expect("db acilmali");
        let of = sample_profile("prof-of", "Trabzon / Of", "Trabzon", "Of", true);
        let andirin = sample_profile(
            "prof-andirin",
            "Kahramanmaraş / Andırın",
            "Kahramanmaraş",
            "Andırın",
            true,
        );

        repo.upsert_location_profile(of).await.expect("of kayit");
        repo.upsert_location_profile(andirin)
            .await
            .expect("andirin kayit");

        let active = repo
            .get_active_location_profile()
            .await
            .expect("aktif okuma")
            .expect("aktif profil var");
        assert_eq!(active.id, "prof-andirin");

        let switched = repo
            .set_active_location_profile("prof-of")
            .await
            .expect("gecis");
        assert_eq!(switched.id, "prof-of");
        assert!(switched.is_active);
    }

    #[tokio::test]
    async fn fts5_matches_turkish_folded_queries_including_dotless_i() {
        let repo = SqliteRepository::open_in_memory().expect("db acilmali");
        let prof = sample_profile("prof-of", "Trabzon / Of", "Trabzon", "Of", true);
        repo.upsert_location_profile(prof).await.expect("profil");
        repo.upsert_stores(&[sample_store("bim-1", MarketChain::Bim, "prof-of", &now_rfc3339())])
            .await
            .expect("sube");
        repo.upsert_products(&[
            sample_product("p-kasar", "Teksüt Kaşar Peyniri 700 Gr"),
            sample_product("p-ispanak", "Dondurulmuş Ispanak 450 Gr"),
            sample_product("p-sut", "Sütaş Tam Yağlı Süt 1 L"),
        ])
        .await
        .expect("urunler");

        repo.record_price_observations(&[PriceObservation {
            product_key: "p-kasar".to_string(),
            store_id: "bim-1".to_string(),
            chain: MarketChain::Bim,
            price_try: 419.0,
            unit_price_try: Some(598.57),
            unit_price_basis: Some(UnitPriceBasis::Kg),
            is_discounted: false,
            observed_at: now_rfc3339(),
            source_adapter: "marketfiyati".to_string(),
        }])
        .await
        .expect("fiyat");

        let kasar_hits = repo
            .search_local_products_fts("kasar", "prof-of", 10)
            .await
            .expect("fts kasar");
        assert_eq!(kasar_hits.len(), 1);
        assert_eq!(kasar_hits[0].product.product_key, "p-kasar");
        assert_eq!(kasar_hits[0].offers.len(), 1);

        let ispanak_hits = repo
            .search_local_products_fts("ispanak", "prof-of", 10)
            .await
            .expect("fts ispanak");
        assert_eq!(ispanak_hits.len(), 1);
        assert_eq!(ispanak_hits[0].product.product_key, "p-ispanak");

        let ispanak_tr = repo
            .search_local_products_fts("Ispanak", "prof-of", 10)
            .await
            .expect("fts Ispanak");
        assert_eq!(ispanak_tr.len(), 1);

        let sut_hits = repo
            .search_local_products_fts("sut", "prof-of", 10)
            .await
            .expect("fts sut");
        assert_eq!(sut_hits.len(), 1);
        assert_eq!(sut_hits[0].product.product_key, "p-sut");
    }

    #[tokio::test]
    async fn delta_price_history_touches_same_price_and_appends_on_change() {
        let repo = SqliteRepository::open_in_memory().expect("db acilmali");
        let prof = sample_profile("prof-of", "Trabzon / Of", "Trabzon", "Of", true);
        repo.upsert_location_profile(prof).await.expect("profil");
        repo.upsert_stores(&[sample_store("bim-1", MarketChain::Bim, "prof-of", &now_rfc3339())])
            .await
            .expect("sube");
        repo.upsert_products(&[sample_product("p-1", "Teksüt Kaşar Peyniri 700 Gr")])
            .await
            .expect("urun");

        let t1 = (Utc::now() - Duration::hours(5)).to_rfc3339_opts(SecondsFormat::Secs, true);
        let t2 = (Utc::now() - Duration::hours(2)).to_rfc3339_opts(SecondsFormat::Secs, true);
        let t3 = Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true);

        let s1 = repo
            .record_price_observations(&[PriceObservation {
                product_key: "p-1".to_string(),
                store_id: "bim-1".to_string(),
                chain: MarketChain::Bim,
                price_try: 419.0,
                unit_price_try: Some(598.57),
                unit_price_basis: Some(UnitPriceBasis::Kg),
                is_discounted: false,
                observed_at: t1.clone(),
                source_adapter: "marketfiyati".to_string(),
            }])
            .await
            .expect("ilk kayit");
        assert_eq!(s1.inserted, 1);
        assert_eq!(s1.touched, 0);

        let s2 = repo
            .record_price_observations(&[PriceObservation {
                product_key: "p-1".to_string(),
                store_id: "bim-1".to_string(),
                chain: MarketChain::Bim,
                price_try: 419.0,
                unit_price_try: Some(598.57),
                unit_price_basis: Some(UnitPriceBasis::Kg),
                is_discounted: false,
                observed_at: t2.clone(),
                source_adapter: "marketfiyati".to_string(),
            }])
            .await
            .expect("ayni fiyat");
        assert_eq!(s2.inserted, 0);
        assert_eq!(s2.touched, 1);

        let s3 = repo
            .record_price_observations(&[PriceObservation {
                product_key: "p-1".to_string(),
                store_id: "bim-1".to_string(),
                chain: MarketChain::Bim,
                price_try: 399.0,
                unit_price_try: Some(570.0),
                unit_price_basis: Some(UnitPriceBasis::Kg),
                is_discounted: true,
                observed_at: t3,
                source_adapter: "marketfiyati".to_string(),
            }])
            .await
            .expect("degisen fiyat");
        assert_eq!(s3.inserted, 1);

        // Product upsert gecmisi silmemeli (INSERT OR REPLACE degil ON CONFLICT UPDATE)
        repo.upsert_products(&[sample_product("p-1", "Teksüt Kaşar Peyniri 700 Gr")])
            .await
            .expect("urun guncelle");

        let history = repo.get_price_history("p-1", 30).await.expect("gecmis");
        assert_eq!(history.len(), 2);
        assert_eq!(history[0].price_try, 419.0);
        assert_eq!(history[0].observed_at, t1);
        assert_eq!(history[0].last_seen_at, t2);
        assert_eq!(history[1].price_try, 399.0);
        assert!(history[1].is_discounted);
    }

    #[tokio::test]
    async fn caches_stores_within_24h_ttl_and_tracks_top_queries() {
        let repo = SqliteRepository::open_in_memory().expect("db acilmali");
        let prof = sample_profile("prof-of", "Trabzon / Of", "Trabzon", "Of", true);
        repo.upsert_location_profile(prof).await.expect("profil");

        let fresh = (Utc::now() - Duration::hours(2)).to_rfc3339_opts(SecondsFormat::Secs, true);
        let stale = (Utc::now() - Duration::hours(26)).to_rfc3339_opts(SecondsFormat::Secs, true);

        repo.upsert_stores(&[
            sample_store("a101-fresh", MarketChain::A101, "prof-of", &fresh),
            sample_store("sok-stale", MarketChain::Sok, "prof-of", &stale),
        ])
        .await
        .expect("subeler");

        let cached = repo
            .get_cached_stores_for_profile("prof-of", 24)
            .await
            .expect("cached");
        assert_eq!(cached.len(), 1);
        assert_eq!(cached[0].id, "a101-fresh");

        repo.upsert_products(&[
            sample_product("p-kasar", "Teksüt Kaşar Peyniri 700 Gr"),
            sample_product("p-sut", "Sütaş Tam Yağlı Süt 1 L"),
        ])
        .await
        .expect("urunler");

        // Ham yarim aramalar kesinlikle top_queries icine yazilmamali
        repo.record_query_interaction("kas", "kaş", None, InteractionKind::Search)
            .await
            .expect("ignored search");
        repo.record_query_interaction("kasa", "kaşa", Some("p-kasar"), InteractionKind::Search)
            .await
            .expect("ignored search with key");

        // Yalnizca gercek urun etkilesimleri (View + product_key) kaydedilmeli
        repo.record_query_interaction(
            "teksut kasar peyniri 700 gr",
            "Teksüt Kaşar Peyniri 700 Gr",
            Some("p-kasar"),
            InteractionKind::View,
        )
        .await
        .expect("v1");
        repo.record_query_interaction(
            "teksut kasar peyniri 700 gr",
            "Teksüt Kaşar Peyniri 700 Gr",
            Some("p-kasar"),
            InteractionKind::View,
        )
        .await
        .expect("v2");
        repo.record_query_interaction(
            "sutas tam yagli sut 1 l",
            "Sütaş Tam Yağlı Süt 1 L",
            Some("p-sut"),
            InteractionKind::View,
        )
        .await
        .expect("v3");

        let top = repo.get_top_queries(20).await.expect("top");
        assert_eq!(top.len(), 2);
        assert_eq!(top[0].normalized_query, "teksut kasar peyniri 700 gr");
        assert_eq!(top[0].view_count, 2);
        assert_eq!(top[0].canonical_product_key.as_deref(), Some("p-kasar"));
    }

    #[tokio::test]
    async fn migration_0003_cleans_corrupted_bim_deals_and_partial_queries() {
        let conn = Connection::open_in_memory().expect("db");
        conn.execute_batch("PRAGMA foreign_keys = ON;").expect("fk");
        SqliteRepository::apply_migration(&conn, 1, SCHEMA_0001_SQL).expect("m1");
        SqliteRepository::apply_migration(&conn, 2, SCHEMA_0002_SQL).expect("m2");

        let now = now_rfc3339();
        conn.execute(
            "INSERT INTO products (
                product_key, title, canonical_name, unit_type, pack_count, source_adapter, first_seen_at, updated_at
             ) VALUES ('p-real', 'Gerçek Ürün 500 g', 'gercek urun 500 g', 'GRAM', 1, 'marketfiyati', ?1, ?1)",
            params![now],
        )
        .expect("prod");
        conn.execute(
            "INSERT INTO top_queries (normalized_query, display_label, canonical_product_key, search_count, view_count, is_pinned, last_interacted_at)
             VALUES ('kas', 'kaş', NULL, 2, 0, 0, ?1),
                    ('kasa', 'kaşa', 'p-real', 1, 0, 0, ?1),
                    ('gercek urun 500 g', 'Gerçek Ürün 500 g', 'p-real', 0, 3, 0, ?1)",
            params![now],
        )
        .expect("tq");
        conn.execute(
            "INSERT INTO aktuel_deals (
                id, chain, source_adapter, external_ref, title, canonical_name, unit_type,
                pack_count, promo_price_try, valid_from, date_label, badge_label, fetched_at
             ) VALUES ('bad-1', 'BIM', 'bim_aktuel', 'ref-1', 'Bozuk', 'bozuk', 'UNKNOWN', 1, 28900.0, '2026-12-25', '25 Aralık', 'Cuma BİM 28900 ₺', ?1)",
            params![now],
        )
        .expect("deal");
        conn.execute(
            "INSERT INTO aktuel_sync_state (source_adapter, last_fetched_at, expires_at, item_count)
             VALUES ('bim_aktuel', ?1, ?1, 1)",
            params![now],
        )
        .expect("sync_state");

        SqliteRepository::apply_migration(&conn, 3, SCHEMA_0003_SQL).expect("m3");

        let deals_left: i64 = conn
            .query_row("SELECT COUNT(*) FROM aktuel_deals", [], |r| r.get(0))
            .expect("count deals");
        let sync_left: i64 = conn
            .query_row("SELECT COUNT(*) FROM aktuel_sync_state", [], |r| r.get(0))
            .expect("count sync");
        let tq_left: i64 = conn
            .query_row("SELECT COUNT(*) FROM top_queries", [], |r| r.get(0))
            .expect("count tq");
        assert_eq!(deals_left, 0);
        assert_eq!(sync_left, 0);
        assert_eq!(tq_left, 1);
    }

    #[tokio::test]
    async fn basket_crud_unique_increment_settings_and_aktuel_deals() {
        let repo = SqliteRepository::open_in_memory().expect("db acilmali");
        let prof = sample_profile("prof-of", "Trabzon / Of", "Trabzon", "Of", true);
        repo.upsert_location_profile(prof).await.expect("profil");
        repo.upsert_stores(&[sample_store("bim-1", MarketChain::Bim, "prof-of", &now_rfc3339())])
            .await
            .expect("sube");
        repo.upsert_products(&[
            sample_product("p-1", "Teksüt Kaşar Peyniri 700 Gr"),
            sample_product("p-2", "Sütaş Kaşar Peyniri 500 Gr"),
        ])
        .await
        .expect("urunler");
        repo.record_price_observations(&[PriceObservation {
            product_key: "p-1".to_string(),
            store_id: "bim-1".to_string(),
            chain: MarketChain::Bim,
            price_try: 419.0,
            unit_price_try: Some(598.57),
            unit_price_basis: Some(UnitPriceBasis::Kg),
            is_discounted: false,
            observed_at: now_rfc3339(),
            source_adapter: "marketfiyati".to_string(),
        }])
        .await
        .expect("fiyat");

        // Sepete ekle + ayni urunu tekrar ekle -> adet artar, tek satir kalir
        let added1 = repo.add_basket_item("p-1", 1, Some("Tostluk")).await.expect("add1");
        assert_eq!(added1.quantity, 1);
        assert_eq!(added1.note.as_deref(), Some("Tostluk"));

        let added2 = repo.add_basket_item("p-1", 2, None).await.expect("add2");
        assert_eq!(added2.id, added1.id);
        assert_eq!(added2.quantity, 3);
        assert_eq!(added2.note.as_deref(), Some("Tostluk"));

        let _ = repo.add_basket_item("p-2", 1, None).await.expect("add p-2");
        let list = repo.list_basket_items(Some("prof-of")).await.expect("list");
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].offers.len(), 1);

        // Checked isaretle ve temizle
        let updated = repo
            .update_basket_item(&added1.id, Some(2), Some(None), Some(true))
            .await
            .expect("update");
        assert_eq!(updated.quantity, 2);
        assert!(updated.note.is_none());
        assert!(updated.is_checked);

        let cleared = repo.clear_checked_basket_items().await.expect("clear");
        assert_eq!(cleared, 1);
        assert_eq!(repo.list_basket_items(Some("prof-of")).await.expect("list2").len(), 1);

        // Default optimizer ayarlari ve guncelleme
        let default_settings = repo.get_optimizer_settings().await.expect("settings");
        assert_eq!(default_settings.max_stores, 2);
        assert_eq!(default_settings.min_savings_try, 50.0);

        let saved = repo
            .save_optimizer_settings(OptimizerSettings {
                max_stores: 3,
                min_savings_try: 35.0,
                updated_at: now_rfc3339(),
            })
            .await
            .expect("save settings");
        assert_eq!(saved.max_stores, 3);
        assert_eq!(saved.min_savings_try, 35.0);

        // Katalog aday havuzu (Turkce katlanmis kategori eslesmesi)
        let pool = repo
            .get_profile_catalog_offers("prof-of", &["peynır".to_string()], &[])
            .await
            .expect("pool");
        assert_eq!(pool.len(), 1);
        assert_eq!(pool[0].product.product_key, "p-1");

        // Aktuel firsat kaydi + tarih filtresi
        let active_deal = AktuelDeal {
            id: "deal-1".to_string(),
            chain: MarketChain::Bim,
            source_adapter: "bim_aktuel".to_string(),
            external_ref: "kasar-1".to_string(),
            title: "Teksüt Kaşar Peyniri 1 Kg".to_string(),
            brand: Some("Teksüt".to_string()),
            canonical_name: fold_turkish_ascii("Teksüt Kaşar Peyniri 1 Kg"),
            unit_type: UnitType::Gram,
            net_quantity: Some(1000.0),
            pack_count: 1,
            promo_price_try: 499.0,
            unit_price_try: Some(499.0),
            unit_price_basis: Some(UnitPriceBasis::Kg),
            valid_from: "2026-12-25".to_string(),
            valid_until: Some("2026-12-31".to_string()),
            date_label: "25 Aralık Cuma".to_string(),
            badge_label: "Cuma BİM 499 ₺".to_string(),
            image_url: None,
            fetched_at: now_rfc3339(),
        };
        let expired_deal = AktuelDeal {
            id: "deal-old".to_string(),
            external_ref: "kasar-old".to_string(),
            valid_from: "2026-12-01".to_string(),
            valid_until: Some("2026-12-07".to_string()),
            ..active_deal.clone()
        };
        repo.upsert_aktuel_deals("bim_aktuel", &[active_deal, expired_deal])
            .await
            .expect("upsert deals");

        let active = repo.list_active_aktuel_deals("2026-12-26").await.expect("active deals");
        assert_eq!(active.len(), 1);
        assert_eq!(active[0].external_ref, "kasar-1");

        let sync_state = AktuelSyncState {
            source_adapter: "bim_aktuel".to_string(),
            last_fetched_at: now_rfc3339(),
            expires_at: (Utc::now() + Duration::hours(6)).to_rfc3339_opts(SecondsFormat::Secs, true),
            item_count: 1,
            last_error_code: None,
        };
        repo.put_aktuel_sync_state(&sync_state).await.expect("put sync");
        let loaded_sync = repo.get_aktuel_sync_state("bim_aktuel").await.expect("get sync");
        assert_eq!(loaded_sync.map(|s| s.item_count), Some(1));
    }
}
