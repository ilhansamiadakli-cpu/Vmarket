use crate::domain::models::{
    AktuelDeal, BasketItem, BasketItemView, BasketOptimizationResult, BasketTemplateView,
    MarketChain, OptimizerSettings, OptimizerSettingsInput, ProductWithOffers, StoreOffer,
    UpdateBasketItemInput,
};
use crate::domain::optimizer::optimize_basket_pure;
use crate::error::{AppError, ErrorCode};
use crate::services::aktuel::{aktuel_synthetic_product_key, AktuelService};
use crate::services::search::SearchService;
use crate::storage::StorageRepository;
use chrono::{DateTime, Duration, SecondsFormat, Utc};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use tokio::sync::Semaphore;
use tokio::task::JoinSet;
use tokio_util::sync::CancellationToken;

const MAX_CONCURRENT_BASKET_REFRESHES: usize = 3;

pub struct BasketService {
    repo: Arc<dyn StorageRepository>,
    search: Arc<SearchService>,
    aktuel: Option<Arc<AktuelService>>,
}

impl BasketService {
    pub fn new(repo: Arc<dyn StorageRepository>, search: Arc<SearchService>) -> Self {
        Self {
            repo,
            search,
            aktuel: None,
        }
    }

    pub fn with_aktuel(mut self, aktuel: Arc<AktuelService>) -> Self {
        self.aktuel = Some(aktuel);
        self
    }

    pub async fn list_items(&self) -> Result<Vec<BasketItemView>, AppError> {
        let profile_id = self
            .repo
            .get_active_location_profile()
            .await?
            .map(|p| p.id);
        let mut items = self.repo.list_basket_items(profile_id.as_deref()).await?;
        let aktuel_offers = self.load_aktuel_offers_by_product_key(&items).await;
        for item in &mut items {
            if item.offers.is_empty() {
                if let Some(offer) = aktuel_offers.get(&item.product.product_key) {
                    item.offers.push(offer.clone());
                }
            }
        }
        if let Some(aktuel) = &self.aktuel {
            aktuel.attach_badges_to_basket(&mut items).await;
        }
        Ok(items)
    }

    pub async fn add_item(
        &self,
        product_key: &str,
        quantity: u32,
        note: Option<&str>,
    ) -> Result<BasketItem, AppError> {
        if product_key.trim().is_empty() {
            return Err(AppError::new(
                ErrorCode::OptPartialStock,
                "Ürün anahtarı boş olamaz",
                false,
            ));
        }
        self.repo.add_basket_item(product_key, quantity, note).await
    }

    pub async fn update_item(&self, input: UpdateBasketItemInput) -> Result<BasketItem, AppError> {
        let note_update = if input.clear_note.unwrap_or(false) {
            Some(None)
        } else {
            input.note.map(Some)
        };
        self.repo
            .update_basket_item(&input.item_id, input.quantity, note_update, input.is_checked)
            .await
    }

    pub async fn remove_item(&self, item_id: &str) -> Result<(), AppError> {
        self.repo.remove_basket_item(item_id).await
    }

    pub async fn clear_checked(&self) -> Result<usize, AppError> {
        self.repo.clear_checked_basket_items().await
    }

    pub async fn list_templates(&self) -> Result<Vec<BasketTemplateView>, AppError> {
        self.repo.list_basket_templates().await
    }

    pub async fn save_as_template(
        &self,
        name: &str,
        product_keys: Option<&[String]>,
    ) -> Result<BasketTemplateView, AppError> {
        self.repo.save_basket_as_template(name, product_keys).await
    }

    pub async fn apply_template(
        &self,
        template_id: &str,
        product_keys: Option<&[String]>,
    ) -> Result<usize, AppError> {
        self.repo
            .apply_basket_template(template_id, product_keys)
            .await
    }

    pub async fn add_template_item(
        &self,
        template_id: &str,
        product_key: &str,
        quantity: u32,
        note: Option<&str>,
    ) -> Result<BasketTemplateView, AppError> {
        self.repo
            .add_template_item(template_id, product_key, quantity, note)
            .await
    }

    pub async fn remove_template_item(
        &self,
        template_id: &str,
        product_key: &str,
    ) -> Result<(), AppError> {
        self.repo
            .remove_template_item(template_id, product_key)
            .await
    }

    pub async fn delete_template(&self, template_id: &str) -> Result<(), AppError> {
        self.repo.delete_basket_template(template_id).await
    }

    pub async fn get_settings(&self) -> Result<OptimizerSettings, AppError> {
        self.repo.get_optimizer_settings().await
    }

    pub async fn save_settings(
        &self,
        input: OptimizerSettingsInput,
    ) -> Result<OptimizerSettings, AppError> {
        let now = Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true);
        let settings = OptimizerSettings {
            max_stores: input.max_stores.clamp(1, 4),
            min_savings_try: if input.min_savings_try.is_finite() {
                input.min_savings_try.max(0.0)
            } else {
                50.0
            },
            updated_at: now,
        };
        self.repo.save_optimizer_settings(settings).await
    }

    pub async fn optimize(&self) -> Result<BasketOptimizationResult, AppError> {
        let profile = self
            .repo
            .get_active_location_profile()
            .await?
            .ok_or_else(|| {
                AppError::new(
                    ErrorCode::LocationNoBranch,
                    "Sepet optimizasyonu için önce bir konum profili seçin",
                    false,
                )
            })?;

        let settings = self.repo.get_optimizer_settings().await?;
        let mut basket_items = self.repo.list_basket_items(Some(&profile.id)).await?;

        if basket_items.is_empty() {
            return Ok(optimize_basket_pure(
                &profile.id,
                &[],
                &[],
                &[],
                &settings,
            ));
        }

        let mut categories = Vec::new();
        let mut seen_cats = HashSet::new();
        let mut product_keys = Vec::with_capacity(basket_items.len());

        for bitem in &basket_items {
            product_keys.push(bitem.product.product_key.clone());
            if let Some(cat) = bitem.product.canonical_category.as_deref() {
                let trimmed = cat.trim();
                if !trimmed.is_empty() && seen_cats.insert(trimmed.to_string()) {
                    categories.push(trimmed.to_string());
                }
            }
        }

        let mut catalog = self
            .repo
            .get_profile_catalog_offers(&profile.id, &categories, &product_keys)
            .await?;

        let mut available_chains: Vec<MarketChain> = Vec::new();
        let cached_stores = self
            .repo
            .get_cached_stores_for_profile(&profile.id, 24 * 7)
            .await
            .unwrap_or_default();
        for store in cached_stores {
            if !available_chains.contains(&store.chain) {
                available_chains.push(store.chain);
            }
        }

        // Kataloğa eşleşmeyen aktüel fırsatların (aktuel:<chain>:<ref>) aktif promosyon
        // fiyatlarını price_history'yi kirletmeden optimizasyon kataloğuna dahil et.
        let aktuel_offers = self.load_aktuel_offers_by_product_key(&basket_items).await;
        if !aktuel_offers.is_empty() {
            for bitem in &mut basket_items {
                let Some(offer) = aktuel_offers.get(&bitem.product.product_key) else {
                    continue;
                };
                if bitem.offers.is_empty() {
                    bitem.offers.push(offer.clone());
                }
                if !available_chains.contains(&offer.chain) {
                    available_chains.push(offer.chain);
                }
                if let Some(existing) = catalog
                    .iter_mut()
                    .find(|pwo| pwo.product.product_key == bitem.product.product_key)
                {
                    if !existing.offers.iter().any(|o| o.store_id == offer.store_id) {
                        existing.offers.push(offer.clone());
                    }
                } else {
                    catalog.push(ProductWithOffers {
                        product: bitem.product.clone(),
                        offers: vec![offer.clone()],
                        aktuel_badges: Vec::new(),
                    });
                }
            }
        }

        Ok(optimize_basket_pure(
            &profile.id,
            &basket_items,
            &catalog,
            &available_chains,
            &settings,
        ))
    }

    pub async fn refresh_prices(&self) -> Result<BasketOptimizationResult, AppError> {
        self.refresh_prices_with_options(true, 6).await
    }

    pub async fn refresh_prices_with_options(
        &self,
        force: bool,
        max_age_hours: i64,
    ) -> Result<BasketOptimizationResult, AppError> {
        let profile = self
            .repo
            .get_active_location_profile()
            .await?
            .ok_or_else(|| {
                AppError::new(
                    ErrorCode::LocationNoBranch,
                    "Fiyat güncellemek için önce bir konum profili seçin",
                    false,
                )
            })?;

        let mut basket_items = self.repo.list_basket_items(Some(&profile.id)).await?;
        let aktuel_offers = self.load_aktuel_offers_by_product_key(&basket_items).await;
        for bitem in &mut basket_items {
            if bitem.offers.is_empty() {
                if let Some(offer) = aktuel_offers.get(&bitem.product.product_key) {
                    bitem.offers.push(offer.clone());
                }
            }
        }
        let threshold = Utc::now() - Duration::hours(max_age_hours.clamp(1, 168));
        let mut seen_queries = HashSet::new();
        let mut titles_to_refresh = Vec::new();

        for bitem in &basket_items {
            if bitem.product.product_key.starts_with("aktuel:") && !bitem.offers.is_empty() {
                continue;
            }
            if !force && !item_needs_price_refresh(bitem, threshold) {
                continue;
            }
            let query = bitem.product.canonical_name.clone();
            if query.is_empty() || !seen_queries.insert(query) {
                continue;
            }
            titles_to_refresh.push(bitem.product.title.clone());
        }

        if titles_to_refresh.is_empty() {
            return self.optimize().await;
        }

        let semaphore = Arc::new(Semaphore::new(MAX_CONCURRENT_BASKET_REFRESHES));
        let mut join_set = JoinSet::new();

        for title in titles_to_refresh {
            let sem = Arc::clone(&semaphore);
            let search = Arc::clone(&self.search);
            join_set.spawn(async move {
                let _permit = match sem.acquire_owned().await {
                    Ok(permit) => permit,
                    Err(_) => return Ok(()),
                };
                search
                    .search_isolated(&title, true, CancellationToken::new())
                    .await
                    .map(|_| ())
            });
        }

        let mut refresh_warnings = Vec::new();
        while let Some(joined) = join_set.join_next().await {
            if let Ok(Err(err)) = joined {
                refresh_warnings.push(err);
            }
        }

        let mut result = self.optimize().await?;
        for w in refresh_warnings {
            if !result
                .warnings
                .iter()
                .any(|existing| existing.code == w.code && existing.source == w.source)
            {
                result.warnings.push(w);
            }
        }
        Ok(result)
    }

    async fn load_aktuel_offers_by_product_key(
        &self,
        basket_items: &[BasketItemView],
    ) -> HashMap<String, StoreOffer> {
        let has_synthetic = basket_items
            .iter()
            .any(|item| item.product.product_key.starts_with("aktuel:"));
        if !has_synthetic {
            return HashMap::new();
        }

        let today = Utc::now().date_naive().format("%Y-%m-%d").to_string();
        let deals = self
            .repo
            .list_active_aktuel_deals(&today)
            .await
            .unwrap_or_default();

        let mut offers: HashMap<String, StoreOffer> = HashMap::new();
        for deal in deals {
            if !deal.promo_price_try.is_finite() || deal.promo_price_try < 0.0 {
                continue;
            }
            let key = aktuel_synthetic_product_key(deal.chain, &deal.external_ref);
            let candidate = aktuel_deal_to_store_offer(&deal);
            match offers.get(&key) {
                Some(existing) if existing.price_try <= candidate.price_try => {}
                _ => {
                    offers.insert(key, candidate);
                }
            }
        }
        offers
    }
}

fn aktuel_deal_to_store_offer(deal: &AktuelDeal) -> StoreOffer {
    let branch_name = if deal.date_label.trim().is_empty() {
        format!("{} Aktüel", deal.chain.display_name())
    } else {
        format!("{} ({})", deal.chain.display_name(), deal.date_label.trim())
    };
    StoreOffer {
        store_id: format!("aktuel:{}", deal.id),
        chain: deal.chain,
        branch_name,
        price_try: deal.promo_price_try,
        unit_price_try: deal.unit_price_try,
        unit_price_basis: deal.unit_price_basis,
        is_discounted: true,
        observed_at: deal.fetched_at.clone(),
        last_seen_at: deal.fetched_at.clone(),
        source_adapter: deal.source_adapter.clone(),
    }
}

fn item_needs_price_refresh(bitem: &BasketItemView, threshold: DateTime<Utc>) -> bool {
    if bitem.offers.is_empty() {
        return true;
    }
    let newest_seen = bitem
        .offers
        .iter()
        .filter_map(|offer| {
            DateTime::parse_from_rfc3339(&offer.last_seen_at)
                .ok()
                .map(|dt| dt.with_timezone(&Utc))
        })
        .max();

    match newest_seen {
        Some(dt) => dt < threshold,
        None => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adapters::{AdapterSearchBatch, MarketSourceAdapter};
    use crate::domain::models::{
        LocationProfile, PriceObservation, Product, Store, UnitPriceBasis, UnitType,
    };
    use crate::domain::normalizer::fold_turkish_ascii;
    use crate::storage::sqlite::SqliteRepository;
    use async_trait::async_trait;
    use std::sync::Mutex;

    struct RecordingAdapter {
        queries: Mutex<Vec<String>>,
    }

    impl RecordingAdapter {
        fn new() -> Self {
            Self {
                queries: Mutex::new(Vec::new()),
            }
        }

        fn recorded_queries(&self) -> Vec<String> {
            self.queries
                .lock()
                .map(|guard| guard.clone())
                .unwrap_or_default()
        }
    }

    #[async_trait]
    impl MarketSourceAdapter for RecordingAdapter {
        fn source_id(&self) -> &'static str {
            "recording"
        }

        async fn fetch_nearest_stores(
            &self,
            profile: &LocationProfile,
            _cancel: CancellationToken,
        ) -> Result<Vec<Store>, AppError> {
            Ok(vec![Store {
                id: "bim-rec-1".to_string(),
                chain: MarketChain::Bim,
                branch_name: "Of BIM".to_string(),
                address: None,
                latitude: Some(profile.latitude),
                longitude: Some(profile.longitude),
                location_profile_id: Some(profile.id.clone()),
                source_adapter: "recording".to_string(),
                updated_at: Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true),
            }])
        }

        async fn search_by_depots(
            &self,
            query: &str,
            profile: &LocationProfile,
            _depot_ids: &[String],
            _cancel: CancellationToken,
        ) -> Result<AdapterSearchBatch, AppError> {
            if let Ok(mut guard) = self.queries.lock() {
                guard.push(query.to_string());
            }
            let now = Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true);
            Ok(AdapterSearchBatch {
                stores: vec![Store {
                    id: "bim-rec-1".to_string(),
                    chain: MarketChain::Bim,
                    branch_name: "Of BIM".to_string(),
                    address: None,
                    latitude: Some(profile.latitude),
                    longitude: Some(profile.longitude),
                    location_profile_id: Some(profile.id.clone()),
                    source_adapter: "recording".to_string(),
                    updated_at: now,
                }],
                products: vec![],
                observations: vec![],
                warnings: vec![],
            })
        }
    }

    fn make_product(key: &str, title: &str, now: &str) -> Product {
        Product {
            product_key: key.to_string(),
            barcode: None,
            title: title.to_string(),
            brand: None,
            canonical_name: fold_turkish_ascii(title),
            canonical_category: Some("Sut".to_string()),
            unit_type: UnitType::Gram,
            net_quantity: Some(500.0),
            pack_count: 1,
            image_url: None,
            source_adapter: "recording".to_string(),
            first_seen_at: now.to_string(),
            updated_at: now.to_string(),
        }
    }

    async fn setup_basket() -> (Arc<SqliteRepository>, Arc<RecordingAdapter>, BasketService) {
        let repo = Arc::new(SqliteRepository::open_in_memory().expect("db"));
        let now = Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true);
        repo.upsert_location_profile(LocationProfile {
            id: "prof-of".to_string(),
            label: "Trabzon / Of".to_string(),
            city: "Trabzon".to_string(),
            district: "Of".to_string(),
            latitude: 40.9476,
            longitude: 40.2694,
            radius_km: 5.0,
            is_active: true,
            created_at: now.clone(),
            updated_at: now.clone(),
        })
        .await
        .expect("profile");

        repo.upsert_stores(&[Store {
            id: "bim-rec-1".to_string(),
            chain: MarketChain::Bim,
            branch_name: "Of BIM".to_string(),
            address: None,
            latitude: Some(40.9476),
            longitude: Some(40.2694),
            location_profile_id: Some("prof-of".to_string()),
            source_adapter: "recording".to_string(),
            updated_at: now,
        }])
        .await
        .expect("store");

        let adapter = Arc::new(RecordingAdapter::new());
        let search = Arc::new(SearchService::new(repo.clone(), vec![adapter.clone()]));
        let basket = BasketService::new(repo.clone(), search);
        (repo, adapter, basket)
    }

    #[tokio::test]
    async fn refresh_with_fresh_offers_and_force_false_makes_zero_http_requests() {
        let (repo, adapter, basket) = setup_basket().await;
        let now = Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true);
        repo.upsert_products(&[make_product("p-fresh", "Taze Sut 1 L", &now)])
            .await
            .expect("product");
        repo.record_price_observations(&[PriceObservation {
            product_key: "p-fresh".to_string(),
            store_id: "bim-rec-1".to_string(),
            chain: MarketChain::Bim,
            price_try: 42.0,
            unit_price_try: Some(42.0),
            unit_price_basis: Some(UnitPriceBasis::L),
            is_discounted: false,
            observed_at: now,
            source_adapter: "recording".to_string(),
        }])
        .await
        .expect("obs");
        basket.add_item("p-fresh", 1, None).await.expect("add");

        let _res = basket
            .refresh_prices_with_options(false, 6)
            .await
            .expect("refresh");

        assert!(
            adapter.recorded_queries().is_empty(),
            "taze teklif varken force=false HTTP istegi atmamali"
        );
    }

    #[tokio::test]
    async fn refresh_with_force_false_only_refreshes_stale_and_missing_offer_items() {
        let (repo, adapter, basket) = setup_basket().await;
        let now = Utc::now();
        let fresh_ts = (now - Duration::hours(1)).to_rfc3339_opts(SecondsFormat::Secs, true);
        let stale_ts = (now - Duration::hours(10)).to_rfc3339_opts(SecondsFormat::Secs, true);

        repo.upsert_products(&[
            make_product("p-fresh", "Taze Peynir 500 g", &fresh_ts),
            make_product("p-stale", "Bayat Tereyagi 500 g", &stale_ts),
            make_product("p-missing", "Teklifsiz Zeytin 500 g", &fresh_ts),
        ])
        .await
        .expect("products");

        repo.record_price_observations(&[
            PriceObservation {
                product_key: "p-fresh".to_string(),
                store_id: "bim-rec-1".to_string(),
                chain: MarketChain::Bim,
                price_try: 180.0,
                unit_price_try: Some(360.0),
                unit_price_basis: Some(UnitPriceBasis::Kg),
                is_discounted: false,
                observed_at: fresh_ts,
                source_adapter: "recording".to_string(),
            },
            PriceObservation {
                product_key: "p-stale".to_string(),
                store_id: "bim-rec-1".to_string(),
                chain: MarketChain::Bim,
                price_try: 240.0,
                unit_price_try: Some(480.0),
                unit_price_basis: Some(UnitPriceBasis::Kg),
                is_discounted: false,
                observed_at: stale_ts,
                source_adapter: "recording".to_string(),
            },
        ])
        .await
        .expect("obs");

        basket.add_item("p-fresh", 1, None).await.expect("add fresh");
        basket.add_item("p-stale", 1, None).await.expect("add stale");
        basket
            .add_item("p-missing", 1, None)
            .await
            .expect("add missing");

        let _res = basket
            .refresh_prices_with_options(false, 6)
            .await
            .expect("refresh");

        let queries = adapter.recorded_queries();
        assert_eq!(queries.len(), 2);
        assert!(queries.iter().any(|q| q == "Bayat Tereyagi 500 g"));
        assert!(queries.iter().any(|q| q == "Teklifsiz Zeytin 500 g"));
        assert!(!queries.iter().any(|q| q == "Taze Peynir 500 g"));
    }

    #[tokio::test]
    async fn unmatched_aktuel_deal_added_to_basket_is_priced_in_optimization_and_not_missing() {
        let repo = Arc::new(SqliteRepository::open_in_memory().expect("db"));
        let adapter = Arc::new(RecordingAdapter::new());
        let search = Arc::new(SearchService::new(repo.clone(), vec![adapter]));
        let aktuel = Arc::new(AktuelService::new(repo.clone(), vec![]));
        let basket = BasketService::new(repo.clone(), search).with_aktuel(aktuel.clone());

        let now = Utc::now();
        let now_iso = now.to_rfc3339_opts(SecondsFormat::Secs, true);
        let today = now.date_naive().format("%Y-%m-%d").to_string();
        let valid_until = (now + Duration::days(5))
            .date_naive()
            .format("%Y-%m-%d")
            .to_string();

        repo.upsert_location_profile(LocationProfile {
            id: "prof-akt".to_string(),
            label: "Trabzon / Of".to_string(),
            city: "Trabzon".to_string(),
            district: "Of".to_string(),
            latitude: 40.94,
            longitude: 40.26,
            radius_km: 5.0,
            is_active: true,
            created_at: now_iso.clone(),
            updated_at: now_iso.clone(),
        })
        .await
        .expect("profile");

        let deal = AktuelDeal {
            id: "bim:2026-12-31:granit-tava-26".to_string(),
            chain: MarketChain::Bim,
            source_adapter: "bim_aktuel".to_string(),
            external_ref: "granit-tava-26".to_string(),
            title: "Chef's Granit Tava 26 cm".to_string(),
            brand: Some("Chef's".to_string()),
            canonical_name: fold_turkish_ascii("Chef's Granit Tava 26 cm"),
            unit_type: UnitType::Piece,
            net_quantity: Some(1.0),
            pack_count: 1,
            promo_price_try: 349.0,
            unit_price_try: Some(349.0),
            unit_price_basis: Some(UnitPriceBasis::Piece),
            valid_from: today,
            valid_until: Some(valid_until),
            date_label: "Cuma Aktüel".to_string(),
            badge_label: "Cuma BİM 349 ₺".to_string(),
            image_url: None,
            fetched_at: now_iso,
        };
        repo.upsert_aktuel_deals("bim_aktuel", &[deal.clone()])
            .await
            .expect("upsert aktuel deal");

        // 1. Katalog eslesmesi yok -> sentetik aktuel:BIM:... urunu olusturulur ve sepete eklenir
        let product_key = aktuel
            .resolve_or_upsert_aktuel_product(&deal.id)
            .await
            .expect("resolve aktuel product");
        assert!(product_key.starts_with("aktuel:BIM:"));

        basket
            .add_item(&product_key, 2, None)
            .await
            .expect("add aktuel item to basket");

        // 2. Sepet listesinde promosyon teklifi gorunmeli
        let listed = basket.list_items().await.expect("list basket items");
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].offers.len(), 1);
        assert_eq!(listed[0].offers[0].chain, MarketChain::Bim);
        assert!((listed[0].offers[0].price_try - 349.0).abs() < 0.01);

        // 3. Optimizasyonda BIM altinda 2 x 349 = 698 TL olarak fiyatlanmali ve missing_items bos olmali
        let opt = basket.optimize().await.expect("optimize basket");
        let best = opt
            .best_single_store
            .expect("aktuel urunu icin BIM tek market plani olusmali");
        assert_eq!(best.chains, vec![MarketChain::Bim]);
        assert_eq!(best.covered_count, 1);
        assert!(
            best.missing_items.is_empty(),
            "aktuel firsati missing_items icine dusmemeli"
        );
        assert_eq!(best.assignments.len(), 1);
        assert!(!best.assignments[0].is_substitute);
        assert!((best.assignments[0].pack_price_try - 349.0).abs() < 0.01);
        assert!((best.assignments[0].line_total_try - 698.0).abs() < 0.01);
        assert!(
            !opt.warnings
                .iter()
                .any(|w| w.code == ErrorCode::OptPartialStock),
            "fiyatlanan aktuel urun icin OPT_PARTIAL_STOCK uyarisi verilmemeli"
        );

        // 4. price_history ve sync_dirty akisi kirletilmemis olmali
        let hist = repo
            .get_price_history(&product_key, 30)
            .await
            .expect("price history");
        assert!(
            hist.is_empty(),
            "sentetik aktuel urunleri price_history tablosunu kirletmemeli"
        );
    }
}
