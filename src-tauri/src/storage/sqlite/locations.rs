use super::{
    deactivate_all_profiles, map_db_err, now_rfc3339, row_to_location_profile, SqliteRepository,
};
use crate::domain::models::{LocationProfile, MarketChain, Store};
use crate::error::{AppError, ErrorCode};
use chrono::{Duration, SecondsFormat, Utc};
use rusqlite::{params, OptionalExtension};

impl SqliteRepository {
    pub(super) async fn list_location_profiles_impl(&self) -> Result<Vec<LocationProfile>, AppError> {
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


    pub(super) async fn get_active_location_profile_impl(&self) -> Result<Option<LocationProfile>, AppError> {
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


    pub(super) async fn upsert_location_profile_impl(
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


    pub(super) async fn set_active_location_profile_impl(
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


    pub(super) async fn delete_location_profile_impl(&self, profile_id: &str) -> Result<(), AppError> {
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


    pub(super) async fn get_cached_stores_for_profile_impl(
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


    pub(super) async fn upsert_stores_impl(&self, stores: &[Store]) -> Result<(), AppError> {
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

}
