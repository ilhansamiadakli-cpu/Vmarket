use crate::domain::models::{
    DeltaWriteSummary, InteractionKind, LocationProfile, MarketChain, PriceHistoryPoint,
    PriceObservation, Product, ProductWithOffers, SearchCacheEntry, Store, StoreOffer,
    TopQueryItem, UnitPriceBasis, UnitType,
};
use crate::domain::normalizer::tokenize_for_fts;
use crate::error::{AppError, ErrorCode};
use crate::storage::StorageRepository;
use async_trait::async_trait;
use chrono::{DateTime, Duration, SecondsFormat, Utc};
use rusqlite::{params, Connection, OptionalExtension, Transaction};
use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};
use ulid::Ulid;

const SCHEMA_0001_SQL: &str = include_str!("../../migrations/0001_initial_schema.sql");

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

        conn.execute_batch(SCHEMA_0001_SQL).map_err(map_db_err)?;

        let applied: Option<i64> = conn
            .query_row(
                "SELECT version FROM schema_migrations WHERE version = 1",
                [],
                |row| row.get(0),
            )
            .optional()
            .map_err(map_db_err)?;

        if applied.is_none() {
            conn.execute(
                "INSERT INTO schema_migrations (version, applied_at) VALUES (1, ?1)",
                params![now_rfc3339()],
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
            out.push(ProductWithOffers { product, offers });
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

            tx.execute(
                "DELETE FROM location_profiles WHERE id = ?1",
                params![profile_id],
            )
            .map_err(map_db_err)?;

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
        let normalized_query = normalized_query.trim().to_string();
        if normalized_query.is_empty() {
            return Ok(());
        }
        let display_label = display_label.trim().to_string();
        let product_key = product_key.map(|k| k.to_string());

        self.run_blocking(move |conn| {
            let now = now_rfc3339();
            let (init_search, init_view) = match kind {
                InteractionKind::Search => (1_i64, 0_i64),
                InteractionKind::View => (0_i64, 1_i64),
            };

            conn.execute(
                "INSERT INTO top_queries (
                    normalized_query, display_label, canonical_product_key,
                    search_count, view_count, is_pinned, last_interacted_at
                ) VALUES (?1, ?2, ?3, ?4, ?5, 0, ?6)
                ON CONFLICT(normalized_query) DO UPDATE SET
                    display_label = excluded.display_label,
                    canonical_product_key = COALESCE(excluded.canonical_product_key, top_queries.canonical_product_key),
                    search_count = top_queries.search_count + ?4,
                    view_count = top_queries.view_count + ?5,
                    last_interacted_at = excluded.last_interacted_at",
                params![
                    normalized_query,
                    display_label,
                    product_key,
                    init_search,
                    init_view,
                    now
                ],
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
                     ORDER BY is_pinned DESC, search_count DESC, view_count DESC, last_interacted_at DESC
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

        repo.record_query_interaction("kasar peyniri", "Kaşar Peyniri", None, InteractionKind::Search)
            .await
            .expect("q1");
        repo.record_query_interaction("kasar peyniri", "Kaşar Peyniri", None, InteractionKind::Search)
            .await
            .expect("q2");
        repo.record_query_interaction("sut", "Süt", None, InteractionKind::Search)
            .await
            .expect("q3");

        let top = repo.get_top_queries(20).await.expect("top");
        assert_eq!(top.len(), 2);
        assert_eq!(top[0].normalized_query, "kasar peyniri");
        assert_eq!(top[0].search_count, 2);
    }
}
