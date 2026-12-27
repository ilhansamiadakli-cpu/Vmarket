use crate::adapters::{search_adapters_partial, MarketSourceAdapter};
use crate::domain::models::{LocationProfile, SearchCacheEntry, SearchResponse};
use crate::domain::normalizer::fold_turkish_ascii;
use crate::error::{AppError, ErrorCode};
use crate::services::aktuel::AktuelService;
use crate::storage::sqlite::is_cache_fresh;
use crate::storage::StorageRepository;
use chrono::{Duration, SecondsFormat, Utc};
use std::collections::HashSet;
use std::sync::{Arc, Mutex};
use tokio_util::sync::CancellationToken;

pub const SEARCH_CACHE_TTL_HOURS: i64 = 4;
pub const STORE_CACHE_TTL_HOURS: i64 = 24;

pub struct SearchService {
    repo: Arc<dyn StorageRepository>,
    adapters: Vec<Arc<dyn MarketSourceAdapter>>,
    aktuel: Option<Arc<AktuelService>>,
    active_cancel: Mutex<Option<CancellationToken>>,
}

impl SearchService {
    pub fn new(
        repo: Arc<dyn StorageRepository>,
        adapters: Vec<Arc<dyn MarketSourceAdapter>>,
    ) -> Self {
        Self {
            repo,
            adapters,
            aktuel: None,
            active_cancel: Mutex::new(None),
        }
    }

    pub fn with_aktuel(mut self, aktuel: Arc<AktuelService>) -> Self {
        self.aktuel = Some(aktuel);
        self
    }

    pub fn cancel_active_search(&self) {
        if let Ok(mut guard) = self.active_cancel.lock() {
            if let Some(token) = guard.take() {
                token.cancel();
            }
        }
    }

    fn begin_search_token(&self) -> CancellationToken {
        let next = CancellationToken::new();
        if let Ok(mut guard) = self.active_cancel.lock() {
            if let Some(prev) = guard.replace(next.clone()) {
                prev.cancel();
            }
        }
        next
    }

    async fn resolve_depots_with_24h_cache(
        &self,
        profile: &LocationProfile,
        cancel: CancellationToken,
    ) -> Result<(Vec<String>, Vec<AppError>), AppError> {
        let cached = self
            .repo
            .get_cached_stores_for_profile(&profile.id, STORE_CACHE_TTL_HOURS)
            .await?;

        if !cached.is_empty() {
            let depot_ids: Vec<String> = cached.into_iter().map(|s| s.id).collect();
            return Ok((depot_ids, Vec::new()));
        }

        let mut stores = Vec::new();
        let mut seen = HashSet::new();
        let mut warnings = Vec::new();

        for adapter in &self.adapters {
            match adapter
                .fetch_nearest_stores(profile, cancel.child_token())
                .await
            {
                Ok(found) => {
                    for store in found {
                        if seen.insert(store.id.clone()) {
                            stores.push(store);
                        }
                    }
                }
                Err(err) => warnings.push(err),
            }
        }

        if stores.is_empty() {
            let fallback_err = warnings.into_iter().next().unwrap_or_else(|| {
                AppError::new(
                    ErrorCode::LocationNoBranch,
                    "Secili konumda hedef market subesi bulunamadi",
                    false,
                )
            });
            return Err(fallback_err);
        }

        self.repo.upsert_stores(&stores).await?;
        let depot_ids = stores.into_iter().map(|s| s.id).collect();
        Ok((depot_ids, warnings))
    }

    pub async fn search(
        &self,
        raw_query: &str,
        force_refresh: bool,
    ) -> Result<SearchResponse, AppError> {
        self.search_internal(raw_query, force_refresh, None).await
    }

    pub async fn search_isolated(
        &self,
        raw_query: &str,
        force_refresh: bool,
        cancel: CancellationToken,
    ) -> Result<SearchResponse, AppError> {
        self.search_internal(raw_query, force_refresh, Some(cancel))
            .await
    }

    async fn search_internal(
        &self,
        raw_query: &str,
        force_refresh: bool,
        external_cancel: Option<CancellationToken>,
    ) -> Result<SearchResponse, AppError> {
        let trimmed = raw_query.trim();
        let normalized_query = fold_turkish_ascii(trimmed);
        if normalized_query.is_empty() {
            return Err(AppError::new(
                ErrorCode::AdapterSchemaDrift,
                "Arama terimi bos olamaz",
                false,
            ));
        }

        let profile = self
            .repo
            .get_active_location_profile()
            .await?
            .ok_or_else(|| {
                AppError::new(
                    ErrorCode::LocationNoBranch,
                    "Once bir konum profili secin",
                    false,
                )
            })?;

        let now = Utc::now();
        let cached_entry = self
            .repo
            .get_search_cache(&profile.id, &normalized_query)
            .await?;

        if !force_refresh {
            if let Some(entry) = cached_entry.as_ref() {
                if is_cache_fresh(entry, now) {
                    let mut products = self
                        .repo
                        .get_latest_offers_for_products(&entry.result_product_keys, &profile.id)
                        .await?;
                    if let Some(aktuel) = &self.aktuel {
                        aktuel.attach_badges_to_products(&mut products).await;
                    }
                    let warnings: Vec<AppError> = entry
                        .partial_errors_json
                        .as_deref()
                        .and_then(|raw| serde_json::from_str(raw).ok())
                        .unwrap_or_default();

                    return Ok(SearchResponse {
                        query: trimmed.to_string(),
                        normalized_query,
                        location_profile_id: profile.id,
                        products,
                        from_cache: true,
                        is_stale: false,
                        fetched_at: Some(entry.fetched_at.clone()),
                        warnings,
                    });
                }
            }
        }

        let cancel = match external_cancel {
            Some(token) => token,
            None => self.begin_search_token(),
        };
        let (depot_ids, mut warnings) = match self
            .resolve_depots_with_24h_cache(&profile, cancel.clone())
            .await
        {
            Ok(res) => res,
            Err(err) => {
                return self
                    .fallback_stale_or_error(
                        trimmed,
                        &normalized_query,
                        &profile,
                        cached_entry,
                        vec![err],
                    )
                    .await;
            }
        };

        let (batch, succeeded) = search_adapters_partial(
            &self.adapters,
            trimmed,
            &profile,
            &depot_ids,
            cancel,
        )
        .await;
        warnings.extend(batch.warnings);

        if succeeded == 0 {
            return self
                .fallback_stale_or_error(
                    trimmed,
                    &normalized_query,
                    &profile,
                    cached_entry,
                    warnings,
                )
                .await;
        }

        if !batch.stores.is_empty() {
            self.repo.upsert_stores(&batch.stores).await?;
        }
        if !batch.products.is_empty() {
            self.repo.upsert_products(&batch.products).await?;
        }
        if !batch.observations.is_empty() {
            self.repo
                .record_price_observations(&batch.observations)
                .await?;
        }

        let product_keys: Vec<String> = batch
            .products
            .iter()
            .map(|p| p.product_key.clone())
            .collect();
        let fetched_at = now.to_rfc3339_opts(SecondsFormat::Secs, true);
        let expires_at =
            (now + Duration::hours(SEARCH_CACHE_TTL_HOURS)).to_rfc3339_opts(SecondsFormat::Secs, true);
        let partial_errors_json = if warnings.is_empty() {
            None
        } else {
            serde_json::to_string(&warnings).ok()
        };

        let cache_entry = SearchCacheEntry {
            cache_key: format!("{}:{}", profile.id, normalized_query),
            location_profile_id: profile.id.clone(),
            normalized_query: normalized_query.clone(),
            result_product_keys: product_keys.clone(),
            partial_errors_json,
            fetched_at: fetched_at.clone(),
            expires_at,
        };
        self.repo.put_search_cache(&cache_entry).await?;

        let mut products = self
            .repo
            .get_latest_offers_for_products(&product_keys, &profile.id)
            .await?;
        if let Some(aktuel) = &self.aktuel {
            aktuel.attach_badges_to_products(&mut products).await;
        }

        Ok(SearchResponse {
            query: trimmed.to_string(),
            normalized_query,
            location_profile_id: profile.id,
            products,
            from_cache: false,
            is_stale: false,
            fetched_at: Some(fetched_at),
            warnings,
        })
    }

    async fn fallback_stale_or_error(
        &self,
        raw_query: &str,
        normalized_query: &str,
        profile: &LocationProfile,
        cached_entry: Option<SearchCacheEntry>,
        warnings: Vec<AppError>,
    ) -> Result<SearchResponse, AppError> {
        if let Some(entry) = cached_entry {
            let mut products = self
                .repo
                .get_latest_offers_for_products(&entry.result_product_keys, &profile.id)
                .await?;
            if !products.is_empty() {
                if let Some(aktuel) = &self.aktuel {
                    aktuel.attach_badges_to_products(&mut products).await;
                }
                return Ok(SearchResponse {
                    query: raw_query.to_string(),
                    normalized_query: normalized_query.to_string(),
                    location_profile_id: profile.id.clone(),
                    products,
                    from_cache: true,
                    is_stale: true,
                    fetched_at: Some(entry.fetched_at),
                    warnings,
                });
            }
        }

        let mut local_fts = self
            .repo
            .search_local_products_fts(normalized_query, &profile.id, 24)
            .await?;
        if !local_fts.is_empty() {
            if let Some(aktuel) = &self.aktuel {
                aktuel.attach_badges_to_products(&mut local_fts).await;
            }
            return Ok(SearchResponse {
                query: raw_query.to_string(),
                normalized_query: normalized_query.to_string(),
                location_profile_id: profile.id.clone(),
                products: local_fts,
                from_cache: true,
                is_stale: true,
                fetched_at: None,
                warnings,
            });
        }

        Err(warnings.into_iter().next().unwrap_or_else(|| {
            AppError::new(
                ErrorCode::NetOffline,
                "Internet baglantisi yok ve yerel onbellek bos",
                true,
            )
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adapters::AdapterSearchBatch;
    use crate::domain::models::{MarketChain, PriceObservation, Product, Store, UnitPriceBasis, UnitType};
    use crate::storage::sqlite::SqliteRepository;
    use async_trait::async_trait;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    struct StubAdapter {
        nearest_calls: AtomicUsize,
        search_calls: AtomicUsize,
        fail_offline: AtomicBool,
    }

    #[async_trait]
    impl MarketSourceAdapter for StubAdapter {
        fn source_id(&self) -> &'static str {
            "stub"
        }

        async fn fetch_nearest_stores(
            &self,
            profile: &LocationProfile,
            _cancel: CancellationToken,
        ) -> Result<Vec<Store>, AppError> {
            self.nearest_calls.fetch_add(1, Ordering::SeqCst);
            if self.fail_offline.load(Ordering::SeqCst) {
                return Err(AppError::new(ErrorCode::NetOffline, "offline", true).with_source("stub"));
            }
            Ok(vec![Store {
                id: "bim-stub-1".to_string(),
                chain: MarketChain::Bim,
                branch_name: "Of Merkez BIM".to_string(),
                address: None,
                latitude: Some(profile.latitude),
                longitude: Some(profile.longitude),
                location_profile_id: Some(profile.id.clone()),
                source_adapter: "stub".to_string(),
                updated_at: Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true),
            }])
        }

        async fn search_by_depots(
            &self,
            _query: &str,
            profile: &LocationProfile,
            depot_ids: &[String],
            _cancel: CancellationToken,
        ) -> Result<AdapterSearchBatch, AppError> {
            self.search_calls.fetch_add(1, Ordering::SeqCst);
            if self.fail_offline.load(Ordering::SeqCst) {
                return Err(AppError::new(ErrorCode::NetOffline, "offline", true).with_source("stub"));
            }
            assert!(depot_ids.iter().any(|id| id == "bim-stub-1"));
            let now = Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true);
            Ok(AdapterSearchBatch {
                stores: vec![Store {
                    id: "bim-stub-1".to_string(),
                    chain: MarketChain::Bim,
                    branch_name: "Of Merkez BIM".to_string(),
                    address: None,
                    latitude: Some(profile.latitude),
                    longitude: Some(profile.longitude),
                    location_profile_id: Some(profile.id.clone()),
                    source_adapter: "stub".to_string(),
                    updated_at: now.clone(),
                }],
                products: vec![Product {
                    product_key: "src:stub:1".to_string(),
                    barcode: None,
                    title: "Test Kaşar Peyniri 500 Gr".to_string(),
                    brand: Some("Test".to_string()),
                    canonical_name: fold_turkish_ascii("Test Kaşar Peyniri 500 Gr"),
                    canonical_category: Some("Peynir".to_string()),
                    unit_type: UnitType::Gram,
                    net_quantity: Some(500.0),
                    pack_count: 1,
                    image_url: None,
                    source_adapter: "stub".to_string(),
                    first_seen_at: now.clone(),
                    updated_at: now.clone(),
                }],
                observations: vec![PriceObservation {
                    product_key: "src:stub:1".to_string(),
                    store_id: "bim-stub-1".to_string(),
                    chain: MarketChain::Bim,
                    price_try: 250.0,
                    unit_price_try: Some(500.0),
                    unit_price_basis: Some(UnitPriceBasis::Kg),
                    is_discounted: false,
                    observed_at: now,
                    source_adapter: "stub".to_string(),
                }],
                warnings: vec![],
            })
        }
    }

    async fn setup_service() -> (Arc<SqliteRepository>, Arc<StubAdapter>, SearchService) {
        let repo = Arc::new(SqliteRepository::open_in_memory().expect("db"));
        let now = Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true);
        repo.upsert_location_profile(LocationProfile {
            id: "prof-of".to_string(),
            label: "Trabzon / Of".to_string(),
            city: "Trabzon".to_string(),
            district: "Of".to_string(),
            latitude: 40.9406,
            longitude: 40.2592,
            radius_km: 5.0,
            is_active: true,
            created_at: now.clone(),
            updated_at: now,
        })
        .await
        .expect("profile");

        let stub = Arc::new(StubAdapter {
            nearest_calls: AtomicUsize::new(0),
            search_calls: AtomicUsize::new(0),
            fail_offline: AtomicBool::new(false),
        });
        let service = SearchService::new(repo.clone(), vec![stub.clone()]);
        (repo, stub, service)
    }

    #[tokio::test]
    async fn reuses_cached_stores_for_24h_and_serves_search_ttl_cache() {
        let (_repo, stub, service) = setup_service().await;

        let r1 = service.search("kaşar peyniri", false).await.expect("r1");
        assert!(!r1.from_cache);
        assert_eq!(stub.nearest_calls.load(Ordering::SeqCst), 1);
        assert_eq!(stub.search_calls.load(Ordering::SeqCst), 1);

        // TTL icinde tekrar -> ne nearest ne search tekrar cagrilir
        let r2 = service.search("kasar peyniri", false).await.expect("r2");
        assert!(r2.from_cache);
        assert!(!r2.is_stale);
        assert_eq!(stub.nearest_calls.load(Ordering::SeqCst), 1);
        assert_eq!(stub.search_calls.load(Ordering::SeqCst), 1);

        // force_refresh -> search tekrar cagrilir, AMA 24s sube onbellegi nedeniyle nearest CAGRILMAZ
        let r3 = service.search("kaşar peyniri", true).await.expect("r3");
        assert!(!r3.from_cache);
        assert_eq!(stub.nearest_calls.load(Ordering::SeqCst), 1);
        assert_eq!(stub.search_calls.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn returns_stale_cache_when_adapter_is_offline() {
        let (repo, stub, service) = setup_service().await;
        service.search("kaşar peyniri", false).await.expect("seed");

        stub.fail_offline.store(true, Ordering::SeqCst);
        let stale = service.search("kaşar peyniri", true).await.expect("stale fallback");
        assert!(stale.from_cache);
        assert!(stale.is_stale);
        assert_eq!(stale.products.len(), 1);
        assert_eq!(stale.warnings[0].code, ErrorCode::NetOffline);

        let top = repo.get_top_queries(20).await.expect("top");
        assert!(top.is_empty());
    }

    #[tokio::test]
    async fn search_isolated_does_not_cancel_active_search_token() {
        let (_repo, stub, service) = setup_service().await;
        let active_token = service.begin_search_token();
        assert!(!active_token.is_cancelled());

        let isolated_cancel = CancellationToken::new();
        let res = service
            .search_isolated("kaşar peyniri", true, isolated_cancel)
            .await
            .expect("isolated");
        assert!(!res.from_cache);
        assert_eq!(stub.search_calls.load(Ordering::SeqCst), 1);
        assert!(
            !active_token.is_cancelled(),
            "search_isolated aktif arama token'ini iptal etmemeli"
        );

        // Normal search aktif arama token'ini iptal eder.
        let _ = service.search("kaşar peyniri", true).await.expect("normal");
        assert!(active_token.is_cancelled());
    }
}
