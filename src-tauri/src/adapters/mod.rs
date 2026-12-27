pub mod bim_aktuel;
pub mod marketfiyati;

use crate::domain::models::{AktuelDeal, LocationProfile, PriceObservation, Product, Store};
use crate::error::AppError;
use async_trait::async_trait;
use futures::future::join_all;
use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;
use tokio_util::sync::CancellationToken;

pub const ADAPTER_REQUEST_TIMEOUT_SECS: u64 = 6;
pub const ADAPTER_CONNECT_TIMEOUT_SECS: u64 = 3;

#[derive(Debug, Clone, Default)]
pub struct AdapterSearchBatch {
    pub stores: Vec<Store>,
    pub products: Vec<Product>,
    pub observations: Vec<PriceObservation>,
    pub warnings: Vec<AppError>,
}

#[derive(Debug, Clone, Default)]
pub struct AktuelBatch {
    pub deals: Vec<AktuelDeal>,
    pub warnings: Vec<AppError>,
    pub succeeded_sources: HashSet<String>,
}

#[async_trait]
pub trait AktuelSourceAdapter: Send + Sync {
    fn source_id(&self) -> &'static str;

    async fn fetch_weekly_deals(
        &self,
        cancel: CancellationToken,
    ) -> Result<AktuelBatch, AppError>;
}

/// Birden fazla haftalik aktuel adaptorunu kismi basari destegiyle paralel sorgular.
pub async fn fetch_aktuel_partial(
    adapters: &[Arc<dyn AktuelSourceAdapter>],
    cancel: CancellationToken,
) -> (AktuelBatch, usize) {
    let futures_vec = adapters.iter().map(|adapter| {
        let adapter = Arc::clone(adapter);
        let child_cancel = cancel.child_token();

        async move {
            let source_id = adapter.source_id();
            let result = tokio::time::timeout(
                Duration::from_secs(ADAPTER_REQUEST_TIMEOUT_SECS),
                adapter.fetch_weekly_deals(child_cancel),
            )
            .await;

            let outcome = match result {
                Ok(inner) => inner,
                Err(_) => Err(AppError::new(
                    crate::error::ErrorCode::NetTimeout,
                    format!(
                        "{source_id} aktüel isteği {ADAPTER_REQUEST_TIMEOUT_SECS} sn içinde yanıt vermedi"
                    ),
                    true,
                )
                .with_source(source_id)),
            };
            (source_id, outcome)
        }
    });

    let results = join_all(futures_vec).await;
    let mut merged = AktuelBatch::default();
    let mut succeeded = 0_usize;

    for (source_id, res) in results {
        match res {
            Ok(batch) => {
                succeeded += 1;
                merged.succeeded_sources.insert(source_id.to_string());
                merged.deals.extend(batch.deals);
                merged.warnings.extend(batch.warnings);
            }
            Err(err) => {
                let err = if err.source.is_none() {
                    err.with_source(source_id)
                } else {
                    err
                };
                merged.warnings.push(err);
            }
        }
    }

    (merged, succeeded)
}

#[async_trait]
pub trait MarketSourceAdapter: Send + Sync {
    fn source_id(&self) -> &'static str;

    async fn fetch_nearest_stores(
        &self,
        profile: &LocationProfile,
        cancel: CancellationToken,
    ) -> Result<Vec<Store>, AppError>;

    async fn search_by_depots(
        &self,
        query: &str,
        profile: &LocationProfile,
        depot_ids: &[String],
        cancel: CancellationToken,
    ) -> Result<AdapterSearchBatch, AppError>;
}

/// Birden fazla adaptoru kismi basari (partial degradation) destegiyle paralel sorgular.
/// Tek bir kaynagin zaman asimi veya cokmesi diger kaynaklarin sonucunu iptal etmez.
pub async fn search_adapters_partial(
    adapters: &[Arc<dyn MarketSourceAdapter>],
    query: &str,
    profile: &LocationProfile,
    depot_ids: &[String],
    cancel: CancellationToken,
) -> (AdapterSearchBatch, usize) {
    let futures_vec = adapters.iter().map(|adapter| {
        let adapter = Arc::clone(adapter);
        let query = query.to_string();
        let profile = profile.clone();
        let depot_ids = depot_ids.to_vec();
        let child_cancel = cancel.child_token();

        async move {
            let source_id = adapter.source_id();
            let result = tokio::time::timeout(
                Duration::from_secs(ADAPTER_REQUEST_TIMEOUT_SECS),
                adapter.search_by_depots(&query, &profile, &depot_ids, child_cancel),
            )
            .await;

            match result {
                Ok(inner) => inner,
                Err(_) => Err(AppError::new(
                    crate::error::ErrorCode::NetTimeout,
                    format!("{source_id} istegi {ADAPTER_REQUEST_TIMEOUT_SECS} sn icinde yanit vermedi"),
                    true,
                )
                .with_source(source_id)),
            }
        }
    });

    let results = join_all(futures_vec).await;
    let mut merged = AdapterSearchBatch::default();
    let mut succeeded = 0_usize;

    for res in results {
        match res {
            Ok(batch) => {
                succeeded += 1;
                merged.stores.extend(batch.stores);
                merged.products.extend(batch.products);
                merged.observations.extend(batch.observations);
                merged.warnings.extend(batch.warnings);
            }
            Err(err) => {
                merged.warnings.push(err);
            }
        }
    }

    (merged, succeeded)
}
