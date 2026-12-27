use super::{map_db_err, SqliteRepository};
use crate::domain::models::{AktuelDeal, AktuelSyncState, MarketChain, UnitPriceBasis, UnitType};
use crate::error::AppError;
use rusqlite::{params, OptionalExtension};

impl SqliteRepository {
    pub(super) async fn upsert_aktuel_deals_impl(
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


    pub(super) async fn list_active_aktuel_deals_impl(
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


    pub(super) async fn get_aktuel_deal_by_id_impl(
        &self,
        deal_id: &str,
    ) -> Result<Option<AktuelDeal>, AppError> {
        let deal_id = deal_id.trim().to_string();
        self.run_blocking(move |conn| {
            let row = conn
                .query_row(
                    "SELECT id, chain, source_adapter, external_ref, title, brand, canonical_name,
                            unit_type, net_quantity, pack_count, promo_price_try, unit_price_try,
                            unit_price_basis, valid_from, valid_until, date_label, badge_label,
                            image_url, fetched_at
                     FROM aktuel_deals
                     WHERE id = ?1",
                    params![deal_id],
                    |row| {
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
                    },
                )
                .optional()
                .map_err(map_db_err)?;

            Ok(row.and_then(|(chain_raw, mut deal)| {
                let chain = MarketChain::from_db_str(&chain_raw)?;
                deal.chain = chain;
                Some(deal)
            }))
        })
        .await
    }

    pub(super) async fn get_aktuel_sync_state_impl(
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

    pub(super) async fn list_aktuel_sync_states_impl(&self) -> Result<Vec<AktuelSyncState>, AppError> {
        self.run_blocking(|conn| {
            let mut stmt = conn
                .prepare(
                    "SELECT source_adapter, last_fetched_at, expires_at, item_count, last_error_code
                     FROM aktuel_sync_state
                     ORDER BY source_adapter ASC",
                )
                .map_err(map_db_err)?;
            let rows = stmt
                .query_map([], |row| {
                    Ok(AktuelSyncState {
                        source_adapter: row.get(0)?,
                        last_fetched_at: row.get(1)?,
                        expires_at: row.get(2)?,
                        item_count: row.get::<_, i64>(3)?.max(0) as usize,
                        last_error_code: row.get(4)?,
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


    pub(super) async fn put_aktuel_sync_state_impl(&self, state: &AktuelSyncState) -> Result<(), AppError> {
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

}
